//! Normal and additive controls. Only ecolor's value conversions are shared with
//! the stock picker. GPUI owns all drawing, focus and pointer dispatch.
use super::*;
pub(in crate::gpui_frontend) mod channels;
pub(in crate::gpui_frontend) mod copy;
pub(in crate::gpui_frontend) mod projection;

use channels::{ChannelHost, NumericChannels, channel_edit, numeric_space};
use eframe::egui::ecolor::{Hsva, HsvaGamma};
use eframe::egui::style::NumericColorSpace;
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum Control {
    Plane,
    Hue,
    Alpha,
}

fn edit(hsv: &mut HsvaGamma, control: Control, x: f32, y: f32) {
    let x = x.clamp(0.0, 1.0);
    match control {
        Control::Plane => {
            hsv.s = x;
            hsv.v = 1.0 - y.clamp(0.0, 1.0);
        }
        Control::Hue => hsv.h = x,
        Control::Alpha => hsv.a = x,
    }
}

impl ChannelHost for ColorPickerSettings {
    const FORMAT_ID: &'static str = "settings-popup-color-space";
    const CHANNEL_ID: &'static str = "settings-popup-color-channel";
    const BLEND_IDS: [&'static str; 3] = [
        "settings-color-blending",
        "settings-blend-normal",
        "settings-blend-additive",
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
        if let Some(value) = channel_edit(space, self.picker.hsv.into(), index, text) {
            let next = HsvaGamma::from(value);
            if next != self.picker.hsv {
                self.apply_pick(next.into(), window, cx);
            }
        }
    }
}

impl ColorPickerSettings {
    pub(in crate::gpui_frontend) fn popup_composing(&self, window: &Window, cx: &App) -> bool {
        self.picker.focused_popup(window, cx)
            && self
                .popup_channels
                .as_ref()
                .is_some_and(|row| row.composing(cx))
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
        self.draft.map(|bytes| self.colors.swatch_color(bytes))
    }
    fn picker_enabled(&self, _: &App) -> bool {
        self.input_enabled()
    }
    fn apply_pick(&mut self, value: Hsva, window: &mut Window, cx: &mut Context<Self>) {
        let had_alpha = self.alpha_visible();
        let color = self.colors.select(value);
        self.picker_changed(color, window, cx);
        self.refresh_after_pick(had_alpha, self.picker.hsv.into(), window, cx);
    }

    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bytes) = self.draft {
            self.picker.hsv = self.colors.project(bytes).into();
        }
        self.open_channels(numeric_space(cx), window, cx);
    }

    fn close_color_popup(&mut self, cx: &mut Context<Self>) {
        self.popup_channels = None;
        self.picker.close(cx);
    }

    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.input_enabled()
            && self.picker.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.settings_editor.open
                    && root
                        .settings_editor
                        .section_expanded(settings_editor::MainSection::ColorPicker)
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

    fn color_picker(&self) -> &Picker;
    fn color_picker_mut(&mut self) -> &mut Picker;
    fn picker_color(&self, cx: &App) -> Option<[u8; 4]>;
    fn picker_enabled(&self, cx: &App) -> bool;
    fn color_popup_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool;
    fn apply_pick(&mut self, value: Hsva, window: &mut Window, cx: &mut Context<Self>);

    fn popup_opened(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn close_color_popup(&mut self, cx: &mut Context<Self>);

    fn alpha_visible(&self) -> bool {
        self.color_picker().hsv.a >= 0.
    }

    // Some hosts store straight RGBA and cannot represent additive colors.
    fn blending_visible(&self) -> bool {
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
        let mut next = self.color_picker().hsv;
        edit(
            &mut next,
            control,
            (at.x - bounds.left()) / bounds.size.width,
            (at.y - bounds.top()) / bounds.size.height,
        );
        if next != self.color_picker().hsv {
            self.apply_pick(next.into(), window, cx);
        }
        // Hue on gray and saturation on black also move the indicator.
        cx.notify();
    }

    fn swatch(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement
    where
        Self: copy::CopyHost,
    {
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
                    move |bounds, _, window, _| paint_swatch(bounds, color, window),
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
                .children(
                    self.numeric_channels()
                        .map(|row| row.render(side, self.alpha_visible(), cx)),
                )
                .child(
                    div()
                        .id("color-picker-selected-color")
                        .tooltip(|_, cx| cx.new(|_| gpui_kit::component::tooltip::Tooltip::new("Selected color")).into())
                        .w(side)
                        .h(px(28.))
                        .child(canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                paint_swatch(bounds, color, window);
                                track_drag(window, view.clone(), preview_owner.clone(), generation);
                            },
                        ).size_full()),
                )
                .children(
                    self.numeric_channels()
                        .filter(|_| self.blending_visible())
                        .map(|row| row.blending_row(side, !self.alpha_visible(), cx)),
                )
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
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(label)).into()
            })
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

