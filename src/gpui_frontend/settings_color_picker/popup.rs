//! Normal blending controls. Only ecolor's value conversions are shared with
//! the stock picker. GPUI owns all drawing, focus and pointer dispatch.
use super::*;
pub(in crate::gpui_frontend) mod channels;
pub(in crate::gpui_frontend) mod copy;

use channels::{ChannelHost, NumericChannels, numeric_space, parsed_change};
use eframe::egui::style::NumericColorSpace;
use eframe::egui::ecolor::{Hsva, HsvaGamma};
use gpui::{AnchoredPositionMode, fill, linear_color_stop, linear_gradient, quad};
use gpui_kit::component::ActiveTheme as _;

pub(in crate::gpui_frontend) struct Picker {
    pub(in crate::gpui_frontend) focus: FocusHandle,
    pub(in crate::gpui_frontend) hsv: HsvaGamma,
    host: WindowId,
    _blur: Subscription,
    _activation: Subscription,
    open: bool,
    generation: u64,
    drag: Option<(Control, Bounds<Pixels>)>,
}

impl Picker {
    pub(in crate::gpui_frontend) fn new<T: ColorPopupHost>(
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let focus = cx.focus_handle();
        let owner = focus.clone();
        let blur = cx.on_focus_out(&focus, window, move |view, _, _, cx| {
            if view.color_picker().focus == owner {
                view.close_color_popup(cx);
            }
        });
        let owner = focus.clone();
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() && view.color_picker().focus == owner {
                view.close_color_popup(cx);
            }
        });
        Self {
            focus,
            host: window.window_handle().window_id(),
            hsv: Hsva::from_srgb([255, 0, 0]).into(),
            _blur: blur,
            _activation: activation,
            open: false,
            generation: 0,
            drag: None,
        }
    }

    pub(in crate::gpui_frontend) fn invalidate_controls(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.drag = None;
    }

    pub(in crate::gpui_frontend) fn close<T: 'static>(&mut self, cx: &mut Context<T>) {
        if self.open {
            self.open = false;
            self.invalidate_controls();
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend) fn focused_popup(&self, window: &Window, cx: &App) -> bool {
        self.open
            && self.host == window.window_handle().window_id()
            && self.focus.contains_focused(window, cx)
    }

    pub(in crate::gpui_frontend) fn sync(&mut self, color: [u8; 4]) {
        self.hsv = from_channels(self.hsv, color);
    }
}

