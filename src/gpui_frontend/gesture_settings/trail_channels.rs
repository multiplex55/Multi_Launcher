//! Trail-specific blending, signed-alpha projection and checked Copy.
use super::*;
pub(super) use crate::gpui_frontend::settings_color_picker::popup::channels::channel_edit;
#[cfg(test)]
pub(super) use crate::gpui_frontend::settings_color_picker::popup::channels::channel_text;
use crate::gpui_frontend::settings_color_picker::popup::channels::{ChannelHost, NumericChannels};
use eframe::egui::{ecolor::Hsva, style::NumericColorSpace};
use gpui_kit::component::{
    Sizable as _,
    radio::{Radio, RadioGroup},
};

mod copy;

pub(super) struct Channels {
    numeric: NumericChannels,
}

impl ChannelHost for GestureSettingsEditor {
    const FORMAT_ID: &'static str = "trail-color-space";
    const CHANNEL_ID: &'static str = "trail-color-channel";

    fn numeric_channels(&self) -> Option<&NumericChannels> {
        self.trail_channels.as_ref().map(|row| &row.numeric)
    }

    fn open_channels(
        &mut self,
        space: NumericColorSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trail_channels = Some(Channels {
            numeric: NumericChannels::new(space, self.trail_picker.hsv.into(), window, cx),
        });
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

impl Channels {
    pub(super) fn retire_copy(&mut self) {
        self.numeric.retire_copy();
    }

    pub(super) fn refresh(&self, hsv: Hsva, window: &mut Window, cx: &mut App) {
        self.numeric.refresh(hsv, window, cx);
    }

    pub(super) fn blending_row(
        &self,
        side: Pixels,
        additive: bool,
        cx: &mut Context<GestureSettingsEditor>,
    ) -> AnyElement {
        let token = self.numeric.inputs[0].clone();
        let group = RadioGroup::horizontal("trail-color-blending")
            .selected_index(Some(usize::from(additive)))
            .child(Radio::new("trail-blend-normal").small().label("Normal"))
            .child(Radio::new("trail-blend-additive").small().label("Additive"))
            .on_change(cx.listener(move |view, selected: &usize, window, cx| {
                if !view.channel_current(0, &token, window, cx)
                    || view
                        .trail_channels
                        .as_ref()
                        .is_none_or(|row| row.numeric.composing(cx))
                {
                    return;
                }
                if let Some(value) =
                    trail_color::change_blending(view.trail_picker.hsv.into(), *selected == 1)
                {
                    view.trail_picker.focus.focus(window, cx);
                    view.apply_trail_value(value, window, cx);
                }
                cx.stop_propagation();
            }));
        div()
            .w(side)
            .flex()
            .items_center()
            .gap(px(6.))
            .text_sm()
            .child("Blending:")
            .child(group)
            .into_any_element()
    }

    pub(super) fn render(
        &self,
        side: Pixels,
        alpha_visible: bool,
        cx: &mut Context<GestureSettingsEditor>,
    ) -> AnyElement {
        self.numeric.render(side, alpha_visible, cx)
    }
}
