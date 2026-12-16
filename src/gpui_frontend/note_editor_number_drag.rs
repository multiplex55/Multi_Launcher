use super::{
    App, DispatchPhase, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Styled, Window, canvas,
};
use gpui_kit::HitboxBehavior;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

const CLICK_DISTANCE: f32 = 6.;
const CLICK_DURATION: Duration = Duration::from_millis(800);

#[derive(Clone, Copy)]
pub(in crate::gpui_frontend) enum Precision {
    Whole,
    Auto,
    /// Auto aiming without the integer storage conversion used by image widths.
    Fractional,
}

/// Pointer motion shared by the Note Editor's stock-style numeric controls.
pub(in crate::gpui_frontend) struct NumberDrag {
    origin: Point<Pixels>,
    pressed_at: Instant,
    last: Point<Pixels>,
    precise: f64,
    displayed: f64,
    speed: f64,
    precision: Precision,
    limits: RangeInclusive<f64>,
    dragged: bool,
}

impl NumberDrag {
    pub(in crate::gpui_frontend) fn new(
        origin: Point<Pixels>,
        value: f64,
        speed: f64,
        precision: Precision,
        limits: RangeInclusive<f64>,
    ) -> Self {
        let value = value.clamp(*limits.start(), *limits.end());
        let value = if matches!(precision, Precision::Fractional) { value } else { value.round() };
        Self {
            origin,
            pressed_at: Instant::now(),
            last: origin,
            precise: value,
            displayed: value,
            speed,
            precision,
            limits,
            dragged: false,
        }
    }

    fn outside_click(&self, position: Point<Pixels>) -> bool {
        let dx = f32::from(position.x - self.origin.x);
        let dy = f32::from(position.y - self.origin.y);
        dx * dx + dy * dy > CLICK_DISTANCE.powi(2)
    }

    pub(in crate::gpui_frontend) fn update(
        &mut self,
        position: Point<Pixels>,
        pointer_inside: bool,
        slow: bool,
        scale: f32,
    ) -> Option<f64> {
        let dx = position.x - self.last.x;
        let dy = position.y - self.last.y;
        self.last = position;
        self.dragged |= !pointer_inside
            || self.outside_click(position)
            || self.pressed_at.elapsed() > CLICK_DURATION;
        if !self.dragged || dx == dy {
            return None;
        }

        let speed = self.speed * if slow { 0.1 } else { 1. };
        self.precise += f64::from(f32::from(dx - dy)) * speed;
        let aim_radius = 1. / f64::from(scale.max(f32::MIN_POSITIVE));
        let aim_delta = aim_radius * speed;
        let aimed = eframe::egui::emath::smart_aim::best_in_range_f64(
            self.precise - aim_delta,
            self.precise + aim_delta,
        );
        let aimed = match self.precision {
            Precision::Whole => aimed.round(),
            Precision::Auto | Precision::Fractional => {
                let decimals = (aim_radius / self.speed.abs())
                    .log10()
                    .ceil()
                    .clamp(0., 15.) as i32
                    + i32::from(slow);
                let factor = 10.0_f64.powi(decimals.min(15));
                (aimed * factor).round() / factor
            }
        };
        let value = aimed.clamp(*self.limits.start(), *self.limits.end());
        let value = if matches!(self.precision, Precision::Fractional) { value } else { value.round() };
        (value != self.displayed).then(|| {
            self.displayed = value;
            value
        })
    }

    /// Release only distinguishes click-to-edit from a completed gesture.
    pub(in crate::gpui_frontend) fn is_click(&self, position: Point<Pixels>, pointer_inside: bool) -> bool {
        pointer_inside
            && !self.dragged
            && !self.outside_click(position)
            && self.pressed_at.elapsed() <= CLICK_DURATION
    }

    #[cfg(test)]
    pub(in crate::gpui_frontend) fn sampled_values(&self) -> (f64, f64) {
        (self.precise, self.displayed)
    }
}

/// A transparent pointer layer laid out over exactly one numeric control.
pub(in crate::gpui_frontend) fn number_drag_area(
    press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    motion: impl Fn(&MouseMoveEvent, bool, &mut Window, &mut App) + 'static,
    release: impl Fn(&MouseUpEvent, bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered_at(event.position, window)
                {
                    press(event, window, app);
                }
            });
            // After capture, containment tracks the pressed control even if another
            // hitbox is above it. It uses the latest clipped bounds from paint.
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                if phase == DispatchPhase::Capture {
                    motion(event, bounds.contains(&event.position), window, app);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    release(event, bounds.contains(&event.position), window, app);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::{CLICK_DURATION, NumberDrag, Precision};
    use gpui_kit::{Bounds, point, px, size};
    use std::time::{Duration, Instant};

    #[test]
    fn numeric_drag_preserves_fractional_seconds_without_changing_integer_auto() {
        let origin = point(px(0.), px(0.));
        let mut seconds = NumberDrag::new(origin, 10.5, 0.5, Precision::Fractional, 1. ..=300.);
        let mut integer = NumberDrag::new(origin, 10.5, 0.5, Precision::Auto, 1. ..=300.);
        assert_eq!(seconds.sampled_values(), (10.5, 10.5));
        assert_eq!(integer.sampled_values(), (11., 11.));
        let moved = point(px(8.), px(0.));
        assert_eq!(seconds.update(moved, false, false, 1.5), Some(14.5));
        assert_eq!(integer.update(moved, false, false, 1.5), Some(15.));
    }

    #[test]
    fn numeric_drag_held_click_expires_and_short_motion_can_drag() {
        let origin = point(px(0.), px(0.));
        let mut pressed = NumberDrag::new(origin, 10., 1., Precision::Whole, 1. ..=256.);
        assert!(pressed.is_click(origin, true));
        pressed.pressed_at = Instant::now() - CLICK_DURATION - Duration::from_millis(10);
        assert!(!pressed.is_click(origin, true));
        assert_eq!(
            pressed.update(point(px(3.), px(0.)), true, false, 2.),
            Some(13.)
        );
    }

    #[test]
    fn numeric_drag_starts_early_only_after_leaving_the_pressed_control() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(10.), px(15.)));
        let origin = point(px(8.), px(7.));
        let mut drag = NumberDrag::new(origin, 10., 1., Precision::Whole, 1. ..=256.);
        let inside = point(px(9.), px(7.));
        let outside = point(px(11.), px(7.));
        assert_eq!(
            drag.update(inside, bounds.contains(&inside), false, 2.),
            None
        );
        assert!(drag.is_click(inside, bounds.contains(&inside)));
        assert!(!drag.is_click(outside, bounds.contains(&outside)));
        assert_eq!(drag.sampled_values(), (10., 10.));
        assert_eq!(
            drag.update(outside, bounds.contains(&outside), false, 2.),
            Some(12.)
        );
        assert!(!drag.is_click(inside, bounds.contains(&inside)));
    }
}
