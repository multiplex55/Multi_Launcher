//! Return from a detached Calendar child after the parent host activates.
use super::*;
use std::rc::Rc;

struct Intent {
    parent: MountReceipt,
    child: MountReceipt,
    source: AnyWindowHandle,
    source_native: NativeWindow,
    target: AnyWindowHandle,
    target_native: NativeWindow,
    focus: FocusHandle,
    revision: u64,
    draft: DraftState,
}

enum DraftState {
    Editor { lease: Arc<AtomicBool>, draft: editor::Draft },
    Details { lease: Arc<AtomicBool>, snooze: String, edit: RecurrenceScope, delete: RecurrenceScope, confirming: bool },
}

impl DraftState {
    fn capture(view: &CalendarView, cx: &App) -> Option<Self> {
        if let Some(editor) = &view.editor {
            return (!editor.composing(cx)).then(|| Self::Editor { lease: editor.lease.clone(), draft: editor.draft(cx) });
        }
        let details = view.details.as_ref()?;
        let snooze = details.snooze_minutes.read(cx);
        (!snooze.has_active_composition()).then(|| Self::Details {
            lease: details.lease.clone(), snooze: snooze.value().to_string(),
            edit: details.edit_scope, delete: details.delete_scope, confirming: details.confirming_delete,
        })
    }

    fn current(&self, view: &CalendarView, cx: &App) -> bool {
        match (self, &view.editor, &view.details) {
            (Self::Editor { lease, draft }, Some(editor), None) => Arc::ptr_eq(lease, &editor.lease)
                && !editor.composing(cx) && editor.draft(cx) == *draft,
            (Self::Details { lease, snooze, edit, delete, confirming }, None, Some(details)) => {
                let input = details.snooze_minutes.read(cx);
                Arc::ptr_eq(lease, &details.lease) && !input.has_active_composition()
                    && input.value().as_str() == snooze && details.edit_scope == *edit
                    && details.delete_scope == *delete && details.confirming_delete == *confirming
            }
            _ => false,
        }
    }
}

pub(super) struct Pending {
    intent: Rc<Intent>,
    _delivery: utility_host::ForegroundDelivery,
}

fn same_request<T>(pending: Option<&Rc<T>>, intent: &Rc<T>) -> bool {
    pending.is_some_and(|pending| Rc::ptr_eq(pending, intent))
}

fn owns(pending: Option<&Pending>, intent: &Rc<Intent>) -> bool {
    same_request(pending.map(|pending| &pending.intent), intent)
}

impl Intent {
    fn child_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.child.is_current()
            && root.calendar_child_host.popup.as_ref().is_some_and(|popup|
                popup.window == self.source && popup.native == Some(self.source_native))
            && root.calendar_child_host.view.as_ref().is_some_and(|child| {
                let child = child.read(cx);
                self.child.matches(&child.receipt_for_parent())
                    && child.mounted(self.source.window_id(), true)
            })
    }

    fn current(this: &Rc<Self>, root: &RootWindow, parent: &Entity<CalendarView>, cx: &App) -> bool {
        let view = parent.read(cx);
        owns(view.child_return.as_ref(), this)
            && this.parent.is_current() && this.parent.matches(&view.mount)
            && this.draft.current(view, cx)
            && view.open && !view.rehosting && view.host == this.target && view.native == Some(this.target_native)
            && !root.restart_admission.is_fenced() && !root.root_menu_or_dialog_open(&[])
            && root.calendar_view.as_ref() == Some(parent)
            && root.root_visibility.request_revision.load(Ordering::Acquire) == this.revision
            && if view.popout {
                root.calendar_host.popup.as_ref().is_some_and(|popup|
                    popup.window == this.target && popup.native == Some(this.target_native))
                    && checked_hash_popup_visible(this.target_native)
            } else {
                root.root_window == Some(this.target) && root.native_window == Some(this.target_native)
                    && root.floating_workspace.is_mounted(KEY, view.mount_identity())
                    && json_utility::native_host_current(&root.root_visibility, this.revision, Some(this.target_native), false)
            }
            && this.child_current(root, cx)
    }

    fn source_clear(&self, cx: &mut App) -> bool {
        self.source.update(cx, |_, window, app| {
            checked_native_window(window).ok().flatten() == Some(self.source_native)
                && self.focus.is_focused(window)
                && !window.has_active_prompt() && !window.has_active_dialog(app)
                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && !context_stack_has_primary(&window.context_stack(), "Dialog")
                && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
        }).unwrap_or(false)
    }
}

fn clear_editor(view: &mut CalendarView) {
    if let Some(editor) = view.editor.take() { editor.lease.store(false, Ordering::Release); }
    if let Some(details) = view.details.take() { details.lease.store(false, Ordering::Release); }
}

pub(super) fn cancel(view: &mut CalendarView, window: &mut Window, cx: &mut Context<CalendarView>) {
    let Some(pending) = view.child_return.as_ref() else { return; };
    let intent = &pending.intent;
    if window.window_handle() != intent.source || !window.is_window_active()
        || checked_native_window(window).ok().flatten() != Some(intent.source_native)
        || window.has_active_prompt() || window.has_active_dialog(cx)
        || ["PopupMenu", "Dialog", "AlertDialog"].iter()
            .any(|name| context_stack_has_primary(&window.context_stack(), name))
        || !view.root.upgrade().is_some_and(|root| intent.child_current(root.read(cx), cx))
    { return; }
    view.child_return = None;
    cx.notify();
}

