//! Net-diff calculation and safe per-hunk / per-file rejection backed by `quack-store` checkpoints.
//!
//! Collapses multiple edits, sub-agent edits, and shadow-git shell mutations into one net diff
//! per file (either for the most recent editing turn or the whole session), and supports safely
//! reverting individual hunks while preserving UTF-8 BOM, CRLF/LF, trailing-newline exactness,
//! and `/undo` checkpoint consistency.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use quack_protocol::{
    DiffHunk, DiffLine, DiffLineKind, DiffScope, DiffSummary, FileChangeStatus, NetDiffReport,
    NetFileDiff, NetFileKind,
};
use quack_store::checkpoint::{Change, Checkpoints};
use similar::{ChangeTag, TextDiff};

/// Maximum file size loaded into memory for text diffing (matches `quack-tools`).
const MAX_NET_DIFF_BYTES: usize = 10 * 1024 * 1024;
const CONTEXT_RADIUS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextFormat {
    bom: bool,
    crlf: bool,
}

#[derive(Debug)]
struct DecodedText {
    text: String,
    format: TextFormat,
}

impl DecodedText {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if looks_binary(bytes) {
            return None;
        }
        let s = std::str::from_utf8(bytes).ok()?;
        let (bom, rest) = match s.strip_prefix('\u{feff}') {
            Some(stripped) => (true, stripped),
            None => (false, s),
        };
        let crlf = rest.contains("\r\n");
        let text = if crlf {
            rest.replace("\r\n", "\n")
        } else {
            rest.to_owned()
        };
        Some(Self {
            text,
            format: TextFormat { bom, crlf },
        })
    }
}

