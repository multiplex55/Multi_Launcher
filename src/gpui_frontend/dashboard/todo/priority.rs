//! One retained priority editor for the stock p≥ numeric control.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use std::cell::RefCell;

pub(super) struct Priority {
    pub(super) input: Entity<InputState>,
    epoch: u64,
    revision: u64,
    drag: Rc<RefCell<Option<NumberDrag>>>,
    _events: Subscription,
}

fn parse(text: &str) -> Option<u8> {
    text.trim()
        .parse::<i64>()
        .ok()
        .map(|value| value.clamp(0, 255) as u8)
}

fn current(
    root: &RootWindow,
    origin: &Origin,
    source: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    !window.has_active_dialog(cx)
        && !window.has_active_prompt()
        && root.todo_card_current(origin, window, cx)
        && root
            .dashboard_ui
            .todo
            .slots
            .get(&origin.slot)
            .is_some_and(|card| card.priority.input == *source)
        && !source.read(cx).has_active_composition()
}

impl Priority {
    pub(super) fn dragging(&self) -> bool {
        self.drag.borrow().is_some()
    }

    pub(super) fn bound_to(&self, origin: &Origin) -> bool {
        self.epoch == origin.epoch && self.revision == origin.revision
    }

    pub(super) fn new(
        origin: &Origin,
        value: u8,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()));
        let binding = origin.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |root, source, event: &InputEvent, window, cx| {
                if !current(root, &binding, &source, window, cx) {
                    return;
                }
                let settle = matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    } | InputEvent::Blur
                );
                if !settle && !matches!(event, InputEvent::Change) {
                    return;
                }
                let text = source.read(cx).value();
                let Some(card) = root.dashboard_ui.todo.slots.get(&binding.slot) else {
                    return;
                };
                let prior = card.config.min_priority;
                let focus = card.focus.clone();
                let next = parse(&text).unwrap_or(prior);
                if next != prior {
                    root.filter_dashboard_todos(&binding, Filter::Priority(next), None, window, cx);
                }
                if settle && text.as_str() != next.to_string() {
                    source.update(cx, |field, cx| {
                        field.set_value(next.to_string(), window, cx)
                    });
                }
                if settle
                    && matches!(event, InputEvent::PressEnter { .. })
                    && source.focus_handle(cx).is_focused(window)
                {
                    focus.focus(window, cx);
                }
            },
        );
        Self {
            input,
            epoch: origin.epoch,
            revision: origin.revision,
            drag: Rc::default(),
            _events: events,
        }
    }

    pub(super) fn render(
        &self,
        origin: &Origin,
        value: u8,
        cx: &App,
        root: WeakEntity<RootWindow>,
    ) -> AnyElement {
        let press_root = root.clone();
        let release_root = root.clone();
        let press_origin = origin.clone();
        let release_origin = origin.clone();
        let origin = origin.clone();
        let press_drag = self.drag.clone();
        let motion_drag = self.drag.clone();
        let release_drag = self.drag.clone();
        let press = self.input.clone();
        let motion = self.input.clone();
        let release = self.input.clone();
        let capture = number_drag_area(
            move |event, window, cx| {
                if press.focus_handle(cx).is_focused(window)
                    || !press_root
                        .update(cx, |root, cx| {
                            current(root, &press_origin, &press, window, cx)
                        })
                        .unwrap_or(false)
                {
                    return;
                }
                *press_drag.borrow_mut() = Some(NumberDrag::new(
                    event.position,
                    f64::from(value),
                    1.,
                    Precision::Whole,
                    0. ..=255.,
                ));
                window.prevent_default();
                cx.stop_propagation();
            },
            move |event, inside, window, cx| {
                if !window.is_window_active() || event.pressed_button != Some(MouseButton::Left) {
                    motion_drag.borrow_mut().take();
                    return;
                }
                let next = motion_drag.borrow_mut().as_mut().and_then(|drag| {
                    drag.update(
                        event.position,
                        inside,
                        event.modifiers.shift,
                        window.scale_factor(),
                    )
                });
                if let Some(next) = next {
                    let _ = root.update(cx, |root, cx| {
                        if !current(root, &origin, &motion, window, cx) {
                            motion_drag.borrow_mut().take();
                            return;
                        }
                        root.filter_dashboard_todos(
                            &origin,
                            Filter::Priority(next as u8),
                            None,
                            window,
                            cx,
                        );
                        motion.update(cx, |input, cx| {
                            input.set_value(format!("{next:.0}"), window, cx)
                        });
                    });
                }
            },
            move |event, inside, window, cx| {
                let Some(drag) = release_drag.borrow_mut().take() else {
                    return;
                };
                if !release_root
                    .update(cx, |root, cx| {
                        current(root, &release_origin, &release, window, cx)
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                if drag.is_click(event.position, inside) {
                    release.focus_handle(cx).focus(window, cx);
                    release.update(cx, |input, cx| input.select_all(window, cx));
                }
                window.prevent_default();
                cx.stop_propagation();
            },
        );
        let editing = self.input.read(cx).has_active_composition();
        div()
            .relative()
            .w(px(51.))
            .child(Styled::h(
                Input::new(&self.input)
                    .aria_label("Todo minimum priority")
                    .small()
                    .px(px(4.))
                    .text_align(gpui::TextAlign::Center),
                px(28.),
            ))
            .when(!editing, |field| field.child(capture))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashboard_todo_priority_clamps_and_defers_unparseable_input() {
        for (text, expected) in [
            ("0", Some(0)),
            ("4", Some(4)),
            ("-3", Some(0)),
            ("256", Some(255)),
            ("", None),
            ("bad", None),
        ] {
            assert_eq!(super::parse(text), expected);
        }
    }
}
