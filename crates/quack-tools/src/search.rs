//! `list_dir`, `glob` and `grep`. All respect .gitignore and skip `.git`.

use std::borrow::Cow;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use quack_protocol::ApprovalRequest;
use serde_json::{Value, json};

use crate::paths;
use crate::registry::{
    Subject, Tool, ToolCtx, ToolKind, ToolOutput, arg_str, blocking, opt_bool, opt_str, opt_u64,
};
use crate::text::looks_binary;

const MAX_LIST: usize = 400;
const MAX_GLOB: usize = 200;
const MAX_GREP: usize = 200;
const MAX_GREP_LINE: usize = 300;
const MAX_GREP_FILE_MIB: u64 = 5;
const MAX_GREP_FILE: u64 = MAX_GREP_FILE_MIB * 1024 * 1024;
const PATH: &[&str] = &["path", "dir", "directory"];
const GLOB_PATTERN: &[&str] = &["pattern", "glob"];
const GREP_PATTERN: &[&str] = &["pattern", "regex", "query"];
const GREP_FILTER: &[&str] = &["glob", "include"];

pub(crate) fn walker(root: &Path, max_depth: Option<usize>) -> ignore::Walk {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(max_depth)
        .sort_by_file_path(Path::cmp)
        .filter_entry(|e| e.file_name() != ".git")
        .build()
}

/// Relative file paths in `root`, sorted, respecting `.gitignore` and skipping `.git`,
/// with `/` separators on every OS (for `@file` completion).
pub fn workspace_files(root: &Path, limit: usize) -> Vec<String> {
    let mut files = Vec::new();
    for entry in walker(root, Some(8)).flatten() {
        if files.len() >= limit {
            break;
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if let Ok(rel) = entry.path().strip_prefix(root) {
            let shown = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if !shown.is_empty() {
                files.push(shown);
            }
        }
    }
    files
}

fn base(args: &Value, ctx: &ToolCtx) -> PathBuf {
    opt_str(args, PATH).map_or_else(|| ctx.root.clone(), |p| paths::resolve(&ctx.root, p))
}

fn search_metadata(root: &Path, path: &Path) -> Result<Metadata, String> {
    std::fs::metadata(path).map_err(|e| {
        let shown = paths::display(root, path);
        format!("Cannot search `{shown}`: {e} · check that `path` exists and is accessible")
    })
}

fn search_files(dir: &Path) -> impl Iterator<Item = Result<PathBuf, ignore::Error>> {
    walker(dir, None).filter_map(|entry| match entry {
        Ok(e) if e.file_type().is_some_and(|t| t.is_file()) => Some(Ok(e.into_path())),
        Ok(_) => None,
        Err(e) => Some(Err(e)),
    })
}

#[derive(Default)]
struct SearchSkips {
    traversal_errors: usize,
    unreadable: usize,
    oversized: usize,
}

impl SearchSkips {
    fn warning(&self) -> Option<String> {
        let mut reasons = Vec::new();
        if self.traversal_errors > 0 {
            reasons.push(format!("traversal errors: {}", self.traversal_errors));
        }
        if self.unreadable > 0 {
            reasons.push(format!("unreadable files: {}", self.unreadable));
        }
        if self.oversized > 0 {
            reasons.push(format!(
                "files over {MAX_GREP_FILE_MIB} MiB: {}",
                self.oversized
            ));
        }
        (!reasons.is_empty()).then(|| format!("Search incomplete ({})", reasons.join(", ")))
    }
}

fn read_preview(name: String, args: &Value) -> Result<ApprovalRequest, String> {
    Ok(ApprovalRequest::Tool {
        name,
        arguments: args.to_string(),
    })
}

// ---------------------------------------------------------------- list_dir

#[derive(Debug)]
pub struct ListDir;

impl Tool for ListDir {
    fn name(&self) -> &str {
        "list_dir"
    }
    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }
    fn description(&self, _ctx: &ToolCtx) -> String {
        "List a directory as an indented tree (default depth 2). Respects .gitignore.".into()
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory; default is the workspace root" },
                "depth": { "type": "integer", "description": "How many levels to show (1-5, default 2)" }
            }
        })
    }
    fn subject(&self, args: &Value, ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Read(base(args, ctx)))
    }
    fn summary(&self, args: &Value, ctx: &ToolCtx) -> String {
        format!("list {}", paths::display(&ctx.root, &base(args, ctx)))
    }
    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        read_preview(self.summary(args, ctx), args)
    }
    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        let dir = base(&args, ctx);
        let root = ctx.root.clone();
        let depth = usize::try_from(
            opt_u64(&args, &["depth", "max_depth"])
                .unwrap_or(2)
                .clamp(1, 5),
        )
        .unwrap_or(2);
        Box::pin(blocking(move || {
            let shown = paths::display(&root, &dir);
            if !dir.is_dir() {
                return Err(format!("{shown} is not a directory"));
            }
            let mut out = format!("{shown}/\n");
            let mut n = 0;
            let mut more = 0;
            for entry in walker(&dir, Some(depth)).flatten() {
                if entry.depth() == 0 {
                    continue;
                }
                if n >= MAX_LIST {
                    more += 1;
                    continue;
                }
                n += 1;
                let name = entry.file_name().to_string_lossy();
                let slash = if entry.file_type().is_some_and(|t| t.is_dir()) {
                    "/"
                } else {
                    ""
                };
                out.push_str(&format!("{}{name}{slash}\n", "  ".repeat(entry.depth())));
            }
            if more > 0 {
                out.push_str(&format!("… {more} more entries; list a subdirectory\n"));
            }
            Ok(ToolOutput::ok(out, format!("{n} entries")))
        }))
    }
}

