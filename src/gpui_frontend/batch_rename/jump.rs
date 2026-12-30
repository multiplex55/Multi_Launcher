//! Batch Renamer Jump moves focus to measured controls. Activation remains explicit.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
struct Scope {
    mount: MountIdentity,
    revision: u64,
    scan: Option<RenameScanGeneration>,
    projection_ready: bool,
    visible: u64,
    filter: String,
    folders_open: bool,
    expanded: Vec<usize>,
    new_rule_kind: RuleKind,
    rule_chooser: Option<u64>,
    protect: bool,
    recursive: bool,
    rules: Vec<(u64, RuleKind, Vec<String>)>,
    confirmation: Option<(u64, usize)>,
    popout: bool,
    picking: bool,
    journal_ready: bool,
    busy: bool,
    receipts: Vec<(String, bool, bool, usize)>,
    displayed_receipt: Option<String>,
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
    offsets: Option<(Pixels, Pixels, Pixels, Pixels)>,
}

impl Panel {
    fn matches(&self, scope: Option<&Scope>, offsets: (Pixels, Pixels, Pixels, Pixels)) -> bool {
        scope == Some(&self.scope) && self.offsets == Some(offsets)
    }
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn button(&self, button: Button, name: impl Into<String>, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return button.into_any_element(); };
        let name = name.into();
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.clone()).or_insert_with(|| app.focus_handle().tab_stop(true)).clone();
        let button = panel.core.reserve_button_hint(button.track_focus(&focus), 128, order, app);
        panel.core.wrap(button, name, label, TargetKind::Button, order, self.draft.clone(), app)
    }

    pub(super) fn checkbox(&self, control: Checkbox, name: impl Into<String>, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return control.into_any_element(); };
        let name = name.into();
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.clone()).or_insert_with(|| app.focus_handle().tab_stop(true)).clone();
        panel.core.wrap(control.track_focus(&focus).tab_stop(true), name, label, TargetKind::Checkbox, order, self.draft.clone(), app)
    }

    pub(super) fn selector(&self, control: impl IntoElement, focus: &FocusHandle, name: &str, label: &str, order: u64, app: &App) -> AnyElement {
        let Some(panel) = &self.panel else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.to_owned(), focus.clone());
        panel.core.wrap(control, name.to_owned(), label, TargetKind::ComboBox, order, self.draft.clone(), app)
    }

    pub(super) fn input(&self, control: impl IntoElement, input: &Entity<InputState>, name: String, label: &str, order: u64, app: &App) -> AnyElement {
        let Some(panel) = &self.panel else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.clone(), input.focus_handle(app));
        panel.core.wrap(control, name, label, TargetKind::TextEntry, order, self.draft.clone(), app)
    }
}

