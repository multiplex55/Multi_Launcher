//! Checked inline Rename Variable workflow for the retained Pad.
use super::*;
use gpui_kit::component::native_menu::NativeMenu;
use multi_launcher::calculation_pad::{RenamePreview, RenameScope};

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = calculation_pad, no_json)]
pub(super) struct RenameClickedVariable {
    serial: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    basis: EvaluationBasis,
    caret: usize,
    name: String,
    scope: RenameScope,
}

impl Target {
    fn at(session: &CalculationPadSession, caret: usize) -> Result<Self, String> {
        let basis = session.evaluation_basis().ok_or("No document is open.")?;
        let (name, scope) = session.rename_target(caret)?;
        Ok(Self {
            basis,
            caret,
            name,
            scope,
        })
    }
}

struct MenuReceipt {
    serial: u64,
    host: HostAuthorityReceipt,
    basis: EvaluationBasis,
    caret: usize,
}

struct Panel {
    serial: u64,
    host: HostAuthorityReceipt,
    target: Target,
    input: Entity<InputState>,
    _input_subscription: Subscription,
    preview: Option<(String, RenamePreview)>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    menu: Option<MenuReceipt>,
    panel: Option<Panel>,
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    fn next_serial(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    pub(super) fn clear_menu(&mut self) {
        self.menu = None;
    }

    pub(super) fn has_active_composition(&self, cx: &App) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|panel| panel.input.read(cx).has_active_composition())
    }
}

impl CalculationPadView {
    fn rename_source_matches(&self, session: &CalculationPadSession, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        !editor.has_active_composition()
            && session
                .source()
                .is_some_and(|source| source == editor.value().as_str())
    }