// ---------------------------------------------------------------- glob

#[derive(Debug)]
pub struct Glob;

impl Tool for Glob {
    fn name(&self) -> &str {
        "glob"
    }
    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }
    fn description(&self, _ctx: &ToolCtx) -> String {
        "Find files by glob pattern, e.g. `**/*.rs` or `src/**/test_*.py`. Respects .gitignore."
            .into()
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern, relative to `path`" },
                "path": { "type": "string", "description": "Directory to search; default is the workspace root" }
            },
            "required": ["pattern"]
        })
    }
    fn subject(&self, args: &Value, ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Read(base(args, ctx)))
    }
    fn summary(&self, args: &Value, ctx: &ToolCtx) -> String {
        let Ok(pattern) = arg_str(args, GLOB_PATTERN) else {
            return "glob".into();
        };
        let path = paths::display(&ctx.root, &base(args, ctx));
        format!("glob `{pattern}` in {path}")
    }
    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        read_preview(self.summary(args, ctx), args)
    }
    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        let dir = base(&args, ctx);
        let root = ctx.root.clone();
        Box::pin(blocking(move || {
            if !search_metadata(&root, &dir)?.is_dir() {
                let shown = paths::display(&root, &dir);
                return Err(format!(
                    "`{shown}` is not a directory · choose a directory to search"
                ));
            }
            let pattern = arg_str(&args, GLOB_PATTERN)?;
            // A bare `*.rs` means "anywhere", as models usually intend.
            let pattern = if pattern.contains('/') {
                pattern.to_owned()
            } else {
                format!("**/{pattern}")
            };
            let matcher = globset::GlobBuilder::new(&pattern)
                .literal_separator(true)
                .build()
                .map_err(|e| format!("invalid glob `{pattern}`: {e}"))?
                .compile_matcher();
            let mut hits = Vec::new();
            let mut total = 0;
            let mut skipped = SearchSkips::default();
            for path in search_files(&dir) {
                let Ok(path) = path else {
                    skipped.traversal_errors += 1;
                    continue;
                };
                let rel = path.strip_prefix(&dir).unwrap_or(&path);
                if matcher.is_match(rel) {
                    total += 1;
                    if hits.len() < MAX_GLOB {
                        hits.push(paths::display(&root, &path));
                    }
                }
            }
            let warning = skipped.warning();
            if hits.is_empty() {
                return Ok(match warning {
                    Some(warning) => ToolOutput::ok(
                        format!("No files matched in searched paths.\n{warning}"),
                        "search incomplete",
                    ),
                    None => ToolOutput::ok("No files matched.", "no matches"),
                });
            }
            let mut out = hits.join("\n");
            if total > hits.len() {
                out.push_str(&format!(
                    "\n… {} more; narrow the pattern",
                    total - hits.len()
                ));
            }
            if let Some(warning) = warning {
                out.push('\n');
                out.push_str(&warning);
            }
            Ok(ToolOutput::ok(out, format!("{total} files")))
        }))
    }
}

