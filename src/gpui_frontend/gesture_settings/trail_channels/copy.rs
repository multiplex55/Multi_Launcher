//! One checked clipboard write owned by the current popup channel row.
use super::*;
use std::sync::atomic::AtomicBool;

pub(super) struct CopyAction {
    focus: FocusHandle,
    pending: Option<PendingCopy>,
    pub(super) error: Option<String>,
}

struct PendingCopy {
    lease: Arc<AtomicBool>,
    _blur: Subscription,
}

// Closing/remounting the popup or changing its format drops the row.
impl Drop for PendingCopy {
    fn drop(&mut self) {
        self.lease.store(false, Ordering::Release);
    }
}

impl CopyAction {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            pending: None,
            error: None,
        }
    }

    pub(super) fn retire(&mut self) {
        self.pending = None;
        self.error = None;
    }

    pub(super) fn button(
        &self,
        token: Entity<InputState>,
        cx: &mut Context<GestureSettingsEditor>,
    ) -> AnyElement {
        Button::new("trail-color-copy")
            .label("📋")
            .accessibility_label("Copy color values")
            .tooltip("Copy color values")
            .small()
            .w(px(24.))
            .h(px(24.))
            .px(px(1.))
            .track_focus(&self.focus)
            .tab_stop(true)
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                if view.channel_current(0, &token, window, cx) {
                    view.copy_trail_channels(window, cx);
                }
            }))
            .into_any_element()
    }
}

impl GestureSettingsEditor {
    fn copy_trail_channels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(native), Some(row)) =
            (self.root.upgrade(), self.native, &mut self.trail_channels)
        else {
            return;
        };
        if row.copy.pending.is_some()
            || row
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        {
            return;
        }
        let focus = row.copy.focus.clone();
        focus.focus(window, cx);
        if !focus.is_focused(window)
            || !root
                .read(cx)
                .external_owner_is_current(Some(&focus), window, cx)
        {
            return;
        }
        let admission = root.read(cx).restart_admission.clone();
        let Some(permit) = admission.admit() else {
            return;
        };
        let lease = Arc::new(AtomicBool::new(true));
        let admitted = root.update(cx, |root, cx| {
            if root.clipboard_modify_startup.pending
                || root
                    .clipboard_modify_view
                    .as_ref()
                    .is_some_and(|view| view.read(cx).blocks_close())
                || !root
                    .external_launch
                    .begin_auxiliary_effect(lease.clone(), true)
            {
                return false;
            }
            if let Some(modify) = &root.clipboard_modify_view {
                modify.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !admitted {
            row.copy.error = Some("Another clipboard or utility action is still active.".into());
            cx.notify();
            return;
        }

        let blur = lease.clone();
        row.copy.pending = Some(PendingCopy {
            lease: lease.clone(),
            _blur: cx.on_blur(&focus, window, move |_, _, _| {
                blur.store(false, Ordering::Release)
            }),
        });
        row.copy.error = None;
        let space = row.space;
        let hsv = Hsva::from(self.trail_picker.hsv);
        let mount = self.mount.clone();
        let popout = self.popout;
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            copy_values(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                space,
                hsv,
                &|| {
                    worker_lease.load(Ordering::Acquire)
                        && mount.is_current()
                        && !admission.is_fenced()
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(
                            &visibility,
                            revision,
                            Some(native),
                            popout,
                        )
                },
            )
        });
        let root = self.root.clone();
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if root.launcher_search_error.as_deref()
                    == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT)
                {
                    root.launcher_search_error = None;
                }
                if let Some(modify) = &root.clipboard_modify_view {
                    modify.update(cx, |view, cx| view.launcher_effect_settled(cx));
                }
                cx.notify();
            });
            if let Some(view) = weak.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    let current = lease.load(Ordering::Acquire)
                        && focus.is_focused(window)
                        && view.trail_picker.focused_popup(window, cx)
                        && view.color_popup_current(window, cx);
                    if let Some(row) = &mut view.trail_channels
                        && row
                            .copy
                            .pending
                            .as_ref()
                            .is_some_and(|pending| Arc::ptr_eq(&pending.lease, &lease))
                    {
                        row.copy.pending = None;
                        if current {
                            row.copy.error = result.err();
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}
