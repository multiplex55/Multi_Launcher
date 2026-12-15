//! Gesture-specific authority and stock Color32 round trip for the shared popup.
use super::*;
use crate::gpui_frontend::settings_color_picker::popup::channels::{ChannelHost, numeric_space};
use eframe::egui::{Color32, ecolor::Hsva};

// Stock reconstructs a Color32 from stored, premultiplied channels as if
// they were straight on each frame. Hue and saturation survive only when
// that reconstructed key matches a previous popup output. egui's FixedCache
// is private, so keep a small, editor-local history of recent selections.
#[derive(Default)]
pub(super) struct TrailColors(VecDeque<(Color32, Hsva)>);

impl TrailColors {
    pub(super) fn project(&self, [r, g, b, a]: [u8; 4]) -> Hsva {
        let key = Color32::from_rgba_unmultiplied(r, g, b, a);
        self.0
            .iter()
            .find(|(color, _)| *color == key)
            .map_or_else(|| Hsva::from(key), |(_, hsv)| *hsv)
    }

    pub(super) fn picked(&mut self, hsva: Hsva) -> [u8; 4] {
        let key = Color32::from(hsva);
        self.0.retain(|(color, _)| *color != key);
        self.0.push_front((key, hsva));
        self.0.truncate(32);
        key.to_array()
    }
}

pub(super) fn change_blending(mut hsv: Hsva, additive: bool) -> Option<Hsva> {
    // Zero is transparent in both directions. Only a strictly negative
    // alpha selects additive blending in the stock picker.
    if hsv.a == 0. || (hsv.a < 0.) == additive {
        return None;
    }
    hsv.a = if additive { -hsv.a.abs() } else { hsv.a.abs() };
    Some(hsv)
}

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
        if had_alpha != self.alpha_visible() {
            // Reprojection can change the sign even during a channel edit.
            // Retire captures and field identities before changing the row.
            self.trail_picker.invalidate_controls();
            self.trail_picker.focus.focus(window, cx);
            self.open_channels(numeric_space(cx), window, cx);
        } else if let Some(row) = &self.trail_channels {
            row.refresh(self.trail_colors.project(next), window, cx);
        }
        cx.notify();
    }
}

impl ColorPopupHost for GestureSettingsEditor {
    const SWATCH_ID: &'static str = "gesture-trail-color";
    const SWATCH_LABEL: &'static str = "Trail overlay color";
    const SHOW_RGB_AT_ZERO_ALPHA: bool = true;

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
            .map(|color| self.trail_colors.project(color).to_srgba_unmultiplied())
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
        self.open_channels(numeric_space(cx), window, cx);
    }

    fn close_color_popup(&mut self, cx: &mut Context<Self>) {
        self.trail_channels = None;
        self.trail_picker.close(cx);
    }

    fn channel_row(&self, side: Pixels, _: [u8; 4], cx: &mut Context<Self>) -> AnyElement {
        self.trail_channels.as_ref().map_or_else(
            || div().into_any_element(),
            |row| row.render(side, self.alpha_visible(), cx),
        )
    }

    fn blending_row(&self, side: Pixels, cx: &mut Context<Self>) -> AnyElement {
        self.trail_channels.as_ref().map_or_else(
            || div().into_any_element(),
            |row| row.blending_row(side, !self.alpha_visible(), cx),
        )
    }

    fn alpha_visible(&self) -> bool {
        self.trail_picker.hsv.a >= 0.
    }

    fn apply_pick(&mut self, _: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        self.apply_trail_value(self.trail_picker.hsv.into(), window, cx);
    }
}
