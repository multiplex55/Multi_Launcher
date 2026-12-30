use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::collections::HashMap;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    Editor(editor::Frequency, editor::Unit, editor::EndMode),
    Discard,
    Details,
    Delete,
}

impl Mode {
    fn kind(self) -> child::Kind {
        match self {
            Self::Editor(..) | Self::Discard => child::Kind::Editor,
            Self::Details | Self::Delete => child::Kind::Details,
        }
    }
    fn allows(self, name: &str) -> bool {
        match self {
            Self::Discard => matches!(name, "Keep editing" | "Discard"),
            Self::Delete => matches!(name, "Cancel delete" | "Confirm delete"),
            _ => !matches!(
                name,
                "Keep editing" | "Discard" | "Cancel delete" | "Confirm delete"
            ),
        }
    }
}

struct Scope {
    mount: MountReceipt,
    lease: Arc<AtomicBool>,
    mode: Mode,
    host: WindowId,
}

pub(super) struct Jump {
    pub(super) host_control: Option<(bool, bool)>,
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    buttons: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<HashMap<TargetId, FocusHandle>>,
    pub(super) cancel_delete: FocusHandle,
    guards: Option<(Subscription, Subscription)>,
}

pub(super) struct Paint<'a> {
    jump: &'a Jump,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}
impl Jump {
    pub(super) fn new(controller: JumpModeController, cx: &mut Context<CalendarView>) -> Self {
        Self {
            host_control: None,
            core: scoped_jump::ScopedJump::new("calendar-child", controller),
            scope: None,
            buttons: Default::default(),
            targets: Default::default(),
            cancel_delete: cx.focus_handle(),
            guards: None,
        }
    }
    fn reset(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.guards = None;
    }
}
fn target_order(name: &str, index: u64) -> u64 {
    match name {
        "Dock or pop out" | "Cancel delete" | "Keep editing" => 0,
        "Confirm delete" | "Discard" => 1,
        "Edit" => 10,
        "Duplicate" => 20,
        name if name.starts_with("Edit scope ") => 30 + index,
        "Delete" => 50,
        name if name.starts_with("Delete scope ") => 60 + index,
        "Snooze minutes" => 80,
        "Snooze" => 90,
        "Close details" => 100,
        _ => index + 1,
    }
}
impl Paint<'_> {
    pub(super) fn focus(&self, name: &str, cx: &App) -> FocusHandle {
        if name == "Cancel delete" {
            return self.jump.cancel_delete.clone();
        }
        self.jump
            .buttons
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }
    pub(super) fn target(
        &self,
        name: &str,
        focus: FocusHandle,
        kind: TargetKind,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        if self.draft.is_none()
            || !self
                .jump
                .scope
                .as_ref()
                .is_some_and(|s| s.mode.allows(name))
        {
            return element.into_any_element();
        }
        let mut targets = self.jump.targets.borrow_mut();
        let order = target_order(name, targets.len() as u64);
        targets.insert(self.jump.core.id(name), focus);
        self.jump.core.wrap(
            element,
            name.into(),
            name,
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }
    pub(super) fn input(
        &self,
        name: &str,
        focus: FocusHandle,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        self.target(name, focus, TargetKind::TextEntry, element, cx)
    }
    pub(super) fn button(&self, name: &str, button: Button, cx: &App) -> AnyElement {
        let focus = self.focus(name, cx);
        self.target(
            name,
            focus.clone(),
            TargetKind::Button,
            button.track_focus(&focus),
            cx,
        )
    }
    fn publish(&self, cx: &mut Context<CalendarView>) -> Option<AnyElement> {
        let slot = self.jump.core.frame.clone();
        Some(self.jump.core.publish(
            self.draft.clone()?,
            cx,
            move |view, frame, window, cx, changed| {
                if !Rc::ptr_eq(&slot, &view.child_jump.core.frame) {
                    return;
                }
                if !window.is_window_active() || !view.child_owns_focus(window, cx) {
                    if view.child_jump.core.controller.retire() {
                        cx.notify();
                    }
                    return;
                }
                let controller = &mut view.child_jump.core.controller;
                if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            },
        ))
    }
}

