use super::super::{
    action_numeric::{ActionField, VisualRole},
    condition::VisualScalar,
};
use super::*;
use crate::gpui_frontend::note_editor::number_drag::number_drag_area;
use gpui_kit::base::{LogicalStyledExt, Slider, SliderIndicator};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use std::cell::Cell;

// The numeric input remains the draft owner, including partially typed text.
struct Binding {
    state: Entity<SliderState>,
    focus: gpui::FocusHandle,
    pressed: Rc<Cell<bool>>,
    _activation: Subscription,
    _change: Subscription,
}

// GPUI's drag source can be retired when an input loses focus during a
// press. Keep ownership on the same numeric pointer layer as the text field,
// and let SliderState map the absolute position (including RTL and bounds).
fn pointer(binding: &Binding) -> impl IntoElement + use<> {
    let state = binding.state.clone();
    let motion = state.clone();
    let release = state.clone();
    let pressed = binding.pressed.clone();
    let moving = pressed.clone();
    let ending = pressed.clone();
    let focus = binding.focus.clone();
    let focused = focus.clone();
    let released_focus = focus.clone();
    number_drag_area(
        move |event, window, app| {
            pressed.set(true);
            focus.focus(window, app);
            state.update(app, |state, cx| {
                state.update_value_by_position(
                    gpui::Axis::Horizontal,
                    event.position,
                    false,
                    window,
                    cx,
                )
            });
            window.prevent_default();
            app.stop_propagation();
        },
        move |event, _, window, app| {
            if !moving.get() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) || !focused.is_focused(window) {
                moving.set(false);
                return;
            }
            motion.update(app, |state, cx| {
                state.update_value_by_position(
                    gpui::Axis::Horizontal,
                    event.position,
                    false,
                    window,
                    cx,
                )
            });
        },
        move |event, _, window, app| {
            if !ending.replace(false) || !released_focus.is_focused(window) {
                return;
            }
            release.update(app, |state, cx| {
                state.update_value_by_position(
                    gpui::Axis::Horizontal,
                    event.position,
                    false,
                    window,
                    cx,
                );
                state.handle_release(cx);
            });
            window.prevent_default();
            app.stop_propagation();
        },
    )
}

#[derive(IntoElement)]
struct Tolerance {
    control: Control,
    disabled: bool,
}

fn image_tolerance(field: Field) -> bool {
    matches!(
        field,
        Field::Action(ActionField::Visual(13, VisualRole::Tolerance))
            | Field::Condition(_, ConditionScalar::Visual(VisualScalar::ImageTolerance))
    )
}

fn slider_edit(text: &str, event: &SliderEvent) -> Option<u8> {
    // A release repeats the last change and must not overwrite a new draft.
    let SliderEvent::Change(SliderValue::Single(value)) = event else {
        return None;
    };
    let previous = text.trim().parse::<u8>().ok()?;
    if !(0.0..=255.0).contains(value) {
        return None;
    }
    let next = value.round() as u8;
    (next != previous).then_some(next)
}

pub(super) fn slider(control: &Control, disabled: bool) -> Option<AnyElement> {
    image_tolerance(control.field).then(|| {
        Tolerance {
            control: control.clone(),
            disabled,
        }
        .into_any_element()
    })
}

impl RenderOnce for Tolerance {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let control = self.control;
        let value = control.input.read(app).value().trim().parse::<u8>().ok();
        let key = format!(
            "mk-tolerance-{:?}-{:p}",
            control.input.entity_id(),
            Rc::as_ptr(&control.action_epoch)
        );
        let binding = window.use_keyed_state(key, app, |window, cx| {
            let state = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(255.)
                    .step(1.)
                    .default_value(f32::from(value.unwrap_or_default()))
            });
            let change = cx.subscribe_in(&state, window, move |_, _, event, window, cx| {
                let Some(next) = slider_edit(control.input.read(cx).value().as_str(), event) else {
                    return;
                };
                let _ = control.owner.update(cx, |pane, cx| {
                    if !control.current(pane, window, cx) {
                        return;
                    }
                    control.input.update(cx, |input, cx| {
                        input.set_value(next.to_string(), window, cx)
                    });
                    cx.notify();
                });
            });
            let pressed = Rc::new(Cell::new(false));
            let active = pressed.clone();
            let activation = cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    active.set(false);
                }
            });
            Binding {
                state,
                pressed,
                _activation: activation,
                focus: cx.focus_handle(),
                _change: change,
            }
        });
        let state = binding.read(app).state.clone();
        if let Some(value) = value {
            let next = f32::from(value);
            if state.read(app).value() != SliderValue::Single(next) {
                state.update(app, |slider, cx| slider.set_value(next, window, cx));
            }
        }
        let disabled = self.disabled || value.is_none();
        let focus = binding.read(app).focus.clone().tab_stop(!disabled);
        let progress = gpui::relative(state.read(app).percentage().end);
        let palette = appearance::current(app).palette;
        let track = appearance::to_hsla(palette.control_border);
        let thumb = appearance::to_hsla(palette.focus);
        if disabled {
            binding.read(app).pressed.set(false);
        }
        Slider::new(&state)
            .track_focus(&focus)
            .accessibility_label("Image tolerance")
            .disabled(disabled)
            .flex()
            .flex_1()
            .mx(px(8.))
            .h(px(24.))
            .items_center()
            .when(disabled, |slider| slider.opacity(0.5))
            .child(
                div()
                    .relative()
                    .flex()
                    .size_full()
                    .items_center()
                    .child(
                        SliderIndicator::new(&state)
                            .relative()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(track)
                            .child(
                                div()
                                    .absolute()
                                    .inset_s(px(0.), app)
                                    .h_full()
                                    .w(progress)
                                    .rounded_full()
                                    .bg(thumb),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_s(progress, app)
                                    .top(px(-5.))
                                    .ms(px(-8.), app)
                                    .size(px(16.))
                                    .rounded_full()
                                    .bg(thumb)
                                    .when(focus.is_focused(window), |handle| {
                                        handle.border_2().border_color(appearance::to_hsla(
                                            palette.window_surface,
                                        ))
                                    }),
                            ),
                    )
                    .when(!disabled, |track| track.child(pointer(binding.read(app)))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn slider_release_and_invalid_text_cannot_replace_the_draft() {
        let change = SliderEvent::Change(SliderValue::Single(129.));
        assert_eq!(slider_edit("17", &change), Some(129));
        for text in ["129", "256", "-", ""] {
            assert_eq!(slider_edit(text, &change), None);
        }
        assert_eq!(
            slider_edit("17", &SliderEvent::Release(SliderValue::Single(129.))),
            None
        );
        assert_eq!(
            slider_edit("17", &SliderEvent::Change(SliderValue::Single(f32::NAN))),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn slider_is_specific_to_image_action_and_condition_tolerance() {
        assert!(image_tolerance(Field::Action(ActionField::Visual(
            13,
            VisualRole::Tolerance
        ))));
        assert!(image_tolerance(Field::Condition(
            2,
            ConditionScalar::Visual(VisualScalar::ImageTolerance)
        )));
        assert!(!image_tolerance(Field::Condition(
            2,
            ConditionScalar::Visual(VisualScalar::PixelTolerance)
        )));
        for index in [8, 11, 18] {
            assert!(!image_tolerance(Field::Action(ActionField::Visual(
                index,
                VisualRole::Tolerance
            ))));
        }
    }
}
