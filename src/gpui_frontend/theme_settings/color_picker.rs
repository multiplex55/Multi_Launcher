//! Straight RGBA editing for the selected theme field using the shared popup.
use super::*;
pub(super) use crate::gpui_frontend::settings_color_picker::popup::{
    ColorPopupHost, Picker, channels::NumericChannels,
};
use crate::gpui_frontend::settings_color_picker::popup::{
    channels::{ChannelHost, channel_edit, numeric_space},
    copy::{CopyHost, CopySource},
};
use eframe::egui::{ecolor::Hsva, style::NumericColorSpace};

fn bytes(color: ThemeColor) -> [u8; 4] {
    [color.r, color.g, color.b, color.a]
}

fn picker_hsv([r, g, b, a]: [u8; 4]) -> Hsva {
    // ecolor's from_srgba_unmultiplied goes through Color32 and loses RGB
    // precision at low alpha. ThemeColor retains all four straight channels.
    Hsva {
        a: f32::from(a) / 255.,
        ..Hsva::from_srgb([r, g, b])
    }
}

fn theme_color(value: Hsva) -> Option<ThemeColor> {
    // ThemeSettings has straight RGBA channels and cannot store additive colors.
    if ![value.h, value.s, value.v, value.a]
        .into_iter()
        .all(f32::is_finite)
        || value.a < 0.
    {
        return None;
    }
    let [r, g, b, a] = value.to_srgba_unmultiplied();
    Some(ThemeColor { r, g, b, a })
}

fn theme_channel_edit(
    space: NumericColorSpace,
    hsv: Hsva,
    index: usize,
    text: &str,
) -> Option<Hsva> {
    if space != NumericColorSpace::GammaByte {
        return channel_edit(space, hsv, index, text);
    }
    let mut channels = hsv.to_srgba_unmultiplied();
    let channel = channels.get_mut(index)?;
    let next = text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())?
        .round()
        .clamp(0., 255.) as u8;
    if *channel == next {
        return None;
    }
    *channel = next;
    Some(picker_hsv(channels))
}

impl ThemeSettingsEditor {
    pub(super) fn selected_color(&self, cx: &App) -> Option<ThemeColor> {
        let draft = self.draft.as_ref()?;
        if self.field == ColorField::Accent && draft.preferences.accent.is_none() {
            return None;
        }
        let mut scheme = effective_color_scheme(draft, appearance::current_system(cx));
        Some(field_color(draft, &mut scheme, self.field))
    }
}

impl ColorPopupHost for ThemeSettingsEditor {
    const SWATCH_ID: &'static str = "theme-settings-color-popup";
    const SWATCH_LABEL: &'static str = "Edit theme color";

    fn color_picker(&self) -> &Picker {
        &self.picker
    }
    fn color_picker_mut(&mut self) -> &mut Picker {
        &mut self.picker
    }
    fn picker_color(&self, cx: &App) -> Option<[u8; 4]> {
        self.selected_color(cx).map(bytes)
    }
    fn picker_enabled(&self, cx: &App) -> bool {
        self.mount.is_current()
            && !self.busy
            && self.editing_color
            && self.selected_color(cx).is_some()
    }
    fn blending_visible(&self) -> bool {
        false
    }
    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.picker_enabled(cx)
            && self.picker_host == window.window_handle().window_id()
            && self
                .picker_source
                .is_none_or(|source| self.selected_color(cx) == Some(source))
            && self.current(window, cx)
    }
    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(color) = self.selected_color(cx) {
            self.picker_source = Some(color);
            // Straight channels preserve RGB even when alpha is zero.
            self.picker.hsv = picker_hsv(bytes(color)).into();
            self.open_channels(numeric_space(cx), window, cx);
        }
    }
    fn close_color_popup(&mut self, cx: &mut Context<Self>) {
        self.popup_channels = None;
        self.picker_source = None;
        self.picker.close(cx);
    }
    fn apply_pick(&mut self, value: Hsva, window: &mut Window, cx: &mut Context<Self>) {
        if !self.color_popup_current(window, cx) || self.picker_source.is_none() {
            return;
        }
        let Some(color) = theme_color(value) else {
            return;
        };
        let had_alpha = self.alpha_visible();
        if let Some(row) = &mut self.popup_channels {
            row.retire_copy();
        }
        self.picker.hsv = value.into();
        if self.picker_source != Some(color) {
            self.picker_source = Some(color);
            let field = self.field;
            let system = appearance::current_system(cx);
            self.edit(window, cx, |draft| {
                let scheme = effective_color_scheme(draft, system);
                set_color(draft, scheme, field, color);
            });
            self.hex.update(cx, |input, cx| {
                input.set_value(color_text(color), window, cx)
            });
        }
        self.refresh_after_pick(had_alpha, value, window, cx);
        cx.notify();
    }
}