fn paint_swatch(rect: Bounds<Pixels>, color: [u8; 4], window: &mut Window) {
    let [r, g, b, a] = color;
    if a != 255 {
        checkers(rect, window);
    }
    if a != 0 {
        window.paint_quad(fill(rect, rgba(u32::from_be_bytes(color))));
    }
    if a != 255 {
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
    use super::channels::{channel_edit, channel_text};
    use super::{Control, Hsva, HsvaGamma, edit, projection::PopupColors};
    use eframe::egui::style::NumericColorSpace::{GammaByte, Linear};

    #[test]
    fn screen_popup_projects_stock_opaque_formats_without_mutating_displayed_precision() {
        let seed = [252, 72, 24, 255];
        let hsv = PopupColors::default().project(seed);
        assert_eq!(channel_text(GammaByte, hsv), ["252", "72", "24", "255"]);
        let text = channel_text(Linear, hsv);
        assert_eq!(text, ["0.973", "0.065", "0.009", "1.000"]);
        for (index, value) in text.iter().enumerate() {
            assert_eq!(channel_edit(Linear, hsv, index, value), None);
        }
        for value in ["", "NaN", "-inf", "12x"] {
            assert_eq!(channel_edit(GammaByte, hsv, 0, value), None);
        }
        assert_eq!(channel_edit(GammaByte, hsv, 4, "4"), None);
    }

    #[test]
    fn screen_reopens_historical_arrays_without_feeding_projection_back_as_a_write() {
        let colors = PopupColors::default();
        for (bytes, visible) in [
            ([252, 72, 24, 128], [251, 72, 24, 128]),
            ([64, 18, 6, 129], [63, 18, 6, 129]),
            ([252, 72, 24, 0], [0; 4]),
        ] {
            let projected = colors.project(bytes);
            assert_eq!(projected.to_srgba_unmultiplied(), visible);
            for space in [GammaByte, Linear] {
                for (index, text) in channel_text(space, projected).iter().enumerate() {
                    assert!(channel_edit(space, projected, index, text).is_none());
                }
            }
            assert_eq!(colors.project(bytes), projected);
        }
    }

    #[test]
    fn screen_each_real_alpha_edit_reconstructs_from_the_previous_output() {
        let mut colors = PopupColors::default();
        let seed = [252, 72, 24, 255];
        let one_edit = channel_edit(GammaByte, colors.project(seed), 3, "128").unwrap();
        assert_eq!(colors.select(one_edit).to_array(), [126, 36, 12, 128]);

        // Stock applies each valid intermediate keystroke. The faint first
        // selection projects to black when its bytes are read back.
        let mut bytes = seed;
        for text in ["1", "12", "128"] {
            let next = channel_edit(GammaByte, colors.project(bytes), 3, text).unwrap();
            bytes = colors.select(next).to_array();
        }
        assert_eq!(bytes, [0, 0, 0, 128]);
        assert_eq!(colors.project(bytes).to_srgba_unmultiplied(), bytes);
    }

    #[test]
    fn alpha_slider_preserves_cached_rgb_at_zero_and_clamps() {
        let mut colors = PopupColors::default();
        let mut hsv = HsvaGamma::from(colors.project([40, 80, 120, 255]));
        assert!((hsv.v - 120. / 255.).abs() < 0.001);
        assert!((hsv.s - 0.887).abs() < 0.002);
        edit(&mut hsv, Control::Alpha, -0.1, 0.);
        let clear = colors.select(hsv.into()).to_array();
        assert_eq!(clear, [0; 4]);
        hsv = colors.project(clear).into();
        assert_eq!(Hsva::from(hsv).to_srgba_unmultiplied(), [40, 80, 120, 0]);
        edit(&mut hsv, Control::Alpha, 0.5, 0.);
        assert_eq!(colors.select(hsv.into()).to_array(), [20, 40, 60, 128]);
        edit(&mut hsv, Control::Alpha, 1.1, 0.);
        assert_eq!(colors.select(hsv.into()).to_array(), [40, 80, 120, 255]);
    }

    #[test]
    fn hue_survives_gray_and_black_only_for_matching_cache_keys() {
        let mut colors = PopupColors::default();
        let gray = [100, 100, 100, 255];
        let mut hsv = HsvaGamma::from(colors.project(gray));
        edit(&mut hsv, Control::Hue, 2. / 3., 0.);
        assert_eq!(colors.select(hsv.into()).to_array(), gray);
        hsv = colors.project(gray).into();
        edit(&mut hsv, Control::Plane, 1.5, 1.5);
        let black = colors.select(hsv.into()).to_array();
        assert_eq!(black, [0, 0, 0, 255]);
        hsv = colors.project(black).into();
        assert_eq!(hsv.s, 1.);
        edit(&mut hsv, Control::Plane, 1., -0.5);
        assert_eq!(Hsva::from(hsv).to_srgb(), [0, 0, 255]);
        edit(&mut hsv, Control::Hue, 1.5, 0.);
        assert_eq!(Hsva::from(hsv).to_srgb(), [255, 0, 0]);
        edit(&mut hsv, Control::Plane, -0.5, 0.);
        assert_eq!(Hsva::from(hsv).to_srgb(), [255, 255, 255]);
    }
}
