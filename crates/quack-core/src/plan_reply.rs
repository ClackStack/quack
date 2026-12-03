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

fn submitted_in(text: &str, range: Range<usize>) -> Option<Submission<'_>> {
    let mut offset = range.start;
    let mut opening = None;
    let mut plan = None;
    let mut fence = None;
    let mut inline_ticks = 0;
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
                None if len >= 3 && (marker != '`' || !rest.contains('`')) => {
                    fence = Some((marker, len));
                    inline_ticks = 0;
                }
                _ => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        for (at, marker) in markers(line, &mut inline_ticks) {
            let start = start + indent + at;
            let end = start + marker.len();
            match marker {
                OPEN if opening.is_none() && plan.is_none() => opening = Some((start, end)),
                CLOSE if plan.is_none() => {
                    let (before, body_start) = opening.take()?;
                    let body = text[body_start..start].trim();
                    if body.is_empty() {
                        return None;
                    }
                    plan = Some(Submission {
                        body,
                        before: text[..before].trim(),
                        after: text[end..].trim(),
                    });
                }
                _ => return None,
            }
        }
    }
    plan
}

// Tags can touch the plan or a preceding commentary message. Ignore literal examples
// in Markdown code spans, including spans that continue onto the next line.
fn markers<'a>(
    line: &'a str,
    inline_ticks: &'a mut usize,
) -> impl Iterator<Item = (usize, &'static str)> + 'a {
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
                } else if *inline_ticks == 0 && !escaped {
                    *inline_ticks = width;
                }
            } else {
                rest = &tail[1..];
                if *inline_ticks == 0
                    && !escaped
                    && let Some(marker) =
                        [OPEN, CLOSE].into_iter().find(|tag| tail.starts_with(tag))
                {
                    rest = &tail[marker.len()..];
                    return Some((start, marker));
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
}
