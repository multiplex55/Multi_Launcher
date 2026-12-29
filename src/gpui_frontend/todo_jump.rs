//! One published frame per mounted form, including its checked list.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use scoped_jump::ScopedJump;

pub(in crate::gpui_frontend) trait Owner: 'static {
    fn jump(&mut self) -> &mut Jump;
    fn scope(&self, window: &Window, cx: &App) -> Option<Scope>;
}

pub(in crate::gpui_frontend) struct Scope {
    authority: Authority,
    revision: u64,
    filter: String,
    filter_revision: u64,
    review: Option<u64>,
    inner: Point<Pixels>,
    outer: Point<Pixels>,
}

impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        self.authority.matches(&other.authority)
            && self.revision == other.revision
            && self.filter == other.filter
            && self.filter_revision == other.filter_revision
            && self.review == other.review
            && self.inner == other.inner
            && self.outer == other.outer
    }
}

impl TodoQuickAddList {
    pub(in crate::gpui_frontend) fn jump_scope(
        &self,
        revision: u64,
        jump: &Jump,
        window: &Window,
        cx: &App,
    ) -> Option<Scope> {
        if !self.snapshot_current(window)
            || self.blocks_close(cx)
            || self.filter.read(cx).has_active_composition()
        {
            return None;
        }
        Some(Scope {
            authority: self.receipt(),
            revision,
            filter: self.filter.read(cx).value().to_string(),
            filter_revision: self.filter_revision,
            review: self.clear_review.as_ref().map(|review| review.revision),
            inner: self.scroll.offset(),
            outer: jump.scroll.offset(),
        })
    }
}

pub(in crate::gpui_frontend) struct Jump {
    core: ScopedJump,
    scope: Option<Scope>,
    targets: RefCell<Vec<(TargetId, FocusHandle, bool)>>,
    pub(in crate::gpui_frontend) handles: [FocusHandle; 5],
    pub(in crate::gpui_frontend) scroll: ScrollHandle,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

pub(in crate::gpui_frontend) struct Paint<'a> {
    pub(super) jump: Option<&'a Jump>,
    pub(super) draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    pub(in crate::gpui_frontend) publisher: Option<AnyElement>,
}

impl Jump {
    pub(in crate::gpui_frontend) fn new<T: Owner>(
        kind: &'static str,
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let blur = cx.on_focus_out(focus, window, |view, _, _, cx| {
            if view.jump().core.controller.retire() {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() && view.jump().core.controller.retire() {
                cx.notify();
            }
        });
        let mut jump = Self::build(kind, controller, focus, cx);
        jump._subscriptions = vec![blur, activation];
        jump
    }

    fn build(
        kind: &'static str,
        controller: JumpModeController,
        focus: &FocusHandle,
        cx: &mut App,
    ) -> Self {
        Self {
            core: ScopedJump::new(kind, controller),
            scope: None,
            targets: Default::default(),
            handles: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            scroll: ScrollHandle::new(),
            focus: focus.clone(),
            _subscriptions: Vec::new(),
        }
    }

    fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.targets.get_mut().clear();
    }

    pub(in crate::gpui_frontend) fn begin<T: Owner>(
        &mut self,
        scope: Option<Scope>,
        cx: &mut Context<T>,
    ) -> Paint<'_> {
        if self.scope != scope {
            self.invalidate();
            self.scope = scope;
        }
        self.targets.get_mut().clear();
        let draft = self.scope.as_ref().and_then(|_| self.core.begin());
        let slot = self.core.frame.clone();
        let publisher = draft.as_ref().map(|draft| {
            self.core.publish(
                draft.clone(),
                cx,
                move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump().core.frame) {
                        return;
                    }
                    let scope = view.scope(window, cx);
                    let jump = view.jump();
                    if scope != jump.scope {
                        jump.invalidate();
                        cx.notify();
                        return;
                    }
                    if !window.is_window_active() || !jump.focus.contains_focused(window, cx) {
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
                },
            )
        });
        Paint {
            jump: Some(self),
            draft,
            publisher,
        }
    }
}

impl Paint<'_> {
    pub(in crate::gpui_frontend) fn control(
        &self,
        element: impl IntoElement,
        index: usize,
        label: &'static str,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self.jump else {
            return element.into_any_element();
        };
        let handle = &jump.handles[index];
        self.wrap(
            element,
            label.into(),
            label,
            if index == 0 {
                TargetKind::Checkbox
            } else {
                TargetKind::Button
            },
            handle,
            enabled,
            index >= 3,
            cx,
        )
    }
    pub(in crate::gpui_frontend) fn input(
        &self,
        element: impl IntoElement,
        label: &'static str,
        input: &Entity<InputState>,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            element,
            label.into(),
            label,
            TargetKind::TextEntry,
            &input.focus_handle(cx),
            true,
            false,
            cx,
        )
    }
    pub(super) fn wrap(
        &self,
        element: impl IntoElement,
        name: String,
        label: &str,
        kind: TargetKind,
        handle: &FocusHandle,
        enabled: bool,
        review: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self.jump else {
            return element.into_any_element();
        };
        if self.draft.is_none()
            || !enabled
            || jump
                .scope
                .as_ref()
                .is_none_or(|scope| scope.review.is_some() != review)
        {
            return element.into_any_element();
        }
        let mut targets = jump.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push((
            jump.core.id(name.clone()),
            handle.clone(),
            kind != TargetKind::TextEntry,
        ));
        jump.core
            .wrap(element, name, label, kind, order, self.draft.clone(), cx)
    }
}

