//! File pre-images for undo (docs/plan/07-sessions-memory-checkpoints.md#checkpoints-file-undo).
//!
//! Before an edit tool changes a file, its bytes (or the fact that it did not exist) are
//! saved under `<session>/checkpoints/`. `manifest.jsonl` records each saved pre-image, the
//! hash of the file after the call, and undos. Restoring writes the saved bytes back, unless
//! the file changed again since the call (someone else edited it), which is reported as a
//! conflict.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::snapshot::{FileChange, PreImage};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Line {
    /// A file is about to change. `seq` names the blob, if the file existed.
    Pre {
        seq: u64,
        turn: u64,
        call_id: String,
        path: PathBuf,
        existed: bool,
    },
    /// The call finished; `hash` is the file afterwards (`None`: it does not exist).
    Post {
        seq: u64,
        ok: bool,
        hash: Option<u64>,
    },
    /// Legacy record marking the changes of an entire call undone.
    Undo { call_id: String },
    /// A single checkpoint was restored.
    Restored { seq: u64 },
    /// A partial revert updated the expected post-image hash for an active checkpoint,
    /// keeping subsequent `/undo` and `/rewind` conflict-free while preserving `.pre`.
    Rebased { seq: u64, hash: Option<u64> },
    /// Rejection can change several links of a path's undo chain together.
    Rewritten {
        restored: Vec<u64>,
        changes: Vec<Rewrite>,
    },
    #[serde(other)]
    Unknown,
}

/// One file changed by one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub seq: u64,
    pub turn: u64,
    pub call_id: String,
    pub path: PathBuf,
    pre: Option<u64>,
    pub ok: bool,
    pub after: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Rewrite {
    seq: u64,
    pre: Option<u64>,
    hash: Option<u64>,
}

#[derive(Debug)]
pub struct Rebase {
    pub seq: u64,
    /// Exact replacement bytes, or `None` to keep the existing pre-image as is.
    pub new_pre: Option<Vec<u8>>,
    pub hash: Option<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Restored {
    pub restored: Vec<PathBuf>,
    /// Files changed since the call, left alone.
    pub conflicts: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct Checkpoints {
    dir: PathBuf,
}

#[derive(Default)]
struct Manifest {
    lines: Vec<Line>,
    max_seq: Option<u64>,
}

impl Checkpoints {
    /// `dir` is `<session>/checkpoints`; created on first use.
    pub fn open(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn manifest_path(&self) -> PathBuf {
        self.dir.join("manifest.jsonl")
    }

    fn manifest_error(&self, e: io::Error) -> io::Error {
        io::Error::new(
            e.kind(),
            format!(
                "checkpoint manifest {}: {e}",
                self.manifest_path().display()
            ),
        )
    }

    fn manifest(&self) -> io::Result<Manifest> {
        let read = || {
            let file = match File::open(self.manifest_path()) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Manifest::default()),
                Err(e) => return Err(e),
            };
            file.lock_shared()?;
            read_manifest(&file)
        };
        read().map_err(|e| self.manifest_error(e))
    }

    fn with_manifest<T>(
        &self,
        f: impl FnOnce(&mut File, Manifest) -> io::Result<T>,
    ) -> io::Result<T> {
        let open = || {
            std::fs::create_dir_all(&self.dir)?;
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.manifest_path())?;
            file.lock()?;
            let manifest = read_manifest(&file)?;
            Ok((file, manifest))
        };
        let (mut file, manifest) = open().map_err(|e| self.manifest_error(e))?;
        f(&mut file, manifest)
    }

