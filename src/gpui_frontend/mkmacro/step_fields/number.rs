//! Repeat and delay keep their existing text inputs and one model observer.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision};
use gpui_kit::HitboxBehavior;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct State([Rc<RefCell<Option<Gesture>>>; 2]);

struct Gesture {
    receipt: RowReceipt,
    motion: NumberDrag,
    expected: String,
    _activation: Subscription,
}

fn same_drag(issued: &RowReceipt, current: &RowReceipt, expected: &str, text: &str) -> bool {
    issued.key == current.key
        && issued.matches(Some(current.key.0), &current.epoch, &current.mount)
        && expected == text
}

fn bounds(index: usize) -> (u64, u64) {
    if index == 0 {
        (1, 1_000_000)
    } else {
        (0, MAX_DELAY_MS)
    }
}

fn gesture(index: usize, text: &str, origin: Point<Pixels>) -> Option<NumberDrag> {
    // Unchanged legacy values can be saved but must never be silently clamped
    // by pressing on an out-of-range or partially typed field.
    let value = Common::value(index, text).ok()?;
    let (low, high) = bounds(index);
    Some(NumberDrag::new(
        origin,
        value as f64,
        0.25,
        Precision::Whole,
        low as f64..=high as f64,
    ))
}

fn step(index: usize, text: &str, up: bool) -> Option<u64> {
    let value = Common::value(index, text).ok()?;
    let (low, high) = bounds(index);
    Some(if up {
        (value + 1).min(high)
    } else {
        value.saturating_sub(1).max(low)
    })
}

#[derive(Clone)]
struct Control {
    owner: WeakEntity<Manager>,
    row: RowReceipt,
    index: usize,
    field: Entity<InputState>,
    active: Rc<RefCell<Option<Gesture>>>,
}

impl Control {
    fn editable(&self, view: &Manager, window: &mut Window, cx: &mut Context<Manager>) -> bool {
        view.admitted_visible_row(&self.row, window, cx).is_some()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && view.step_rows.get(&self.row.key).is_some_and(|row| {
                row.fields[self.index] == self.field
                    && Rc::ptr_eq(&row.number.0[self.index], &self.active)
                    && !row
                        .fields
                        .iter()
                        .any(|input| input.read(cx).has_active_composition())
            })
    }

    fn current(&self, view: &Manager, window: &mut Window, cx: &mut Context<Manager>) -> bool {
        self.editable(view, window, cx) && !view.preserves_numeric_text(cx)
    }

