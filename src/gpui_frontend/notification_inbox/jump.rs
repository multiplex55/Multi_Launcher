//! Jump focuses the current Inbox controls. Their existing listeners own effects.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, rc::Rc};

type Draft = Rc<RefCell<JumpGeometryDraft>>;

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    mount: MountIdentity,
    popout: bool,
    selected: Option<InboxFactId>,
    filter: ReadFilter,
    filters: Filters,
    page: usize,
    clear: Option<u64>,
    settings: Option<u64>,
    busy: bool,
    notice: Option<String>,
    fields: Vec<SharedString>,
    rows: Vec<(InboxFactId, i64, bool, bool)>,
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    draft: Option<Draft>,
    handles: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<Vec<(TargetId, FocusHandle)>>,
}

impl Jump {
    pub(super) fn new(controller: JumpModeController) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("notification-inbox", controller),
            scope: None,
            draft: None,
            handles: Default::default(),
            targets: Default::default(),
        }
    }

    pub(super) fn retire(&mut self) -> bool {
        let retired = self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
        self.targets.get_mut().clear();
        retired
    }

    pub(super) fn rehost(&mut self) {
        self.retire();
        let mut controller = self.core.controller.fresh();
        controller
            .held_owned_vkeys
            .extend(self.core.controller.held_owned_vkeys.drain());
        *self = Self::new(controller);
    }

    pub(super) fn button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        self.control(button, name, label, enabled, TargetKind::Button, cx)
    }

    pub(super) fn fixed_button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        focus: &FocusHandle,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            button.track_focus(focus),
            name,
            label,
            TargetKind::Button,
            focus.clone(),
            cx,
        )
    }

    pub(super) fn choice(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        self.control(button, name, label, enabled, TargetKind::Selectable, cx)
    }

    fn control(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        kind: TargetKind,
        cx: &App,
    ) -> AnyElement {
        if !enabled || self.draft.is_none() {
            return button.into_any_element();
        }
        let focus = self
            .handles
            .borrow_mut()
            .entry(name.into())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        self.wrap(button.track_focus(&focus), name, label, kind, focus, cx)
    }

    pub(super) fn input(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        input: &Entity<InputState>,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            element,
            name,
            label,
            TargetKind::TextEntry,
            input.read(cx).focus_handle(cx),
            cx,
        )
    }

    fn wrap(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else {
            return element.into_any_element();
        };
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push((self.core.id(name), focus));
        self.core
            .wrap(element, name.into(), label, kind, order, Some(draft), cx)
    }
}

pub(super) fn observe(
    focus: &FocusHandle,
    mount: utility_mount::MountReceipt,
    window: &mut Window,
    cx: &mut Context<InboxView>,
) -> (Subscription, Subscription) {
    let blur_mount = mount.clone();
    let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
        if blur_mount.is_current() && blur_mount.matches(&view.receipt) && view.jump.retire() {
            cx.notify();
        }
    });
    let activation = cx.observe_window_activation(window, move |view, window, cx| {
        if !window.is_window_active()
            && mount.is_current()
            && mount.matches(&view.receipt)
            && view.jump.retire()
        {
            cx.notify();
        }
    });
    (blur, activation)
}

impl InboxView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.is_current(self.mount) || self.presentation.rehosting || self.composing(cx) {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let mut fields = vec![
            self.search.read(cx).value(),
            self.app_filter.read(cx).value(),
        ];
        if let Some(editor) = &self.settings {
            fields.extend([
                editor.days.read(cx).value(),
                editor.maximum.read(cx).value(),
            ]);
        }
        Some(Scope {
            mount: self.mount,
            popout: self.presentation.popout,
            selected: self.selected.clone(),
            filter: self.filter,
            filters: self.filters,
            page: self.page,
            clear: self.clear.as_ref().map(|clear| clear.generation),
            settings: self.settings.as_ref().map(|_| self.settings_revision),
            busy: self.write_busy(),
            notice: self.notice.clone(),
            fields,
            rows: snapshot
                .records()
                .map(|row| (row.id(), row.updated_at(), row.read(), row.pinned()))
                .collect(),
        })
    }

    pub(super) fn begin_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.jump.core.controller.enabled() {
            return None;
        }
        let scope = self.jump_scope(cx);
        if self.jump.scope != scope {
            self.jump.retire();
            self.jump.scope = scope;
        }
        self.jump.targets.get_mut().clear();
        self.jump.draft = self
            .jump
            .scope
            .as_ref()
            .and_then(|_| self.jump.core.begin());
        let draft = self.jump.draft.clone()?;
        let slot = self.jump.core.frame.clone();
        Some(
            self.jump
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.presentation.host != window.window_handle()
                    {
                        return;
                    }
                    if view.jump.scope != view.jump_scope(cx)
                        || !window.is_window_active()
                        || !view.owns_focus(window, cx)
                    {
                        if view.jump.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(in crate::gpui_frontend) fn handle_inbox_jump(
        &mut self,
        root: &mut RootWindow,
        allowed: bool,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !allowed
            || !self.owns_focus(window, cx)
            || window.has_active_prompt()
            || self.presentation.rehosting
            || root.restart_admission.is_fenced()
            || (!self.presentation.popout && root.floating_workspace.active_capture().is_some())
            || !self.host_current(root)
            || self.jump.scope.is_none()
            || self.jump.scope != self.jump_scope(cx)
        {
            if self.jump.retire() {
                cx.notify();
            }
            return false;
        }
        let core = &mut self.jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        root.search_jump_mode
            .held_owned_vkeys
            .extend(core.controller.held_owned_vkeys.drain());
        let focus = outcome.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != core.generation || !frame.has_target(id) {
                return None;
            }
            self.jump
                .targets
                .borrow()
                .iter()
                .find(|(target, _)| target == id)
                .map(|(_, focus)| focus.clone())
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 2,
            },
            popout: false,
            selected: None,
            filter: ReadFilter::All,
            filters: Filters::default(),
            page: 0,
            clear: None,
            settings: None,
            busy: false,
            notice: None,
            fields: vec!["".into(), "".into()],
            rows: Vec::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn inbox_jump_retires_when_navigation_or_editor_state_changes() {
        let original = scope();
        let mut changed = original.clone();
        changed.filter = ReadFilter::Unread;
        assert!(original != changed);
        changed = original.clone();
        changed.page = 1;
        assert!(original != changed);
        changed = original.clone();
        changed.clear = Some(1);
        assert!(original != changed);
        changed = original.clone();
        changed.settings = Some(2);
        assert!(original != changed);
        changed = original.clone();
        changed.fields[0] = "needle".into();
        assert!(original != changed);
        changed = original.clone();
        changed.mount.generation += 1;
        assert!(original != changed);
    }

    #[::core::prelude::v1::test]
    fn inbox_jump_rehost_changes_target_identity_and_retains_owned_keys() {
        let mut jump = Jump::new(JumpModeController::new(
            true,
            Default::default(),
            Default::default(),
        ));
        let target = jump.core.id("open-related");
        jump.core.controller.held_owned_vkeys.insert(0x41);
        jump.rehost();
        assert_ne!(target, jump.core.id("open-related"));
        assert!(jump.core.controller.owns_key(0x41));
    }
}