    fn reserve_blob(&self, seq: u64, bytes: Option<&[u8]>) -> io::Result<()> {
        let path = self.blob(seq);
        if let Some(bytes) = bytes {
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path)?
                .write_all(bytes)
        } else {
            // Even an absent pre-image cannot claim a number with an orphaned blob.
            match std::fs::symlink_metadata(path) {
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    fn allocate(&self, mut previous: Option<u64>, bytes: Option<&[u8]>) -> io::Result<u64> {
        loop {
            let seq = match previous {
                None => 0,
                Some(n) => n
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("checkpoint sequence numbers are exhausted"))?,
            };
            match self.reserve_blob(seq, bytes) {
                Ok(()) => return Ok(seq),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => previous = Some(seq),
                Err(e) => return Err(e),
            }
        }
    }

    fn append(&self, line: &Line) -> io::Result<()> {
        self.with_manifest(|file, _| append_line(file, line))
    }

    fn blob(&self, seq: u64) -> PathBuf {
        self.dir.join(format!("{seq:06}.pre"))
    }

    /// Save `path` as it is now, before `call_id` changes it. Returns the entry's number.
    pub fn before(&self, turn: u64, call_id: &str, path: &Path) -> io::Result<u64> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        self.record_before(turn, call_id, path, bytes.as_deref())
    }

    fn record_before(
        &self,
        turn: u64,
        call_id: &str,
        path: &Path,
        bytes: Option<&[u8]>,
    ) -> io::Result<u64> {
        self.with_manifest(|file, manifest| {
            let seq = self.allocate(manifest.max_seq, bytes)?;
            append_line(
                file,
                &Line::Pre {
                    seq,
                    turn,
                    call_id: call_id.to_owned(),
                    path: path.to_path_buf(),
                    existed: bytes.is_some(),
                },
            )?;
            Ok(seq)
        })
    }

    /// Record the file after the call.
    pub fn after(&self, seq: u64, path: &Path, ok: bool) -> io::Result<()> {
        self.append(&Line::Post {
            seq,
            ok,
            hash: hash_file(path),
        })
    }

    /// Record a shell change, rejecting changes with no recoverable pre-command state.
    pub fn record_snapshot(&self, turn: u64, call_id: &str, change: &FileChange) -> io::Result<()> {
        let bytes = match &change.before {
            PreImage::Absent => None,
            PreImage::Bytes(bytes) => Some(bytes.as_slice()),
            PreImage::Unavailable => {
                return Err(io::Error::other("original file bytes are unavailable"));
            }
        };
        let seq = self.record_before(turn, call_id, &change.path, bytes)?;
        self.after(seq, &change.path, true)
    }

    /// The session directory's private shadow git repo path (sibling to `checkpoints/` so
    /// `/fork` copies only `checkpoints/` pre-images, not the shadow object store).
    pub fn shadow_git_dir(&self) -> PathBuf {
        self.dir.parent().unwrap_or(&self.dir).join("shadow.git")
    }

    /// Changes not undone yet, oldest first. Calls that failed are left out.
    pub fn changes(&self) -> io::Result<Vec<Change>> {
        Ok(Self::active_changes(self.manifest()?.lines))
    }

    fn active_changes(lines: Vec<Line>) -> Vec<Change> {
        let mut out: Vec<Change> = Vec::new();
        for l in lines {
            match l {
                Line::Pre {
                    seq,
                    turn,
                    call_id,
                    path,
                    existed,
                } => out.push(Change {
                    seq,
                    turn,
                    call_id,
                    path,
                    pre: existed.then_some(seq),
                    ok: false,
                    after: None,
                }),
                Line::Post { seq, ok, hash } => {
                    if let Some(c) = out.iter_mut().find(|c| c.seq == seq) {
                        c.ok = ok;
                        c.after = hash;
                    }
                }
                Line::Undo { call_id } => out.retain(|c| c.call_id != call_id),
                Line::Restored { seq } => out.retain(|c| c.seq != seq),
                Line::Rebased { seq, hash } => {
                    if let Some(c) = out.iter_mut().find(|c| c.seq == seq) {
                        c.after = hash;
                    }
                }
                Line::Rewritten { restored, changes } => {
                    out.retain(|c| !restored.contains(&c.seq));
                    for Rewrite { seq, pre, hash } in changes {
                        if let Some(c) = out.iter_mut().find(|c| c.seq == seq) {
                            if pre.is_some() {
                                c.pre = pre;
                            }
                            c.after = hash;
                        }
                    }
                }
                Line::Unknown => {}
            }
        }
        out.retain(|c| c.ok);
        out
    }

