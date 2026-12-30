//! Jump focuses the current setup controls. Activation remains with each control.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    owner: u64,
    host: WindowId,
    visibility: u64,
    selection: u64,
    catalog: u64,
    draft: SetupDraft,
    busy: bool,
    running: bool,
    popout: bool,
    scroll: gpui::Point<Pixels>,
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn button(&self, button: Button, name: &str, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return button.into_any_element(); };
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.to_owned()).or_insert_with(|| app.focus_handle().tab_stop(true)).clone();
        let button = panel.core.reserve_button_hint(button.track_focus(&focus), 16, order, app);
        panel.core.wrap(button, name.to_owned(), label, TargetKind::Button, order, self.draft.clone(), app)
    }

    pub(super) fn checkbox(&self, control: Checkbox, name: &str, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.to_owned()).or_insert_with(|| app.focus_handle().tab_stop(true)).clone();
        panel.core.wrap(control.track_focus(&focus).tab_stop(true), name.to_owned(), label, TargetKind::Checkbox, order, self.draft.clone(), app)
    }

    pub(super) fn selector(&self, control: impl IntoElement, focus: FocusHandle, name: &str, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.to_owned(), focus);
        panel.core.wrap(control, name.to_owned(), label, TargetKind::ComboBox, order, self.draft.clone(), app)
    }

    pub(super) fn input(&self, control: impl IntoElement, input: &Entity<InputState>, name: &str, label: &str, order: u64, enabled: bool, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.to_owned(), input.focus_handle(app));
        panel.core.wrap(control, name.to_owned(), label, TargetKind::TextEntry, order, self.draft.clone(), app)
    }
}

impl ScreenRecorderSetup {
    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        if self.admission.is_fenced() || !self.presentation_current(root, window, cx)
            || self.has_active_composition(cx) || window.has_active_prompt()
            || ["PopupMenu", "Dialog", "AlertDialog"].iter().any(|name|
                context_stack_has_primary(&window.context_stack(), name)) { return None; }
        Some(Scope {
            mount: self.mount.generation(), owner: self.mount.owner_identity(), host: self.host,
            visibility: root.root_visibility.request_revision.load(Ordering::Acquire),
            selection: self.selection_revision, catalog: self.catalog_generation, draft: self.draft.clone(),
            busy: self.is_busy() || self.rehosting, running: self.run_active, popout: self.popout,
            scroll: self.scroll.offset(),
        })
    }

    pub(super) fn prepare_jump(&mut self, window: &Window, cx: &mut Context<Self>) -> (Paint, Option<AnyElement>) {
        let prior = self.jump.take();
        let Some(scope) = self.jump_scope(window, cx) else { return (Paint::default(), None); };
        let Some(root) = self.root.upgrade() else { return (Paint::default(), None); };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            old => {
                let focus = old.filter(|p| p.borrow().scope.mount == scope.mount && p.borrow().scope.owner == scope.owner)
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus)).unwrap_or_default();
                Rc::new(RefCell::new(Panel { scope, core: scoped_jump::ScopedJump::new(
                    "screen-recorder-setup", root.read(cx).search_jump_mode.fresh()), focus }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else { return (Paint::default(), None); };
        let generation = panel.borrow().core.generation;
        let publisher = panel.borrow().core.publish(draft.clone(), cx, move |view, frame, window, cx, changed| {
            let Some(panel) = &view.jump else { return; };
            let mut panel = panel.borrow_mut();
            if panel.core.generation != generation { return; }
            let Panel { core, focus, .. } = &mut *panel;
            focus.retain(|name, handle| frame.has_target(&core.id(name.clone())) || handle.is_focused(window));
            let repaint = if window.is_window_active() && view.owns_focus(window, cx) {
                core.controller.reconcile_frame(Some(frame))
                    || (changed && core.controller.is_active() && frame.matches_active_session)
            } else { core.controller.retire() };
            if repaint { cx.notify(); }
        });
        self.jump = Some(panel.clone());
        (Paint { panel: Some(panel), draft: Some(draft) }, Some(publisher))
    }

    pub(in crate::gpui_frontend) fn handle_recorder_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump else { return false; };
        let mut panel = panel.borrow_mut();
        let held = receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel.focus.iter().any(|(name, handle)| !name.starts_with("input/") && handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) { return false; }
        if !window.is_window_active() || window.has_active_dialog(cx) || !self.owns_focus(window, cx)
            || !scoped_jump::host_matches(self.native, checked_native_window(window).ok().flatten() == self.native,
                true, window.is_window_active(), receipt)
            || self.jump_scope(window, cx).as_ref() != Some(&panel.scope) {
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
            && frame.as_ref().is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = focus.get(name) { handle.focus(window, cx); }
        if retired || outcome.repaint { cx.notify(); window.refresh(); }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn recorder_jump_scope_rejects_changed_mount_draft_catalog_and_scroll() {
        let scope = || Scope {
            mount: 2, owner: 3, host: WindowId::from(4), visibility: 5,
            selection: 6, catalog: 7, draft: SetupDraft::default(), busy: false,
            running: false, popout: false, scroll: point(px(0.), px(0.)),
        };
        let current = scope();
        assert!(current == scope());
        let mut stale = scope();
        stale.mount += 1;
        assert!(current != stale);
        let mut stale = scope();
        stale.draft.duration_seconds = "60".into();
        assert!(current != stale);
        let mut stale = scope();
        stale.catalog += 1;
        assert!(current != stale);
        let mut stale = scope();
        stale.scroll = point(px(0.), px(12.));
        assert!(current != stale);
        let mut stale = scope();
        stale.running = true;
        assert!(current != stale);
    }
}
