//! Typed parameter fields shared by signatures and transient Run prompts.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision};
use gpui_kit::HitboxBehavior;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct State {
    axes: [Rc<RefCell<Option<Drag>>>; 2],
}

struct Drag {
    epoch: Arc<()>,
    field: EntityId,
    expected: String,
    motion: NumberDrag,
    _activation: Subscription,
}

impl Drag {
    fn current(&self, epoch: &Arc<()>, field: &Entity<InputState>, cx: &App) -> bool {
        same_field(
            (&self.epoch, self.field, &self.expected),
            (epoch, field.entity_id(), field.read(cx).value().as_str()),
        )
    }
}

fn same_field(issued: (&Arc<()>, EntityId, &str), current: (&Arc<()>, EntityId, &str)) -> bool {
    Arc::ptr_eq(issued.0, current.0) && issued.1 == current.1 && issued.2 == current.2
}

#[derive(Clone, Copy)]
enum Scalar {
    Number,
    Coordinate,
}

impl Scalar {
    fn parse(self, text: &str) -> Option<f64> {
        match self {
            Self::Number => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite()),
            Self::Coordinate => text.trim().parse::<i32>().ok().map(f64::from),
        }
    }

    fn text(self, value: f64) -> String {
        match self {
            Self::Number => value.to_string(),
            Self::Coordinate => (value.round() as i32).to_string(),
        }
    }

    fn step(self, text: &str, up: bool) -> Option<String> {
        let value = self.parse(text)?;
        let next = value + if up { 1. } else { -1. };
        next.is_finite().then(|| self.text(next))
    }

    fn motion(self, origin: Point<Pixels>, value: f64) -> NumberDrag {
        // Stock typed values use DragValue's default speeds for f64 and i32.
        let (speed, precision, limits) = match self {
            Self::Number => (1., Precision::Fractional, f64::MIN..=f64::MAX),
            Self::Coordinate => (
                0.25,
                Precision::Whole,
                f64::from(i32::MIN)..=f64::from(i32::MAX),
            ),
        };
        NumberDrag::new(origin, value, speed, precision, limits)
    }
}