    /// Highest turn number ever recorded in this checkpoint manifest (0 when empty).
    pub fn max_turn(&self) -> io::Result<u64> {
        Ok(self
            .manifest()?
            .lines
            .into_iter()
            .filter_map(|l| match l {
                Line::Pre { turn, .. } => Some(turn),
                _ => None,
            })
            .max()
            .unwrap_or(0))
    }

    /// Read the exact saved pre-image; `None` means the path did not exist.
    pub fn read_pre(&self, change: &Change) -> io::Result<Option<Vec<u8>>> {
        change
            .pre
            .map(|seq| std::fs::read(self.blob(seq)))
            .transpose()
    }

    /// FNV-1a hash of the bytes currently on disk at `path` (`None` if absent/unreadable).
    pub fn hash_path(path: &Path) -> Option<u64> {
        hash_file(path)
    }

    /// Mark checkpoint sequence numbers as restored (e.g. after reverting a file or its
    /// last remaining hunk back to its pre-image).
    pub fn mark_restored(&self, seqs: &[u64]) -> io::Result<()> {
        self.rewrite(seqs.to_vec(), Vec::new())
    }

    /// Record the new undo chain after a hunk rejection, without modifying saved blobs.
    pub fn rewrite(&self, restored: Vec<u64>, changes: Vec<Rebase>) -> io::Result<()> {
        self.with_manifest(|file, manifest| {
            let mut previous = manifest.max_seq;
            let mut rewrites = Vec::with_capacity(changes.len());
            for Rebase { seq, new_pre, hash } in changes {
                let pre = match new_pre {
                    Some(bytes) => {
                        let id = self.allocate(previous, Some(&bytes))?;
                        previous = Some(id);
                        Some(id)
                    }
                    None => None,
                };
                rewrites.push(Rewrite { seq, pre, hash });
            }
            append_line(
                file,
                &Line::Rewritten {
                    restored,
                    changes: rewrites,
                },
            )
        })
    }

    /// The changes of the most recent call that changed files.
    pub fn last_call(&self) -> io::Result<Vec<Change>> {
        let changes = self.changes()?;
        let Some(last) = changes.last().map(|c| c.call_id.clone()) else {
            return Ok(Vec::new());
        };
        Ok(changes.into_iter().filter(|c| c.call_id == last).collect())
    }

    /// Files of `changes` that changed again since their last change, which `restore`
    /// would leave alone without `force`.
    pub fn conflicts(&self, changes: &[Change]) -> io::Result<Vec<PathBuf>> {
        let mut newer: HashMap<&Path, &Change> = HashMap::new();
        let mut out = Vec::new();
        for c in changes.iter().rev() {
            if out.contains(&c.path) {
                continue;
            }
            // A later checkpoint would restore this file before we reach the older one.
            let hash = match newer.insert(&c.path, c) {
                Some(next) => self.read_pre(next)?.as_deref().map(crate::fnv1a),
                None => hash_file(&c.path),
            };
            if hash != c.after {
                out.push(c.path.clone());
            }
        }
        Ok(out)
    }

    /// Put the files of `changes` back as they were before; newest change first, so a
    /// call that touched a file twice ends at the oldest state. With `force`, files changed
    /// since are overwritten too.
    pub fn restore(&self, changes: &[Change], force: bool) -> io::Result<Restored> {
        if changes.is_empty() {
            return Ok(Restored::default());
        }
        self.with_manifest(|file, manifest| {
            let active: HashMap<_, _> = Self::active_changes(manifest.lines)
                .into_iter()
                .map(|c| (c.seq, c))
                .collect();
            if changes.iter().any(|c| active.get(&c.seq) != Some(c)) {
                return Err(io::Error::other(
                    "checkpoint history changed; retry undo or rewind",
                ));
            }
            self.restore_into(file, changes, force)
        })
    }