pub(super) fn finish(view: &mut CalendarView, window: &mut Window, cx: &mut Context<CalendarView>) {
    if view.child_return.is_some() || window.has_active_prompt() || window.has_active_dialog(cx)
        || ["PopupMenu", "Dialog", "AlertDialog"].iter()
            .any(|name| context_stack_has_primary(&window.context_stack(), name)) { return; }
    let Some(draft) = DraftState::capture(view, cx) else { return; };
    let Some(root) = view.root.upgrade() else { return; };
    let state = root.read(cx);
    let source = window.window_handle();
    let child_popup = state.calendar_child_host.popup.as_ref().is_some_and(|popup| popup.window == source);
    let cross_host = source != view.host;
    let capture = if child_popup && cross_host && window.is_window_active() {
        checked_native_window(window).ok().flatten().zip(view.native).zip(window.focused(cx))
            .zip(state.calendar_child_host.view.as_ref().map(|child| child.read(cx).receipt_for_parent()))
            .and_then(|(((source_native, target_native), focus), child)| {
                (current_foreground_identity() == Some(source_native.identity)
                    && state.calendar_child_host.popup.as_ref().is_some_and(|p| p.native == Some(source_native)))
                    .then(|| Rc::new(Intent {
                        parent: view.mount.clone(), child, source, source_native,
                        target: view.host, target_native, focus,
                        revision: state.root_visibility.request_revision.load(Ordering::Acquire),
                        draft,
                    }))
            })
    } else { None };
    if let Some(intent) = capture
        && let Some(permit) = state.restart_admission.admit()
    {
        let id = cx.entity_id();
        let validate = intent.clone();
        let deliver = intent.clone();
        let finish = intent.clone();
        let live_parent = intent.parent.clone();
        let live_child = intent.child.clone();
        let admission = state.restart_admission.clone();
        let delivery = root.update(cx, |_, cx| utility_host::ForegroundDelivery::start(
            cx, permit, (intent.source, intent.source_native), (intent.target, intent.target_native),
            move |root, foreground, cx| {
                let Some(parent) = root.calendar_view.as_ref().filter(|parent| parent.entity_id() == id) else { return false; };
                (foreground == validate.source_native.identity || foreground == validate.target_native.identity)
                    && Intent::current(&validate, root, parent, cx) && validate.source_clear(cx)
            },
            move || live_parent.is_current() && live_child.is_current() && !admission.is_fenced(),
            || true,
            move |root, window, cx| {
                let Some(parent) = root.calendar_view.clone().filter(|parent| parent.entity_id() == id) else { return false; };
                if !Intent::current(&deliver, root, &parent, cx) { return false; }
                parent.update(cx, |view, cx| {
                    if !view.current_in_root(root, window, cx) { return false; }
                    view.focus.focus(window, cx);
                    true
                })
            },
            move |root, delivered, cx| settle(root, id, &finish, delivered, cx),
        ));
        view.child_return = Some(Pending { intent, _delivery: delivery });
        cx.notify();
        return;
    }

    clear_editor(view);
    let _ = view.root.update(cx, |root, cx| root.retire_calendar_child(cx));
    if !cross_host { view.focus.focus(window, cx); }
    else if child_popup { window.remove_window(); }
    cx.notify();
}

fn settle(root: &mut RootWindow, id: EntityId, intent: &Rc<Intent>, delivered: bool, cx: &mut Context<RootWindow>) {
    if !delivered {
        if let Some(parent) = root.calendar_view.clone().filter(|parent| parent.entity_id() == id) {
            parent.update(cx, |view, cx| {
                if owns(view.child_return.as_ref(), intent) { view.child_return = None; cx.notify(); }
            });
        }
        return;
    }
    // Release the target window before closing the source. A new modal or focus
    // owner keeps the child mounted until the user can close it safely.
    let owner = cx.weak_entity();
    let intent = intent.clone();
    cx.defer(move |app| {
        let attempt = intent.source.update(app, |_, window, app| {
            let clear = checked_native_window(window).ok().flatten() == Some(intent.source_native)
                && intent.focus.is_focused(window) && !window.has_active_prompt() && !window.has_active_dialog(app)
                && !["PopupMenu", "Dialog", "AlertDialog"].iter()
                    .any(|name| context_stack_has_primary(&window.context_stack(), name));
            let close = owner.update(app, |root, cx| {
                let Some(parent) = root.calendar_view.clone().filter(|parent| parent.entity_id() == id) else { return false; };
                if !owns(parent.read(cx).child_return.as_ref(), &intent) { return false; }
                let close = clear && intent.child_current(root, cx) && intent.draft.current(parent.read(cx), cx);
                parent.update(cx, |view, cx| {
                    view.child_return = None;
                    if close { clear_editor(view); }
                    cx.notify();
                });
                if close { root.retire_calendar_child(cx); }
                close
            }).unwrap_or(false);
            if close { window.remove_window(); }
        });
        if attempt.is_err() {
            let _ = owner.update(app, |root, cx| {
                if let Some(parent) = root.calendar_view.clone().filter(|parent| parent.entity_id() == id) {
                    parent.update(cx, |view, cx| {
                        if owns(view.child_return.as_ref(), &intent) { view.child_return = None; cx.notify(); }
                    });
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::same_request;
    use std::rc::Rc;

    #[test]
    fn child_return_requires_the_same_request() {
        let first = Rc::new(1);
        let second = Rc::new(1);
        assert!(same_request(Some(&first), &first));
        assert!(!same_request(Some(&second), &first));
        assert!(!same_request(None, &first));
    }
}
