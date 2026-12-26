//! Pane geometry for the outer Source/Preview and inner Inspector/Canvas splits.

pub(super) const DIVIDER_WIDTH: f32 = 8.0;
pub(super) const STACKED_CANVAS_MIN_HEIGHT: f32 = 300.0;

/// Visibility changes retire old toolbar actions without changing the split ratio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VisualInspectorVisibility {
    open: bool,
    generation: u64,
}

impl Default for VisualInspectorVisibility {
    fn default() -> Self { Self { open: true, generation: 0 } }
}

impl VisualInspectorVisibility {
    pub(super) fn is_open(self) -> bool { self.open }

    pub(super) fn toggle_from(&mut self, expected: Self) -> bool {
        if *self != expected { return false; }
        self.open = !self.open;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub(super) fn reveal(&mut self) -> bool {
        if self.open { return false; }
        self.toggle_from(*self)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SplitSpec {
    SourcePreview,
    InspectorCanvas,
    VisualProperties,
}

impl SplitSpec {
    fn limits(self, width: f32) -> (f32, f32, f32, f32) {
        match self {
            Self::SourcePreview => (860.0, 280.0, 340.0, 0.42),
            Self::InspectorCanvas => (460.0, 180.0, 220.0, 0.38),
            Self::VisualProperties => (0.0, (width - DIVIDER_WIDTH - 340.0).max(120.0), 240.0, 0.66),
        }
    }

    fn validated_ratio(self, ratio: f32, width: f32) -> f32 {
        let (_, first_min, second_min, default_ratio) = self.limits(width);
        let content = width - DIVIDER_WIDTH;
        if !width.is_finite() || content < first_min + second_min { return default_ratio; }
        let ratio = if ratio.is_finite() { ratio } else { default_ratio };
        let minimum = first_min / content;
        ratio.clamp(minimum, (1.0 - second_min / content).max(minimum))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Panes {
    pub(super) width: f32,
    pub(super) source: f32,
    pub(super) divider: f32,
    pub(super) preview: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Layout {
    Stacked,
    Wide(Panes),
}

fn panes(width: f32, ratio: f32) -> Panes {
    let content = (width - DIVIDER_WIDTH).max(0.0);
    Panes {
        width,
        source: content * ratio,
        divider: width.min(DIVIDER_WIDTH),
        preview: content * (1.0 - ratio),
    }
}

struct Capture<Owner> {
    owner: Owner,
    width: f32,
    content_left: f32,
    press_x: f32,
    moved: bool,
    ratio: f32,
}

/// The owner is an application receipt. The caller checks it before moving or
/// releasing the divider. A canceled capture leaves the committed ratio intact.
pub(super) struct SourceSplit<Owner> {
    spec: SplitSpec,
    ratio: f32,
    capture: Option<Capture<Owner>>,
}

impl<Owner> Default for SourceSplit<Owner> {
    fn default() -> Self {
        Self::new(SplitSpec::SourcePreview)
    }
}

impl<Owner> SourceSplit<Owner> {
    pub(super) fn new(spec: SplitSpec) -> Self {
        Self { spec, ratio: spec.limits(0.0).3, capture: None }
    }

    /// Wide layouts adopt the stock minimum widths. Stacked layouts retain the
    /// last wide ratio and retire any divider capture.
    pub(super) fn layout(&mut self, width: f32) -> Layout {
        if !width.is_finite() || width < self.spec.limits(width).0 {
            self.cancel();
            return Layout::Stacked;
        }
        if self.capture.as_ref().is_some_and(|capture| capture.width != width) {
            self.cancel();
        }
        let ratio = self.spec.validated_ratio(self.ratio, width);
        if self.spec != SplitSpec::VisualProperties { self.ratio = ratio; }
        Layout::Wide(panes(width, self.capture.as_ref().map_or(ratio, |capture| capture.ratio)))
    }

    /// Start only from the current painted divider. `splitter_left` is its
    /// window-space left edge. The caller admits the primary press and owner.
    pub(super) fn begin(&mut self, owner: Owner, painted: Panes, splitter_left: f32, press_x: f32) -> bool {
        if self.capture.is_some() || !splitter_left.is_finite() || !painted.width.is_finite()
            || !press_x.is_finite() || press_x < splitter_left || press_x > splitter_left + DIVIDER_WIDTH
            || painted.width <= DIVIDER_WIDTH || painted.width < self.spec.limits(painted.width).0
            || painted != panes(painted.width, self.spec.validated_ratio(self.ratio, painted.width))
        {
            return false;
        }
        let content_left = splitter_left - painted.source;
        if !content_left.is_finite() { return false; }
        let ratio = self.spec.validated_ratio(self.ratio, painted.width);
        self.capture = Some(Capture { owner, width: painted.width, content_left, press_x, moved: false,
            ratio });
        true
    }

    pub(super) fn owner(&self) -> Option<&Owner> {
        self.capture.as_ref().map(|capture| &capture.owner)
    }

    /// `owner_current` covers the original host, mount and interaction state.
    /// The width must still match the painted geometry that admitted the press.
    pub(super) fn move_to(&mut self, width: f32, pointer_x: f32, owner_current: bool) -> bool {
        let Some(capture) = self.capture.as_mut() else { return false; };
        if !owner_current || width != capture.width || !pointer_x.is_finite() {
            self.cancel();
            return false;
        }
        if !capture.moved && pointer_x == capture.press_x { return true; }
        capture.moved = true;
        let ratio = (pointer_x - capture.content_left) / (width - DIVIDER_WIDTH);
        if !ratio.is_finite() {
            self.cancel();
            return false;
        }
        capture.ratio = self.spec.validated_ratio(ratio, width);
        true
    }

    /// Apply the release position before committing. A stale release cancels.
    pub(super) fn finish(&mut self, width: f32, pointer_x: f32, owner_current: bool) -> bool {
        if !self.move_to(width, pointer_x, owner_current) { return false; }
        let Some(capture) = self.capture.take() else { return false; };
        if !capture.moved { return false; }
        let changed = self.ratio != capture.ratio;
        self.ratio = capture.ratio;
        changed
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.capture.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE_MIN: f32 = 280.0;
    const PREVIEW_MIN: f32 = 340.0;
    const DEFAULT_RATIO: f32 = 0.42;

    fn wide(split: &mut SourceSplit<u64>, width: f32) -> Panes {
        let Layout::Wide(panes) = split.layout(width) else { panic!("expected wide layout"); };
        panes
    }

    fn close(a: f32, b: f32) -> bool { (a - b).abs() < 0.001 }

    #[::core::prelude::v1::test]
    fn threshold_and_stock_widths_preserve_the_ratio_when_stacked() {
        let mut split = SourceSplit::<u64>::default();
        assert_eq!(split.layout(859.99), Layout::Stacked);
        let initial = wide(&mut split, 860.0);
        assert_eq!(initial.divider, 8.0);
        assert!(close(initial.source, 852.0 * 0.42));
        assert!(close(initial.source + initial.divider + initial.preview, 860.0));
        let left = 20.0 + initial.source;
        assert!(split.begin(1, initial, left, left + 4.0));
        assert!(split.finish(860.0, 20.0 + 600.0, true));
        let adjusted = wide(&mut split, 860.0);
        assert!(close(adjusted.preview, PREVIEW_MIN));
        assert_eq!(split.layout(700.0), Layout::Stacked);
        let restored = wide(&mut split, 860.0);
        assert_eq!(restored, adjusted);
    }

    #[::core::prelude::v1::test]
    fn divider_uses_window_coordinates_and_clamps_both_panes() {
        let mut split = SourceSplit::<u64>::default();
        let initial = wide(&mut split, 1000.0);
        let divider = 50.0 + initial.source;
        assert!(split.begin(7, initial, divider, divider + 4.0));
        assert!(!split.finish(1000.0, divider + 4.0, true));
        assert_eq!(wide(&mut split, 1000.0), initial);
        assert!(split.begin(7, initial, divider, divider + 4.0));
        assert_eq!(split.owner(), Some(&7));
        assert!(split.move_to(1000.0, 51.0, true));
        let left = wide(&mut split, 1000.0);
        assert!(close(left.source, SOURCE_MIN));
        assert!(split.move_to(1000.0, 1100.0, true));
        let right = wide(&mut split, 1000.0);
        assert!(close(right.preview, PREVIEW_MIN));
        assert!(split.finish(1000.0, 550.0, true));
        let committed = wide(&mut split, 1000.0);
        assert!(close(committed.source, 500.0));
        assert_eq!(split.owner(), None);
    }

    #[::core::prelude::v1::test]
    fn stale_geometry_owner_and_invalid_input_cancel_without_committing() {
        let mut split = SourceSplit::<u64>::default();
        let initial = wide(&mut split, 1000.0);
        let mut stale = initial;
        stale.source += 1.0;
        assert!(!split.begin(1, stale, 400.0, 404.0));
        assert!(!split.begin(1, initial, f32::NAN, 404.0));
        assert!(!split.begin(1, initial, 400.0, 410.0));
        let divider = 50.0 + initial.source;
        for (width, pointer, current) in [(1000.0, 500.0, false), (999.0, 500.0, true), (1000.0, f32::NAN, true)] {
            assert!(split.begin(1, initial, divider, divider + 4.0));
            assert!(split.move_to(1000.0, 600.0, true));
            assert!(!split.finish(width, pointer, current));
            assert_eq!(wide(&mut split, 1000.0), initial);
        }
        assert!(split.begin(1, initial, divider, divider + 4.0));
        assert_eq!(split.layout(f32::NAN), Layout::Stacked);
        assert_eq!(split.owner(), None);
        assert_eq!(wide(&mut split, 1000.0), initial);
    }

    #[::core::prelude::v1::test]
    fn ratio_validation_matches_stock_fallback_and_minima() {
        let validate = |ratio, width| SplitSpec::SourcePreview.validated_ratio(ratio, width);
        assert_eq!(validate(f32::NAN, 1000.0), DEFAULT_RATIO);
        assert_eq!(validate(f32::INFINITY, 1000.0), DEFAULT_RATIO);
        assert_eq!(validate(0.2, 500.0), DEFAULT_RATIO);
        assert_eq!(validate(0.2, f32::INFINITY), DEFAULT_RATIO);
        assert_eq!(validate(-10.0, 1000.0), SOURCE_MIN / 992.0);
        assert_eq!(validate(10.0, 1000.0), 1.0 - PREVIEW_MIN / 992.0);
    }

    #[::core::prelude::v1::test]
    fn inspector_has_independent_threshold_ratio_and_minima() {
        let mut outer = SourceSplit::<u64>::default();
        let mut inner = SourceSplit::<u64>::new(SplitSpec::InspectorCanvas);
        assert_eq!(inner.layout(459.99), Layout::Stacked);
        let Layout::Wide(initial) = inner.layout(460.0) else { panic!("expected wide inspector"); };
        assert!(close(initial.source, 180.0));
        assert!(inner.begin(1, initial, initial.source, initial.source + 4.0));
        assert!(inner.finish(460.0, 1000.0, true));
        let Layout::Wide(adjusted) = inner.layout(460.0) else { panic!("expected wide inspector"); };
        assert!(close(adjusted.preview, 220.0));
        assert_eq!(inner.layout(400.0), Layout::Stacked);
        assert_eq!(inner.layout(460.0), Layout::Wide(adjusted));
        let Layout::Wide(outer_panes) = outer.layout(1000.0) else { panic!("expected wide source"); };
        assert!(close(outer_panes.source, 992.0 * DEFAULT_RATIO));
        assert_eq!(SplitSpec::InspectorCanvas.validated_ratio(-1.0, 1000.0), 180.0 / 992.0);
    }

    #[::core::prelude::v1::test]
    fn visual_split_stays_side_by_side_and_retains_the_canvas_fraction() {
        let mut split = SourceSplit::<u64>::new(SplitSpec::VisualProperties);
        let initial = wide(&mut split, 1000.0);
        assert!(close(initial.source, 992.0 * 0.66));
        assert_eq!(initial.divider, 8.0);
        assert!(initial.preview >= 240.0 && initial.preview <= 340.0);

        let narrow = wide(&mut split, 400.0);
        assert!(close(narrow.preview, 240.0));
        assert!(narrow.source >= 120.0);
        assert!(split.begin(1, narrow, narrow.source, narrow.source + 4.0));
        assert!(!split.finish(400.0, narrow.source + 4.0, true));
        assert_eq!(wide(&mut split, 1000.0), initial);

        let divider = 50.0 + initial.source;
        assert!(split.begin(2, initial, divider, divider + 4.0));
        assert!(split.finish(1000.0, 760.0, true));
        let changed = wide(&mut split, 1000.0);
        assert!(close(changed.source, 710.0));
        assert!(close(changed.preview, 282.0));
        assert!(wide(&mut split, 500.0).preview >= 239.99);
        assert_eq!(wide(&mut split, 1000.0), changed);
    }

    #[::core::prelude::v1::test]
    fn visual_split_handles_infeasible_width_and_canceled_capture_without_changing_ratio() {
        let mut split = SourceSplit::<u64>::new(SplitSpec::VisualProperties);
        let initial = wide(&mut split, 1000.0);
        let tiny = wide(&mut split, 300.0);
        assert!(close(tiny.source, 292.0 * 0.66));
        assert!(split.begin(1, initial, initial.source, initial.source + 4.0));
        assert!(split.move_to(1000.0, 730.0, true));
        assert!(!split.finish(1000.0, 740.0, false));
        assert_eq!(wide(&mut split, 1000.0), initial);
        assert_eq!(wide(&mut split, 4.0).divider, 4.0);
    }

    #[::core::prelude::v1::test]
    fn visual_inspector_hide_and_reveal_retire_stale_actions_without_resetting_width() {
        let mut split = SourceSplit::<u64>::new(SplitSpec::VisualProperties);
        let initial = wide(&mut split, 1000.0);
        assert!(split.begin(1, initial, initial.source, initial.source + 4.0));
        assert!(split.finish(1000.0, 710.0, true));
        let adjusted = wide(&mut split, 1000.0);
        let mut visibility = VisualInspectorVisibility::default();
        let old = visibility;
        assert!(visibility.toggle_from(old));
        assert!(!visibility.is_open());
        assert!(!visibility.toggle_from(old));
        assert!(visibility.reveal());
        assert!(visibility.is_open());
        assert!(!visibility.toggle_from(old));
        assert!(!visibility.reveal());
        assert_eq!(wide(&mut split, 1000.0), adjusted);
    }
}
