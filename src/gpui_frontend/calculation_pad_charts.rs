//! Retained Calculation Pad charts companion.
use super::*;
#[path = "calculation_pad_charts_jump.rs"]
mod chart_jump;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::calculation_pad::chart_adapter::{self, ChartRuntime, ChartStamp};
use multi_launcher::calculation_pad::{
    self, ChartAxisBounds, ChartAxisOptions, ChartAxisScale, ChartAxisTicks, ChartDefinition, ChartFiniteValue,
    ChartKind, ChartLegendPlacement, ChartLineStyle, ChartMarkerStyle, ChartReferenceAxis,
    ChartReferenceLine, ChartReferenceValue, ChartScene, ChartSeriesKey, ChartSeriesStyle,
    ChartSource, ChartVectorReference, ChartView, DistributionBins, DistributionDefinition,
    DistributionScale, ScenePrimitive,
};
const KEY: FloatingWindowKey = FloatingWindowKey::CalculationCharts;
const TITLE: &str = "Charts";
const COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 258.,
    height: ATTACHED_TITLE_HEIGHT,
};
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 700.,
    height: 560.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 280.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 4096.,
    height: 4096.,
};
const STALE: &str = "The Pad changed. Review the current chart.";
const MAX_SELECTED_SERIES: usize = 8;
const MAX_REFERENCES: usize = 16;
const STYLE_FIELD_START: usize = 12;
const STYLE_FIELD_COUNT: usize = 6;
const MAX_STYLE_SOURCES: usize = MAX_SELECTED_SERIES + 1;
const REFERENCE_SEARCH_FIELD: usize = STYLE_FIELD_START + STYLE_FIELD_COUNT * MAX_STYLE_SOURCES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReferenceEdit {
    id: Option<u64>,
    axis: ChartReferenceAxis,
    named: bool,
}

fn reference_scalars(runtime: &ChartRuntime) -> Vec<(String, f64)> {
    let Some(evaluation) = runtime.evaluation.as_ref().filter(|e|
        Some(e.basis) == runtime.basis && e.diagnostic.is_none()
    ) else { return Vec::new(); };
    let mut names = evaluation.lines.iter().filter_map(|line| line.assignment_name.clone()).collect::<Vec<_>>();
    names.sort();
    names.dedup();
    // Resolve through the shared adapter so overwritten or failed bindings are excluded.
    let mut probe = ChartDefinition {
        source: ChartSource::Vectors { x: None, y: Vec::new() }, kind: ChartKind::Line,
        x_label: String::new(), y_label: String::new(), hidden: Vec::new(), bar_labels: Vec::new(),
        distribution: None, options: Default::default(),
    };
    names.into_iter().filter_map(|name| {
        probe.options.references = vec![ChartReferenceLine {
            id: 1, axis: ChartReferenceAxis::Y, value: ChartReferenceValue::Named(name.clone()), label: String::new(),
        }];
        chart_adapter::resolve_references(runtime, &probe).ok()
            .and_then(|resolved| resolved.first().map(|line| (name, line.value)))
    }).collect()
}