fn from_channels(previous: HsvaGamma, [r, g, b, a]: [u8; 4]) -> HsvaGamma {
    // Screen Settings stores straight bytes, including RGB at zero alpha.
    let mut next = HsvaGamma::from(Hsva::from_srgb([r, g, b]));
    next.a = f32::from(a) / 255.;
    // Neither gray nor black carries hue, and black loses saturation as well.
    if next.s == 0.0 {
        next.h = previous.h;
    }
    if next.v == 0.0 {
        next.s = previous.s;
    }
    next
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum Control {
    Plane,
    Hue,
    Alpha,
}

fn edit(hsv: &mut HsvaGamma, mut color: [u8; 4], control: Control, x: f32, y: f32) -> [u8; 4] {
    let x = x.clamp(0.0, 1.0);
    match control {
        Control::Plane => {
            hsv.s = x;
            hsv.v = 1.0 - y.clamp(0.0, 1.0);
        }
        Control::Hue => hsv.h = x,
        Control::Alpha => {
            // Preserve unmultiplied bytes, including when alpha passes through zero.
            hsv.a = x;
            color[3] = (255.0 * x).round() as u8;
            return color;
        }
    }
    color[..3].copy_from_slice(&Hsva::from(*hsv).to_srgb());
    color
}

fn screen_channel_edit(
    mut color: [u8; 4],
    hsv: Hsva,
    space: NumericColorSpace,
    index: usize,
    text: &str,
) -> Option<[u8; 4]> {
    use eframe::egui::ecolor::{gamma_u8_from_linear_f32, linear_u8_from_linear_f32};
    let value = parsed_change(space, hsv, index, text)?;
    let byte = match space {
        NumericColorSpace::GammaByte => value as u8,
        NumericColorSpace::Linear if index == 3 => linear_u8_from_linear_f32(value),
        NumericColorSpace::Linear => gamma_u8_from_linear_f32(value),
    };
    if color[index] == byte {
        return None;
    }
    color[index] = byte;
    Some(color)
}

impl ChannelHost for ColorPickerSettings {
    const FORMAT_ID: &'static str = "settings-popup-color-space";
    const CHANNEL_ID: &'static str = "settings-popup-color-channel";

    fn numeric_channels(&self) -> Option<&NumericChannels> {
        self.popup_channels.as_ref()
    }

    fn open_channels(&mut self, space: NumericColorSpace, window: &mut Window, cx: &mut Context<Self>) {
        self.popup_channels = Some(NumericChannels::new(space, self.picker.hsv.into(), window, cx));
        cx.notify();
    }

    fn edit_channel(&mut self, index: usize, space: NumericColorSpace, text: &str,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft else { return; };
        if let Some(color) = screen_channel_edit(draft, self.picker.hsv.into(), space, index, text) {
            self.picker.sync(color);
            self.apply_pick(color, window, cx);
        }
    }
}

impl ColorPickerSettings {
    pub(in crate::gpui_frontend) fn popup_composing(&self, window: &Window, cx: &App) -> bool {
        self.picker.focused_popup(window, cx)
            && self.popup_channels.as_ref().is_some_and(|row| row.composing(cx))
    }

    pub(in crate::gpui_frontend) fn dismiss_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.picker.open
            || !self.input_enabled()
            || self.picker.host != window.window_handle().window_id()
            || !self.picker.focused_popup(window, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        self.picker.focus.focus(window, cx);
        self.close_color_popup(cx);
        true
    }
}

impl ColorPopupHost for ColorPickerSettings {
    const SWATCH_ID: &'static str = "color-picker-settings-swatch";
    const SWATCH_LABEL: &'static str = "Color Picker default sRGBA";

    fn color_picker(&self) -> &Picker {
        &self.picker
    }
    fn color_picker_mut(&mut self) -> &mut Picker {
        &mut self.picker
    }
    fn picker_color(&self, _: &App) -> Option<[u8; 4]> {
        self.draft
    }
    fn picker_enabled(&self, _: &App) -> bool {
        self.input_enabled()
    }
    fn apply_pick(&mut self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        self.retire_popup_copy();
        self.picker_changed(color, window, cx);
        if let Some(row) = &self.popup_channels {
            row.refresh(self.picker.hsv.into(), window, cx);
        }
    }

    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_channels(numeric_space(cx), window, cx);
    }

    fn close_color_popup(&mut self, cx: &mut Context<Self>) {
        self.popup_channels = None;
        self.picker.close(cx);
    }

    fn channel_row(&self, side: Pixels, _: [u8; 4], cx: &mut Context<Self>) -> AnyElement {
        self.popup_channels.as_ref().map_or_else(
            || div().into_any_element(),
            |row| row.render(side, true, cx),
        )
    }

    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.input_enabled()
            && self.picker.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.settings_editor.open
                    && root.settings_editor.section_expanded(settings_editor::MainSection::ColorPicker)
                    && !root.settings_editor.attached_collapsed()
                    && !root.settings_host.transition_pending()
                    && !root.settings_host.recovery_pending()
                    && !root.restart_admission.is_fenced()
                    && root.settings_interaction_current(window, cx)
                    && root
                        .settings_color_picker
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
            })
    }
}

