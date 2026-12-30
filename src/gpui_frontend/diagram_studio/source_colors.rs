use super::*;
use multi_launcher::diagram::{
    DiagramFamily, MermaidColorField, MermaidStyle, MermaidTheme, apply_mermaid_color_field,
    edit_mermaid_style, extract_style, generic_preview_family, mermaid_color_fields,
    mermaid_color_values, mermaid_source_style,
};
use std::ops::Range;

const THEMES: [(Option<MermaidTheme>, &str); 5] = [
    (None, "No preset (keep colors)"),
    (Some(MermaidTheme::Default), "Mermaid default"),
    (Some(MermaidTheme::Dark), "Dark"),
    (Some(MermaidTheme::Forest), "Forest"),
    (Some(MermaidTheme::Neutral), "Neutral"),
];

#[derive(Default)]
pub(super) struct ColorPanel {
    open: bool,
    draft: Option<ColorDraft>,
    problem: Option<(RenderDocumentIdentity, u64, String)>,
}

impl ColorPanel {
    pub(super) fn clear_document(&mut self) {
        self.draft = None;
        self.problem = None;
    }
}

struct ColorDraft {
    token: Rc<()>,
    identity: RenderDocumentIdentity,
    revision: u64,
    source: String,
    family: Option<DiagramFamily>,
    style: MermaidStyle,
    inputs: Vec<ColorInput>,
}

struct ColorInput {
    field: MermaidColorField,
    label: &'static str,
    value: Entity<InputState>,
    _observe: Subscription,
}

impl ColorInput {
    fn new(field: MermaidColorField, label: &'static str, value: &str, window: &mut Window, cx: &mut Context<DiagramStudio>) -> Self {
        let value = cx.new(|cx| InputState::new(window, cx).character_limit(72).default_value(value.to_owned()));
        let observe = cx.observe(&value, |_, _, cx| cx.notify());
        Self { field, label, value, _observe: observe }
    }
}

struct ColorFieldPosition {
    value: SharedString,
    selection: Range<usize>,
    reversed: bool,
}

impl ColorFieldPosition {
    fn capture(input: &InputState) -> Self {
        Self { value: input.value(), selection: input.selected_range(), reversed: input.is_selection_reversed() }
    }

    fn restore(self, input: &mut InputState, cx: &mut Context<InputState>) {
        input.set_selected_range_with_direction(self.selection, self.reversed, cx);
    }
}

impl ColorDraft {
    fn styled(&self, cx: &App) -> Result<MermaidStyle, String> {
        let mut style = self.style.clone();
        for input in &self.inputs {
            apply_mermaid_color_field(&mut style, input.field, input.value.read(cx).value().as_str())?;
        }
        Ok(style)
    }

    fn composing(&self, cx: &App) -> bool {
        self.inputs.iter().any(|input| input.value.read(cx).has_active_composition())
    }
}

fn color_selection_after_edit(source: &str, updated: &str, selection: Range<usize>) -> Range<usize> {
    let old = extract_style(source).ok().and_then(|(_, range)| range);
    let new = extract_style(updated).ok().and_then(|(_, range)| range);
    let remap = |offset: usize| {
        let mapped = match (&old, &new) {
            (None, Some(new)) => offset.saturating_add(new.len()),
            (Some(old), new) if offset >= old.end => new.as_ref().map_or(old.start, |new| new.end) + (offset - old.end),
            (Some(old), new) if offset >= old.start => new.as_ref().map_or(old.start, |new| new.end),
            _ => offset,
        };
        mapped.min(updated.len())
    };
    remap(selection.start)..remap(selection.end)
}

