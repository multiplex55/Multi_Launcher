//! Retained controls for a single style edit. Changes stay local until Set value.
use super::*;
use gpui::{Hsla, Rgba};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};

#[derive(Default)]
pub(in crate::gpui_frontend::radial_designer) struct StyleWidgets {
    color: Option<Entity<ColorPickerState>>,
    opacity: Option<Entity<SliderState>>,
}

fn rgba(value: &Value) -> Option<[u8; 4]> {
    let channel = |name| value.get(name)?.as_u64().and_then(|v| u8::try_from(v).ok());
    Some([
        channel("red")?,
        channel("green")?,
        channel("blue")?,
        channel("alpha")?,
    ])
}

fn hsla([r, g, b, a]: [u8; 4]) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.,
        g: f32::from(g) / 255.,
        b: f32::from(b) / 255.,
        a: f32::from(a) / 255.,
    }
    .into()
}

fn channels(color: Hsla) -> [u8; 4] {
    let color = Rgba::from(color);
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    [
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    ]
}

impl StyleWidgets {
    pub(super) fn new(
        field: &FieldSelection,
        kind: StyleControlKind,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Designer>,
    ) -> Self {
        let mut widgets = Self::default();
        if kind == StyleControlKind::Color {
            let color = cx.new(|cx| {
                ColorPickerState::new(window, cx)
                    .default_value(hsla(rgba(value).unwrap_or([255; 4])))
            });
            let target = field.clone();
            cx.subscribe_in(
                &color,
                window,
                move |view, state, event: &ColorPickerEvent, window, cx| {
                    if !field_current(view, &target, cx)
                        || view.style_widgets.color.as_ref() != Some(state)
                    {
                        return;
                    }
                    let Some(_permit) = style_permit(view, &target, cx) else { return; };
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        let [r, g, b, _] = channels(*color);
                        // The picker edits RGB. Keep the explicit alpha in the text field.
                        let alpha = parse_value(
                            StyleControlKind::Color,
                            view.style_input.read(cx).value().as_str(),
                        )
                        .ok()
                        .and_then(|value| rgba(&value))
                        .map_or(255, |v| v[3]);
                        let text = format!("#{r:02X}{g:02X}{b:02X}{alpha:02X}");
                        view.style_input
                            .update(cx, |input, cx| input.set_value(text, window, cx));
                        cx.notify();
                    }
                },
            )
            .detach();
            widgets.color = Some(color);
        }
        if kind == StyleControlKind::Opacity {
            let initial = value
                .as_f64()
                .filter(|v| v.is_finite())
                .unwrap_or(1.)
                .clamp(0., 1.) as f32;
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(1.)
                    .step(0.01)
                    .default_value(initial)
            });
            let target = field.clone();
            cx.subscribe_in(
                &slider,
                window,
                move |view, state, event: &SliderEvent, window, cx| {
                    if !field_current(view, &target, cx)
                        || view.style_widgets.opacity.as_ref() != Some(state)
                    {
                        return;
                    }
                    let Some(_permit) = style_permit(view, &target, cx) else { return; };
                    if let SliderEvent::Change(SliderValue::Single(value)) = event {
                        if value.is_finite() && (0. ..=1.).contains(value) {
                            view.style_input.update(cx, |input, cx| {
                                input.set_value(value.to_string(), window, cx)
                            });
                            cx.notify();
                        }
                    }
                },
            )
            .detach();
            widgets.opacity = Some(slider);
        }
        widgets
    }

    pub(super) fn control(&self, cx: &App) -> Option<AnyElement> {
        if let Some(color) = &self.color {
            return Some(
                ColorPicker::new(color)
                    .label("Choose color")
                    .accessibility_label("Choose style color")
                    .small()
                    .into_any_element(),
            );
        }
        if let Some(slider) = &self.opacity {
            let progress = gpui::relative(slider.read(cx).percentage().end);
            return Some(
                Slider::new(slider)
                    .accessibility_label("Opacity")
                    .w(px(180.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(
                        SliderTrack::new(slider)
                            .w_full()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .child(
                                SliderIndicator::new(slider)
                                    .relative()
                                    .w_full()
                                    .h(px(8.))
                                    .bg(rgb(0x547db5))
                                    .rounded(px(4.))
                                    .child(
                                        SliderThumb::new(slider)
                                            .absolute()
                                            .left(progress)
                                            .top(px(-7.))
                                            .ml(px(-8.))
                                            .w(px(16.))
                                            .h(px(22.))
                                            .rounded(px(4.))
                                            .bg(rgb(0x88aadd)),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }
        None
    }
}
