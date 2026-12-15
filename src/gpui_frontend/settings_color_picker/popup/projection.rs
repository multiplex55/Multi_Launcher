//! Stock popup color projection, with a separate cache for each retained editor.
use eframe::egui::{Color32, ecolor::Hsva};
use std::collections::VecDeque;

pub(in crate::gpui_frontend) fn change_blending(mut hsv: Hsva, additive: bool) -> Option<Hsva> {
    // Zero is transparent in both directions. Only a strictly negative
    // alpha selects additive blending in the stock picker.
    if hsv.a == 0. || (hsv.a < 0.) == additive {
        return None;
    }
    hsv.a = if additive { -hsv.a.abs() } else { hsv.a.abs() };
    Some(hsv)
}

// Stock reconstructs a Color32 from stored, premultiplied channels as if
// they were straight on each frame. Hue and saturation survive only when
// that reconstructed key matches a previous popup output. egui's FixedCache
// is private, so keep a small, editor-local history of recent selections.
#[derive(Default)]
pub(in crate::gpui_frontend) struct PopupColors(VecDeque<(Color32, Hsva)>);

impl PopupColors {
    pub(in crate::gpui_frontend) fn project(&self, [r, g, b, a]: [u8; 4]) -> Hsva {
        let key = Color32::from_rgba_unmultiplied(r, g, b, a);
        self.0
            .iter()
            .find(|(color, _)| *color == key)
            .map_or_else(|| Hsva::from(key), |(_, hsv)| *hsv)
    }

    pub(in crate::gpui_frontend) fn picked(&mut self, hsva: Hsva) -> [u8; 4] {
        self.select(hsva).to_array()
    }

    pub(in crate::gpui_frontend) fn select(&mut self, hsva: Hsva) -> Color32 {
        let key = Color32::from(hsva);
        self.0.retain(|(color, _)| *color != key);
        self.0.push_front((key, hsva));
        self.0.truncate(32);
        key
    }
}
