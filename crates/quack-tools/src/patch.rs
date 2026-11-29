//! `apply_patch` (edit format `apply_patch`): the patch format Codex-trained models write.
//!
//! ```text
//! *** Begin Patch
//! *** Add File: src/new.rs
//! +fn main() {}
//! *** Update File: src/lib.rs
//! *** Move to: src/core.rs        (optional)
//! @@ fn parse                     (optional: a line to find before the hunk)
//!  context
//! -old
//! +new
//! *** Delete File: src/old.rs
//! *** End Patch
//! ```
//!
//! Hunks are found in order, exactly first, then ignoring trailing whitespace, then
//! ignoring indentation. Every file is checked before any is written. [`Change`] and its
//! helpers are shared with `edit_blocks`.

use std::fs::{self, File, Permissions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::symlink as symlink_file;
#[cfg(windows)]
use std::os::windows::fs::symlink_file;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use quack_config::settings::EditFormat;
use quack_protocol::ApprovalRequest;
use serde_json::{Value, json};

use crate::paths;
use crate::registry::{Subject, Tool, ToolCtx, ToolKind, ToolOutput, arg_str};
use crate::text::{TextFile, diff_stats, io_msg, unified_diff};

const PATCH: &[&str] = &["patch", "input", "diff", "content"];

#[derive(Debug)]
pub struct ApplyPatch;

/// One file's planned change.
pub(crate) struct Change {
    pub path: PathBuf,
    pub shown: String,
    /// The file as it is; `None` when it is created.
    pub before: Option<TextFile>,
    /// The new text; `None` deletes the file.
    pub after: Option<String>,
}

impl Change {
    fn before_text(&self) -> &str {
        self.before.as_ref().map_or("", |f| f.text.as_str())
    }
}

/// Load an existing file for a model-authored change, refusing one the model never
/// read, or that changed since it did.
pub(crate) fn load(ctx: &ToolCtx, path: &Path, shown: &str) -> Result<TextFile, String> {
    if !path.exists() {
        return Err(format!("{shown} does not exist"));
    }
    let file = TextFile::load(path)?;
    ctx.reads.editable(path, shown)?;
    Ok(file)
}

pub(crate) fn diff(changes: &[Change]) -> String {
    changes
        .iter()
        .map(|c| unified_diff(&c.shown, c.before_text(), c.after.as_deref().unwrap_or("")))
        .collect()
}

pub(crate) fn preview(changes: &[Change]) -> ApprovalRequest {
    ApprovalRequest::Edit {
        path: match changes {
            [one] => one.shown.clone(),
            many => many
                .iter()
                .map(|c| c.shown.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        },
        diff: diff(changes),
    }
}

/// Apply the planned changes, attempting to restore affected files on error.
pub(crate) fn write(changes: &[Change], ctx: &ToolCtx) -> Result<ToolOutput, String> {
    apply_changes(changes, overwrite)?;

    let mut lines = Vec::new();
    let mut details = Vec::new();
    let (mut add, mut del) = (0, 0);
    for c in changes {
        match c.after.as_deref() {
            Some(text) => {
                let commit = crate::text::commit(
                    ctx,
                    &c.path,
                    &c.shown,
                    c.before.as_ref().map(|f| f.text.as_str()),
                    text,
                    "change",
                    crate::text::NamedFile::Yes,
                );
                lines.push(match c.before {
                    Some(_) => format!("Edited {}", c.shown),
                    None => format!("Created {}", c.shown),
                });
                if let Some(warning) = &commit.warning {
                    lines.push(format!("\n{warning}"));
                }
                details.push(commit.detail);
                add += commit.add;
                del += commit.del;
            }
            None => {
                lines.push(format!("Deleted {}", c.shown));
                let (a, d) = diff_stats(c.before_text(), "");
                add += a;
                del += d;
                details.push(unified_diff(&c.shown, c.before_text(), ""));
            }
        }
    }
    Ok(
        ToolOutput::ok(lines.join("\n") + ".", format!("+{add} -{del}"))
            .with_detail(details.concat()),
    )
}

enum Undo {
    RemoveCreated,
    RestoreWritten(Vec<u8>),
    RecreateDeleted(Vec<u8>, Permissions),
    RecreateLink(PathBuf),
}

fn overwrite(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.set_len(0)?;
    file.write_all(bytes)
}

fn apply_changes(
    changes: &[Change],
    mut write: impl FnMut(&mut File, &[u8]) -> io::Result<()>,
) -> Result<(), String> {
    let mut journal = Vec::new();
    for c in changes {
        if let Err(cause) = apply_change(c, &mut journal, &mut write) {
            let failures: Vec<_> = journal
                .into_iter()
                .rev()
                .filter_map(|(path, undo)| {
                    undo.restore(path, &mut write)
                        .err()
                        .map(|e| format!("{path}: {e}", path = path.display()))
                })
                .collect();
            return if failures.is_empty() {
                Err(format!(
                    "Edit failed; all file changes were rolled back: {cause}"
                ))
            } else {
                Err(format!(
                    "Edit failed and rollback was incomplete: {cause}\nCheck these paths before continuing:\n{}",
                    failures.join("\n")
                ))
            };
        }
    }
    Ok(())
}

fn apply_change<'a>(
    change: &'a Change,
    journal: &mut Vec<(&'a Path, Undo)>,
    write: &mut impl FnMut(&mut File, &[u8]) -> io::Result<()>,
) -> Result<(), String> {
    let path = change.path.as_path();
    let err = |e| io_msg(path, &e);
    if let Some(text) = &change.after {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| io_msg(dir, &e))?;
        }
        let (mut file, undo) = match fs::read(path) {
            Ok(bytes) => (
                File::options().write(true).open(path).map_err(err)?,
                Undo::RestoreWritten(bytes),
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                (File::create_new(path).map_err(err)?, Undo::RemoveCreated)
            }
            Err(e) => return Err(err(e)),
        };
        // Opening an existing file doesn't truncate it; the journal must be in place
        // before the first operation that can leave the contents partially written.
        journal.push((path, undo));
        match &change.before {
            Some(before) => write(&mut file, before.encode(text).as_bytes()),
            None => write(&mut file, text.as_bytes()),
        }
        .map_err(err)?;
    } else {
        let meta = fs::symlink_metadata(path).map_err(err)?;
        let undo = if meta.is_symlink() {
            Undo::RecreateLink(fs::read_link(path).map_err(err)?)
        } else {
            Undo::RecreateDeleted(fs::read(path).map_err(err)?, meta.permissions())
        };
        fs::remove_file(path).map_err(err)?;
        journal.push((path, undo));
    }
    Ok(())
}

