//! Jump focuses current Search and Replace controls without invoking their actions.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    mount: MountIdentity,
    host: Option<WindowId>,
    native: Option<NativeWindow>,
    visibility: u64,
    popout: bool,
    root: Option<PathBuf>,
    fields: Vec<SharedString>,
    options: (bool, bool, bool, bool, bool, FileSort),
    revision: u64,
    file_view_revision: u64,
    review: Option<(SearchGeneration, usize, Option<usize>, Arc<HashSet<MatchId>>)>,
    candidate: Option<(ReplacementRevision, ReplacementCandidateReadiness)>,
    pending: Option<SearchGeneration>,
    preview_running: bool,
    confirmation: Option<(u64, usize)>,
    confirming: bool,
    runtime: (bool, bool, Vec<(String, ReplaceTransactionStatus)>),
}

struct Panel {
    scope: Scope,
    offsets: Option<(Pixels, Pixels, Pixels, Pixels)>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn fixed_button(
        &self, button: Button, name: &str, label: &str, order: u64,
        focus: &FocusHandle, cx: &App,
    ) -> AnyElement {
        let button = button.track_focus(focus);
        let Some(panel) = &self.panel else { return button.into_any_element(); };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.into(), focus.clone());
        panel.core.wrap(button, name.into(), label, TargetKind::Button, order, self.draft.clone(), cx)
    }

    pub(super) fn button(
        &self, button: Button, name: impl Into<String>, label: &str,
        order: u64, enabled: bool, cx: &App,
    ) -> AnyElement {
        let name = name.into();
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.clone())
            .or_insert_with(|| cx.focus_handle()).clone();
        panel.core.wrap(button.track_focus(&focus), name, label, TargetKind::Button,
            order, self.draft.clone(), cx)
    }

    pub(super) fn selectable(
        &self, button: Button, name: &'static str, label: &'static str, order: u64, cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else { return button.into_any_element(); };
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.into()).or_insert_with(|| cx.focus_handle()).clone();
        let button = panel.core.reserve_button_hint(button.track_focus(&focus), 128, order, cx);
        panel.core.wrap(button, name.into(), label, TargetKind::Selectable,
            order, self.draft.clone(), cx)
    }

    pub(super) fn checkbox(
        &self, control: Checkbox, name: String, label: &str,
        order: u64, enabled: bool, cx: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return control.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel.focus.entry(name.clone())
            .or_insert_with(|| cx.focus_handle()).clone();
        panel.core.wrap(control.track_focus(&focus).tab_stop(true), name, label,
            TargetKind::Checkbox, order, self.draft.clone(), cx)
    }

    pub(super) fn field(
        &self, control: impl IntoElement, name: &str, label: &str,
        order: u64, focus: FocusHandle, cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else { return control.into_any_element(); };
        let mut panel = panel.borrow_mut();
        let name = format!("input/{name}");
        panel.focus.insert(name.clone(), focus);
        panel.core.wrap(control, name, label, TargetKind::TextEntry,
            order, self.draft.clone(), cx)
    }
}