impl Field {
    pub(in crate::gpui_frontend::mkmacro) fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).has_active_composition()
            || self
                .y
                .as_ref()
                .is_some_and(|y| y.read(cx).has_active_composition())
    }

    pub(in crate::gpui_frontend::mkmacro) fn typed_input<T: 'static>(
        &self,
        input: &Entity<InputState>,
        label: String,
        compact: bool,
        locked: bool,
        epoch: Arc<()>,
        admitted: impl Fn(&T, &mut Window, &mut Context<T>) -> bool + 'static,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let text = Input::new(input)
            .aria_label(label)
            .disabled(locked)
            .when(compact, |input| input.small());
        let scalar = match self.parameter.value_type {
            MkValueType::Number if !locked => Scalar::Number,
            MkValueType::Point if !locked => Scalar::Coordinate,
            _ => return text.into_any_element(),
        };
        let axis = usize::from(self.y.as_ref() == Some(input));
        let state = self.number.axes[axis].clone();
        let owner = cx.weak_entity();
        let input = input.clone();
        let current = Rc::new(move |view: &T, window: &mut Window, cx: &mut Context<T>| {
            window.is_window_active()
                && !window.has_active_dialog(cx)
                && !window.has_active_prompt()
                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && !cx.has_active_drag()
                && admitted(view, window, cx)
        });
        let press = {
            let (owner, input, current, state, epoch) = (
                owner.clone(),
                input.clone(),
                current.clone(),
                state.clone(),
                epoch.clone(),
            );
            move |event: &MouseDownEvent, hit: bool, window: &mut Window, app: &mut App| {
                // A lost release must not let a later press on another control
                // resume this field's drag.
                state.borrow_mut().take();
                if !hit || event.button != MouseButton::Left {
                    return;
                }
                let _ = owner.update(app, |view, cx| {
                    if !current(view, window, cx) || input.focus_handle(cx).is_focused(window) {
                        return;
                    }
                    let expected = input.read(cx).value().to_string();
                    let Some(value) = scalar.parse(&expected) else {
                        return;
                    };
                    let weak = Rc::downgrade(&state);
                    let activation = cx.observe_window_activation(window, move |_, window, _| {
                        if !window.is_window_active()
                            && let Some(state) = weak.upgrade()
                        {
                            state.borrow_mut().take();
                        }
                    });
                    *state.borrow_mut() = Some(Drag {
                        epoch: epoch.clone(),
                        field: input.entity_id(),
                        expected,
                        motion: scalar.motion(event.position, value),
                        _activation: activation,
                    });
                    window.prevent_default();
                    cx.stop_propagation();
                });
            }
        };
        let motion = {
            let (owner, input, current, state, epoch) = (
                owner.clone(),
                input.clone(),
                current.clone(),
                state.clone(),
                epoch.clone(),
            );
            move |event: &MouseMoveEvent, inside: bool, window: &mut Window, app: &mut App| {
                let Some(mut drag) = state.borrow_mut().take() else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let _ = owner.update(app, |view, cx| {
                    if !drag.current(&epoch, &input, cx)
                        || !current(view, window, cx)
                        || input.focus_handle(cx).is_focused(window)
                    {
                        return;
                    }
                    if let Some(next) = drag.motion.update(
                        event.position,
                        inside,
                        event.modifiers.shift,
                        window.scale_factor(),
                    ) {
                        if !next.is_finite() {
                            return;
                        }
                        drag.expected = scalar.text(next);
                        input.update(cx, |state, cx| {
                            state.set_value(drag.expected.clone(), window, cx)
                        });
                        cx.notify();
                    }
                    *state.borrow_mut() = Some(drag);
                });
            }
        };
        let release = {
            let (input, current, state) = (input.clone(), current.clone(), state.clone());
            move |event: &MouseUpEvent, inside: bool, window: &mut Window, app: &mut App| {
                let Some(drag) = state.borrow_mut().take() else {
                    return;
                };
                if !drag.motion.is_click(event.position, inside) {
                    return;
                }
                let _ = owner.update(app, |view, cx| {
                    if drag.current(&epoch, &input, cx) && current(view, window, cx) {
                        input.focus_handle(cx).focus(window, cx);
                        input.update(cx, |state, cx| state.select_all(window, cx));
                    }
                });
            }
        };
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let up = match event.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    _ => return,
                };
                if event.keystroke.modifiers != Modifiers::default()
                    || !input.focus_handle(cx).is_focused(window)
                    || !current(view, window, cx)
                {
                    return;
                }
                let Some(value) = scalar.step(input.read(cx).value().as_str(), up) else {
                    return;
                };
                state.borrow_mut().take();
                input.update(cx, |state, cx| state.set_value(value, window, cx));
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(text)
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    move |_, hitbox, window, _| {
                        let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
                            if phase == DispatchPhase::Capture {
                                press(
                                    event,
                                    hitbox.is_hovered_at(event.position, window),
                                    window,
                                    app,
                                );
                            }
                        });
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                            if phase == DispatchPhase::Capture {
                                motion(event, bounds.contains(&event.position), window, app);
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                release(event, bounds.contains(&event.position), window, app);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn numeric_parameter_drag_rejects_reopened_rebound_or_edited_fields() {
        let epoch = Arc::new(());
        let issued = (&epoch, EntityId::from(2), "1.5");
        assert!(same_field(issued, issued));
        assert!(!same_field(issued, (&Arc::new(()), issued.1, issued.2)));
        assert!(!same_field(issued, (&epoch, EntityId::from(3), issued.2)));
        assert!(!same_field(issued, (&epoch, issued.1, "1.")));
    }

    #[::core::prelude::v1::test]
    fn numeric_parameter_arrows_preserve_fraction_and_signed_coordinate_bounds() {
        assert_eq!(Scalar::Number.step("1.25", false).as_deref(), Some("0.25"));
        assert_eq!(Scalar::Coordinate.step("-7", true).as_deref(), Some("-6"));
        assert_eq!(
            Scalar::Coordinate.step("2147483647", true).as_deref(),
            Some("2147483647")
        );
        assert_eq!(
            Scalar::Coordinate.step("-2147483648", false).as_deref(),
            Some("-2147483648")
        );
        for text in ["", "-", "NaN", "inf"] {
            assert!(Scalar::Number.step(text, true).is_none());
        }
        assert!(Scalar::Coordinate.step("1.5", false).is_none());
    }

    #[::core::prelude::v1::test]
    fn numeric_parameter_drag_preserves_fractional_numbers_and_whole_coordinates() {
        let start = point(px(0.), px(0.));
        let end = point(px(8.), px(0.));
        let mut number = Scalar::Number.motion(start, 1.25);
        assert_eq!(number.sampled_values(), (1.25, 1.25));
        assert!(number.update(end, false, false, 2.).is_some());
        assert_eq!(number.sampled_values().0, 9.25);
        let mut coordinate = Scalar::Coordinate.motion(start, -10.);
        assert_eq!(coordinate.update(end, false, false, 2.), Some(-8.));
        assert_eq!(coordinate.sampled_values(), (-8., -8.));
    }
}
