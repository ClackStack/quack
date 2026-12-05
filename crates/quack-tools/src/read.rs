//! `read`: a file or a line range, line-numbered.

use std::fmt::Write as _;

use futures::future::BoxFuture;
use quack_protocol::ApprovalRequest;
use serde_json::{Value, json};

use crate::paths;
use crate::registry::{Subject, Tool, ToolCtx, ToolKind, ToolOutput, arg_str, opt_str, opt_u64};
use crate::text::{MAX_EDIT_BYTES, TextFile, io_msg, looks_binary};

const DEFAULT_LIMIT: usize = 500;
const MAX_LINE_CHARS: usize = 2000;
/// Cap on rendered line content returned by one `read` call (~18k tokens). Stops on a
/// line boundary so pagination and hashline line tracking stay exact while preventing a
/// single wide or high-`limit` read from filling the context window.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_READ_BYTES: u64 = MAX_EDIT_BYTES;
const LINE_TRUNCATED: &str = "… [line truncated]";
const PATH: &[&str] = &["path", "file_path", "filename", "file"];
const OFFSET: &[&str] = &["offset", "start_line"];
const SYMBOL: &[&str] = &["symbol", "name"];

#[derive(Debug)]
pub struct Read;

impl Tool for Read {
    fn name(&self) -> &str {
        "read"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }

    fn description(&self, ctx: &ToolCtx) -> String {
        let outline = if ctx.outline_above > 0 && cfg!(feature = "lang-common") {
            " A large source file read without a range comes back as its outline; then read \
             the lines you need, or pass `symbol` (a function or type name, `Type::method` for \
             one inside another) to read just that definition."
        } else {
            ""
        };
        let prefix = if ctx.hashline() {
            "their line numbers, under a `[path#tag]` header whose tag edit_hashline takes"
        } else {
            "their line numbers"
        };
        format!(
            "Read a text file. Returns lines prefixed with {prefix}. \
             Reads up to {DEFAULT_LIMIT} lines by default; use `offset` (1-based line) and `limit` \
             for large files.{outline} Read a file before editing it."
        )
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "File path, relative to the workspace root or absolute" },
                "offset": { "type": "integer", "description": "First line to read, 1-based" },
                "limit": { "type": "integer", "description": "Maximum number of lines" },
                "symbol": { "type": "string", "description": "Read only this definition, e.g. `parse` or `Parser::parse`" }
            },
            "required": ["path"]
        })
    }

    fn subject(&self, args: &Value, ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Read(paths::resolve(
            &ctx.root,
            arg_str(args, PATH)?,
        )))
    }

    fn summary(&self, args: &Value, ctx: &ToolCtx) -> String {
        let Ok(path) = arg_str(args, PATH) else {
            return "read".into();
        };
        let path = paths::display(&ctx.root, &paths::resolve(&ctx.root, path));
        if let Some(symbol) = opt_str(args, SYMBOL) {
            return format!("read {path} · definition `{symbol}`");
        }
        match opt_u64(args, OFFSET) {
            Some(o) => format!("read {path}:{o}"),
            None => format!("read {path}"),
        }
    }

    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        Ok(ApprovalRequest::Tool {
            name: self.summary(args, ctx),
            arguments: args.to_string(),
        })
    }

    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        let ctx = ctx.clone();
        Box::pin(async move {
            if let Some(bridge) = ctx.client_bridge.clone()
                && let Ok(raw_path) = arg_str(&args, PATH)
            {
                let path = paths::resolve(&ctx.root, raw_path);
                if !path.is_dir()
                    && let Some(res) = bridge.read_text_file(&path).await
                {
                    return match res {
                        Ok(content) => {
                            let bytes = content.into_bytes();
                            crate::registry::blocking(move || {
                                render_bytes(&args, &ctx, path, bytes)
                            })
                            .await
                        }
                        Err(e) => ToolOutput::error(e),
                    };
                }
            }
            crate::registry::blocking(move || read(&args, &ctx)).await
        })
    }
}