fn stage_reference(
    definition: &mut ChartDefinition, edit: ReferenceEdit, value: &str, label: &str,
) -> Result<(), String> {
    if label.len() > 128 || label.chars().any(char::is_control) {
        return Err("Reference labels must be at most 128 bytes without control characters.".into());
    }
    let value = value.trim();
    let value = if edit.named {
        if calculation_pad::watch_name(&format!("{{{value}}}")).as_deref() != Some(value) {
            return Err("Enter a valid scalar name.".into());
        }
        ChartReferenceValue::Named(value.to_owned())
    } else {
        let number = value.parse::<f64>().map_err(|_| "Enter a finite reference value.")?;
        ChartReferenceValue::Literal(ChartFiniteValue::try_from(number).map_err(str::to_owned)?)
    };
    if let Some(id) = edit.id {
        let reference = definition.options.references.iter_mut().find(|r| r.id == id)
            .ok_or("The reference line is no longer available.")?;
        reference.axis = edit.axis;
        reference.value = value;
        reference.label = label.to_owned();
    } else {
        if definition.options.references.len() >= MAX_REFERENCES {
            return Err("A chart can contain at most 16 reference lines.".into());
        }
        let id = definition.options.allocate_reference_id().map_err(str::to_owned)?;
        definition.options.references.push(ChartReferenceLine {
            id, axis: edit.axis, value, label: label.to_owned(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectorKind { X, Y, Outputs }

impl SelectorKind {
    fn label(self) -> &'static str {
        match self { Self::X => "X vector", Self::Y => "Y vectors", Self::Outputs => "Y outputs" }
    }
    fn key(self) -> &'static str {
        match self { Self::X => "chart-selector-x", Self::Y => "chart-selector-y", Self::Outputs => "chart-selector-outputs" }
    }
    fn index(self) -> usize { match self { Self::X => 0, Self::Y => 1, Self::Outputs => 2 } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SelectorChoice {
    X(Option<ChartVectorReference>), Y(ChartVectorReference), Output(String),
}

fn toggle_series<T: PartialEq>(selected: &mut Vec<T>, value: T) -> bool {
    if selected.contains(&value) {
        selected.retain(|item| item != &value);
        true
    } else if selected.len() < MAX_SELECTED_SERIES {
        selected.push(value);
        true
    } else { false }
}

impl SelectorChoice {
    fn checked(&self, source: &ChartSource) -> bool {
        match (self, source) {
            (Self::X(value), ChartSource::Vectors { x, .. }) => x == value,
            (Self::Y(value), ChartSource::Vectors { y, .. }) => y.contains(value),
            (Self::Output(value), ChartSource::Sensitivity { outputs }) => outputs.contains(value),
            _ => false,
        }
    }
    fn apply(&self, source: &mut ChartSource) -> bool {
        match (self, source) {
            (Self::X(value), ChartSource::Vectors { x, .. }) if x != value => { *x = value.clone(); true }
            (Self::Y(value), ChartSource::Vectors { y, .. }) => toggle_series(y, value.clone()),
            (Self::Output(value), ChartSource::Sensitivity { outputs }) => toggle_series(outputs, value.clone()),
            _ => false,
        }
    }
}

#[derive(Clone)]
struct SelectorRow { choice: SelectorChoice, label: String, available: bool }

fn selector_rows(kind: SelectorKind, source: &ChartSource, vectors: &[(ChartVectorReference, String)], outputs: &[String]) -> Vec<SelectorRow> {
    let mut rows = Vec::new();
    match (kind, source) {
        (SelectorKind::X, ChartSource::Vectors { .. }) => {
            rows.push(SelectorRow { choice: SelectorChoice::X(None), label: "Indexes 0…N−1".into(), available: true });
            rows.extend(vectors.iter().map(|(reference, label)| SelectorRow {
                choice: SelectorChoice::X(Some(reference.clone())), label: label.clone(), available: true,
            }));
        }
        (SelectorKind::Y, ChartSource::Vectors { y, .. }) => {
            rows.extend(vectors.iter().map(|(reference, label)| SelectorRow {
                choice: SelectorChoice::Y(reference.clone()), label: label.clone(), available: true,
            }));
            for reference in y.iter().filter(|reference| !vectors.iter().any(|(candidate, _)| candidate == *reference)) {
                rows.push(SelectorRow { choice: SelectorChoice::Y(reference.clone()),
                    label: format!("{} (unavailable)", chart_adapter::reference_label(reference)), available: false });
            }
        }
        (SelectorKind::Outputs, ChartSource::Sensitivity { .. }) => {
            rows.extend(outputs.iter().map(|name| SelectorRow {
                choice: SelectorChoice::Output(name.clone()), label: name.clone(), available: true,
            }));
        }
        _ => {}
    }
    rows
}

fn selector_row_visible(row: &SelectorRow, source: &ChartSource) -> bool {
    row.available || row.choice.checked(source)
}

fn paint_chart(
    scene: &ChartScene,
    bounds: gpui::Bounds<Pixels>,
    window: &mut Window,
    app: &mut App,
) {
    let sx = bounds.size.width.as_f32() / scene.width as f32;
    let sy = bounds.size.height.as_f32() / scene.height as f32;
    let at = |p: [f32; 2]| bounds.origin + gpui::point(px(p[0] * sx), px(p[1] * sy));
    let color = |c: &[u8; 4]| gpui::rgba(u32::from_be_bytes(*c));
    window.paint_quad(gpui::fill(bounds, gpui::rgb(0xffffff)));
    for primitive in &scene.primitives {
        match primitive {
            ScenePrimitive::Line {
                start,
                end,
                color: c,
                width,
            } => {
                let mut path = gpui::PathBuilder::stroke(px((width * sx.min(sy)).max(0.5)));
                path.move_to(at(*start));
                path.line_to(at(*end));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color(c));
                }
            }
            ScenePrimitive::Rect { min, max, color: c } => {
                let origin = at(*min);
                let end = at(*max);
                window.paint_quad(gpui::fill(
                    gpui::Bounds::from_corners(origin, end),
                    color(c),
                ));
            }
            ScenePrimitive::Circle {
                center,
                radius,
                color: c,
            } => {
                let mut path = gpui::PathBuilder::fill();
                for i in 0..24 {
                    let a = i as f32 * std::f32::consts::TAU / 24.;
                    let p = at([center[0] + radius * a.cos(), center[1] + radius * a.sin()]);
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color(c));
                }
            }
            ScenePrimitive::Text {
                position,
                text,
                color: c,
                size,
            } => {
                let run = gpui::TextRun {
                    len: text.len(),
                    font: gpui::font(app.theme().mono_font_family.clone()),
                    color: color(c).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.clone().into(),
                    px((size * sy).max(1.)),
                    &[run],
                    None,
                );
                let _ = line.paint(
                    at(*position),
                    px((size * sy * 2.).max(1.)),
                    gpui::TextAlign::Left,
                    None,
                    window,
                    app,
                );
            }
        }
    }
}

impl Render for ChartsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ticket = Ticket {
            mount: self.mount.clone(),
            revision: self.revision,
        };
        let publisher = self.prepare_charts_jump(window, cx);
        let panel = self.jump.as_ref();
        let definition = self.definition();
        let scene = self.runtime.identity.as_ref().map(|_| {
            checked_scene(&self.runtime.data, &definition, self.chart_view)
        });
        let data = &self.runtime.data;
        let vectors = data
            .evaluation
            .as_ref()
            .filter(|e| Some(e.basis) == data.basis)
            .map_or_else(Vec::new, |e| chart_adapter::vector_choices(e));
        let mut selector_content = [None, None, None];
        if let Some(selector) = &self.selector {
            selector_content[selector.kind.index()] = Some(self.selector_menu(selector, cx));
        }
        let copy_ready = self.copy_without_draft() && scene.as_ref().is_some_and(Result::is_ok);
        let compact = |element: AnyElement| div().flex().self_start().child(element).into_any_element();
        let button = |id: &'static str, index: usize, label: String, action: ChartAction| {
            let ticket = ticket.clone();
            let enabled = self.pending.is_none() && (!matches!(&action, ChartAction::Copy) || copy_ready);
            let element = Button::new((id, index))
                .small()
                .label(label.clone())
                .disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(action.clone(), &ticket, window, cx)
                }));
            compact(chart_jump::button(panel.filter(|_| enabled), element, id, index, &label, cx))
        };
        let choice = |id: &'static str, index: usize, label: String, selected: bool, action: ChartAction| {
            let ticket = ticket.clone();
            let enabled = self.pending.is_none();
            let element = Button::new((id, index)).small().label(label.clone())
                .selected(selected).disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(action.clone(), &ticket, window, cx)
                }));
            compact(chart_jump::button(panel.filter(|_| enabled), element, id, index, &label, cx))
        };
        let input = |index: usize, width: f32, label: String| {
            let editor = &self.inputs[index];
            let element = Input::new(editor).small().w(px(width)).aria_label(label.clone());
            chart_jump::field(panel, element, index, editor.read(cx).focus_handle(cx), &label, cx)
        };
        let mut body = div()
            .id("calculation-charts-body")
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(self.native, |d| d.key_context("CalculationCharts").track_focus(&self.focus))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(button(
                        "chart-host",
                        0,
                        if self.native { "Dock" } else { "Pop out" }.into(),
                        ChartAction::Host,
                    ))
                    .child(button("chart-close", 0, "Close".into(), ChartAction::Close)),
            );
        if !self.open || self.host != window.window_handle() {
            return body;
        }
        let escape = ticket.clone();
        body = body.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Modifiers::default()
                && !event.is_held
                && view.selector.is_none()
            {
                view.apply(ChartAction::Close, &escape, window, cx);
                cx.stop_propagation();
            }
        }));
        let Some(scene) = scene else {
            return body.child(
                Label::new("Open a Calculation Pad to use charts.").id("chart-unavailable"),
            );
        };
        let distributions = data
            .evaluation
            .as_ref()
            .filter(|e| Some(e.basis) == data.basis)
            .map_or_else(Vec::new, |e| chart_adapter::distribution_vector_choices(e));
        if self.draft.is_none() {
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .child(button(
                        "chart-kind",
                        0,
                        "Line".into(),
                        ChartAction::Kind(ChartKind::Line),
                    ))
                    .child(button(
                        "chart-kind",
                        1,
                        "Bar".into(),
                        ChartAction::Kind(ChartKind::Bar),
                    ))
                    .child(button(
                        "chart-kind",
                        2,
                        "Scatter".into(),
                        ChartAction::Kind(ChartKind::Scatter),
                    ))
                    .child(button(
                        "chart-kind",
                        3,
                        "Histogram".into(),
                        ChartAction::Kind(ChartKind::Histogram),
                    ))
                    .child(button(
                        "chart-kind",
                        4,
                        "Cumulative".into(),
                        ChartAction::Kind(ChartKind::Cumulative),
                    )),
            );
        }
        if self.draft.is_none() {
            if matches!(
                definition.kind,
                ChartKind::Histogram | ChartKind::Cumulative
            ) {
                body =
                    body.child(Label::new("Distribution vector").id("chart-distribution-heading"));
                for (i, (reference, label)) in distributions.iter().enumerate() {
                    let selected = definition
                        .distribution
                        .as_ref()
                        .is_some_and(|d| d.vector == *reference);
                    body = body.child(button(
                        "chart-distribution",
                        i,
                        format!("{} {label}", if selected { "●" } else { "○" }),
                        ChartAction::Distribution(reference.clone()),
                    ));
                }
                if definition.kind == ChartKind::Histogram {
                    body = body
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(button(
                                    "chart-bin-mode",
                                    0,
                                    "Auto bins".into(),
                                    ChartAction::BinMode(0),
                                ))
                                .child(button(
                                    "chart-bin-mode",
                                    1,
                                    "Bin count".into(),
                                    ChartAction::BinMode(1),
                                ))
                                .child(button(
                                    "chart-bin-mode",
                                    2,
                                    "Bin width".into(),
                                    ChartAction::BinMode(2),
                                )),
                        )
                        .child(
                            input(7, 130., "Bin count or width".into()),
                        )
                        .child(button(
                            "chart-bin-apply",
                            0,
                            "Apply bins".into(),
                            ChartAction::ApplyBins,
                        ))
                        .child(button(
                            "chart-bin-cancel",
                            0,
                            "Cancel bins".into(),
                            ChartAction::CancelBins,
                        ))
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(button(
                                    "chart-bin-scale",
                                    0,
                                    "Count".into(),
                                    ChartAction::BinScale(DistributionScale::Count),
                                ))
                                .child(button(
                                    "chart-bin-scale",
                                    1,
                                    "Percentage".into(),
                                    ChartAction::BinScale(DistributionScale::Percentage),
                                )),
                        );
                }
            } else {
                body = body.child(
                    div()
                        .flex()
                        .gap_1()
                        .child(button(
                            "chart-source",
                            0,
                            "Vectors".into(),
                            ChartAction::Vectors,
                        ))
                        .child(button(
                            "chart-source",
                            1,
                            "Sensitivity".into(),
                            ChartAction::Sensitivity,
                        )),
                );
                match &definition.source {
                    ChartSource::Vectors { .. } => {
                        body = body.child(self.chart_selector(SelectorKind::X, panel, &definition, &vectors, selector_content[0].take(), cx))
                            .child(self.chart_selector(SelectorKind::Y, panel, &definition, &vectors, selector_content[1].take(), cx));
                    }
                    ChartSource::Sensitivity { .. } => {
                        if data.table.is_some() {
                            body = body.child(self.chart_selector(SelectorKind::Outputs, panel, &definition, &vectors, selector_content[2].take(), cx));
                        } else {
                            body = body.child(
                                Label::new("Generate a current sensitivity table first.")
                                    .id("chart-no-sensitivity"),
                            );
                        }
                    }
                }
            }
            let visible_keys = if matches!(
                definition.kind,
                ChartKind::Histogram | ChartKind::Cumulative
            ) {
                Vec::new()
            } else {
                series_keys(&definition)
            };
            for (i, key) in visible_keys.iter().enumerate() {
                let label = match key {
                    ChartSeriesKey::Vector(r) | ChartSeriesKey::Distribution(r) => {
                        chart_adapter::reference_label(r)
                    }
                    ChartSeriesKey::Sensitivity(s) => s.clone(),
                };
                body = body.child(button(
                    "chart-visible",
                    i,
                    format!(
                        "{} {label}",
                        if definition.hidden.contains(&i) {
                            "Show"
                        } else {
                            "Hide"
                        }
                    ),
                    ChartAction::Hide(i),
                ));
            }
            if definition.kind == ChartKind::Bar {
                if let Some((index, _)) = self.bar_edit.as_ref() {
                    let index = *index;
                    let count = chart_adapter::chart_data(data, &definition)
                        .map_or(0, |(_, d)| d.bar_labels.len());
                    body = body.child(
                        div()
                            .flex()
                            .gap_1()
                            .child(button(
                                "chart-bar-prev",
                                0,
                                "Previous".into(),
                                ChartAction::EditBar(index.saturating_sub(1)),
                            ))
                            .child(Label::new(format!("Bar {}", index + 1)).id("chart-bar-index"))
                            .child(button(
                                "chart-bar-next",
                                0,
                                "Next".into(),
                                ChartAction::EditBar((index + 1).min(count.saturating_sub(1))),
                            )),
                    );
                    body = body
                        .child(
                            input(11, 180., "Bar label".into()),
                        )
                        .child(button(
                            "chart-bar-apply",
                            0,
                            "Apply label".into(),
                            ChartAction::ApplyBarLabel,
                        ))
                        .child(button(
                            "chart-bar-cancel",
                            0,
                            "Cancel label".into(),
                            ChartAction::CancelBarLabel,
                        ));
                } else if chart_adapter::chart_data(data, &definition)
                    .is_ok_and(|(_, d)| !d.bar_labels.is_empty())
                {
                    body = body.child(button(
                        "chart-bar-edit",
                        0,
                        "Edit bar labels".into(),
                        ChartAction::EditBar(0),
                    ));
                }
            }
            if matches!(
                definition.kind,
                ChartKind::Histogram | ChartKind::Cumulative
            ) && let Ok((_, dataset)) = chart_adapter::chart_data(data, &definition)
                && let Some(distribution) = dataset.distribution
            {
                body = body.child(button(
                    "chart-summary-toggle",
                    0,
                    if self.summary_open {
                        "Hide distribution summary"
                    } else {
                        "Distribution summary"
                    }
                    .into(),
                    ChartAction::SummaryToggle,
                ));
                if self.summary_open {
                    let count = if definition.kind == ChartKind::Histogram {
                        distribution.bins.len()
                    } else {
                        distribution.ecdf.len()
                    };
                    let index = self.summary_row.min(count.saturating_sub(1));
                    let text = if definition.kind == ChartKind::Histogram {
                        distribution.bins.get(index).map(|bin| {
                            format!(
                                "{} · count {} · {:.4}% · cumulative {}",
                                bin.bounds.membership_label(),
                                bin.count,
                                bin.percentage(distribution.total),
                                bin.cumulative_count
                            )
                        })
                    } else {
                        distribution.ecdf.get(index).map(|step| {
                            format!(
                                "≤ {:.17e} · count {} · cumulative {} / {} ({:.4}%)",
                                step.threshold,
                                step.count,
                                step.cumulative_count,
                                distribution.total,
                                step.cumulative_rate(distribution.total) * 100.
                            )
                        })
                    };
                    let summary_ticket = ticket.clone();
                    let summary = div()
                        .id("chart-summary")
                        .track_focus(&self.summary_focus)
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label("Distribution summary rows")
                        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers != Modifiers::default() {
                                return;
                            }
                            let step = match event.keystroke.key.as_str() {
                                "up" | "left" => -1,
                                "down" | "right" => 1,
                                "home" => isize::MIN,
                                "end" => isize::MAX,
                                _ => return,
                            };
                            view.apply(ChartAction::SummaryStep(step), &summary_ticket, window, cx);
                            cx.stop_propagation();
                        }))
                        .child(
                            Label::new(format!(
                                "{} observations · row {} of {count}",
                                distribution.total,
                                index + 1
                            ))
                            .id("chart-summary-position"),
                        )
                        .child(Label::new(text.unwrap_or_default()).id("chart-summary-value"))
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(button(
                                    "chart-summary-prev",
                                    0,
                                    "Previous".into(),
                                    ChartAction::SummaryStep(-1),
                                ))
                                .child(button(
                                    "chart-summary-next",
                                    0,
                                    "Next".into(),
                                    ChartAction::SummaryStep(1),
                                )),
                        );
                    body = body.child(chart_jump::summary(
                        panel, summary, self.summary_focus.clone(), index, cx,
                    ));
                }
            }
            body = body.child(button(
                "chart-options",
                0,
                "Chart options".into(),
                ChartAction::Options,
            ));
        } else {
            for (i, label) in [
                "Title",
                "X label",
                "Y label",
                "X minimum",
                "X maximum",
                "Y minimum",
                "Y maximum",
                "Reference value or name",
                "X tick step or count",
                "Y tick step or count",
                "Reference label",
            ]
            .into_iter()
            .enumerate()
            {
                if matches!(i, 7 | 10) { continue; }
                body = body.child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(Label::new(label).id(("chart-option-label", i)))
                        .child(
                            input(i, 135., label.into()),
                        ),
                );
            }
            for (i, x) in [true, false].into_iter().enumerate() {
                let axis = if x {
                    &definition.options.x
                } else {
                    &definition.options.y
                };
                body = body.child(
                    div()
                        .flex()
                        .gap_1()
                        .child(button(
                            "chart-axis-scale",
                            i,
                            format!("{} scale: {:?}", if x { "X" } else { "Y" }, axis.scale),
                            ChartAction::ToggleScale(x),
                        ))
                        .child(button(
                            "chart-axis-bounds",
                            i,
                            format!("Bounds: {:?}", axis.bounds),
                            ChartAction::ToggleBounds(x),
                        ))
                        .child(button(
                            "chart-axis-ticks",
                            i,
                            format!("Ticks: {:?}", axis.ticks),
                            ChartAction::CycleTicks(x),
                        )),
                );
            }
            body = body.child(button(
                "chart-grid",
                0,
                format!("Grid: {}", definition.options.grid),
                ChartAction::Grid,
            ));
            for (i, legend) in [
                ChartLegendPlacement::Top,
                ChartLegendPlacement::Bottom,
                ChartLegendPlacement::Hidden,
            ]
            .into_iter()
            .enumerate()
            {
                body = body.child(button(
                    "chart-legend",
                    i,
                    format!(
                        "{} {legend:?}",
                        if definition.options.legend == legend {
                            "●"
                        } else {
                            "○"
                        }
                    ),
                    ChartAction::Legend(legend),
                ));
            }
            for reference in &definition.options.references {
                let value = match &reference.value {
                    ChartReferenceValue::Literal(value) => value.get().to_string(),
                    ChartReferenceValue::Named(name) => name.clone(),
                };
                body = body.child(div().flex().gap_1().items_center()
                    .child(Label::new(format!("{:?} · {value} · {}", reference.axis, reference.label))
                        .id(("chart-reference-label", reference.id)))
                    .when(self.reference_edit.is_none(), |row| row
                        .child(button("chart-reference-edit", reference.id as usize, "Edit".into(), ChartAction::EditReference(reference.id)))
                        .child(button("chart-reference-remove", reference.id as usize, "Remove".into(), ChartAction::RemoveReference(reference.id)))));
            }
            if let Some(edit) = self.reference_edit {
                body = body.child(div().flex().flex_col().gap_1()
                    .child(div().flex().gap_1()
                        .child(button("chart-reference-axis", 0, format!("{} Vertical X", if edit.axis == ChartReferenceAxis::X { "●" } else { "○" }), ChartAction::ReferenceAxis(ChartReferenceAxis::X)))
                        .child(button("chart-reference-axis", 1, format!("{} Horizontal Y", if edit.axis == ChartReferenceAxis::Y { "●" } else { "○" }), ChartAction::ReferenceAxis(ChartReferenceAxis::Y))))
                    .child(div().flex().gap_1()
                        .child(button("chart-reference-kind", 0, format!("{} Literal", if !edit.named { "●" } else { "○" }), ChartAction::ReferenceKind(false)))
                        .child(button("chart-reference-kind", 1, format!("{} Named scalar", if edit.named { "●" } else { "○" }), ChartAction::ReferenceKind(true))))
                    .child(input(7, 140., if edit.named { "Scalar name" } else { "Reference value" }.into()))
                    .child(input(10, 140., "Reference label".into())));
                if edit.named {
                    body = body.child(input(REFERENCE_SEARCH_FIELD, 160., "Search scalar names".into()));
                    let query = self.field(REFERENCE_SEARCH_FIELD, cx).to_lowercase();
                    let selected = self.field(7, cx);
                    let choices = reference_scalars(data).into_iter().enumerate()
                        .filter(|(_, (name, _))| name.to_lowercase().contains(&query)).collect::<Vec<_>>();
                    if let Some((_, value)) = reference_scalars(data).iter().find(|(name, _)| name == &selected) {
                        body = body.child(Label::new(format!("Current value: {value}")).id("chart-reference-current"));
                    } else {
                        body = body.child(Label::new("Named scalar is unavailable, invalid, or outdated.").id("chart-reference-unavailable"));
                    }
                    let total = choices.len();
                    let mut rows = div().id("chart-reference-scalar-list").flex().flex_col().gap_1()
                        .max_h(px(100.)).overflow_y_scroll().track_scroll(&self.reference_scroll);
                    for (index, (name, value)) in choices.into_iter().take(40) {
                        rows = rows.child(button("chart-reference-scalar", index,
                            format!("{} {name} = {value}", if name == selected { "●" } else { "○" }), ChartAction::ReferenceName(name)));
                    }
                    body = body.child(rows);
                    if total > 40 { body = body.child(Label::new("Refine the search to show more scalars.").id("chart-reference-search-more")); }
                }
                body = body.child(div().flex().gap_1()
                    .child(button("chart-reference-apply", 0, "Apply reference".into(), ChartAction::ApplyReference))
                    .child(button("chart-reference-cancel", 0, "Cancel reference".into(), ChartAction::CancelReference)));
            } else if definition.options.references.len() < MAX_REFERENCES {
                body = body.child(button("chart-reference-add", 0, "Add reference".into(), ChartAction::AddReference(false)));
            }
            body = body.child(Label::new("Series appearance").id("chart-styles-heading"));
            for (i, (key, label)) in style_sources(&definition).into_iter().take(MAX_STYLE_SOURCES).enumerate() {
                let style = definition.options.styles.iter().find(|style| style.key == key);
                let mut row = div().id(("chart-style-row", i)).flex().flex_col().gap_1()
                    .child(choice("chart-style-enabled", i, format!("Customize {label}"), style.is_some(),
                        ChartAction::StyleEnabled(key.clone(), style.is_none())));
                if let Some(style) = style {
                    let controls = style_controls(definition.kind, &key, style.marker);
                    if !controls.active {
                        row = row.child(Label::new("This series is dormant in the current chart mode.")
                            .id(("chart-style-dormant", i)));
                    }
                    let mut color = div().flex().flex_wrap().gap_1();
                    for (channel, name) in ["R", "G", "B", "Alpha"].into_iter().enumerate() {
                        color = color.child(div().flex().items_center().gap_1()
                            .child(Label::new(name).id(("chart-style-channel-label", i * 4 + channel)))
                            .child(input(style_field(i, channel), 48., format!("{label} {name}"))));
                    }
                    row = row.child(color);
                    row = row.child(div().flex().items_center().gap_1()
                        .child(Label::new("RGBA hex").id(("chart-style-hex-label", i)))
                        .child(input(style_field(i, 5), 110., format!("{label} RGBA hex"))));
                    if controls.line {
                        let mut lines = div().flex().flex_wrap().gap_1();
                        for (j, (line, name)) in [(ChartLineStyle::Solid, "Solid"),
                            (ChartLineStyle::Dashed, "Dashed"), (ChartLineStyle::Dotted, "Dotted")]
                            .into_iter().enumerate() {
                            lines = lines.child(choice("chart-style-line", i * 3 + j, format!("{label} {name}"), style.line == line,
                                ChartAction::StyleLine(key.clone(), line)));
                        }
                        row = row.child(lines);
                    }
                    if controls.marker {
                        let mut markers = div().flex().flex_wrap().gap_1();
                        for (j, (marker, name)) in [(ChartMarkerStyle::Auto, "Auto"), (ChartMarkerStyle::None, "None"),
                            (ChartMarkerStyle::Circle, "Circle"), (ChartMarkerStyle::Square, "Square"),
                            (ChartMarkerStyle::Cross, "Cross")].into_iter().enumerate() {
                            markers = markers.child(choice("chart-style-marker", i * 5 + j, format!("{label} {name}"), style.marker == marker,
                                ChartAction::StyleMarker(key.clone(), marker)));
                        }
                        row = row.child(markers);
                    }
                    if controls.thickness {
                        row = row.child(div().flex().items_center().gap_1()
                            .child(Label::new("Thickness").id(("chart-style-width-label", i)))
                            .child(input(style_field(i, 4), 80., format!("{label} thickness"))));
                    }
                }
                body = body.child(row);
            }
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .child(button(
                        "chart-options-reset-axes",
                        0,
                        "Reset axes to Auto".into(),
                        ChartAction::ResetAxes,
                    ))
                    .child(button(
                        "chart-options-apply",
                        0,
                        "Apply options".into(),
                        ChartAction::ApplyOptions,
                    ))
                    .child(button(
                        "chart-options-cancel",
                        0,
                        "Cancel options".into(),
                        ChartAction::CancelOptions,
                    )),
            );
        }
        body = body.child(
            div()
                .flex()
                .gap_1()
                .child(button(
                    "chart-zoom",
                    0,
                    "−".into(),
                    ChartAction::Zoom(1. / 1.2),
                ))
                .child(button("chart-zoom", 1, "+".into(), ChartAction::Zoom(1.2)))
                .child(button(
                    "chart-reset",
                    0,
                    "Reset view".into(),
                    ChartAction::Reset,
                ))
                .child(button(
                    "chart-copy",
                    0,
                    "Copy image".into(),
                    ChartAction::Copy,
                )),
        );
        if self.runtime.definition.is_none() {
            body = body.child(button(
                "chart-save",
                0,
                "Save chart".into(),
                ChartAction::Save,
            ));
        }
        if let Some(message) = &self.error {
            body = body.child(Label::new(message.clone()).id("chart-feedback"));
        }
        match scene {
            Err(error) => {
                body = body.child(Label::new(error).id("chart-data-status"));
            }
            Ok((_, scene)) => {
                if scene.approximate || scene.coordinate_collisions {
                    body = body.child(
                        Label::new("≈ Some plotted coordinates are approximate.")
                            .id("chart-approximate"),
                    );
                }
                let scene = Arc::new(scene);
                let bounds = std::rc::Rc::new(std::cell::Cell::new(None::<gpui::Bounds<Pixels>>));
                let painted_bounds = bounds.clone();
                let painted = scene.clone();
                let plot = gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, app| {
                        painted_bounds.set(Some(bounds));
                        paint_chart(&painted, bounds, window, app);
                    },
                )
                .w_full()
                .h(px(400.));
                let move_ticket = ticket.clone();
                let mut plot = div()
                    .id("chart-plot")
                    .aria_label("Chart plot")
                    .w_full()
                    .h(px(400.))
                    .child(plot)
                    .on_mouse_move(cx.listener(
                        move |view, event: &gpui::MouseMoveEvent, window, cx| {
                            if !view.owns(&move_ticket, window, cx) {
                                return;
                            }
                            let Some(bounds) = bounds.get() else {
                                return;
                            };
                            if let Some(previous) = view.dragging {
                                let dx = (event.position.x - previous.x).as_f32()
                                    / bounds.size.width.as_f32();
                                let dy = (event.position.y - previous.y).as_f32()
                                    / bounds.size.height.as_f32();
                                let v = view.chart_view;
                                let _ = view.chart_view.set(
                                    v.zoom_x,
                                    v.zoom_y,
                                    (v.pan_x - dx as f64 / v.zoom_x).clamp(-10., 10.),
                                    (v.pan_y + dy as f64 / v.zoom_y).clamp(-10., 10.),
                                );
                                view.dragging = Some(event.position);
                                cx.notify();
                                return;
                            }
                            let p = event.position - bounds.origin;
                            let p = [
                                p.x.as_f32() * 640. / bounds.size.width.as_f32(),
                                p.y.as_f32() * 400. / bounds.size.height.as_f32(),
                            ];
                            let tip = scene.hit(p, 8.).map(|hit| {
                                format!(
                                    "Series {} · row {} · X {} · Y {}{}",
                                    hit.series + 1,
                                    hit.row + 1,
                                    hit.raw_x,
                                    hit.raw_y,
                                    if hit.approximate { " · ≈" } else { "" }
                                )
                            });
                            if tip != view.tooltip {
                                view.tooltip = tip;
                                cx.notify();
                            }
                        },
                    ));
                let down = ticket.clone();
                plot = plot.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        if view.owns(&down, window, cx) {
                            view.dragging = Some(event.position);
                            cx.notify();
                        }
                    }),
                );
                plot = plot
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|view, _, _, cx| {
                            view.dragging = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|view, _, _, cx| {
                            view.dragging = None;
                            cx.notify();
                        }),
                    );
                body = body.child(plot);
                if let Some(tooltip) = &self.tooltip {
                    body = body.child(Label::new(tooltip.clone()).id("chart-point-tooltip"));
                }
            }
        }
        body.children(publisher)
    }
}