impl TextFormat {
    fn encode(self, text: &str) -> Vec<u8> {
        let mut out = String::with_capacity(text.len() + 8);
        if self.bom {
            out.push('\u{feff}');
        }
        if self.crlf {
            out.push_str(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            out.push_str(text);
        }
        out.into_bytes()
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

fn fnv1a_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn fnv1a_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Convert `path` to a normalized forward-slash path relative to `workspace_root`, rejecting
/// paths outside the workspace (for example stale paths copied into a forked worktree).
fn workspace_relative(workspace_root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(workspace_root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

struct ScopedGroup {
    rel_path: String,
    abs_path: PathBuf,
    changes: Vec<Change>,
}

fn collect_groups(
    cp: &Checkpoints,
    workspace_root: &Path,
    scope: DiffScope,
    explicit_turn: Option<u64>,
) -> (Option<u64>, Vec<ScopedGroup>) {
    let valid: Vec<(String, Change)> = cp
        .changes()
        .into_iter()
        .filter_map(|c| {
            let rel = workspace_relative(workspace_root, &c.path)?;
            Some((rel, c))
        })
        .collect();

    let target_turn = match (explicit_turn, scope) {
        (Some(t), _) => Some(t),
        (None, DiffScope::LastTurn) => valid.iter().map(|(_, c)| c.turn).max(),
        (None, DiffScope::Session) => None,
    };

    let mut by_path: BTreeMap<String, Vec<Change>> = BTreeMap::new();
    for (rel, c) in valid {
        if target_turn.is_none_or(|t| c.turn == t) {
            by_path.entry(rel).or_default().push(c);
        }
    }

    let groups = by_path
        .into_iter()
        .map(|(rel_path, mut changes)| {
            changes.sort_by_key(|c| c.seq);
            let abs_path = changes[0].path.clone();
            ScopedGroup {
                rel_path,
                abs_path,
                changes,
            }
        })
        .collect();
    (target_turn, groups)
}

fn read_pre_bytes(cp: &Checkpoints, oldest: &Change) -> Result<Option<Vec<u8>>, String> {
    if !oldest.existed {
        return Ok(None);
    }
    cp.read_pre(oldest.seq).map(Some).map_err(|e| {
        format!(
            "could not read saved pre-image for {}: {e}",
            oldest.path.display()
        )
    })
}

fn read_disk_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("could not read {}: {e}", path.display())),
    }
}

fn format_hunk_header(
    old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
) -> String {
    let old_s = if old_count == 0 {
        old_start.saturating_sub(1)
    } else {
        old_start
    };
    let new_s = if new_count == 0 {
        new_start.saturating_sub(1)
    } else {
        new_start
    };
    format!("@@ -{old_s},{old_count} +{new_s},{new_count} @@")
}

struct ComputedHunk {
    hunk: DiffHunk,
    old_range: std::ops::Range<usize>,
    new_range: std::ops::Range<usize>,
}

fn build_hunks(old_lines: &[&str], new_lines: &[&str]) -> (Vec<ComputedHunk>, usize, usize) {
    let diff = TextDiff::from_slices(old_lines, new_lines);
    let mut out = Vec::new();
    let mut adds = 0usize;
    let mut dels = 0usize;

    for group in diff.grouped_ops(CONTEXT_RADIUS) {
        let Some(first) = group.first() else {
            continue;
        };
        let Some(last) = group.last() else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;
        let old_start = old_range.start + 1;
        let old_count = old_range.len();
        let new_start = new_range.start + 1;
        let new_count = new_range.len();
        let header = format_hunk_header(old_start, old_count, new_start, new_count);

        let mut lines = Vec::new();
        let mut id_hash: u64 = 0xcbf2_9ce4_8422_2325;
        id_hash = fnv1a_update(id_hash, header.as_bytes());
        for op in &group {
            for change in diff.iter_changes(op) {
                let raw: &str = change.value();
                let no_newline = !raw.ends_with('\n');
                let display = raw.strip_suffix('\n').unwrap_or(raw).to_owned();
                let (kind, tag_byte) = match change.tag() {
                    ChangeTag::Equal => (DiffLineKind::Context, b' '),
                    ChangeTag::Delete => {
                        dels += 1;
                        (DiffLineKind::Remove, b'-')
                    }
                    ChangeTag::Insert => {
                        adds += 1;
                        (DiffLineKind::Add, b'+')
                    }
                };
                id_hash = fnv1a_update(id_hash, &[tag_byte]);
                id_hash = fnv1a_update(id_hash, raw.as_bytes());
                lines.push(DiffLine {
                    kind,
                    old_line: change.old_index().map(|i| i + 1),
                    new_line: change.new_index().map(|i| i + 1),
                    text: display,
                    no_newline,
                });
            }
        }
        out.push(ComputedHunk {
            hunk: DiffHunk {
                id: format!("{id_hash:016x}"),
                header,
                old_start,
                old_count,
                new_start,
                new_count,
                lines,
            },
            old_range,
            new_range,
        });
    }

    (out, adds, dels)
}

fn diff_group(cp: &Checkpoints, group: &ScopedGroup) -> Option<NetFileDiff> {
    let oldest = group.changes.first()?;
    let latest = group.changes.last()?;
    let before = read_pre_bytes(cp, oldest).ok()?;
    let after = read_disk_bytes(&group.abs_path).ok()?;
    if before == after {
        return None;
    }

    let disk_hash = after.as_deref().map(fnv1a_bytes);
    let externally_modified = disk_hash != latest.after;
    let status = match (&before, &after) {
        (None, Some(_)) => FileChangeStatus::Created,
        (Some(_), None) => FileChangeStatus::Deleted,
        (Some(_), Some(_)) => FileChangeStatus::Modified,
        (None, None) => return None,
    };

    let oversized = before
        .as_ref()
        .is_some_and(|b| b.len() > MAX_NET_DIFF_BYTES)
        || after.as_ref().is_some_and(|b| b.len() > MAX_NET_DIFF_BYTES);
    if oversized {
        return Some(NetFileDiff {
            path: group.rel_path.clone(),
            status,
            kind: NetFileKind::Oversized,
            adds: 0,
            dels: 0,
            externally_modified,
            disk_hash,
            hunks: Vec::new(),
        });
    }

    let before_dec = match &before {
        Some(b) => match DecodedText::from_bytes(b) {
            Some(dec) => Some(dec),
            None => {
                return Some(NetFileDiff {
                    path: group.rel_path.clone(),
                    status,
                    kind: NetFileKind::Binary,
                    adds: 0,
                    dels: 0,
                    externally_modified,
                    disk_hash,
                    hunks: Vec::new(),
                });
            }
        },
        None => None,
    };
    let after_dec = match &after {
        Some(b) => match DecodedText::from_bytes(b) {
            Some(dec) => Some(dec),
            None => {
                return Some(NetFileDiff {
                    path: group.rel_path.clone(),
                    status,
                    kind: NetFileKind::Binary,
                    adds: 0,
                    dels: 0,
                    externally_modified,
                    disk_hash,
                    hunks: Vec::new(),
                });
            }
        },
        None => None,
    };

    let old_text = before_dec.as_ref().map_or("", |d| d.text.as_str());
    let new_text = after_dec.as_ref().map_or("", |d| d.text.as_str());
    let old_lines: Vec<&str> = old_text.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new_text.split_inclusive('\n').collect();
    let (computed, adds, dels) = build_hunks(&old_lines, &new_lines);
    let hunks: Vec<DiffHunk> = computed.into_iter().map(|c| c.hunk).collect();
    let kind = if hunks.is_empty() && old_text.is_empty() && new_text.is_empty() {
        NetFileKind::Empty
    } else {
        NetFileKind::Text
    };

    Some(NetFileDiff {
        path: group.rel_path.clone(),
        status,
        kind,
        adds,
        dels,
        externally_modified,
        disk_hash,
        hunks,
    })
}

fn fingerprint_report(scope: DiffScope, files: &[NetFileDiff]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h = fnv1a_update(h, scope.label().as_bytes());
    h = fnv1a_update(h, &(files.len() as u64).to_le_bytes());
    for f in files {
        h = fnv1a_update(h, f.path.as_bytes());
        h = fnv1a_update(h, f.status.badge().as_bytes());
        h = fnv1a_update(h, &f.disk_hash.unwrap_or(0).to_le_bytes());
        h = fnv1a_update(h, &(f.adds as u64).to_le_bytes());
        h = fnv1a_update(h, &(f.dels as u64).to_le_bytes());
        for hunk in &f.hunks {
            h = fnv1a_update(h, hunk.id.as_bytes());
        }
    }
    h
}

/// Compute the net diff report for `scope` (`DiffScope::LastTurn` or `DiffScope::Session`).
pub(crate) fn compute(
    cp: Option<&Checkpoints>,
    workspace_root: &Path,
    scope: DiffScope,
) -> NetDiffReport {
    let Some(cp) = cp else {
        return NetDiffReport {
            scope,
            fingerprint: fingerprint_report(scope, &[]),
            turn: None,
            files: Vec::new(),
            total_adds: 0,
            total_dels: 0,
        };
    };
    let (turn, groups) = collect_groups(cp, workspace_root, scope, None);
    let mut files = Vec::new();
    let mut total_adds = 0usize;
    let mut total_dels = 0usize;
    for group in &groups {
        if let Some(f) = diff_group(cp, group) {
            total_adds += f.adds;
            total_dels += f.dels;
            files.push(f);
        }
    }
    let fingerprint = fingerprint_report(scope, &files);
    NetDiffReport {
        scope,
        fingerprint,
        turn: if files.is_empty() { None } else { turn },
        files,
        total_adds,
        total_dels,
    }
}

/// Compact summary for one completed turn, attached to `Event::TurnComplete`.
pub(crate) fn turn_summary(
    cp: &Checkpoints,
    workspace_root: &Path,
    turn: u64,
) -> Option<DiffSummary> {
    let (_, groups) = collect_groups(cp, workspace_root, DiffScope::LastTurn, Some(turn));
    if groups.is_empty() {
        return None;
    }
    let mut files = 0usize;
    let mut adds = 0usize;
    let mut dels = 0usize;
    for group in &groups {
        if let Some(f) = diff_group(cp, group) {
            files += 1;
            adds += f.adds;
            dels += f.dels;
        }
    }
    (files > 0).then_some(DiffSummary { files, adds, dels })
}

#[derive(Debug)]
pub(crate) struct RevertOutcome {
    pub abs_path: PathBuf,
    pub note: String,
    pub report: NetDiffReport,
}

#[derive(Debug)]
pub(crate) struct RevertError {
    pub message: String,
    pub refreshed: Option<NetDiffReport>,
}

/// Safely revert a single diff hunk in `rel_path` back to its pre-image in `scope`.
pub(crate) fn reject_hunk(
    cp: &Checkpoints,
    workspace_root: &Path,
    scope: DiffScope,
    rel_path: &str,
    hunk_id: &str,
    expected_disk_hash: Option<u64>,
) -> Result<RevertOutcome, RevertError> {
    let (_, groups) = collect_groups(cp, workspace_root, scope, None);
    let Some(group) = groups.into_iter().find(|g| g.rel_path == rel_path) else {
        return Err(RevertError {
            message: format!("{rel_path} has no active changes in {}", scope.label()),
            refreshed: Some(compute(Some(cp), workspace_root, scope)),
        });
    };
    let oldest = &group.changes[0];
    let latest = group.changes.last().expect("non-empty group");
    let current_hash = Checkpoints::hash_path(&group.abs_path);
    if current_hash != expected_disk_hash {
        return Err(RevertError {
            message: format!(
                "{rel_path} changed on disk since the diff was loaded; refreshed the diff before making changes"
            ),
            refreshed: Some(compute(Some(cp), workspace_root, scope)),
        });
    }

    let before = read_pre_bytes(cp, oldest).map_err(|message| RevertError {
        message,
        refreshed: None,
    })?;
    let after = read_disk_bytes(&group.abs_path).map_err(|message| RevertError {
        message,
        refreshed: None,
    })?;

    if before
        .as_ref()
        .is_some_and(|b| b.len() > MAX_NET_DIFF_BYTES)
        || after.as_ref().is_some_and(|b| b.len() > MAX_NET_DIFF_BYTES)
    {
        return Err(RevertError {
            message: format!(
                "{rel_path} is too large for per-hunk revert; use Revert file instead"
            ),
            refreshed: None,
        });
    }

    let before_dec = match &before {
        Some(b) => Some(DecodedText::from_bytes(b).ok_or_else(|| RevertError {
            message: format!(
                "{rel_path} is not UTF-8 text; use Revert file instead of rejecting a single hunk"
            ),
            refreshed: None,
        })?),
        None => None,
    };
    let after_dec = match &after {
        Some(b) => Some(DecodedText::from_bytes(b).ok_or_else(|| RevertError {
            message: format!(
                "{rel_path} is not UTF-8 text; use Revert file instead of rejecting a single hunk"
            ),
            refreshed: None,
        })?),
        None => None,
    };

    let format = after_dec.as_ref().or(before_dec.as_ref()).map_or(
        TextFormat {
            bom: false,
            crlf: false,
        },
        |d| d.format,
    );
    let old_text = before_dec.as_ref().map_or("", |d| d.text.as_str());
    let new_text = after_dec.as_ref().map_or("", |d| d.text.as_str());
    let old_lines: Vec<&str> = old_text.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new_text.split_inclusive('\n').collect();
    let (hunks, _, _) = build_hunks(&old_lines, &new_lines);
    let total_hunks = hunks.len();

    let Some(target) = hunks.into_iter().find(|h| h.hunk.id == hunk_id) else {
        return Err(RevertError {
            message: format!("hunk no longer matches {rel_path}; refreshed the diff"),
            refreshed: Some(compute(Some(cp), workspace_root, scope)),
        });
    };

    let mut out = String::with_capacity(new_text.len().max(old_text.len()));
    for line in &new_lines[..target.new_range.start] {
        out.push_str(line);
    }
    for line in &old_lines[target.old_range.clone()] {
        out.push_str(line);
    }
    if target.new_range.end < new_lines.len() && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for line in &new_lines[target.new_range.end..] {
        out.push_str(line);
    }

    let remove_created = before.is_none() && out.is_empty() && total_hunks == 1;
    let new_bytes = if remove_created {
        if group.abs_path.exists() {
            std::fs::remove_file(&group.abs_path).map_err(|e| RevertError {
                message: format!("could not remove {rel_path}: {e}"),
                refreshed: None,
            })?;
        }
        None
    } else {
        let encoded = format.encode(&out);
        if let Some(parent) = group.abs_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| RevertError {
                message: format!("could not create parent directory for {rel_path}: {e}"),
                refreshed: None,
            })?;
        }
        std::fs::write(&group.abs_path, &encoded).map_err(|e| RevertError {
            message: format!("could not write {rel_path}: {e}"),
            refreshed: None,
        })?;
        Some(encoded)
    };

