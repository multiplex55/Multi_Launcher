//! Transient numeric inputs shared by the two GPUI color popups.
use super::copy::{CopyAction, CopyHost};
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use eframe::egui::style::NumericColorSpace::{self, GammaByte, Linear};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::{
    Sizable as _,
    radio::{Radio, RadioGroup},
};
use std::{cell::RefCell, rc::Rc};

// egui updates all styles on the shared UI context. This preference likewise
// belongs to this GPUI App, across popup openings and native windows.
struct NumericFormat(NumericColorSpace);
impl Global for NumericFormat {}

pub(in crate::gpui_frontend) fn numeric_space(cx: &App) -> NumericColorSpace {
    cx.try_global::<NumericFormat>()
        .map_or(GammaByte, |format| format.0)
}

const LABELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

pub(in crate::gpui_frontend) fn channel_text(space: NumericColorSpace, hsv: Hsva) -> [String; 4] {
    match space {
        GammaByte => hsv.to_srgba_unmultiplied().map(|v| v.to_string()),
        Linear => hsv.to_rgba_unmultiplied().map(|v| format!("{v:.3}")),
    }
}

pub(in crate::gpui_frontend) fn channel_edit(
    space: NumericColorSpace,
    hsv: Hsva,
    index: usize,
    text: &str,
) -> Option<Hsva> {
    let value = parsed_change(space, hsv, index, text)?;
    match space {
        GammaByte => {
            let mut channels = hsv.to_srgba_unmultiplied();
            channels[index] = value as u8;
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
            channels[index] = value;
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

fn parsed_change(space: NumericColorSpace, hsv: Hsva, index: usize, text: &str) -> Option<f32> {
    if index >= 4 || (index == 3 && hsv.a < 0.) {
        return None;
    }
    let value = text.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
    match space {
        GammaByte => {
            let next = value.round().clamp(0., 255.);
            (next != f32::from(hsv.to_srgba_unmultiplied()[index])).then_some(next)
        }
        Linear => {
            let next = value.clamp(0., 1.);
            let current = hsv.to_rgba_unmultiplied()[index];
            // Returning the displayed precision must not quantize an untouched channel.
            (next != current && format!("{current:.3}").parse::<f32>().ok() != Some(next))
                .then_some(next)
        }
    }
}

// A callback is bound to one concrete input in one popup opening. Reopening,
// switching format or rehosting replaces the whole row, including its captures.
fn owns_channel<T: PartialEq>(
    inputs: &[T; 4],
    index: usize,
    source: &T,
    alpha_visible: bool,
) -> bool {
    (index != 3 || alpha_visible) && inputs.get(index) == Some(source)
}

fn format_help(space: NumericColorSpace) -> &'static str {
    match space {
        GammaByte => "Showing color values in 0-255 gamma space",
        Linear => "Showing color values in 0-1 linear space",
    }
}

fn format_key(key: &str, modifiers: Modifiers) -> bool {
    modifiers == Modifiers::default() && matches!(key, "enter" | "space")
}

fn switch_format<T: ChannelHost>(
    view: &mut T,
    token: &Entity<InputState>,
    space: NumericColorSpace,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if !view.channel_current(0, token, window, cx)
        || view.numeric_channels().is_none_or(|row| row.space != space || row.composing(cx))
    {
        return;
    }
    let next = match space {
        GammaByte => Linear,
        Linear => GammaByte,
    };
    // The replacement row has new input identities. Retire any pointer
    // capture from this popup generation before installing it.
    view.color_picker().focus.focus(window, cx);
    view.color_picker_mut().invalidate_controls();
    cx.set_global(NumericFormat(next));
    view.open_channels(next, window, cx);
    if let Some(row) = view.numeric_channels() {
        row.format_focus.focus(window, cx);
    }
}

pub(in crate::gpui_frontend) trait ChannelHost: ColorPopupHost {
    const FORMAT_ID: &'static str;
    const CHANNEL_ID: &'static str;
    const BLEND_IDS: [&'static str; 3];
    fn numeric_channels(&self) -> Option<&NumericChannels>;
    fn open_channels(
        &mut self,
        space: NumericColorSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    fn edit_channel(
        &mut self,
        index: usize,
        space: NumericColorSpace,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    fn refresh_after_pick(
        &mut self,
        had_alpha: bool,
        projected: Hsva,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if had_alpha != self.alpha_visible() {
            // Even RGB edits can change the sign on reprojection. Retire
            // outstanding captures and inputs before changing the row.
            self.color_picker_mut().invalidate_controls();
            self.color_picker().focus.focus(window, cx);
            self.open_channels(numeric_space(cx), window, cx);
        } else if let Some(row) = self.numeric_channels() {
            row.refresh(projected, window, cx);
        }
    }

    fn channel_current(
        &self,
        index: usize,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.numeric_channels()
            .is_some_and(|row| owns_channel(&row.inputs, index, input, self.alpha_visible()))
            && self.color_picker().focused_popup(window, cx)
            && self.color_popup_current(window, cx)
    }
}

pub(in crate::gpui_frontend) struct NumericChannels {
    pub(super) copy: CopyAction,
    pub(super) space: NumericColorSpace,
    pub(in crate::gpui_frontend) inputs: [Entity<InputState>; 4],
    format_focus: FocusHandle,
    drags: [Rc<RefCell<Option<NumberDrag>>>; 4],
    _subscriptions: Vec<Subscription>,
}

impl NumericChannels {
    pub(in crate::gpui_frontend) fn new<T: ChannelHost>(
        space: NumericColorSpace,
        hsv: Hsva,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        // New identities retire input callbacks and captures across both
        // reopen and format changes. No formatted text is sent to the session.
        let values = channel_text(space, hsv);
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
                                if let Some(row) = view.numeric_channels() {
                                    row.refresh(view.color_picker().hsv.into(), window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        Self {
            copy: CopyAction::new(cx),
            space,
            inputs,
            format_focus: cx.focus_handle().tab_stop(true),
            drags: std::array::from_fn(|_| Rc::default()),
            _subscriptions: subscriptions,
        }
    }

    pub(in crate::gpui_frontend) fn retire_copy(&mut self) {
        self.copy.retire();
    }

    pub(in crate::gpui_frontend) fn composing(&self, cx: &App) -> bool {
        self.inputs
            .iter()
            .any(|input| input.read(cx).has_active_composition())
    }

    pub(in crate::gpui_frontend) fn refresh(&self, hsv: Hsva, window: &mut Window, cx: &mut App) {
        for (input, text) in self.inputs.iter().zip(channel_text(self.space, hsv)) {
            if !input.focus_handle(cx).is_focused(window) && input.read(cx).value().as_str() != text
            {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    pub(super) fn blending_row<T: ChannelHost>(
        &self,
        side: Pixels,
        additive: bool,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let token = self.inputs[0].clone();
        let [group_id, normal_id, additive_id] = T::BLEND_IDS;
        let group = RadioGroup::horizontal(group_id)
            .selected_index(Some(usize::from(additive)))
            .child(Radio::new(normal_id).small().label("Normal"))
            .child(Radio::new(additive_id).small().label("Additive"))
            .on_change(cx.listener(move |view, selected: &usize, window, cx| {
                if !view.blending_visible()
                    || !view.channel_current(0, &token, window, cx)
                    || view.numeric_channels().is_none_or(|row| row.composing(cx))
                {
                    return;
                }
                if let Some(value) =
                    projection::change_blending(view.color_picker().hsv.into(), *selected == 1)
                {
                    view.color_picker().focus.focus(window, cx);
                    view.apply_pick(value, window, cx);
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

    pub(super) fn render<T: CopyHost>(
        &self,
        side: Pixels,
        alpha_visible: bool,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let token = self.inputs[0].clone();
        let space = self.space;
        let key_token = token.clone();
        let key_focus = self.format_focus.clone();
        let border = cx.theme().border;
        let ring = cx.theme().ring;
        let toggle = div()
            .id(T::FORMAT_ID)
            .role(Role::Button)
            .aria_label(format!("Color value format {}", space))
            .track_focus(&self.format_focus)
            .tab_stop(true)
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(format_help(space))).into()
            })
            .cursor_pointer()
            .flex_none()
            .border_1()
            .border_color(border)
            .rounded(px(3.))
            .px(px(3.))
            .focus(move |style| style.border_color(ring))
            .text_sm()
            .child(space.to_string())
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !key_focus.is_focused(window)
                    || !format_key(event.keystroke.key.as_str(), event.keystroke.modifiers)
                    || !view.channel_current(0, &key_token, window, cx)
                {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    switch_format(view, &key_token, space, window, cx);
                }
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                switch_format(view, &token, space, window, cx);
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

    fn field<T: ChannelHost>(&self, index: usize, cx: &mut Context<T>) -> AnyElement {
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
                    let hsv = Hsva::from(view.color_picker().hsv);
                    let value = match space {
                        GammaByte => f64::from(hsv.to_srgba_unmultiplied()[index]),
                        Linear => f64::from(hsv.to_rgba_unmultiplied()[index]),
                    };
                    view.color_picker().focus.focus(window, cx);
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
                    .id((T::CHANNEL_ID, index))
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
                                view.color_picker().focus.focus(window, cx);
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
                            "enter" => view.color_picker().focus.focus(window, cx),
                            "escape" => {
                                view.color_picker().focus.focus(window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn popup_channel_rejects_replaced_rows_wrong_slots_and_hidden_alpha() {
        let initial = [1, 2, 3, 4];
        let replacement = [5, 6, 7, 8];
        assert!(owns_channel(&initial, 0, &1, false));
        assert!(!owns_channel(&initial, 1, &1, true));
        assert!(!owns_channel(&replacement, 0, &1, true));
        assert!(!owns_channel(&initial, 3, &4, false));
        assert!(owns_channel(&initial, 3, &4, true));
        assert!(!owns_channel(&initial, 4, &4, true));
    }

    #[::core::prelude::v1::test]
    fn format_keys_and_hover_help_match_the_two_stock_modes() {
        assert!(format_key("enter", Modifiers::default()));
        assert!(format_key("space", Modifiers::default()));
        assert!(!format_key("tab", Modifiers::default()));
        assert!(!format_key("enter", Modifiers { control: true, ..Modifiers::default() }));
        assert_eq!(format_help(GammaByte), "Showing color values in 0-255 gamma space");
        assert_eq!(format_help(Linear), "Showing color values in 0-1 linear space");
    }

    struct FormatHost {
        picker: Picker,
        channels: Option<NumericChannels>,
    }

    impl ColorPopupHost for FormatHost {
        const SWATCH_ID: &'static str = "test-swatch";
        const SWATCH_LABEL: &'static str = "Test swatch";
        fn color_picker(&self) -> &Picker { &self.picker }
        fn color_picker_mut(&mut self) -> &mut Picker { &mut self.picker }
        fn picker_color(&self, _: &App) -> Option<[u8; 4]> { None }
        fn picker_enabled(&self, _: &App) -> bool { true }
        fn color_popup_current(&self, _: &mut Window, _: &mut Context<Self>) -> bool { true }
        fn apply_pick(&mut self, _: Hsva, _: &mut Window, _: &mut Context<Self>) {}
        fn popup_opened(&mut self, _: &mut Window, _: &mut Context<Self>) {}
        fn close_color_popup(&mut self, cx: &mut Context<Self>) {
            self.channels = None;
            self.picker.close(cx);
        }
    }

    impl ChannelHost for FormatHost {
        const FORMAT_ID: &'static str = "test-format";
        const CHANNEL_ID: &'static str = "test-channel";
        const BLEND_IDS: [&'static str; 3] = ["test-group", "test-normal", "test-additive"];
        fn numeric_channels(&self) -> Option<&NumericChannels> { self.channels.as_ref() }
        fn open_channels(&mut self, space: NumericColorSpace, window: &mut Window, cx: &mut Context<Self>) {
            self.channels = Some(NumericChannels::new(space, self.picker.hsv.into(), window, cx));
            cx.notify();
        }
        fn edit_channel(&mut self, _: usize, _: NumericColorSpace, _: &str, _: &mut Window, _: &mut Context<Self>) {}
    }

    impl CopyHost for FormatHost {
        const COPY_ID: &'static str = "test-copy";
        fn numeric_channels_mut(&mut self) -> Option<&mut NumericChannels> { self.channels.as_mut() }
        fn copy_source(&self, _: &FocusHandle, _: &mut Window, _: &mut Context<Self>) -> Option<copy::CopySource> { None }
    }

    impl Render for FormatHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.picker.focus)
                .when_some(self.channels.as_ref(), |row, channels| row.child(channels.render(px(240.), true, cx)))
        }
    }

    #[::core::prelude::v1::test]
    fn popup_format_is_in_tab_order_and_enter_keeps_focus_after_replacement() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let mut view = None;
        let (_, visual) = app.add_window_view(|window, cx| {
            let host = cx.new(|cx| {
                let mut picker = Picker::new(window, cx);
                picker.open = true;
                let mut host = FormatHost { picker, channels: None };
                host.open_channels(Linear, window, cx);
                host
            });
            view = Some(host.clone());
            gpui_kit::base::Root::new(host, window, cx)
        });
        let host = view.unwrap();
        visual.update(|window, cx| {
            window.activate_window();
            let row = host.read(cx).channels.as_ref().unwrap();
            row.inputs[0].focus_handle(cx).focus(window, cx);
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("shift-tab");
        visual.update(|window, cx| {
            let row = host.read(cx).channels.as_ref().unwrap();
            assert!(row.copy.focus_handle().is_focused(window));
            assert!(host.read(cx).picker.open);
        });
        visual.simulate_keystrokes("shift-tab");
        visual.update(|window, cx| {
            let row = host.read(cx).channels.as_ref().unwrap();
            assert!(row.format_focus.is_focused(window));
            assert!(host.read(cx).picker.open);
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let row = host.read(cx).channels.as_ref().unwrap();
            assert_eq!(row.space, GammaByte);
            assert!(row.format_focus.is_focused(window));
            assert!(host.read(cx).picker.open);
        });
        visual.simulate_keystrokes("space");
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let row = host.read(cx).channels.as_ref().unwrap();
            assert_eq!(row.space, Linear);
            assert!(row.format_focus.is_focused(window));
            assert!(host.read(cx).picker.open);
        });
    }
}
