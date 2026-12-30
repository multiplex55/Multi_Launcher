//! Jump geometry and focus for the main Mouse Gestures editor.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, PartialEq)]
struct Scope {
    mount: u64,
    window: WindowId,
    native: Option<NativeWindow>,
    revision: Option<u64>,
    selected: Option<usize>,
    query: Option<usize>,
    execute: Option<usize>,
    dirty: bool,
    scroll: Point<Pixels>,
    viewport: gpui::Size<Pixels>,
}

pub(super) fn direction_choice_current(
    mode: DirMode,
    index: usize,
    selected: Option<usize>,
    basis: Option<&GestureEntry>,
    expected: &GestureEntry,
    dirty: bool,
) -> bool {
    !dirty && mode != expected.dir_mode && selected == Some(index) && basis == Some(expected)
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    focus: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<Vec<(TargetId, FocusHandle)>>,
}

fn measured_focus(
    frame: Option<&JumpGeometryFrame>,
    generation: u64,
    targets: &[(TargetId, FocusHandle)],
    id: &TargetId,
) -> Option<FocusHandle> {
    let frame = frame?;
    if frame.generation != generation || !frame.has_target(id) {
        return None;
    }
    targets
        .iter()
        .find(|(target, _)| target == id)
        .map(|(_, focus)| focus.clone())
}

impl Jump {
    pub(super) fn new(controller: JumpModeController) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("mouse-gestures", controller),
            scope: None,
            draft: None,
            focus: Default::default(),
            targets: Default::default(),
        }
    }

    pub(super) fn rebind(&mut self) {
        *self = Self::new(self.core.controller.fresh());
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
        name: String,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else {
            return element.into_any_element();
        };
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push((self.core.id(name.clone()), focus));
        self.core
            .wrap(element, name, label, kind, order, Some(draft), cx)
    }
}

impl GestureEditor {
    fn editor_jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.current(window, cx)
            || self.collapsed
            || self.busy
            || self.rehosting
            || (!self.host_popout
                && self.root.upgrade().is_some_and(|root| {
                    root.read(cx).floating_workspace.active_capture().is_some()
                }))
            || self.binding_child.is_some()
            || self.pending_projection.is_some()
            || self.recording.is_some()
            || self.renaming
            || context_stack_has_primary(&window.context_stack(), "Dialog")
            || context_stack_has_primary(&window.context_stack(), "AlertDialog")
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || [
                &self.name,
                &self.tokens,
                &self.binding,
                &self.query,
                &self.execute_label,
                &self.execute_target,
                &self.execute_args,
            ]
            .iter()
            .any(|input| input.read(cx).has_active_composition())
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            window: window.window_handle().window_id(),
            native: self.host_native,
            revision: self.snapshot.as_ref().map(|s| s.revision),
            selected: self.selected,
            query: self.selected_query,
            execute: self.selected_execute,
            dirty: self.dirty(cx),
            scroll: self.body_scroll.offset(),
            viewport: window.viewport_size(),
        })
    }

    pub(super) fn begin_editor_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope = self.editor_jump_scope(window, cx);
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
                    let scope = view.editor_jump_scope(window, cx);
                    let focused = view.owns_floating_focus(window, cx);
                    let Some(jump) = view.jump.as_mut() else {
                        return;
                    };
                    if scope != jump.scope {
                        jump.invalidate();
                        cx.notify();
                        return;
                    }
                    if !window.is_window_active() || !focused {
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

    pub(super) fn editor_jump_button(
        &self,
        key: String,
        label: &str,
        button: Button,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self
            .jump
            .as_ref()
            .filter(|jump| enabled && jump.draft.is_some())
        else {
            return button.into_any_element();
        };
        let focus = jump
            .focus
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        jump.wrap(
            key,
            label,
            TargetKind::Button,
            focus.clone(),
            button.track_focus(&focus).tab_stop(true),
            cx,
        )
    }

    pub(super) fn editor_jump_focus(&self, key: &str, cx: &App) -> FocusHandle {
        self.jump
            .as_ref()
            .map(|jump| {
                jump.focus
                    .borrow_mut()
                    .entry(key.to_owned())
                    .or_insert_with(|| cx.focus_handle().tab_stop(true))
                    .clone()
            })
            .unwrap_or_else(|| cx.focus_handle())
    }

    pub(super) fn editor_jump_checkbox(
        &self,
        key: String,
        label: &str,
        checkbox: impl IntoElement,
        focus: FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self.jump.as_ref().filter(|_| enabled) else {
            return checkbox.into_any_element();
        };
        jump.wrap(key, label, TargetKind::Checkbox, focus, checkbox, cx)
    }

    pub(super) fn editor_jump_input(
        &self,
        key: String,
        label: &str,
        input: impl IntoElement,
        focus: FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self.jump.as_ref().filter(|_| enabled) else {
            return input.into_any_element();
        };
        jump.wrap(key, label, TargetKind::TextEntry, focus, input, cx)
    }

    pub(in crate::gpui_frontend) fn handle_editor_jump(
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
            && ![
                &self.name,
                &self.tokens,
                &self.binding,
                &self.query,
                &self.execute_label,
                &self.execute_target,
                &self.execute_args,
            ]
            .iter()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            && jump
                .targets
                .borrow()
                .iter()
                .any(|(_, focus)| focus.is_focused(window));
        if !held && !jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let scope = self.editor_jump_scope(window, cx);
        let focused = !window.has_active_dialog(cx) && self.owns_floating_focus(window, cx);
        let Some(jump) = self.jump.as_mut() else {
            return false;
        };
        if !focused || scope.is_none() || scope != jump.scope {
            jump.invalidate();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let core = &mut jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode)
        });
        let focus = result.selected_target.as_ref().and_then(|id| {
            measured_focus(frame.as_ref(), core.generation, &jump.targets.borrow(), id)
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn direction_choices_reject_stale_or_dirty_rows() {
        let row = GestureEntry {
            label: "Example".into(), tokens: "UR".into(), dir_mode: DirMode::Four,
            stroke: Vec::new(), enabled: true, bindings: Vec::new(),
        };
        let changed = GestureEntry { tokens: "DL".into(), ..row.clone() };
        assert!(direction_choice_current(DirMode::Eight, 2, Some(2), Some(&row), &row, false));
        assert!(!direction_choice_current(DirMode::Four, 2, Some(2), Some(&row), &row, false));
        assert!(!direction_choice_current(DirMode::Eight, 2, Some(2), Some(&row), &row, true));
        assert!(!direction_choice_current(DirMode::Eight, 2, Some(1), Some(&row), &row, false));
        assert!(!direction_choice_current(DirMode::Eight, 2, Some(2), Some(&changed), &row, false));
        assert!(!direction_choice_current(DirMode::Eight, 2, Some(2), None, &row, false));
    }
    #[::core::prelude::v1::test]
    fn missing_frame_cannot_focus_a_target() {
        let id = scoped_jump::target_id("mouse-gestures", 1, "button");
        assert!(measured_focus(None, 1, &[], &id).is_none());
    }
}