    fn restore_into(
        &self,
        file: &mut File,
        changes: &[Change],
        force: bool,
    ) -> io::Result<Restored> {
        let mut result = Restored::default();
        for c in changes.iter().rev() {
            if result.conflicts.contains(&c.path) {
                continue;
            }
            if !force && hash_file(&c.path) != c.after {
                result.conflicts.push(c.path.clone());
                continue;
            }
            if let Some(bytes) = self.read_pre(c)? {
                if let Some(parent) = c.path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&c.path, bytes)?;
            } else if c.path.exists() {
                std::fs::remove_file(&c.path)?;
            }
            append_line(file, &Line::Restored { seq: c.seq }).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "restored {} but could not record undo progress: {e}",
                        c.path.display()
                    ),
                )
            })?;
            if !result.restored.contains(&c.path) {
                result.restored.push(c.path.clone());
            }
        }
        Ok(result)
    }
}

fn read_manifest(file: &File) -> io::Result<Manifest> {
    let mut manifest = Manifest::default();
    let mut pre_seqs = HashSet::new();
    for (i, raw) in BufReader::new(file).lines().enumerate() {
        let raw = raw.map_err(|e| io::Error::new(e.kind(), format!("line {}: {e}", i + 1)))?;
        if raw.trim().is_empty() {
            continue;
        }
        let invalid = |message: &dyn std::fmt::Display| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line {}: {message}", i + 1),
            )
        };
        let line = serde_json::from_str(&raw).map_err(|e| invalid(&e))?;
        let seq = match line {
            Line::Pre { seq, .. } => {
                if !pre_seqs.insert(seq) {
                    return Err(invalid(&format_args!("duplicate pre-image sequence {seq}")));
                }
                Some(seq)
            }
            Line::Post { seq, .. } | Line::Restored { seq } | Line::Rebased { seq, .. } => {
                Some(seq)
            }
            Line::Rewritten {
                ref restored,
                ref changes,
            } => restored
                .iter()
                .copied()
                .chain(
                    changes
                        .iter()
                        .flat_map(|c| std::iter::once(c.seq).chain(c.pre)),
                )
                .max(),
            Line::Undo { .. } => None,
            // A newer writer may have allocated a sequence that older readers cannot replay.
            Line::Unknown => serde_json::from_str::<serde_json::Value>(&raw)
                .map_err(|e| invalid(&e))?["seq"]
                .as_u64(),
        };
        manifest.max_seq = manifest.max_seq.max(seq);
        manifest.lines.push(line);
    }
    Ok(manifest)
}

fn append_line(file: &mut File, line: &Line) -> io::Result<()> {
    let mut text = serde_json::to_vec(line).map_err(io::Error::other)?;
    text.push(b'\n');
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            text.insert(0, b'\n');
        }
    }
    file.write_all(&text)
}

