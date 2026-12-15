//! Transient straight-channel editors for one opening of the Trail color popup.
use super::super::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use super::*;
use eframe::egui::{ecolor::Hsva, style::NumericColorSpace};
use gpui_kit::component::{
    Sizable as _,
    radio::{Radio, RadioGroup},
};
use std::cell::RefCell;

use NumericColorSpace::{GammaByte, Linear};

mod copy;

const LABELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

pub(super) fn channel_text(space: NumericColorSpace, hsv: Hsva) -> [String; 4] {
    match space {
        GammaByte => hsv.to_srgba_unmultiplied().map(|v| v.to_string()),
        Linear => hsv.to_rgba_unmultiplied().map(|v| format!("{v:.3}")),
    }
}

pub(super) fn copy_values(
    clipboard: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    space: NumericColorSpace,
    hsv: Hsva,
    current: &dyn Fn() -> bool,
) -> Result<(), String> {
    let channels = channel_text(space, hsv);
    let count = if hsv.a < 0. { 3 } else { 4 };
    external_launch::copy_if_current(clipboard, &channels[..count].join(", "), current)
}

pub(super) fn channel_edit(
    space: NumericColorSpace,
    hsv: Hsva,
    index: usize,
    text: &str,
) -> Option<Hsva> {
    if index == 3 && hsv.a < 0. {
        return None;
    }
    let value = text.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
    match space {
        GammaByte => {
            let mut channels = hsv.to_srgba_unmultiplied();
            let next = value.round().clamp(0., 255.) as u8;
            if next == channels[index] {
                return None;
            }
            channels[index] = next;
            if hsv.a < 0. {
                let [r, g, b, _] = channels;
                Some(Hsva {
                    a: hsv.a,
                    ..Hsva::from_additive_srgb([r, g, b])
                })
            } else {
                Some(Hsva::from_srgba_unmultiplied(channels))
            }
        }
        Linear => {
            let mut channels = hsv.to_rgba_unmultiplied();
            let next = value.clamp(0., 1.);
            // Returning the displayed three decimals must not quantize an
            // untouched channel or multiply a translucent selection again.
            if next == channels[index]
                || format!("{:.3}", channels[index]).parse::<f32>().ok() == Some(next)
            {
                return None;
            }
            channels[index] = next;
            let [r, g, b, a] = channels;
            if hsv.a < 0. {
                Some(Hsva {
                    a: hsv.a,
                    ..Hsva::from_rgb([r, g, b])
                })
            } else {
                Some(Hsva::from_rgba_unmultiplied(r, g, b, a))
            }
        }
    }
}

pub(super) struct Channels {
    space: NumericColorSpace,
    copy: copy::CopyAction,
    inputs: [Entity<InputState>; 4],
    drags: [Rc<RefCell<Option<NumberDrag>>>; 4],
    _subscriptions: Vec<Subscription>,
}

