//! Keep a named preparation alive through detached editor activation.
use super::*;

const REVEALING: (bool, bool) = (true, false);

#[derive(Debug, PartialEq, Eq)]
struct Rollback {
    restore: Option<(bool, bool)>,
    hide: bool,
}

fn rollback_presentation(prior: (bool, bool), current_attempt: bool, shown: bool) -> Rollback {
    Rollback {
        restore: (current_attempt && prior != REVEALING).then_some(prior),
        hide: current_attempt && shown,
    }
}

// The hosted reveal owns the apply closure. Dropping it before delivery
// must release the preparation even on supersession or native host close.
struct Completion(Arc<HashWakeSignal>);
impl Completion {
    fn delivered(self) {
        self.0.close();
    }
}
impl Drop for Completion {
    fn drop(&mut self) {
        self.0.notify();
    }
}

fn pending(run: Option<&NamedRun>, token: &Arc<()>) -> bool {
    run.is_some_and(|run| {
        Arc::ptr_eq(&run.token, token)
            && run.preparing_in_editor()
            && run.host.is_none()
            && run.preflight.is_some()
    })
}

impl RootWindow {
    pub(super) fn reveal_named_editor(
        &mut self,
        token: Arc<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(popup), Some(view), Some(run)) = (
            &self.paste_sequences_popup,
            self.paste_sequences.clone(),
            self.named_paste.as_mut(),
        ) else {
            return false;
        };
        let Some(native) = popup.native else {
            return false;
        };
        if !pending(Some(run), &token) {
            return false;
        }
        let live = Arc::downgrade(run.reveal_live.insert(Arc::new(())));
        let handle = popup.window;
        let mount = view.read(cx).receipt();
        let prior = (view.read(cx).open, view.read(cx).suspended);
        if !self.paste_popup_attempt_current(
            &view,
            handle,
            &mount,
            native,
            view.read(cx).popup_activation_revision,
            prior,
            cx,
        ) {
            return false;
        }
        let attempt = view.update(cx, |view, cx| {
            let attempt = view.begin_popup_activation();
            (view.open, view.suspended) = REVEALING;
            cx.notify();
            attempt
        });
        let epoch = self.search_command_epoch;
        let signal = self.search_command_epoch_signal.clone();
        let generation = self.launcher_results.generation;
        let worker_mount = mount.clone();
        let guard = Arc::new(move || {
            live.upgrade().is_some()
                && worker_mount.is_current()
                && signal.load(Ordering::Acquire) == epoch
        });
        let wake = Arc::new(HashWakeSignal::default());
        let completion = Completion(wake.clone());
        let cleanup = token.clone();
        let cleanup_mount = mount.clone();
        let weak = view.downgrade();
        let owner = cx.weak_entity();
        let checked_token = token.clone();
        let checked_mount = mount.clone();
        let checked_view = view.downgrade();
        // A previously hidden popup may have been shown independently before
        // the activation request. Only undo a show owned by this handoff.
        let shown = std::rc::Rc::new(std::cell::Cell::new(false));
        let accepted = self.reveal_hosted_popup_with_restore_marker::<PasteSequencesView>(
            window,
            cx,
            guard,
            shown.clone(),
            move |root, app| {
                pending(root.named_paste.as_ref(), &checked_token)
                    && root.search_command_epoch == epoch
                    && root.launcher_results.generation == generation
                    && root.playback_shortcut_owner_current()
                    && !root
                        .plugin_membership_pending
                        .is_some_and(|plugin| plugin.id() == PROVIDER)
                    && checked_view.upgrade().is_some_and(|view| {
                        root.paste_popup_attempt_current(
                            &view,
                            handle,
                            &checked_mount,
                            native,
                            attempt,
                            REVEALING,
                            app,
                        ) && !view.read(app).busy()
                            && !view.read(app).draft_blocked()
                    })
            },
            move |view, window, cx| {
                if !view.live(&mount, window) || view.draft_blocked() {
                    return;
                }
                view.focus_host(window, cx);
                window.defer(cx, move |window, app| {
                    let _ = owner.update(app, |root, cx| {
                        if !pending(root.named_paste.as_ref(), &token)
                            || root.search_command_epoch != epoch
                            || root.launcher_results.generation != generation
                            || !root.playback_shortcut_owner_current()
                            || !window.is_window_active()
                            || window.has_active_prompt()
                            || window.has_active_dialog(cx)
                            || checked_native_window(window).ok().flatten() != Some(native)
                            || !root.paste_sequences.as_ref().is_some_and(|view| {
                                root.paste_popup_attempt_current(
                                    view, handle, &mount, native, attempt, REVEALING, cx,
                                ) && view.read(cx).live(&mount, window)
                                    && !view.read(cx).draft_blocked()
                                    && view.read(cx).owns_focus(window, cx)
                            })
                        {
                            return;
                        }
                        root.present_named_paste(&token, native, Some(mount), window, cx);
                        if root.named_paste.as_ref().is_some_and(|run| {
                            Arc::ptr_eq(&run.token, &token) && run.host.is_some()
                        }) {
                            completion.delivered();
                        }
                    });
                });
            },
        );
        let rollback = move |root: &RootWindow, cx: &mut Context<RootWindow>| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            let current = root.paste_popup_attempt_current(
                &view,
                handle,
                &cleanup_mount,
                native,
                attempt,
                REVEALING,
                cx,
            );
            let rollback = rollback_presentation(prior, current, shown.get());
            if rollback.hide {
                root.restore_hidden_paste_popup(
                    &view,
                    handle,
                    &cleanup_mount,
                    native,
                    attempt,
                    REVEALING,
                    cx,
                );
            }
            if let Some(restore) = rollback.restore {
                view.update(cx, |view, cx| {
                    (view.open, view.suspended) = restore;
                    cx.notify();
                });
                cx.notify();
            }
        };
        if accepted {
            cx.spawn(async move |root, cx| {
                if !wake.wait().await {
                    return;
                }
                let _ = root.update(cx, |root, cx| {
                    rollback(root, cx);
                    if pending(root.named_paste.as_ref(), &cleanup) {
                        root.refuse_named_token(
                            &cleanup,
                            "The saved sequence editor could not take focus.",
                            cx,
                        );
                    }
                });
            })
            .detach();
        } else {
            rollback(self, cx);
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn named_reveal_rollback_restores_suspension_even_before_native_show() {
        let suspended = (false, true);
        assert_eq!(
            rollback_presentation(suspended, true, false),
            Rollback {
                restore: Some(suspended),
                hide: false
            }
        );
        assert_eq!(
            rollback_presentation(suspended, true, true),
            Rollback {
                restore: Some(suspended),
                hide: true
            }
        );
        assert_eq!(
            rollback_presentation(REVEALING, true, false),
            Rollback {
                restore: None,
                hide: false
            }
        );
        assert_eq!(
            rollback_presentation(suspended, false, true),
            Rollback {
                restore: None,
                hide: false
            }
        );
    }
    #[::core::prelude::v1::test]
    fn named_reveal_only_abandoned_delivery_wakes_refusal() {
        use std::future::Future;
        use std::task::{Context as TaskContext, Poll, Waker};
        for delivered in [true, false] {
            let wake = Arc::new(HashWakeSignal::default());
            let completion = Completion(wake.clone());
            if delivered {
                completion.delivered();
            } else {
                drop(completion);
            }
            let mut task = TaskContext::from_waker(Waker::noop());
            assert_eq!(
                std::pin::Pin::new(&mut wake.wait()).poll(&mut task),
                Poll::Ready(!delivered)
            );
        }
    }
}