impl DiagramStudio {
    fn colors_owner_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy() && !self.pending() && !window.has_active_prompt() && !self.source.read(cx).has_active_composition()
            && self.mermaid_colors.draft.as_ref().is_none_or(|draft| !draft.composing(cx))
            && self.input_owner_current(window, cx)
    }

    pub(super) fn mermaid_color_focused(&self, window: &Window, cx: &App) -> bool {
        self.mermaid_colors.draft.as_ref().is_some_and(|draft| {
            draft.inputs.iter().any(|input| input.value.focus_handle(cx).is_focused(window))
        })
    }

    pub(super) fn rebind_mermaid_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mermaid_colors_rehost_ready(cx) { return; }
        if let Some(draft) = self.mermaid_colors.draft.as_mut() {
            draft.inputs = draft.inputs.iter().map(|input| {
                let position = ColorFieldPosition::capture(input.value.read(cx));
                let replacement = ColorInput::new(input.field, input.label, position.value.as_str(), window, cx);
                replacement.value.update(cx, |input, cx| position.restore(input, cx));
                replacement
            }).collect();
            draft.token = Rc::new(());
        }
    }

    pub(super) fn mermaid_colors_rehost_ready(&self, cx: &App) -> bool {
        self.mermaid_colors.draft.as_ref().is_none_or(|draft| !draft.composing(cx))
    }

    pub(super) fn refresh_mermaid_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mermaid_colors.open || self.busy() || self.pending() { return; }
        let Some(session) = self.document.as_ref().and_then(DiagramDocumentController::session) else { return; };
        let family = generic_preview_family(session.draft());
        if self.mermaid_colors.draft.as_ref().is_some_and(|draft| draft.identity == self.identity && draft.family == family)
            || self.mermaid_colors.problem.as_ref().is_some_and(|(identity, revision, _)| *identity == self.identity && *revision == session.revision())
        {
            return;
        }
        self.reload_mermaid_colors(window, cx);
    }

    fn reload_mermaid_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.document.as_ref().and_then(DiagramDocumentController::session) else { return; };
        let revision = session.revision();
        let source = session.draft().to_owned();
        let family = generic_preview_family(&source);
        let style = mermaid_source_style(&source).and_then(|style| edit_mermaid_style(&source, &style).map(|_| style));
        match style {
            Ok(style) => {
                let values = mermaid_color_values(&style);
                let inputs = mermaid_color_fields(family).iter().map(|&(field, label)| {
                    ColorInput::new(field, label, values.get(&field).map_or("", String::as_str), window, cx)
                }).collect();
                self.mermaid_colors.draft = Some(ColorDraft { token: Rc::new(()), identity: self.identity.clone(), revision, source, family, style, inputs });
                self.mermaid_colors.problem = None;
            }
            Err(error) => {
                if self.mermaid_colors.draft.as_ref().is_some_and(|draft| draft.family != family) {
                    self.mermaid_colors.draft = None;
                }
                self.mermaid_colors.problem = Some((self.identity.clone(), revision, error));
            }
        }
    }

    pub(super) fn mermaid_colors_panel(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let open = self.mermaid_colors.open;
        let editor = self.source.clone();
        let mut panel = div().flex().flex_col().min_w_0().gap_1()
            .child(Button::new("diagram-mermaid-colors").label("Colors").selected(open).disabled(locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.mount.matches(&mount) || studio.identity != identity || !studio.colors_owner_current(window, cx) { return; }
                    studio.mermaid_colors.open = !open;
                    cx.notify();
                })));
        if !open { return panel; }
        let Some(session) = self.document.as_ref().and_then(DiagramDocumentController::session) else { return panel; };
        let revision = session.revision();
        let mut body = div().id("diagram-mermaid-colors-body").flex().flex_col().gap_1().max_h(px(180.)).overflow_y_scroll();
        if let Some((identity, error_revision, error)) = &self.mermaid_colors.problem
            && *identity == self.identity && *error_revision == revision
        {
            body = body.child(Label::new(format!("Resolve source configuration first: {error}")));
        }
        let Some(draft) = self.mermaid_colors.draft.as_ref() else { return panel.child(body); };
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let token = draft.token.clone();
        let stale = draft.revision != revision || draft.source != session.draft();
        if stale {
            body = body.child(Label::new("Source changed. Reload colors before applying."))
                .child(Button::new("diagram-mermaid-colors-reload").label("Reload colors").disabled(locked)
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if studio.mount.matches(&mount) && studio.identity == identity && studio.source == editor
                            && studio.colors_owner_current(window, cx)
                            && studio.mermaid_colors.draft.as_ref().is_some_and(|draft| Rc::ptr_eq(&draft.token, &token))
                            && studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| session.revision() == revision)
                        {
                            studio.reload_mermaid_colors(window, cx);
                            cx.notify();
                        }
                    })));
            return panel.child(body);
        }
        let actions_locked = locked || draft.composing(cx) || self.source.read(cx).has_active_composition();
        let receipt = Rc::new(ColorReceipt {
            mount, identity, editor, token, revision, native: self.native, host: self.host.window_id(),
        });
        let preset = draft.style.theme;
        let preset_label = THEMES.iter().find(|(theme, _)| *theme == preset).map_or("No preset", |(_, label)| *label);
        let items = THEMES.into_iter().map(|(theme, label)| {
            super::popup_jump::Item::action(label, super::popup_jump::Command::Color {
                receipt: receipt.clone(), expected: preset, theme,
            }, true, theme == preset)
        }).collect();
        body = body.child(self.diagram_picker_button(
            super::popup_jump::Menu::ColorPreset, preset_label.to_owned(), items, actions_locked, cx,
        ))
            .child(Label::new("Hex colors use #RGB or #RRGGBB. Blank inherits. Palettes allow up to eight comma-separated colors."));
        for (index, input) in draft.inputs.iter().enumerate() {
            body = body.child(div().id(("diagram-color-field", index)).flex().items_center().gap_1()
                .child(Label::new(input.label).id("diagram-color-field-label"))
                .child(Input::new(&input.value).disabled(locked)));
        }
        let invalid = draft.styled(cx).err();
        if let Some(error) = &invalid { body = body.child(Label::new(error.clone())); }
        let reset_receipt = receipt.clone();
        body = body.child(div().flex().flex_wrap().gap_1()
            .child(Button::new("diagram-mermaid-colors-apply").label("Apply colors").disabled(actions_locked || invalid.is_some())
                .on_click(cx.listener(move |studio, _, window, cx| studio.apply_mermaid_colors(&receipt, false, window, cx))))
            .child(Button::new("diagram-mermaid-colors-reset").label("Reset to app default").disabled(actions_locked)
                .on_click(cx.listener(move |studio, _, window, cx| studio.apply_mermaid_colors(&reset_receipt, true, window, cx)))));
        panel = panel.child(body);
        panel
    }

    pub(super) fn apply_color_preset(&mut self, receipt: &ColorReceipt, expected: Option<MermaidTheme>,
        theme: Option<MermaidTheme>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if receipt.current(self, window, cx)
            && let Some(draft) = self.mermaid_colors.draft.as_mut().filter(|draft| draft.style.theme == expected)
        {
            draft.style.theme = theme;
            cx.notify();
        }
    }

    fn apply_mermaid_colors(&mut self, receipt: &ColorReceipt, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some(draft) = self.mermaid_colors.draft.as_ref() else { return; };
        let style = if reset { Ok(MermaidStyle::default()) } else { draft.styled(cx) };
        let updated = match style.and_then(|style| edit_mermaid_style(&draft.source, &style)) {
            Ok(source) => source,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return;
            }
        };
        let editor = self.source.read(cx);
        let selection = color_selection_after_edit(&draft.source, &updated, editor.selected_range());
        let reversed = editor.is_selection_reversed();
        let Some(document) = self.document.as_mut() else { return; };
        match document.replace_source(&updated) {
            Ok(changed) => {
                if changed {
                    self.source.update(cx, |editor, cx| {
                        editor.set_value(updated, window, cx);
                        editor.set_selected_range_with_direction(selection, reversed, cx);
                    });
                    self.refresh_preview(cx);
                    self.publish_viewer(cx);
                }
                self.reload_mermaid_colors(window, cx);
                self.message = None;
            }
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }
}

