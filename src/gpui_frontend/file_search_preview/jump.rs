//! Preview Jump targets focus the existing controls without invoking their actions.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use scoped_jump::ScopedJump;
use std::{cell::RefCell, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    host: WindowId,
    native: Option<NativeWindow>,
    mounts: [(u64, u64); 4],
    selection: file_search::SelectionReceipt,
    popup: bool,
    request: Option<u64>,
    text: bool,
    column: usize,
    scroll: Point<Pixels>,
    rows_scroll: Point<Pixels>,
    outer_scroll: Point<Pixels>,
}

pub(super) struct Jump {
    core: ScopedJump,
    scope: Option<Scope>,
    focus: FocusHandle,
    host: WindowId,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    targets: RefCell<Vec<(TargetId, FocusHandle)>>,
    _subscriptions: [Subscription; 2],
}

fn visual_order(name: &str) -> Option<u64> {
    match name {
        "presentation" => Some(0),
        "close" => Some(1),
        "open" => Some(2),
        "copy-path" => Some(3),
        "copy-line" => Some(4),
        "content" => Some(5),
        _ => None,
    }
}

fn target_focus(
    frame: &JumpGeometryFrame,
    generation: u64,
    targets: &RefCell<Vec<(TargetId, FocusHandle)>>,
    id: &TargetId,
) -> Option<FocusHandle> {
    if frame.generation != generation || !frame.has_target(id) {
        return None;
    }
    targets
        .borrow()
        .iter()
        .find(|(target, _)| target == id)
        .map(|(_, focus)| focus.clone())
}

impl Jump {
    fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<FileSearchPreview>,
    ) -> Self {
        let core = ScopedJump::new("file-search-preview", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
                && jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
                && jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        Self {
            core,
            scope: None,
            focus: focus.clone(),
            host: window.window_handle().window_id(),
            draft: None,
            targets: Default::default(),
            _subscriptions: [blur, activation],
        }
    }

    fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
        self.targets.get_mut().clear();
    }

    fn wrap(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        focus: &FocusHandle,
        app: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else {
            return element.into_any_element();
        };
        let Some(order) = visual_order(name) else {
            return element.into_any_element();
        };
        self.targets
            .borrow_mut()
            .push((self.core.id(name), focus.clone()));
        self.core.wrap(
            element,
            name.into(),
            label,
            TargetKind::Button,
            order,
            Some(draft),
            app,
        )
    }
}

impl FileSearchPreview {
    fn jump_scope(&self, child: EntityId, window: &Window, cx: &App) -> Option<Scope> {
        if !self.scope_current()
            || self.collapsed
            || self.pending
            || self.host() != window.window_handle().window_id()
        {
            return None;
        }
        let parent = self.parent.upgrade()?;
        if !parent
            .read(cx)
            .preview_host_current(child, self.host(), self.popup)
            || !parent.read(cx).preview_is_current(child, &self.receipt)
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        if !root.file_search_membership_enabled()
            || !root
                .file_search
                .as_ref()
                .is_some_and(|view| view.entity_id() == parent.entity_id())
        {
            return None;
        }
        if !self.popup {
            let mount = self.attached_identity(self.host())?;
            if !root.floating_workspace.is_mounted(floating::KEY, mount) {
                return None;
            }
        }
        let mount = |receipt: &utility_mount::MountReceipt| {
            (receipt.owner_identity(), receipt.generation())
        };
        Some(Scope {
            host: self.host(),
            native: self.native,
            mounts: [
                mount(&self.mount),
                mount(&self.action_mount),
                mount(&self.host_mount),
                mount(&self.parent_mount),
            ],
            selection: self.receipt.clone(),
            popup: self.popup,
            request: self.state.current_request_id,
            text: matches!(&self.state.state, PreviewLoadingState::Loaded { preview, .. } if !preview.lines.is_empty()),
            column: self.column_offset,
            scroll: self.scroll.offset(),
            rows_scroll: self.lines_scroll.0.borrow().base_handle.offset(),
            outer_scroll: self.outer_scroll.offset(),
        })
    }

