use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Hours,
    Minutes,
    Seconds,
}

impl Field {
    fn index(self) -> usize {
        match self {
            Self::Hours => 0,
            Self::Minutes => 1,
            Self::Seconds => 2,
        }
    }

    fn value(self, parts: picker::Parts) -> u64 {
        match self {
            Self::Hours => parts.hours,
            Self::Minutes => u64::from(parts.minutes),
            Self::Seconds => u64::from(parts.seconds),
        }
    }

    fn scrub(self, mut parts: picker::Parts, delta: i128, alarm: bool) -> Option<picker::Parts> {
        let max = match self {
            Self::Hours if !alarm => u64::MAX,
            Self::Hours => 23,
            Self::Seconds if alarm => return None,
            _ => 59,
        };
        let value =
            (i128::from(self.value(parts)).saturating_add(delta)).clamp(0, i128::from(max)) as u64;
        match self {
            Self::Hours => parts.hours = value,
            Self::Minutes => parts.minutes = value as u32,
            Self::Seconds => parts.seconds = value as u32,
        }
        Some(parts)
    }
}

#[derive(Clone)]
struct Control {
    owner: WeakEntity<TimerView>,
    mount: utility_mount::MountReceipt,
    input: Entity<InputState>,
    field: Field,
    alarm: bool,
}

pub(super) struct PickerScrub {
    control: Control,
    motion: NumberDrag,
    start: picker::Parts,
    text: String,
    values: [String; 3],
}

impl Control {
    fn current(&self, view: &TimerView, window: &mut Window, cx: &mut Context<TimerView>) -> bool {
        if !self.mount.is_current()
            || !self.mount.matches(&view.mount)
            || self.alarm != view.alarm
            || (self.alarm && self.field == Field::Seconds)
            || view.busy.load(Ordering::Acquire)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !view.current(window, cx)
        {
            return false;
        }
        let current = match self.field {
            Field::Hours => &view.picker_hours,
            Field::Minutes => &view.picker_minutes,
            Field::Seconds => &view.picker_seconds,
        };
        current == &self.input
            && !view.duration.read(cx).has_active_composition()
            && !view.picker_hours.read(cx).has_active_composition()
            && !view.picker_minutes.read(cx).has_active_composition()
            && (self.alarm || !view.picker_seconds.read(cx).has_active_composition())
    }

    fn same(&self, other: &Self) -> bool {
        self.alarm == other.alarm
            && self.field == other.field
            && self.mount.matches(&other.mount)
            && self.input == other.input
    }

    fn press(&self, event: &MouseDownEvent, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |view, cx| {
            if self.input.focus_handle(cx).is_focused(window) || !self.current(view, window, cx) {
                return;
            }
            let text = view.duration.read(cx).value().to_string();
            let values = picker_values(view, cx);
            let Some(start) = picker::parse_parts(
                &values[0],
                &values[1],
                (!self.alarm).then_some(values[2].as_str()),
                self.alarm,
            ) else {
                return;
            };
            if self.alarm && picker::alarm_text(start, &text).is_none() {
                return;
            }
            view.picker_scrub = Some(PickerScrub {
                control: self.clone(),
                start,
                text,
                values,
                // The stock DragValue speed is 1 per delivered logical point.
                // Keep the float gesture in delta space so u64 hours stay exact.
                motion: NumberDrag::new(
                    event.position,
                    0.0,
                    1.0,
                    Precision::Whole,
                    -(u64::MAX as f64)..=u64::MAX as f64,
                ),
            });
            window.prevent_default();
            cx.stop_propagation();
        });
    }

    fn motion(&self, event: &MouseMoveEvent, inside: bool, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |view, cx| {
            let Some(mut scrub) = self.take_current(view, window, cx) else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            if let Some(delta) = scrub.motion.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            ) && let Some(parts) = self.field.scrub(scrub.start, delta as i128, self.alarm)
            {
                let value = self.field.value(parts).to_string();
                let index = self.field.index();
                if scrub.values[index] != value {
                    let text = if self.alarm {
                        picker::alarm_text(parts, &scrub.text)
                    } else {
                        Some(picker::timer_text(parts))
                    };
                    let Some(text) = text else {
                        return;
                    };
                    scrub.text = text;
                    scrub.values[index] = value.clone();
                    self.input
                        .update(cx, |input, cx| input.set_value(value, window, cx));
                    view.commit_picker_projection(
                        parts,
                        scrub.values.clone(),
                        scrub.text.clone(),
                        window,
                        cx,
                    );
                }
            }
            view.picker_scrub = Some(scrub);
        });
    }

    fn release(&self, event: &MouseUpEvent, inside: bool, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |view, cx| {
            let Some(scrub) = self.take_current(view, window, cx) else {
                return;
            };
            if scrub.motion.is_click(event.position, inside) {
                self.input.focus_handle(cx).focus(window, cx);
                self.input
                    .update(cx, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        });
    }

    fn take_current(
        &self,
        view: &mut TimerView,
        window: &mut Window,
        cx: &mut Context<TimerView>,
    ) -> Option<PickerScrub> {
        if !view
            .picker_scrub
            .as_ref()
            .is_some_and(|scrub| self.same(&scrub.control))
        {
            return None;
        }
        let scrub = view.picker_scrub.take()?;
        (self.current(view, window, cx)
            && view.duration.read(cx).value().as_str() == scrub.text
            && picker_values(view, cx) == scrub.values)
            .then_some(scrub)
    }
}

