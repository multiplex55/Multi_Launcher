//! Screen and Gesture Trail share hue history for the lifetime of the GPUI App.
use eframe::egui::{Color32, Rgba, ecolor::Hsva, epaint::util::hash};
use gpui_kit::{App, Global};
use std::{cell::Cell, rc::Rc};

pub(in crate::gpui_frontend) fn change_blending(mut hsv: Hsva, additive: bool) -> Option<Hsva> {
    // Zero is transparent in both directions. Only a strictly negative
    // alpha selects additive blending in the stock picker.
    if hsv.a == 0. || (hsv.a < 0.) == additive {
        return None;
    }
    hsv.a = if additive { -hsv.a.abs() } else { hsv.a.abs() };
    Some(hsv)
}

// Mirror egui's private FixedCache<Rgba, Hsva>, including eviction on collision.
const BUCKETS: usize = 1024;
type Bucket = Cell<Option<(Rgba, Hsva)>>;

#[derive(Clone)]
pub(in crate::gpui_frontend) struct PopupColors(Rc<[Bucket]>);

impl Global for PopupColors {}

impl Default for PopupColors {
    fn default() -> Self {
        Self(vec![Bucket::default(); BUCKETS].into())
    }
}

fn bucket(key: Rgba) -> usize {
    (hash(key) % BUCKETS as u64) as usize
}

impl PopupColors {
    pub(in crate::gpui_frontend) fn for_app(cx: &mut App) -> Self {
        if let Some(colors) = cx.try_global::<Self>() {
            return colors.clone();
        }
        let colors = Self::default();
        cx.set_global(colors.clone());
        colors
    }

    pub(in crate::gpui_frontend) fn project(&self, [r, g, b, a]: [u8; 4]) -> Hsva {
        // Both stock editors reconstruct the stored bytes as straight channels.
        let key = Rgba::from(Color32::from_rgba_unmultiplied(r, g, b, a));
        self.0[bucket(key)]
            .get()
            .filter(|(color, _)| *color == key)
            .map_or_else(|| Hsva::from(key), |(_, hsv)| hsv)
    }

    pub(in crate::gpui_frontend) fn picked(&mut self, hsva: Hsva) -> [u8; 4] {
        self.select(hsva).to_array()
    }

    pub(in crate::gpui_frontend) fn swatch_color(&self, bytes: [u8; 4]) -> [u8; 4] {
        // Stock caches the output key on every swatch frame, even without an edit.
        let hsv = self.project(bytes);
        self.remember(hsv);
        hsv.to_srgba_unmultiplied()
    }

    pub(in crate::gpui_frontend) fn select(&mut self, hsva: Hsva) -> Color32 {
        self.remember(hsva)
    }

    fn remember(&self, hsva: Hsva) -> Color32 {
        let selected = Color32::from(hsva);
        let key = Rgba::from(selected);
        self.0[bucket(key)].set(Some((key, hsva)));
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_and_trail_reopen_the_same_gray_without_changing_its_bytes() {
        let app = PopupColors::default();
        let mut screen = app.clone();
        let mut trail = app.clone();
        let gray = [128, 128, 128, 255];
        let cold = screen.project(gray);
        let blue = Hsva { h: 2. / 3., ..cold };
        assert_eq!(screen.select(blue).to_array(), gray);
        assert_eq!(trail.project(gray), blue);
        let green = Hsva { h: 1. / 3., ..blue };
        assert_eq!(trail.picked(green), gray);
        drop(screen);
        drop(trail);
        let reopened = app.clone();
        assert_eq!(reopened.project(gray), green);
        assert_eq!(Color32::from(reopened.project(gray)).to_array(), gray);
        assert_eq!(PopupColors::default().project(gray), cold);
        let other = [129, 129, 129, 255];
        assert_eq!(
            reopened.project(other),
            PopupColors::default().project(other)
        );
    }

    #[test]
    fn shared_transparent_key_retains_signed_alpha_until_the_next_selection() {
        let mut screen = PopupColors::default();
        let mut trail = screen.clone();
        let additive = Hsva {
            h: 0.75,
            s: 1.,
            v: 0.,
            a: -1.,
        };
        assert_eq!(trail.picked(additive), [0; 4]);
        assert_eq!(screen.project([0; 4]), additive);
        let clear = Hsva {
            a: 0.,
            v: 1.,
            ..additive
        };
        assert_eq!(screen.select(clear).to_array(), [0; 4]);
        assert_eq!(trail.project([255, 0, 0, 0]), clear);
        assert_eq!(PopupColors::default().project([0; 4]), Hsva::default());
    }

    #[test]
    fn displaying_a_colliding_trail_swatch_evicts_screen_gray_without_an_edit() {
        let mut screen = PopupColors::default();
        let trail = screen.clone();
        let gray = [128, 128, 128, 255];
        let cold = screen.project(gray);
        let green = Hsva { h: 1. / 3., ..cold };
        let output = screen.select(green);
        let slot = bucket(output.into());
        let collision = (0..=u16::MAX)
            .map(|n| [n as u8, (n >> 8) as u8, 0, 255])
            .find(|&bytes| bucket(Color32::from(trail.project(bytes)).into()) == slot)
            .expect("a swatch colliding with the gray output");
        assert_eq!(screen.project(gray), green);
        assert_eq!(trail.swatch_color(collision), collision);
        assert_eq!(screen.project(gray), cold);
        assert_eq!(screen.swatch_color(gray), gray);
    }

    #[test]
    fn collisions_evict_only_the_occupied_stock_bucket() {
        let mut colors = PopupColors::default();
        let mut occupied = vec![None; BUCKETS];
        for n in 0..=BUCKETS {
            let bytes = [n as u8, (n >> 8) as u8, 0, 255];
            let mut hsv = colors.project(bytes);
            // Retain a small difference that quantizes back to the same key.
            hsv.a = 0.99999;
            let selected = colors.select(hsv);
            assert_eq!(selected.to_array(), bytes);
            let index = bucket(selected.into());
            if let Some(old) = occupied[index].replace(bytes) {
                assert_eq!(colors.project(old), PopupColors::default().project(old));
                assert_eq!(colors.project(bytes), hsv);
                return;
            }
        }
        panic!("more distinct colors than cache buckets must collide");
    }
}
