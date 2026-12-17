use super::*;
use crate::gpui_frontend::note_editor::backlinks::TodoOrigin;
use crate::gpui_restart::EffectPermit;

const OPEN_FAILED: &str = "Could not open that Todo entry.";
const STALE_ENTRY: &str = "That todo is no longer available or has a duplicate identity.";

pub(super) struct NoteTodoHandoff {
    origin: TodoOrigin,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    basis: CheckedTodoEditBasis,
    _permit: EffectPermit,
}

pub(super) struct NoteTodoReveal {
    serial: u64,
    origin: TodoOrigin,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
}

impl NoteTodoReveal {
    fn current(&self, cx: &App) -> bool {
        self.origin.is_current(cx) && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
    }
}

impl NoteTodoHandoff {
    fn current(&self, cx: &App) -> bool {
        self.origin.is_current(cx) && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
    }

    fn origin_foreground(&self, cx: &mut App) -> bool {
        self.current(cx)
            && self
                .origin
                .host()
                .update(cx, |_, window, cx| {
                    self.origin.source_is_foreground(window, cx)
                })
                .unwrap_or(false)
    }

    fn report(&self, message: &str, cx: &mut App) {
        self.origin.report(message.into(), cx);
    }
}

impl TodoView {
    pub(in crate::gpui_frontend) fn note_popup_source(
        &self,
        root: &RootWindow,
    ) -> Option<(AnyWindowHandle, bool)> {
        if let Some(request) = &self.note_handoff {
            return Some((request.origin.host(), true));
        }
        Some((root.root_window?, false))
    }