fn picker_values(view: &TimerView, cx: &App) -> [String; 3] {
    [
        &view.picker_hours,
        &view.picker_minutes,
        &view.picker_seconds,
    ]
    .map(|input| input.read(cx).value().to_string())
}

impl TimerView {
    pub(super) fn render_picker_number(
        &self,
        field: Field,
        input: &Entity<InputState>,
        accessibility: &'static str,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let control = Control {
            owner: cx.weak_entity(),
            mount: self.mount.clone(),
            field,
            input: input.clone(),
            alarm: self.alarm,
        };
        let press = control.clone();
        let motion = control.clone();
        div()
            .relative()
            .w(px(40.0))
            .child(
                Input::new(input)
                    .small()
                    .h(px(28.0))
                    .px(px(4.0))
                    .text_align(gpui::TextAlign::Center)
                    .readonly(disabled)
                    .aria_label(accessibility),
            )
            .when(!disabled, |number| {
                number.child(number_drag_area(
                    move |event, window, app| press.press(event, window, app),
                    move |event, inside, window, app| motion.motion(event, inside, window, app),
                    move |event, inside, window, app| control.release(event, inside, window, app),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, picker};

    #[test]
    fn timer_scrub_keeps_exact_large_hours_and_clamps_other_fields() {
        let start = picker::Parts {
            hours: u64::MAX - 7,
            minutes: 19,
            seconds: 2,
        };
        let changed = Field::Hours.scrub(start, 1, false).unwrap();
        assert_eq!(changed.hours, u64::MAX - 6);
        assert_eq!(
            Field::Hours.scrub(start, 99, false).unwrap().hours,
            u64::MAX
        );
        assert_eq!(Field::Minutes.scrub(start, 190, false).unwrap().minutes, 59);
        assert_eq!(Field::Seconds.scrub(start, -10, false).unwrap().seconds, 0);
    }

    #[test]
    fn alarm_scrub_keeps_dated_prefix_and_cannot_change_hidden_seconds() {
        let start = picker::Parts {
            hours: 12,
            minutes: 0,
            seconds: 0,
        };
        let changed = Field::Minutes.scrub(start, 19, true).unwrap();
        assert_eq!(
            picker::alarm_text(changed, "1d 12:00").as_deref(),
            Some("1d 12:19")
        );
        assert_eq!(
            picker::alarm_text(changed, "2026-12-31 12:00").as_deref(),
            Some("2026-12-31 12:19")
        );
        assert!(picker::alarm_text(changed, "1d 12:").is_none());
        assert_eq!(Field::Hours.scrub(start, 99, true).unwrap().hours, 23);
        assert!(Field::Seconds.scrub(start, 1, true).is_none());
    }
}
