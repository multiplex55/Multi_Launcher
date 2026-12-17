//! Trail's channel identities and checked owner for the shared color controls.
use super::*;
use crate::gpui_frontend::settings_color_picker::popup::channels::ChannelHost;
#[cfg(test)]
pub(super) use crate::gpui_frontend::settings_color_picker::popup::channels::channel_text;
pub(super) use crate::gpui_frontend::settings_color_picker::popup::channels::{
    NumericChannels as Channels, channel_edit,
};
use eframe::egui::style::NumericColorSpace;

mod copy;

impl ChannelHost for GestureSettingsEditor {
    const FORMAT_ID: &'static str = "trail-color-space";
    const CHANNEL_ID: &'static str = "trail-color-channel";
    const BLEND_IDS: [&'static str; 3] = [
        "trail-color-blending",
        "trail-blend-normal",
        "trail-blend-additive",
    ];

    fn numeric_channels(&self) -> Option<&Channels> {
        self.trail_channels.as_ref()
    }

    fn open_channels(
        &mut self,
        space: NumericColorSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trail_channels = Some(Channels::new(
            space,
            self.trail_picker.hsv.into(),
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
        if let Some(value) = channel_edit(space, self.trail_picker.hsv.into(), index, text) {
            self.apply_trail_value(value, window, cx);
        }
    }
}
