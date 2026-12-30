//! Retained Regex learning inspectors backed by the shared catalog and session.
use super::regex_jump::{Control, Role};
use super::regex_tester::{RegexWorkspace, Section};
use super::*;
use multi_launcher::regex_tester::{
    BUILT_IN_EXAMPLES, EvaluationResult, ExplanationResult, ReferenceCategory, ReferenceSyntaxKind, RegexExample,
    search_reference,
};
use gpui_kit::component::ActiveTheme as _;
use std::{cell::RefCell, rc::Rc};
type Draft = Option<Rc<RefCell<JumpGeometryDraft>>>;

#[derive(Default)]
pub(super) struct InspectorState {
    pub reference_query: String,
    pub examples_query: String,
    pub(super) category: Option<ReferenceCategory>,
    pub revision: u64,
}
impl InspectorState {
    pub fn revoke(&mut self, epochs: &super::regex_clipboard::Epochs) {
        self.revision = self.revision.wrapping_add(1);
        epochs.reference.fetch_add(1, Ordering::AcqRel);
    }
}
fn example_matches(example: &RegexExample, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || [example.name, example.description, example.pattern]
            .iter()
            .any(|s| s.to_lowercase().contains(&query))
}
fn current(
    view: &RegexWorkspace,
    mount: &utility_mount::MountReceipt,
    revision: u64,
    section: Section,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    mount.is_current()
        && mount.matches(&view.mount.receipt)
        && window.window_handle().window_id() == view.mount.window.window_id()
        && window.is_window_active()
        && !window.has_active_dialog(cx)
        && !window.has_active_prompt()
        && view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && !view.presets.has_confirmation()
        && view.showing(section)
        && view.inspectors.revision == revision
        && match section {
            Section::Reference => {
                view.mount.reference_filter.read(cx).value().as_ref()
                    == view.inspectors.reference_query.as_str()
            }
            Section::Examples => {
                view.mount.examples_filter.read(cx).value().as_ref()
                    == view.inspectors.examples_query.as_str()
            }
            _ => false,
        }
}
fn bounded(text: &str, maximum: usize) -> &str {
    let mut end = text.len().min(maximum);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
fn syntax_kind_description(kind: ReferenceSyntaxKind) -> &'static str {
    match kind {
        ReferenceSyntaxKind::Pattern => "Pattern: can compile by itself",
        ReferenceSyntaxKind::Fragment => "Fragment: needs surrounding pattern context",
    }
}
#[inline(never)]
pub(super) fn render(
    view: &mut RegexWorkspace,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let enabled = view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && !view.presets.has_confirmation();
    let panel = div().id("regex-inspectors").flex().flex_col().gap_2();
    match view.active_section() {
        Some(Section::Explanation) => render_explanation(view, panel, cx).into_any_element(),
        Some(Section::Reference) => {
            render_reference(view, panel, enabled, draft, cx).into_any_element()
        }
        Some(Section::Examples) => {
            render_examples(view, panel, enabled, draft, cx).into_any_element()
        }
        _ => Empty.into_any_element(),
    }
}

#[inline(never)]
fn render_explanation(view: &RegexWorkspace, panel: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let mut content = div().id("regex-explanation").flex().flex_col().gap_1();
    match view.session.explanation() {
        Some(ExplanationResult::Success { explanations }) if explanations.is_empty() => {
            content = content.child(Label::new("The empty pattern has no syntax tokens.")
                .text_color(cx.theme().muted_foreground));
        }
        Some(ExplanationResult::Success { explanations }) => {
            for (index, item) in explanations.iter().enumerate() {
                content = content.child(div().id(("regex-explanation-row", index))
                    .flex().flex_col().gap_1().pb_2().border_b_1().border_color(cx.theme().border)
                    .child(Label::new(item.label).font_weight(FontWeight::BOLD))
                    .child(div().font_family("monospace").whitespace_normal().child(item.token.clone()))
                    .child(Label::new(format!(
                        "Original pattern UTF-8 bytes {}..{} (end exclusive)",
                        item.span.start_byte(), item.span.end_byte(),
                    )).text_sm().text_color(cx.theme().muted_foreground))
                    .child(div().whitespace_normal().child(item.description.clone())));
            }
        }
        Some(ExplanationResult::InvalidPattern(error)) => {
            content = content.child(div().id("regex-explanation-invalid-pattern").role(gpui_kit::Role::Alert).font_family("monospace")
                .whitespace_normal().text_color(cx.theme().danger).child(error.message.clone()));
        }
        None => {
            let message = match view.session.result() {
                Some(EvaluationResult::InvalidPattern(error)) => {
                    format!("Invalid pattern: {}", error.message)
                }
                Some(EvaluationResult::Suspended(reason)) => {
                    format!("Evaluation paused: {}", super::regex_tester::suspension(reason))
                }
                Some(EvaluationResult::Success { .. }) => "Explanation unavailable.".into(),
                None => "Explanation pending…".into(),
            };
            content = content.child(div().whitespace_normal().child(message));
        }
    }
    panel.child(content)
}

