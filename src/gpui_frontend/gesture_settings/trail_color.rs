//! Gesture-specific authority and stock Color32 round trip for the shared popup.
use super::*;
use crate::gpui_frontend::settings_color_picker::popup::channels::{ChannelHost, numeric_space};
pub(super) use crate::gpui_frontend::settings_color_picker::popup::projection::PopupColors as TrailColors;
use eframe::egui::ecolor::Hsva;

#[cfg(test)]
pub(super) use crate::gpui_frontend::settings_color_picker::popup::projection::change_blending;

pub(super) fn queue_edit(queue: &mut VecDeque<Edit>, edit: Edit) {
    // Pointer samples can outpace checked live application. Preserve ordering
    // across other edits, but only the latest consecutive color is needed.
    if let (Some(Edit::TrailColor(previous)), Edit::TrailColor(next)) = (queue.back_mut(), &edit) {
        *previous = *next;
    } else {
        queue.push_back(edit);
    }
}

impl GestureSettingsEditor {
    pub(super) fn sync_trail_picker(&mut self, color: [u8; 4]) {
        if let Some(row) = &mut self.trail_channels {
            row.retire_copy();
        }
        self.trail_picker.hsv = self.trail_colors.project(color).into();
    }

    pub(super) fn remount_trail_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trail_channels = None;
        let mut picker = TrailPicker::new(window, cx);
        picker.hsv = self.trail_picker.hsv;
        self.trail_picker = picker;
    }

    pub(super) fn apply_trail_value(
        &mut self,
        hsva: Hsva,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_alpha = self.alpha_visible();
        let next = self.trail_colors.picked(hsva);
        self.sync_trail_picker(next);
        if self.fields.trail_color(cx) != Some(next) {
            self.fields.set_trail_color(next, window, cx);
            self.edit(Edit::TrailColor(next), window, cx);
        }
        self.refresh_after_pick(had_alpha, self.trail_colors.project(next), window, cx);
        cx.notify();
    }
}

impl ColorPopupHost for GestureSettingsEditor {
    const SWATCH_ID: &'static str = "gesture-trail-color";
    const SWATCH_LABEL: &'static str = "Trail overlay color";

    fn color_picker(&self) -> &TrailPicker {
        &self.trail_picker
    }

    fn color_picker_mut(&mut self) -> &mut TrailPicker {
        &mut self.trail_picker
    }

    fn picker_color(&self, cx: &App) -> Option<[u8; 4]> {
        self.fields
            .trail_color(cx)
            .or_else(|| {
                self.session
                    .as_ref()
                    .map(|session| session.shown().trail_color)
            })
            .map(|color| self.trail_colors.swatch_color(color))
    }

    fn picker_enabled(&self, cx: &App) -> bool {
        self.open
            && !self.rehosting
            && (self.popout || !self.collapsed)
            && self.picker.is_none()
            && !self.sync_fields
            && self.session.is_some()
            && (!self.busy() || self.applying_live)
            && self.fields.trail_color(cx).is_some()
    }

    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.picker_enabled(cx)
            || !self.current_window(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return false;
        };
        let root = root.read(cx);
        root.gesture_settings
            .as_ref()
            .is_some_and(|editor| editor.entity_id() == cx.entity_id())
            && !root.restart_admission.is_fenced()
            && current_foreground_identity() == Some(native.identity)
            && self.tracked_host(root, self.host.window_id(), native, self.popout)
            && if self.popout {
                checked_hash_popup_visible(native)
            } else {
                let revision = root
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire);
                json_utility::native_host_current(
                    &root.root_visibility,
                    revision,
                    Some(native),
                    false,
                )
            }
    }

    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bytes) = self.fields.trail_color(cx) {
            self.sync_trail_picker(bytes);
        }
        self.open_channels(numeric_space(cx), window, cx);
    }

    fn close_color_popup(&mut self, cx: &mut Context<Self>) {
        self.trail_channels = None;
        self.trail_picker.close(cx);
    }

    fn apply_pick(&mut self, value: Hsva, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_trail_value(value, window, cx);
    }
}