// The host owns the draft, persistence and interaction authority. A popup
// and its drag capture belong to one mounted focus handle and opening.
pub(in crate::gpui_frontend) trait ColorPopupHost:
    Sized + 'static
{
    const SWATCH_ID: &'static str;
    const SWATCH_LABEL: &'static str;
    const SHOW_RGB_AT_ZERO_ALPHA: bool = false;

    fn color_picker(&self) -> &Picker;
    fn color_picker_mut(&mut self) -> &mut Picker;
    fn picker_color(&self, cx: &App) -> Option<[u8; 4]>;
    fn picker_enabled(&self, cx: &App) -> bool;
    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool;
    fn apply_pick(&mut self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>);

    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn close_color_popup(&mut self, cx: &mut Context<Self>);
    fn channel_row(&self, side: Pixels, color: [u8; 4], cx: &mut Context<Self>) -> AnyElement;

    fn blending_row(&self, _: Pixels, _: &mut Context<Self>) -> AnyElement {
        Label::new("Normal").into_any_element()
    }

    fn alpha_visible(&self) -> bool {
        true
    }

    fn pick(
        &mut self,
        control: Control,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (control == Control::Alpha && !self.alpha_visible())
            || !self.color_picker().focused_popup(window, cx)
            || !self.color_popup_current(window, cx)
        {
            return;
        }
        let Some(color) = self.picker_color(cx) else {
            return;
        };
        let previous_hsv = self.color_picker().hsv;
        let next = edit(
            &mut self.color_picker_mut().hsv,
            color,
            control,
            (at.x - bounds.left()) / bounds.size.width,
            (at.y - bounds.top()) / bounds.size.height,
        );
        if next != color || previous_hsv != self.color_picker().hsv {
            self.apply_pick(next, window, cx);
        }
        // Hue on gray and saturation on black also move the indicator.
        cx.notify();
    }

    fn swatch(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let color = self.picker_color(cx).unwrap_or(DEFAULT_COLOR);
        let enabled = self.picker_enabled(cx);
        let open = enabled && self.color_picker().open;
        let focus = self.color_picker().focus.clone();
        let generation = self.color_picker().generation;
        let border = if focus.is_focused(window) {
            cx.theme().primary
        } else {
            cx.theme().border
        };
        let trigger = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let measured = trigger.clone();
        let mut swatch = div()
            .id(Self::SWATCH_ID)
            .relative()
            .role(Role::Button)
            .aria_label(Self::SWATCH_LABEL)
            .w(px(42.))
            .h(px(28.))
            .border_1()
            .rounded(px(3.))
            .border_color(border)
            .child(
                canvas(
                    move |rect, _, _| measured.set(rect.dilate(px(1.))),
                    move |bounds, _, window, _| {
                        paint_swatch(bounds, color, Self::SHOW_RGB_AT_ZERO_ALPHA, window)
                    },
                )
                .size_full(),
            );
        if enabled {
            swatch = swatch
                .track_focus(&focus)
                .tab_stop(true)
                .cursor_pointer()
                // GPUI routes pointer, Enter/Space and AccessKit Click here.
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.color_picker().focus != focus
                        || view.color_picker().generation != generation
                        || !view.color_popup_current(window, cx)
                    {
                        return;
                    }
                    let picker = view.color_picker_mut();
                    picker.focus.focus(window, cx);
                    if picker.open {
                        view.close_color_popup(cx);
                    } else {
                        picker.open = true;
                        picker.generation = picker.generation.wrapping_add(1);
                        view.popup_opened(window, cx);
                    }
                    cx.notify();
                    window.prevent_default();
                    cx.stop_propagation();
                }));
        }
        if open {
            let side = (window.viewport_size().width - px(30.))
                .min(window.viewport_size().height - px(183.))
                .clamp(px(95.), px(275.));
            let owner = self.color_picker().focus.clone();
            let preview_owner = owner.clone();
            let view = cx.weak_entity();
            let panel = div()
                .id("color-picker-normal-popup")
                .occlude()
                .cursor_default()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(6.))
                .rounded(px(5.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .on_mouse_down_out(
                    cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        if view.color_picker().focus == owner
                            && view.color_picker().generation == generation
                            && !trigger.get().contains(&event.position)
                        {
                            if owner.contains_focused(window, cx)
                                && !owner.is_focused(window)
                                && view.color_popup_current(window, cx)
                            {
                                owner.focus(window, cx);
                            }
                            view.close_color_popup(cx);
                        }
                    }),
                )
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(self.channel_row(side, color, cx))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            paint_swatch(bounds, color, Self::SHOW_RGB_AT_ZERO_ALPHA, window);
                            track_drag(window, view.clone(), preview_owner.clone(), generation);
                        },
                    )
                    .w(side)
                    .h(px(28.)),
                )
                .child(self.blending_row(side, cx))
                .child(self.control(Control::Plane, side, color, cx))
                .child(self.control(Control::Hue, side, color, cx))
                .when(self.alpha_visible(), |panel| {
                    panel.child(self.control(Control::Alpha, side, color, cx))
                });
            swatch = swatch.child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .attach(
                            Bounds::new(Point::default(), size(px(42.), px(28.))),
                            Anchor::BottomLeft,
                        )
                        .snap_to_window_with_margin(px(6.))
                        .child(panel),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY),
            );
        }
        swatch.into_any_element()
    }

    fn control(
        &self,
        control: Control,
        side: Pixels,
        color: [u8; 4],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hsv = self.color_picker().hsv;
        let owner = self.color_picker().focus.clone();
        let generation = self.color_picker().generation;
        let measured = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let bounds = measured.clone();
        let surface = canvas(
            move |rect, _, _| measured.set(rect),
            move |rect, _, window, _| {
                paint_control(control, rect, hsv, color, window);
            },
        )
        .size_full();
        let label = match control {
            Control::Plane => "Saturation and value",
            Control::Hue => "Hue",
            Control::Alpha => "Alpha",
        };
        div()
            .id(label)
            .aria_label(label)
            .w(side)
            .h(if control == Control::Plane {
                side
            } else {
                px(28.)
            })
            .cursor(CursorStyle::Crosshair)
            .child(surface)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if view.color_picker().open
                        && (control != Control::Alpha || view.alpha_visible())
                        && view.color_picker().focus == owner
                        && view.color_picker().generation == generation
                        && view.color_picker().focus.contains_focused(window, cx)
                        && view.color_popup_current(window, cx)
                    {
                        view.color_picker().focus.focus(window, cx);
                        view.color_picker_mut().drag = Some((control, bounds.get()));
                        view.pick(control, bounds.get(), event.position, window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }
}

// Install capture for every visible popup frame, including the one before
// mouse-down. A fast press/release can finish before the next repaint.
fn track_drag<T: ColorPopupHost>(
    window: &mut Window,
    view: WeakEntity<T>,
    owner: FocusHandle,
    generation: u64,
) {
    let moving = view.clone();
    let focus = owner.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let _ = moving.update(cx, |view, cx| {
                if view.color_picker().focus != focus
                    || view.color_picker().generation != generation
                {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    view.color_picker_mut().drag = None;
                } else if let Some((control, rect)) = view.color_picker().drag {
                    view.pick(control, rect, event.position, window, cx);
                }
            });
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            let _ = view.update(cx, |view, cx| {
                if view.color_picker().focus == owner
                    && view.color_picker().generation == generation
                    && let Some((control, rect)) = view.color_picker_mut().drag.take()
                {
                    view.pick(control, rect, event.position, window, cx);
                }
            });
        }
    });
}

