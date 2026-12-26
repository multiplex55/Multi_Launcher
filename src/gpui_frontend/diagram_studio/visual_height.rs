//! Visual canvas height and its independently measured, scrollable workspace slot.
use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use std::cell::Cell;

const MIN_RATIO: f32 = 0.5;
const MAX_RATIO: f32 = 2.0;
const BODY_GAP: f32 = 8.0;

fn valid_ratio(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(MIN_RATIO, MAX_RATIO))
}

fn canvas_height(slot: f32, ratio: f32) -> f32 {
    if !slot.is_finite() { return 340.0; }
    let remaining = (slot - BODY_GAP).max(180.0);
    (remaining * valid_ratio(ratio).unwrap_or(1.0)).max(180.0)
}

#[derive(Clone)]
struct HeightBasis {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    revision: u64,
}

impl HeightBasis {
    fn for_studio(studio: &DiagramStudio) -> Option<Self> {
        Some(Self { mount: studio.mount.clone(), host: studio.host.window_id(), native: studio.native,
            identity: studio.identity.clone(), revision: studio.document.as_ref()?.visual_revision()? })
    }

    fn current(&self, studio: &DiagramStudio, window: &Window) -> bool {
        self.mount.is_current() && self.mount.matches(&studio.mount) && self.host == studio.host.window_id()
            && self.host == window.window_handle().window_id() && self.native == studio.native
            && self.identity == studio.identity && studio.open && !studio.rehosting
            && studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == Some(self.revision)
    }
}

struct HeightSlider {
    basis: HeightBasis,
    state: Entity<SliderState>,
    _subscription: Subscription,
}

pub(super) struct VisualHeight {
    ratio: f32,
    slot_height: Option<f32>,
    measure_nonce: Rc<Cell<u64>>,
    slider: Option<HeightSlider>,
}

impl Default for VisualHeight {
    fn default() -> Self {
        Self { ratio: 1.0, slot_height: None, measure_nonce: Rc::default(), slider: None }
    }
}

impl DiagramStudio {
    pub(super) fn retire_visual_height(&mut self) {
        self.visual_height.slider = None;
        self.visual_height.slot_height = None;
        let nonce = &self.visual_height.measure_nonce;
        nonce.set(nonce.get().wrapping_add(1));
    }

    pub(super) fn bind_visual_height(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(basis) = HeightBasis::for_studio(self) else {
            if self.visual_height.slider.is_some() { self.retire_visual_height(); }
            return;
        };
        if self.visual_height.slider.as_ref().is_some_and(|slider| slider.basis.current(self, window)) { return; }
        let changed_host = self.visual_height.slider.as_ref().is_some_and(|slider| {
            !slider.basis.mount.matches(&basis.mount) || slider.basis.host != basis.host || slider.basis.native != basis.native
        });
        if changed_host { self.retire_visual_height(); }
        let nonce = &self.visual_height.measure_nonce;
        nonce.set(nonce.get().wrapping_add(1));
        let ratio = self.visual_height.ratio;
        let state = cx.new(|_| SliderState::new().min(MIN_RATIO).max(MAX_RATIO).step(0.01).default_value(ratio));
        let event_basis = basis.clone();
        let subscription = cx.subscribe_in(&state, window, move |studio, state, event: &SliderEvent, window, cx| {
            let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
            if studio.visual_height.slider.as_ref().is_none_or(|slider| slider.state != *state) { return; }
            let current = event_basis.current(studio, window) && !studio.busy() && !studio.pending()
                && !window.has_active_prompt() && studio.input_owner_current(window, cx)
                && !studio.source_split_active() && !studio.editor_camera.structural_capture_active()
                && studio.visual_inspector_ready(cx);
            if let Some(value) = current.then(|| valid_ratio(*value)).flatten() {
                if studio.visual_height.ratio != value { studio.visual_height.ratio = value; cx.notify(); }
            } else {
                let ratio = studio.visual_height.ratio;
                state.update(cx, |slider, cx| slider.set_value(ratio, window, cx));
            }
        });
        self.visual_height.slider = Some(HeightSlider { basis, state, _subscription: subscription });
    }

    pub(super) fn visual_height_control(&self, locked: bool, cx: &App) -> Option<impl IntoElement> {
        let slider = self.visual_height.slider.as_ref()?;
        let disabled = locked || self.source_split_active() || self.editor_camera.structural_capture_active()
            || !self.visual_inspector_ready(cx);
        Some(div().flex().items_center().gap_1().child(Label::new("Canvas height"))
            .child(Slider::new(&slider.state).accessibility_label("Canvas height").disabled(disabled).w(px(150.)).h(px(24.)))
            .child(Label::new(format!("{:.2}×", self.visual_height.ratio))))
    }

    pub(super) fn visual_body_height(&self) -> f32 {
        canvas_height(self.visual_height.slot_height.unwrap_or(f32::NAN), self.visual_height.ratio)
    }

    /// Measure the flex-allocated slot outside the scrollable content so changing
    /// the body height cannot feed back into the next measurement.
    pub(super) fn visual_height_slot(&self, body: impl IntoElement, cx: &Context<Self>) -> impl IntoElement {
        let Some(slider) = self.visual_height.slider.as_ref() else { return div().flex_1().child(body).into_any_element(); };
        let basis = slider.basis.clone();
        let owner = cx.weak_entity();
        let nonce = self.visual_height.measure_nonce.clone();
        let previous = self.visual_height.slot_height;
        let measure = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let height = f32::from(bounds.size.height);
            let serial = nonce.get().wrapping_add(1);
            nonce.set(serial);
            if previous == Some(height) { return; }
            let nonce = nonce.clone();
            window.defer(app, move |window, app| {
                let _ = owner.update(app, |studio, cx| {
                    if nonce.get() != serial || !basis.current(studio, window) { return; }
                    if studio.visual_height.slot_height != Some(height) {
                        studio.visual_height.slot_height = Some(height);
                        cx.notify();
                    }
                });
            });
        }).absolute().inset_0();
        div().relative().flex_1().min_h_0().min_w_0()
            .child(div().id("diagram-visual-height-scroll").size_full().flex().flex_col().overflow_y_scroll()
                .child(div().h(px(BODY_GAP)).flex_shrink_0()).child(body))
            .child(measure).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn body_height_scales_from_the_unscaled_slot_and_respects_minimum_and_fallback() {
        assert_eq!(canvas_height(508.0, 1.0), 500.0);
        assert_eq!(canvas_height(508.0, 0.5), 250.0);
        assert_eq!(canvas_height(508.0, 2.0), 1000.0);
        assert_eq!(canvas_height(108.0, 0.5), 180.0);
        assert_eq!(canvas_height(f32::NAN, 2.0), 340.0);
        assert_eq!(canvas_height(f32::INFINITY, 1.0), 340.0);
        assert_eq!(valid_ratio(f32::NAN), None);
        assert_eq!(valid_ratio(-1.0), Some(0.5));
        assert_eq!(valid_ratio(9.0), Some(2.0));
    }
}