fn series_keys(definition: &ChartDefinition) -> Vec<ChartSeriesKey> {
    if matches!(
        definition.kind,
        ChartKind::Histogram | ChartKind::Cumulative
    ) {
        return definition
            .distribution
            .iter()
            .map(|d| ChartSeriesKey::Distribution(d.vector.clone()))
            .collect();
    }
    match &definition.source {
        ChartSource::Vectors { y, .. } => y.iter().cloned().map(ChartSeriesKey::Vector).collect(),
        ChartSource::Sensitivity { outputs } => outputs
            .iter()
            .cloned()
            .map(ChartSeriesKey::Sensitivity)
            .collect(),
    }
}

// The vector or sensitivity series and the distribution can each retain a style
// while another chart mode is active.
fn style_sources(definition: &ChartDefinition) -> Vec<(ChartSeriesKey, String)> {
    let mut sources = match &definition.source {
        ChartSource::Vectors { y, .. } => y.iter().map(|reference| {
            (ChartSeriesKey::Vector(reference.clone()), chart_adapter::reference_label(reference))
        }).collect::<Vec<_>>(),
        ChartSource::Sensitivity { outputs } => outputs.iter().map(|name| {
            (ChartSeriesKey::Sensitivity(name.clone()), name.clone())
        }).collect(),
    };
    if let Some(distribution) = &definition.distribution {
        sources.push((ChartSeriesKey::Distribution(distribution.vector.clone()),
            format!("Distribution: {}", chart_adapter::reference_label(&distribution.vector))));
    }
    sources
}

fn style_field(index: usize, field: usize) -> usize {
    debug_assert!(index < MAX_STYLE_SOURCES && field < STYLE_FIELD_COUNT);
    STYLE_FIELD_START + index * STYLE_FIELD_COUNT + field
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StyleControls {
    active: bool,
    line: bool,
    marker: bool,
    thickness: bool,
}

fn style_controls(kind: ChartKind, key: &ChartSeriesKey, marker: ChartMarkerStyle) -> StyleControls {
    let distribution = matches!(key, ChartSeriesKey::Distribution(_));
    let active = distribution == matches!(kind, ChartKind::Histogram | ChartKind::Cumulative);
    let line = active && matches!(kind, ChartKind::Line | ChartKind::Cumulative);
    let markers = active && matches!(kind, ChartKind::Line | ChartKind::Scatter | ChartKind::Cumulative);
    StyleControls {
        active,
        line,
        marker: markers,
        thickness: line || (markers && kind == ChartKind::Scatter && marker == ChartMarkerStyle::Cross),
    }
}

fn set_style_enabled(definition: &mut ChartDefinition, key: &ChartSeriesKey, enabled: bool) -> bool {
    let Some(index) = style_sources(definition).iter().position(|(candidate, _)| candidate == key) else {
        return false;
    };
    if index >= MAX_STYLE_SOURCES { return false; }
    let existing = definition.options.styles.iter().position(|style| &style.key == key);
    match (enabled, existing) {
        (true, None) => {
            let color_index = if matches!(key, ChartSeriesKey::Distribution(_)) { 0 } else { index };
            definition.options.styles.push(ChartSeriesStyle {
                key: key.clone(), color: calculation_pad::default_series_color(color_index),
                line: ChartLineStyle::Solid, marker: ChartMarkerStyle::Auto,
                thickness: ChartFiniteValue::try_from(2.).unwrap(),
            });
        }
        (false, Some(index)) => { definition.options.styles.remove(index); }
        _ => return false,
    }
    true
}

fn apply_style_fields(
    definition: &mut ChartDefinition,
    mut read: impl FnMut(usize) -> String,
) -> Result<(), String> {
    if style_sources(definition).len() > MAX_STYLE_SOURCES {
        return Err("The chart has too many series styles.".into());
    }
    for (index, (key, _)) in style_sources(definition).into_iter().enumerate() {
        let Some(style) = definition.options.styles.iter_mut().find(|style| style.key == key) else { continue; };
        let original_color = style.color;
        let mut channels = [0; 4];
        for channel in 0..4 {
            channels[channel] = read(style_field(index, channel)).trim().parse::<u8>()
                .map_err(|_| "Enter RGBA channel values between 0 and 255.".to_owned())?;
        }
        let hex = parse_rgba(&read(style_field(index, 5)))?;
        style.color = match (channels != original_color, hex != original_color) {
            (true, true) if channels != hex => return Err("Edit either the RGBA channels or the hex color, or make them agree.".into()),
            (_, true) => hex,
            _ => channels,
        };
        let thickness = read(style_field(index, 4)).trim().parse::<f64>()
            .map_err(|_| "Enter a series thickness between 0.5 and 8.".to_owned())?;
        if !(0.5..=8.).contains(&thickness) {
            return Err("Enter a series thickness between 0.5 and 8.".into());
        }
        style.thickness = ChartFiniteValue::try_from(thickness).map_err(str::to_owned)?;
    }
    Ok(())
}

fn preserve_hidden(previous: &ChartDefinition, next: &mut ChartDefinition) {
    let old_keys = series_keys(previous);
    let hidden = previous
        .hidden
        .iter()
        .filter_map(|i| old_keys.get(*i))
        .collect::<Vec<_>>();
    next.hidden = series_keys(next)
        .iter()
        .enumerate()
        .filter_map(|(i, key)| hidden.contains(&key).then_some(i))
        .collect();
    next.options
        .retain_selected_styles(&next.source, next.distribution.as_ref().map(|d| &d.vector));
}

fn parse_rgba(text: &str) -> Result<[u8; 4], String> {
    let text = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if text.len() != 8 || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Enter a color as RRGGBBAA.".into());
    }
    let value = u32::from_str_radix(text, 16).map_err(|_| "Invalid color.")?;
    Ok(value.to_be_bytes())
}

fn bar_stamp_current(expected: &ChartStamp, current: Option<&ChartStamp>) -> bool {
    current == Some(expected)
}