impl GestureSettingsEditor {
    pub(super) fn open_channels(
        &mut self,
        space: NumericColorSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // New identities retire input callbacks and captures across both
        // reopen and format changes. No formatted text is sent to the session.
        self.trail_space = space;
        let values = channel_text(space, self.trail_picker.hsv.into());
        let inputs =
            values.map(|text| cx.new(|cx| InputState::new(window, cx).default_value(text)));
        let subscriptions = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.subscribe_in(
                    input,
                    window,
                    move |view, source, event: &InputEvent, window, cx| {
                        if !view.channel_current(index, &source, window, cx) {
                            return;
                        }
                        let input = source.read(cx);
                        match event {
                            InputEvent::Change
                                if input.focus_handle(cx).is_focused(window)
                                    && !input.has_active_composition() =>
                            {
                                let text = input.value();
                                view.edit_channel(index, space, text.as_str(), window, cx);
                            }
                            InputEvent::Blur => {
                                if let Some(row) = &view.trail_channels {
                                    row.refresh(view.trail_picker.hsv.into(), window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.trail_channels = Some(Channels {
            space,
            copy: copy::CopyAction::new(cx),
            inputs,
            drags: std::array::from_fn(|_| Rc::default()),
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn channel_current(
        &self,
        index: usize,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        (index != 3 || self.alpha_visible())
            && self
                .trail_channels
                .as_ref()
                .is_some_and(|row| &row.inputs[index] == input)
            && self.trail_picker.focused_popup(window, cx)
            && self.color_popup_current(window, cx)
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
        self.copy.retire();
    }

    pub(super) fn refresh(&self, hsv: Hsva, window: &mut Window, cx: &mut App) {
        for (input, text) in self.inputs.iter().zip(channel_text(self.space, hsv)) {
            if !input.focus_handle(cx).is_focused(window) && input.read(cx).value().as_str() != text
            {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    pub(super) fn blending_row(
        &self,
        side: Pixels,
        additive: bool,
        cx: &mut Context<GestureSettingsEditor>,
    ) -> AnyElement {
        let token = self.inputs[0].clone();
        let group = RadioGroup::horizontal("trail-color-blending")
            .selected_index(Some(usize::from(additive)))
            .child(Radio::new("trail-blend-normal").small().label("Normal"))
            .child(Radio::new("trail-blend-additive").small().label("Additive"))
            .on_change(cx.listener(move |view, selected: &usize, window, cx| {
                if !view.channel_current(0, &token, window, cx)
                    || view.trail_channels.as_ref().is_none_or(|row| {
                        row.inputs
                            .iter()
                            .any(|input| input.read(cx).has_active_composition())
                    })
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
        let token = self.inputs[0].clone();
        let space = self.space;
        let toggle = div()
            .id("trail-color-space")
            .role(Role::Button)
            .aria_label("Switch between gamma bytes and linear color values")
            .cursor_pointer()
            .flex_none()
            .text_sm()
            .child(space.to_string())
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.channel_current(0, &token, window, cx) {
                    view.trail_picker.focus.focus(window, cx);
                    view.open_channels(
                        match space {
                            GammaByte => Linear,
                            Linear => GammaByte,
                        },
                        window,
                        cx,
                    );
                }
                cx.stop_propagation();
            }));
        div()
            .w(side)
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(3.))
            .child(toggle)
            .child(self.copy.button(self.inputs[0].clone(), cx))
            .children((0..if alpha_visible { 4 } else { 3 }).map(|index| self.field(index, cx)))
            .when_some(self.copy.error.clone(), |row, error| {
                row.child(div().w_full().text_xs().child(error))
            })
            .into_any_element()
    }

    fn field(&self, index: usize, cx: &mut Context<GestureSettingsEditor>) -> AnyElement {
        let space = self.space;
        let (scale, speed, max) = match space {
            GammaByte => (1., 0.5, 255.),
            Linear => (1000., 0.003, 1.),
        };
        let input = &self.inputs[index];
        let drag = &self.drags[index];
        let press = drag.clone();
        let motion = drag.clone();
        let release = drag.clone();
        let pressed = input.clone();
        let moving = input.clone();
        let released = input.clone();
        let key_input = input.clone();
        let escape_input = input.clone();
        let owner = cx.weak_entity();
        let press_owner = owner.clone();
        let move_owner = owner.clone();
        let capture = number_drag_area(
            move |event, window, app| {
                if pressed.focus_handle(app).is_focused(window) {
                    return;
                }
                let _ = press_owner.update(app, |view, cx| {
                    if !view.channel_current(index, &pressed, window, cx) {
                        return;
                    }
                    let hsv = Hsva::from(view.trail_picker.hsv);
                    let value = match space {
                        GammaByte => f64::from(hsv.to_srgba_unmultiplied()[index]),
                        Linear => f64::from(hsv.to_rgba_unmultiplied()[index]),
                    };
                    view.trail_picker.focus.focus(window, cx);
                    *press.borrow_mut() = Some(NumberDrag::new(
                        event.position,
                        value * scale,
                        speed * scale,
                        Precision::Whole,
                        0. ..=max * scale,
                    ));
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                if event.pressed_button != Some(MouseButton::Left) || !window.is_window_active() {
                    motion.borrow_mut().take();
                    return;
                }
                let slow = event.modifiers
                    == (Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    });
                let next = motion.borrow_mut().as_mut().and_then(|drag| {
                    drag.update(event.position, inside, slow, window.scale_factor())
                });
                let Some(next) = next else { return };
                let _ = move_owner.update(app, |view, cx| {
                    if view.channel_current(index, &moving, window, cx) {
                        view.edit_channel(index, space, &(next / scale).to_string(), window, cx);
                    }
                });
            },
            move |event, inside, window, app| {
                let Some(drag) = release.borrow_mut().take() else {
                    return;
                };
                let _ = owner.update(app, |view, cx| {
                    if !view.channel_current(index, &released, window, cx) {
                        return;
                    }
                    if drag.is_click(event.position, inside) {
                        released.focus_handle(cx).focus(window, cx);
                        released.update(cx, |input, cx| input.select_all(window, cx));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
        );
        div()
            .flex()
            .items_center()
            .gap(px(1.))
            .text_xs()
            .child(["R", "G", "B", "A"][index])
            .child(
                div()
                    .id(("trail-color-channel", index))
                    .relative()
                    .w(px(45.))
                    // Input dispatches its Escape action before raw key events.
                    // Leave composition cancellation to the input itself.
                    .capture_action(cx.listener(
                        move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                            if escape_input.focus_handle(cx).is_focused(window)
                                && !escape_input.read(cx).has_active_composition()
                                && view.channel_current(index, &escape_input, window, cx)
                            {
                                view.trail_picker.focus.focus(window, cx);
                                view.close_color_popup(cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers != Modifiers::default()
                            || !key_input.focus_handle(cx).is_focused(window)
                            || key_input.read(cx).has_active_composition()
                            || !view.channel_current(index, &key_input, window, cx)
                        {
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "enter" => view.trail_picker.focus.focus(window, cx),
                            "escape" => {
                                view.trail_picker.focus.focus(window, cx);
                                view.close_color_popup(cx);
                            }
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }))
                    .child(Styled::h(
                        Input::new(input)
                            .aria_label(LABELS[index])
                            .small()
                            .px(px(2.))
                            .text_align(gpui::TextAlign::Center),
                        px(24.),
                    ))
                    .child(capture),
            )
            .into_any_element()
    }
}
