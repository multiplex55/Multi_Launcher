//! Copy belongs to one numeric row. The host supplies its own checked source.
use super::*;
use channels::{ChannelHost, NumericChannels, channel_text};
use gpui_kit::component::Sizable as _;
use std::sync::atomic::AtomicBool;

pub(in crate::gpui_frontend) fn copy_values(
    clipboard: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    space: NumericColorSpace,
    hsv: Hsva,
    current: &dyn Fn() -> bool,
) -> Result<(), String> {
    let channels = channel_text(space, hsv);
    let count = if hsv.a < 0. { 3 } else { 4 };
    external_launch::copy_if_current(clipboard, &channels[..count].join(", "), current)
}

pub(in crate::gpui_frontend) struct CopySource {
    pub root: Entity<RootWindow>,
    // Only thread-safe receipts may cross into the clipboard backend.
    pub current: Box<dyn Fn() -> bool + Send>,
}

pub(in crate::gpui_frontend) trait CopyHost: ChannelHost {
    const COPY_ID: &'static str;
    fn numeric_channels_mut(&mut self) -> Option<&mut NumericChannels>;
    fn copy_source(
        &self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CopySource>;
}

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

    #[cfg(test)]
    pub(super) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub(super) fn button<T: CopyHost>(
        &self,
        token: Entity<InputState>,
        cx: &mut Context<T>,
    ) -> AnyElement {
        Button::new(T::COPY_ID)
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
                    start_copy(view, &token, window, cx);
                }
            }))
            .into_any_element()
    }
}

