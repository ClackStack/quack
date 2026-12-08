//! The Plan-mode submission format, independent of the provider's wire protocol.

use std::ops::Range;

use quack_providers::Sealed;

pub(crate) const GUIDANCE: &str = "Use the planning steps above only when the user wants a plan \
    or asks for work that needs one. If the user only asks for information, answer normally and \
    stay in Plan mode. Do not create a checklist or submit a plan for an ordinary answer, a \
    clarification, or when no further changes are needed. When an actionable plan is ready for \
    review, put the complete Markdown plan in the final reply, between <proposed_plan> and \
    </proposed_plan> on their own lines. Put nothing outside those tags. The checklist tracks \
    progress; updating it alone does not submit a plan.";

const OPEN: &str = "<proposed_plan>";
const CLOSE: &str = "</proposed_plan>";

#[derive(Debug)]
pub(crate) struct Submission<'a> {
    pub(crate) body: &'a str,
    before: &'a str,
    after: &'a str,
}

impl Submission<'_> {
    pub(crate) fn display(&self) -> String {
        let mut text = String::new();
        for part in [self.before, self.body, self.after]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(part);
        }
        text
    }
}

pub(crate) fn submitted<'a>(text: &'a str, sealed: Option<&Sealed>) -> Option<Submission<'a>> {
    submitted_in(text, answer_range(text, sealed))
}

/// Strip complete non-empty `<proposed_plan>...</proposed_plan>` markup outside Markdown code
/// and blockquotes for display, without treating the reply as a Plan-mode submission.
pub(crate) fn strip_markup(text: &str, sealed: Option<&Sealed>) -> Option<String> {
    if !text.contains(OPEN) {
        return None;
    }
    let mut blocks = Vec::new();
    let mut scan_range = |range: Range<usize>| {
        let mut outer: Option<(usize, usize)> = None;
        let mut depth = 0usize;
        for tag in scan_tags(text, range) {
            match tag.kind {
                TagKind::Open => {
                    if depth == 0 {
                        outer = Some((tag.start, tag.end));
                    }
                    depth += 1;
                }
                TagKind::Close => {
                    if depth == 0 {
                        continue;
                    }
                    depth -= 1;
                    if depth == 0
                        && let Some((open_start, open_end)) = outer.take()
                        && !text[open_end..tag.start].trim().is_empty()
                    {
                        blocks.push((open_start, open_end, tag.start, tag.end));
                    }
                }
            }
        }
    };
    if let Some(ranges) = sealed.and_then(|s| s.message_ranges(text)) {
        for range in ranges {
            scan_range(range);
        }
    } else {
        scan_range(0..text.len());
    }
    if blocks.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut cursor = 0;
    for (open_start, open_end, close_start, close_end) in blocks {
        let before = text[cursor..open_start].trim();
        if !before.is_empty() {
            parts.push(before);
        }
        let body = text[open_end..close_start].trim();
        if !body.is_empty() {
            parts.push(body);
        }
        cursor = close_end;
    }
    let after = text[cursor..].trim();
    if !after.is_empty() {
        parts.push(after);
    }
    Some(parts.join("\n\n"))
}

/// Older logs may not say whether a reply was submitted. Treat an outer pair of tags
/// on their own lines as display markup only, not as evidence of a submission.
pub(crate) fn historical<'a>(text: &'a str, sealed: Option<&Sealed>) -> Option<Submission<'a>> {
    let range = answer_range(text, sealed);
    let whole = 0..text.len();
    if range != whole && standalone_wrapper(&text[range.clone()]) {
        return submitted_in(text, range);
    }
    if standalone_wrapper(text) {
        return submitted_in(text, whole);
    }
    None
}

fn standalone_wrapper(text: &str) -> bool {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    lines.next().map(str::trim_end) == Some(OPEN)
        && lines.next_back().map(str::trim_end) == Some(CLOSE)
}