fn style_for(definition: &ChartDefinition, index: usize, key: ChartSeriesKey) -> ChartSeriesStyle {
    definition
        .options
        .styles
        .iter()
        .find(|style| style.key == key)
        .cloned()
        .unwrap_or_else(|| ChartSeriesStyle {
            color: calculation_pad::default_series_color(if matches!(key, ChartSeriesKey::Distribution(_)) { 0 } else { index }),
            key,
            line: ChartLineStyle::Solid,
            marker: ChartMarkerStyle::Auto,
            thickness: ChartFiniteValue::try_from(2.).unwrap(),
        })
}

fn initial_definition(data: &ChartRuntime) -> ChartDefinition {
    let vector = data
        .evaluation
        .as_ref()
        .filter(|e| Some(e.basis) == data.basis)
        .and_then(|e| {
            chart_adapter::vector_choices(e)
                .into_iter()
                .next()
                .map(|v| v.0)
        });
    ChartDefinition {
        source: ChartSource::Vectors {
            x: None,
            y: vector.into_iter().collect(),
        },
        kind: ChartKind::Line,
        x_label: String::new(),
        y_label: String::new(),
        hidden: Vec::new(),
        bar_labels: Vec::new(),
        distribution: None,
        options: Default::default(),
    }
}

fn checked_scene(
    data: &ChartRuntime,
    definition: &ChartDefinition,
    view: ChartView,
) -> Result<(ChartStamp, ChartScene), String> {
    let (stamp, dataset) = chart_adapter::chart_data(data, definition)?;
    let references = chart_adapter::resolve_references(data, definition)?;
    let scene = dataset
        .scene_for_definition_with_references(definition, &references, view, 640, 400)?
        .ok_or("No visible chart data.")?;
    Ok((stamp, scene))
}

fn validate_options_change(
    data: &ChartRuntime,
    old: &ChartDefinition,
    next: &ChartDefinition,
) -> Result<(), String> {
    next.options
        .validate(&next.source, next.distribution.as_ref().map(|d| &d.vector))
        .map_err(str::to_owned)?;
    let axes_changed = next.options.x != old.options.x || next.options.y != old.options.y;
    if axes_changed
        && matches!(
            next.kind,
            ChartKind::Line | ChartKind::Scatter | ChartKind::Bar
        )
        && matches!(next.source, ChartSource::Vectors { x: None, .. })
        && next.options.x.scale == ChartAxisScale::Log10
    {
        return Err(
            "Logarithmic X requires an explicit positive X vector; index X includes zero.".into(),
        );
    }
    if axes_changed
        && matches!(
            next.kind,
            ChartKind::Bar | ChartKind::Histogram | ChartKind::Cumulative
        )
        && next.options.y.scale == ChartAxisScale::Log10
    {
        return Err("This chart requires a linear Y axis for the zero baseline.".into());
    }
    for reference in &next.options.references {
        let previous = old.options.references.iter().find(|r| r.id == reference.id);
        let value_changed = !previous.is_some_and(|r| r.value == reference.value);
        let axis_changed = if reference.axis == ChartReferenceAxis::X {
            next.options.x.scale != old.options.x.scale
        } else {
            next.options.y.scale != old.options.y.scale
        };
        let scale = if reference.axis == ChartReferenceAxis::X {
            next.options.x.scale
        } else {
            next.options.y.scale
        };
        let value = match &reference.value {
            ChartReferenceValue::Literal(value) => Some(value.get()),
            ChartReferenceValue::Named(name) if value_changed || axis_changed => {
                let mut single = next.clone();
                single.options.references = vec![reference.clone()];
                let resolved = chart_adapter::resolve_references(data, &single)
                    .map_err(|_| format!("Reference '{name}' must resolve to a current scalar."))?;
                resolved.first().map(|r| r.value)
            }
            ChartReferenceValue::Named(_) => None,
        };
        if (value_changed || axis_changed)
            && scale == ChartAxisScale::Log10
            && value.is_some_and(|v| v <= 0.)
        {
            return Err("Logarithmic chart reference values must be positive.".into());
        }
    }
    if (axes_changed || next.options.references != old.options.references)
        && let Ok((_, dataset)) = chart_adapter::chart_data(data, next)
        && let Ok(references) = chart_adapter::resolve_references(data, next)
    {
        dataset.scene_for_definition_with_references(
            next,
            &references,
            ChartView::default(),
            640,
            400,
        )?;
    }
    Ok(())
}

fn copy_scene_if_current(
    scene: &ChartScene,
    current: impl Fn() -> bool,
    write: impl FnOnce(&image::RgbaImage) -> Result<(), String>,
) -> Result<(), String> {
    if !current() {
        return Err(STALE.into());
    }
    let image = scene.rasterize()?;
    if !current() {
        return Err(STALE.into());
    }
    write(&image)
}

fn reset_draft_axes(definition: &mut ChartDefinition) {
    definition.options.x = ChartAxisOptions::default();
    definition.options.y = ChartAxisOptions::default();
}

#[cfg(test)]
mod chart_tests {
    use super::{
        ChartAxisBounds, ChartAxisOptions, ChartAxisScale, ChartDefinition, ChartFiniteValue, ChartKind,
        ChartReferenceAxis, ChartReferenceLine, ChartReferenceValue, ChartRuntime, ChartScene,
        ChartSource, ChartVectorReference, copy_scene_if_current, parse_rgba, preserve_hidden,
        reset_draft_axes, validate_options_change, MAX_SELECTED_SERIES, SelectorChoice,
        SelectorKind, selector_row_visible, selector_rows,
    };
    use std::cell::Cell;

    #[test]
    fn bar_label_edit_rejects_a_changed_chart_basis() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        )
        .unwrap();
        let mut session = multi_launcher::calculation_pad::CalculationPadSession::new(&root);
        session.replace_source("[1, 2]").unwrap();
        session.evaluation();
        let basis = session.evaluation_basis().unwrap();
        let stamp = super::ChartStamp::Evaluation(basis);
        let mut changed = basis;
        changed.revision += 1;
        assert!(super::bar_stamp_current(&stamp, Some(&stamp)));
        assert!(!super::bar_stamp_current(
            &stamp,
            Some(&super::ChartStamp::Evaluation(changed))
        ));
        assert!(!super::bar_stamp_current(&stamp, None));
    }

    fn definition() -> ChartDefinition {
        ChartDefinition {
            source: ChartSource::Vectors {
                x: None,
                y: vec![
                    ChartVectorReference::Named { name: "a".into() },
                    ChartVectorReference::Named { name: "b".into() },
                ],
            },
            kind: ChartKind::Line,
            x_label: String::new(),
            y_label: String::new(),
            hidden: vec![1],
            bar_labels: vec![],
            distribution: None,
            options: Default::default(),
        }
    }

    #[test]
    fn style_customization_preserves_dormant_and_unmodified_series() {
        use super::{apply_style_fields, set_style_enabled, style_sources, ChartSeriesKey,
            DistributionBins, DistributionDefinition, DistributionScale};
        let mut chart = definition();
        let distribution = ChartVectorReference::Named { name: "distribution".into() };
        chart.distribution = Some(DistributionDefinition {
            vector: distribution.clone(), bins: DistributionBins::Auto, scale: DistributionScale::Count,
        });
        let sources = style_sources(&chart);
        assert_eq!(sources.len(), 3);
        let vector = sources[0].0.clone();
        let dormant = ChartSeriesKey::Distribution(distribution);
        assert_eq!(sources[2].0, dormant);
        apply_style_fields(&mut chart, |_| panic!("Uncustomized styles must not read fields")).unwrap();
        assert!(chart.options.styles.is_empty());
        assert!(set_style_enabled(&mut chart, &vector, true));
        assert!(set_style_enabled(&mut chart, &dormant, true));
        let retained = chart.options.styles[1].clone();
        assert!(!set_style_enabled(&mut chart, &vector, true));
        assert!(set_style_enabled(&mut chart, &vector, false));
        assert_eq!(chart.options.styles, vec![retained.clone()]);
        chart.kind = ChartKind::Histogram;
        assert_eq!(chart.options.styles, vec![retained]);
        assert!(!set_style_enabled(&mut chart, &ChartSeriesKey::Sensitivity("missing".into()), true));
    }

    #[test]
    fn style_color_fields_accept_channels_and_hex_and_reject_conflicts() {
        use super::{apply_style_fields, set_style_enabled, style_sources, STYLE_FIELD_START};
        let mut chart = definition();
        let key = style_sources(&chart)[0].0.clone();
        assert!(set_style_enabled(&mut chart, &key, true));
        let original = chart.clone();
        let color = original.options.styles[0].color;
        let fields = |channels: [u8; 4], width: &str, hex: &str| {
            [channels[0].to_string(), channels[1].to_string(), channels[2].to_string(),
                channels[3].to_string(), width.into(), hex.into()]
        };
        let original_hex = format!("{:08X}", u32::from_be_bytes(color));
        let channels = fields([0x12, 0xab, 0xcd, 0x80], "2.5", &original_hex);
        apply_style_fields(&mut chart, |i| channels[i - STYLE_FIELD_START].clone()).unwrap();
        assert_eq!(chart.options.styles[0].color, [0x12, 0xab, 0xcd, 0x80]);
        assert_eq!(chart.options.styles[0].thickness.get(), 2.5);
        chart = original.clone();
        let hex = fields(color, "2", "#12aBcD80");
        apply_style_fields(&mut chart, |i| hex[i - STYLE_FIELD_START].clone()).unwrap();
        assert_eq!(chart.options.styles[0].color, [0x12, 0xab, 0xcd, 0x80]);
        chart = original.clone();
        let conflicting = fields([1, 2, 3, 4], "2", "12aBcD80");
        assert!(apply_style_fields(&mut chart, |i| conflicting[i - STYLE_FIELD_START].clone()).is_err());
        chart = original.clone();
        let invalid_width = fields(color, "NaN", &original_hex);
        assert!(apply_style_fields(&mut chart, |i| invalid_width[i - STYLE_FIELD_START].clone()).is_err());
        chart = original;
        let mut invalid_channel = fields(color, "2", &original_hex);
        invalid_channel[0] = "256".into();
        assert!(apply_style_fields(&mut chart, |i| invalid_channel[i - STYLE_FIELD_START].clone()).is_err());
    }

    #[test]
    fn style_controls_follow_chart_mode_and_preserve_dormant_roles() {
        use super::{style_controls, ChartMarkerStyle, ChartSeriesKey};
        let vector = ChartSeriesKey::Vector(ChartVectorReference::Named { name: "v".into() });
        let distribution = ChartSeriesKey::Distribution(ChartVectorReference::Named { name: "v".into() });
        let line = style_controls(ChartKind::Line, &vector, ChartMarkerStyle::Auto);
        assert!(line.active && line.line && line.marker && line.thickness);
        let scatter = style_controls(ChartKind::Scatter, &vector, ChartMarkerStyle::Circle);
        assert!(scatter.active && !scatter.line && scatter.marker && !scatter.thickness);
        assert!(style_controls(ChartKind::Scatter, &vector, ChartMarkerStyle::Cross).thickness);
        let bar = style_controls(ChartKind::Bar, &vector, ChartMarkerStyle::Cross);
        assert!(bar.active && !bar.line && !bar.marker && !bar.thickness);
        let dormant = style_controls(ChartKind::Histogram, &vector, ChartMarkerStyle::Cross);
        assert!(!dormant.active && !dormant.line && !dormant.marker && !dormant.thickness);
        let histogram = style_controls(ChartKind::Histogram, &distribution, ChartMarkerStyle::Auto);
        assert!(histogram.active && !histogram.line && !histogram.marker && !histogram.thickness);
        let cumulative = style_controls(ChartKind::Cumulative, &distribution, ChartMarkerStyle::Auto);
        assert!(cumulative.active && cumulative.line && cumulative.marker && cumulative.thickness);
    }

    #[::core::prelude::v1::test]
    fn reference_edits_preserve_identity_and_reject_invalid_values() {
        use super::{ReferenceEdit, stage_reference};
        let mut chart = definition();
        let add = ReferenceEdit { id: None, axis: ChartReferenceAxis::Y, named: false };
        stage_reference(&mut chart, add, "2.5", "Threshold").unwrap();
        let id = chart.options.references[0].id;
        let next_id = chart.options.next_reference_id;
        let edit = ReferenceEdit { id: Some(id), axis: ChartReferenceAxis::X, named: true };
        let before = chart.options.references.clone();
        assert!(stage_reference(&mut chart, edit, "", "bad").is_err());
        assert_eq!(chart.options.references, before);
        stage_reference(&mut chart, edit, "limit", "Updated").unwrap();
        assert_eq!(chart.options.references[0].id, id);
        assert_eq!(chart.options.references[0].axis, ChartReferenceAxis::X);
        assert_eq!(chart.options.references[0].value, ChartReferenceValue::Named("limit".into()));
        assert_eq!(chart.options.next_reference_id, next_id);
        assert!(stage_reference(&mut chart, add, "NaN", "").is_err());
        assert!(stage_reference(&mut chart, ReferenceEdit { id: Some(id + 1), ..edit }, "limit", "").is_err());
    }

    #[::core::prelude::v1::test]
    fn selector_keeps_missing_y_until_it_is_removed() {
        let named = |name: &str| ChartVectorReference::Named { name: name.into() };
        let mut source = ChartSource::Vectors {
            x: Some(named("missing")),
            y: vec![named("available"), named("missing")],
        };
        let vectors = vec![(named("available"), "Available".into())];
        let rows = selector_rows(SelectorKind::Y, &source, &vectors, &[]);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].available);
        assert!(!rows[1].available);
        assert!(rows[1].label.contains("unavailable"));
        assert!(selector_row_visible(&rows[1], &source));
        assert!(rows[1].choice.apply(&mut source));
        assert!(!selector_row_visible(&rows[1], &source));
        let x = selector_rows(SelectorKind::X, &source, &vectors, &[]);
        assert_eq!(x.len(), 2);
        assert_eq!(x[0].choice, SelectorChoice::X(None));
        assert!(x[0].choice.apply(&mut source));
        assert!(x[0].choice.checked(&source));
    }

    #[::core::prelude::v1::test]
    fn selector_limits_additions_but_allows_removal_at_eight() {
        let named = |n| ChartVectorReference::Named { name: format!("v{n}") };
        let mut vectors = ChartSource::Vectors {
            x: None,
            y: (0..MAX_SELECTED_SERIES).map(named).collect(),
        };
        let extra = SelectorChoice::Y(named(MAX_SELECTED_SERIES));
        let original = vectors.clone();
        assert!(!extra.apply(&mut vectors));
        assert_eq!(vectors, original);
        assert!(SelectorChoice::Y(named(0)).apply(&mut vectors));
        assert!(extra.apply(&mut vectors));

        let mut outputs = ChartSource::Sensitivity {
            outputs: (0..MAX_SELECTED_SERIES).map(|n| format!("o{n}")).collect(),
        };
        let extra = SelectorChoice::Output("extra".into());
        assert!(!extra.apply(&mut outputs));
        assert!(SelectorChoice::Output("o0".into()).apply(&mut outputs));
        assert!(extra.apply(&mut outputs));
        assert!(extra.checked(&outputs));
    }

    #[test]
    fn chart_axes_reset_recovers_invalid_draft_without_changing_other_options() {
        let mut original = definition();
        original.options.title = "Original".into();
        original.options.grid = true;
        original.options.references.push(ChartReferenceLine {
            id: 1,
            axis: ChartReferenceAxis::Y,
            value: ChartReferenceValue::Literal(ChartFiniteValue::try_from(2.).unwrap()),
            label: "Reference".into(),
        });
        original.options.next_reference_id = 2;
        original.options.x.scale = ChartAxisScale::Log10;
        original.options.x.bounds = ChartAxisBounds::Fixed {
            min: ChartFiniteValue::try_from(0.).unwrap(),
            max: ChartFiniteValue::try_from(10.).unwrap(),
        };
        original.options.y.bounds = ChartAxisBounds::Fixed {
            min: ChartFiniteValue::try_from(5.).unwrap(),
            max: ChartFiniteValue::try_from(1.).unwrap(),
        };
        let mut draft = original.clone();
        assert!(draft.options.x.validate().is_err());
        assert!(draft.options.y.validate().is_err());
        reset_draft_axes(&mut draft);
        assert_eq!(draft.options.x, ChartAxisOptions::default());
        assert_eq!(draft.options.y, ChartAxisOptions::default());
        assert!(draft.options.validate(&draft.source, None).is_ok());
        assert_eq!(draft.options.references, original.options.references);
        assert_eq!(draft.options.next_reference_id, original.options.next_reference_id);
        assert_eq!(draft.options.title, original.options.title);
        assert_eq!(draft.options.grid, original.options.grid);
        assert_eq!(draft.source, original.source);
        let data = ChartRuntime {
            evaluation: None,
            table: None,
            basis: None,
        };
        assert!(validate_options_change(&data, &original, &draft).is_ok());
        // Discarding the draft leaves the saved chart unchanged.
        assert!(original.options.x.validate().is_err());
    }

    #[test]
    fn visibility_follows_series_identity_and_options_validate() {
        let old = definition();
        let mut next = old.clone();
        if let ChartSource::Vectors { y, .. } = &mut next.source {
            y.swap(0, 1);
        }
        preserve_hidden(&old, &mut next);
        assert_eq!(next.hidden, vec![0]);
        next.options.x.scale = ChartAxisScale::Log10;
        next.options.x.bounds = ChartAxisBounds::Fixed {
            min: ChartFiniteValue::try_from(0.).unwrap(),
            max: ChartFiniteValue::try_from(10.).unwrap(),
        };
        assert!(next.options.validate(&next.source, None).is_err());
    }

    #[test]
    fn image_copy_checks_authority_before_publishing() {
        let scene = ChartScene {
            width: 16,
            height: 16,
            primitives: vec![],
            hits: vec![],
            approximate: false,
            coordinate_collisions: false,
        };
        let calls = Cell::new(0);
        let wrote = Cell::new(false);
        let result = copy_scene_if_current(
            &scene,
            || {
                calls.set(calls.get() + 1);
                calls.get() == 1
            },
            |_| {
                wrote.set(true);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!wrote.get());
        assert!(
            copy_scene_if_current(
                &scene,
                || true,
                |image| {
                    assert_eq!(image.dimensions(), (16, 16));
                    Err("clipboard unavailable".into())
                }
            )
            .is_err()
        );
    }

    #[test]
    fn default_chart_copy_uses_current_scene_without_saving_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        )
        .unwrap();
        let mut session = multi_launcher::calculation_pad::CalculationPadSession::new(&root);
        session.replace_source("values = [1, 2, 3]").unwrap();
        session.evaluation();
        assert!(session.view_metadata().and_then(|metadata| metadata.chart.as_ref()).is_none());

        let runtime = ChartRuntime {
            evaluation: session.displayed_evaluation(),
            table: session.sensitivity_table(),
            basis: session.evaluation_basis(),
        };
        let definition = super::initial_definition(&runtime);
        let (stamp, scene) = super::checked_scene(&runtime, &definition, Default::default()).unwrap();
        let writes = Cell::new(0);
        copy_scene_if_current(
            &scene,
            || super::chart_adapter::chart_stamp(&runtime, &definition).as_ref() == Some(&stamp),
            |image| {
                assert_eq!(image.dimensions(), (640, 400));
                writes.set(writes.get() + 1);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(writes.get(), 1);
        assert!(session.view_metadata().and_then(|metadata| metadata.chart.as_ref()).is_none());

        session.replace_source("values = [4, 5, 6]").unwrap();
        session.evaluation();
        let changed = ChartRuntime {
            evaluation: session.displayed_evaluation(),
            table: session.sensitivity_table(),
            basis: session.evaluation_basis(),
        };
        assert!(copy_scene_if_current(
            &scene,
            || super::chart_adapter::chart_stamp(&changed, &definition).as_ref() == Some(&stamp),
            |_| {
                writes.set(writes.get() + 1);
                Ok(())
            },
        ).is_err());
        assert_eq!(writes.get(), 1);
        assert!(session.view_metadata().and_then(|metadata| metadata.chart.as_ref()).is_none());
    }

    #[test]
    fn exact_rgba_and_options_reject_invalid_log_and_named_references() {
        assert_eq!(parse_rgba("#12aBcD80").unwrap(), [0x12, 0xab, 0xcd, 0x80]);
        assert!(parse_rgba("123456").is_err());
        let data = ChartRuntime {
            evaluation: None,
            table: None,
            basis: None,
        };
        let old = definition();
        let mut next = old.clone();
        next.options.x.scale = ChartAxisScale::Log10;
        assert!(validate_options_change(&data, &old, &next).is_err());
        next.options.x.scale = ChartAxisScale::Linear;
        next.options.references.push(ChartReferenceLine {
            id: 1,
            axis: ChartReferenceAxis::Y,
            value: ChartReferenceValue::Named("missing".into()),
            label: String::new(),
        });
        next.options.next_reference_id = 2;
        assert!(validate_options_change(&data, &old, &next).is_err());
        next.options.references[0].value =
            ChartReferenceValue::Literal(ChartFiniteValue::try_from(0.).unwrap());
        next.options.y.scale = ChartAxisScale::Log10;
        assert!(validate_options_change(&data, &old, &next).is_err());
    }
}