    fn press(&self, event: &MouseDownEvent, hit: bool, window: &mut Window, app: &mut App) {
        // Even a press outside this cell terminates a gesture whose release
        // never reached this window.
        self.active.borrow_mut().take();
        if !hit || event.button != MouseButton::Left {
            return;
        }
        let _ = self.owner.update(app, |view, cx| {
            if !self.editable(view, window, cx) || self.field.focus_handle(cx).is_focused(window) {
                return;
            }
            // A valid field must not take over a pending invalid edit, but
            // clicking into that edit must still allow correcting it.
            if view.preserves_numeric_text(cx) {
                self.field.focus_handle(cx).focus(window, cx);
                return;
            }
            let expected = self.field.read(cx).value().to_string();
            let Some(motion) = gesture(self.index, &expected, event.position) else {
                self.field.focus_handle(cx).focus(window, cx);
                return;
            };
            // Capture can stop before a sibling's listener sees this press.
            for row in view.step_rows.values() {
                for state in &row.number.0 {
                    state.borrow_mut().take();
                }
            }
            let state = Rc::downgrade(&self.active);
            let activation = cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active()
                    && let Some(state) = state.upgrade()
                {
                    state.borrow_mut().take();
                }
            });
            *self.active.borrow_mut() = Some(Gesture {
                receipt: self.row.clone(),
                motion,
                expected,
                _activation: activation,
            });
            window.prevent_default();
            cx.stop_propagation();
        });
    }

    fn take(
        &self,
        view: &Manager,
        window: &mut Window,
        cx: &mut Context<Manager>,
    ) -> Option<Gesture> {
        let gesture = self.active.borrow_mut().take()?;
        (same_drag(
            &gesture.receipt,
            &self.row,
            &gesture.expected,
            self.field.read(cx).value().as_str(),
        ) && self.current(view, window, cx)
            && !self.field.focus_handle(cx).is_focused(window))
        .then_some(gesture)
    }

    fn motion(&self, event: &MouseMoveEvent, inside: bool, window: &mut Window, app: &mut App) {
        if self.active.borrow().is_none() {
            return;
        }
        let _ = self.owner.update(app, |view, cx| {
            let Some(mut drag) = self.take(view, window, cx) else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            if let Some(value) = drag.motion.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            ) {
                drag.expected = (value as u64).to_string();
                self.field.update(cx, |field, cx| {
                    field.set_value(drag.expected.clone(), window, cx)
                });
            }
            *self.active.borrow_mut() = Some(drag);
        });
    }

    fn release(&self, event: &MouseUpEvent, inside: bool, window: &mut Window, app: &mut App) {
        if self.active.borrow().is_none() {
            return;
        }
        let _ = self.owner.update(app, |view, cx| {
            let Some(drag) = self.take(view, window, cx) else {
                return;
            };
            if drag.motion.is_click(event.position, inside) {
                self.field.focus_handle(cx).focus(window, cx);
                self.field
                    .update(cx, |field, cx| field.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        });
    }

    fn area(self) -> impl IntoElement {
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
                let press = self.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture {
                        press.press(
                            event,
                            hitbox.is_hovered_at(event.position, window),
                            window,
                            app,
                        );
                    }
                });
                let motion = self.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture {
                        motion.motion(event, bounds.contains(&event.position), window, app);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        self.release(event, bounds.contains(&event.position), window, app);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

pub(super) fn cell(
    row: &Row,
    receipt: &RowReceipt,
    column: StepColumn,
    index: usize,
    label: &'static str,
    locked: bool,
    cx: &mut Context<Manager>,
) -> AnyElement {
    let input = &row.fields[index];
    let cell = column
        .size_cell(div().id(("mkmacro-row-number", index as u64)))
        .relative()
        .overflow_hidden()
        .child(Input::new(input).aria_label(label).disabled(locked));
    let active = row.number.0[index].clone();
    if locked {
        active.borrow_mut().take();
        return cell.into_any_element();
    }
    let control = Control {
        owner: cx.weak_entity(),
        row: receipt.clone(),
        index,
        field: input.clone(),
        active,
    };
    let keys = control.clone();
    cell.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
        let up = match event.keystroke.key.as_str() {
            "up" => true,
            "down" => false,
            _ => return,
        };
        if event.keystroke.modifiers != Modifiers::default()
            || !keys.field.focus_handle(cx).is_focused(window)
            || !keys.current(view, window, cx)
        {
            return;
        }
        let text = keys.field.read(cx).value();
        let Some(next) = step(index, text.as_str(), up) else {
            return;
        };
        keys.active.borrow_mut().take();
        if text.as_str() != next.to_string() {
            keys.field.update(cx, |field, cx| {
                field.set_value(next.to_string(), window, cx)
            });
        }
        window.prevent_default();
        cx.stop_propagation();
    }))
    .child(control.area())
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn step_drag_cannot_follow_a_replaced_row_mount_or_draft() {
        let owner = utility_mount::MountOwner::default();
        let issued = RowReceipt {
            key: (4, 7),
            epoch: Arc::new(()),
            mount: owner.attach(),
        };
        assert!(same_drag(&issued, &issued, "3", "3"));
        assert!(!same_drag(&issued, &issued, "3", "03"));
        let mut next = issued.clone();
        next.key.1 += 1;
        assert!(!same_drag(&issued, &next, "3", "3"));
        next = issued.clone();
        next.epoch = Arc::new(());
        assert!(!same_drag(&issued, &next, "3", "3"));
        owner.retire();
        assert!(!same_drag(&issued, &issued, "3", "3"));
    }

    #[::core::prelude::v1::test]
    fn step_fields_use_integer_drag_speed_and_single_arrow_steps() {
        for index in 0..2 {
            let mut drag = gesture(index, "11", point(px(0.), px(0.))).unwrap();
            assert_eq!(
                drag.update(point(px(8.), px(0.)), false, false, 2.),
                Some(13.)
            );
            assert_eq!(step(index, "11", true), Some(12));
            assert_eq!(step(index, "11", false), Some(10));
            let (min, max) = bounds(index);
            assert_eq!(step(index, &min.to_string(), false), Some(min));
            assert_eq!(step(index, &max.to_string(), true), Some(max));
        }
    }

    #[::core::prelude::v1::test]
    fn numeric_controls_leave_invalid_and_legacy_drafts_intact() {
        for (index, value) in [(0, ""), (0, "0"), (0, "1000001"), (1, "-"), (1, "86400001")] {
            assert!(gesture(index, value, point(px(0.), px(0.))).is_none());
            assert!(step(index, value, false).is_none());
        }
    }
}