impl CalendarView {
    fn child_jump_mode(&self, cx: &App) -> Option<(Mode, Arc<AtomicBool>)> {
        if self.child_close_blocked() || !self.mount.is_current() {
            return None;
        }
        if let Some(editor) = &self.editor {
            if editor.composing(cx) || !editor.lease.load(Ordering::Acquire) {
                return None;
            }
            return Some((editor.jump_mode(), editor.lease.clone()));
        }
        let details = self.details.as_ref()?;
        if details.snooze_minutes.read(cx).has_active_composition()
            || !details.lease.load(Ordering::Acquire)
        {
            return None;
        }
        Some((
            if details.confirming_delete {
                Mode::Delete
            } else {
                Mode::Details
            },
            details.lease.clone(),
        ))
    }
    fn begin_child_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.child_jump.targets.borrow_mut().clear();
        let Some((mode, lease)) = self.child_jump_mode(cx) else {
            self.child_jump.reset();
            return;
        };
        let Some(mount) = self.render_child_mount.clone().filter(|m| m.is_current()) else {
            self.child_jump.reset();
            return;
        };
        let host = window.window_handle().window_id();
        if self.child_jump.scope.as_ref().is_some_and(|s| {
            s.mode == mode
                && Arc::ptr_eq(&s.lease, &lease)
                && s.host == host
                && mount.matches(&s.mount)
        }) {
            return;
        }
        self.child_jump.reset();
        self.child_jump.scope = Some(Scope {
            mount,
            lease,
            mode,
            host,
        });
        let blur = cx.on_focus_out(&self.child_panel_focus, window, move |view, _, _, cx| {
            if view
                .child_jump
                .scope
                .as_ref()
                .is_some_and(|s| s.host == host)
                && view.child_jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        let active = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && view
                    .child_jump
                    .scope
                    .as_ref()
                    .is_some_and(|s| s.host == host)
                && view.child_jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        self.child_jump.guards = Some((blur, active));
    }
    fn child_jump_current(
        &self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(scope) = self.child_jump.scope.as_ref() else {
            return false;
        };
        let Some((mode, lease)) = self.child_jump_mode(cx) else {
            return false;
        };
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "PopupMenu")
            || !self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.calendar_view
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && (!root
                        .root_window
                        .is_some_and(|w| w.window_id() == scope.host)
                        || !root.root_menu_or_dialog_open(&contexts))
            })
        {
            return false;
        }
        if scope.host != window.window_handle().window_id()
            || scope.mode != mode
            || !Arc::ptr_eq(&scope.lease, &lease)
            || !self.child_mount_current(&scope.mount, cx)
            || !self.child_owns_focus(window, cx)
            || !self.child_current(mode.kind(), window, cx)
            || window.has_active_dialog(cx)
            || checked_native_window(window)
                .ok()
                .flatten()
                .is_none_or(|native| native.identity.hwnd != receipt.hwnd)
        {
            return false;
        }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else {
            return false;
        };
        let snapshot = owner.snapshot();
        if let Some(editor) = &self.editor {
            self.editor_current(&lease, window, cx)
                && Arc::ptr_eq(&snapshot, &editor.snapshot)
                && editor
                    .occurrence
                    .as_ref()
                    .is_none_or(|occurrence| unique_event(&snapshot, occurrence).is_some())
        } else {
            self.details.as_ref().is_some_and(|d| {
                details_receipt_is_current(&snapshot, self.day, self.mode, &d.receipt)
            })
        }
    }

    pub(in crate::gpui_frontend) fn handle_calendar_child_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && (self.child_jump.cancel_delete.is_focused(window)
                || self
                    .child_jump
                    .buttons
                    .borrow()
                    .values()
                    .any(|focus| focus.is_focused(window)))
            && self.child_jump_current(receipt, window, cx)
        {
            return true;
        }
        if !self
            .child_jump
            .core
            .controller
            .should_process_key_down(receipt)
        {
            return false;
        }
        if !self.child_jump_current(receipt, window, cx) {
            if self.child_jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let core = &mut self.child_jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let target = result
            .selected_target
            .as_ref()
            .filter(|id| {
                frame
                    .as_ref()
                    .is_some_and(|f| f.generation == core.generation && f.has_target(id))
            })
            .and_then(|id| self.child_jump.targets.borrow().get(id).cloned());
        drop(frame);
        if let Some(target) = target {
            target.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
        }
        result.consumed
    }
}