// ---------------------------------------------------------------- grep

fn line_excerpt<'a>(line: &'a str, matcher: Option<&regex::Regex>) -> Cow<'a, str> {
    if line.len() <= MAX_GREP_LINE {
        return Cow::Borrowed(line);
    }
    let len = line.chars().count();
    if len <= MAX_GREP_LINE {
        return Cow::Borrowed(line);
    }
    let start = matcher.and_then(|re| re.find(line)).map_or(0, |hit| {
        let offset = line[..hit.start()].chars().count();
        let padding = MAX_GREP_LINE.saturating_sub(hit.as_str().chars().count()) / 2;
        offset.saturating_sub(padding).min(len - MAX_GREP_LINE)
    });
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(line.chars().skip(start).take(MAX_GREP_LINE));
    if start + MAX_GREP_LINE < len {
        excerpt.push('…');
    }
    Cow::Owned(excerpt)
}

#[derive(Debug)]
pub struct Grep;

impl Tool for Grep {
    fn name(&self) -> &str {
        "grep"
    }
    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }
    fn description(&self, ctx: &ToolCtx) -> String {
        let shape = if ctx.hashline() {
            "`path:line: text` for each match, under a `[path#tag]` header per file whose tag \
             edit_hashline takes (read clipped lines before editing them)"
        } else {
            "`path:line: text` for each match"
        };
        format!(
            "Search file contents with a regular expression (Rust regex syntax). Returns \
             {shape} (`output_mode: \"content\"`, default), matching file paths only \
             (`\"files\"`), or match counts per file (`\"count\"`). Use `glob` to limit the \
             files searched (e.g. `*.rs`), `context` for surrounding lines, and `limit` to cap \
             results. For exact text instead of regex, pass `{{\"pattern\":\"foo.bar()\",\"literal\":true}}`. \
             Skips binary files and files over {MAX_GREP_FILE_MIB} MiB."
        )
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Regular expression, or exact text if literal is true" },
                "literal": { "type": "boolean", "description": "Treat pattern as exact text instead of a regex (default false)" },
                "path": { "type": "string", "description": "File or directory; default is the workspace root" },
                "glob": { "type": "string", "description": "Only search files matching this glob" },
                "case_insensitive": { "type": "boolean" },
                "output_mode": {
                    "type": "string",
                    "enum": ["content", "files", "count"],
                    "description": "`content` (default: matching lines), `files` (matching paths only), or `count` (matches per file)"
                },
                "context": { "type": "integer", "description": "Context lines before and after each match (content mode, max 10)" },
                "limit": { "type": "integer", "description": "Maximum matches (or files in files/count mode) to return" }
            },
            "required": ["pattern"]
        })
    }
    fn subject(&self, args: &Value, ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Read(base(args, ctx)))
    }
    fn summary(&self, args: &Value, ctx: &ToolCtx) -> String {
        let Ok(pattern) = arg_str(args, GREP_PATTERN) else {
            return "grep".into();
        };
        let path = paths::display(&ctx.root, &base(args, ctx));
        match opt_str(args, GREP_FILTER) {
            Some(glob) => format!("grep `{pattern}` in {path} · files matching `{glob}`"),
            None => format!("grep `{pattern}` in {path}"),
        }
    }
    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        read_preview(self.summary(args, ctx), args)
    }
    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        let dir = base(&args, ctx);
        let root = ctx.root.clone();
        // With hashline edits, each file's matches carry its tag: models edit straight
        // from grep output, and without a tag they invent one.
        let reads = ctx.hashline().then(|| ctx.reads.clone());
        Box::pin(blocking(move || {
            let pattern = arg_str(&args, GREP_PATTERN)?;
            let pattern = if opt_bool(&args, &["literal"]) {
                Cow::Owned(regex::escape(pattern))
            } else {
                Cow::Borrowed(pattern)
            };
            let re = regex::RegexBuilder::new(&pattern)
                .case_insensitive(opt_bool(&args, &["case_insensitive", "ignore_case", "-i"]))
                .build()
                .map_err(|e| format!("invalid regex: {e}"))?;
            let filter = opt_str(&args, GREP_FILTER)
                .map(|g| {
                    let g = if g.contains('/') {
                        g.to_owned()
                    } else {
                        format!("**/{g}")
                    };
                    globset::Glob::new(&g)
                        .map(|g| g.compile_matcher())
                        .map_err(|e| format!("invalid glob: {e}"))
                })
                .transpose()?;
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Mode {
                Content,
                Files,
                Count,
            }
            let mode = match opt_str(&args, &["output_mode", "mode"])
                .unwrap_or("content")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "content" | "lines" | "" => Mode::Content,
                "files" | "files_with_matches" | "paths" => Mode::Files,
                "count" | "counts" => Mode::Count,
                other => {
                    return Err(format!(
                        "invalid output_mode `{other}`; use `content`, `files`, or `count`"
                    ));
                }
            };
            let context =
                usize::try_from(opt_u64(&args, &["context", "context_lines", "C"]).unwrap_or(0))
                    .unwrap_or(0)
                    .min(10);
            let limit = usize::try_from(
                opt_u64(&args, &["limit", "max_results", "head_limit"]).unwrap_or(MAX_GREP as u64),
            )
            .unwrap_or(MAX_GREP)
            .clamp(1, MAX_GREP);
            let mut out = String::new();
            let mut matches = 0;
            let mut files = 0;
            let mut skipped = SearchSkips::default();
            let meta = search_metadata(&root, &dir)?;
            let entries: Box<dyn Iterator<Item = Result<PathBuf, ignore::Error>>> =
                if meta.is_file() {
                    Box::new(std::iter::once(Ok(dir.clone())))
                } else if meta.is_dir() {
                    Box::new(search_files(&dir))
                } else {
                    let shown = paths::display(&root, &dir);
                    return Err(format!(
                        "`{shown}` is not a file or directory · choose a path to search"
                    ));
                };
            for path in entries {
                let Ok(path) = path else {
                    skipped.traversal_errors += 1;
                    continue;
                };
                if filter
                    .as_ref()
                    .is_some_and(|f| !f.is_match(path.strip_prefix(&dir).unwrap_or(&path)))
                {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(&path) else {
                    skipped.unreadable += 1;
                    continue;
                };
                if meta.len() > MAX_GREP_FILE {
                    skipped.oversized += 1;
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    skipped.unreadable += 1;
                    continue;
                };
                if looks_binary(&bytes) {
                    continue;
                }
                // Decode once: when the edit tools would load the file (valid UTF-8),
                // the lossy decode yields the same text, and the tag matches what they saw.
                let (text, tagged) = match crate::text::TextFile::from_bytes(&bytes) {
                    Some(file) => {
                        let tag = crate::hashline::file_tag(&file.text);
                        (file.text, reads.as_ref().map(|reads| (reads, tag)))
                    }
                    None => (String::from_utf8_lossy(&bytes).into_owned(), None),
                };
                let shown_path = paths::display(&root, &path);
                let lines: Vec<&str> = text.lines().collect();
                match mode {
                    Mode::Files => {
                        if lines.iter().any(|l| re.is_match(l)) {
                            files += 1;
                            matches += 1;
                            if files <= limit {
                                out.push_str(&format!("{shown_path}\n"));
                            }
                        }
                    }
                    Mode::Count => {
                        let count = lines.iter().filter(|l| re.is_match(l)).count();
                        if count > 0 {
                            files += 1;
                            matches += count;
                            if files <= limit {
                                out.push_str(&format!("{shown_path}: {count}\n"));
                            }
                        }
                    }
                    Mode::Content => {
                        let hit_indices: Vec<usize> = lines
                            .iter()
                            .enumerate()
                            .filter_map(|(i, l)| re.is_match(l).then_some(i))
                            .collect();
                        if hit_indices.is_empty() {
                            continue;
                        }
                        files += 1;
                        let mut printed_header = false;
                        let mut last_printed: Option<usize> = None;
                        for (pos, &hit) in hit_indices.iter().enumerate() {
                            matches += 1;
                            if matches > limit {
                                continue;
                            }
                            if !printed_header {
                                printed_header = true;
                                if let Some((reads, tag)) = &tagged {
                                    out.push_str(&crate::hashline::header(&shown_path, tag));
                                    out.push('\n');
                                    reads.saw_outline(&path, tag, &text);
                                }
                            }
                            let start = hit.saturating_sub(context);
                            let end = (hit + context).min(lines.len().saturating_sub(1));
                            let next_hit = hit_indices.get(pos + 1).copied();
                            let from = match last_printed {
                                Some(prev) if start <= prev + 1 => prev + 1,
                                Some(_) if context > 0 => {
                                    out.push_str("--\n");
                                    start
                                }
                                _ => start,
                            };
                            for (line_idx, line_text) in
                                lines.iter().enumerate().take(end + 1).skip(from)
                            {
                                // Stop before a subsequent match so it prints with its own match marker.
                                if line_idx > hit && next_hit.is_some_and(|nh| line_idx >= nh) {
                                    break;
                                }
                                let excerpt =
                                    line_excerpt(line_text, (line_idx == hit).then_some(&re));
                                if matches!(excerpt, Cow::Borrowed(_))
                                    && let Some((reads, tag)) = &tagged
                                {
                                    reads.saw(&path, tag, &text, (line_idx + 1, line_idx + 1));
                                }
                                let sep = if line_idx == hit { ':' } else { '-' };
                                out.push_str(&format!(
                                    "{shown_path}{sep}{}{sep} {excerpt}\n",
                                    line_idx + 1,
                                ));
                                last_printed = Some(line_idx);
                            }
                        }
                    }
                }
            }
            let warning = skipped.warning();
            if matches == 0 {
                return Ok(match warning {
                    Some(warning) => ToolOutput::ok(
                        format!("No matches in searched files.\n{warning}"),
                        "search incomplete",
                    ),
                    None => ToolOutput::ok("No matches.", "no matches"),
                });
            }
            match mode {
                Mode::Files | Mode::Count => {
                    if files > limit {
                        out.push_str(&format!(
                            "… {} more files; narrow the pattern or path\n",
                            files - limit
                        ));
                    }
                }
                Mode::Content => {
                    if matches > limit {
                        out.push_str(&format!(
                            "… {} more matches; narrow the pattern or path\n",
                            matches - limit
                        ));
                    }
                }
            }
            if let Some(warning) = warning {
                out.push_str(&warning);
                out.push('\n');
            }
            Ok(ToolOutput::ok(
                out,
                format!("{matches} matches in {files} files"),
            ))
        }))
    }
}