impl BatchRenameView {
    fn jump_offsets(&self) -> (Pixels, Pixels, Pixels, Pixels) {
        (self.body_scroll.offset().y, self.horizontal_scroll.offset().x,
            self.scroll.0.borrow().base_handle.offset().y,
            self.confirmation_scroll.offset().y)
    }

    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.current(self.mount) || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || self.picker.is_some() || self.filter.read(cx).has_active_composition()
            || self.rules.iter().flat_map(|rule| &rule.fields).any(|input| input.read(cx).has_active_composition())
        { return None; }
        let state = runtime(&self.worker);
        let mut expanded = self.expanded_folders.iter().copied().collect::<Vec<_>>();
        expanded.sort_unstable();
        Some(Scope {
            mount: self.mount,
            revision: self.revision,
            scan: self.review.as_ref().map(|review| review.snapshot.generation()),
            projection_ready: self.review.as_ref().is_some_and(|review| review.projection.is_some()),
            visible: self.review.as_ref().map_or(0, |review| review.visible_epoch),
            filter: self.filter.read(cx).value().to_string(),
            folders_open: self.folders_open,
            expanded,
            new_rule_kind: self.new_rule_kind,
            rule_chooser: self.rule_chooser.as_ref().map(|chooser| chooser.opening()),
            protect: self.protect,
            recursive: self.recursive,
            rules: self.rules.iter().map(|rule| (rule.id, rule.kind,
                rule.fields.iter().map(|input| input.read(cx).value().to_string()).collect())).collect(),
            confirmation: self.confirmation.as_ref().map(|_| (self.confirmation_revision, self.confirmation_page)),
            popout: self.popout,
            picking: self.picker.is_some(),
            journal_ready: state.journal_ready,
            busy: state.operation_active,
            receipts: state.receipts.iter().map(|r| (r.id().to_owned(), r.status().can_undo(),
                blocks_apply(r.status()), r.remaining_undo_count())).collect(),
            displayed_receipt: self.displayed_receipt.clone(),
        })
    }

    pub(super) fn prepare_jump(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prior = self.jump.panel.take();
        let Some(scope) = self.jump_scope(window, cx) else { self.jump = Paint::default(); return None; };
        let Some(root) = self.root.upgrade() else { self.jump = Paint::default(); return None; };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            old => {
                let focus = old.filter(|p| p.borrow().scope.mount == scope.mount)
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus)).unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope, core: scoped_jump::ScopedJump::new("batch-rename", root.read(cx).search_jump_mode.fresh()), focus, offsets: None,
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else { self.jump = Paint::default(); return None; };
        let generation = panel.borrow().core.generation;
        let publisher = panel.borrow().core.publish(draft.clone(), cx, move |view, frame, window, cx, changed| {
            let Some(panel) = &view.jump.panel else { return; };
            let mut panel = panel.borrow_mut();
            if panel.core.generation != generation { return; }
            panel.offsets = Some(view.jump_offsets());
            let Panel { core, focus, .. } = &mut *panel;
            focus.retain(|name, handle| frame.has_target(&core.id(name.clone())) || handle.is_focused(window));
            let repaint = if window.is_window_active() && view.owns_focus(window, cx) {
                core.controller.reconcile_frame(Some(frame))
                    || (changed && core.controller.is_active() && frame.matches_active_session)
            } else { core.controller.retire() };
            if repaint { cx.notify(); }
        });
        self.jump = Paint { panel: Some(panel), draft: Some(draft) };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_batch_rename_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump.panel else { return false; };
        let mut panel = panel.borrow_mut();
        let held = receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel.focus.iter().any(|(name, h)| !name.starts_with("input/") && h.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) { return false; }
        if !self.current(self.mount) || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active() || !self.owns_focus(window, cx) || window.has_active_prompt()
            || window.has_active_dialog(cx) || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !panel.matches(self.jump_scope(window, cx).as_ref(), self.jump_offsets())
            || !self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                && checked_active_dialog_owner(window).ok().flatten() == Some(native))
            || !self.popout && self.root.upgrade().is_none_or(|root| {
                let root = root.read(cx);
                root.floating_workspace.active_capture().is_some() || root.floating_workspace.focused_window() != Some(KEY)
                    || root.root_menu_or_dialog_open(&window.context_stack())
            })
        {
            panel.core.controller.retire();
            cx.notify();
            return false;
        }
        if held { return true; }
        let Panel { core, focus, .. } = &mut *panel;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core.controller.process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode.held_owned_vkeys.extend(core.controller.held_owned_vkeys.drain());
        });
        if let Some(id) = outcome.selected_target
            && frame.as_ref().is_some_and(|f| f.generation == core.generation && f.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = focus.get(name)
        { handle.focus(window, cx); }
        if retired || outcome.repaint { cx.notify(); window.refresh(); }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn batch_rename_jump_rejects_replaced_rows_scroll_and_confirmation() {
        let scope = Scope {
            mount: MountIdentity { generation: 1, session_epoch: 1 },
            revision: 4,
            scan: Some(RenameScanGeneration(2)),
            projection_ready: true,
            visible: 8,
            filter: String::new(),
            folders_open: false,
            expanded: Vec::new(),
            new_rule_kind: RuleKind::Prefix,
            rule_chooser: None,
            protect: true,
            recursive: false,
            rules: Vec::new(),
            confirmation: None,
            popout: false,
            picking: false,
            journal_ready: true,
            busy: false,
            receipts: Vec::new(),
            displayed_receipt: None,
        };
        let offsets = (px(0.), px(0.), px(10.), px(0.));
        let mut panel = Panel {
            scope: scope.clone(),
            core: scoped_jump::ScopedJump::new("batch-rename", JumpModeController::new(true, Default::default(), Default::default())),
            focus: HashMap::new(),
            offsets: Some(offsets),
        };
        assert!(panel.matches(Some(&scope), offsets));
        assert!(!panel.matches(Some(&Scope { visible: 9, ..scope.clone() }), offsets));
        assert!(!panel.matches(Some(&Scope { revision: 5, ..scope.clone() }), offsets));
        assert!(!panel.matches(Some(&Scope { new_rule_kind: RuleKind::Number, ..scope.clone() }), offsets));
        assert!(!panel.matches(Some(&Scope { rule_chooser: Some(12), ..scope.clone() }), offsets));
        assert!(!panel.matches(Some(&Scope { confirmation: Some((1, 0)), ..scope.clone() }), offsets));
        assert!(!panel.matches(Some(&scope), (px(0.), px(0.), px(11.), px(0.))));
        let confirmation = Scope { confirmation: Some((1, 0)), ..scope.clone() };
        panel.scope = confirmation.clone();
        assert!(!panel.matches(Some(&Scope { confirmation: Some((1, 1)), ..confirmation }), offsets));
        assert!(!panel.matches(None, offsets));
    }
}
