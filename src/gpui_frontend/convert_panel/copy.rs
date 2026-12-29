//! A result is copied exactly as displayed, only while its editor still owns it.
use super::*;

#[derive(Default)]
pub(super) struct State {
    lease: Option<Arc<AtomicBool>>,
    feedback: Option<&'static str>,
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.lease.is_some()
    }
    pub(super) fn invalidate(&mut self) {
        if let Some(lease) = self.lease.take() {
            lease.store(false, Ordering::Release);
        }
        self.feedback = None;
    }

    fn finish(&mut self, lease: &Arc<AtomicBool>, message: &'static str) {
        if self
            .lease
            .as_ref()
            .is_some_and(|live| Arc::ptr_eq(live, lease))
        {
            self.lease = None;
            self.feedback = lease.swap(false, Ordering::AcqRel).then_some(message);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.invalidate();
    }
}

fn displayed_result(session: &Session, revision: u64, index: usize) -> Option<&str> {
    if session.revision != revision {
        return None;
    }
    Some(session.results.get(index)?.value.as_ref().ok()?.display())
}

pub(super) fn allowed(root: &RootWindow, owner: gpui::EntityId, mount: MountIdentity) -> bool {
    root.convert_panel
        .as_ref()
        .is_some_and(|view| view.entity_id() == owner)
        && root.floating_workspace.is_mounted(KEY, mount)
        && root.floating_workspace.focused_window() == Some(KEY)
        && !root.plugin_membership_uncertain
        && root
            .plugin_membership_pending
            .is_none_or(|plugin| plugin.id() != "convert_panel")
        && root
            .enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains("convert_panel"))
        && !root.restart_admission.is_fenced()
}

impl ConvertPanel {
    pub(super) fn copy_button(
        &self,
        mount: MountIdentity,
        revision: u64,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let focus = &self.reveal.copy[index];
        let button = self
            .reveal_wrapper(focus, true, mount, cx)
            .capture_key_down(|event, window, cx| {
                if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })
            .child(
                Button::new(("convert-copy", index))
                    .track_focus(focus)
                    .small()
                    .label("Copy")
                    .accessibility_label(format!("Copy result {}", index + 1))
                    .tab_stop(true)
                    .disabled(
                        self.copy.lease.is_some()
                            || self.loading_preferences
                            || self.saving_preferences,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.copy_result(mount, revision, index, window, cx);
                    })),
            )
            .into_any_element();
        self.jump.button(
            &format!("copy-{index}"),
            "Copy",
            focus,
            button,
            !self.copy.pending() && !self.loading_preferences && !self.saving_preferences,
            cx,
        )
    }

    pub(super) fn copy_feedback(&self) -> Option<AnyElement> {
        self.copy.feedback.map(|message| {
            Label::new(message)
                .id("convert-copy-feedback")
                .into_any_element()
        })
    }

    fn copy_result(
        &mut self,
        mount: MountIdentity,
        revision: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.copy.lease.is_some()
            || self.loading_preferences
            || self.saving_preferences
            || !self.current(mount, window, cx)
            || !self.owns_focus(window, cx)
        {
            return;
        }
        let Some(text) = displayed_result(&self.session, revision, index) else {
            return;
        };
        let Some(editors) = &self.editors else { return };
        let input = editors.value.read(cx);
        if input.has_active_composition() || input.value().as_str() != self.session.draft.input {
            return;
        }
        let receipt = editors.receipt.clone();
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let owner = cx.entity_id();
        let host = root.read(cx);
        let Some(native) = host.native_window else {
            return;
        };
        let visibility = host.root_visibility.clone();
        let request = visibility.request_revision.load(Ordering::Acquire);
        if !allowed(host, owner, mount)
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !json_utility::native_host_current(&visibility, request, Some(native), false)
        {
            return;
        }
        let admission = host.restart_admission.clone();
        let Some(permit) = admission.admit() else {
            return;
        };
        let lease = Arc::new(AtomicBool::new(true));
        let reserved = root.update(cx, |root, cx| {
            if root.clipboard_modify_startup.pending
                || root
                    .clipboard_modify_view
                    .as_ref()
                    .is_some_and(|editor| editor.read(cx).blocks_close())
                || !root
                    .external_launch
                    .begin_auxiliary_effect(lease.clone(), true)
            {
                return false;
            }
            if let Some(editor) = &root.clipboard_modify_view {
                editor.update(cx, |editor, cx| {
                    editor.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !reserved {
            self.copy.feedback =
                Some("Another clipboard action is active. Try Copy again when it finishes.");
            cx.notify();
            return;
        }
        self.copy.lease = Some(lease.clone());
        self.copy.feedback = None;
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        });
        let inactive = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        });
        let workspace = lease.clone();
        let observer = cx.observe(&root, move |_, root, cx| {
            if !allowed(root.read(cx), owner, mount) {
                workspace.store(false, Ordering::Release);
            }
        });
        let worker = lease.clone();
        let payload = text.to_owned();
        let task = cx.background_executor().spawn(async move {
            external_launch::copy_if_current(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                &payload,
                &|| {
                    worker.load(Ordering::Acquire)
                        && receipt.is_current()
                        && !admission.is_fenced()
                        && json_utility::native_host_current(
                            &visibility,
                            request,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity)
                        && worker.load(Ordering::Acquire)
                },
            )
        });
        let root = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _guards = (permit, focus_guard, activation, observer);
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if root.launcher_search_error.as_deref()
                    == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT)
                {
                    root.launcher_search_error = None;
                }
                if let Some(editor) = &root.clipboard_modify_view {
                    editor.update(cx, |editor, cx| editor.launcher_effect_settled(cx));
                }
                if root.restart_status.as_deref() == Some(file_search_preview::WAIT) {
                    root.restart_status = None;
                }
                cx.notify();
            });
            let _ = weak.update(cx, |view, cx| {
                let message = if outcome.is_ok() {
                    "Result copied."
                } else {
                    "Could not copy result. Try Copy again."
                };
                view.copy.finish(&lease, message);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, AtomicBool, DisplayPreferences, Ordering, Session, State, displayed_result};

    #[test]
    fn copy_requires_the_exact_rendered_row_and_revision() {
        let mut session = Session::default();
        session.draft.reconcile_selections();
        session.draft.input = "10".into();
        session.refresh(&DisplayPreferences::default());
        let revision = session.revision;
        assert_eq!(
            displayed_result(&session, revision, 0),
            Some(session.results[0].value.as_ref().unwrap().display())
        );
        assert!(displayed_result(&session, revision, session.results.len()).is_none());
        session.draft.input = "invalid expression".into();
        session.refresh(&DisplayPreferences::default());
        assert!(displayed_result(&session, revision, 0).is_none());
        assert!(displayed_result(&session, session.revision, 0).is_none());
    }

    #[test]
    fn revoked_conversion_copy_cannot_publish_or_settle_a_later_click() {
        let old = Arc::new(AtomicBool::new(true));
        let mut state = State {
            lease: Some(old.clone()),
            feedback: None,
        };
        state.invalidate();
        assert!(!old.load(Ordering::Acquire));
        let new = Arc::new(AtomicBool::new(true));
        state.lease = Some(new.clone());
        state.finish(&old, "stale");
        assert!(state.feedback.is_none());
        assert!(Arc::ptr_eq(state.lease.as_ref().unwrap(), &new));
        new.store(false, Ordering::Release);
        state.finish(&new, "blurred");
        assert!(state.lease.is_none() && state.feedback.is_none());
    }
}
