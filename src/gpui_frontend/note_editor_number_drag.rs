use super::{Pixels, Point};
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

const CLICK_DISTANCE: f32 = 6.;
const CLICK_DURATION: Duration = Duration::from_millis(800);

#[derive(Clone, Copy)]
pub(super) enum Precision {
    Whole,
    Auto,
}

/// Pointer motion shared by the Note Editor's stock-style numeric controls.
pub(super) struct NumberDrag {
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
    pub(super) fn new(
        origin: Point<Pixels>,
        value: f64,
        speed: f64,
        precision: Precision,
        limits: RangeInclusive<f64>,
    ) -> Self {
        let value = value.clamp(*limits.start(), *limits.end()).round();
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

    pub(super) fn update(
        &mut self,
        position: Point<Pixels>,
        slow: bool,
        scale: f32,
    ) -> Option<f64> {
        let dx = position.x - self.last.x;
        let dy = position.y - self.last.y;
        self.last = position;
        self.dragged |= self.outside_click(position) || self.pressed_at.elapsed() > CLICK_DURATION;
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
            Precision::Auto => {
                let decimals = (aim_radius / self.speed.abs())
                    .log10()
                    .ceil()
                    .clamp(0., 15.) as i32
                    + i32::from(slow);
                let factor = 10.0_f64.powi(decimals.min(15));
                (aimed * factor).round() / factor
            }
        };
        let value = aimed
            .clamp(*self.limits.start(), *self.limits.end())
            .round();
        (value != self.displayed).then(|| {
            self.displayed = value;
            value
        })
    }

    /// Release only distinguishes click-to-edit from a completed gesture.
    pub(super) fn is_click(&self, position: Point<Pixels>) -> bool {
        !self.dragged
            && !self.outside_click(position)
            && self.pressed_at.elapsed() <= CLICK_DURATION
    }

    #[cfg(test)]
    pub(super) fn sampled_values(&self) -> (f64, f64) {
        (self.precise, self.displayed)
    }
}

#[cfg(test)]
mod tests {
    use super::{CLICK_DURATION, NumberDrag, Precision};
    use gpui_kit::{point, px};
    use std::time::{Duration, Instant};

    #[test]
    fn numeric_drag_held_click_expires_and_short_motion_can_drag() {
        let origin = point(px(0.), px(0.));
        let mut pressed = NumberDrag::new(origin, 10., 1., Precision::Whole, 1. ..=256.);
        assert!(pressed.is_click(origin));
        pressed.pressed_at = Instant::now() - CLICK_DURATION - Duration::from_millis(10);
        assert!(!pressed.is_click(origin));
        assert_eq!(pressed.update(point(px(3.), px(0.)), false, 2.), Some(13.));
    }
}