impl SearchReplaceView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.current(self.mount) || self.picker.is_some()
            || self.query.read(cx).has_active_composition()
            || self.replacement.read(cx).has_active_composition()
            || self.file_filter.read(cx).has_active_composition()
            || self.filter_inputs.iter().any(|input| input.read(cx).has_active_composition())
        { return None; }
        let root = self.root.upgrade()?;
        let visibility = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let runtime = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut fields = vec![
            self.query.read(cx).value(),
            self.replacement.read(cx).value(),
            self.file_filter.read(cx).value(),
        ];
        fields.extend(self.filter_inputs.iter().map(|input| input.read(cx).value()));
        Some(Scope {
            mount: self.mount,
            host: Some(self.host.window_id()),
            native: self.native,
            visibility,
            popout: self.popout,
            root: self.scope.root.as_ref().map(|root| root.as_path().to_path_buf()),
            fields,
            options: (self.scope.recursive, self.scope.regex, self.scope.case_sensitive,
                self.replacement_captures, self.advanced, self.file_sort),
            revision: self.revision,
            file_view_revision: self.file_view_revision,
            review: self.review.as_ref().map(|review| (
                review.result.generation(), review.file, review.inspected, review.approved.clone(),
            )),
            candidate: self.review.as_ref().and_then(|r| r.candidate.as_ref())
                .map(|c| (c.replacement_revision(), c.readiness())),
            pending: self.pending.as_ref().map(|ticket| ticket.generation()),
            preview_running: self.preview_running,
            confirmation: self.confirmation.as_ref().map(|_| (self.confirmation_revision, self.confirmation_page)),
            confirming: self.confirming,
            runtime: (runtime.busy, runtime.error.is_some(),
                runtime.receipts.iter().map(|r| (r.id().to_owned(), r.status())).collect()),
        })
    }

    fn jump_offsets(&self) -> (Pixels, Pixels, Pixels, Pixels) {
        (self.body_scroll.offset().y,
            self.files_scroll.0.borrow().base_handle.offset().y,
            self.matches_scroll.0.borrow().base_handle.offset().y,
            self.confirmation_scroll.offset().y)
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prior = std::mem::take(&mut self.jump).panel;
        let scope = self.jump_scope(cx)?;
        let root = self.root.upgrade()?;
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            previous => {
                let focus = previous.filter(|panel| panel.borrow().scope.mount == scope.mount)
                    .map(|panel| std::mem::take(&mut panel.borrow_mut().focus)).unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope, offsets: None, focus,
                    core: scoped_jump::ScopedJump::new("search-replace", root.read(cx).search_jump_mode.fresh()),
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else { return None; };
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

    pub(in crate::gpui_frontend) fn handle_search_replace_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump.panel else { return false; };
        let mut panel = panel.borrow_mut();
        let held = receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel.focus.iter().any(|(name, handle)| !name.starts_with("input/") && handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) { return false; }
        let host_current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            self.native.is_some_and(|native| native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity))
                && json_utility::native_host_current(&root.root_visibility, panel.scope.visibility, self.native, self.popout)
                && (self.popout || (root.floating_workspace.active_capture().is_none()
                && root.floating_workspace.focused_window() == Some(KEY)
                && !root.root_menu_or_dialog_open(&window.context_stack())))
        });
        if !host_current || !window.is_window_active() || window.has_active_prompt()
            || window.has_active_dialog(cx) || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !self.owns_focus(window, cx) || self.jump_scope(cx).as_ref() != Some(&panel.scope)
            || panel.offsets != Some(self.jump_offsets())
        {
            panel.core.controller.retire();
            let consumed = scoped_jump::consume_owned_held(&mut panel.core.controller, receipt);
            let _ = self.root.update(cx, |root, _| {
                root.search_jump_mode.held_owned_vkeys.extend(panel.core.controller.held_owned_vkeys.drain());
            });
            cx.notify();
            return consumed;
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
    fn search_replace_jump_scope_retires_on_review_confirmation_or_mount_change() {
        let scope = Scope {
            mount: MountIdentity { generation: 1, session_epoch: 2 },
            host: None,
            native: None,
            visibility: 1,
            popout: false, root: None, fields: vec!["needle".into()],
            options: (false, false, false, false, false, FileSort::Path),
            revision: 1, file_view_revision: 1, review: None, candidate: None,
            pending: None, preview_running: false, confirmation: None, confirming: false,
            runtime: (false, false, Vec::new()),
        };
        let mut changed = scope.clone();
        changed.options.1 = true;
        assert!(scope != changed);
        changed = scope.clone();
        changed.options.3 = true;
        assert!(scope != changed);
        changed = scope.clone();
        changed.options.5 = FileSort::MatchCount;
        assert!(scope != changed);
        changed = scope.clone();
        changed.confirmation = Some((1, 0));
        assert!(scope != changed);
        let mut next_page = changed.clone();
        next_page.confirmation = Some((1, 1));
        assert!(changed != next_page);
        changed = scope.clone();
        changed.fields[0] = "changed".into();
        assert!(scope != changed);
        changed = scope.clone();
        changed.mount.generation += 1;
        assert!(scope != changed);
        changed = scope.clone();
        changed.file_view_revision += 1;
        assert!(scope != changed);
    }
}