    fn rename_authority(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(HostAuthorityReceipt, EvaluationBasis)> {
        if !self.parent_actions_available(window, cx) || self.rename.is_open() || self.pending_copy
        {
            return None;
        }
        let session = self.session.as_ref()?;
        if !self.rename_source_matches(session, cx) {
            return None;
        }
        Some((self.host_authority_receipt()?, session.evaluation_basis()?))
    }

    fn rename_menu_at(
        &mut self,
        menu: NativeMenu,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NativeMenu {
        self.rename.clear_menu();
        let Some((host, basis)) = self.rename_authority(window, cx) else {
            return menu;
        };
        let serial = self.rename.next_serial();
        self.rename.menu = Some(MenuReceipt {
            serial,
            host,
            basis,
            caret,
        });
        menu.menu(
            "Rename Variable…",
            Box::new(RenameClickedVariable { serial }),
        )
    }

    pub(super) fn source_rename_menu(
        &mut self,
        menu: NativeMenu,
        editor: &Entity<TextareaState>,
        expected_basis: Option<EvaluationBasis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NativeMenu {
        if &self.editor != editor
            || self
                .session
                .as_ref()
                .and_then(CalculationPadSession::evaluation_basis)
                != expected_basis
        {
            return menu;
        }
        let Some(caret) = self.editor.read(cx).context_menu_offset() else {
            return menu;
        };
        self.rename_menu_at(menu, caret, window, cx)
    }

    pub(super) fn open_rename_keyboard_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editor.focus_handle(cx).is_focused(window) {
            return false;
        }
        let editor = self.editor.read(cx);
        let caret = editor.cursor();
        let anchor = editor.input_bounds().origin;
        let menu = self.rename_menu_at(NativeMenu::new(), caret, window, cx);
        if menu.is_empty() {
            return false;
        }
        menu.show(anchor, window, cx);
        true
    }

    pub(super) fn open_clicked_rename(
        &mut self,
        action: &RenameClickedVariable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .rename
            .menu
            .as_ref()
            .is_none_or(|receipt| receipt.serial != action.serial)
        {
            return;
        }
        let Some(receipt) = self.rename.menu.take() else {
            return;
        };
        let Some((host, basis)) = self.rename_authority(window, cx) else {
            return;
        };
        if basis == receipt.basis && self.host_authority_is_current(&receipt.host, window, cx) {
            self.open_rename_at(host, receipt.caret, window, cx);
        }
    }

    pub(super) fn open_rename_at_caret(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editor.focus_handle(cx).is_focused(window) {
            return false;
        }
        let Some((host, _)) = self.rename_authority(window, cx) else {
            return false;
        };
        let caret = self.editor.read(cx).cursor();
        self.open_rename_at(host, caret, window, cx);
        true
    }

    fn open_rename_at(
        &mut self,
        host: HostAuthorityReceipt,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        match Target::at(session, caret) {
            Ok(target) => self.open_rename_panel(host, target, window, cx),
            Err(error) => {
                self.message = Some(error);
                cx.notify();
            }
        }
    }

    fn open_rename_panel(
        &mut self,
        host: HostAuthorityReceipt,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename.menu = None;
        let serial = self.rename.next_serial();
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |view: &mut Self, changed, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(panel) = view.rename.panel.as_mut()
                    && panel.serial == serial
                    && panel.input == *changed
                {
                    panel.preview = None;
                    panel.error = None;
                    cx.notify();
                }
            },
        );
        self.rename.panel = Some(Panel {
            serial,
            host,
            target,
            input: input.clone(),
            _input_subscription: subscription,
            preview: None,
            error: None,
        });
        self.result_context = None;
        self.message = None;
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn rename_panel_is_current(
        &self,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.rename.panel.as_ref().is_some_and(|panel| {
            panel.serial == serial
                && self.current(window, cx)
                && self.host_authority_is_current(&panel.host, window, cx)
        })
    }

    pub(super) fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.rename.panel.take().is_none() {
            return false;
        }
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn preview_rename(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rename_panel_is_current(serial, window, cx)
            || !self
                .session
                .as_ref()
                .is_some_and(|session| self.rename_source_matches(session, cx))
        {
            return;
        }
        let (Some(panel), Some(session)) = (self.rename.panel.as_mut(), self.session.as_ref())
        else {
            return;
        };
        if Some(panel.target.basis) != session.evaluation_basis()
            || panel.input.read(cx).has_active_composition()
        {
            return;
        }
        let draft = panel.input.read(cx).value().to_string();
        match session.preview_rename(panel.target.caret, &draft) {
            Ok(preview) => {
                panel.preview = Some((draft, preview));
                panel.error = None;
            }
            Err(error) => {
                panel.preview = None;
                panel.error = Some(error);
            }
        }
        cx.notify();
    }

    fn apply_rename(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rename_panel_is_current(serial, window, cx)
            || !self
                .session
                .as_ref()
                .is_some_and(|session| self.rename_source_matches(session, cx))
        {
            return;
        }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        let (Some(panel), Some(session)) = (self.rename.panel.as_mut(), self.session.as_mut())
        else {
            return;
        };
        let Some((draft, preview)) = &panel.preview else {
            return;
        };
        let input = panel.input.read(cx);
        if input.has_active_composition() || input.value().as_str() != draft {
            return;
        }
        match session.apply_rename(preview) {
            Ok(true) => {
                self.completion_suppressed_revision = session.document_incarnation().zip(session.revision());
                self.revoke_copy();
                self.set_editor_from_session(window, cx);
                self.close_rename(window, cx);
            }
            Ok(false) => {
                panel.error = Some("No rename was applied.".into());
                cx.notify();
            }
            Err(error) => {
                panel.preview = None;
                panel.error = Some(error);
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CalculationPadSession, Target};
    use multi_launcher::platform::app_data::AppDataRoot;

    #[test]
    fn pad_rename_checks_clicked_target_and_rejects_a_retired_basis() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let source = "x = 2 # keep\ny = x * 3\nx + y";
        session.replace_source(source).unwrap();
        let caret = Target::at(&session, 0).unwrap();
        let clicked = Target::at(&session, source.find("y =").unwrap()).unwrap();
        assert_eq!(caret.name, "x");
        assert_eq!(clicked.name, "y");

        let preview = session.preview_rename(clicked.caret, "total").unwrap();
        assert_eq!(preview.occurrence_count(), 2);
        assert_eq!(
            preview.replacement_source(),
            "x = 2 # keep\ntotal = x * 3\nx + total"
        );
        session.replace_source(format!("{source}\n0")).unwrap();
        assert_ne!(Target::at(&session, clicked.caret).unwrap(), clicked);
        assert!(session.apply_rename(&preview).is_err());
        assert_eq!(session.source(), Some("x = 2 # keep\ny = x * 3\nx + y\n0"));
    }
}

impl CalculationPadView {
    pub(super) fn render_rename(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let panel = self.rename.panel.as_ref()?;
        let serial = panel.serial;
        let session = self.session.as_ref()?;
        let current = session.evaluation_basis() == Some(panel.target.basis)
            && session.pending_transition().is_none();
        let draft = panel.input.read(cx).value();
        let preview = panel.preview.as_ref().and_then(|(value, preview)| {
            (current && draft.as_str() == value && session.rename_preview_is_current(preview))
                .then_some(preview)
        });
        let metrics = appearance::current(cx).metrics;
        let scope = match panel.target.scope {
            RenameScope::Document => "Document scope, including loop bindings".into(),
            RenameScope::Parameter { owner_line } => {
                format!("Parameter of function at r{}", owner_line + 1)
            }
            RenameScope::Function { owner_line } => {
                format!("Function declared at r{}", owner_line + 1)
            }
        };
        let mut group = layout::inline_card(cx)
            .id("calculation-pad-rename")
            .mt(px(4.0))
            .w_full()
            .max_w(px(564.0))
            .min_w_0()
            .child(
                Label::new("Rename Variable")
                    .id("rename-title")
                    .text_size(px(metrics.heading_text_size)),
            )
            .child(Label::new(format!("{} · {scope}", panel.target.name)).id("rename-scope"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(metrics.item_spacing_x))
                    .child(Label::new("New name:").id("rename-name-label"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .max_w(px(280.0))
                            .child(Input::new(&panel.input).small().aria_label("New name")),
                    )
                    .child(
                        Button::new("pad-rename-preview")
                            .label("Preview")
                            .small()
                            .disabled(!current)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.preview_rename(serial, window, cx)
                            })),
                    )
                    .child(
                        Button::new("pad-rename-apply")
                            .label("Apply")
                            .small()
                            .disabled(preview.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.apply_rename(serial, window, cx)
                            })),
                    )
                    .child(
                        Button::new("pad-rename-cancel")
                            .label("Cancel")
                            .small()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.rename_panel_is_current(serial, window, cx) {
                                    view.close_rename(window, cx);
                                }
                            })),
                    ),
            );
        if !current {
            group = group.child(
                Label::new("Document changed; start a new rename.")
                    .id("rename-stale-document")
                    .text_color(cx.theme().warning),
            );
        } else if panel.preview.is_some() && preview.is_none() {
            group = group.child(
                Label::new("Related references changed; preview again.")
                    .id("rename-stale-preview")
                    .text_color(cx.theme().warning),
            );
        }
        if let Some(error) = &panel.error {
            group = group.child(
                Label::new(error.clone())
                    .id("rename-error")
                    .text_color(cx.theme().warning),
            );
        }
        if let Some(preview) = preview {
            let lines = preview.affected_lines();
            let before: Vec<_> = session.source().unwrap_or_default().lines().collect();
            let after: Vec<_> = preview.replacement_source().lines().collect();
            group = group
                .child(
                    Label::new(format!(
                        "{} occurrence(s) on {} physical line(s)",
                        preview.occurrence_count(),
                        lines.len()
                    ))
                    .id("rename-occurrences"),
                )
                .child(
                    div()
                        .id("rename-affected-lines")
                        .flex()
                        .flex_col()
                        .max_h(px(150.0))
                        .overflow_y_scroll()
                        .children(lines.iter().map(|&line| {
                            Label::new(format!(
                                "r{}: {} → {}",
                                line + 1,
                                before.get(line).copied().unwrap_or(""),
                                after.get(line).copied().unwrap_or(""),
                            ))
                            .id(("rename-affected-line", line))
                            .truncate()
                        })),
                );
        }
        Some(group)
    }
}