impl ChannelHost for ThemeSettingsEditor {
    const FORMAT_ID: &'static str = "theme-popup-color-space";
    const CHANNEL_ID: &'static str = "theme-popup-color-channel";
    const BLEND_IDS: [&'static str; 3] = [
        "theme-popup-blend",
        "theme-popup-normal",
        "theme-popup-additive",
    ];

    fn numeric_channels(&self) -> Option<&NumericChannels> {
        self.popup_channels.as_ref()
    }
    fn open_channels(
        &mut self,
        space: NumericColorSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup_channels = Some(NumericChannels::new(
            space,
            self.picker.hsv.into(),
            window,
            cx,
        ));
        cx.notify();
    }
    fn edit_channel(
        &mut self,
        index: usize,
        space: NumericColorSpace,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = theme_channel_edit(space, self.picker.hsv.into(), index, text) {
            self.apply_pick(value, window, cx);
        }
    }
}

impl CopyHost for ThemeSettingsEditor {
    const COPY_ID: &'static str = "theme-popup-color-copy";

    fn numeric_channels_mut(&mut self) -> Option<&mut NumericChannels> {
        self.popup_channels.as_mut()
    }
    fn copy_source(
        &self,
        _: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CopySource> {
        if !self.color_popup_current(window, cx)
            || self.selected_color(cx).map(bytes) != theme_color(self.picker.hsv.into()).map(bytes)
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let state = root.read(cx);
        let section = cx.entity_id();
        let mount = self.mount.clone();
        let id = window.window_handle().window_id();
        // Theme's mount is unique for the lifetime of this editor.
        let attempt = 0;
        let receipt = state.capture_settings_operation(section, mount.clone(), attempt, id, cx)?;
        let shell = receipt.shell_receipt();
        let native = shell.native;
        let popout = shell.presentation == settings_editor::SettingsPresentation::Popout;
        let visibility = state.root_visibility.clone();
        let revision = receipt.visibility_revision();
        let visible = visibility.visible.load(Ordering::Acquire);
        let host = state.settings_editor.host_owner();
        if checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !state.settings_operation_visible_current(&receipt, section, &mount, attempt, id, cx)
        {
            return None;
        }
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
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn picker_preserves_straight_channels_at_every_alpha() {
        for alpha in 0..=255 {
            for [r, g, b] in [[252, 72, 24], [1, 127, 254], [0, 0, 0], [255, 255, 255]] {
                let value = picker_hsv([r, g, b, alpha]);
                assert_eq!(theme_color(value).map(bytes), Some([r, g, b, alpha]));
            }
        }
        assert!(
            theme_color(Hsva {
                a: -1.,
                ..Hsva::from_srgb([255, 0, 0])
            })
            .is_none()
        );
    }

    #[::core::prelude::v1::test]
    fn channel_edits_preserve_hidden_rgb_and_untouched_low_alpha_channels() {
        for alpha in [0, 1, 32, 255] {
            let hsv = picker_hsv([252, 72, 24, alpha]);
            let next = theme_channel_edit(NumericColorSpace::GammaByte, hsv, 1, "81").unwrap();
            assert_eq!(theme_color(next).map(bytes), Some([252, 81, 24, alpha]));
            assert!(theme_channel_edit(NumericColorSpace::GammaByte, hsv, 1, "72").is_none());
        }
        let hsv = picker_hsv([252, 72, 24, 0]);
        let next = theme_channel_edit(NumericColorSpace::GammaByte, hsv, 3, "255").unwrap();
        assert_eq!(theme_color(next).map(bytes), Some([252, 72, 24, 255]));
        assert!(theme_channel_edit(NumericColorSpace::GammaByte, hsv, 4, "1").is_none());
        assert!(theme_channel_edit(NumericColorSpace::GammaByte, hsv, 0, "NaN").is_none());
    }
}