fn answer_range(text: &str, sealed: Option<&Sealed>) -> Range<usize> {
    // A progress update is a separate message, not Markdown surrounding the final answer.
    sealed
        .and_then(|sealed| sealed.final_answer_range(text))
        .unwrap_or(0..text.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Open,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct Tag {
    kind: TagKind,
    start: usize,
    end: usize,
}

fn submitted_in(text: &str, range: Range<usize>) -> Option<Submission<'_>> {
    let tags = scan_tags(text, range);
    let [
        Tag {
            kind: TagKind::Open,
            start: before,
            end: body_start,
        },
        Tag {
            kind: TagKind::Close,
            start: body_end,
            end: after,
        },
    ] = tags.as_slice()
    else {
        return None;
    };
    let body = text[*body_start..*body_end].trim();
    if body.is_empty() {
        return None;
    }
    Some(Submission {
        body,
        before: text[..*before].trim(),
        after: text[*after..].trim(),
    })
}

fn scan_tags(text: &str, range: Range<usize>) -> Vec<Tag> {
    let range_end = range.end;
    let mut offset = range.start;
    let mut tags = Vec::new();
    let mut depth = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut inline_ticks = 0usize;
    for raw in text[range].split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_start_matches(' ');
        let indent = raw.len() - line.len();
        let line = line.trim_end();
        if line.is_empty() {
            inline_ticks = 0;
            continue;
        }
        if indent > 3 || line.starts_with(['\t', '>']) {
            continue;
        }
        if let Some(marker @ ('`' | '~')) = line.chars().next() {
            let rest = line.trim_start_matches(marker);
            let len = line.len() - rest.len();
            match fence {
                Some((kind, width)) if marker == kind && len >= width && rest.is_empty() => {
                    fence = None;
                    continue;
                }
                None if len >= 3
                    && (marker != '`' || !rest.contains('`'))
                    && (depth == 0 || has_closing_fence(&text[offset..range_end], marker, len)) =>
                {
                    fence = Some((marker, len));
                    inline_ticks = 0;
                }
                _ => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        let paragraph_tail = &text[offset..range_end];
        for (at, kind, len) in markers(line, &mut inline_ticks, paragraph_tail) {
            let tag_start = start + indent + at;
            let tag_end = tag_start + len;
            match kind {
                TagKind::Open => depth += 1,
                TagKind::Close => depth = depth.saturating_sub(1),
            }
            tags.push(Tag {
                kind,
                start: tag_start,
                end: tag_end,
            });
        }
    }
    tags
}

fn has_closing_fence(tail: &str, kind: char, width: usize) -> bool {
    for raw in tail.split_inclusive('\n') {
        let line = raw.trim_start_matches(' ');
        let indent = raw.len() - line.len();
        let line = line.trim_end();
        if indent > 3 || line.starts_with(['\t', '>']) {
            continue;
        }
        if let Some(marker) = line.chars().next()
            && marker == kind
        {
            let rest = line.trim_start_matches(marker);
            if line.len() - rest.len() >= width && rest.is_empty() {
                return true;
            }
        }
    }
    false
}

fn has_closing_ticks(line_rest: &str, paragraph_tail: &str, width: usize) -> bool {
    if contains_tick_run(line_rest, width) {
        return true;
    }
    for raw in paragraph_tail.split_inclusive('\n') {
        let trimmed = raw.trim_start_matches(' ');
        let indent = raw.len() - trimmed.len();
        let line = trimmed.trim_end();
        if line.is_empty() {
            break;
        }
        if indent <= 3 {
            if line.starts_with('>') {
                break;
            }
            if let Some(marker @ ('`' | '~')) = line.chars().next() {
                let rest = line.trim_start_matches(marker);
                let len = line.len() - rest.len();
                if len >= 3 && (marker != '`' || !rest.contains('`')) {
                    break;
                }
            }
        }
        if contains_tick_run(raw, width) {
            return true;
        }
    }
    false
}

fn contains_tick_run(mut s: &str, width: usize) -> bool {
    while let Some(at) = s.find('`') {
        let tail = &s[at..];
        s = tail.trim_start_matches('`');
        if tail.len() - s.len() == width {
            return true;
        }
    }
    false
}

// Tags can touch the plan or a preceding commentary message. Ignore literal examples
// in Markdown code spans, including spans that continue onto the next line.
fn markers<'a>(
    line: &'a str,
    inline_ticks: &'a mut usize,
    paragraph_tail: &'a str,
) -> impl Iterator<Item = (usize, TagKind, usize)> + 'a {
    let mut rest = line;
    std::iter::from_fn(move || {
        while let Some(at) = rest.find(['<', '`']) {
            let tail = &rest[at..];
            let start = line.len() - tail.len();
            let escaped = !line[..start]
                .bytes()
                .rev()
                .take_while(|&b| b == b'\\')
                .count()
                .is_multiple_of(2);
            if tail.starts_with('`') {
                rest = tail.trim_start_matches('`');
                let width = tail.len() - rest.len();
                if *inline_ticks == width {
                    *inline_ticks = 0;
                } else if *inline_ticks == 0
                    && !escaped
                    && has_closing_ticks(rest, paragraph_tail, width)
                {
                    *inline_ticks = width;
                }
            } else {
                rest = &tail[1..];
                if *inline_ticks == 0
                    && !escaped
                    && let Some((kind, len)) = [(OPEN, TagKind::Open), (CLOSE, TagKind::Close)]
                        .into_iter()
                        .find_map(|(tag, kind)| tail.starts_with(tag).then_some((kind, tag.len())))
                {
                    rest = &tail[len..];
                    return Some((start, kind, len));
                }
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::{Sealed, Submission};
    use serde_json::{Value, json};

    fn submitted(text: &str) -> Option<Submission<'_>> {
        super::submitted(text, None)
    }

    fn sealed(items: Vec<Value>) -> Sealed {
        Sealed {
            provider: "mock".into(),
            model: "test".into(),
            fingerprint: String::new(),
            items,
        }
    }

    #[test]
    fn requires_one_complete_nonempty_plan() {
        assert_eq!(
            submitted(" \n<proposed_plan>\r\n1. Edit.\r\n2. Test.\r\n</proposed_plan>\n")
                .map(|plan| plan.body),
            Some("1. Edit.\r\n2. Test.")
        );
        for text in [
            "Yes, you can.",
            "<proposed_plan>\n1. Edit.",
            "<proposed_plan>\n \n</proposed_plan>",
            "<proposed_plan>\nOne\n</proposed_plan>\n<proposed_plan>\nTwo\n</proposed_plan>",
            "<proposed_plan>\nOne\n</proposed_plan>\n<proposed_plan>\nTwo",
            "<proposed_plan>\n<proposed_plan>\nNested\n</proposed_plan>",
            "<proposed_plan>One</proposed_plan><proposed_plan>Two</proposed_plan>",
        ] {
            assert!(submitted(text).is_none(), "{text}");
        }
    }

    #[test]
    fn ignores_tags_in_code_and_quotes() {
        for text in [
            "Example:\n```xml\n<proposed_plan>\nExample\n</proposed_plan>\n```",
            "~~~~xml\n~~~\n<proposed_plan>\nStill fenced\n</proposed_plan>\n~~~~",
            "    <proposed_plan>\n    Indented\n    </proposed_plan>",
            "> <proposed_plan>\n> Quoted\n> </proposed_plan>",
            "For example: `<proposed_plan>Example</proposed_plan>`.",
            "For example: ``<proposed_plan>`Example`</proposed_plan>``.",
            "For example: `<proposed_plan>\nExample\n</proposed_plan>`.",
            r"For example: \<proposed_plan>Example\</proposed_plan>.",
        ] {
            assert!(submitted(text).is_none(), "{text}");
        }
    }

    #[test]
    fn keeps_surrounding_prose_and_code_within_the_plan() {
        let body = "Use this example:\n```xml\n<proposed_plan>\nExample\n</proposed_plan>\n```";
        let text = format!("Plan:\n<proposed_plan>\n{body}\n</proposed_plan>\nReview it first.");
        let plan = submitted(&text).expect("one plan outside the fence");
        assert_eq!(plan.body, body);
        assert_eq!(
            plan.display(),
            format!("Plan:\n\n{body}\n\nReview it first.")
        );
    }

    #[test]
    fn accepts_tags_adjacent_to_plan_text_or_commentary() {
        for text in [
            "<proposed_plan>1. Edit.\n2. Test.</proposed_plan>",
            "<proposed_plan>1. Edit.\n2. Test.\n</proposed_plan>",
            "<proposed_plan>\n1. Edit.\n2. Test.</proposed_plan>",
        ] {
            let plan = submitted(text).expect("complete block with inline tags");
            assert_eq!(plan.body, "1. Edit.\n2. Test.");
        }
        let plan =
            submitted("I recommend this.<proposed_plan>Use `make test`.</proposed_plan>Ready?")
                .expect("complete block between prose");
        assert_eq!(
            plan.display(),
            "I recommend this.\n\nUse `make test`.\n\nReady?"
        );
    }

    #[test]
    fn a_completed_final_answer_has_its_own_markdown_context() {
        let commentary = "I checked résumé `docs.";
        let answer = "<proposed_plan>Update the docs.</proposed_plan>";
        let layout = sealed(vec![
            json!({"type":"message", "phase":"commentary", "text":commentary}),
            json!({"type":"message", "phase":"final_answer", "text":answer}),
        ]);
        let text = format!("{commentary}{answer}");
        let plan = super::submitted(&text, Some(&layout)).expect("independent final item");
        assert_eq!(plan.body, "Update the docs.");
        assert_eq!(plan.display(), format!("{commentary}\n\nUpdate the docs."));
    }

    #[test]
    fn historical_rendering_requires_a_complete_standalone_wrapper() {
        let text = "<proposed_plan>\r\n**Update the docs.**\r\n</proposed_plan>";
        assert_eq!(
            super::historical(text, None).map(|plan| plan.display()),
            Some("**Update the docs.**".into())
        );
        for text in [
            "<proposed_plan>Update the docs.</proposed_plan>",
            "Here is an example:\n<proposed_plan>\nExample\n</proposed_plan>",
            "```xml\n<proposed_plan>\nExample\n</proposed_plan>\n```",
            "> <proposed_plan>\n> Example\n> </proposed_plan>",
            "<proposed_plan>\nIncomplete",
            "<proposed_plan>\n\n</proposed_plan>",
            "<proposed_plan>\nOne\n</proposed_plan>\n<proposed_plan>\nTwo\n</proposed_plan>",
        ] {
            assert!(super::historical(text, None).is_none(), "{text}");
        }
    }

    #[test]
    fn a_draft_in_a_commentary_item_is_not_a_submission() {
        let draft = "<proposed_plan>Edit the docs.</proposed_plan>";
        let answer = "No changes are needed.";
        let commentary = json!({"type":"message", "phase":"commentary", "text":draft});
        assert!(super::submitted(draft, Some(&sealed(vec![commentary.clone()]))).is_none());
        let layout = sealed(vec![
            commentary,
            json!({"type":"message", "phase":"final_answer", "text":answer}),
        ]);
        assert!(super::submitted(&format!("{draft}{answer}"), Some(&layout)).is_none());
    }

    #[test]
    fn historical_rendering_does_not_require_a_final_answer_phase() {
        let draft = "<proposed_plan>\nUpdate the docs.\n</proposed_plan>";
        let layout = sealed(vec![
            json!({"type":"message", "phase":"commentary", "text":draft}),
        ]);
        assert!(super::submitted(draft, Some(&layout)).is_none());
        let plan = super::historical(draft, Some(&layout)).expect("standalone display markup");
        assert_eq!(plan.body, "Update the docs.");
    }

    #[test]
    fn unmatched_backtick_or_unclosed_inner_fence_does_not_hide_closing_tag() {
        let with_dangling_tick = "<proposed_plan>\n1. Update `src/lib.rs\n</proposed_plan>";
        let plan = submitted(with_dangling_tick).expect("dangling backtick is literal");
        assert_eq!(plan.body, "1. Update `src/lib.rs");

        let with_unclosed_fence = "<proposed_plan>\n1. Add:\n```rust\nfn x() {}\n</proposed_plan>";
        let plan = submitted(with_unclosed_fence).expect("unclosed inner fence does not swallow");
        assert_eq!(plan.body, "1. Add:\n```rust\nfn x() {}");
    }

    #[test]
    fn strip_markup_cleans_commentary_and_multiple_blocks_without_touching_code_examples() {
        let commentary = "I checked `docs.";
        let draft = "<proposed_plan>\n1. Edit.\n</proposed_plan>";
        let answer = "<proposed_plan>\n2. Test.\n</proposed_plan>";
        let layout = sealed(vec![
            json!({"type":"message", "phase":"commentary", "text":commentary}),
            json!({"type":"message", "phase":"commentary", "text":draft}),
            json!({"type":"message", "phase":"final_answer", "text":answer}),
        ]);
        let combined = format!("{commentary}{draft}{answer}");
        assert_eq!(
            super::strip_markup(&combined, Some(&layout)).as_deref(),
            Some("I checked `docs.\n\n1. Edit.\n\n2. Test.")
        );

        let example = "Example:\n```xml\n<proposed_plan>\nExample\n</proposed_plan>\n```";
        assert_eq!(super::strip_markup(example, None), None);
    }
}
