//! Calculation Pad pane measurements and stock splitter geometry.
use super::*;

const SPLITTER_SIZE: f32 = 8.0;
const STACK_AT: f32 = 680.0;
const WIDE_MINIMUM: f32 = 220.0;
const STACKED_MINIMUM: f32 = 120.0;
const STACKED_MINIMUM_TOTAL: f32 = 248.0;
const HEADING_AND_SPACING: f32 = 24.0;
const WIDE_INITIAL_EDITOR_HEIGHT: f32 = 248.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Axis {
    Wide,
    Stacked,
}

impl Axis {
    pub(super) fn default_ratio(self) -> f32 {
        match self {
            Self::Wide => 0.50,
            Self::Stacked => 0.48,
        }
    }

    fn minimum(self) -> f32 {
        match self {
            Self::Wide => WIDE_MINIMUM,
            Self::Stacked => STACKED_MINIMUM,
        }
    }

    pub(super) fn coordinate(self, position: Point<Pixels>) -> f32 {
        f32::from(match self {
            Self::Wide => position.x,
            Self::Stacked => position.y,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Measurement {
    pub width: f32,
    pub height: f32,
}

impl Measurement {
    pub(super) fn axis(self) -> Axis {
        if self.width >= STACK_AT {
            Axis::Wide
        } else {
            Axis::Stacked
        }
    }

    fn total(self) -> f32 {
        match self.axis() {
            Axis::Wide => self.width,
            Axis::Stacked => self.height.max(STACKED_MINIMUM_TOTAL),
        }
    }

    fn content(self) -> f32 {
        (self.total() - SPLITTER_SIZE).max(self.axis().minimum() * 2.0)
    }

    pub(super) fn ratio(self, ratio: f32) -> f32 {
        let axis = self.axis();
        let ratio = if ratio.is_finite() {
            ratio
        } else {
            axis.default_ratio()
        };
        let lower = (axis.minimum() / self.content()).max(0.05);
        ratio.clamp(lower, 1.0 - lower)
    }

    pub(super) fn measure_panes(
        self,
        ratio: f32,
        source_lines: usize,
        completion: bool,
        hint: bool,
    ) -> Panes {
        let axis = self.axis();
        let ratio = self.ratio(ratio);
        let source = self.content() * ratio;
        let results = self.content() * (1.0 - ratio);
        let reserved = if completion { 72.0 } else { 0.0 } + if hint { 22.0 } else { 0.0 };
        let preferred = WIDE_INITIAL_EDITOR_HEIGHT + source_lines.saturating_sub(12) as f32 * 20.0;
        match axis {
            Axis::Wide => {
                let source_height = (self.height - HEADING_AND_SPACING - reserved)
                    .max(35.0)
                    .min(preferred);
                Panes {
                    axis,
                    source,
                    results,
                    source_height,
                    results_height: (self.height - HEADING_AND_SPACING).max(70.0),
                    grip_length: (source_height + HEADING_AND_SPACING + reserved).max(80.0),
                }
            }
            Axis::Stacked => Panes {
                axis,
                source: self.width,
                results: self.width,
                source_height: ((source - 31.0).max(70.0) - reserved).max(35.0),
                results_height: (results - 36.0).max(70.0),
                grip_length: self.width,
            },
        }
    }
}

pub(super) struct Panes {
    pub axis: Axis,
    pub source: f32,
    pub results: f32,
    pub source_height: f32,
    pub results_height: f32,
    pub grip_length: f32,
}

impl Panes {
    pub(super) fn grip_size(&self) -> Size<Pixels> {
        match self.axis {
            Axis::Wide => size(px(SPLITTER_SIZE), px(self.grip_length)),
            Axis::Stacked => size(px(self.grip_length), px(SPLITTER_SIZE)),
        }
    }
}

pub(super) struct Drag {
    pub host: HostAuthorityReceipt,
    pub measurement: Measurement,
    pub start_ratio: f32,
    pub ratio: f32,
    origin: f32,
}

impl Drag {
    pub(super) fn new(
        host: HostAuthorityReceipt,
        measurement: Measurement,
        ratio: f32,
        position: Point<Pixels>,
    ) -> Self {
        let ratio = measurement.ratio(ratio);
        Self {
            host,
            measurement,
            start_ratio: ratio,
            ratio,
            origin: measurement.axis().coordinate(position),
        }
    }

    pub(super) fn move_to(&mut self, position: Point<Pixels>) {
        let delta = self.measurement.axis().coordinate(position) - self.origin;
        self.ratio = self
            .measurement
            .ratio(self.start_ratio + delta / self.measurement.content());
    }
}

// Store each axis independently. A preview belongs to one geometry and host.
use multi_launcher::settings::{
    CalculationPadSplitAxis, CalculationPadSplitError, CalculationPadSplitSnapshot,
};

impl Axis {
    fn persisted(self) -> CalculationPadSplitAxis {
        match self {
            Self::Wide => CalculationPadSplitAxis::Wide,
            Self::Stacked => CalculationPadSplitAxis::Stacked,
        }
    }
}

#[derive(Default)]
struct Preference {
    baseline: Option<CalculationPadSplitSnapshot>,
    loading: bool,
    pending: Option<f32>,
    problem: Option<String>,
    lease: Option<Arc<AtomicBool>>,
    activation: Option<Subscription>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) measurement: Option<Measurement>,
    pub(super) drag: Option<Drag>,
    drag_activation: Option<Subscription>,
    wide: Preference,
    stacked: Preference,
}

impl State {
    fn preference(&self, axis: Axis) -> &Preference {
        match axis {
            Axis::Wide => &self.wide,
            Axis::Stacked => &self.stacked,
        }
    }

    fn preference_mut(&mut self, axis: Axis) -> &mut Preference {
        match axis {
            Axis::Wide => &mut self.wide,
            Axis::Stacked => &mut self.stacked,
        }
    }

    pub(super) fn ratio(&self, axis: Axis) -> f32 {
        let preference = self.preference(axis);
        self.drag
            .as_ref()
            .filter(|drag| drag.measurement.axis() == axis)
            .map(|drag| drag.ratio)
            .or(preference.pending)
            .or_else(|| preference.baseline.as_ref().map(|snapshot| snapshot.ratio))
            .unwrap_or_else(|| axis.default_ratio())
    }

    pub(super) fn cancel_drag(&mut self) -> Option<Drag> {
        self.drag_activation = None;
        self.drag.take()
    }

    pub(super) fn reset_geometry(&mut self) {
        self.cancel_drag();
        self.measurement = None;
    }

    pub(super) fn saving(&self) -> bool {
        self.wide.pending.is_some() || self.stacked.pending.is_some()
    }

    pub(super) fn problem(&self, axis: Axis) -> Option<&str> {
        self.preference(axis).problem.as_deref()
    }
}

pub(super) fn inline_card(cx: &App) -> Div {
    let metrics = appearance::current(cx).metrics;
    div()
        .flex()
        .flex_col()
        .gap(px(metrics.item_spacing_y))
        .p(px(metrics.panel_padding))
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(4.0))
}

impl CalculationPadView {
    pub(super) fn render_source_frame(&self, cx: &App) -> impl IntoElement + use<> {
        let editor = self.editor.clone();
        let palette = appearance::current(cx).palette;
        let idle = appearance::to_hsla(palette.control_border);
        let focused = appearance::to_hsla(palette.selection_border);
        canvas(
            |_, _, _| (),
            move |mut bounds, _, window, cx| {
                let state = editor.read(cx);
                if let Some(gutter) = state
                    .line_number_gutter_width()
                    .filter(|width| *width > px(0.0))
                {
                    let inset = (state.input_bounds().left() - bounds.left() + gutter - px(4.0))
                        .clamp(px(0.0), bounds.size.width);
                    bounds.origin.x += inset;
                    bounds.size.width -= inset;
                }
                let stroke = if editor.focus_handle(cx).is_focused(window) {
                    focused
                } else {
                    idle
                };
                window.paint_quad(gpui::quad(
                    bounds,
                    px(4.0),
                    gpui::transparent_black(),
                    px(1.0),
                    stroke,
                    gpui::BorderStyle::Solid,
                ));
            },
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn split_fallback(&self, window: &Window) -> Measurement {
        let viewport = window.viewport_size();
        let body = self.floating_body_scroll.bounds().size;
        let size = if self.presentation == calculation_pad_host::Presentation::Attached
            && body.width > px(0.0)
        {
            body
        } else {
            viewport
        };
        Measurement {
            width: (f32::from(size.width) - 18.0).max(0.0),
            height: (f32::from(size.height) - 84.0).max(0.0),
        }
    }

    pub(super) fn render_split_measurement(&self, cx: &mut Context<Self>) -> Div {
        let view = cx.entity().downgrade();
        let mount = self.mount.clone();
        let window_id = self.host.window_id();
        let presentation_epoch = self.presentation_epoch;
        let body = self.floating_body_scroll.clone();
        let attached = self.presentation == calculation_pad_host::Presentation::Attached;
        let previous = self.split.measurement;
        div().absolute().inset_0().child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, cx| {
                    let scroll_bounds = body.bounds();
                    let available = if attached && scroll_bounds.size.height > px(0.0) {
                        scroll_bounds.size.height
                            - (bounds.origin.y - scroll_bounds.origin.y - body.offset().y)
                    } else {
                        window.viewport_size().height - bounds.origin.y
                    };
                    let measurement = Measurement {
                        width: f32::from(bounds.size.width).max(0.0),
                        height: (f32::from(available) - 9.0).max(0.0),
                    };
                    if previous == Some(measurement) {
                        return;
                    }
                    window.defer(cx, move |_, cx| {
                        let _ = view.update(cx, |view, cx| {
                            if view.open
                                && mount.is_current()
                                && mount.matches(&view.mount)
                                && view.host.window_id() == window_id
                                && view.presentation_epoch == presentation_epoch
                                && view.split.measurement != Some(measurement)
                            {
                                view.split.cancel_drag();
                                view.split.measurement = Some(measurement);
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(super) fn render_split_grip(
        &self,
        panes: &Panes,
        measurement: Measurement,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let axis = panes.axis;
        let preference = self.split.preference(axis);
        let enabled = !blocked
            && !preference.loading
            && preference.pending.is_none()
            && preference.baseline.is_some();
        let size = panes.grip_size();
        let position = if axis == Axis::Wide {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        };
        let palette = appearance::current(cx).palette;
        let idle_fill = appearance::to_hsla(palette.control_fill);
        let hover_fill = appearance::to_hsla(palette.control_hover_fill);
        let active_fill = appearance::to_hsla(palette.control_active_fill);
        let active = self.split.drag.is_some();
        let weak = cx.entity().downgrade();
        div()
            .id("calculation-pad-splitter")
            .relative()
            .w(size.width)
            .h(size.height)
            .flex_shrink_0()
            .rounded(px(2.0))
            .bg(if active { active_fill } else { idle_fill })
            .when(enabled, |grip| grip.cursor(position))
            .when(enabled && !active, |grip| {
                grip.hover(move |grip| grip.bg(hover_fill))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if !enabled
                        || view.split.measurement != Some(measurement)
                        || !view.parent_actions_available(window, cx)
                    {
                        return;
                    }
                    let Some(host) = view.host_authority_receipt() else {
                        return;
                    };
                    if !view.host_authority_is_current(&host, window, cx) {
                        return;
                    }
                    let ratio = view.split.ratio(axis);
                    view.split.drag = Some(Drag::new(host, measurement, ratio, event.position));
                    view.split.drag_activation =
                        Some(cx.observe_window_activation(window, |view, window, cx| {
                            if !window.is_window_active() && view.split.cancel_drag().is_some() {
                                cx.notify();
                            }
                        }));
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        let moving = weak.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = moving.update(cx, |view, cx| {
                                    if event.pressed_button == Some(MouseButton::Left) {
                                        view.move_split(event.position, window, cx);
                                    } else if view.split.cancel_drag().is_some() {
                                        cx.notify();
                                    }
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                let _ = weak.update(cx, |view, cx| {
                                    view.move_split(event.position, window, cx);
                                    if let Some(drag) = view.split.cancel_drag() {
                                        if (drag.ratio - drag.start_ratio).abs() > f32::EPSILON {
                                            view.save_split(drag, window, cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    fn move_split(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.split.drag.as_ref() else {
            return;
        };
        if self.split.measurement != Some(drag.measurement)
            || !self.parent_actions_available(window, cx)
            || !self.host_authority_is_current(&drag.host, window, cx)
        {
            self.split.cancel_drag();
            cx.notify();
        } else if let Some(drag) = self.split.drag.as_mut() {
            drag.move_to(position);
            cx.notify();
        }
    }

    pub(super) fn load_split_if_missing(&mut self, axis: Axis, cx: &mut Context<Self>) {
        let owner = self.split.preference(axis);
        if !self.open
            || self.transition_pending
            || owner.loading
            || owner.baseline.is_some()
            || owner.pending.is_some()
            || owner.problem.is_some()
        {
            return;
        }
        self.load_split(axis, cx);
    }

    fn load_split(&mut self, axis: Axis, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_split_read(root.settings_path.clone(), axis.persisted())
            {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.split.preference_mut(axis).problem = Some(error);
                    return;
                }
            }
        };
        self.split.preference_mut(axis).loading = true;
        let mount = self.mount.clone();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                let same_mount = mount.matches(&view.mount) && mount.is_current();
                let owner = view.split.preference_mut(axis);
                owner.loading = false;
                if same_mount {
                    match result {
                        Ok(Ok(snapshot)) => {
                            owner.baseline = Some(snapshot);
                            owner.problem = None;
                        }
                        Ok(Err(error)) => owner.problem = Some(error.to_string()),
                        Err(error) => {
                            owner.problem =
                                Some(format!("Could not read the Pad splitter: {error}"))
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_split(&mut self, drag: Drag, window: &mut Window, cx: &mut Context<Self>) {
        let axis = drag.measurement.axis();
        let desired = drag.ratio;
        let Some(baseline) = self.split.preference(axis).baseline.clone() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };
        let lease = Arc::new(AtomicBool::new(true));
        let worker_lease = lease.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let host = drag.host.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_lease.load(Ordering::Acquire) && host.worker_current(&visibility, &admission)
        });
        let owner = self.split.preference_mut(axis);
        let (receiver, token) =
            match workers.begin_calculation_pad_split_save(path, baseline, desired, current) {
                Ok(operation) => operation,
                Err(error) => {
                    owner.problem = Some(error);
                    return;
                }
            };
        let activation = lease.clone();
        owner.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation.store(false, Ordering::Release);
            }
        }));
        owner.lease = Some(lease.clone());
        owner.pending = Some(desired);
        owner.problem = None;
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                let owner = view.split.preference_mut(axis);
                if !owner
                    .lease
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &lease))
                {
                    return;
                }
                owner.pending = None;
                owner.lease = None;
                owner.activation = None;
                let reload = match result {
                    Ok(Ok(ack)) => {
                        owner.baseline = Some(ack.snapshot);
                        false
                    }
                    Ok(Err(CalculationPadSplitError::Canceled)) => false,
                    Ok(Err(error)) => {
                        let reload = matches!(
                            error,
                            CalculationPadSplitError::Conflict
                                | CalculationPadSplitError::CommittedUnverified(_)
                        );
                        owner.problem = Some(error.to_string());
                        reload
                    }
                    Err(error) => {
                        owner.problem = Some(format!("Could not verify the Pad splitter: {error}"));
                        true
                    }
                };
                if reload {
                    owner.baseline = None;
                    view.load_split(axis, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Axis, Measurement};

    #[test]
    fn pad_split_switches_at_stock_breakpoint_and_preserves_the_grip() {
        let wide = Measurement {
            width: 680.0,
            height: 540.0,
        };
        let panes = wide.measure_panes(0.50, 1, false, false);
        assert_eq!(panes.axis, Axis::Wide);
        assert_eq!(panes.source + panes.results + 8.0, wide.width);
        assert_eq!(panes.source_height, 248.0);

        let stacked = Measurement {
            width: 679.0,
            height: 540.0,
        };
        let panes = stacked.measure_panes(0.48, 1, false, false);
        assert_eq!(panes.axis, Axis::Stacked);
        assert_eq!(panes.source, stacked.width);
    }

    #[test]
    fn pad_split_clamps_pane_minima_and_reserves_popup_height() {
        let wide = Measurement {
            width: 700.0,
            height: 240.0,
        };
        let ordinary = wide.measure_panes(0.95, 1, false, false);
        assert!(ordinary.results >= 219.99);
        let completion = wide.measure_panes(0.95, 1, true, false);
        assert_eq!(ordinary.source_height - completion.source_height, 72.0);
    }
}