pub(super) struct ColorReceipt {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    token: Rc<()>,
    revision: u64,
    native: Option<NativeWindow>,
    host: WindowId,
}

impl ColorReceipt {
    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.identity == self.identity
            && studio.source == self.editor && studio.native == self.native && window.window_handle().window_id() == self.host
            && studio.mermaid_colors.open && studio.owns_focus(window, cx) && studio.colors_owner_current(window, cx)
            && studio.mermaid_colors.draft.as_ref().is_some_and(|draft| {
                Rc::ptr_eq(&draft.token, &self.token) && draft.revision == self.revision
                    && studio.source.read(cx).value().as_str() == draft.source
                    && studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| {
                        session.revision() == self.revision && session.draft() == draft.source
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{MermaidColorField, MermaidStyle, MermaidTheme, THEMES, apply_mermaid_color_field, color_selection_after_edit, edit_mermaid_style, mermaid_source_style};

    #[::core::prelude::v1::test]
    fn color_preset_choices_have_unique_values_and_keep_the_default() {
        assert_eq!(THEMES.len(), 5);
        assert_eq!(THEMES[0], (None, "No preset (keep colors)"));
        for (index, (theme, label)) in THEMES.iter().enumerate() {
            assert!(!label.is_empty());
            assert!(!THEMES[..index].iter().any(|(earlier, _)| earlier == theme));
        }
        assert!(THEMES.iter().any(|(theme, _)| *theme == Some(MermaidTheme::Dark)));
    }
    use multi_launcher::diagram::DiagramDocumentController;

    #[test]
    fn mermaid_color_rehost_preserves_reversed_selection_in_rebound_input() {
        use super::{ColorFieldPosition, Context, InputState, IntoElement, Render, Window, WindowOptions, div};
        use super::gpui::AppContext as _;

        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
        }

        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let previous = cx.new(|cx| InputState::new(window, cx).default_value("#abc, #def"));
                previous.update(cx, |input, cx| input.set_selected_range_with_direction(2..7, true, cx));
                let position = ColorFieldPosition::capture(previous.read(cx));
                let rebound = cx.new(|cx| InputState::new(window, cx).default_value(position.value.clone()));
                rebound.update(cx, |input, cx| position.restore(input, cx));
                let input = rebound.read(cx);
                assert_eq!(input.value().as_str(), "#abc, #def");
                assert_eq!(input.selected_range(), 2..7);
                assert!(input.is_selection_reversed());
                assert_eq!(input.cursor(), 2);
                cx.new(|_| Host)
            }).unwrap()
        });
    }

    #[test]
    fn mermaid_colors_selection_stays_on_unicode_body_and_one_undo_restores_source() {
        let source = "%% note\r\n%%{init: {\"theme\":\"dark\"}}%%\r\nflowchart TD\r\nA[\"東京\"]\r\n";
        let start = source.find("東京").unwrap();
        let selection = start..start + "東京".len();
        let mut style = mermaid_source_style(source).unwrap();
        style.theme = Some(MermaidTheme::Forest);
        apply_mermaid_color_field(&mut style, MermaidColorField::Fill, "#ace").unwrap();
        let updated = edit_mermaid_style(source, &style).unwrap();
        let after = color_selection_after_edit(source, &updated, selection);
        assert_eq!(&updated[after.clone()], "東京");
        assert!(updated.starts_with("%% note\r\n"));
        assert!(updated.ends_with("flowchart TD\r\nA[\"東京\"]\r\n"));
        let reset = edit_mermaid_style(&updated, &MermaidStyle::default()).unwrap();
        assert_eq!(&reset[color_selection_after_edit(&updated, &reset, after)], "東京");

        let mut document = DiagramDocumentController::new();
        document.replace_source(source).unwrap();
        let depth = document.session().unwrap().undo_depth();
        document.replace_source(&updated).unwrap();
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), source);
        assert!(document.redo().unwrap());
        assert_eq!(document.session().unwrap().draft(), updated);
    }
}
