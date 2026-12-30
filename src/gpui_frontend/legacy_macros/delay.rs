//! Drag the unfocused field, or click to edit exact milliseconds as seconds.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};

pub(super) struct Drag {
    input: EntityId,
    index: Option<usize>,
    expected: String,
    motion: NumberDrag,
}

pub(super) fn cancel(drag: &RefCell<Option<Drag>>) {
    drag.borrow_mut().take();
}

// Register before the field handlers. A press anywhere in the host retires the
// old gesture before a hit-tested delay field can start another one.
pub(super) fn press_guard(drag: Rc<RefCell<Option<Drag>>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    cancel(&drag);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn motion(position: Point<Pixels>, text: &str) -> Option<NumberDrag> {
    let seconds = parse_seconds(text)? as f64 / 1000.;
    Some(NumberDrag::new(
        position,
        seconds,
        0.1,
        Precision::Fractional,
        0.0..=60.0,
    ))
}

#[derive(Clone)]
struct Field {
    owner: WeakEntity<LegacyMacrosView>,
    mount: utility_mount::MountReceipt,
    draft: EntityId,
    index: Option<usize>,
    input: Entity<InputState>,
    drag: Rc<RefCell<Option<Drag>>>,
}

impl Field {
    fn current(&self, window: &mut Window, cx: &mut App) -> bool {
        if window.has_active_dialog(cx) {
            return false;
        }
        let Some(owner) = self.owner.upgrade() else {
            return false;
        };
        let view = owner.read(cx);
        view.current_draft(&self.mount, self.draft)
            && view.host == window.window_handle().window_id()
            && !view.busy()
            && !view.read_only
            && !view.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !self.input.read(cx).has_active_composition()
            && !self.input.focus_handle(cx).is_focused(window)
            && view.draft.as_ref().is_some_and(|draft| match self.index {
                None => draft.automatic_delay && draft.automatic_delay_seconds == self.input,
                Some(index) => {
                    !draft.automatic_delay
                        && draft
                            .steps
                            .get(index)
                            .is_some_and(|row| row.delay == self.input)
                }
            })
    }

    fn matches(&self, drag: &Drag, window: &mut Window, cx: &mut App) -> bool {
        drag.index == self.index
            && self.current(window, cx)
            && self.input.read(cx).value().as_str() == drag.expected
    }

    fn pointer(self) -> impl IntoElement {
        let press = self.clone();
        let movement = self.clone();
        number_drag_area(
            move |event, window, app| {
                if !press.current(window, app) {
                    return;
                }
                let expected = press.input.read(app).value().to_string();
                let Some(motion) = motion(event.position, &expected) else {
                    return;
                };
                *press.drag.borrow_mut() = Some(Drag {
                    input: press.input.entity_id(),
                    index: press.index,
                    expected,
                    motion,
                });
                window.prevent_default();
                app.stop_propagation();
            },
            move |event, inside, window, app| {
                let mut state = movement.drag.borrow_mut();
                let Some(drag) = state
                    .as_mut()
                    .filter(|drag| drag.input == movement.input.entity_id())
                else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left)
                    || !movement.matches(drag, window, app)
                {
                    *state = None;
                    return;
                }
                if let Some(seconds) = drag.motion.update(
                    event.position,
                    inside,
                    event.modifiers.shift,
                    window.scale_factor(),
                ) {
                    drag.expected = show_seconds((seconds * 1000.).round() as u64);
                    movement.input.update(app, |input, cx| {
                        input.set_value(drag.expected.clone(), window, cx)
                    });
                }
            },
            move |event, inside, window, app| {
                let mut state = self.drag.borrow_mut();
                if state
                    .as_ref()
                    .is_none_or(|drag| drag.input != self.input.entity_id())
                {
                    return;
                }
                if let Some(drag) = state.take()
                    && drag.motion.is_click(event.position, inside)
                    && self.matches(&drag, window, app)
                {
                    self.input.focus_handle(app).focus(window, app);
                    self.input
                        .update(app, |input, cx| input.select_all(window, cx));
                }
            },
        )
    }
}

impl LegacyMacrosView {
    pub(super) fn delay_field(
        &self,
        draft: &MacroDraft,
        index: Option<usize>,
        input: &Entity<InputState>,
        blocked: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = if index.is_some() {
            "Step delay (seconds)"
        } else {
            "Automatic delay (seconds)"
        };
        let field = Field {
            owner: cx.weak_entity(),
            mount: self.mount.clone(),
            draft: draft.label.entity_id(),
            index,
            input: input.clone(),
            drag: draft.delay_drag.clone(),
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .relative()
                    .w(px(64.))
                    .child(
                        Input::new(input)
                            .with_size(Size::Small)
                            .aria_label(label)
                            .disabled(blocked),
                    )
                    .when(!blocked, |area| area.child(field.pointer())),
            )
            .child(Label::new("s").id(match index {
                Some(index) => SharedString::from(format!("legacy-step-delay-unit-{index}")),
                None => SharedString::from("legacy-auto-delay-unit"),
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, EntityId, RefCell, cancel, motion, point, px};

    #[test]
    fn legacy_macro_delay_interruption_retires_the_pressed_field() {
        let drag = RefCell::new(None);
        for index in [None, Some(1)] {
            *drag.borrow_mut() = Some(Drag {
                input: EntityId::from(1),
                index,
                expected: "1".into(),
                motion: motion(point(px(0.), px(0.)), "1").unwrap(),
            });
            cancel(&drag);
            cancel(&drag);
            assert!(drag.borrow().is_none());
        }
    }

    #[test]
    fn legacy_macro_drag_preserves_typed_precision_and_bounds_seconds() {
        let origin = point(px(0.), px(0.));
        for invalid in ["", "60.001", "0.0001", "bad"] {
            assert!(motion(origin, invalid).is_none());
        }
        let mut drag = motion(origin, "1.125").unwrap();
        assert_eq!(drag.sampled_values(), (1.125, 1.125));
        assert!(drag.is_click(origin, true));
        assert_eq!(
            drag.update(point(px(1000.), px(0.)), false, false, 1.),
            Some(60.)
        );
        assert_eq!(
            drag.update(point(px(-1000.), px(0.)), false, false, 1.),
            Some(0.)
        );
        assert!(!drag.is_click(origin, true));
        let mut fine = motion(origin, "1").unwrap();
        assert_eq!(
            fine.update(point(px(10.), px(0.)), false, true, 1.),
            Some(1.1)
        );
    }
}