fn checkers(rect: Bounds<Pixels>, window: &mut Window) {
    window.paint_quad(fill(rect, rgb(0x202020)));
    let half = rect.size.height / 2.;
    let columns = (rect.size.width / half).round().max(1.) as usize;
    let width = rect.size.width / columns as f32;
    for i in 0..columns {
        let at = point(
            rect.left() + width * i as f32,
            rect.top() + half * (i % 2) as f32,
        );
        window.paint_quad(fill(Bounds::new(at, size(width, half)), rgb(0x808080)));
    }
}

fn paint_swatch(
    rect: Bounds<Pixels>,
    color: [u8; 4],
    show_rgb_at_zero_alpha: bool,
    window: &mut Window,
) {
    let [r, g, b, a] = color;
    if a != 255 {
        checkers(rect, window);
    }
    if a != 0 {
        window.paint_quad(fill(rect, rgba(u32::from_be_bytes(color))));
    }
    if a != 255 && (a != 0 || show_rgb_at_zero_alpha) {
        let right = Bounds::new(
            point(rect.center().x, rect.top()),
            size(rect.size.width / 2., rect.size.height),
        );
        window.paint_quad(fill(right, rgba(u32::from_be_bytes([r, g, b, 255]))));
    }
}

fn sample(h: f32, s: f32, v: f32) -> Hsla {
    let [r, g, b] = Hsva::from(HsvaGamma { h, s, v, a: 1. }).to_srgb();
    rgba(u32::from_be_bytes([r, g, b, 255])).into()
}

