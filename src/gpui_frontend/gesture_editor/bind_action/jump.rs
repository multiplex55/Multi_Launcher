//! Binding type Jump targets focus the radio. Selection remains a separate action.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use scoped_jump::ScopedJump;
use std::collections::{HashMap, HashSet};
mod category;
pub(super) use category::CategoryPopup;
use std::rc::Rc;

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    window: WindowId,
    native: Option<NativeWindow>,
    kind: BindingKind,
    revision: u64,
    enabled: bool,
    scroll: Point<Pixels>,
    viewport: gpui::Size<Pixels>,
    picker: Option<query_picker::ChoiceState>,
    picker_scroll: Point<Pixels>,
}

struct Target {
    id: TargetId,
    focus: FocusHandle,
    kind: TargetKind,
}

fn measured_focus(
    frame: Option<&JumpGeometryFrame>, generation: u64, targets: &[Target], id: &TargetId,
) -> Option<FocusHandle> {
    let frame = frame?;
    if frame.generation != generation || !frame.has_target(id) { return None; }
    targets.iter().find(|target| target.id == *id).map(|target| target.focus.clone())
}

pub(in crate::gpui_frontend::gesture_editor) struct Jump {
    core: ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    targets: RefCell<Vec<Target>>,
    controls: RefCell<HashMap<String, FocusHandle>>,
    seen_controls: RefCell<HashSet<String>>,
    _subscriptions: [Subscription; 2],
}

impl Jump {
    pub(super) fn new(
        controller: JumpModeController, focus: &FocusHandle, window: &mut Window,
        cx: &mut Context<BindAction>,
    ) -> Self {
        let core = ScopedJump::new("gesture-binding", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
            {
                jump.invalidate();
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
            {
                jump.invalidate();
                cx.notify();
            }
        });
        Self { core, scope: None, draft: None, targets: Default::default(), controls: Default::default(),
            seen_controls: Default::default(), _subscriptions: [blur, activation] }
    }

    fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
        self.targets.get_mut().clear();
    }

    pub(in crate::gpui_frontend::gesture_editor) fn control(&self, key: &str, cx: &App) -> FocusHandle {
        self.seen_controls.borrow_mut().insert(key.to_owned());
        self.controls.borrow_mut().entry(key.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    pub(super) fn finish_controls(&self) {
        let seen = self.seen_controls.borrow();
        self.controls.borrow_mut().retain(|key, _| seen.contains(key));
    }

    pub(in crate::gpui_frontend::gesture_editor) fn wrap(
        &self, key: &str, label: &str, kind: TargetKind, focus: &FocusHandle,
        element: impl IntoElement, cx: &App,
    ) -> AnyElement {
        if self.draft.is_none() {
            return element.into_any_element();
        }
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push(Target { id: self.core.id(key), focus: focus.clone(), kind });
        self.core.wrap(element, key.into(), label, kind, order, self.draft.clone(), cx)
    }

    pub(super) fn gutter(&self, cx: &App) -> Pixels {
        if !self.core.controller.enabled() { return px(0.); }
        let alphabet = self.core.controller.alphabet().symbols().len().max(2);
        let mut capacity = alphabet;
        let mut symbols = 1;
        while capacity < BINDING_TYPES.len() {
            capacity = capacity.saturating_mul(alphabet);
            symbols += 1;
        }
        px(jump_mode::jump_badge_width(symbols, appearance::current(cx).metrics) + 3.)
    }
}

impl BindAction {
    fn jump_scope(&self, window: &Window, cx: &Context<Self>) -> Option<Scope> {
        if !self.mount.is_current() || self.pending.is_some() || self.category_popup.is_some()
            || self.manager.upgrade().is_none_or(|manager| manager.read(cx).busy)
            || !self.authority(cx).window_current(window, cx) || window.has_active_prompt()
            || [&self.label, &self.action, &self.execute_args, &self.picker.filter, &self.picker.args]
                .iter().any(|input| input.read(cx).has_active_composition())
        {
            return None;
        }
        let native = checked_native_window(window).ok()?;
        let draft = self.kind.read(cx);
        Some(Scope {
            mount: self.mount.generation(), window: window.window_handle().window_id(), native,
            kind: draft.kind, revision: draft.revision, enabled: *self.enabled.read(cx),
            scroll: self.scroll.offset(), viewport: window.viewport_size(),
            picker: self.picker_fields().state(&self.picker, cx),
            picker_scroll: self.picker.result_offset(),
        })
    }

    pub(super) fn begin_jump(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scope = self.jump_scope(window, cx);
        let jump = self.jump.as_mut()?;
        if jump.scope != scope {
            jump.invalidate();
            jump.scope = scope;
        }
        jump.targets.get_mut().clear();
        jump.seen_controls.get_mut().clear();
        jump.draft = jump.scope.as_ref().and_then(|_| jump.core.begin());
        let draft = jump.draft.clone()?;
        let slot = jump.core.frame.clone();
        Some(jump.core.publish(draft, cx, move |view, frame, window, cx, changed| {
            if !view.jump.as_ref().is_some_and(|jump| Rc::ptr_eq(&slot, &jump.core.frame)) { return; }
            let scope = view.jump_scope(window, cx);
            let Some(jump) = view.jump.as_mut() else { return; };
            if scope != jump.scope {
                jump.invalidate();
                cx.notify();
                return;
            }
            if !window.is_window_active() || !view.focus.contains_focused(window, cx) {
                if jump.core.controller.retire() { cx.notify(); }
                return;
            }
            let controller = &mut jump.core.controller;
            if controller.reconcile_frame(Some(frame))
                || (changed && controller.is_active() && frame.matches_active_session)
            {
                cx.notify();
            }
        }).into_any_element())
    }

    pub(super) fn rebind_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.type_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        self.category_popup = None;
        self.category_trigger = cx.focus_handle().tab_stop(true);
        self.category_focus = cx.focus_handle();
        if let Some(jump) = self.jump.take() {
            self.jump = Some(Jump::new(jump.core.controller.fresh(), &self.focus, window, cx));
        }
    }

    pub(in crate::gpui_frontend) fn handle_binding_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if context_stack_has_primary(&window.context_stack(), "PopupMenu") {
            return self.handle_category_jump(receipt, window, cx);
        }
        let Some(jump) = self.jump.as_ref() else { return false; };
        let held = receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && jump.targets.borrow().iter().any(|target| {
                target.kind != TargetKind::TextEntry && target.focus.is_focused(window)
            });
        if !held && !jump.core.controller.should_process_key_down(receipt) { return false; }
        let manager = self.manager.upgrade();
        let host_current = manager.as_ref().is_some_and(|manager| {
            let manager = manager.read(cx);
            let native = self.native.as_ref().map(|host| host.native).or(manager.host_native);
            let host = self.native.as_ref().map_or(self.parent.window_id(), |host| host.window.window_id());
            !manager.busy && manager.binding_parent_current(cx.entity_id(), &self.mount, cx)
                && (self.native.is_some() || manager.host.window_id() == self.parent.window_id())
                && scoped_jump::host_matches(
                    native, host == window.window_handle().window_id()
                        && checked_native_window(window).ok().flatten() == native,
                    true, window.is_window_active(), receipt,
                )
        });
        let scope = self.jump_scope(window, cx);
        let jump = self.jump.as_mut().unwrap();
        if !host_current || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || scope.is_none() || scope != jump.scope
        {
            jump.invalidate();
            cx.notify();
            return false;
        }
        if held { return true; }
        let core = &mut jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core.controller.process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode);
        });
        let focus = result.selected_target.as_ref().and_then(|id|
            measured_focus(frame.as_ref(), core.generation, &jump.targets.borrow(), id));
        drop(frame);
        if let Some(focus) = focus { focus.focus(window, cx); }
        if retired || result.repaint { cx.notify(); }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn binding_jump_only_resolves_measured_current_radio_without_selecting_it() {
        let app = gpui_test::TestAppContext::single();
        let focus = app.update(|cx| cx.focus_handle());
        let core = ScopedJump::new(
            "gesture-binding", JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = multi_launcher::gui::theme::resolve_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark,
        ).metrics;
        let mut draft = JumpGeometryDraft::new(core.generation);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(180.), px(32.)));
        let clipped = Bounds::new(point(px(0.), px(0.)), size(px(180.), px(1.)));
        let mut targets = Vec::new();
        for (index, (_, key, label)) in BINDING_TYPES.into_iter().enumerate() {
            let id = core.id(key);
            let metadata = TargetMetadata::new(id.clone(), label, TargetKind::Selectable, index as u64);
            draft.targets.push(clipped_jump_geometry(metadata, bounds, if index == 1 { clipped } else { bounds }).unwrap());
            targets.push(Target { id, focus: focus.clone(), kind: TargetKind::Selectable });
        }
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        let selected = BindingKind::Execute;
        assert_eq!(measured_focus(Some(&frame), core.generation, &targets, &targets[2].id), Some(focus));
        assert_eq!(selected, BindingKind::Execute);
        assert!(measured_focus(Some(&frame), core.generation, &targets, &targets[1].id).is_none());
        assert!(measured_focus(Some(&frame), core.generation + 1, &targets, &targets[2].id).is_none());
        assert!(measured_focus(None, core.generation, &targets, &targets[2].id).is_none());
    }
}