impl CalendarView {
    pub(super) fn render_calendar_child(
        &mut self,
        panel: gpui::Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.begin_child_jump(window, cx);
        let paint = Paint {
            jump: &self.child_jump,
            draft: self
                .child_jump
                .scope
                .as_ref()
                .and_then(|_| self.child_jump.core.begin()),
        };
        let (popout, rehosting) = self.child_jump.host_control.unwrap_or((false, false));
        let kind = if self.editor.is_some() {
            child::Kind::Editor
        } else {
            child::Kind::Details
        };
        let ready = !rehosting && self.child_transfer_ready(cx, kind);
        let mount = self.render_child_mount.clone();
        let presentation = Button::new(if popout {
            "calendar-child-dock"
        } else {
            "calendar-child-popout"
        })
        .label(if popout { "Dock" } else { "Pop Out" })
        .disabled(!ready)
        .on_click(cx.listener(move |view, _, window, cx| {
            if let Some(mount) = mount.clone() {
                view.request_child_rehost(mount, window, cx);
            }
        }));
        let panel = panel.child(if ready {
            paint.button("Dock or pop out", presentation, cx)
        } else {
            presentation.into_any_element()
        });
        let busy = self.mutation_lease.is_some() || self.child_return.is_some();
        let panel = if self.child_return.is_some() {
            panel.child(Button::new("calendar-cancel-return").label("Cancel closing")
                .on_click(cx.listener(|view, _, window, cx| { child_return::cancel(view, window, cx); })))
        } else { panel };
        let state = self.owner.lock().ok().and_then(|slot| slot.clone());
        if let Some(editor) = &self.editor {
            return panel
                .child(editor.render(busy, &paint, cx))
                .children(paint.publish(cx))
                .into_any_element();
        }
        if let (Some(details), Some(Ok(owner))) = (&self.details, &state) {
            let snapshot = owner.snapshot();
            if details.lease.load(Ordering::Acquire)
                && details_receipt_is_current(&snapshot, self.day, self.mode, &details.receipt)
                && let Some(event) = unique_event(&snapshot, &details.receipt.instance)
            {
                let close = self.mount.clone();
                let details_lease = details.lease.clone();
                let expected_receipt = details.receipt.clone();
                let owner = owner.clone();
                let mut body = div()
                    .id("calendar-details-body")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new(event.title.clone()).id("calendar-details-title"))
                    .child(
                        Label::new(details_time(&details.receipt.instance))
                            .id("calendar-details-time"),
                    )
                    .children(
                        event
                            .notes
                            .as_ref()
                            .map(|notes| Label::new(notes.clone()).id("calendar-details-notes")),
                    )
                    .child(
                        Label::new(format!(
                            "Tags: {}",
                            if event.tags.is_empty() {
                                "—".into()
                            } else {
                                event.tags.join(", ")
                            }
                        ))
                        .id("calendar-details-tags"),
                    );
                if event.recurrence.is_some() {
                    for (index, (kind, selected)) in [
                        ("Edit", details.edit_scope),
                        ("Delete", details.delete_scope),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut row = div()
                            .id(("calendar-scope", index))
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                Label::new(format!("{kind} scope"))
                                    .id(("calendar-scope-label", index)),
                            );
                        for scope in [
                            RecurrenceScope::This,
                            RecurrenceScope::ThisAndFollowing,
                            RecurrenceScope::All,
                        ] {
                            let receipt = details.receipt.clone();
                            let lease = details_lease.clone();
                            let action = if kind == "Edit" {
                                DetailsAction::EditScope(scope)
                            } else {
                                DetailsAction::DeleteScope(scope)
                            };
                            row = row.child(
                                paint.button(
                                    &format!("{kind} scope {}", scope.label()),
                                    Button::new(format!("calendar-{kind}-scope-{}", scope.label()))
                                        .label(format!(
                                            "{}{}",
                                            if scope == selected { "✓ " } else { "" },
                                            scope.label()
                                        ))
                                        .disabled(
                                            busy
                                                || details.confirming_delete,
                                        )
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.details_action(
                                                &receipt, &lease, action, window, cx,
                                            )
                                        })),
                                    cx,
                                ),
                            );
                        }
                        body = body.child(row);
                    }
                }
                if details.confirming_delete {
                    let receipt = details.receipt.clone();
                    let cancel = receipt.clone();
                    let confirm_lease = details_lease.clone();
                    let cancel_lease = details_lease.clone();
                    body = body
                        .child(
                            Label::new("Delete this calendar selection?")
                                .id("calendar-delete-question"),
                        )
                        .child(
                            paint.button(
                                "Confirm delete",
                                Button::new("calendar-confirm-delete")
                                    .label("Confirm delete")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.details_action(
                                            &receipt,
                                            &confirm_lease,
                                            DetailsAction::Delete,
                                            window,
                                            cx,
                                        )
                                    })),
                                cx,
                            ),
                        )
                        .child(
                            paint.button(
                                "Cancel delete",
                                Button::new("calendar-cancel-delete")
                                    .label("Cancel")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.details_action(
                                            &cancel,
                                            &cancel_lease,
                                            DetailsAction::CancelDelete,
                                            window,
                                            cx,
                                        )
                                    })),
                                cx,
                            ),
                        );
                } else {
                    let edit = details.receipt.clone();
                    let duplicate = edit.clone();
                    let delete = edit.clone();
                    let edit_lease = details_lease.clone();
                    let duplicate_lease = details_lease.clone();
                    let delete_lease = details_lease.clone();
                    body = body.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                paint.button(
                                    "Edit",
                                    Button::new("calendar-edit-event")
                                        .label("Edit")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.details_action(
                                                &edit,
                                                &edit_lease,
                                                DetailsAction::Edit,
                                                window,
                                                cx,
                                            )
                                        })),
                                    cx,
                                ),
                            )
                            .child(
                                paint.button(
                                    "Duplicate",
                                    Button::new("calendar-duplicate-event")
                                        .label("Duplicate")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.details_action(
                                                &duplicate,
                                                &duplicate_lease,
                                                DetailsAction::Duplicate,
                                                window,
                                                cx,
                                            )
                                        })),
                                    cx,
                                ),
                            )
                            .child(
                                paint.button(
                                    "Delete",
                                    Button::new("calendar-delete-event")
                                        .label("Delete")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.details_action(
                                                &delete,
                                                &delete_lease,
                                                DetailsAction::RequestDelete,
                                                window,
                                                cx,
                                            )
                                        })),
                                    cx,
                                ),
                            ),
                    );
                    let snooze = details.receipt.clone();
                    let snooze_lease = details_lease.clone();
                    body = body.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(Label::new("Snooze (minutes)").id("calendar-snooze-label"))
                            .child(
                                div().w(px(80.)).child(
                                    paint.input(
                                        "Snooze minutes",
                                        details.snooze_minutes.focus_handle(cx),
                                        Input::new(&details.snooze_minutes)
                                            .aria_label("Snooze minutes")
                                            .readonly(busy),
                                        cx,
                                    ),
                                ),
                            )
                            .child(
                                paint.button(
                                    "Snooze",
                                    Button::new("calendar-snooze")
                                        .label("Snooze")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.details_action(
                                                &snooze,
                                                &snooze_lease,
                                                DetailsAction::Snooze,
                                                window,
                                                cx,
                                            );
                                        })),
                                    cx,
                                ),
                            ),
                    );
                    if event.recurrence.is_some() {
                        body = body.child(
                            Label::new("Snooze moves the entire series.")
                                .id("calendar-snooze-series"),
                        );
                    }
                }
                if let Some(error) = &details.error {
                    body = body.child(Label::new(error.clone()).id("calendar-details-error"));
                }
                return panel
                    .child(
                        div()
                            .id("calendar-details")
                            .track_focus(&self.details_focus)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                paint.button(
                                    "Close details",
                                    Button::new("calendar-details-close")
                                        .label("Close details")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            let live = owner.snapshot();
                                            if view.mutation_lease.is_none()
                                                && close.is_current()
                                                && close.matches(&view.mount)
                                                && details_lease.load(Ordering::Acquire)
                                                && view.details.as_ref().is_some_and(|d| {
                                                    Arc::ptr_eq(&d.lease, &details_lease)
                                                })
                                                && view.child_current(
                                                    child::Kind::Details,
                                                    window,
                                                    cx,
                                                )
                                                && !window.has_active_dialog(cx)
                                                && view.details.as_ref().is_some_and(|details| {
                                                    same_agenda_receipt(
                                                        &details.receipt,
                                                        &expected_receipt,
                                                    ) && details_receipt_is_current(
                                                        &live,
                                                        view.day,
                                                        view.mode,
                                                        &expected_receipt,
                                                    )
                                                })
                                            {
                                                view.close_child(window, cx);
                                            }
                                        })),
                                    cx,
                                ),
                            )
                            .child(body),
                    )
                    .children(paint.publish(cx))
                    .into_any_element();
            }
        }
        {
            self.child_jump.reset();
            let mount = self.render_child_mount.clone();
            let lease = self.child_close_lease().cloned();
            return panel
                .child(
                    Label::new("This calendar selection is no longer available.")
                        .id("calendar-stale-child-status"),
                )
                .child(
                    Button::new("calendar-stale-child-close")
                        .label("Close")
                        .disabled(self.child_close_blocked())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.child_close_blocked()
                                && view.child_close_lease_current(lease.as_ref())
                                && mount
                                .as_ref()
                                .is_some_and(|m| view.child_mount_current(m, cx))
                            {
                                view.close_child(window, cx);
                            }
                        })),
                )
                .into_any_element();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn calendar_child_jump_presentation_and_recurring_details_follow_stock_order() {
        let names = [
            "Dock or pop out",
            "Edit scope This",
            "Edit scope Following",
            "Edit scope All",
            "Delete scope This",
            "Delete scope Following",
            "Delete scope All",
            "Edit",
            "Duplicate",
            "Delete",
            "Snooze minutes",
            "Snooze",
            "Close details",
        ];
        let mut ordered = names.into_iter().enumerate().collect::<Vec<_>>();
        ordered.sort_by_key(|(index, name)| target_order(name, *index as u64));
        assert_eq!(
            ordered
                .into_iter()
                .map(|(_, name)| name)
                .collect::<Vec<_>>(),
            [
                "Dock or pop out",
                "Edit",
                "Duplicate",
                "Edit scope This",
                "Edit scope Following",
                "Edit scope All",
                "Delete",
                "Delete scope This",
                "Delete scope Following",
                "Delete scope All",
                "Snooze minutes",
                "Snooze",
                "Close details"
            ]
        );
        assert!(target_order("Dock or pop out", 0) < target_order("Title", 1));
        assert!(target_order("Cancel delete", 1) < target_order("Confirm delete", 0));
    }

    #[::core::prelude::v1::test]
    fn calendar_child_jump_reviews_exclude_underlying_commands() {
        let editor = Mode::Editor(
            editor::Frequency::None,
            editor::Unit::Days,
            editor::EndMode::Never,
        );
        for (mode, permitted) in [
            (Mode::Discard, ["Keep editing", "Discard"]),
            (Mode::Delete, ["Cancel delete", "Confirm delete"]),
        ] {
            for name in [
                "Dock or pop out",
                "Close details",
                "Snooze",
                "Save",
                "Title",
                "Keep editing",
                "Discard",
                "Cancel delete",
                "Confirm delete",
            ] {
                assert_eq!(mode.allows(name), permitted.contains(&name));
            }
            for name in permitted {
                assert!(!editor.allows(name));
                assert!(!Mode::Details.allows(name));
            }
        }
        assert!(
            editor
                != Mode::Editor(
                    editor::Frequency::Weekly,
                    editor::Unit::Days,
                    editor::EndMode::Never
                )
        );
        assert!(editor != Mode::Discard);
        assert!(Mode::Details != Mode::Delete);
    }

    #[::core::prelude::v1::test]
    fn calendar_child_jump_clipped_fields_do_not_take_focus_or_retarget_on_scroll() {
        let mut core = scoped_jump::ScopedJump::new(
            "calendar-child",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let measured = |height, core: &scoped_jump::ScopedJump| {
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(220.), px(height)));
            for (index, label) in ["Title", "Repeat count"].into_iter().enumerate() {
                let bounds = Bounds::new(
                    point(px(0.), px(index as f32 * 80.)),
                    size(px(140.), px(30.)),
                );
                let metadata =
                    TargetMetadata::new(core.id(label), label, TargetKind::TextEntry, index as u64);
                if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            )
        };
        let full = measured(130., &core);
        assert!(full.has_target(&core.id("Repeat count")));
        assert!(core.controller.start(&full));
        let clipped = measured(81., &core);
        assert!(!clipped.has_target(&core.id("Repeat count")));
        assert!(clipped.has_target(&core.id("Title")));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(!core.controller.is_active());
    }
}