#[inline(never)]
fn render_reference(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    let receipt = view.mount.receipt.clone();
    let revision = view.inspectors.revision;
    panel = panel.child(
        view.mount.jump.wrap(
            Input::new(&view.mount.reference_filter)
                .disabled(!enabled)
                .aria_label("Search reference"),
            Role::ReferenceSearch,
            draft.clone(),
            cx,
        ),
    );
    panel = panel.child(div().w(px(180.)).max_w_full().child(view.mount.jump.wrap(
        view.reference_category_control(enabled),
        Role::Category,
        draft.clone(),
        cx,
    )));
    let mut list = div().id("regex-reference-list").flex().flex_col().gap_2();
    let mut found = false;
    for (index, entry) in
        search_reference(&view.inspectors.reference_query, view.inspectors.category).enumerate()
    {
        found = true;
        let append = receipt.clone();
        let copy = receipt.clone();
        let mut row = div()
            .id(SharedString::from(format!(
                "regex-reference-row-{}",
                entry.id
            )))
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new(entry.title).font_weight(FontWeight::BOLD))
            .child(div().font_family("monospace").whitespace_normal().child(entry.syntax))
            .child(Label::new(syntax_kind_description(entry.syntax_kind))
                .text_sm().text_color(cx.theme().muted_foreground))
            .child(div().whitespace_normal().child(entry.description));
        if let Some(example) = entry.example {
            row = row.child(div().font_family("monospace").whitespace_normal()
                .child(format!("Example: {}", example.pattern)))
                .child(div().font_family("monospace").whitespace_normal()
                    .child(format!("Text: {}", example.text)));
        }
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                view.mount.jump.button(
                    Button::new(SharedString::from(format!(
                        "regex-reference-append-{}",
                        entry.id
                    )))
                    .when(view.mount.jump.core.controller.enabled(), |button| {
                        button.pr(px(super::jump_mode::jump_badge_width(
                            2,
                            appearance::current(cx).metrics,
                        ) + 4.))
                    })
                    .label("Append syntax")
                    .disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !current(view, &append, revision, Section::Reference, window, cx)
                            || !search_reference(
                                &view.inspectors.reference_query,
                                view.inspectors.category,
                            )
                            .any(|item| item.id == entry.id)
                        {
                            return;
                        }
                        let previous = view.session.draft.pattern.clone();
                        if view.mount.pattern.read(cx).value().as_ref() != previous.as_str() {
                            return;
                        }
                        view.clipboard_feedback = None;
                        view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
                        view.clipboard_epochs.main_changed(true);
                        view.session.draft.pattern.push_str(entry.syntax);
                        view.mount.pattern.update(cx, |input, cx| {
                            input.set_selected_range(previous.len()..previous.len(), cx);
                            input.replace(entry.syntax, window, cx);
                        });
                        view.mount.pattern.focus_handle(cx).focus(window, cx);
                        view.finish_prepared_change(cx);
                    })),
                    Control::Append(entry.id, index),
                    draft.clone(),
                    cx,
                ),
            )
            .child(
                view.mount.jump.button(
                    Button::new(SharedString::from(format!(
                        "regex-reference-copy-{}",
                        entry.id
                    )))
                    .when(view.mount.jump.core.controller.enabled(), |button| {
                        button.pr(px(super::jump_mode::jump_badge_width(
                            2,
                            appearance::current(cx).metrics,
                        ) + 4.))
                    })
                    .label("Copy syntax")
                    .disabled(!enabled || view.clipboard_pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if current(view, &copy, revision, Section::Reference, window, cx)
                            && !view.clipboard_pending
                            && search_reference(
                                &view.inspectors.reference_query,
                                view.inspectors.category,
                            )
                            .any(|item| item.id == entry.id)
                        {
                            view.clipboard_action(
                                super::regex_clipboard::Action::Reference(entry.syntax),
                                window,
                                cx,
                            );
                        }
                    })),
                    Control::CopySyntax(entry.id, index),
                    draft.clone(),
                    cx,
                ),
            );
        list = list.child(row.child(actions));
    }
    if !found {
        list = list.child(Label::new("No reference entries match these filters."));
    }
    panel = panel.child(list);
    panel
}

