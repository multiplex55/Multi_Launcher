use super::*;
use multi_launcher::regex_tester::{EvaluationLimit, EvaluationSuspension};

pub(in crate::gpui_frontend) fn suspension(reason: &EvaluationSuspension) -> String {
    let (name, unit) = match reason.limit {
        EvaluationLimit::PatternBytes => ("pattern size", "bytes"),
        EvaluationLimit::TextBytes => ("input size", "bytes"),
        EvaluationLimit::TestCaseCount => ("test case count", "cases"),
        EvaluationLimit::AggregateTestCaseTextBytes => ("combined test input size", "bytes"),
        EvaluationLimit::CaptureGroups => ("capture group count", "groups"),
        EvaluationLimit::StoredMatches => ("stored match count", "matches"),
        EvaluationLimit::MaterializedBytes => ("result size", "bytes"),
        EvaluationLimit::ReplacementBytes => ("replacement size", "bytes"),
        EvaluationLimit::ReplacementOutputBytes => ("replacement output size", "bytes"),
    };
    format!(
        "{name} exceeds {} {unit} (at least {} {unit}).",
        reason.maximum, reason.observed
    )
}

#[inline(never)]
pub(super) fn render(view: &RegexWorkspace) -> Option<AnyElement> {
    let Some(EvaluationResult::InvalidPattern(error)) = view.session.result() else {
        return None;
    };
    Some(
        div()
            .id("regex-pattern-diagnostic")
            .role(Role::Alert)
            .aria_label(error.message.clone())
            .flex_shrink_0()
            .max_h(px(132.))
            .overflow_y_scroll()
            .font_family("monospace")
            .whitespace_normal()
            .children(error.message.lines().map(|line| div().child(line.to_owned())))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{EvaluationLimit, EvaluationSuspension, suspension};

    #[test]
    fn suspension_reports_units_and_lower_bounds() {
        for (limit, expected) in [
            (EvaluationLimit::TextBytes, "input size exceeds 10 bytes (at least 11 bytes)."),
            (EvaluationLimit::CaptureGroups, "capture group count exceeds 10 groups (at least 11 groups)."),
            (EvaluationLimit::ReplacementOutputBytes, "replacement output size exceeds 10 bytes (at least 11 bytes)."),
            (EvaluationLimit::TestCaseCount, "test case count exceeds 10 cases (at least 11 cases)."),
        ] {
            assert_eq!(suspension(&EvaluationSuspension { limit, maximum: 10, observed: 11 }), expected);
        }
    }
}