/// FNV-1a over the file's bytes; `None` when it does not exist. Only used to notice that a
/// file changed, not for security.
fn hash_file(path: &Path) -> Option<u64> {
    Some(crate::fnv1a(&std::fs::read(path).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_restores_bytes_and_removes_new_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("new").join("b.txt");
        std::fs::write(&a, b"one\r\n").expect("write");

        let s = cp.before(1, "c1", &a).expect("before");
        std::fs::write(&a, b"two\r\n").expect("edit");
        cp.after(s, &a, true).expect("after");
        let s = cp.before(1, "c2", &b).expect("before");
        std::fs::create_dir_all(b.parent().expect("parent")).expect("mkdir");
        std::fs::write(&b, b"new").expect("create");
        cp.after(s, &b, true).expect("after");
        // A failed call is not undoable.
        let s = cp.before(1, "c3", &a).expect("before");
        cp.after(s, &a, false).expect("after");

        let last = cp.last_call().expect("last call");
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].call_id, "c2");
        let r = cp.restore(&last, false).expect("restore");
        assert_eq!(r.restored, std::slice::from_ref(&b));
        assert!(!b.exists());

        // Reopening continues from the manifest.
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let last = cp.last_call().expect("last call");
        assert_eq!(last[0].call_id, "c1");
        cp.restore(&last, false).expect("restore");
        assert_eq!(std::fs::read(&a).expect("read"), b"one\r\n");
        assert!(cp.last_call().expect("last call").is_empty());
    }

    #[test]
    fn files_changed_since_are_conflicts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let a = tmp.path().join("a.txt");
        std::fs::write(&a, "one").expect("write");
        let s = cp.before(1, "c1", &a).expect("before");
        std::fs::write(&a, "two").expect("edit");
        cp.after(s, &a, true).expect("after");
        std::fs::write(&a, "user edit").expect("user");

        let last = cp.last_call().expect("last call");
        let r = cp.restore(&last, false).expect("restore");
        assert_eq!(r.conflicts, std::slice::from_ref(&a));
        assert_eq!(std::fs::read_to_string(&a).expect("read"), "user edit");
        assert_eq!(
            cp.last_call().expect("last call").len(),
            1,
            "still undoable"
        );
        let r = cp.restore(&last, true).expect("force");
        assert_eq!(r.restored, std::slice::from_ref(&a));
        assert_eq!(std::fs::read_to_string(&a).expect("read"), "one");
    }

    #[test]
    fn partial_undo_retries_only_the_unresolved_checkpoint_after_reopen() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("cp");
        let cp = Checkpoints::open(&dir);
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        for path in [&a, &b] {
            std::fs::write(path, "original").expect("original");
            let seq = cp.before(1, "c1", path).expect("before");
            std::fs::write(path, "changed").expect("edit");
            cp.after(seq, path, true).expect("after");
        }
        std::fs::write(&a, "user edit").expect("user edit");
        let last = cp.last_call().expect("last call");
        let restored = cp.restore(&last, false).expect("partial undo");
        assert_eq!(restored.restored, std::slice::from_ref(&b));
        assert_eq!(restored.conflicts, std::slice::from_ref(&a));
        assert_eq!(std::fs::read_to_string(&b).expect("read b"), "original");

        std::fs::write(&b, "leave me alone").expect("edit after undo");
        let cp = Checkpoints::open(dir);
        let last = cp.last_call().expect("last call");
        let restored = cp.restore(&last, true).expect("retry undo");
        assert_eq!(restored.restored, [a]);
        assert_eq!(
            std::fs::read_to_string(&b).expect("read b"),
            "leave me alone"
        );
        assert!(cp.last_call().expect("last call").is_empty());
    }

    #[test]
    fn rewind_preflight_detects_edits_between_checkpoints_on_the_same_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let path = tmp.path().join("file");
        let seq = cp.before(1, "c1", &path).expect("before creation");
        std::fs::write(&path, "created").expect("create file");
        cp.after(seq, &path, true).expect("after creation");

        std::fs::write(&path, "user edit").expect("edit between calls");
        let seq = cp.before(2, "c2", &path).expect("before edit");
        std::fs::write(&path, "changed").expect("edit file");
        cp.after(seq, &path, true).expect("after edit");
        let changes = cp.changes().expect("changes");
        assert_eq!(cp.conflicts(&changes).expect("preflight"), [path]);
    }

    #[test]
    fn reads_legacy_call_wide_undo_records() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let path = tmp.path().join("a");
        let seq = cp.before(1, "c1", &path).expect("before");
        std::fs::write(&path, "created").expect("edit");
        cp.after(seq, &path, true).expect("after");
        std::fs::remove_file(&path).expect("undo creation");
        OpenOptions::new()
            .append(true)
            .open(cp.dir.join("manifest.jsonl"))
            .expect("manifest")
            .write_all(b"{\"t\":\"undo\",\"call_id\":\"c1\"}\n")
            .expect("append legacy undo");
        assert!(
            Checkpoints::open(&cp.dir)
                .changes()
                .expect("changes")
                .is_empty()
        );
    }

    #[test]
    fn manifest_io_error_is_not_an_empty_history() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        assert!(cp.changes().expect("missing manifest").is_empty());
        std::fs::create_dir_all(cp.manifest_path()).expect("obstruct manifest");

        assert!(cp.changes().is_err());
        assert!(cp.max_turn().is_err());
        assert!(cp.before(1, "c1", &tmp.path().join("file")).is_err());
        assert!(!cp.blob(0).exists());
    }

    #[test]
    fn invalid_records_block_recovery_and_leave_saved_bytes_intact() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));
        let path = tmp.path().join("file");
        std::fs::write(&path, b"original").expect("write file");
        let seq = cp.before(1, "c1", &path).expect("before");
        std::fs::write(&path, b"edited").expect("edit file");
        cp.after(seq, &path, true).expect("after");
        let changes = cp.changes().expect("changes");
        let valid = std::fs::read(cp.manifest_path()).expect("read manifest");
        for invalid in [
            &b"{\"t\":\"pre\",\"seq\":1}"[..],
            &b"{\"t\":\"post\","[..],
            &b"\xff"[..],
            valid
                .split_inclusive(|b| *b == b'\n')
                .next()
                .expect("pre record"),
        ] {
            let manifest = [valid.as_slice(), invalid].concat();
            std::fs::write(cp.manifest_path(), &manifest).expect("corrupt manifest");
            assert_eq!(
                cp.changes().expect_err("invalid history").kind(),
                io::ErrorKind::InvalidData
            );
            assert!(cp.before(2, "c2", &path).is_err());
            assert!(cp.restore(&changes, true).is_err());
            assert_eq!(
                std::fs::read(cp.manifest_path()).expect("read manifest"),
                manifest
            );
            assert_eq!(
                std::fs::read(&path).expect("read workspace file"),
                b"edited"
            );
            assert_eq!(
                cp.read_pre(&changes[0])
                    .expect("read saved blob")
                    .as_deref(),
                Some(b"original".as_slice())
            );
            assert!(!cp.blob(seq + 1).exists());
        }
    }

    #[test]
    fn independent_handles_and_orphans_do_not_reuse_sequences() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("cp");
        let cp = Checkpoints::open(&dir);
        let other = Checkpoints::open(&dir);
        let file = tmp.path().join("file");
        let absent = tmp.path().join("absent");
        std::fs::create_dir(&dir).expect("make checkpoint dir");
        // A valid, unrecognized record still reserves its sequence, even without a blob.
        std::fs::write(
            cp.manifest_path(),
            br#"{"t":"future_record","seq":7,"new_field":true}"#,
        )
        .expect("write future record without final LF");
        std::fs::write(cp.blob(8), b"orphaned existing pre-image").expect("orphan blob");
        std::fs::write(cp.blob(10), b"orphan before absent pre-image").expect("orphan blob");
        std::fs::write(&file, b"save this").expect("write file");
        let first = cp.before(1, "first", &file).expect("first checkpoint");
        let second = other
            .before(2, "second", &absent)
            .expect("second checkpoint");
        let third = cp.before(3, "third", &absent).expect("third checkpoint");

        assert_eq!([first, second, third], [9, 11, 12]);
        assert_eq!(cp.max_turn().expect("valid appended records"), 3);
        assert_eq!(
            std::fs::read(cp.blob(8)).expect("orphan intact"),
            b"orphaned existing pre-image"
        );
        assert_eq!(
            std::fs::read(cp.blob(10)).expect("orphan intact"),
            b"orphan before absent pre-image"
        );
        assert_eq!(
            std::fs::read(cp.blob(first)).expect("first pre-image"),
            b"save this"
        );
    }

    #[test]
    fn checkpoint_sequence_exhaustion_does_not_wrap() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cp = Checkpoints::open(tmp.path());
        let manifest = format!("{{\"t\":\"restored\",\"seq\":{}}}\n", u64::MAX);
        std::fs::write(cp.manifest_path(), &manifest).expect("write manifest");
        let path = tmp.path().join("file");
        std::fs::write(&path, "data").expect("write file");

        let error = cp.before(1, "edit", &path).expect_err("exhausted sequence");
        assert!(error.to_string().contains("sequence numbers are exhausted"));
        assert_eq!(
            std::fs::read_to_string(cp.manifest_path()).expect("read manifest"),
            manifest
        );
        assert!(!cp.blob(0).exists());
    }
}