fn read(args: &Value, ctx: &ToolCtx) -> Result<ToolOutput, String> {
    let path = paths::resolve(&ctx.root, arg_str(args, PATH)?);
    let shown = paths::display(&ctx.root, &path);
    if path.is_dir() {
        return Err(format!("{shown} is a directory; use list_dir"));
    }
    let meta = std::fs::metadata(&path).map_err(|e| io_msg(&path, &e))?;
    if meta.len() > MAX_READ_BYTES {
        return Err(format!(
            "{shown} is {} bytes, above the {MAX_READ_BYTES}-byte read limit; use grep to search it",
            meta.len()
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| io_msg(&path, &e))?;
    render_bytes(args, ctx, path, bytes)
}

fn render_bytes(
    args: &Value,
    ctx: &ToolCtx,
    path: std::path::PathBuf,
    bytes: Vec<u8>,
) -> Result<ToolOutput, String> {
    let shown = paths::display(&ctx.root, &path);
    if looks_binary(&bytes) {
        return Err(format!("{shown} is a binary file ({} bytes)", bytes.len()));
    }
    let file = TextFile::from_bytes(&bytes).ok_or_else(|| format!("{shown} is not UTF-8 text"))?;
    ctx.reads.record(&path);

    let lines: Vec<&str> = file.text.lines().collect();
    let total = lines.len();
    let start = opt_u64(args, OFFSET);
    let length = opt_u64(args, &["limit"]);
    let ranged = start.is_some() || length.is_some();
    let (mut offset, mut limit) = (
        usize::try_from(start.unwrap_or(1).max(1)).unwrap_or(1),
        usize::try_from(length.unwrap_or(DEFAULT_LIMIT as u64).max(1)).unwrap_or(DEFAULT_LIMIT),
    );
    if let Some(symbol) = opt_str(args, SYMBOL) {
        let o = ctx
            .grammars
            .outline(&path, &file.text)
            .ok_or_else(|| format!("no outline for {shown}; read it with offset/limit"))?;
        let s = o.find(symbol).ok_or_else(|| {
            format!("no definition `{symbol}` in {shown}; `index` lists what is there")
        })?;
        (offset, limit) = (s.start, s.end - s.start + 1);
    } else if !ranged
        && ctx.outline_above > 0
        && file.text.len() > ctx.outline_above
        && let Some(o) = ctx
            .grammars
            .outline(&path, &file.text)
            .filter(|o| !o.symbols.is_empty())
    {
        if ctx.hashline() {
            let tag = crate::hashline::file_tag(&file.text);
            ctx.reads.saw_outline(&path, &tag, &file.text);
        }
        let tokens = file.text.len() * 2 / 7;
        let mut out = o.render(&shown);
        out.push_str(&format!(
            "\n({shown} is about {tokens} tokens, so this is its outline. Read the lines you \
             need with offset/limit, or one definition with `symbol`.)\n"
        ));
        return Ok(ToolOutput::ok(
            out,
            format!("outline, {} definitions", o.symbols.len()),
        ));
    }
    if total == 0 {
        let mut out = format!("({shown} is empty)");
        if ctx.hashline() {
            let tag = crate::hashline::file_tag(&file.text);
            ctx.reads.saw(&path, &tag, &file.text, (0, 0));
            out = format!("{}\n{out}", crate::hashline::header(&shown, &tag));
        }
        return Ok(ToolOutput::ok(out, "empty file"));
    }
    if offset > total {
        return Err(format!(
            "offset {offset} is past the end of {shown} ({total} lines)"
        ));
    }
    let requested_end = (offset - 1).saturating_add(limit).min(total);
    let mut out = String::new();
    let (end, capped, truncated_first) = if ctx.hashline() {
        // Long lines stay whole up to the per-read byte cap: an edit replaces them whole.
        let tag = crate::hashline::file_tag(&file.text);
        out.push_str(&crate::hashline::header(&shown, &tag));
        out.push('\n');
        let (end, capped, truncated_first) =
            hashline_range(&lines, offset - 1, requested_end, MAX_OUTPUT_BYTES);
        if truncated_first {
            // Even the first line exceeded MAX_OUTPUT_BYTES; clip it without marking the
            // line as shown so `edit_hashline` still guards against blind edits.
            ctx.reads.saw_outline(&path, &tag, &file.text);
            let width = digits(offset).max(4);
            let budget = MAX_OUTPUT_BYTES.saturating_sub(width + 2 + LINE_TRUNCATED.len());
            let line = lines[offset - 1];
            let cut = line.floor_char_boundary(budget);
            let _ = writeln!(out, "{offset:>width$}\t{}{LINE_TRUNCATED}", &line[..cut]);
        } else {
            ctx.reads.saw(&path, &tag, &file.text, (offset, end));
            out.push_str(&crate::hashline::numbered(&lines, offset - 1, end));
        }
        (end, capped, truncated_first)
    } else {
        let width = digits(requested_end).max(4);
        let mut end = offset - 1;
        let mut capped = false;
        for (i, line) in lines[offset - 1..requested_end].iter().enumerate() {
            let n = offset + i;
            let before = out.len();
            let _ = write!(out, "{n:>width$}\t");
            if line.len() > MAX_LINE_CHARS && line.chars().count() > MAX_LINE_CHARS {
                for ch in line.chars().take(MAX_LINE_CHARS) {
                    out.push(ch);
                }
                out.push_str(LINE_TRUNCATED);
                out.push('\n');
            } else {
                out.push_str(line);
                out.push('\n');
            }
            if i > 0 && out.len() > MAX_OUTPUT_BYTES {
                out.truncate(before);
                capped = true;
                break;
            }
            end = n;
        }
        (end, capped, false)
    };
    if capped {
        let kib = MAX_OUTPUT_BYTES / 1024;
        if truncated_first {
            out.push_str(&format!(
                "\n(lines {offset}-{end} of {total}; output capped at {kib} KiB — line {offset} \
                 was truncated; use grep to search or offset/limit to read later lines)\n"
            ));
        } else {
            out.push_str(&format!(
                "\n(lines {offset}-{end} of {total}; output capped at {kib} KiB — use \
                 offset/limit or grep to narrow the read)\n"
            ));
        }
    } else if offset > 1 || end < total {
        out.push_str(&format!(
            "\n(lines {offset}-{end} of {total}; use offset/limit to read more)\n"
        ));
    }
    let summary = if capped {
        format!(
            "lines {offset}-{end} of {total} (capped at {} KiB)",
            MAX_OUTPUT_BYTES / 1024
        )
    } else {
        format!("lines {offset}-{end} of {total}")
    };
    Ok(ToolOutput::ok(out, summary))
}

fn digits(n: usize) -> usize {
    n.checked_ilog10().map_or(1, |d| d as usize + 1)
}

/// Find the 1-based inclusive end line (`<= requested_to`) whose `hashline::numbered` output
/// fits in `max_bytes`. Returns `(end, capped, truncated_first)`.
fn hashline_range(
    lines: &[&str],
    from: usize,
    requested_to: usize,
    max_bytes: usize,
) -> (usize, bool, bool) {
    if from >= requested_to {
        return (from, false, false);
    }
    let mut width = digits(from + 1).max(4);
    let first_bytes = width + 2 + lines[from].len();
    if first_bytes > max_bytes {
        return (from + 1, true, true);
    }
    let mut used = first_bytes;
    let mut to = from + 1;
    for (offset_i, line) in lines[from + 1..requested_to].iter().enumerate() {
        let line_no = from + 2 + offset_i;
        let next_width = digits(line_no).max(4);
        let extra_padding = next_width.saturating_sub(width) * (line_no - 1 - from);
        let line_bytes = next_width + 2 + line.len();
        if used + extra_padding + line_bytes > max_bytes {
            return (to, true, false);
        }
        width = next_width;
        used += extra_padding + line_bytes;
        to = line_no;
    }
    (to, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::test_ctx;

    fn ctx_at(root: &std::path::Path) -> ToolCtx {
        let mut ctx = test_ctx();
        ctx.root = root.to_path_buf();
        ctx
    }

    #[tokio::test]
    async fn oversized_file_suggests_search_even_for_a_ranged_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::File::create(dir.path().join("huge.log"))
            .expect("create file")
            .set_len(MAX_READ_BYTES + 1)
            .expect("set oversized length");
        let out = Read
            .run(
                json!({"path": "huge.log", "offset": 2, "limit": 1}),
                &ctx_at(dir.path()),
            )
            .await;
        assert!(!out.ok);
        assert!(out.model.contains("use grep to search it"), "{}", out.model);
        assert!(!out.model.contains("offset/limit"), "{}", out.model);
    }

    #[tokio::test]
    async fn read_caps_high_limit_on_line_boundary_and_continues_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body: String = (1..=1200)
            .map(|i| format!("line-{i:04}: {}\n", "x".repeat(90)))
            .collect();
        std::fs::write(dir.path().join("big.log"), &body).expect("write");

        let ctx = ctx_at(dir.path());
        let first = Read
            .run(json!({"path": "big.log", "offset": 1, "limit": 5000}), &ctx)
            .await;
        assert!(first.ok, "{}", first.model);
        assert!(
            first.summary.contains("capped at 64 KiB"),
            "{}",
            first.summary
        );
        assert!(
            first.model.contains("output capped at 64 KiB")
                && first.model.contains("offset/limit or grep"),
            "{}",
            first.model
        );
        let rendered_body = first
            .model
            .split_once("\n\n(lines ")
            .map(|(head, _)| head)
            .expect("capped footer");
        assert!(
            rendered_body.len() < MAX_OUTPUT_BYTES,
            "rendered body {} exceeded {MAX_OUTPUT_BYTES}",
            rendered_body.len() + 1
        );
        let last_line_no: usize = rendered_body
            .lines()
            .last()
            .and_then(|l| l.split('\t').next())
            .and_then(|n| n.trim().parse().ok())
            .expect("last line number");
        assert!(
            last_line_no > 100 && last_line_no < 1200,
            "got {last_line_no}"
        );
        assert!(
            first
                .model
                .contains(&format!("lines 1-{last_line_no} of 1200")),
            "{}",
            first.model
        );

        let next_offset = last_line_no + 1;
        let second = Read
            .run(
                json!({"path": "big.log", "offset": next_offset, "limit": 10}),
                &ctx,
            )
            .await;
        assert!(second.ok, "{}", second.model);
        assert!(
            second.model.contains(&format!("line-{next_offset:04}:")),
            "{}",
            second.model
        );
        assert!(!second.summary.contains("capped"), "{}", second.summary);
    }

    #[tokio::test]
    async fn read_caps_wide_non_source_file_under_default_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        // 500 lines x ~500 bytes = ~250 KiB, within DEFAULT_LIMIT lines but over MAX_OUTPUT_BYTES.
        let body: String = (1..=500)
            .map(|i| format!("{{\"row\":{i},\"data\":\"{}\"}}\n", "a".repeat(480)))
            .collect();
        std::fs::write(dir.path().join("dump.json"), &body).expect("write");

        let ctx = ctx_at(dir.path());
        let out = Read.run(json!({"path": "dump.json"}), &ctx).await;
        assert!(out.ok, "{}", out.model);
        assert!(out.summary.contains("capped at 64 KiB"), "{}", out.summary);
        assert!(
            out.model.len() < MAX_OUTPUT_BYTES + 256,
            "len={}",
            out.model.len()
        );
    }

    #[tokio::test]
    async fn read_does_not_cap_normal_500_line_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body: String = (1..=600).map(|i| format!("let x_{i} = {i};\n")).collect();
        std::fs::write(dir.path().join("normal.txt"), &body).expect("write");

        let ctx = ctx_at(dir.path());
        let out = Read.run(json!({"path": "normal.txt"}), &ctx).await;
        assert!(out.ok, "{}", out.model);
        assert_eq!(out.summary, "lines 1-500 of 600");
        assert!(
            out.model
                .contains("(lines 1-500 of 600; use offset/limit to read more)"),
            "{}",
            out.model
        );
    }

    #[tokio::test]
    async fn read_handles_huge_limit_without_overflow() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("short.txt"), "a\nb\nc\n").expect("write");

        let ctx = ctx_at(dir.path());
        let out = Read
            .run(
                json!({"path": "short.txt", "offset": 2, "limit": u64::MAX}),
                &ctx,
            )
            .await;
        assert!(out.ok, "{}", out.model);
        assert_eq!(out.summary, "lines 2-3 of 3");
    }

    #[tokio::test]
    async fn hashline_read_caps_and_tracks_only_emitted_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("wide.log");
        let body: String = (1..=400)
            .map(|i| format!("row-{i:03} {}\n", "z".repeat(400)))
            .collect();
        std::fs::write(&path, &body).expect("write");

        let mut ctx = ctx_at(dir.path());
        ctx.edit_format = quack_config::settings::EditFormat::Hashline;
        let out = Read
            .run(json!({"path": "wide.log", "offset": 1, "limit": 400}), &ctx)
            .await;
        assert!(out.ok, "{}", out.model);
        assert!(out.summary.contains("capped at 64 KiB"), "{}", out.summary);

        let rendered_body = out
            .model
            .split_once('\n')
            .and_then(|(_, rest)| rest.split_once("\n\n(lines "))
            .map(|(lines_part, _)| lines_part)
            .expect("header + capped footer");
        assert!(rendered_body.len() < MAX_OUTPUT_BYTES);
        let last_line_no: usize = rendered_body
            .lines()
            .last()
            .and_then(|l| l.split('\t').next())
            .and_then(|n| n.trim().parse().ok())
            .expect("last line number");
        assert!(
            last_line_no < 400,
            "expected cap before 400, got {last_line_no}"
        );

        let views = ctx.reads.views(&path);
        let view = views.last().expect("tracked view");
        assert!(view.covers(1));
        assert!(view.covers(last_line_no));
        assert!(!view.covers(last_line_no + 1));
    }

    #[tokio::test]
    async fn hashline_read_truncates_oversized_single_line_without_marking_it_shown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("minified.json");
        // Multi-byte UTF-8 characters spanning past MAX_OUTPUT_BYTES on line 1.
        let body = format!("{}\nline2\n", "é".repeat(MAX_OUTPUT_BYTES));
        std::fs::write(&path, &body).expect("write");

        let mut ctx = ctx_at(dir.path());
        ctx.edit_format = quack_config::settings::EditFormat::Hashline;
        let out = Read.run(json!({"path": "minified.json"}), &ctx).await;
        assert!(out.ok, "{}", out.model);
        assert!(out.model.contains(LINE_TRUNCATED), "{}", out.model);
        assert!(out.model.contains("line 1 was truncated"), "{}", out.model);
        let rendered_body = out
            .model
            .split_once('\n')
            .and_then(|(_, rest)| rest.split_once("\n\n(lines "))
            .map(|(lines_part, _)| lines_part)
            .expect("header + truncated footer");
        assert!(rendered_body.len() < MAX_OUTPUT_BYTES);

        let views = ctx.reads.views(&path);
        let view = views.last().expect("tracked view");
        assert!(
            !view.covers(1),
            "truncated line must not be marked as shown"
        );
    }

    #[test]
    fn hashline_range_matches_numbered_byte_length_across_width_boundary() {
        let lines: Vec<&str> = (0..10_005).map(|_| "abcdef").collect();
        let (to, capped, truncated) = hashline_range(&lines, 9_995, 10_005, 1_000);
        assert!(!capped && !truncated);
        assert_eq!(to, 10_005);
        let exact = crate::hashline::numbered(&lines, 9_995, 10_005).len();

        let (to_exact, capped_exact, _) = hashline_range(&lines, 9_995, 10_005, exact);
        assert_eq!((to_exact, capped_exact), (10_005, false));

        let (to_less, capped_less, _) = hashline_range(&lines, 9_995, 10_005, exact - 1);
        assert_eq!((to_less, capped_less), (10_004, true));
        assert!(crate::hashline::numbered(&lines, 9_995, to_less).len() < exact);
    }
}
