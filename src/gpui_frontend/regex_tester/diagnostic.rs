use super::*;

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
            .max_h(px(132.))
            .overflow_y_scroll()
            .font_family("monospace")
            .whitespace_normal()
            .children(error.message.lines().map(|line| div().child(line.to_owned())))
            .into_any_element(),
    )
}