#[derive(Clone)]
enum ChartAction {
    Host,
    Close,
    Kind(ChartKind),
    Vectors,
    Sensitivity,
    Select(SelectorChoice),
    Distribution(ChartVectorReference),
    Hide(usize),
    Options,
    ResetAxes,
    CancelOptions,
    ApplyOptions,
    ToggleScale(bool),
    ToggleBounds(bool),
    CycleTicks(bool),
    Legend(ChartLegendPlacement),
    Grid,
    AddReference(bool),
    EditReference(u64),
    ReferenceAxis(ChartReferenceAxis),
    ReferenceKind(bool),
    ReferenceName(String),
    ApplyReference,
    CancelReference,
    RemoveReference(u64),
    StyleEnabled(ChartSeriesKey, bool),
    StyleLine(ChartSeriesKey, ChartLineStyle),
    StyleMarker(ChartSeriesKey, ChartMarkerStyle),
    BinMode(u8),
    BinScale(DistributionScale),
    ApplyBins,
    CancelBins,
    EditBar(usize),
    ApplyBarLabel,
    CancelBarLabel,
    SummaryToggle,
    SummaryStep(isize),
    Reset,
    Zoom(f64),
    Copy,
    Save,
}

impl ChartsView {
    fn copy_without_draft(&self) -> bool {
        self.draft.is_none() && self.bin_draft.is_none() && self.bar_edit.is_none()
            && self.reference_edit.is_none()
    }
    fn definition(&self) -> ChartDefinition {
        self.draft
            .clone()
            .or_else(|| self.runtime.definition.clone())
            .unwrap_or_else(|| initial_definition(&self.runtime.data))
    }
    fn with_session<T>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CalculationPadSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let pad = self.pad.upgrade().ok_or(STALE)?;
        let root = self.root.upgrade().ok_or(STALE)?;
        if root.read(cx).calculation_pad_view.as_ref() != Some(&pad) {
            return Err(STALE.into());
        }
        let expected = self.runtime.clone();
        pad.update(cx, |pad, cx| {
            let current = Runtime::read(pad);
            if current.identity.is_none()
                || current.identity != expected.identity
                || current.revision != expected.revision
                || current.definition != expected.definition
                || current.data.basis != expected.data.basis
                || current.data.table.as_ref().map(|t| &t.basis)
                    != expected.data.table.as_ref().map(|t| &t.basis)
                || !expected.host.as_ref().is_some_and(|h| h.matches_view(pad))
                || pad.admission.is_fenced()
                || pad.transition_pending
            {
                return Err(STALE.into());
            }
            let result = f(pad.session.as_mut().ok_or(STALE)?);
            cx.notify();
            result
        })
    }
    fn save(&mut self, definition: ChartDefinition, cx: &mut Context<Self>) -> Result<(), String> {
        self.with_session(cx, |session| {
            let mut metadata = session
                .view_metadata()
                .cloned()
                .ok_or("No document is open.")?;
            metadata.chart = Some(definition);
            session.set_view_metadata(metadata).map_err(str::to_owned)
        })
    }
    fn cancel_pending(&mut self, _cx: &mut Context<Self>) {}
    fn set_field(
        &self,
        index: usize,
        value: impl Into<gpui_kit::base::input::InputContent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inputs[index].update(cx, |input, cx| input.set_value(value, window, cx));
    }
    fn field(&self, index: usize, cx: &App) -> String {
        self.inputs[index].read(cx).value().to_string()
    }
    fn apply(
        &mut self,
        action: ChartAction,
        ticket: &Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns(ticket, window, cx) {
            return;
        }
        self.error = None;
        match action {
            ChartAction::Close => {
                self.close(cx);
                return;
            }
            ChartAction::Host if self.native => {
                if let Some(target) = self.root.upgrade().and_then(|r| r.read(cx).root_window)
                    && let Some(source) = self.identity
                {
                    self.request_root(source, target, Intent::Dock, cx);
                }
            }
            ChartAction::Host => self.pop_out(None, cx),
            ChartAction::Reset => {
                self.chart_view.reset();
            }
            ChartAction::Zoom(factor) => {
                let v = self.chart_view;
                let _ = self.chart_view.set(
                    (v.zoom_x * factor).clamp(0.05, 1000.),
                    (v.zoom_y * factor).clamp(0.05, 1000.),
                    v.pan_x,
                    v.pan_y,
                );
            }
            ChartAction::Options => {
                self.bin_draft = None;
                self.bar_edit = None;
                self.reference_edit = None;
                let definition = self.definition();
                let o = &definition.options;
                let bounds = |b| match b {
                    ChartAxisBounds::Auto => ("0".into(), "1".into()),
                    ChartAxisBounds::Fixed { min, max } => {
                        (format!("{}", min.get()), format!("{}", max.get()))
                    }
                };
                let (xmin, xmax) = bounds(o.x.bounds);
                let (ymin, ymax) = bounds(o.y.bounds);
                let tick_value = |ticks| match ticks {
                    ChartAxisTicks::LinearStep { step } => step.get().to_string(),
                    ChartAxisTicks::Density { count }
                    | ChartAxisTicks::LogSubdivisions { count } => count.to_string(),
                    _ => "5".into(),
                };
                for (i, value) in [
                    o.title.clone(),
                    definition.x_label.clone(),
                    definition.y_label.clone(),
                    xmin,
                    xmax,
                    ymin,
                    ymax,
                    "0".into(),
                    tick_value(o.x.ticks),
                    tick_value(o.y.ticks),
                    String::new(),
                ]
                .into_iter()
                .enumerate()
                {
                    self.set_field(i, value, window, cx);
                }
                for (i, (key, _)) in style_sources(&definition).into_iter().take(MAX_STYLE_SOURCES).enumerate() {
                    let style = style_for(&definition, i, key);
                    for (channel, value) in style.color.into_iter().enumerate() {
                        self.set_field(style_field(i, channel), value.to_string(), window, cx);
                    }
                    self.set_field(style_field(i, 4), style.thickness.get().to_string(), window, cx);
                    self.set_field(style_field(i, 5), format!("{:08X}", u32::from_be_bytes(style.color)), window, cx);
                }
                self.draft = Some(definition);
            }
            ChartAction::CancelOptions => {
                self.draft = None;
                self.reference_edit = None;
            }
            ChartAction::AddReference(x) => {
                if self.draft.as_ref().is_some_and(|d| d.options.references.len() < MAX_REFERENCES)
                    && self.reference_edit.is_none()
                {
                    self.reference_edit = Some(ReferenceEdit {
                        id: None, axis: if x { ChartReferenceAxis::X } else { ChartReferenceAxis::Y }, named: false,
                    });
                    self.set_field(7, "0".to_owned(), window, cx);
                    self.set_field(10, String::new(), window, cx);
                    self.set_field(REFERENCE_SEARCH_FIELD, String::new(), window, cx);
                }
            }
            ChartAction::EditReference(id) => {
                if self.reference_edit.is_some() { return; }
                let reference = self.draft.as_ref().and_then(|d|
                    d.options.references.iter().find(|r| r.id == id)).cloned();
                if let Some(reference) = reference {
                    let (named, value) = match reference.value {
                        ChartReferenceValue::Literal(value) => (false, value.get().to_string()),
                        ChartReferenceValue::Named(name) => (true, name),
                    };
                    self.reference_edit = Some(ReferenceEdit { id: Some(id), axis: reference.axis, named });
                    self.set_field(7, value, window, cx);
                    self.set_field(10, reference.label, window, cx);
                    self.set_field(REFERENCE_SEARCH_FIELD, String::new(), window, cx);
                }
            }
            ChartAction::ReferenceAxis(axis) => {
                if let Some(edit) = self.reference_edit.as_mut() { edit.axis = axis; }
            }
            ChartAction::ReferenceKind(named) => {
                if self.reference_edit.is_some_and(|edit| edit.named != named) {
                    if let Some(edit) = self.reference_edit.as_mut() { edit.named = named; }
                    let value = if named {
                        reference_scalars(&self.runtime.data).first().map_or_else(String::new, |(name, _)| name.clone())
                    } else { "0".into() };
                    self.set_field(7, value, window, cx);
                    self.set_field(REFERENCE_SEARCH_FIELD, String::new(), window, cx);
                }
            }
            ChartAction::ReferenceName(name) => {
                if self.reference_edit.is_some_and(|edit| edit.named)
                    && reference_scalars(&self.runtime.data).iter().any(|(current, _)| current == &name)
                {
                    self.set_field(7, name, window, cx);
                }
            }
            ChartAction::ApplyReference => {
                if let Some(edit) = self.reference_edit {
                    let value = self.field(7, cx);
                    let label = self.field(10, cx);
                    let result = self.draft.as_mut().ok_or_else(|| STALE.to_owned())
                        .and_then(|draft| stage_reference(draft, edit, &value, &label));
                    match result {
                        Ok(()) => self.reference_edit = None,
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            ChartAction::CancelReference => { self.reference_edit = None; }
            ChartAction::ResetAxes => {
                if self.draft.is_some() {
                    if let Err(error) = self.with_session(cx, |_| Ok(())) {
                        self.error = Some(error);
                    } else if let Some(draft) = self.draft.as_mut() {
                        reset_draft_axes(draft);
                        // Match the values used when opening Auto axes.
                        for (index, value) in [(3, "0"), (4, "1"), (5, "0"), (6, "1"), (8, "5"), (9, "5")] {
                            self.set_field(index, value.to_owned(), window, cx);
                        }
                    }
                }
            }
            ChartAction::ApplyOptions => {
                if self.reference_edit.is_some() {
                    self.error = Some("Apply or cancel the reference edit first.".into());
                    cx.notify();
                    return;
                }
                let mut d = self.definition();
                let fields: Vec<_> = (0..REFERENCE_SEARCH_FIELD).map(|i| self.field(i, cx)).collect();
                d.options.title = fields[0].clone();
                d.x_label = fields[1].clone();
                d.y_label = fields[2].clone();
                let parse = |index: usize| {
                    fields[index]
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| "Enter a finite axis bound.".to_owned())
                        .and_then(|n| ChartFiniteValue::try_from(n).map_err(str::to_owned))
                };
                let result = (|| {
                    if matches!(d.options.x.bounds, ChartAxisBounds::Fixed { .. }) {
                        d.options.x.bounds = ChartAxisBounds::Fixed {
                            min: parse(3)?,
                            max: parse(4)?,
                        };
                    }
                    if matches!(d.options.y.bounds, ChartAxisBounds::Fixed { .. }) {
                        d.options.y.bounds = ChartAxisBounds::Fixed {
                            min: parse(5)?,
                            max: parse(6)?,
                        };
                    }
                    for (axis, field) in [(&mut d.options.x, 8usize), (&mut d.options.y, 9usize)] {
                        let count = || {
                            fields[field]
                                .trim()
                                .parse::<u8>()
                                .map_err(|_| "Enter a valid tick count.".to_owned())
                        };
                        axis.ticks = match axis.ticks {
                            ChartAxisTicks::LinearStep { .. } => ChartAxisTicks::LinearStep {
                                step: parse(field)?,
                            },
                            ChartAxisTicks::Density { .. } => {
                                ChartAxisTicks::Density { count: count()? }
                            }
                            ChartAxisTicks::LogSubdivisions { .. } => {
                                ChartAxisTicks::LogSubdivisions { count: count()? }
                            }
                            other => other,
                        };
                    }
                    apply_style_fields(&mut d, |index| fields[index].clone())?;
                    let old = self
                        .runtime
                        .definition
                        .clone()
                        .unwrap_or_else(|| initial_definition(&self.runtime.data));
                    validate_options_change(&self.runtime.data, &old, &d)?;
                    self.save(d, cx)
                })();
                match result {
                    Ok(()) => self.draft = None,
                    Err(e) => self.error = Some(e),
                }
            }
            ChartAction::Copy => {
                if !self.copy_without_draft() {
                    self.error = Some("Apply or save the chart before copying.".into());
                    cx.notify();
                    return;
                }
                let d = self.definition();
                let result = checked_scene(&self.runtime.data, &d, self.chart_view).and_then(
                    |(stamp, scene)| {
                        self.with_session(cx, |session| {
                            let data = ChartRuntime {
                                evaluation: session.displayed_evaluation(),
                                basis: session.evaluation_basis(),
                                table: session.sensitivity_table(),
                            };
                            let current =
                                || chart_adapter::chart_stamp(&data, &d).as_ref() == Some(&stamp);
                            copy_scene_if_current(&scene, current, |image| {
                                let mut clipboard =
                                    arboard::Clipboard::new().map_err(|e| e.to_string())?;
                                clipboard
                                    .set_image(arboard::ImageData {
                                        width: image.width() as usize,
                                        height: image.height() as usize,
                                        bytes: std::borrow::Cow::Borrowed(image.as_raw()),
                                    })
                                    .map_err(|e| e.to_string())
                            })
                        })
                    },
                );
                self.error = Some(match result {
                    Ok(()) => "Copied chart image to clipboard.".into(),
                    Err(e) => format!("Could not copy chart: {e}"),
                });
            }
            ChartAction::BinMode(mode) => {
                let saved = self.definition().distribution.map(|d| d.bins);
                let bins = match (mode, saved) {
                    (0, _) => DistributionBins::Auto,
                    (1, Some(b @ DistributionBins::Count { .. })) => b,
                    (2, Some(b @ DistributionBins::Width { .. })) => b,
                    (1, _) => DistributionBins::Count { count: 10 },
                    _ => DistributionBins::Width {
                        width: ChartFiniteValue::try_from(1.).unwrap(),
                    },
                };
                let text = match bins {
                    DistributionBins::Auto => String::new(),
                    DistributionBins::Count { count } => count.to_string(),
                    DistributionBins::Width { width } => width.get().to_string(),
                };
                self.set_field(7, text, window, cx);
                self.bin_draft = Some(bins);
            }
            ChartAction::CancelBins => {
                self.bin_draft = None;
            }
            ChartAction::EditBar(index) => {
                match chart_adapter::chart_data(&self.runtime.data, &self.definition()) {
                    Ok((stamp, data)) if index < data.bar_labels.len() => {
                        self.set_field(11, data.bar_labels[index].clone(), window, cx);
                        self.bar_edit = Some((index, stamp));
                    }
                    Ok(_) => self.error = Some("Bar label is unavailable.".into()),
                    Err(e) => self.error = Some(e),
                }
            }
            ChartAction::CancelBarLabel => {
                self.bar_edit = None;
            }
            ChartAction::SummaryToggle => {
                self.summary_open = !self.summary_open;
            }
            ChartAction::SummaryStep(step) => {
                if let Ok((_, dataset)) =
                    chart_adapter::chart_data(&self.runtime.data, &self.definition())
                    && let Some(data) = dataset.distribution
                {
                    let len = if self.definition().kind == ChartKind::Histogram {
                        data.bins.len()
                    } else {
                        data.ecdf.len()
                    };
                    self.summary_row = self
                        .summary_row
                        .saturating_add_signed(step)
                        .min(len.saturating_sub(1));
                    self.summary_focus.focus(window, cx);
                }
            }
            ChartAction::ApplyBarLabel => {
                if let Some((index, stamp)) = self.bar_edit.clone() {
                    let mut definition = self.definition();
                    let result = (|| {
                        if !bar_stamp_current(
                            &stamp,
                            chart_adapter::chart_stamp(&self.runtime.data, &definition).as_ref(),
                        ) {
                            return Err(STALE.into());
                        }
                        let label = self.field(11, cx);
                        if label.len() > 128 || label.chars().any(char::is_control) {
                            return Err(
                                "Bar labels must be at most 128 bytes without control characters."
                                    .into(),
                            );
                        }
                        let (_, data) = chart_adapter::chart_data(&self.runtime.data, &definition)?;
                        definition.bar_labels = data.bar_labels;
                        let target = definition
                            .bar_labels
                            .get_mut(index)
                            .ok_or("Bar label is unavailable.")?;
                        *target = label;
                        self.save(definition, cx)
                    })();
                    match result {
                        Ok(()) => self.bar_edit = None,
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            ChartAction::Save => {
                if let Err(e) = self.save(self.definition(), cx) {
                    self.error = Some(e);
                }
            }
            action => {
                let mut d = self.definition();
                let previous = d.clone();
                let editing = self.draft.is_some();
                match action {
                    ChartAction::Kind(kind) => {
                        if matches!(kind, ChartKind::Histogram | ChartKind::Cumulative)
                            && d.distribution.is_none()
                        {
                            let vector = self
                                .runtime
                                .data
                                .evaluation
                                .as_ref()
                                .filter(|e| Some(e.basis) == self.runtime.data.basis)
                                .and_then(|e| {
                                    chart_adapter::distribution_vector_choices(e)
                                        .into_iter()
                                        .next()
                                        .map(|v| v.0)
                                });
                            let Some(vector) = vector else {
                                self.error = Some("Choose a numeric vector.".into());
                                cx.notify();
                                return;
                            };
                            d.distribution = Some(DistributionDefinition {
                                vector,
                                bins: DistributionBins::Auto,
                                scale: DistributionScale::Count,
                            });
                        }
                        d.kind = kind;
                    }
                    ChartAction::Vectors => {
                        d.source = ChartSource::Vectors {
                            x: None,
                            y: self
                                .runtime
                                .data
                                .evaluation
                                .as_ref()
                                .filter(|e| Some(e.basis) == self.runtime.data.basis)
                                .and_then(|e| {
                                    chart_adapter::vector_choices(e)
                                        .into_iter()
                                        .next()
                                        .map(|v| v.0)
                                })
                                .into_iter()
                                .collect(),
                        }
                    }
                    ChartAction::Sensitivity => {
                        d.source = ChartSource::Sensitivity {
                            outputs: self
                                .runtime
                                .data
                                .table
                                .as_ref()
                                .map_or_else(Vec::new, |t| t.basis.definition.outputs.clone()),
                        }
                    }
                    ChartAction::Select(choice) => { choice.apply(&mut d.source); }
                    ChartAction::Distribution(vector) => {
                        if let Some(distribution) = &mut d.distribution {
                            distribution.vector = vector;
                        }
                    }
                    ChartAction::Hide(i) => {
                        if d.hidden.contains(&i) {
                            d.hidden.retain(|v| *v != i);
                        } else {
                            d.hidden.push(i);
                        }
                    }
                    ChartAction::ToggleScale(x) => {
                        let axis = if x {
                            &mut d.options.x
                        } else {
                            &mut d.options.y
                        };
                        axis.scale = if axis.scale == ChartAxisScale::Linear {
                            ChartAxisScale::Log10
                        } else {
                            ChartAxisScale::Linear
                        };
                        axis.ticks = ChartAxisTicks::Auto;
                    }
                    ChartAction::ToggleBounds(x) => {
                        let axis = if x {
                            &mut d.options.x
                        } else {
                            &mut d.options.y
                        };
                        axis.bounds = if matches!(axis.bounds, ChartAxisBounds::Auto) {
                            ChartAxisBounds::Fixed {
                                min: ChartFiniteValue::try_from(0.).unwrap(),
                                max: ChartFiniteValue::try_from(1.).unwrap(),
                            }
                        } else {
                            ChartAxisBounds::Auto
                        };
                    }
                    ChartAction::CycleTicks(x) => {
                        let axis = if x {
                            &mut d.options.x
                        } else {
                            &mut d.options.y
                        };
                        axis.ticks = match (axis.scale, axis.ticks) {
                            (ChartAxisScale::Linear, ChartAxisTicks::Auto) => {
                                ChartAxisTicks::LinearStep {
                                    step: ChartFiniteValue::try_from(1.).unwrap(),
                                }
                            }
                            (_, ChartAxisTicks::Density { .. }) => ChartAxisTicks::Auto,
                            (ChartAxisScale::Log10, ChartAxisTicks::Auto) => {
                                ChartAxisTicks::LogDecades
                            }
                            (ChartAxisScale::Log10, ChartAxisTicks::LogDecades) => {
                                ChartAxisTicks::LogSubdivisions { count: 5 }
                            }
                            _ => ChartAxisTicks::Density { count: 6 },
                        };
                    }
                    ChartAction::Legend(v) => d.options.legend = v,
                    ChartAction::Grid => d.options.grid = !d.options.grid,
                    ChartAction::RemoveReference(id) => d.options.references.retain(|r| r.id != id),
                    ChartAction::StyleEnabled(key, enabled) => {
                        if !set_style_enabled(&mut d, &key, enabled) { return; }
                        if enabled {
                            let Some(index) = style_sources(&d).iter().position(|(candidate, _)| candidate == &key) else { return; };
                            let Some(style) = d.options.styles.iter().find(|style| style.key == key) else { return; };
                            let color = style.color;
                            let thickness = style.thickness;
                            for (channel, value) in color.into_iter().enumerate() {
                                self.set_field(style_field(index, channel), value.to_string(), window, cx);
                            }
                            self.set_field(style_field(index, 4), thickness.get().to_string(), window, cx);
                            self.set_field(style_field(index, 5), format!("{:08X}", u32::from_be_bytes(color)), window, cx);
                        }
                    }
                    ChartAction::StyleLine(key, line) => {
                        let Some(style) = d.options.styles.iter_mut().find(|style| style.key == key) else { return; };
                        if !style_controls(d.kind, &key, style.marker).line { return; }
                        style.line = line;
                    }
                    ChartAction::StyleMarker(key, marker) => {
                        let Some(style) = d.options.styles.iter_mut().find(|style| style.key == key) else { return; };
                        if !style_controls(d.kind, &key, style.marker).marker { return; }
                        style.marker = marker;
                    }
                    ChartAction::BinScale(scale) => {
                        if let Some(distribution) = &mut d.distribution {
                            distribution.scale = scale;
                        }
                    }
                    ChartAction::ApplyBins => {
                        if let Some(distribution) = &mut d.distribution {
                            let value = self.field(7, cx);
                            let bins = match self.bin_draft.unwrap_or(distribution.bins) {
                                DistributionBins::Auto => Ok(DistributionBins::Auto),
                                DistributionBins::Count { .. } => value
                                    .trim()
                                    .parse::<u16>()
                                    .map(|count| DistributionBins::Count { count })
                                    .map_err(|_| "Invalid bin count."),
                                DistributionBins::Width { .. } => value
                                    .trim()
                                    .parse::<f64>()
                                    .map_err(|_| "Invalid bin width.")
                                    .and_then(|n| {
                                        ChartFiniteValue::try_from(n)
                                            .map_err(|_| "Invalid bin width.")
                                    })
                                    .map(|width| DistributionBins::Width { width }),
                            }
                            .and_then(|b| b.validate().map(|()| b));
                            match bins {
                                Ok(b) => match chart_adapter::validate_histogram_bins(
                                    &self.runtime.data,
                                    distribution,
                                    b,
                                ) {
                                    Ok(()) => {
                                        distribution.bins = b;
                                        self.bin_draft = None;
                                    }
                                    Err(e) => {
                                        self.error = Some(e);
                                        cx.notify();
                                        return;
                                    }
                                },
                                Err(e) => {
                                    self.error = Some(e.into());
                                    cx.notify();
                                    return;
                                }
                            }
                        }
                    }
                    _ => {}
                }
                if previous.source != d.source
                    || previous.distribution.as_ref().map(|v| &v.vector)
                        != d.distribution.as_ref().map(|v| &v.vector)
                    || previous.kind != d.kind
                {
                    preserve_hidden(&previous, &mut d);
                }
                if editing {
                    self.draft = Some(d);
                } else if let Err(e) = self.save(d, cx) {
                    self.error = Some(e);
                }
            }
        }
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }
}

#[derive(Clone)]
struct Runtime {
    identity: Option<(
        calculation_pad::DocumentId,
        calculation_pad::DocumentIncarnation,
    )>,
    host: Option<HostAuthorityReceipt>,
    revision: Option<u64>,
    definition: Option<ChartDefinition>,
    data: ChartRuntime,
}
impl Runtime {
    fn read(pad: &CalculationPadView) -> Self {
        let session = pad
            .session
            .as_ref()
            .filter(|s| pad.open && !pad.transition_pending && s.pending_transition().is_none());
        Self {
            identity: session.and_then(|s| s.current_id().zip(s.document_incarnation())),
            host: pad.host_authority_receipt(),
            revision: session.and_then(|s| s.revision()),
            definition: session
                .and_then(|s| s.view_metadata())
                .and_then(|v| v.chart.clone()),
            data: ChartRuntime {
                evaluation: session.and_then(|s| s.displayed_evaluation()),
                basis: session.and_then(|s| s.evaluation_basis()),
                table: session.and_then(|s| s.sensitivity_table()),
            },
        }
    }
}
enum Intent {
    Dock,
    Raise(HostAuthorityReceipt),
}
struct Pending {
    target: AnyWindowHandle,
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    intent: Intent,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.owner.retire();
    }
}
#[derive(Clone)]
struct Ticket {
    mount: utility_mount::MountReceipt,
    revision: u64,
}
pub(in crate::gpui_frontend) struct ChartsView {
    root: WeakEntity<RootWindow>,
    pad: WeakEntity<CalculationPadView>,
    _observe: Subscription,
    jump: Option<chart_jump::Panel>,
    selector: Option<chart_jump::Selector>,
    selector_focus: FocusHandle,
    selector_anchors: [FocusHandle; 3],
    edit_revision: u64,
    host: AnyWindowHandle,
    identity: Option<NativeWindow>,
    open: bool,
    native: bool,
    geometry: Option<utility_host::PadChildGeometry>,
    attached_collapsed: bool,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pending: Option<Pending>,
    revision: u64,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    scroll: ScrollHandle,
    runtime: Runtime,
    inputs: Vec<Entity<InputState>>,
    _reference_search_observer: Subscription,
    reference_scroll: ScrollHandle,
    reference_edit: Option<ReferenceEdit>,
    draft: Option<ChartDefinition>,
    error: Option<String>,
    chart_view: ChartView,
    bin_draft: Option<DistributionBins>,
    bar_edit: Option<(usize, ChartStamp)>,
    tooltip: Option<String>,
    dragging: Option<Point<Pixels>>,
    summary_open: bool,
    summary_row: usize,
    summary_focus: FocusHandle,
}
impl CalculationPadView {
    pub(super) fn open_charts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(origin) = self.host_authority_receipt() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(root_host) = root.read(cx).root_window else {
            return;
        };
        let pad = cx.entity();
        if let Some(view) = root
            .read(cx)
            .charts
            .clone()
            .filter(|view| view.read(cx).open)
        {
            view.update(cx, |view, cx| {
                if view.pending.is_some() {
                    return;
                }
                if view.native {
                    if let Some(native) = view
                        .identity
                        .filter(|native| native_window_is_valid(*native))
                        && current_foreground_identity() == Some(origin.native.identity)
                    {
                        let _ = activate_native_window(native);
                    }
                } else if view.host == window.window_handle() {
                    view.mount_workspace(cx);
                    view.focus.focus(window, cx);
                } else {
                    view.request_root(origin.native, root_host, Intent::Raise(origin), cx);
                }
            });
            return;
        }
        let runtime = Runtime::read(self);
        let host = window.window_handle();
        let inherited = self.presentation == calculation_pad_host::Presentation::Popout;
        let child = cx.new(|cx| {
            ChartsView::new(
                root.downgrade(),
                pad,
                runtime,
                host,
                origin.native,
                window,
                cx,
            )
        });
        root.update(cx, |root, cx| {
            root.charts = Some(child.clone());
            cx.notify();
        });
        child.update(cx, |view, cx| {
            if inherited {
                view.pop_out(Some(origin), cx);
            } else {
                view.mount_workspace(cx);
                view.focus.focus(window, cx);
            }
        });
    }
}
impl ChartsView {
    fn new(
        root: WeakEntity<RootWindow>,
        pad: Entity<CalculationPadView>,
        runtime: Runtime,
        host: AnyWindowHandle,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&pad, |view, pad, cx| {
            if !view.open {
                return;
            }
            let runtime = Runtime::read(pad.read(cx));
            if view.runtime.data.basis != runtime.data.basis
                || view.runtime.data.table.as_ref().map(|t| &t.basis)
                    != runtime.data.table.as_ref().map(|t| &t.basis)
            {
                view.bar_edit = None;
            }
            if view.runtime.data.basis != runtime.data.basis {
                view.summary_row = 0;
                view.tooltip = None;
            }
            if view.runtime.identity != runtime.identity
                || view.runtime.definition != runtime.definition
            {
                view.draft = None;
                view.reference_edit = None;
                view.bin_draft = None;
                view.bar_edit = None;
                if view.runtime.identity != runtime.identity {
                    view.chart_view.reset();
                    view.tooltip = None;
                    view.dragging = None;
                }
            }
            view.runtime = runtime;
            if view.selector.as_ref().is_some_and(|selector| !selector.runtime_current(&view.runtime)
                || selector.expected != view.definition().source) {
                view.selector = None;
            }
            view.revision = view.revision.wrapping_add(1);
            cx.notify();
        });
        let inputs: Vec<Entity<InputState>> = (0..=REFERENCE_SEARCH_FIELD)
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        let reference_search_observer = cx.observe(&inputs[REFERENCE_SEARCH_FIELD], |_, _, cx| cx.notify());
        let owner = utility_mount::MountOwner::default();
        Self {
            root,
            pad: pad.downgrade(),
            _observe: observer,
            jump: None,
            selector: None,
            selector_focus: cx.focus_handle(),
            selector_anchors: std::array::from_fn(|_| cx.focus_handle()),
            edit_revision: 0,
            host,
            identity: Some(native),
            open: true,
            native: false,
            geometry: None,
            attached_collapsed: false,
            mount: owner.attach(),
            owner,
            pending: None,
            revision: 0,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            runtime,
            inputs,
            _reference_search_observer: reference_search_observer,
            reference_scroll: ScrollHandle::new(),
            reference_edit: None,
            draft: None,
            error: None,
            chart_view: Default::default(),
            bin_draft: None,
            bar_edit: None,
            tooltip: None,
            dragging: None,
            summary_open: true,
            summary_row: 0,
            summary_focus: cx.focus_handle(),
        }
    }
    fn attached(&self) -> Option<MountIdentity> {
        (self.open && !self.native && self.mount.is_current()).then_some(MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }
    fn popup(&self) -> Option<RetiringHashWindow> {
        (self.open && self.native).then_some(RetiringHashWindow {
            window: self.host,
            native_window: self.identity,
        })
    }
    fn owns(&self, ticket: &Ticket, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.host != window.window_handle()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        let Some(native) = self.identity else {
            return false;
        };
        self.open
            && (self.native || !self.attached_collapsed)
            && self.pending.is_none()
            && !root.restart_admission.is_fenced()
            && self.mount.matches(&ticket.mount)
            && self.mount.is_current()
            && self.revision == ticket.revision
            && root
                .charts
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            && checked_native_window(window).ok().flatten() == Some(native)
            && current_foreground_identity() == Some(native.identity)
            && (self.native
                || (root.root_window == Some(self.host)
                    && root.floating_workspace_host_is_current()
                    && root.floating_workspace.mounted_identity(KEY) == self.attached()
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && (root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                        || (self.selector.is_some()
                            && self.selector_focus.contains_focused(window, cx)
                            && context_stack_has_primary(&window.context_stack(), "CalculationChartSelector")
                            && !root.root_menu_or_dialog_open(&window.context_stack())))))
    }
    pub(in crate::gpui_frontend) fn native_geometry(&self) -> Option<(&utility_host::ShellGeometry, AnyWindowHandle)> {
        let geometry = self.geometry.as_ref()?.shell();
        (self.open && self.native && self.identity == Some(geometry.native)
            && geometry.receipt.is_current()).then_some((geometry, self.host))
    }

    pub(in crate::gpui_frontend) fn native_geometry_slot(&mut self) -> &mut Option<utility_host::PadChildGeometry> {
        &mut self.geometry
    }

    fn attach_geometry(&mut self, setup: &utility_host::PadChildGeometrySetup) {
        if let Some(native) = self.identity {
            self.geometry = setup.attach(native, self.mount.clone());
        }
    }

    fn retire_geometry(&mut self, cx: &mut Context<Self>) {
        utility_host::retire_pad_child_geometry(
            &mut self.geometry, utility_host::PadChildKind::Charts, self.root.clone(), cx,
        );
    }

    fn bind(&mut self, native: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_geometry(cx);
        let values: Vec<_> = self
            .inputs
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        self.inputs = values
            .into_iter()
            .map(|value| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(value, window, cx);
                    input
                })
            })
            .collect();
        self._reference_search_observer = cx.observe(&self.inputs[REFERENCE_SEARCH_FIELD], |_, _, cx| cx.notify());
        self.mount = self.owner.attach();
        self.host = window.window_handle();
        self.identity = checked_native_window(window).ok().flatten();
        self.native = native;
        self.pending = None;
        self.focus.focus(window, cx);
        self.mount_workspace(cx);
        cx.notify();
    }
    fn mount_workspace(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let id = cx.entity_id();
        let mount = self.attached();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .charts
                    .as_ref()
                    .is_none_or(|view| view.entity_id() != id)
                    || root.charts_mount(cx) != mount
                {
                    return;
                }
                if let Some(mount) = mount {
                    root.floating_workspace.mount(KEY, mount);
                    root.seed_calculation_pad_child_attached_size(KEY);
                    root.floating_workspace.raise(KEY);
                } else {
                    root.floating_workspace.unmount(KEY);
                }
                cx.notify();
            });
        });
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        self.retire_geometry(cx);
        self.cancel_pending(cx);
        let popup = self.popup();
        self.open = false;
        self.owner.retire();
        self.pending = None;
        let root = self.root.clone();
        let id = cx.entity_id();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .charts
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == id)
                {
                    root.charts = None;
                    root.floating_workspace.unmount(KEY);
                    cx.notify();
                }
            });
        });
        if let Some(popup) = popup {
            self.retire(popup, cx);
        }
        cx.notify();
    }
    fn retire(&self, popup: RetiringHashWindow, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let handle = popup.window;
        let native = popup.native_window;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.calculation_pad_retiring_windows.push(popup);
                cx.notify();
            });
            let _ = handle.update(cx, |_, window, _| {
                if checked_native_window(window).ok().flatten() == native {
                    window.remove_window();
                }
            });
            if wait_for_hash_window_retirement(cx, native).await {
                let _ = root.update(cx, |root, cx| {
                    root.calculation_pad_retiring_windows
                        .retain(|item| item.window != handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pop_out(&mut self, origin: Option<HostAuthorityReceipt>, cx: &mut Context<Self>) {
        let owner = cx.entity();
        let mount = self.mount.clone();
        let Some(source) = self.identity else {
            return;
        };
        cx.defer(move |app| {
            let view = owner.read(app);
            let Some(root) = view.root.upgrade() else {
                return;
            };
            let state = root.read(app);
            let inherited = origin.is_some();
            let current = state.charts.as_ref() == Some(&owner)
                && view.open
                && !view.native
                && view.mount.matches(&mount)
                && mount.is_current()
                && !state.restart_admission.is_fenced()
                && current_foreground_identity() == Some(source.identity)
                && match origin.as_ref() {
                    Some(receipt) => state.calculation_pad_view.as_ref().is_some_and(|pad| {
                        let pad = pad.read(app);
                        receipt.matches_view(pad)
                            && pad.open
                            && !pad.transition_pending
                            && receipt.host_receipt.as_ref().is_some_and(|host| {
                                state.calculation_pad_native_host_is_current(
                                    host,
                                    receipt.host,
                                    source,
                                )
                            })
                    }),
                    None => {
                        state.floating_workspace.mounted_identity(KEY) == view.attached()
                            && state.floating_workspace.focused_window() == Some(KEY)
                            && state.floating_workspace_host_is_current()
                    }
                };
            if !current {
                if inherited {
                    owner.update(app, |view, cx| view.close(cx));
                }
                return;
            }
            let Some(_permit) = state.restart_admission.admit() else {
                return;
            };
            let geometry = utility_host::PadChildGeometrySetup::new(
                state, utility_host::PadChildKind::Charts,
            );
            let (client, minimum) = utility_host::PadChildKind::Charts.native_sizes();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(
                    size(px(client.width), px(client.height)),
                    app,
                )),
                window_min_size: Some(size(px(minimum.width), px(minimum.height))),
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let candidate = owner.clone();
            let weak = owner.downgrade();
            let result = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                window.on_window_should_close(app, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.native && view.host == window.window_handle() {
                            // The platform is already removing this exact host.
                            view.native = false;
                            view.close(cx);
                        }
                    });
                    true
                });
                candidate
            });
            let error = match result {
                Ok((target, _)) => {
                    let native = target
                        .update(app, |_, window, _| checked_native_window(window).ok().flatten())
                        .ok()
                        .flatten();
                    if let Some(native) = native {
                        geometry.restore(native);
                    }
                    let moved = target
                        .update(app, |_, window, app| {
                            if native.is_none() || checked_native_window(window).ok().flatten() != native {
                                return false;
                            }
                            owner.update(app, |view, cx| {
                                if !view.open || !mount.is_current() || !view.mount.matches(&mount)
                                {
                                    return false;
                                }
                                view.bind(true, window, cx);
                                view.attach_geometry(&geometry);
                                true
                            })
                        })
                        .unwrap_or(false);
                    if moved {
                        return;
                    }
                    let _ = target.update(app, |_, window, _| window.remove_window());
                    "Could not verify the Charts window.".into()
                }
                Err(error) => format!("Could not open Charts: {error}"),
            };
            owner.update(app, |view, cx| {
                if inherited {
                    let _ = view
                        .pad
                        .update(cx, |pad, cx| pad.report_host_message(&error, cx));
                    view.close(cx);
                } else {
                    view.error = Some(error);
                    cx.notify();
                }
            });
        });
    }

    fn request_root(
        &mut self,
        source: NativeWindow,
        target: AnyWindowHandle,
        intent: Intent,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some((ack, accepted)) = root.root_visibility.request_utility_visible(
            utility_mount::UtilityKind::CalculationCharts,
            gesture,
            receipt.clone(),
        ) else {
            self.error = Some("Could not show the launcher.".into());
            return;
        };
        self.pending = Some(Pending {
            target,
            owner,
            receipt: receipt.clone(),
            intent,
        });
        let mount = self.mount.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let delivered = target
                .update(cx, |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !mount.is_current()
                            || !view.mount.matches(&mount)
                            || !view.open
                            || view
                                .pending
                                .as_ref()
                                .is_none_or(|pending| !pending.receipt.matches(&receipt))
                        {
                            return false;
                        }
                        let Some(native) = checked_native_window(window).ok().flatten() else {
                            return false;
                        };
                        let Some(root) = view.root.upgrade() else {
                            return false;
                        };
                        if revision == 0
                            || current_foreground_identity() != Some(native.identity)
                            || window.has_active_dialog(cx)
                            || !native_window_is_valid(source)
                            || !root
                                .read(cx)
                                .root_visibility
                                .is_current_visible_revision(revision, native)
                            || root
                                .read(cx)
                                .charts_destination_inner(view, &receipt, target.window_id(), cx)
                                .is_none()
                        {
                            return false;
                        }
                        let Some(pending) = view.pending.take() else {
                            return false;
                        };
                        let result = match &pending.intent {
                            Intent::Dock => {
                                let Some(popup) = view.popup() else {
                                    return false;
                                };
                                if popup.native_window != Some(source) {
                                    return false;
                                }
                                view.bind(false, window, cx);
                                view.retire(popup, cx);
                                true
                            }
                            Intent::Raise(_) => {
                                view.focus.focus(window, cx);
                                view.mount_workspace(cx);
                                true
                            }
                        };
                        if !result {
                            view.error = Some(STALE.into());
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);
            if !delivered {
                let _ = weak.update(cx, |view, cx| {
                    if view
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.receipt.matches(&receipt))
                    {
                        view.pending = None;
                        view.error = Some("The launcher could not accept this request.".into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn charts_native(&self, cx: &App) -> Option<RetiringHashWindow> {
        self.charts.clone()?.read(cx).popup()
    }
    pub(in crate::gpui_frontend) fn charts_mount(&self, cx: &App) -> Option<MountIdentity> {
        self.charts.clone()?.read(cx).attached()
    }
    pub(in crate::gpui_frontend) fn charts_own_focus(&self, window: &Window, cx: &App) -> bool {
        self.charts.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && (state.focus.contains_focused(window, cx)
                    || state.resize_focus.is_focused(window))
        })
    }
    pub(in crate::gpui_frontend) fn charts_resize_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.charts.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && !state.attached_collapsed
                && state.resize_focus.is_focused(window)
        })
    }
    pub(in crate::gpui_frontend) fn focus_charts(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.charts.clone() {
            let state = view.read(cx);
            let focus = if resize && !state.attached_collapsed {
                state.resize_focus.clone()
            } else {
                state.focus.clone()
            };
            if state.attached().is_some() && (resize || !focus.contains_focused(window, cx)) {
                focus.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn charts_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let view = self.charts.as_ref()?.read(cx);
        self.charts_destination_inner(view, receipt, window, cx)
    }
    fn charts_destination_inner(
        &self,
        view: &ChartsView,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let pending = view.pending.as_ref()?;
        if self.root_window != Some(pending.target)
            || pending.target.window_id() != window
            || !view.open
            || !view.mount.is_current()
            || self.restart_admission.is_fenced()
            || !pending.receipt.matches(receipt)
            || !receipt.is_current()
        {
            return None;
        }
        match &pending.intent {
            Intent::Dock => (view.native && view.identity.is_some_and(native_window_is_valid))
                .then(|| view.focus.clone()),
            Intent::Raise(origin) => {
                let pad = self.calculation_pad_view.as_ref()?.read(cx);
                (!view.native
                    && view.host == pending.target
                    && pad.open
                    && !pad.transition_pending
                    && origin.matches_view(pad)
                    && origin
                        .liveness
                        .as_ref()
                        .is_some_and(|live| live.load(Ordering::Acquire)))
                .then(|| view.focus.clone())
            }
        }
    }
    pub(in crate::gpui_frontend) fn focus_charts_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(focus) = self.charts_destination(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        focus.focus(window, cx);
        focus.is_focused(window)
    }
}
impl RootWindow {
    fn close_attached_charts(&mut self, mount: MountIdentity, cx: &mut Context<Self>) {
        if self.charts_mount(cx) != Some(mount) { return; }
        let Some(view) = self.charts.clone() else { return; };
        let expected = view.clone();
        super::sensitivity::defer_pad_companion_close(cx, view, move |state, app| {
            state.charts.as_ref() == Some(&expected) && state.charts_mount(app) == Some(mount)
        }, |view, cx| view.close(cx));
    }

    pub(in crate::gpui_frontend) fn charts_can_resize(&self, cx: &App) -> bool {
        self.charts.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some() && !state.attached_collapsed
        })
    }

    fn toggle_charts_title(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || !self.floating_workspace_host_is_current()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(view) = self.charts.clone() else {
            return;
        };
        let state = view.read(cx);
        if state.host != window.window_handle()
            || state.pending.is_some()
            || !self
                .floating_workspace
                .prepare_title_toggle(KEY, mount, !state.attached_collapsed)
        {
            return;
        }
        view.update(cx, |state, cx| {
            state.attached_collapsed = !state.attached_collapsed;
            state.focus.focus(window, cx);
            state.revision = state.revision.wrapping_add(1);
            cx.notify();
        });
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn render_charts(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let view = self.charts.clone()?;
        let state = view.read(cx);
        let mount = state.attached()?;
        let key = KEY;
        let id = view.entity_id();
        let collapsed = state.attached_collapsed;
        let focus = state.focus.clone();
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let collapse_disabled = state.pending.is_some();
        let fitted = self
            .floating_workspace
            .fit_client_window_with_compact_title(
                key,
                DEFAULT_SIZE,
                collapsed.then_some(COMPACT_TITLE),
            )?;
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let title = div()
            .id(("calculation-charts-title", id))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(TITLE)
                    .id("calculation-charts-title-label")
                    .text_size(px(metrics.heading_text_size)),
            );
        let title = div()
            .flex()
            .flex_shrink_0()
            .h(px(ATTACHED_TITLE_HEIGHT))
            .items_center()
            .w_full()
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(if focused {
                palette.control_active_fill
            } else {
                palette.panel_surface
            }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(
                Button::new(("calculation-charts-collapse", id))
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(if collapsed {
                        "Expand Charts"
                    } else {
                        "Collapse Charts"
                    })
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .disabled(collapse_disabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.toggle_charts_title(mount, window, cx);
                    })),
            )
            .child(floating_workspace::pointer_region(
                title,
                movement,
                if collapsed {
                    fitted.drag_visible_size()
                } else {
                    fitted
                },
                cx,
            ))
            .child(
                Button::new(("calculation-charts-close-title", id))
                    .label("×")
                    .accessibility_label("Close Charts")
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.close_attached_charts(mount, cx);
                    })),
            );
        let mut content = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden();
        if !collapsed {
            let resizing =
                self.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Resize)?;
            let grip = div()
                .id(("calculation-charts-resize", id))
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .track_focus(&resize_focus)
                .tab_index(0)
                .role(Role::Button)
                .aria_label("Resize Charts")
                .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers == Modifiers::default()
                        && root.resize_floating_workspace_by_key(
                            key,
                            mount,
                            event.keystroke.key.as_str(),
                            window,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                    }
                }))
                .child(Label::new("↘").id("calculation-charts-resize-label"));
            content = content
                .child(view)
                .child(floating_workspace::pointer_region(
                    grip, resizing, fitted, cx,
                ));
        }
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("calculation-charts-viewer-{id}")),
                TITLE,
                fitted.relative_to(self.root_scroll.bounds().origin),
                appearance::to_hsla(palette.window_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                content,
            )
            .key_context("CalculationCharts")
            .track_focus(&focus)
            .when(collapsed, |frame| {
                frame.on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default()
                        && !event.is_held
                        && root.charts_mount(cx) == Some(mount)
                        && root.charts_own_focus(window, cx)
                    {
                        root.close_attached_charts(mount, cx);
                        cx.stop_propagation();
                    }
                }))
            })
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx);
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element(),
        )
    }
}