    sync_checkpoints(cp, &group.changes, latest.seq, &before, &new_bytes)?;
    let line_span = if target.hunk.new_count == 0 {
        format!("L{}", target.hunk.old_start)
    } else {
        format!(
            "L{}-L{}",
            target.hunk.new_start,
            target.hunk.new_start + target.hunk.new_count.saturating_sub(1)
        )
    };
    let note = if remove_created {
        format!(
            "[The user rejected the hunk in {rel_path} ({line_span}) and removed the newly created file; re-read before editing.]"
        )
    } else {
        format!(
            "[The user rejected a diff hunk in {rel_path} ({line_span}); re-read {rel_path} before making further edits to it.]"
        )
    };
    let report = compute(Some(cp), workspace_root, scope);
    Ok(RevertOutcome {
        abs_path: group.abs_path,
        note,
        report,
    })
}

/// Safely revert an entire file back to its earliest pre-image in `scope`.
pub(crate) fn revert_file(
    cp: &Checkpoints,
    workspace_root: &Path,
    scope: DiffScope,
    rel_path: &str,
    expected_disk_hash: Option<u64>,
) -> Result<RevertOutcome, RevertError> {
    let (_, groups) = collect_groups(cp, workspace_root, scope, None);
    let Some(group) = groups.into_iter().find(|g| g.rel_path == rel_path) else {
        return Err(RevertError {
            message: format!("{rel_path} has no active changes in {}", scope.label()),
            refreshed: Some(compute(Some(cp), workspace_root, scope)),
        });
    };
    let oldest = &group.changes[0];
    let latest = group.changes.last().expect("non-empty group");
    let current_hash = Checkpoints::hash_path(&group.abs_path);
    if current_hash != expected_disk_hash {
        return Err(RevertError {
            message: format!(
                "{rel_path} changed on disk since the diff was loaded; refreshed the diff before making changes"
            ),
            refreshed: Some(compute(Some(cp), workspace_root, scope)),
        });
    }

    let before = read_pre_bytes(cp, oldest).map_err(|message| RevertError {
        message,
        refreshed: None,
    })?;
    match &before {
        Some(bytes) => {
            if let Some(parent) = group.abs_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| RevertError {
                    message: format!("could not create parent directory for {rel_path}: {e}"),
                    refreshed: None,
                })?;
            }
            std::fs::write(&group.abs_path, bytes).map_err(|e| RevertError {
                message: format!("could not restore {rel_path}: {e}"),
                refreshed: None,
            })?;
        }
        None => {
            if group.abs_path.exists() {
                std::fs::remove_file(&group.abs_path).map_err(|e| RevertError {
                    message: format!("could not remove {rel_path}: {e}"),
                    refreshed: None,
                })?;
            }
        }
    }
    sync_checkpoints(cp, &group.changes, latest.seq, &before, &before)?;
    let note = format!(
        "[The user reverted all changes to {rel_path} from {}; re-read before editing.]",
        scope.label()
    );
    let report = compute(Some(cp), workspace_root, scope);
    Ok(RevertOutcome {
        abs_path: group.abs_path,
        note,
        report,
    })
}