fn paint_control(
    control: Control,
    rect: Bounds<Pixels>,
    hsv: HsvaGamma,
    [r, g, b, a]: [u8; 4],
    window: &mut Window,
) {
    let gradient = |angle, start: Hsla, end: Hsla| {
        linear_gradient(
            angle,
            linear_color_stop(start, 0.),
            linear_color_stop(end, 1.),
        )
    };
    if control == Control::Plane {
        // Sample in stock linear RGB with a gamma-corrected brightness axis.
        // Each column is a bounded pair of gradients, independent of DPI.
        let count = f32::from(rect.size.width).ceil() as usize;
        for i in 0..count {
            let s = i as f32 / count as f32;
            let width = rect.size.width / count as f32;
            let x = rect.left() + width * i as f32;
            let mid = sample(hsv.h, s, 0.25);
            let band = rect.size.height * 0.75;
            window.paint_quad(fill(
                Bounds::new(point(x, rect.top()), size(width, band)),
                gradient(180., sample(hsv.h, s, 1.), mid),
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(x, rect.top() + band),
                    size(width, rect.size.height - band),
                ),
                gradient(180., mid, rgb(0).into()),
            ));
        }
        let center = point(
            rect.left() + rect.size.width * hsv.s,
            rect.top() + rect.size.height * (1. - hsv.v),
        );
        let marker = Bounds::new(center - point(px(6.), px(6.)), size(px(12.), px(12.)));
        window.paint_quad(quad(
            marker,
            px(6.),
            sample(hsv.h, hsv.s, hsv.v),
            px(1.5),
            if hsv.v > 0.65 && hsv.s < 0.6 {
                rgb(0)
            } else {
                rgb(0xffffff)
            },
            gpui::BorderStyle::Solid,
        ));
        return;
    }

    let position = if control == Control::Hue {
        let width = rect.size.width / 36.;
        for i in 0..36 {
            let start = point(rect.left() + width * i as f32, rect.top());
            window.paint_quad(fill(
                Bounds::new(start, size(width, rect.size.height)),
                gradient(
                    90.,
                    sample(i as f32 / 36., 1., 1.),
                    sample((i + 1) as f32 / 36., 1., 1.),
                ),
            ));
        }
        hsv.h
    } else {
        checkers(rect, window);
        let color = |a| rgba(u32::from_be_bytes([r, g, b, a])).into();
        window.paint_quad(fill(rect, gradient(90., color(0), color(255))));
        a as f32 / 255.
    };
    let x = rect.left() + rect.size.width * position;
    for (radius, color) in [(7., rgb(0xffffff)), (5., rgb(0))] {
        let mut triangle = gpui::PathBuilder::fill();
        triangle.move_to(point(x, rect.bottom() - px(2. * radius)));
        triangle.line_to(point(x + px(radius), rect.bottom()));
        triangle.line_to(point(x - px(radius), rect.bottom()));
        triangle.close();
        if let Ok(path) = triangle.build() {
            window.paint_path(path, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, Hsva, HsvaGamma, edit, from_channels, screen_channel_edit};
    use super::channels::channel_text;
    use eframe::egui::style::NumericColorSpace::{GammaByte, Linear};

    #[test]
    fn screen_popup_projects_stock_opaque_formats_without_mutating_displayed_precision() {
        let seed = [252, 72, 24, 255];
        let hsv = Hsva::from(from_channels(HsvaGamma::default(), seed));
        assert_eq!(channel_text(GammaByte, hsv), ["252", "72", "24", "255"]);
        let text = channel_text(Linear, hsv);
        assert_eq!(text, ["0.973", "0.065", "0.009", "1.000"]);
        for (index, value) in text.iter().enumerate() {
            assert_eq!(screen_channel_edit(seed, hsv, Linear, index, value), None);
        }
        for value in ["", "NaN", "-inf", "12x"] {
            assert_eq!(screen_channel_edit(seed, hsv, GammaByte, 0, value), None);
        }
        assert_eq!(screen_channel_edit(seed, hsv, GammaByte, 4, "4"), None);
    }

    #[test]
    fn screen_popup_edits_only_the_selected_straight_channel_even_at_zero_alpha() {
        let seed = [252, 72, 24, 128];
        let hsv = Hsva::from(from_channels(HsvaGamma::default(), seed));
        assert_eq!(channel_text(GammaByte, hsv), ["252", "72", "24", "128"]);
        assert_eq!(screen_channel_edit(seed, hsv, GammaByte, 1, "300"), Some([252, 255, 24, 128]));
        assert_eq!(screen_channel_edit(seed, hsv, Linear, 2, "0.5"), Some([252, 72, 188, 128]));
        let clear = screen_channel_edit(seed, hsv, Linear, 3, "-1").unwrap();
        assert_eq!(clear, [252, 72, 24, 0]);
        let transparent = Hsva::from(from_channels(hsv.into(), clear));
        assert_eq!(channel_text(GammaByte, transparent), ["252", "72", "24", "0"]);
        assert_eq!(screen_channel_edit(clear, transparent, Linear, 3, "0.5"), Some(seed));
    }

    #[test]
    fn translucent_srgba_round_trips_without_channel_premultiplication() {
        let color = [40, 80, 120, 128];
        let mut hsv = from_channels(HsvaGamma::default(), color);
        assert_eq!(Hsva::from(hsv).to_srgb(), [40, 80, 120]);
        assert!((hsv.v - 120. / 255.).abs() < 0.001);
        assert!((hsv.s - 0.887).abs() < 0.002);
        let clear = edit(&mut hsv, color, Control::Alpha, -0.1, 0.);
        assert_eq!(clear, [40, 80, 120, 0]);
        assert_eq!(edit(&mut hsv, clear, Control::Alpha, 0.5, 0.), color);
        assert_eq!(
            edit(&mut hsv, color, Control::Alpha, 1.1, 0.),
            [40, 80, 120, 255]
        );
    }

    #[test]
    fn hue_survives_gray_black_and_channel_sync() {
        let gray = [100, 100, 100, 87];
        let mut hsv = from_channels(HsvaGamma::default(), gray);
        assert_eq!(edit(&mut hsv, gray, Control::Hue, 2. / 3., 0.), gray);
        hsv = from_channels(hsv, gray);
        let black = edit(&mut hsv, gray, Control::Plane, 1.5, 1.5);
        assert_eq!(black, [0, 0, 0, 87]);
        hsv = from_channels(hsv, black);
        assert_eq!(hsv.s, 1.);
        assert_eq!(
            edit(&mut hsv, black, Control::Plane, 1., -0.5),
            [0, 0, 255, 87]
        );
        assert_eq!(
            edit(&mut hsv, black, Control::Hue, 1.5, 0.),
            [255, 0, 0, 87]
        );
        assert_eq!(
            edit(&mut hsv, black, Control::Plane, -0.5, 0.),
            [255, 255, 255, 87]
        );
    }
}