    pub(in crate::gpui_frontend) fn inherited_source_current(
        &self,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> Option<bool> {
        let request = self.note_handoff.as_ref()?;
        Some(
            !modal
                && request.current(cx)
                && request.origin.is_popout()
                && request.origin.host().window_id() == window.window_handle().window_id()
                && request.origin.focus().is_focused(window)
                && window.is_window_active()
                && current_foreground_identity() == Some(request.origin.native().identity),
        )
    }

    pub(in crate::gpui_frontend) fn note_opening_current(&self, cx: &App) -> bool {
        self.note_handoff
            .as_ref()
            .is_none_or(|request| request.current(cx))
    }

    pub(in crate::gpui_frontend) fn finish_host_rehosting(
        &mut self,
        value: bool,
        cx: &mut Context<Self>,
    ) {
        self.rehosting = value;
        if !value && let Some(request) = self.note_handoff.take() {
            let message = self.feedback.take();
            self.shutdown();
            request.report(message.as_deref().unwrap_or(OPEN_FAILED), cx);
        }
    }

    pub(in crate::gpui_frontend) fn note_destination_current(
        &self,
        window: WindowId,
        receipt: &utility_mount::MountReceipt,
        cx: &App,
    ) -> bool {
        self.mounted(window, false)
            && receipt.matches(&self.mount)
            && receipt.is_current()
            && self
                .note_reveal
                .as_ref()
                .is_none_or(|pending| pending.current(cx))
    }

    pub(super) fn owns_note_reveal(&self, source: NativeWindow, cx: &App) -> bool {
        self.note_reveal.as_ref().is_some_and(|pending| {
            pending.origin.is_popout() && pending.origin.native() == source && pending.current(cx)
        })
    }

    pub(super) fn prepare_inherited_entry(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<TodoDraft>, String> {
        let Some(request) = &self.note_handoff else {
            return Ok(None);
        };
        if !self.note_request_current(request, cx) {
            return Err(STALE_ENTRY.into());
        }
        // The checked Win32 activation is synchronous. GPUI receives its active
        // notification on the event loop after this commit can already run.
        if !self.popout
            || self.draft.is_some()
            || window.has_active_dialog(cx)
            || self.admission.is_fenced()
            || !self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            || !self.mounted(window.window_handle().window_id(), true)
        {
            return Err(
                "The View Todos destination changed before opening the linked entry.".into(),
            );
        }
        let revision = self.draft_epoch.wrapping_add(1).max(1);
        Ok(Some(TodoDraft::new(
            request.basis.clone(),
            revision,
            window,
            cx,
        )))
    }

    pub(super) fn install_inherited_entry(
        &mut self,
        prepared: Option<TodoDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = prepared {
            self.draft_epoch = draft.revision;
            self.draft = Some(draft);
            self.resume_draft_focus = Some(0);
            self.feedback = None;
            self.reveal_draft(window, cx);
            self.note_handoff = None;
            cx.notify();
        }
    }

    fn note_request_current(&self, request: &NoteTodoHandoff, cx: &App) -> bool {
        request.current(cx)
            && self
                .owner
                .lock()
                .ok()
                .and_then(|slot| slot.clone())
                .is_some_and(|current| {
                    current.is_ok_and(|current| Arc::ptr_eq(&current, &request.owner))
                })
    }

    fn note_entry_disposition(&self, id: &str, cx: &App) -> EntryRequest {
        entry_request(
            self.draft
                .as_ref()
                .map(|draft| (draft.id(), draft.dirty(cx))),
            id,
        )
    }

    fn install_note_entry(
        &mut self,
        request: &NoteTodoHandoff,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.note_request_current(request, cx) {
            return Err(STALE_ENTRY.into());
        }
        let id = request.origin.todo_id().to_owned();
        let disposition = self.note_entry_disposition(&id, cx);
        if disposition == EntryRequest::RefuseDirty {
            return Err(FINISH_EDIT.into());
        }
        self.note_picker = None;
        self.priority_drag = None;
        self.draft_epoch = self.draft_epoch.wrapping_add(1).max(1);
        match disposition {
            EntryRequest::RefuseDirty | EntryRequest::Reuse => {}
            EntryRequest::Open => {
                self.draft = Some(TodoDraft::new(
                    request.basis.clone(),
                    self.draft_epoch,
                    window,
                    cx,
                ));
                self.subscribe_draft_priority(window, cx);
            }
        }
        self.resume_draft_focus = Some(0);
        self.feedback = None;
        self.reveal_draft(window, cx);
        cx.notify();
        Ok(())
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn open_todo_from_note(
        &mut self,
        origin: TodoOrigin,
        cx: &mut Context<Self>,
    ) {
        if !origin.is_current(cx)
            || self.restart_admission.is_fenced()
            || current_foreground_identity() != Some(origin.native().identity)
        {
            return;
        }
        let Some(Ok(owner)) = self.todo_owner.lock().ok().and_then(|slot| slot.clone()) else {
            origin.report(STALE_ENTRY.into(), cx);
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let id = origin.todo_id().to_owned();
        let snapshot = owner.snapshot();
        let worker_snapshot = snapshot.clone();
        let worker_owner = owner.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { worker_owner.edit_basis(&worker_snapshot, &id) });
        cx.spawn(async move |root, cx| {
            let basis = worker.await;
            let source_current = cx.update(|cx| {
                origin
                    .host()
                    .update(cx, |_, window, cx| origin.source_is_foreground(window, cx))
                    .unwrap_or(false)
            });
            if !source_current {
                return;
            }
            let _ = root.update(cx, |root, cx| {
                let Some(basis) = basis else {
                    if current_foreground_identity() == Some(origin.native().identity)
                        && origin.is_current(cx)
                    {
                        origin.report(STALE_ENTRY.into(), cx);
                    }
                    return;
                };
                let request = NoteTodoHandoff {
                    origin,
                    owner,
                    snapshot,
                    basis,
                    _permit: permit,
                };
                root.stage_todo_from_note(request, cx);
            });
        })
        .detach();
    }

    fn stage_todo_from_note(&mut self, request: NoteTodoHandoff, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || !request.current(cx)
            || current_foreground_identity() != Some(request.origin.native().identity)
        {
            return;
        }
        if let Some(view) = self.todo_view.clone()
            && view.read(cx).open
        {
            if view.read(cx).host_close_blocked() || view.read(cx).note_handoff.is_some() {
                request.report(WAIT, cx);
                return;
            }
            if view
                .read(cx)
                .note_entry_disposition(request.origin.todo_id(), cx)
                == EntryRequest::RefuseDirty
            {
                view.update(cx, |view, cx| {
                    view.feedback = Some(FINISH_EDIT.into());
                    cx.notify();
                });
                request.report(FINISH_EDIT, cx);
                return;
            }
            self.activate_todo_from_note(view, request, cx);
            return;
        }
        let (Some(host), Some(native)) = (self.root_window, self.native_window) else {
            request.report(OPEN_FAILED, cx);
            return;
        };
        let root = cx.entity();
        cx.spawn(async move |_, cx| {
            if !cx.update(|cx| request.origin_foreground(cx)) {
                return;
            }
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !request.current(cx)
                    || root.native_window != Some(native)
                    || current_foreground_identity() != Some(request.origin.native().identity)
                    || root
                        .todo_view
                        .as_ref()
                        .is_some_and(|view| view.read(cx).open)
                    || root
                        .todo_retiring
                        .iter()
                        .any(|item| item.native_window.is_none_or(native_window_is_valid))
                    || root.todo_popup.is_some()
                {
                    return;
                }
                let view = if let Some(view) = root.todo_view.clone() {
                    view.update(cx, |view, cx| view.reopen(native, window, cx));
                    view
                } else {
                    let root_handle = cx.weak_entity();
                    let owner = root.todo_owner.clone();
                    let visibility = root.root_visibility.clone();
                    let admission = root.restart_admission.clone();
                    let view = cx.new(|cx| {
                        TodoView::new(
                            root_handle,
                            owner,
                            Some(native),
                            visibility,
                            admission,
                            window,
                            cx,
                        )
                    });
                    root.todo_view = Some(view.clone());
                    view
                };
                if request.origin.is_popout() {
                    let gesture = hash_dock::Gesture {
                        source: request.origin.native(),
                        foreground_authorized: true,
                        visibility_revision: root
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire),
                    };
                    let mount = view.update(cx, |view, _| {
                        view.note_handoff = Some(request);
                        view.rehosting = true;
                        view.mount.clone()
                    });
                    root.start_todo_rehost(true, Some(gesture), mount, None, cx);
                } else {
                    let result =
                        view.update(cx, |view, cx| view.install_note_entry(&request, window, cx));
                    match result {
                        Ok(()) => root.raise_todo_workspace(window, cx),
                        Err(message) => {
                            view.update(cx, |view, _| view.shutdown());
                            request.report(&message, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn activate_todo_from_note(
        &mut self,
        view: Entity<TodoView>,
        request: NoteTodoHandoff,
        cx: &mut Context<Self>,
    ) {
        let (target, native, popout, mount) = {
            let view = view.read(cx);
            let Some(native) = view.native else {
                return;
            };
            (view.host, native, view.popout, view.mount.clone())
        };
        let source = request.origin.native();
        let requires_attached_focus = !popout && source != native;
        let activation = if popout {
            if !self.todo_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == target.window_id() && popup.native == Some(native)
            }) {
                return;
            }
            None
        } else if source == native {
            None
        } else {
            let gesture = hash_dock::Gesture {
                source,
                foreground_authorized: true,
                visibility_revision: self
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
            };
            let Some((signal, acknowledged)) = self.root_visibility.request_utility_visible(
                utility_mount::UtilityKind::TodoView,
                gesture,
                mount.clone(),
            ) else {
                request.report(OPEN_FAILED, cx);
                return;
            };
            let serial = view.update(cx, |view, _| {
                view.note_reveal_epoch = view.note_reveal_epoch.wrapping_add(1).max(1);
                let serial = view.note_reveal_epoch;
                view.note_reveal = Some(NoteTodoReveal {
                    serial,
                    origin: request.origin.clone(),
                    owner: request.owner.clone(),
                    snapshot: request.snapshot.clone(),
                });
                serial
            });
            Some((signal, acknowledged, serial))
        };

        cx.spawn(async move |root, cx| {
            if let Some((signal, accepted, serial)) = activation {
                signal.wait().await;
                let revision = accepted.load(Ordering::Acquire);
                let current = root
                    .update(cx, |root, cx| {
                        let matching = view.update(cx, |view, cx| {
                            if view
                                .note_reveal
                                .as_ref()
                                .is_none_or(|pending| pending.serial != serial)
                            {
                                return false;
                            }
                            let current =
                                view.note_destination_current(target.window_id(), &mount, cx);
                            view.note_reveal = None;
                            cx.notify();
                            current
                        });
                        matching
                            && revision != 0
                            && json_utility::native_host_current(
                                &root.root_visibility,
                                revision,
                                Some(native),
                                false,
                            )
                    })
                    .unwrap_or(false);
                if !current {
                    return;
                }
            } else if popout {
                let initial = cx.update(|cx| request.origin_foreground(cx));
                let before = initial
                    && root
                        .update(cx, |root, _| {
                            root.todo_popup.as_ref().is_some_and(|popup| {
                                popup.window.window_id() == target.window_id()
                                    && popup.native == Some(native)
                            })
                        })
                        .unwrap_or(false);
                if !before
                    || !activate_for_secondary_window_if(
                        &AtomicU64::new(1),
                        1,
                        native,
                        Some(source.identity),
                        &|| mount.is_current(),
                    )
                {
                    return;
                }
            }
            if !popout && source == native && !cx.update(|cx| request.origin_foreground(cx)) {
                return;
            }
            let target_current = root
                .update(cx, |root, cx| {
                    if !request.current(cx)
                        || !mount.is_current()
                        || current_foreground_identity() != Some(native.identity)
                        || !root
                            .todo_view
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == view.entity_id())
                    {
                        return false;
                    }
                    if popout {
                        root.todo_popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == target.window_id()
                                && popup.native == Some(native)
                        })
                    } else {
                        root.native_window == Some(native)
                            && root.floating_workspace.raise(FLOATING_KEY)
                    }
                })
                .unwrap_or(false);
            if target_current {
                let _ = update_kit_window_content(target, &view, cx, |view, window, cx| {
                    if !view.mounted(window.window_handle().window_id(), popout)
                        || !view.mount.matches(&mount)
                        || view.host_close_blocked()
                        || !view.current(window, cx)
                        || requires_attached_focus && !view.owns_focus(window, cx)
                    {
                        return;
                    }
                    if let Err(error) = view.install_note_entry(&request, window, cx) {
                        view.feedback = Some(error);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}