pub(in crate::gpui_frontend) fn dispatch<T: Owner>(
    view: &mut T,
    allowed: bool,
    receipt: PhysicalKeydown,
    window: &mut Window,
    cx: &mut Context<T>,
) -> bool {
    let scope = view.scope(window, cx);
    let jump = view.jump();
    if !allowed
        || !jump.focus.contains_focused(window, cx)
        || scope.is_none()
        || scope != jump.scope
    {
        if jump.scope.is_some() {
            jump.invalidate();
            cx.notify();
        }
        return false;
    }
    if receipt.held
        && matches!(receipt.virtual_key, 0x0d | 0x20)
        && receipt.modifiers == Modifiers::default()
        && jump
            .targets
            .borrow()
            .iter()
            .any(|(_, handle, button)| *button && handle.is_focused(window))
    {
        return true;
    }
    let core = &mut jump.core;
    if !core.controller.should_process_key_down(receipt) {
        return false;
    }
    let frame = core.frame.borrow();
    let retired = core.controller.reconcile_frame(frame.as_ref());
    let outcome = core
        .controller
        .process_key_down(receipt, frame.as_ref(), core.generation);
    let focus = outcome.selected_target.as_ref().and_then(|id| {
        let frame = frame.as_ref()?;
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        jump.targets
            .borrow()
            .iter()
            .find(|(target, _, _)| target == id)
            .map(|(_, handle, _)| handle.clone())
    });
    drop(frame);
    if let Some(handle) = focus {
        handle.focus(window, cx);
    }
    if retired || outcome.repaint {
        cx.notify();
    }
    outcome.consumed
}

#[cfg(test)]
mod tests {
    use super::super::tests::with_standalone_list;
    use super::*;

    fn test_jump(cx: &mut Context<TodoQuickAddList>) -> Jump {
        let focus = cx.focus_handle();
        Jump::build(
            "todo-list",
            JumpModeController::new(true, Default::default(), Default::default()),
            &focus,
            cx,
        )
    }

    fn collect(
        list: &mut TodoQuickAddList,
        jump: &mut Jump,
        window: &mut Window,
        cx: &mut Context<TodoQuickAddList>,
    ) -> Vec<TargetId> {
        jump.scope = list.jump_scope(1, jump, window, cx);
        jump.targets.get_mut().clear();
        let paint = Paint {
            jump: Some(jump),
            draft: jump.scope.as_ref().and_then(|_| jump.core.begin()),
            publisher: None,
        };
        let _ = paint.control(div(), 0, "Persist Tags", true, cx);
        let _ = paint.control(div(), 1, "Add", false, cx);
        let _ = list.render_management(&paint, window, cx);
        jump.targets
            .borrow()
            .iter()
            .map(|(id, _, _)| id.clone())
            .collect()
    }

    #[::core::prelude::v1::test]
    fn todo_jump_review_excludes_background_and_cancel_restores_rows_without_writes() {
        with_standalone_list(
            r#"[{"id":"a","text":"One","done":true}]"#,
            |list, window, cx, events| {
                let mut jump = test_jump(cx);
                let targets = collect(list, &mut jump, window, cx);
                assert_eq!(
                    targets,
                    [
                        "Persist Tags",
                        "Clear Completed",
                        "Filter",
                        "row/0/0/a/done",
                        "row/0/0/a/priority",
                        "row/0/0/a/tags",
                        "row/0/0/a/remove"
                    ]
                    .map(|name| jump.core.id(name))
                );
                list.begin_clear_review(window, cx);
                assert!(jump.scope != list.jump_scope(1, &jump, window, cx));
                assert_eq!(
                    collect(list, &mut jump, window, cx),
                    ["Confirm", "Cancel"].map(|name| jump.core.id(name))
                );
                assert!(list.cancel_review(cx));
                assert!(jump.scope != list.jump_scope(1, &jump, window, cx));
                assert_eq!(collect(list, &mut jump, window, cx), targets);
                assert!(events.borrow().is_empty());
            },
        );
    }

    #[::core::prelude::v1::test]
    fn todo_jump_rejects_duplicate_occurrences_dirty_priority_changed_filter_and_stale_snapshot() {
        with_standalone_list(
            r#"[{"id":"a","text":"One","done":false},{"id":"a","text":"Two","done":false},{"id":"b","text":"Three","done":false}]"#,
            |list, window, cx, events| {
                let mut jump = test_jump(cx);
                let targets = collect(list, &mut jump, window, cx);
                assert_eq!(targets.len(), 7);
                assert!(targets.contains(&jump.core.id("row/2/0/b/done")));
                assert!(jump.scope != list.jump_scope(2, &jump, window, cx));
                list.filter_revision += 1;
                assert!(jump.scope != list.jump_scope(1, &jump, window, cx));
                let priority = list.rows[&RowKey {
                    id: "b".into(),
                    occurrence: 0,
                }]
                    .priority
                    .clone();
                priority.update(cx, |input, cx| input.set_value("5", window, cx));
                assert!(list.jump_scope(1, &jump, window, cx).is_none());
                priority.update(cx, |input, cx| input.set_value("0", window, cx));
                assert!(list.jump_scope(1, &jump, window, cx).is_some());
                list.owner.append("New".into(), "", 0, || true).unwrap();
                assert!(list.jump_scope(1, &jump, window, cx).is_none());
                assert!(events.borrow().is_empty());
            },
        );
    }
}