    pub(super) fn begin_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self
            .jump
            .as_ref()
            .is_some_and(|jump| jump.focus != self.focus || jump.host != self.host())
        {
            if let Some(mut old) = self.jump.take() {
                let _ = self.root.update(cx, |root, _| {
                    scoped_jump::transfer_held(&mut old.core.controller, &mut root.search_jump_mode)
                });
            }
        }
        if self.jump.is_none() {
            let controller = self.root.upgrade()?.read(cx).search_jump_mode.fresh();
            self.jump = Some(Jump::new(controller, &self.focus, window, cx));
        }
        let scope = self.jump_scope(cx.entity_id(), window, cx);
        let jump = self.jump.as_mut()?;
        if jump.scope != scope {
            jump.invalidate();
            jump.scope = scope;
        }
        jump.targets.get_mut().clear();
        jump.draft = jump.scope.as_ref().and_then(|_| jump.core.begin());
        let draft = jump.draft.clone()?;
        let slot = jump.core.frame.clone();
        Some(
            jump.core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !view
                        .jump
                        .as_ref()
                        .is_some_and(|jump| Rc::ptr_eq(&slot, &jump.core.frame))
                    {
                        return;
                    }
                    let scope = view.jump_scope(cx.entity_id(), window, cx);
                    let owns_focus = view.owns_focus(window, cx);
                    let Some(jump) = view.jump.as_mut() else {
                        return;
                    };
                    if scope != jump.scope {
                        jump.invalidate();
                        cx.notify();
                        return;
                    }
                    if !window.is_window_active()
                        || !owns_focus
                        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    {
                        if jump.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(super) fn jump_target(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        focus: &FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        if enabled && let Some(jump) = &self.jump {
            return jump.wrap(element, name, label, focus, cx);
        }
        element.into_any_element()
    }

    pub(super) fn jump_button(
        &self,
        name: &str,
        label: &str,
        button: Button,
        focus: &FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let button = if enabled {
            if let (Some(jump), Some(order)) = (&self.jump, visual_order(name)) {
                jump.core.reserve_button_hint(button, 6, order, cx)
            } else {
                button
            }
        } else {
            button
        };
        self.jump_target(button, name, label, focus, enabled, cx)
    }

    pub(in crate::gpui_frontend) fn handle_file_preview_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(jump) = self.jump.as_ref() else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && jump
                .targets
                .borrow()
                .iter()
                .any(|(_, focus)| focus.is_focused(window));
        if !held && !jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let scope = self.jump_scope(cx.entity_id(), window, cx);
        let allowed = scope.is_some()
            && scope == jump.scope
            && self.owns_focus(window, cx)
            && !self.resize_focus.is_focused(window)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                (self.popup
                    || (root.floating_workspace.focused_window() == Some(floating::KEY)
                        && root.floating_workspace.active_capture().is_none()
                        && !root.root_menu_or_dialog_open(&window.context_stack())))
                    && scoped_jump::host_matches(
                        self.native,
                        self.host() == window.window_handle().window_id(),
                        self.popup || root.root_visibility.visible.load(Ordering::Acquire),
                        window.is_window_active(),
                        receipt,
                    )
            });
        if !allowed {
            if let Some(jump) = self.jump.as_mut() {
                jump.invalidate();
            }
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let jump = self.jump.as_mut().unwrap();
        let core = &mut jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode)
        });
        let focus = outcome.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            target_focus(frame, core.generation, &jump.targets, id)
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn preview_jump_orders_only_the_preview_controls() {
        let names = [
            "presentation",
            "close",
            "open",
            "copy-path",
            "copy-line",
            "content",
        ];
        assert_eq!(
            names.map(visual_order),
            [Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)]
        );
        assert_eq!(visual_order("next-search-result"), None);
    }

    #[::core::prelude::v1::test]
    fn preview_jump_rejects_retired_mounts_and_host_receipts() {
        let mount = utility_mount::MountOwner::default();
        let selection = mount.attach();
        let host = utility_mount::MountOwner::default();
        let original = host.attach();
        assert!(selection.is_current() && original.is_current());
        let replacement = host.attach();
        assert!(selection.is_current() && !original.is_current() && replacement.is_current());
        mount.retire();
        assert!(!selection.is_current());
    }

    #[::core::prelude::v1::test]
    fn preview_jump_focus_requires_current_measured_target() {
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let app = gpui_test::TestAppContext::single();
        let focus = app.update(|cx| cx.focus_handle());
        let core = ScopedJump::new(
            "file-search-preview",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let id = core.id("open");
        let targets = RefCell::new(vec![(id.clone(), focus.clone())]);
        let mut draft = JumpGeometryDraft::new(core.generation);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(48.)));
        let meta = TargetMetadata::new(id.clone(), "Open in Explorer", TargetKind::Button, 2);
        draft
            .targets
            .push(clipped_jump_geometry(meta, bounds, bounds).unwrap());
        let metrics = multi_launcher::gui::theme::resolve_theme(
            &Default::default(),
            multi_launcher::gui::theme::SystemAppearance::Dark,
        )
        .metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert_eq!(
            target_focus(&frame, core.generation, &targets, &id),
            Some(focus)
        );
        assert!(target_focus(&frame, core.generation + 1, &targets, &id).is_none());
        assert!(target_focus(&frame, core.generation, &targets, &core.id("copy-path")).is_none());
    }
}