impl Undo {
    fn restore(
        self,
        path: &Path,
        write: &mut impl FnMut(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        match self {
            Self::RemoveCreated => match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            },
            Self::RestoreWritten(bytes) => {
                let mut file = File::options().write(true).open(path)?;
                write(&mut file, &bytes)
            }
            Self::RecreateDeleted(bytes, permissions) => {
                let mut file = File::create_new(path)?;
                write(&mut file, &bytes)?;
                file.set_permissions(permissions)
            }
            Self::RecreateLink(target) => symlink_file(target, path),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Op {
    Add {
        path: String,
        text: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        to: Option<String>,
        hunks: Vec<Hunk>,
    },
}

#[derive(Debug, Default, PartialEq)]
struct Hunk {
    /// `@@ <line>` headers to find in order before the hunk.
    anchors: Vec<String>,
    old: Vec<String>,
    new: Vec<String>,
    /// `*** End of File`: the hunk ends the file.
    eof: bool,
}

impl Hunk {
    /// A context-only hunk (`@@\n <ctx>\n@@ ...`) has no edits; its role is to advance
    /// the cursor so the next hunk is anchored right after it.
    fn is_context_only(&self) -> bool {
        !self.old.is_empty() && self.old == self.new
    }
}

fn parse(patch: &str) -> Result<Vec<Op>, String> {
    let text = patch.replace("\r\n", "\n");
    let mut lines = text.lines().peekable();
    // Models sometimes wrap the patch in a fence or a heredoc; skip up to the start.
    for l in lines.by_ref() {
        if l.trim() == "*** Begin Patch" {
            break;
        }
    }
    let mut ops = Vec::new();
    let mut ended = false;
    while let Some(line) = lines.next() {
        let line = line.trim_end();
        if line == "*** End Patch" {
            ended = true;
            break;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            let mut body = Vec::new();
            while let Some(l) = lines.next_if(|l| !l.starts_with("*** ")) {
                body.push(l.strip_prefix('+').unwrap_or(l));
            }
            let mut text = body.join("\n");
            if !body.is_empty() {
                text.push('\n');
            }
            ops.push(Op::Add {
                path: path.trim().to_owned(),
                text,
            });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            ops.push(Op::Delete {
                path: path.trim().to_owned(),
            });
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            let to = lines
                .next_if(|l| l.starts_with("*** Move to: "))
                .map(|l| l["*** Move to: ".len()..].trim().to_owned());
            let mut hunks: Vec<Hunk> = Vec::new();
            let mut cur = Hunk::default();
            let flush = |cur: &mut Hunk, hunks: &mut Vec<Hunk>| {
                if !cur.old.is_empty() || !cur.new.is_empty() {
                    hunks.push(std::mem::take(cur));
                }
            };
            while let Some(l) =
                lines.next_if(|l| !l.starts_with("*** ") || l.trim_end() == "*** End of File")
            {
                if l.trim_end() == "*** End of File" {
                    cur.eof = true;
                    flush(&mut cur, &mut hunks);
                } else if let Some(anchor) = l.strip_prefix("@@") {
                    flush(&mut cur, &mut hunks);
                    let a = anchor.trim();
                    if !a.is_empty() {
                        cur.anchors.push(a.to_owned());
                    }
                } else if let Some(t) = l.strip_prefix('-') {
                    cur.old.push(t.to_owned());
                } else if let Some(t) = l.strip_prefix('+') {
                    cur.new.push(t.to_owned());
                } else {
                    // Context; a bare empty line is an empty context line.
                    let t = l.strip_prefix(' ').unwrap_or(l);
                    cur.old.push(t.to_owned());
                    cur.new.push(t.to_owned());
                }
            }
            flush(&mut cur, &mut hunks);
            if hunks.is_empty() && to.is_none() {
                return Err(format!("`*** Update File: {path}` has no changes"));
            }
            ops.push(Op::Update {
                path: path.trim().to_owned(),
                to,
                hunks,
            });
        } else {
            return Err(format!(
                "unexpected line `{line}`; each file starts with `*** Add File: `, \
                 `*** Update File: ` or `*** Delete File: `"
            ));
        }
    }
    if ops.is_empty() {
        return Err(
            "no file operations found; the patch starts with `*** Begin Patch` and \
                    lists files with `*** Update File: <path>` and similar"
                .into(),
        );
    }
    if !ended {
        tracing::debug!("patch without `*** End Patch`; applied anyway");
    }
    Ok(ops)
}

/// Find all positions of `old` in `lines` at or after `from`, using the most exact
/// comparison tier that yields at least one match: exact, then trailing whitespace
/// ignored, then indentation ignored.
fn seek_all(lines: &[String], old: &[String], from: usize, eof: bool) -> Vec<usize> {
    if old.is_empty() {
        return vec![if eof { lines.len() } else { from }];
    }
    if old.len() > lines.len() || from > lines.len() - old.len() {
        return Vec::new();
    }
    let eqs: [fn(&str, &str) -> bool; 3] = [
        |a, b| a == b,
        |a, b| a.trim_end() == b.trim_end(),
        |a, b| a.trim() == b.trim(),
    ];
    for eq in eqs {
        let fits = |i: usize| old.iter().enumerate().all(|(k, o)| eq(&lines[i + k], o));
        if eof {
            let i = lines.len() - old.len();
            if i >= from && fits(i) {
                return vec![i];
            }
        }
        let hits: Vec<usize> = (from..=lines.len() - old.len())
            .filter(|&i| fits(i))
            .collect();
        if !hits.is_empty() {
            return hits;
        }
    }
    Vec::new()
}

/// Find `old` in `lines` at or after `from`: returns the first matching start index.
fn seek(lines: &[String], old: &[String], from: usize, eof: bool) -> Option<usize> {
    seek_all(lines, old, from, eof).into_iter().next()
}

fn format_match_lines(hits: &[usize]) -> String {
    const MAX: usize = 8;
    let listed = hits
        .iter()
        .take(MAX)
        .map(|i| (i + 1).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    match hits.len().checked_sub(MAX) {
        Some(more) if more > 0 => format!("{listed} (+{more} more)"),
        _ => listed,
    }
}

fn apply_hunks(text: &str, hunks: &[Hunk], shown: &str) -> Result<String, String> {
    let trailing = text.ends_with('\n');
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut at = 0;
    let mut prev_anchored = false;
    for (n, h) in hunks.iter().enumerate() {
        let is_context_only = h.is_context_only();
        let mut header_anchored = false;
        let mut missing_anchor = None;
        let mut anchor_at = at;
        for anchor in &h.anchors {
            match lines[anchor_at.min(lines.len())..]
                .iter()
                .position(|l| l.trim() == anchor.trim())
            {
                Some(i) => {
                    anchor_at += i + 1;
                    header_anchored = true;
                }
                // The anchor is only a hint (`@@ -1,3 +1,4 @@` headers end up here too).
                None => {
                    tracing::debug!(anchor, "patch anchor not found");
                    missing_anchor = Some(anchor.as_str());
                    header_anchored = false;
                    break;
                }
            }
        }
        if header_anchored {
            at = anchor_at;
        }
        let anchored = missing_anchor.is_none() && (header_anchored || prev_anchored);
        let start = if anchored && let Some(i) = seek(&lines, &h.old, at, h.eof) {
            i
        } else {
            // Without a matched anchor (or on whole-file fallback), require a unique match
            // so duplicate contexts in different functions are never patched silently.
            // Check at/after `at` first so an earlier hunk's region cannot collide with a
            // hunk that is unique in the remainder of the file.
            let hits = if at > 0 && missing_anchor.is_none() {
                let forward = seek_all(&lines, &h.old, at, h.eof);
                if forward.is_empty() {
                    seek_all(&lines, &h.old, 0, h.eof)
                } else {
                    forward
                }
            } else {
                seek_all(&lines, &h.old, 0, h.eof)
            };
            match hits.as_slice() {
                [only] => *only,
                [] => {
                    return Err(format!(
                        "hunk {} of {shown} does not match the file: these lines were not found:\n{}\n\
                         Read the file again and copy the context lines exactly",
                        n + 1,
                        h.old.join("\n")
                    ));
                }
                many => {
                    let note = match missing_anchor {
                        Some(a) => format!(" (anchor `{a}` was not found)"),
                        None => String::new(),
                    };
                    return Err(format!(
                        "hunk {} of {shown} is ambiguous{note}: matches lines {}; \
                         add an exact `@@ <context>` header or more surrounding lines",
                        n + 1,
                        format_match_lines(many)
                    ));
                }
            }
        };
        if !is_context_only {
            let end = start + h.old.len();
            lines.splice(start..end, h.new.iter().cloned());
        }
        at = start + h.new.len();
        prev_anchored = is_context_only;
    }
    let mut out = lines.join("\n");
    if trailing || !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn plan(args: &Value, ctx: &ToolCtx) -> Result<Vec<Change>, String> {
    let ops = parse(arg_str(args, PATCH)?)?;
    let resolve = |p: &str| {
        let path = paths::resolve(&ctx.root, p);
        let shown = paths::display(&ctx.root, &path);
        (path, shown)
    };
    let mut changes: Vec<Change> = Vec::new();
    for op in ops {
        match op {
            Op::Add { path, text } => {
                let (path, shown) = resolve(&path);
                if path.exists() {
                    return Err(format!(
                        "{shown} already exists; use `*** Update File:` to change it"
                    ));
                }
                changes.push(Change {
                    path,
                    shown,
                    before: None,
                    after: Some(text),
                });
            }
            Op::Delete { path } => {
                let (path, shown) = resolve(&path);
                let before = load(ctx, &path, &shown)?;
                changes.push(Change {
                    path,
                    shown,
                    before: Some(before),
                    after: None,
                });
            }
            Op::Update { path, to, hunks } => {
                let (path, shown) = resolve(&path);
                // A second section for the same file continues from the first.
                let (before, current) = match changes.iter().position(|c| c.path == path) {
                    Some(i) => {
                        let c = changes.remove(i);
                        let cur = c
                            .after
                            .clone()
                            .ok_or_else(|| format!("{shown} is deleted earlier in the patch"))?;
                        (c.before, cur)
                    }
                    None => {
                        let f = load(ctx, &path, &shown)?;
                        let text = f.text.clone();
                        (Some(f), text)
                    }
                };
                let after = apply_hunks(&current, &hunks, &shown)?;
                match to {
                    Some(to) => {
                        let (dest, dest_shown) = resolve(&to);
                        if dest.exists() && dest != path {
                            return Err(format!("cannot move {shown}: {dest_shown} exists"));
                        }
                        changes.push(Change {
                            path: path.clone(),
                            shown,
                            before: before.clone(),
                            after: None,
                        });
                        changes.push(Change {
                            path: dest,
                            shown: dest_shown,
                            before: None,
                            after: Some(match &before {
                                Some(f) => f.encode(&after),
                                None => after,
                            }),
                        });
                    }
                    None => changes.push(Change {
                        path,
                        shown,
                        before,
                        after: Some(after),
                    }),
                }
            }
        }
    }
    Ok(changes)
}

/// The paths a patch names, for permissions, without reading any file.
fn named(args: &Value, ctx: &ToolCtx) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for op in parse(arg_str(args, PATCH)?)? {
        match op {
            Op::Add { path, .. } | Op::Delete { path } => out.push(path),
            Op::Update { path, to, .. } => {
                out.push(path);
                out.extend(to);
            }
        }
    }
    let mut paths: Vec<PathBuf> = out.iter().map(|p| paths::resolve(&ctx.root, p)).collect();
    paths.dedup();
    Ok(paths)
}

impl Tool for ApplyPatch {
    fn name(&self) -> &str {
        "apply_patch"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Mutating
    }

    fn available(&self, ctx: &ToolCtx) -> bool {
        ctx.edit_format == EditFormat::ApplyPatch
    }

    fn description(&self, _ctx: &ToolCtx) -> String {
        "Change files with a patch. The patch starts with `*** Begin Patch` and ends with \
         `*** End Patch`. Between them, each file is one section:\n\
         `*** Add File: <path>` then the new lines, each starting with `+`;\n\
         `*** Delete File: <path>`;\n\
         `*** Update File: <path>` (optionally followed by `*** Move to: <path>`), then hunks. \
         A hunk may start with `@@ <a line just above it>`, then lists lines starting with ` ` \
         (context, unchanged), `-` (removed) or `+` (added). Give about 3 lines of context \
         above and below each change, copied exactly. Paths are relative to the workspace root. \
         Read a file before the patch changes or deletes it; an unread file refuses the section."
            .into()
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "patch": { "type": "string", "description": "The whole patch, from `*** Begin Patch` to `*** End Patch`" }
            },
            "required": ["patch"]
        })
    }

    fn subject(&self, args: &Value, ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(match named(args, ctx)?.as_slice() {
            [one] => Subject::Edit(one.clone()),
            many => Subject::Edits(many.to_vec()),
        })
    }

    fn summary(&self, args: &Value, ctx: &ToolCtx) -> String {
        match named(args, ctx).as_deref() {
            Ok([one]) => format!("patch {}", paths::display(&ctx.root, one)),
            Ok(many) => format!("patch {} files", many.len()),
            Err(_) => "patch".into(),
        }
    }

    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        Ok(preview(&plan(args, ctx)?))
    }

    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        let ctx = ctx.clone();
        Box::pin(crate::registry::blocking(move || {
            plan(&args, &ctx).and_then(|changes| write(&changes, &ctx))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &Path, after: Option<&str>) -> Change {
        Change {
            path: path.to_owned(),
            shown: path.display().to_string(),
            before: path
                .exists()
                .then(|| TextFile::load(path).expect("load file")),
            after: after.map(str::to_owned),
        }
    }

    #[test]
    fn partial_write_rolls_back_both_files_byte_for_byte() {
        let root = tempfile::tempdir().expect("tempdir");
        let first = root.path().join("first.txt");
        let second = root.path().join("second.txt");
        let mixed = b"\xef\xbb\xbfone\r\ntwo\n";
        fs::write(&first, mixed).expect("write first");
        fs::write(&second, "original").expect("write second");

        let edits = [change(&first, Some("new\n")), change(&second, Some("fail"))];
        let error = apply_changes(&edits, |file, bytes| {
            if bytes == b"fail" {
                overwrite(file, b"f")?;
                return Err(io::Error::other("injected partial write"));
            }
            overwrite(file, bytes)
        })
        .expect_err("partial write fails the edit");

        assert!(
            error.contains("all file changes were rolled back"),
            "{error}"
        );
        assert_eq!(fs::read(first).expect("restored first"), mixed);
        assert_eq!(fs::read(second).expect("restored second"), b"original");
    }

    #[test]
    fn rollback_reports_failed_restorations_and_continues() {
        let root = tempfile::tempdir().expect("tempdir");
        let deleted = root.path().join("deleted.txt");
        let changed = root.path().join("changed.txt");
        let created = root.path().join("created.txt");
        fs::write(&deleted, "deleted content").expect("write deleted");
        fs::write(&changed, "original").expect("write changed");

        let edits = [
            change(&deleted, None),
            change(&changed, Some("updated")),
            change(&created, Some("fail")),
        ];
        let error = apply_changes(&edits, |file, bytes| match bytes {
            b"fail" => {
                overwrite(file, b"f")?;
                Err(io::Error::other("injected partial write"))
            }
            b"original" => Err(io::Error::other("injected restore failure")),
            _ => overwrite(file, bytes),
        })
        .expect_err("write and restoration fail");

        assert!(error.contains("rollback was incomplete"), "{error}");
        assert!(error.contains("injected partial write"), "{error}");
        assert!(
            error.contains("changed.txt: injected restore failure"),
            "{error}"
        );
        assert!(
            !created.exists(),
            "partially created file should be removed"
        );
        assert_eq!(
            fs::read(deleted).expect("restored deletion"),
            b"deleted content"
        );
    }

    #[test]
    fn failed_move_to_same_path_restores_deleted_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("moved.txt");
        fs::write(&path, "original").expect("write original");
        let edits = [
            change(&path, None),
            Change {
                path: path.clone(),
                shown: "moved.txt".into(),
                before: None,
                after: Some("fail".into()),
            },
        ];
        apply_changes(&edits, |file, bytes| {
            if bytes == b"fail" {
                overwrite(file, b"f")?;
                return Err(io::Error::other("injected partial write"));
            }
            overwrite(file, bytes)
        })
        .expect_err("same-path replacement failed");
        assert_eq!(fs::read(path).expect("restored original"), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn rollback_restores_deleted_symlink() {
        let root = tempfile::tempdir().expect("tempdir");
        let target = Path::new("target.txt");
        fs::write(root.path().join(target), "original").expect("target");
        let link = root.path().join("link.txt");
        symlink_file(target, &link).expect("link");

        let edits = [
            change(&link, None),
            change(&root.path().join("new.txt"), Some("fail")),
        ];
        apply_changes(&edits, |_, _| {
            Err(io::Error::other("injected write failure"))
        })
        .expect_err("write fails after deletion");
        assert_eq!(fs::read_link(link).expect("restored link"), target);
    }

    fn hunks(patch: &str) -> Vec<Hunk> {
        match parse(patch).expect("parses").remove(0) {
            Op::Update { hunks, .. } => hunks,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_every_section() {
        let ops = parse(
            "```\n*** Begin Patch\n*** Add File: a.txt\n+one\n+two\n*** Delete File: b.txt\n\
             *** Update File: c.txt\n*** Move to: d.txt\n@@ fn x\n ctx\n-old\n+new\n*** End Patch\n```",
        )
        .expect("parses");
        assert_eq!(
            ops[0],
            Op::Add {
                path: "a.txt".into(),
                text: "one\ntwo\n".into()
            }
        );
        assert_eq!(
            ops[1],
            Op::Delete {
                path: "b.txt".into()
            }
        );
        let Op::Update { path, to, hunks } = &ops[2] else {
            panic!("{ops:?}");
        };
        assert_eq!((path.as_str(), to.as_deref()), ("c.txt", Some("d.txt")));
        assert_eq!(hunks[0].anchors, ["fn x"]);
        assert_eq!(hunks[0].old, ["ctx", "old"]);
        assert_eq!(hunks[0].new, ["ctx", "new"]);
    }

    #[test]
    fn applies_hunks_in_order_with_fuzz() {
        let file = "fn a() {\n    x();\n}\n\nfn b() {\n    x();\n}\n";
        // The second `x();` is meant: the anchor puts the search after `fn b`.
        let h = hunks(
            "*** Begin Patch\n*** Update File: f\n@@ fn b() {\n-    x();\n+    y();\n*** End Patch",
        );
        assert_eq!(
            apply_hunks(file, &h, "f").expect("applies"),
            "fn a() {\n    x();\n}\n\nfn b() {\n    y();\n}\n"
        );
        // Indentation differs: still found.
        let h =
            hunks("*** Begin Patch\n*** Update File: f\n fn a() {\n-x();\n+z();\n*** End Patch");
        assert!(apply_hunks(file, &h, "f").expect("fuzzy").contains("z();"));
        let h = hunks("*** Begin Patch\n*** Update File: f\n-missing\n+x\n*** End Patch");
        let err = apply_hunks(file, &h, "f").expect_err("no match");
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn end_of_file_hunk_appends() {
        let h = hunks("*** Begin Patch\n*** Update File: f\n+last\n*** End of File\n*** End Patch");
        assert_eq!(apply_hunks("a\nb\n", &h, "f").expect("ok"), "a\nb\nlast\n");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("just some text").is_err());
        assert!(parse("*** Begin Patch\nhello\n*** End Patch").is_err());
    }

    #[test]
    fn rejects_ambiguous_hunk_when_anchor_is_missing_or_not_found() {
        let file = "fn a() {\n    x();\n}\n\nfn b() {\n    x();\n}\n";
        let missing =
            hunks("*** Begin Patch\n*** Update File: f\n@@\n-    x();\n+    y();\n*** End Patch");
        let err = apply_hunks(file, &missing, "f").expect_err("ambiguous without anchor");
        assert!(err.contains("ambiguous") && err.contains("2, 6"), "{err}");

        let wrong_anchor = hunks(
            "*** Begin Patch\n*** Update File: f\n@@ fn missing() {\n-    x();\n+    y();\n*** End Patch",
        );
        let err = apply_hunks(file, &wrong_anchor, "f").expect_err("ambiguous on missing anchor");
        assert!(
            err.contains("ambiguous") && err.contains("fn missing() {") && err.contains("2, 6"),
            "{err}"
        );
    }

    #[test]
    fn context_only_hunks_anchor_the_following_hunk() {
        let file = "\
enum A {
    One,
}

pub enum WriteScope {
    User,
}

enum B {
    Two,
}
";
        let patch = "\
*** Begin Patch
*** Update File: f
@@
 pub enum WriteScope {
@@
 }
 
+pub enum CompatKind {
+    Skills,
+}
+
*** End Patch";
        let out = apply_hunks(file, &hunks(patch), "f").expect("anchored by context-only hunk");
        assert_eq!(
            out,
            "\
enum A {
    One,
}

pub enum WriteScope {
    User,
}

pub enum CompatKind {
    Skills,
}

enum B {
    Two,
}
"
        );

        // Multi-line and chained context-only hunks narrow sequentially.
        let nested = "\
impl A {
    fn save(&self) {
        x();
    }
}

impl B {
    fn save(&self) {
        x();
    }
}
";
        let multi = "\
*** Begin Patch
*** Update File: f
@@
 impl B {
     fn save(&self) {
@@
-        x();
+        y();
*** End Patch";
        let out = apply_hunks(nested, &hunks(multi), "f").expect("multi-line context anchor");
        assert!(out.contains("impl A {\n    fn save(&self) {\n        x();"));
        assert!(out.contains("impl B {\n    fn save(&self) {\n        y();"));

        let chained = "\
*** Begin Patch
*** Update File: f
@@
 impl B {
@@
     fn save(&self) {
@@
-        x();
+        z();
*** End Patch";
        let out = apply_hunks(nested, &hunks(chained), "f").expect("chained context anchors");
        assert!(out.contains("impl A {\n    fn save(&self) {\n        x();"));
        assert!(out.contains("impl B {\n    fn save(&self) {\n        z();"));
    }

    #[test]
    fn rejects_ambiguous_context_only_hunk_and_missing_explicit_anchor_after_context_hunk() {
        let file = "\
impl A {
    fn save(&self) {
        x();
    }
}

impl B {
    fn save(&self) {
        x();
    }
}
";
        let ambiguous_ctx = "\
*** Begin Patch
*** Update File: f
@@
     fn save(&self) {
@@
-        x();
+        y();
*** End Patch";
        let err =
            apply_hunks(file, &hunks(ambiguous_ctx), "f").expect_err("ambiguous context-only hunk");
        assert!(err.contains("hunk 1") && err.contains("2, 8"), "{err}");

        let bad_explicit = "\
*** Begin Patch
*** Update File: f
@@
 impl B {
@@ fn missing() {
-        x();
+        y();
*** End Patch";
        let err = apply_hunks(file, &hunks(bad_explicit), "f")
            .expect_err("failed explicit anchor must not trust prior context hunk");
        assert!(
            err.contains("ambiguous") && err.contains("fn missing() {"),
            "{err}"
        );
    }

    #[test]
    fn stacked_anchor_headers_narrow_in_order() {
        let file = "\
impl A {
    fn new() {
        x();
    }
}

impl B {
    fn new() {
        x();
    }
}
";
        let stacked = "\
*** Begin Patch
*** Update File: f
@@ impl B {
@@ fn new() {
-        x();
+        y();
*** End Patch";
        let out = apply_hunks(file, &hunks(stacked), "f").expect("stacked anchors");
        assert!(out.contains("impl A {\n    fn new() {\n        x();"));
        assert!(out.contains("impl B {\n    fn new() {\n        y();"));

        // A bare `@@` right after `@@ <ctx>` must not discard the anchor.
        let with_bare = "\
*** Begin Patch
*** Update File: f
@@ impl B {
@@
-        x();
+        z();
*** End Patch";
        let out = apply_hunks(file, &hunks(with_bare), "f").expect("anchor survives bare @@");
        assert!(out.contains("impl A {\n    fn new() {\n        x();"));
        assert!(out.contains("impl B {\n    fn new() {\n        z();"));

        // If the second anchor in a stack is missing, do not silently patch after the first.
        let half_missing = "\
*** Begin Patch
*** Update File: f
@@ impl A {
@@ fn missing() {
-        x();
+        y();
*** End Patch";
        let err = apply_hunks(file, &hunks(half_missing), "f")
            .expect_err("missing second stacked anchor");
        assert!(
            err.contains("ambiguous") && err.contains("fn missing() {"),
            "{err}"
        );
    }

    #[test]
    fn subsequent_unanchored_hunk_prefers_unique_match_after_cursor() {
        let file = "\
fn a() {
    x();
}

fn b() {
    first();
    x();
}
";
        let patch = "\
*** Begin Patch
*** Update File: f
@@
-    first();
+    second();
@@
-    x();
+    y();
*** End Patch";
        let out = apply_hunks(file, &hunks(patch), "f").expect("unique match after cursor");
        assert!(out.contains("fn a() {\n    x();\n}"));
        assert!(out.contains("fn b() {\n    second();\n    y();\n}"));

        // Multiple matches remaining after `at` are still rejected as ambiguous.
        let dup_after = "\
fn a() {
    first();
}

fn b() {
    x();
}

fn c() {
    x();
}
";
        let err = apply_hunks(dup_after, &hunks(patch), "f")
            .expect_err("multiple matches after cursor stay ambiguous");
        assert!(err.contains("ambiguous") && err.contains("6, 10"), "{err}");
    }

    #[test]
    fn ambiguity_error_caps_listed_lines() {
        let file = "}\n".repeat(12);
        let patch = "*** Begin Patch\n*** Update File: f\n@@\n-}\n+};\n*** End Patch";
        let err = apply_hunks(&file, &hunks(patch), "f").expect_err("ambiguous");
        assert!(
            err.contains("1, 2, 3, 4, 5, 6, 7, 8 (+4 more)"),
            "expected capped list: {err}"
        );
    }
}