fn start_copy<T: CopyHost>(
    view: &mut T,
    token: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let Some(row) = view.numeric_channels() else {
        return;
    };
    if row.copy.pending.is_some() || row.composing(cx) {
        return;
    }
    let focus = row.copy.focus.clone();
    focus.focus(window, cx);
    if !focus.is_focused(window) || !view.channel_current(0, token, window, cx) {
        return;
    }
    let Some(CopySource { root, current }) = view.copy_source(&focus, window, cx) else {
        return;
    };
    let hsv = Hsva::from(view.color_picker().hsv);
    let Some(row) = view.numeric_channels_mut() else {
        return;
    };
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
    let worker_lease = lease.clone();
    let task = cx.background_executor().spawn(async move {
        copy_values(
            &multi_launcher::clipboard_modify::ArboardClipboardBackend,
            space,
            hsv,
            &|| worker_lease.load(Ordering::Acquire) && !admission.is_fenced() && current(),
        )
    });
    let root = root.downgrade();
    let host = window.window_handle();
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
                    && view.color_picker().focused_popup(window, cx)
                    && view.color_popup_current(window, cx);
                if let Some(row) = view.numeric_channels_mut()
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

impl CopyHost for ColorPickerSettings {
    const COPY_ID: &'static str = "settings-popup-color-copy";

    fn numeric_channels_mut(&mut self) -> Option<&mut NumericChannels> {
        self.popup_channels.as_mut()
    }

    fn copy_source(
        &self,
        _: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CopySource> {
        let root = self.root.upgrade()?;
        let state = root.read(cx);
        let section = cx.entity_id();
        let mount = self.mount.clone();
        let attempt = self.attempt;
        let host = self.host.clone();
        let id = window.window_handle().window_id();
        let receipt = state.capture_settings_operation(section, mount.clone(), attempt, id, cx)?;
        let shell = receipt.shell_receipt();
        let native = shell.native;
        let popout = shell.presentation == settings_editor::SettingsPresentation::Popout;
        let visibility = state.root_visibility.clone();
        let revision = receipt.visibility_revision();
        let visible = visibility.visible.load(Ordering::Acquire);
        if self.current_channels(cx) != self.draft
            || self
                .draft
                .is_none_or(|bytes| self.picker.hsv != HsvaGamma::from(self.colors.project(bytes)))
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !state.settings_operation_visible_current(&receipt, section, &mount, attempt, id, cx)
        {
            return None;
        }
        // Row replacement and draft changes revoke the shared action lease.
        // Recheck the shell owner again after clipboard acquisition, off-thread.
        Some(CopySource {
            root,
            current: Box::new(move || {
                receipt.host_current(&host, section, &mount, attempt, id)
                    && visibility.is_current(revision, visible)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
            }),
        })
    }
}

#[cfg(test)]
pub(in crate::gpui_frontend) mod tests {
    use super::super::{
        channels::channel_edit,
        projection::{PopupColors, change_blending},
    };
    use super::{Hsva, copy_values};
    use eframe::egui::style::NumericColorSpace::{GammaByte, Linear};
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use std::sync::Mutex;

    #[derive(Default)]
    pub(in crate::gpui_frontend) struct ColorClipboard {
        pub(in crate::gpui_frontend) written: Mutex<Vec<String>>,
        pub(in crate::gpui_frontend) fail: bool,
    }

    impl ClipboardBackend for ColorClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> {
            panic!("copy must never read the clipboard");
        }

        fn write_text(&self, _: &str) -> Result<(), ClipboardError> {
            panic!("copy must never use an unchecked write");
        }

        #[cfg(not(windows))]
        fn write_text_if(
            &self,
            text: &str,
            current: &dyn Fn() -> bool,
        ) -> Result<bool, ClipboardError> {
            self.write_text_acquired_if(text, current)
        }

        fn write_text_acquired_if(
            &self,
            text: &str,
            current: &dyn Fn() -> bool,
        ) -> Result<bool, ClipboardError> {
            if !current() {
                return Ok(false);
            }
            if self.fail {
                return Err(ClipboardError::TimedOut);
            }
            self.written.lock().unwrap().push(text.to_owned());
            Ok(true)
        }
    }

    #[test]
    fn screen_copy_formats_projected_channels_including_cached_transparent_rgb() {
        let clipboard = ColorClipboard::default();
        let mut colors = PopupColors::default();
        let clear = colors.select(Hsva {
            a: 0.,
            ..Hsva::from_srgb([252, 72, 24])
        });
        for color in [[255, 72, 0, 255], [252, 72, 24, 128], clear.to_array()] {
            let hsv = colors.project(color);
            for space in [GammaByte, Linear] {
                copy_values(&clipboard, space, hsv, &|| true).unwrap();
            }
        }
        assert_eq!(
            clipboard.written.lock().unwrap().as_slice(),
            [
                "255, 72, 0, 255",
                "1.000, 0.065, 0.000, 1.000",
                "251, 72, 24, 128",
                "0.965, 0.064, 0.009, 0.502",
                "252, 72, 24, 0",
                "0.973, 0.065, 0.009, 0.000",
            ]
        );
    }

    #[test]
    fn screen_copy_uses_rgb_only_while_the_black_cache_key_retains_additive() {
        let clipboard = ColorClipboard::default();
        let mut colors = PopupColors::default();
        let black = colors.project([0, 0, 0, 255]);
        let bytes = colors
            .select(change_blending(black, true).unwrap())
            .to_array();
        assert_eq!(bytes, [0; 4]);
        let signed = colors.project(bytes);
        assert_eq!(signed.a, -1.);
        assert!(channel_edit(GammaByte, signed, 3, "255").is_none());
        assert!(channel_edit(Linear, signed, 3, "1").is_none());
        for space in [GammaByte, Linear] {
            copy_values(&clipboard, space, signed, &|| true).unwrap();
        }
        let restored = colors
            .select(change_blending(signed, false).unwrap())
            .to_array();
        assert_eq!(restored, [0, 0, 0, 255]);
        copy_values(&clipboard, GammaByte, colors.project(restored), &|| true).unwrap();
        let cold = PopupColors::default().project(bytes);
        assert_eq!(cold.a, 0.);
        copy_values(&clipboard, GammaByte, cold, &|| true).unwrap();
        assert_eq!(
            clipboard.written.lock().unwrap().as_slice(),
            [
                "0, 0, 0",
                "0.000, 0.000, 0.000",
                "0, 0, 0, 255",
                "0, 0, 0, 0"
            ]
        );
    }

    #[test]
    fn screen_copy_refuses_retired_authority_before_and_after_acquisition() {
        let clipboard = ColorClipboard::default();
        let hsv = PopupColors::default().project([252, 72, 24, 0]);
        use crate::gpui_frontend::{
            EntityId, ForegroundIdentity, NativeWindow, WindowId, settings_editor, utility_mount,
        };
        let mut state = settings_editor::SettingsEditorState::default();
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 11,
                process_id: 12,
                thread_id: 13,
            },
        };
        let window = WindowId::from(7);
        state.attach(window, native);
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let section = EntityId::from(17);
        let host = state.host_owner();
        let receipt = host
            .operation(section, mount.clone(), 1, 22, window)
            .unwrap();
        let state = std::cell::RefCell::new(state);
        let acquired = std::cell::Cell::new(false);
        let current = || {
            if acquired.replace(true) {
                state
                    .borrow_mut()
                    .replace_host(
                        WindowId::from(8),
                        native,
                        settings_editor::SettingsPresentation::Popout,
                    )
                    .unwrap();
            }
            receipt.host_current(&host, section, &mount, 1, window)
        };
        // The first authorization passes. During acquisition the original
        // section is still alive but its native host has been replaced.
        assert_eq!(
            copy_values(&clipboard, GammaByte, hsv, &current).unwrap_err(),
            "Action was superseded."
        );
        assert!(acquired.get());
        assert!(receipt.session_current(section, &mount, 1));
        owner.retire();
        assert_eq!(
            copy_values(&clipboard, Linear, hsv, &|| receipt
                .session_current(section, &mount, 1))
            .unwrap_err(),
            "Action was superseded."
        );
        assert!(clipboard.written.lock().unwrap().is_empty());
    }
}