fn sync_checkpoints(
    cp: &Checkpoints,
    changes: &[Change],
    latest_seq: u64,
    before: &Option<Vec<u8>>,
    after: &Option<Vec<u8>>,
) -> Result<(), RevertError> {
    if before == after {
        let seqs: Vec<u64> = changes.iter().map(|c| c.seq).collect();
        cp.mark_restored(&seqs).map_err(|e| RevertError {
            message: format!("reverted on disk but could not update checkpoint manifest: {e}"),
            refreshed: None,
        })?;
    } else {
        let new_hash = after.as_deref().map(fnv1a_bytes);
        cp.rebase_post(latest_seq, new_hash)
            .map_err(|e| RevertError {
                message: format!("reverted hunk on disk but could not update checkpoint hash: {e}"),
                refreshed: None,
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_hunk_preserves_crlf_bom_and_no_trailing_newline() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).expect("mkdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));

        let file = root.join("win.txt");
        // UTF-8 BOM + CRLF + no trailing newline on final line; 12 lines so two hunks stay separate.
        let original = "\u{feff}line1\r\nline2\r\nline3\r\nline4\r\nline5\r\nline6\r\nline7\r\nline8\r\nline9\r\nline10\r\nline11\r\nline12";
        std::fs::write(&file, original.as_bytes()).expect("write orig");

        let seq = cp.before(1, "c1", &file).expect("before");
        let edited = "\u{feff}LINE1\r\nline2\r\nline3\r\nline4\r\nline5\r\nline6\r\nline7\r\nline8\r\nline9\r\nline10\r\nline11\r\nLINE12\r\nline13\r\n";
        std::fs::write(&file, edited.as_bytes()).expect("write edited");
        cp.after(seq, &file, true).expect("after");

        let report = compute(Some(&cp), &root, DiffScope::LastTurn);
        assert_eq!(report.files.len(), 1);
        let f = &report.files[0];
        assert_eq!(f.hunks.len(), 2, "expected 2 independent hunks: {f:?}");

        // Reject hunk 2 (bottom hunk, restoring no-EOF-newline on line12 while keeping LINE1).
        let out = reject_hunk(
            &cp,
            &root,
            DiffScope::LastTurn,
            "win.txt",
            &f.hunks[1].id,
            f.disk_hash,
        )
        .expect("reject bottom hunk");
        let mid_bytes = std::fs::read(&file).expect("read mid");
        let expected_mid = "\u{feff}LINE1\r\nline2\r\nline3\r\nline4\r\nline5\r\nline6\r\nline7\r\nline8\r\nline9\r\nline10\r\nline11\r\nline12";
        assert_eq!(mid_bytes, expected_mid.as_bytes());
        assert_eq!(out.report.files.len(), 1);
        assert_eq!(out.report.files[0].hunks.len(), 1);

        // /undo (cp.restore) after partial hunk rejection must succeed WITHOUT conflicts!
        let remaining = cp.last_call();
        assert!(cp.conflicts(&remaining).expect("conflicts").is_empty());

        // Reject remaining hunk 1: file returns byte-for-byte to original and checkpoints clear.
        let out2 = reject_hunk(
            &cp,
            &root,
            DiffScope::LastTurn,
            "win.txt",
            &out.report.files[0].hunks[0].id,
            out.report.files[0].disk_hash,
        )
        .expect("reject top hunk");
        assert_eq!(
            std::fs::read(&file).expect("read final"),
            original.as_bytes()
        );
        assert!(out2.report.files.is_empty());
        assert!(
            cp.changes().is_empty(),
            "fully reverted file marks checkpoints restored"
        );
    }

    #[test]
    fn reject_sole_hunk_of_created_file_removes_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).expect("mkdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));

        let file = root.join("new.rs");
        let seq = cp.before(1, "c1", &file).expect("before");
        std::fs::write(&file, "fn hi() {}\n").expect("create");
        cp.after(seq, &file, true).expect("after");

        let report = compute(Some(&cp), &root, DiffScope::LastTurn);
        assert_eq!(report.files[0].status, FileChangeStatus::Created);
        let out = reject_hunk(
            &cp,
            &root,
            DiffScope::LastTurn,
            "new.rs",
            &report.files[0].hunks[0].id,
            report.files[0].disk_hash,
        )
        .expect("reject created file hunk");
        assert!(!file.exists(), "created file should be removed");
        assert!(out.report.files.is_empty());
        assert!(cp.changes().is_empty());
    }

    #[test]
    fn stale_disk_hash_refuses_hunk_rejection_and_refreshes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).expect("mkdir");
        let cp = Checkpoints::open(tmp.path().join("cp"));

        let file = root.join("a.txt");
        std::fs::write(&file, "one\n").expect("orig");
        let seq = cp.before(1, "c1", &file).expect("before");
        std::fs::write(&file, "two\n").expect("edit");
        cp.after(seq, &file, true).expect("after");

        let report = compute(Some(&cp), &root, DiffScope::LastTurn);
        // External edit happens before user clicks Reject.
        std::fs::write(&file, "three\n").expect("external");
        let err = reject_hunk(
            &cp,
            &root,
            DiffScope::LastTurn,
            "a.txt",
            &report.files[0].hunks[0].id,
            report.files[0].disk_hash,
        )
        .expect_err("stale hash must fail");
        assert!(err.message.contains("changed on disk"));
        let refreshed = err.refreshed.expect("refreshed report");
        assert!(refreshed.files[0].externally_modified);
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "three\n");
    }
}