#[inline(never)]
fn render_examples(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    let receipt = view.mount.receipt.clone();
    let revision = view.inspectors.revision;
    panel = panel.child(
        view.mount.jump.wrap(
            Input::new(&view.mount.examples_filter)
                .disabled(!enabled)
                .aria_label("Search examples"),
            Role::ExamplesSearch,
            draft.clone(),
            cx,
        ),
    );
    let mut list = div().id("regex-examples-list").flex().flex_col().gap_2();
    let mut found = false;
    for (index, example) in BUILT_IN_EXAMPLES
        .iter()
        .filter(|entry| example_matches(entry, &view.inspectors.examples_query))
        .enumerate()
    {
        found = true;
        let receipt = receipt.clone();
        let mut row = div()
            .id(SharedString::from(format!(
                "regex-example-row-{}",
                example.id
            )))
            .flex()
            .flex_col()
            .gap_1()
            .pb_2().border_b_1().border_color(cx.theme().border)
            .child(Label::new(example.name).font_weight(FontWeight::BOLD))
            .child(div().whitespace_normal().child(example.description))
            .child(div().font_family("monospace").whitespace_normal().child(example.pattern))
            .child(Label::new(format!("Rust flags: {} · all matches", example.flags.suffix()))
                .text_sm().text_color(cx.theme().muted_foreground))
            .child(Label::new("Sample text:"))
            .child(Label::new(format!(
                "{}",
                bounded(example.sample_text, 200)
            )).font_family("monospace"))
            .when(example.sample_text.len() > 200, |row| row.child(
                Label::new("Sample preview; Load example uses the complete text.")
                    .text_sm().text_color(cx.theme().muted_foreground),
            ));
        if let Some(replacement) = example.replacement {
            row = row.child(Label::new("Replacement (stored for substitution testing):"))
                .child(Label::new(bounded(replacement, 120).to_owned()).font_family("monospace"))
                .when(replacement.len() > 120, |row| row.child(
                    Label::new("Replacement preview; Load example uses the complete value.")
                        .text_sm().text_color(cx.theme().muted_foreground),
                ));
        }
        row = row.child(
            view.mount.jump.button(
                Button::new(SharedString::from(format!(
                    "regex-example-load-{}",
                    example.id
                )))
                .w_full()
                .label("Load example")
                .disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !current(view, &receipt, revision, Section::Examples, window, cx)
                        || !example_matches(example, &view.inspectors.examples_query)
                    {
                        return;
                    }
                    view.clipboard_feedback = None;
                    let cases = view.session.draft.test_cases.clone();
                    let mut draft = example.to_draft();
                    draft.test_cases = cases;
                    view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
                    view.clipboard_epochs.source.fetch_add(1, Ordering::AcqRel);
                    view.clipboard_epochs
                        .replacement
                        .fetch_add(1, Ordering::AcqRel);
                    view.clipboard_epochs.main_changed(true);
                    view.session.draft = draft;
                    let pattern = view.session.draft.pattern.clone();
                    let text = view.session.draft.test_text.clone();
                    let replacement = view.session.draft.replacement.clone();
                    view.mount
                        .pattern
                        .update(cx, |input, cx| input.set_value(pattern, window, cx));
                    view.mount
                        .text
                        .update(cx, |input, cx| input.set_value(text, window, cx));
                    view.mount
                        .replacement
                        .update(cx, |input, cx| input.set_value(replacement, window, cx));
                    view.mount.pattern.focus_handle(cx).focus(window, cx);
                    view.finish_prepared_change(cx);
                })),
                Control::Load(example.id, index),
                draft.clone(),
                cx,
            ),
        );
        list = list.child(row);
    }
    if !found {
        list = list.child(Label::new("No examples match your search."));
    }
    panel = panel.child(list);
    panel
}
#[cfg(test)]
mod tests {
    use super::{bounded, example_matches, syntax_kind_description};
    use multi_launcher::regex_tester::{BUILT_IN_EXAMPLES, ReferenceSyntaxKind};

    #[test]
    fn reference_syntax_distinguishes_standalone_patterns_from_fragments() {
        assert_eq!(syntax_kind_description(ReferenceSyntaxKind::Pattern), "Pattern: can compile by itself");
        assert_eq!(syntax_kind_description(ReferenceSyntaxKind::Fragment), "Fragment: needs surrounding pattern context");
    }
    #[test]
    fn example_filter_preserves_internal_spaces_and_can_remove_every_action() {
        let names = |query: &str| {
            BUILT_IN_EXAMPLES
                .iter()
                .filter(|entry| example_matches(entry, query))
                .map(|entry| entry.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("Horizontal whitespace cleanup"),
            ["Horizontal whitespace cleanup"]
        );
        assert!(names("not a regex catalog item").is_empty());
    }
    #[test]
    fn example_search_is_case_insensitive_and_preview_keeps_utf8_boundaries() {
        let example = &BUILT_IN_EXAMPLES[0];
        assert!(example_matches(example, &example.name.to_uppercase()));
        assert!(example_matches(example, example.pattern));
        assert!(!example_matches(example, "not a real example 98234"));
        assert_eq!(bounded("aé中", 2), "a");
        assert_eq!(bounded("aé中", 3), "aé");
    }
}
