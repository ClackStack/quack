//! The Plan-mode submission format, independent of the provider's wire protocol.

pub(crate) const GUIDANCE: &str = "Use the planning steps above only when the user wants a plan \
    or asks for work that needs one. If the user only asks for information, answer normally and \
    stay in Plan mode. Do not create a checklist or submit a plan for an ordinary answer, a \
    clarification, or when no further changes are needed. When an actionable plan is ready for \
    review, put the complete Markdown plan in the final reply, between <proposed_plan> and \
    </proposed_plan> on their own lines. Put nothing outside those tags. The checklist tracks \
    progress; updating it alone does not submit a plan.";

const OPEN: &str = "<proposed_plan>";
const CLOSE: &str = "</proposed_plan>";

pub(crate) fn submitted(text: &str) -> Option<&str> {
    let (open, rest) = text.trim().split_once('\n')?;
    let (body, close) = rest.rsplit_once('\n')?;
    let body = body.trim();
    (open.trim_end() == OPEN
        && close.trim_start() == CLOSE
        && !body.is_empty()
        && !body.lines().any(|line| matches!(line.trim(), OPEN | CLOSE)))
    .then_some(body)
}

#[cfg(test)]
mod tests {
    use super::submitted;

    #[test]
    fn requires_one_complete_nonempty_plan() {
        assert_eq!(
            submitted(" \n<proposed_plan>\r\n1. Edit.\r\n2. Test.\r\n</proposed_plan>\n"),
            Some("1. Edit.\r\n2. Test.")
        );
        for text in [
            "Yes, you can.",
            "<proposed_plan>\n1. Edit.",
            "<proposed_plan>\n \n</proposed_plan>",
            "<proposed_plan>\n1. Edit.\n</proposed_plan>\nOther text.",
            "```\n<proposed_plan>\nQuoted plan\n</proposed_plan>\n```",
            "<proposed_plan>\nOne\n</proposed_plan>\n<proposed_plan>\nTwo\n</proposed_plan>",
        ] {
            assert_eq!(submitted(text), None, "{text}");
        }
    }
}
