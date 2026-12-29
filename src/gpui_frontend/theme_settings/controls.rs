use super::*;
use appearance::to_hsla;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};

pub(super) struct EditorSlider {
    host: WindowId,
    state: Entity<SliderState>,
    _subscription: Subscription,
}

impl ThemeSettingsEditor {
    pub(super) fn sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let mut scheme = effective_color_scheme(draft, appearance::current_system(cx));
        let color = field_color(draft, &mut scheme, self.field);
        let values = [
            (draft.preferences.normalized().typography_scale * 100.).round(),
            color.r as f32,
            color.g as f32,
            color.b as f32,
            color.a as f32,
        ];
        let host = window.window_handle().window_id();
        if self.sliders.first().is_some_and(|s| s.host != host) {
            self.sliders.clear();
        }
        for (index, value) in values.into_iter().enumerate() {
            if let Some(slider) = self.sliders.get(index) {
                if !matches!(slider.state.read(cx).value(),SliderValue::Single(current) if current==value)
                {
                    slider
                        .state
                        .update(cx, |s, cx| s.set_value(value, window, cx));
                }
                continue;
            }
            let (min, max, step) = if index == 0 {
                (
                    ThemePreferences::MIN_TYPOGRAPHY_SCALE * 100.,
                    ThemePreferences::MAX_TYPOGRAPHY_SCALE * 100.,
                    5.,
                )
            } else {
                (0., 255., 1.)
            };
            let state = cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(step)
                    .default_value(value)
            });
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |view, source, event: &SliderEvent, window, cx| {
                    let SliderEvent::Change(SliderValue::Single(value)) = event else {
                        return;
                    };
                    if view.sliders.get(index).is_none_or(|s| {
                        s.state != *source || s.host != window.window_handle().window_id()
                    }) || view.busy
                        || !view.can_focus()
                        || window.has_active_prompt()
                        || !view.current(window, cx)
                        || !(min..=max).contains(value)
                    {
                        return;
                    }
                    let system = appearance::current_system(cx);
                    let field = view.field;
                    view.revision = view.revision.wrapping_add(1);
                    if index == 0 {
                        view.edit(window, cx, |draft| set_scale(draft, *value / 100., system));
                    } else if view.editing_color {
                        view.edit(window, cx, |draft| {
                            let mut scheme = effective_color_scheme(draft, system);
                            let mut color = field_color(draft, &mut scheme, field);
                            let channel = value.round() as u8;
                            match index {
                                1 => color.r = channel,
                                2 => color.g = channel,
                                3 => color.b = channel,
                                _ => color.a = channel,
                            }
                            set_color(draft, scheme, field, color);
                        });
                        view.choose_field(field, window, cx);
                    }
                },
            );
            self.sliders.push(EditorSlider {
                host,
                state,
                _subscription: subscription,
            });
        }
    }
    pub(super) fn slider(
        &self,
        index: usize,
        label: &'static str,
        enabled: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let state = &self.sliders[index].state;
        let palette = appearance::current(cx).palette;
        let focus = index == 0 && self.search.target == Some(SearchTarget::TextSize);
        let outline = to_hsla(if focus && self.search.handle.is_focused(window) {
            palette.focus
        } else {
            palette.primary_text
        });
        let progress = gpui::relative(state.read(cx).percentage().end);
        Slider::new(state)
            .when(focus, |s| s.track_focus(&self.search.handle))
            .accessibility_label(label)
            .disabled(!enabled)
            .flex_1()
            .min_w(px(90.))
            .h(px(24.))
            .flex()
            .items_center()
            .child(
                SliderTrack::new(state)
                    .disabled(!enabled)
                    .w_full()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(
                        SliderIndicator::new(state)
                            .relative()
                            .w_full()
                            .h(px(6.))
                            .bg(to_hsla(palette.control_border))
                            .rounded(px(3.))
                            .child(
                                SliderThumb::new(state)
                                    .disabled(!enabled)
                                    .absolute()
                                    .left(progress)
                                    .top(px(-6.))
                                    .ml(px(-7.))
                                    .w(px(14.))
                                    .h(px(18.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(outline)
                                    .bg(to_hsla(palette.control_fill)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

pub(super) fn swatch(fill: ThemeColor, stroke: ThemeColor) -> gpui::Div {
    div()
        .w(px(26.))
        .h(px(16.))
        .rounded(px(3.))
        .border_1()
        .border_color(to_hsla(stroke))
        .bg(to_hsla(fill))
}

pub(super) fn preview_panel(draft: &ThemeSettings, cx: &App) -> AnyElement {
    let p =
        multi_launcher::gui::theme::resolve_theme(draft, appearance::current_system(cx)).palette;
    div()
        .flex()
        .flex_col()
        .p_2()
        .gap_2()
        .bg(to_hsla(p.window_surface))
        .border_1()
        .border_color(to_hsla(p.control_border))
        .child(
            div()
                .text_color(to_hsla(p.primary_text))
                .child("Window text"),
        )
        .child(
            div()
                .id("theme-link")
                .cursor_pointer()
                .text_color(to_hsla(p.hyperlink))
                .child("Link sample")
                .on_click(|_, _, cx| cx.open_url("https://example.com")),
        )
        .child(
            div().flex().flex_wrap().gap_2().children(
                [
                    ("Inactive", p.control_fill, p.control_border),
                    ("Hovered", p.control_hover_fill, p.control_hover_border),
                    ("Active", p.control_active_fill, p.control_active_border),
                    ("Selection", p.selection_fill, p.selection_border),
                    ("Accent", p.accent, p.focus),
                    ("Success", p.success, p.success),
                    ("Warning", p.warning, p.warning),
                    ("Error", p.error, p.error),
                ]
                .into_iter()
                .map(|(name, fill, border)| {
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .text_color(to_hsla(p.primary_text))
                        .child(swatch(fill, border))
                        .child(name)
                }),
            ),
        )
        .into_any_element()
}
