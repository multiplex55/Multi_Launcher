//! Retained controls for the shared RegexSession substitution result.
use super::regex_tester::{RegexWorkspace, Section};
use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::regex_tester::SubstitutionEvaluationResult;
use multi_launcher::regex_tester::policy::NORMAL_REPLACEMENT_BYTES;
use std::time::Instant;
const PREVIEW_BYTES: usize = 16 * 1024;
pub(super) fn utf8_prefix(text: &str, maximum: usize) -> &str {
    if text.len() <= maximum {
        return text;
    }
    let mut end = maximum;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
fn preview(text: &str) -> &str {
    utf8_prefix(text, PREVIEW_BYTES)
}

fn replacement_has_size_warning(length: usize, interactive_limit: usize) -> bool {
    length > NORMAL_REPLACEMENT_BYTES && length <= interactive_limit
}

fn replacement_exceeds_interactive_limit(length: usize, interactive_limit: usize) -> bool {
    length > interactive_limit
}

#[inline(never)]
pub(super) fn render(view: &mut RegexWorkspace, cx: &mut Context<RegexWorkspace>) -> AnyElement {
    let enabled = view.open && !view.rehosting && !view.admission.is_fenced();
    let active = view.session.substitution_enabled();
    let receipt = view.mount.receipt.clone();
    let toggle = render_toggle(view, enabled, active, cx);
    let (status, truncated, output) = if !active {
        (
            "Enable substitution to preview changes. Input remains editable and unchanged."
                .to_owned(),
            None,
            None,
        )
    } else {
        match view.session.substitution_result() {
            None => ("Replacement preview pending…".to_owned(), None, None),
            Some(SubstitutionEvaluationResult::InvalidPattern(error)) => {
                (format!("Invalid pattern: {}", error.message), None, None)
            }
            Some(SubstitutionEvaluationResult::Suspended(reason)) => (
                format!("Replacement preview paused: {reason:?}"),
                None,
                None,
            ),
            Some(SubstitutionEvaluationResult::Success(result)) => {
                let text = preview(&result.output);
                (
                    format!(
                        "{} replacements · {} output bytes",
                        result.replacements_made,
                        result.output.len()
                    ),
                    (text.len() < result.output.len()).then(|| {
                        format!(
                            "Showing the first {} bytes; the complete result is retained.",
                            text.len()
                        )
                    }),
                    Some(text.to_owned()),
                )
            }
        }
    };
    let replacement = &view.session.draft.replacement;
    let replacement_limit = view.session.policy().replacement_bytes;
    let replacement_is_blocked =
        replacement_exceeds_interactive_limit(replacement.len(), replacement_limit);
    let replacement_is_large = replacement_has_size_warning(replacement.len(), replacement_limit);
    let replacement_editor = if replacement_is_blocked {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new(format!(
                    "Replacement retained ({} bytes); exceeds the {} byte interactive limit.",
                    replacement.len(),
                    replacement_limit
                ))
                .text_color(cx.theme().warning),
            )
            .child(
                Label::new(utf8_prefix(replacement, 128).to_owned())
                    .id("regex-replacement-oversize-preview"),
            )
            .into_any_element()
    } else {
        Textarea::new(&view.mount.replacement)
            .readonly(!enabled)
            .aria_label("Replacement")
            .into_any_element()
    };
    let clear_button = replacement_is_blocked.then(|| {
        let clear_receipt = receipt.clone();
        Button::new("regex-replacement-clear")
            .label("Clear replacement")
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !clear_receipt.is_current()
                    || !view.open
                    || !view.showing(Section::Substitution)
                    || view.rehosting
                    || view.admission.is_fenced()
                {
                    return;
                }
                let replacement_limit = view.session.policy().replacement_bytes;
                if replacement_exceeds_interactive_limit(
                    view.session.draft.replacement.len(),
                    replacement_limit,
                ) {
                    view.session.draft.replacement.clear();
                    view.clipboard_epochs
                        .replacement
                        .fetch_add(1, Ordering::AcqRel);
                    view.mount
                        .replacement
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    view.session.mark_replacement_changed(Instant::now());
                    view.pump(cx);
                    cx.notify();
                }
            }))
    });
    div()
        .id("regex-substitution")
        .flex()
        .flex_col()
        .gap_2()
        .child(toggle)
        .child(Label::new("Replacement"))
        .child(Label::new(
            "Rust replacement syntax: $1, ${name}, and $$ for a literal dollar.",
        ))
        .children(replacement_is_large.then(|| {
            Label::new("Large replacement: above the normal 1 KiB range.")
                .id("regex-replacement-large-warning")
                .text_color(cx.theme().warning)
        }))
        .child(replacement_editor)
        .children(clear_button)
        .child(div().w_full().h(px(1.0)).bg(cx.theme().border))
        .child(Label::new("Replacement result"))
        .child(Label::new(status).id("regex-substitution-status"))
        .children(
            truncated.map(|message| Label::new(message).id("regex-substitution-truncated-status")),
        )
        .children(output.map(|output| {
            div()
                .id("regex-substitution-output-scroll")
                .min_w(px(0.0))
                .max_h(px(200.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(Label::new(output).id("regex-substitution-output"))
        }))
        .into_any_element()
}
#[inline(never)]
fn render_toggle(
    view: &RegexWorkspace,
    enabled: bool,
    active: bool,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let toggle_receipt = view.mount.receipt.clone();
    let owner = cx.entity().downgrade();
    Checkbox::new("regex-substitution-enabled")
        .checked(active)
        .disabled(!enabled)
        .accessibility_label("Enable substitution preview")
        .on_change(move |state, _, _, app| {
            let _ = owner.update(app, |view, cx| {
                if !toggle_receipt.is_current()
                    || !view.open
                    || !view.showing(Section::Substitution)
                    || view.rehosting
                    || view.admission.is_fenced()
                {
                    return;
                }
                view.session
                    .set_substitution_enabled(state == CheckboxState::Checked, Instant::now());
                view.clipboard_epochs
                    .replacement
                    .fetch_add(1, Ordering::AcqRel);
                view.pump(cx);
                cx.notify();
            });
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    CheckboxIndicator::new()
                        .checked(active)
                        .size(px(16.0))
                        .border_1()
                        .child(if active { "✓" } else { "" }),
                )
                .child(Label::new("Enable substitution preview")),
        )
        .into_any_element()
}
#[cfg(test)]
mod tests {
    use super::{
        PREVIEW_BYTES, preview, replacement_exceeds_interactive_limit, replacement_has_size_warning,
    };
    use multi_launcher::regex_tester::policy::NORMAL_REPLACEMENT_BYTES;

    #[test]
    fn preview_is_bounded_by_utf8_bytes_without_splitting() {
        let source = format!("{}é!", "a".repeat(PREVIEW_BYTES - 1));
        assert_eq!(preview(&source).len(), PREVIEW_BYTES - 1);
        assert!(source.starts_with(preview(&source)));
    }

    #[test]
    fn replacement_size_warning_and_recovery_follow_active_limit() {
        let interactive_limit = 4 * 1024;

        assert!(!replacement_has_size_warning(
            NORMAL_REPLACEMENT_BYTES,
            interactive_limit
        ));
        assert!(replacement_has_size_warning(
            NORMAL_REPLACEMENT_BYTES + 1,
            interactive_limit
        ));
        assert!(replacement_has_size_warning(
            interactive_limit,
            interactive_limit
        ));
        assert!(!replacement_has_size_warning(
            interactive_limit + 1,
            interactive_limit
        ));

        assert!(!replacement_exceeds_interactive_limit(
            interactive_limit,
            interactive_limit
        ));
        assert!(replacement_exceeds_interactive_limit(
            interactive_limit + 1,
            interactive_limit
        ));
    }
}
