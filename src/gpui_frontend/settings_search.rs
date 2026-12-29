//! Retained Search Results preferences backed by canonical scoped Settings transactions.
use super::*;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::component::{Sizable as _, Size};
use settings_navigation::Target;
use multi_launcher::settings::{JumpPreferences, JumpPreferencesSnapshot, MainRouteEdit, MainRouteSnapshot};
use multi_launcher::{JumpSaveEvent, JumpSaveTicket};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};

pub(super) const SEARCH_INPUT_COUNT: usize = 16;
pub(super) const WAIT: &str = "Wait for Search and Launcher settings to finish.";

fn conditional_search_focus(target: Target, grid: bool, follow_mouse: bool, static_enabled: bool) -> Target {
    use Target::*;
    match target {
        Rows | Columns | Respect | PluginOptOut if !grid => Grid,
        StaticPosition | StaticX | StaticY | StaticWidth | StaticHeight if follow_mouse => FollowMouse,
        StaticX | StaticY | StaticWidth | StaticHeight if !static_enabled => StaticPosition,
        _ => target,
    }
}

#[derive(Clone, Copy)]
enum SettingRow {
    Scale(usize, Target, Target, &'static str, &'static str),
    JumpToggle,
    JumpReset,
    Text(Target, usize, &'static str),
    Checkbox(Target, Field, &'static str),
    CheckboxGroup(&'static [(Target, Field, &'static str)]),
    Number(Target, usize, &'static str),
    NumberGroup(&'static [(Target, usize, &'static str, &'static str)]),
    GridSize,
    Offscreen,
}

impl SettingRow {
    fn contains(self, target: Target) -> bool {
        match self {
            Self::Scale(_, slider, value, ..) => target == slider || target == value,
            Self::JumpToggle => target == Target::JumpMode,
            Self::JumpReset => target == Target::JumpReset,
            Self::Checkbox(row_target, ..) | Self::Number(row_target, ..) | Self::Text(row_target, ..) => row_target == target,
            Self::CheckboxGroup(fields) => fields.iter().any(|(field_target, ..)| *field_target == target),
            Self::NumberGroup(fields) => fields.iter().any(|(field_target, ..)| *field_target == target),
            Self::Offscreen => matches!(target, Target::OffscreenX | Target::OffscreenY),
            Self::GridSize => matches!(target, Target::Rows | Target::Columns),
        }
    }

    fn checkbox_field(self, target: Target) -> Option<Field> {
        match self {
            Self::Checkbox(row_target, field, _) if row_target == target => Some(field),
            Self::CheckboxGroup(fields) => fields.iter()
                .find(|(field_target, ..)| *field_target == target)
                .map(|(_, field, _)| *field),
            _ => None,
        }
    }

    fn number_input(self, target: Target) -> Option<usize> {
        match self {
            Self::Scale(index, _, value, ..) if target == value => Some(slider_input(index)),
            Self::Text(row_target, input, _) | Self::Number(row_target, input, _) if row_target == target => Some(input),
            Self::NumberGroup(fields) => fields
                .iter()
                .find(|(field_target, ..)| *field_target == target)
                .map(|(_, input, ..)| *input),
            Self::Offscreen => match target {
                Target::OffscreenX => Some(14),
                Target::OffscreenY => Some(15),
                _ => None,
            },
            Self::GridSize => match target {
                Target::Rows => Some(8),
                Target::Columns => Some(3),
                _ => None,
            },
            _ => None,
        }
    }
}

const STATIC_GEOMETRY_FIELDS: &[(Target, usize, &str, &str)] = &[
    (Target::StaticX, 4, "X", "Static position X"),
    (Target::StaticY, 5, "Y", "Static position Y"),
    (Target::StaticWidth, 6, "W", "Static window width"),
    (Target::StaticHeight, 7, "H", "Static window height"),
];

const LAUNCHER_BRANDING_FIELDS: &[(Target, Field, &str)] = &[
    (Target::LauncherIcon, Field::LauncherIcon, "Show Launcher Icon"),
    (Target::LauncherTitle, Field::LauncherTitle, "Show Launcher Title"),
];

// The first two sliders belong to Launcher Window. Search weights share the
// same numeric editors and save transaction as the rest of Search & Results.
fn slider_input(index: usize) -> usize {
    match index {
        0 | 1 => 10 + index,
        2 | 3 => index - 2,
        _ => unreachable!("unknown Settings slider"),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Projection {
    Search,
    Launcher,
}

// Indexed by the retained editor slot, independent of grid and placement visibility.
const INPUT_ORDER: [u16; 16] = [3, 5, 7, 10, 14, 15, 16, 17, 9, 12, 20, 22, 5, 6, 10, 11];
// Jump preferences have a separate save transaction and occupy slots 12 and 13.
const ORDINARY_SLOTS: [usize; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 15];

fn reveal_projection_row(
    viewport: Bounds<Pixels>,
    mut row: Bounds<Pixels>,
    offset: Pixels,
    max: Pixels,
) -> (Pixels, Bounds<Pixels>) {
    // ScrollHandle stores child layout bounds before its own scroll transform.
    row.origin.y += offset;
    let next = settings_navigation::reveal_control_offset(viewport, row, offset, max);
    row.origin.y += next - offset;
    (next, row)
}

fn checkbox_order(field: Field, follow_mouse: bool) -> Option<u16> {
    Some(match field {
        Field::QueryAutocomplete | Field::AlwaysOnTop => 1,
        Field::LauncherIcon => 2,
        Field::LauncherTitle => 3,
        Field::FollowMouse => 12,
        Field::StaticLocationEnabled if !follow_mouse => 13,
        Field::MatchExact => 6,
        Field::GridEnabled => 8,
        Field::GridRespectCapability => 11,
        _ => return None,
    })
}

fn rendered_settings_rows(projection: Projection, grid: bool, static_geometry: bool) -> impl Iterator<Item = SettingRow> {
    use SettingRow::{Checkbox, CheckboxGroup, GridSize, Number, NumberGroup, Text};
    let rows: &[SettingRow] = match projection {
        Projection::Search => &[
        Checkbox(Target::Autocomplete, Field::QueryAutocomplete, "Enable query autocomplete"),
        SettingRow::Scale(2, Target::Fuzzy, Target::FuzzyValue, "Fuzzy weight", "Fuzzy weight value"),
        SettingRow::Scale(3, Target::Usage, Target::UsageValue, "Usage weight", "Usage weight value"),
        Checkbox(Target::Exact, Field::MatchExact, "Match exact"),
        Number(Target::Page, 2, "Page jump"),
        Checkbox(Target::Grid, Field::GridEnabled, "Display results in grid layout"),
        GridSize,
        Checkbox(Target::Respect, Field::GridRespectCapability, "Respect plugin list/grid capability"),
        Text(Target::PluginOptOut, 9, "Force list for plugins (comma separated)"),
        ],
        Projection::Launcher => &[
        Checkbox(Target::AlwaysOnTop, Field::AlwaysOnTop, "Always on top"),
        CheckboxGroup(LAUNCHER_BRANDING_FIELDS),
        SettingRow::JumpToggle,
        Text(Target::JumpChord, 12, "Jump activation chord"),
        Text(Target::JumpAlphabet, 13, "Jump hint alphabet"),
        SettingRow::JumpReset,
        SettingRow::Offscreen,
        Checkbox(Target::FollowMouse, Field::FollowMouse, "Follow mouse"),
        Checkbox(Target::StaticPosition, Field::StaticLocationEnabled, "Use static position"),
        NumberGroup(STATIC_GEOMETRY_FIELDS),
        SettingRow::Scale(0, Target::QueryScale, Target::QueryScaleValue, "Query scale", "Query scale value"),
        SettingRow::Scale(1, Target::ListScale, Target::ListScaleValue, "List scale", "List scale value"),
        ],
    };
    rows.iter().copied().filter(move |row| match row {
        GridSize | Checkbox(Target::Respect, ..) | Text(Target::PluginOptOut, ..) => grid,
        NumberGroup(_) => static_geometry,
        _ => true,
    })
}

#[derive(Clone, Debug, PartialEq)]
struct Values {
    autocomplete: bool,
    exact: bool,
    fuzzy: f32,
    usage: f32,
    page: usize,
    grid: bool,
    rows: usize,
    plugin_opt_out: Vec<String>,
    columns: usize,
    respect: bool,
    always_on_top: bool,
    query_scale: f32,
    list_scale: f32,
    show_launcher_icon: bool,
    show_launcher_title: bool,
    follow_mouse: bool,
    offscreen: Option<(i32, i32)>,
    static_enabled: bool,
    static_position: Option<(i32, i32)>,
    static_size: Option<(i32, i32)>,
}
impl Values {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            autocomplete: settings.query_autocomplete,
            exact: settings.match_exact,
            fuzzy: settings.fuzzy_weight,
            usage: settings.usage_weight,
            page: settings.page_jump,
            grid: settings.query_results_layout.enabled,
            rows: settings.query_results_layout.rows,
            plugin_opt_out: settings.query_results_layout.plugin_opt_out.clone(),
            columns: settings.query_results_layout.cols,
            respect: settings.query_results_layout.respect_plugin_capability,
            always_on_top: settings.always_on_top,
            query_scale: settings.query_scale.unwrap_or(1.0),
            list_scale: settings.list_scale.unwrap_or(1.0),
            show_launcher_icon: settings.show_launcher_icon,
            show_launcher_title: settings.show_launcher_title,
            follow_mouse: settings.follow_mouse,
            offscreen: settings.offscreen_pos,
            static_enabled: settings.static_location_enabled,
            static_position: settings.static_pos,
            static_size: settings.static_size,
        }
    }
    fn resolve_draft(
        &self,
        mut desired: Self,
        texts: &[String; 14],
        placement_text_baseline: &[String; 4],
    ) -> Result<Self, &'static str> {
        desired.offscreen = resolve_offscreen(&texts[12], &texts[13], self.offscreen)?;
        desired.fuzzy = resolve_float(&texts[0], self.fuzzy)?;
        if texts[10] != self.query_scale.to_string() {
            desired.query_scale = resolve_scale(&texts[10])?;
        }
        if texts[11] != self.list_scale.to_string() {
            desired.list_scale = resolve_scale(&texts[11])?;
        }
        desired.usage = resolve_float(&texts[1], self.usage)?;
        desired.page = resolve_count(&texts[2], self.page, true)?;
        desired.rows = resolve_count(&texts[8], self.rows, desired.grid)?;
        desired.plugin_opt_out = resolve_opt_out(&texts[9], &self.plugin_opt_out, desired.grid);
        desired.columns = resolve_count(&texts[3], self.columns, desired.grid)?;
        let placement_edited = desired.follow_mouse != self.follow_mouse
            || desired.static_enabled != self.static_enabled
            || texts[4..8] != *placement_text_baseline;
        if placement_edited {
            if desired.follow_mouse {
                desired.static_enabled = false;
                desired.static_position = None;
                desired.static_size = None;
            } else {
                let (x, y) = desired.static_position.unwrap_or((0, 0));
                let (width, height) = desired.static_size.unwrap_or((400, 220));
                let parse = |index: usize, fallback: i32| resolve_coordinate(&texts[index], fallback, desired.static_enabled);
                desired.static_position = Some((parse(4, x)?, parse(5, y)?));
                desired.static_size = Some((parse(6, width)?, parse(7, height)?));
            }
        }
        Ok(desired)
    }
    fn changes(&self, next: &Self) -> Vec<Change> {
        let mut changes: Vec<Change> = [
            (
                Field::QueryAutocomplete,
                Value::Bool(self.autocomplete),
                Value::Bool(next.autocomplete),
            ),
            (
                Field::MatchExact,
                Value::Bool(self.exact),
                Value::Bool(next.exact),
            ),
            (
                Field::FuzzyWeight,
                Value::Float(self.fuzzy),
                Value::Float(next.fuzzy),
            ),
            (
                Field::UsageWeight,
                Value::Float(self.usage),
                Value::Float(next.usage),
            ),
            (
                Field::PageJump,
                Value::Count(self.page),
                Value::Count(next.page),
            ),
            (
                Field::GridEnabled,
                Value::Bool(self.grid),
                Value::Bool(next.grid),
            ),
            (
                Field::GridRows,
                Value::Count(self.rows),
                Value::Count(next.rows),
            ),
            (
                Field::GridPluginOptOut,
                Value::Strings(self.plugin_opt_out.clone()),
                Value::Strings(next.plugin_opt_out.clone()),
            ),
            (
                Field::GridColumns,
                Value::Count(self.columns),
                Value::Count(next.columns),
            ),
            (
                Field::GridRespectCapability,
                Value::Bool(self.respect),
                Value::Bool(next.respect),
            ),
            (
                Field::QueryScale,
                Value::Float(self.query_scale),
                Value::Float(next.query_scale),
            ),
            (
                Field::ListScale,
                Value::Float(self.list_scale),
                Value::Float(next.list_scale),
            ),
            (
                Field::AlwaysOnTop,
                Value::Bool(self.always_on_top),
                Value::Bool(next.always_on_top),
            ),
            (
                Field::LauncherIcon,
                Value::Bool(self.show_launcher_icon),
                Value::Bool(next.show_launcher_icon),
            ),
            (
                Field::LauncherTitle,
                Value::Bool(self.show_launcher_title),
                Value::Bool(next.show_launcher_title),
            ),
            (Field::OffscreenPosition, Value::OptionalPair(self.offscreen), Value::OptionalPair(next.offscreen)),
        ]
        .into_iter()
        .filter(|(_, old, new)| old != new)
        .map(|(field, baseline, desired)| Change {
            field,
            baseline,
            desired,
        })
        .collect();
        if (self.follow_mouse, self.static_enabled, self.static_position, self.static_size) != (next.follow_mouse, next.static_enabled, next.static_position, next.static_size) {
            changes.extend([
                (Field::FollowMouse, Value::Bool(self.follow_mouse), Value::Bool(next.follow_mouse)),
                (Field::StaticLocationEnabled, Value::Bool(self.static_enabled), Value::Bool(next.static_enabled)),
                (Field::StaticPosition, Value::OptionalPair(self.static_position), Value::OptionalPair(next.static_position)),
                (Field::StaticSize, Value::OptionalPair(self.static_size), Value::OptionalPair(next.static_size)),
            ].into_iter().map(|(field, baseline, desired)| Change { field, baseline, desired }));
        }
        changes
    }
    fn texts(&self) -> [String; 14] {
        let (off_x, off_y) = self.offscreen.unwrap_or((2000, 2000));
        let (x, y) = self.static_position.unwrap_or((0, 0));
        let (width, height) = self.static_size.unwrap_or((400, 220));
        [
            self.fuzzy.to_string(),
            self.usage.to_string(),
            self.page.to_string(),
            self.columns.to_string(),
            x.to_string(), y.to_string(), width.to_string(), height.to_string(),
            self.rows.to_string(), self.plugin_opt_out.join(", "),
            self.query_scale.to_string(), self.list_scale.to_string(),
            off_x.to_string(), off_y.to_string(),
        ]
    }
}
fn resolve_offscreen(x: &str, y: &str, baseline: Option<(i32, i32)>) -> Result<Option<(i32, i32)>, &'static str> {
    let parse = |text: &str| text.trim().parse::<i32>()
        .map_err(|_| "Off-screen position values must be signed 32-bit integers.");
    let pair = (parse(x)?, parse(y)?);
    Ok(if baseline.is_none() && pair == (2000, 2000) { None } else { Some(pair) })
}

fn resolve_scale(text: &str) -> Result<f32, &'static str> {
    text.trim().parse::<f32>().ok().filter(|value| (0.5..=5.0).contains(value))
        .ok_or("Query and list scales must be numbers from 0.5 to 5.")
}

fn resolve_float(text: &str, baseline: f32) -> Result<f32, &'static str> {
    if text == baseline.to_string() {
        return Ok(baseline);
    }
    match text.trim().parse::<f32>() {
        Ok(value) if value.is_finite() && (0.0..=5.0).contains(&value) => Ok(value),
        _ => Err("Weights must be finite numbers from 0 to 5."),
    }
}
fn resolve_count(text: &str, baseline: usize, enabled: bool) -> Result<usize, &'static str> {
    if text == baseline.to_string() {
        return Ok(baseline);
    }
    match text.trim().parse::<usize>() {
        Ok(value) if (1..=100).contains(&value) => Ok(value),
        _ if !enabled => Ok(baseline),
        _ => Err("Page jump and grid dimensions must be whole numbers from 1 to 100."),
    }
}
fn resolve_opt_out(text: &str, baseline: &[String], enabled: bool) -> Vec<String> {
    if !enabled || text == baseline.join(", ") {
        return baseline.to_vec();
    }
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}
fn resolve_coordinate(text: &str, fallback: i32, enabled: bool) -> Result<i32, &'static str> {
    match text.trim().parse::<i32>() {
        Ok(value) => Ok(value),
        Err(_) if !enabled => Ok(fallback),
        Err(_) => Err("Static placement values must be signed 32-bit integers."),
    }
}
fn displayed_static(follow_mouse: bool, static_enabled: bool) -> bool {
    !follow_mouse && static_enabled
}

fn static_geometry_snapshot(metrics: NativeWindowMetrics) -> Option<[i32; 4]> {
    let scale = metrics.scale_factor;
    if !scale.is_finite()
        || scale <= 0.0
        || !metrics.outer.is_valid()
        || metrics.client_width <= 0
        || metrics.client_height <= 0
    {
        return None;
    }
    let to_logical = |physical: i32| {
        let logical = f64::from(physical) / f64::from(scale);
        (logical.is_finite()
            && logical >= f64::from(i32::MIN)
            && logical <= f64::from(i32::MAX))
        .then_some(logical as i32)
    };
    let geometry = [
        to_logical(metrics.outer.left)?,
        to_logical(metrics.outer.top)?,
        to_logical(metrics.client_width)?,
        to_logical(metrics.client_height)?,
    ];
    (geometry[2] > 0 && geometry[3] > 0).then_some(geometry)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RestartDraft {
    jump_dirty: bool,
    baseline: Option<Values>,
    draft: Option<Values>,
    texts: [String; 14],
    placement_text_baseline: [String; 4],
    busy: bool,
}
impl RestartDraft {
    pub(super) fn dirty(&self) -> bool {
        self.jump_dirty || self.baseline != self.draft
            || self
                .baseline
                .as_ref()
                .is_some_and(|base| self.texts[..4] != base.texts()[..4] || self.texts[4..8] != self.placement_text_baseline || self.texts[8..] != base.texts()[8..])
    }
}

struct ScaleSlider {
    state: Entity<SliderState>,
    _subscription: Subscription,
}

pub(super) struct SearchSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    pending_control_sync: Option<PendingControlSync>,
    focus: FocusHandle,
    checkbox_focus: HashMap<Field, FocusHandle>,
    search_scroll: ScrollHandle,
    launcher_scroll: ScrollHandle,
    baseline: Option<Values>,
    draft: Option<Values>,
    inputs: [Entity<InputState>; SEARCH_INPUT_COUNT],
    scales: [Option<ScaleSlider>; 4],
    scale_focus: [FocusHandle; 4],
    placement_text_baseline: [String; 4],
    _subscriptions: Vec<Subscription>,
    reading: bool,
    pending: Option<(SettingsBooleanSaveToken, Vec<Change>)>,
    jump_baseline: Option<JumpPreferencesSnapshot>,
    jump_enabled: bool,
    jump_focus: FocusHandle,
    jump_reset_focus: FocusHandle,
    jump_save_focus: FocusHandle,
    jump_cancel_focus: FocusHandle,
    snapshot_focus: FocusHandle,
    jump_ticket: Option<JumpSaveTicket>,
    footer_jump_pending: Option<u64>,
    jump_wake: Arc<HashWakeSignal>,
    jump_status: Option<String>,
    pending_jump_text: Option<(String, String)>,
    status: Option<String>,
}

#[derive(Clone, Copy)]
enum ControlSyncKind {
    Loaded,
    Saved,
}

struct PendingControlSync {
    receipt: settings_editor::SettingsOperationReceipt,
    values: Values,
    kind: ControlSyncKind,
}
fn jump_sample(alphabet: &multi_launcher::settings::HintAlphabet) -> String {
    use multi_launcher::launcher::jump_mode::{HintMap, TargetGeneration, TargetId, TargetKind, TargetMetadata};
    let targets = (0..5).map(|index| TargetMetadata::new(
        TargetId::root_result(TargetGeneration(0), index),
        format!("Sample {}", index + 1),
        TargetKind::Button,
        index as u64,
    ));
    HintMap::assign_with_alphabet(targets, alphabet)
        .map(|map| map.assignments().iter().map(|assignment| assignment.hint().to_string()).collect::<Vec<_>>().join("  "))
        .unwrap_or_else(|_| "Unavailable".into())
}

impl SearchSettings {
    fn jump_values(&self, cx: &App) -> Result<JumpPreferences, String> {
        JumpPreferences::parse(
            self.jump_enabled,
            self.inputs[12].read(cx).value().as_ref(),
            self.inputs[13].read(cx).value().as_ref(),
        )
    }

    fn jump_dirty(&self, cx: &App) -> bool {
        self.jump_baseline.as_ref().is_some_and(|baseline| {
            self.jump_values(cx).as_ref() != Ok(&baseline.values)
        })
    }

    pub(super) fn jump_pending(&self) -> bool {
        self.jump_ticket.is_some()
    }

    pub(super) fn request_jump_cancel(&self) -> bool {
        self.jump_ticket.as_ref().is_none_or(|ticket| ticket.request_cancel())
    }

    fn save_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() || window.has_active_dialog(cx) || !window.is_window_active() {
            return;
        }
        let Some(baseline) = self.jump_baseline.clone() else { return; };
        let desired = match self.jump_values(cx) {
            Ok(values) => values,
            Err(error) => { self.jump_status = Some(error); cx.notify(); return; }
        };
        if desired == baseline.values {
            self.jump_status = Some("No Jump changes to save.".into());
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let root_state = root.read(cx);
        if !self.shell_installed(window.window_handle().window_id(), cx.entity_id(), cx)
            || !root_state.settings_interaction_current(window, cx)
        {
            return;
        }
        let Some(permit) = root_state.restart_admission.admit() else { return; };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = root_state.capture_settings_operation(
            cx.entity_id(), self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ) else { return; };
        let workers = root_state.settings_save_workers.clone();
        let wake = self.jump_wake.clone();
        let ticket = match workers.begin_jump_preferences_save(
            root_state.settings_path.clone(), baseline, desired,
            Arc::new(move || wake.notify()),
        ) {
            Ok(ticket) => ticket,
            Err(error) => { self.jump_status = Some(error); cx.notify(); return; }
        };
        let id = ticket.id();
        self.attempt = attempt;
        self.jump_ticket = Some(ticket);
        self.jump_status = Some("Saving Jump preferences…".into());
        self.inputs[12].update(cx, |input, cx| input.set_readonly(true, cx));
        self.inputs[13].update(cx, |input, cx| input.set_readonly(true, cx));
        let signal = self.jump_wake.clone();
        let mount = self.mount.clone();
        let section = cx.entity_id();
        let root_owner = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            while signal.wait().await {
                let Some(entity) = weak.upgrade() else { break; };
                let mut terminal = None;
                let _ = entity.update(cx, |view, cx| {
                    let Some(ticket) = view.jump_ticket.as_ref().filter(|ticket| ticket.id() == id) else { return; };
                    let current = receipt.session_current(cx.entity_id(), &view.mount, view.attempt);
                    loop {
                        match ticket.try_recv() {
                            Ok(JumpSaveEvent::ReconciliationRequired(message)) => {
                                if current { view.jump_status = Some(message); cx.notify(); }
                            }
                            Ok(JumpSaveEvent::Completed { result, reconciliation_required }) => {
                                terminal = Some((result, reconciliation_required));
                                break;
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => {
                                terminal = Some((Err("Jump save ended without a receipt. Restart Multi Launcher to reconcile settings.".into()), true));
                                break;
                            }
                        }
                    }
                    if let Some((result, reconciliation_required)) = &terminal {
                        view.jump_ticket = None;
                        if result.is_ok() || !reconciliation_required {
                            workers.acknowledge_boolean_preference_save(id);
                        }
                        if current {
                            match result {
                                Ok(ack) => {
                                    view.jump_enabled = ack.snapshot.values.enabled;
                                    view.pending_jump_text = Some((ack.snapshot.values.chord.canonical_text(), ack.snapshot.values.alphabet.canonical_text()));
                                    view.jump_baseline = Some(ack.snapshot.clone());
                                    view.jump_status = Some("Jump preferences saved and active.".into());
                                }
                                Err(error) => {
                                    view.jump_status = Some(error.clone());
                                    if *reconciliation_required { view.jump_baseline = None; }
                                }
                            }
                        }
                        view.inputs[12].update(cx, |input, cx| input.set_readonly(false, cx));
                        view.inputs[13].update(cx, |input, cx| input.set_readonly(false, cx));
                        cx.notify();
                    }
                });
                if let Some((result, _)) = terminal {
                    let _ = root_owner.update(cx, |root, cx| {
                        if root.settings_operation_session_current(&receipt, section, &mount, attempt) {
                            root.finish_deferred_preference_close(result.is_err(), cx);
                        }
                    });
                    break;
                }
            }
        }).detach();
        cx.notify();
    }
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let inputs = std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe(input, |_: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        let checkbox_focus = [
            Field::QueryAutocomplete,
            Field::MatchExact,
            Field::GridEnabled,
            Field::GridRespectCapability,
            Field::AlwaysOnTop,
            Field::LauncherIcon,
            Field::LauncherTitle,
            Field::FollowMouse,
            Field::StaticLocationEnabled,
        ]
        .into_iter()
        .map(|field| {
            (
                field,
                if field == Field::QueryAutocomplete {
                    focus.clone()
                } else {
                    cx.focus_handle()
                },
            )
        })
        .collect();
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            pending_control_sync: None,
            focus,
            checkbox_focus,
            search_scroll: ScrollHandle::new(),
            launcher_scroll: ScrollHandle::new(),
            baseline: None,
            draft: None,
            inputs,
            scales: [None, None, None, None],
            scale_focus: std::array::from_fn(|_| cx.focus_handle()),
            placement_text_baseline: std::array::from_fn(|_| String::new()),
            _subscriptions: subscriptions,
            reading: false,
            pending: None,
            jump_baseline: None,
            jump_enabled: false,
            jump_focus: cx.focus_handle(),
            jump_reset_focus: cx.focus_handle(),
            jump_save_focus: cx.focus_handle(),
            jump_cancel_focus: cx.focus_handle(),
            snapshot_focus: cx.focus_handle(),
            jump_ticket: None,
            footer_jump_pending: None,
            jump_wake: Arc::new(HashWakeSignal::default()),
            jump_status: None,
            pending_jump_text: None,
            status: None,
        }
    }

    pub(super) fn native_transfer_controls(&self, cx: &App) -> Vec<settings_host::InputControl> {
        self.inputs
            .iter()
            .enumerate()
            .map(|(index, input)| settings_host::InputControl {
                slot: settings_host::InputSlot::Search(index as u8),
                input: input.clone(),
                readonly: input.read(cx).presentation().is_readonly(),
            })
            .collect()
    }

    pub(super) fn stage_native_transfer_controls(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<settings_host::InputControl> {
        self.inputs
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let value = source.read(cx).value().to_string();
                let input = cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(value, window, cx);
                    input.set_readonly(true, cx);
                    input
                });
                settings_host::InputControl {
                    slot: settings_host::InputSlot::Search(index as u8),
                    input,
                    readonly: source.read(cx).presentation().is_readonly(),
                }
            })
            .collect()
    }

    pub(super) fn install_native_transfer_controls(
        &mut self,
        inputs: [Entity<InputState>; SEARCH_INPUT_COUNT],
        cx: &mut Context<Self>,
    ) {
        self.inputs = inputs;
        self.scales = [None, None, None, None];
        self._subscriptions = self
            .inputs
            .iter()
            .map(|input| {
                cx.subscribe(input, |_: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
    }

    pub(super) fn search_destination(&self, target: Target) -> Option<Target> {
        let draft = self.draft.as_ref()?;
        let destination = conditional_search_focus(target, draft.grid, draft.follow_mouse, draft.static_enabled);
        self.can_focus(destination).then_some(destination)
    }

    pub(super) fn can_focus(&self, target: settings_navigation::Target) -> bool {
        use settings_navigation::Target::*;
        if self.busy() || !self.mount.is_current() {
            return false;
        }
        let Some(draft) = &self.draft else {
            return false;
        };
        match target {
            Autocomplete | Exact | Fuzzy | FuzzyValue | Usage | UsageValue | Page | Grid => true,
            Rows | Columns | Respect | PluginOptOut => draft.grid,
            AlwaysOnTop | LauncherIcon | LauncherTitle | OffscreenX | OffscreenY | FollowMouse
            | QueryScale | QueryScaleValue | ListScale | ListScaleValue => true,
            JumpMode | JumpChord | JumpAlphabet | JumpReset => self.jump_baseline.is_some(),
            StaticPosition => !draft.follow_mouse,
            StaticX | StaticY | StaticWidth | StaticHeight => !draft.follow_mouse && draft.static_enabled,
            _ => false,
        }
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.scale_focus.iter().any(|focus| focus.is_focused(window))
            || self.jump_focus.is_focused(window) || self.jump_reset_focus.is_focused(window)
            || self.jump_save_focus.is_focused(window) || self.jump_cancel_focus.is_focused(window)
            || self.snapshot_focus.is_focused(window)
            || self.checkbox_focus.values().any(|focus| focus.is_focused(window))
            || self.inputs.iter().any(|input| input.focus_handle(cx).is_focused(window))
    }
    fn focus_row(&self, target: Target, cx: &App) -> Option<(Projection, usize, FocusHandle)> {
        if !self.can_focus(target) {
            return None;
        }
        let draft = self.draft.as_ref()?;
        let projection = match target.main_section() {
            Some(settings_editor::MainSection::SearchResults) => Projection::Search,
            Some(settings_editor::MainSection::LauncherWindow) => Projection::Launcher,
            _ => return None,
        };
        let rows = rendered_settings_rows(projection, draft.grid, !draft.follow_mouse && draft.static_enabled);
        let (index, row) = rows.enumerate().find(|(_, row)| row.contains(target))?;
        let focus = match row {
            SettingRow::Scale(index, slider, ..) => Some(if target == slider {
                self.scale_focus[index].clone()
            } else {
                self.inputs[slider_input(index)].focus_handle(cx)
            }),
            SettingRow::JumpToggle => Some(self.jump_focus.clone()),
            SettingRow::JumpReset => Some(self.jump_reset_focus.clone()),
            SettingRow::Checkbox(..) | SettingRow::CheckboxGroup(..) => row.checkbox_field(target)
                .and_then(|field| self.checkbox_focus.get(&field).cloned()),
            SettingRow::Number(..) | SettingRow::NumberGroup(..) | SettingRow::GridSize | SettingRow::Offscreen | SettingRow::Text(..) => row
                .number_input(target)
                .map(|input| self.inputs[input].focus_handle(cx)),
        };
        Some((projection, index, focus?))
    }

    pub(super) fn focused_search_row(&self, target: Target, window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
        let (projection, index, focus) = self.focus_row(target, cx)?;
        if !focus.is_focused(window) {
            return None;
        }
        let scroll = self.projection_scroll(projection);
        let row = scroll.bounds_for_item(index)?;
        let mut offset = scroll.offset();
        let (next, projected) = reveal_projection_row(scroll.bounds(), row, offset.y, scroll.max_offset().y);
        offset.y = next;
        scroll.set_offset(offset);
        Some(projected)
    }

    pub(super) fn focus_control(
        &mut self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((projection, index, focus)) = self.focus_row(target, cx) else {
            return false;
        };
        let scroll = self.projection_scroll(projection);
        if scroll.bounds_for_item(index).is_none() {
            scroll.scroll_to_top_of_item(index);
        }
        focus.focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some() || self.jump_ticket.is_some() || self.footer_jump_pending.is_some()
    }
    pub(super) fn attempt_is_current(&self, attempt: u64) -> bool {
        self.attempt == attempt
    }
    pub(super) fn pending_token(&self) -> Option<SettingsBooleanSaveToken> {
        self.pending.as_ref().map(|(token, _)| token.clone())
    }

    pub(super) fn retire(&mut self) {
        self.request_jump_cancel();
        self.jump_wake.close();
        self.owner.retire();
    }
    fn texts(&self, cx: &App) -> [String; 14] {
        ORDINARY_SLOTS.map(|slot| self.inputs[slot].read(cx).value().to_string())
    }
    pub(super) fn restart_draft(&self, cx: &App) -> RestartDraft {
        let mut texts = self.texts(cx);
        let mut placement_text_baseline = self.placement_text_baseline.clone();
        if let Some(sync) = &self.pending_control_sync
            && sync
                .receipt
                .section_attempt_current(&self.mount, self.attempt)
        {
            let canonical = sync.values.texts();
            match sync.kind {
                ControlSyncKind::Loaded => texts = canonical,
                ControlSyncKind::Saved => {
                    texts[..4].clone_from_slice(&canonical[..4]);
                    texts[8..].clone_from_slice(&canonical[8..]);
                    if !sync.values.follow_mouse && sync.values.static_enabled {
                        texts[4..8].clone_from_slice(&canonical[4..8]);
                    }
                }
            }
            placement_text_baseline.clone_from_slice(&texts[4..8]);
        }
        RestartDraft {
            jump_dirty: self.jump_dirty(cx),
            baseline: self.baseline.clone(),
            draft: self.draft.clone(),
            texts,
            placement_text_baseline,
            busy: self.busy(),
        }
    }
    fn set_texts(&self, values: &Values, window: &mut Window, cx: &mut Context<Self>) {
        for (input, text) in ORDINARY_SLOTS.iter().map(|&slot| &self.inputs[slot]).zip(values.texts()) {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }
    fn sync_pending_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_jump_text.is_some() {
            let current = self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.settings_editor.shell_receipt().is_some_and(|shell| {
                    root.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
                })
            });
            if current && let Some((chord, alphabet)) = self.pending_jump_text.take() {
                self.inputs[12].update(cx, |input, cx| input.set_value(chord, window, cx));
                self.inputs[13].update(cx, |input, cx| input.set_value(alphabet, window, cx));
            }
        }
        let Some(sync) = self.pending_control_sync.take() else {
            return;
        };
        if !sync
            .receipt
            .section_attempt_current(&self.mount, self.attempt)
        {
            return;
        }
        let current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.settings_shell_session_current(sync.receipt.shell_receipt())
                && root
                    .settings_editor
                    .shell_receipt()
                    .is_some_and(|shell| {
                        root.settings_shell_host_current(
                            &shell,
                            window.window_handle().window_id(),
                            cx,
                        )
                    })
        });
        if !current {
            self.pending_control_sync = Some(sync);
            return;
        }
        match sync.kind {
            ControlSyncKind::Loaded => self.set_texts(&sync.values, window, cx),
            ControlSyncKind::Saved => self.settle_texts(&sync.values, window, cx),
        }
        let texts = self.texts(cx);
        self.placement_text_baseline = std::array::from_fn(|i| texts[i + 4].clone());
    }
    fn set_search_texts(&self, values: &Values, window: &mut Window, cx: &mut Context<Self>) {
        for (input, text) in self.inputs[..4].iter().zip(values.texts().into_iter().take(4)) {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }
    fn settle_texts(&mut self, values: &Values, window: &mut Window, cx: &mut Context<Self>) {
        self.set_search_texts(values, window, cx);
        for (input, text) in ORDINARY_SLOTS[8..].iter().map(|&slot| &self.inputs[slot]).zip(values.texts().into_iter().skip(8)) {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        if !values.follow_mouse && values.static_enabled {
            for (input, text) in self.inputs[4..8].iter().zip(values.texts().into_iter().skip(4).take(4)) {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        let texts = self.texts(cx);
        self.placement_text_baseline = std::array::from_fn(|i| texts[i + 4].clone());
    }
    fn readonly(&self, readonly: bool, cx: &mut Context<Self>) {
        for input in &self.inputs {
            input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
    }
    fn clear_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
            if root.settings_editor.status.as_deref() == Some(WAIT) {
                root.settings_editor.status = None;
            }
            cx.notify();
        });
    }
    fn shell_installed(&self, host: WindowId, id: EntityId, cx: &App) -> bool {
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.settings_search.as_ref().is_some_and(|current| current.entity_id() == id)
                && root.settings_editor.shell_receipt().is_some_and(|shell| {
                    root.settings_shell_host_current(&shell, host, cx)
                })
                && !root.restart_admission.is_fenced()
        })
    }
    pub(super) fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            visibility_revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        self.reading = true;
        let jump_receiver = match workers.begin_jump_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let receiver = match workers.begin_scoped_preferences_read(path) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let jump = loop {
                match jump_receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => break Err("Jump settings reader ended without a receipt.".into()),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Settings reader ended without a receipt.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = entity.update(cx, |view, cx| {
                if !read_settlement_is_current(
                    &receipt,
                    cx.entity_id(),
                    &view.mount,
                    view.attempt,
                    view.reading,
                ) {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        attempt,
                    ) && root
                        .settings_search
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == cx.entity_id())
                        && !root.restart_admission.is_fenced()
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        match jump {
                            Ok(snapshot) => {
                                view.jump_enabled = snapshot.values.enabled;
                                view.pending_jump_text = Some((
                                    snapshot.values.chord.canonical_text(),
                                    snapshot.values.alphabet.canonical_text(),
                                ));
                                view.jump_baseline = Some(snapshot);
                            }
                            Err(error) => view.jump_status = Some(error),
                        }
                        let values = Values::from_settings(&settings);
                        view.pending_control_sync = Some(PendingControlSync {
                            receipt: receipt.clone(),
                            values: values.clone(),
                            kind: ControlSyncKind::Loaded,
                        });
                        view.baseline = Some(values.clone());
                        view.draft = Some(values);
                        view.status = None;
                    }
                    Err(error) => {
                        view.status =
                            Some(format!("Could not read Search and Launcher settings: {error}"))
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn prepare_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        footer: bool,
    ) -> Result<Option<SearchSave>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        self.sync_pending_controls(window, cx);
        let (Some(baseline), Some(draft)) = (self.baseline.clone(), self.draft.clone()) else {
            return Err("Search and Launcher settings could not be loaded. Reopen Settings.".into());
        };
        let desired = baseline.resolve_draft(draft, &self.texts(cx), &self.placement_text_baseline)?;
        let changes = baseline.changes(&desired);
        if changes.is_empty() {
            if !footer || self.restart_draft(cx).dirty() {
                self.settle_texts(&baseline, window, cx);
                self.status = (!footer).then(|| "No Search and Launcher changes to save.".into());
                cx.notify();
            }
            return Ok(None);
        }
        let unavailable = "Search and Launcher settings are no longer active.";
        let root = self.root.upgrade().ok_or(unavailable)?;
        let modal = window.has_active_dialog(cx);
        let root_state = root.read(cx);
        if !self.shell_installed(window.window_handle().window_id(), cx.entity_id(), cx)
            || modal
            || !window.is_window_active()
            || !root_state.settings_interaction_current(window, cx)
        {
            return Err(unavailable.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = root_state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ).ok_or(unavailable)?;
        Ok(Some(SearchSave { desired, changes, receipt, attempt }))
    }

    fn freeze_save(&mut self, plan: &SearchSave, token: &SettingsBooleanSaveToken, cx: &mut Context<Self>) {
        self.attempt = plan.attempt;
        self.pending = Some((token.clone(), plan.changes.clone()));
        self.status = None;
        self.readonly(true, cx);
        cx.notify();
    }

    fn settle_save(
        &mut self,
        plan: &SearchSave,
        result: &Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending = None;
        self.readonly(self.footer_jump_pending.is_some(), cx);
        let accepted = accept_draft_ack(
            &mut self.baseline,
            &mut self.draft,
            &plan.desired,
            &plan.changes,
            result,
        );
        self.status = Some(match result {
            Ok(_) if accepted => {
                self.pending_control_sync = Some(PendingControlSync {
                    receipt: plan.receipt.clone(),
                    values: plan.desired.clone(),
                    kind: ControlSyncKind::Saved,
                });
                "Search and Launcher settings saved.".into()
            }
            Ok(_) => "Settings acknowledgement did not match the requested values.".into(),
            Err(error) => format!("Could not save Search and Launcher settings: {error}"),
        });
        self.clear_wait(cx);
        cx.notify();
        accepted
    }

    pub(super) fn prepare_footer_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::RoutePlan>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        self.sync_pending_controls(window, cx);
        let Some(baseline) = self.jump_baseline.clone() else { return Ok(None); };
        let desired = self.jump_values(cx)?;
        if desired == baseline.values {
            return Ok(None);
        }
        let unavailable = "Jump settings are no longer active.";
        let host = window.window_handle().window_id();
        let root = self.root.upgrade().ok_or(unavailable)?;
        if !self.shell_installed(host, cx.entity_id(), cx)
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !root.read(cx).settings_interaction_current(window, cx)
        {
            return Err(unavailable.into());
        }
        // Both plans are prepared before either freezes this shared section.
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = root.read(cx).capture_settings_operation(
            cx.entity_id(), self.mount.clone(), attempt, host, cx,
        ).ok_or(unavailable)?;
        let freeze = cx.entity();
        let current = freeze.clone();
        let reconcile = freeze.clone();
        let settle = freeze.clone();
        let checking = receipt.clone();
        let checking_values = desired.clone();
        let verifying = desired.clone();
        let owner = self.root.clone();
        Ok(Some(settings_footer::RoutePlan {
            edit: MainRouteEdit::Jump(baseline.clone(), desired.clone()),
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.footer_jump_pending = Some(token.id());
                    view.jump_status = Some("Saving Jump preferences…".into());
                    view.readonly(true, cx);
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let view = current.read(cx);
                let section = current.entity_id();
                save_settlement_is_current(&checking, section, &view.mount, view.attempt, view.footer_jump_pending, id)
                    && view.jump_baseline.as_ref() == Some(&baseline)
                    && view.jump_values(cx).as_ref() == Ok(&checking_values)
                    && view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_operation_session_current(&checking, section, &view.mount, attempt)
                            && root.settings_search.as_ref().is_some_and(|entity| entity.entity_id() == section)
                    })
            }),
            verify: Box::new(move |snapshot, _, cx| {
                owner.upgrade().is_some_and(|root| {
                    jump_route_verified(snapshot, &verifying, &root.read(cx).search_jump_mode.preferences())
                })
            }),
            reconcile: Box::new(move |message, cx| {
                reconcile.update(cx, |view, cx| {
                    if view.attempt == attempt && view.footer_jump_pending.is_some() {
                        view.jump_status = Some(message.to_owned());
                        cx.notify();
                    }
                });
            }),
            settle: Box::new(move |id, result, cx| {
                settle.update(cx, |view, cx| {
                    if !save_settlement_is_current(&receipt, cx.entity_id(), &view.mount, view.attempt, view.footer_jump_pending, id) {
                        return;
                    }
                    view.footer_jump_pending = None;
                    match result {
                        Ok(MainRouteSnapshot::Jump(saved)) if saved.values == desired => {
                            view.jump_enabled = saved.values.enabled;
                            view.pending_jump_text = Some((saved.values.chord.canonical_text(), saved.values.alphabet.canonical_text()));
                            view.jump_baseline = Some(saved);
                            view.jump_status = Some("Jump preferences saved and active.".into());
                        }
                        Ok(_) => {
                            view.jump_baseline = None;
                            view.jump_status = Some("Jump readback did not match. Reopen Settings.".into());
                        }
                        Err(error) => {
                            if matches!(error, ScopedSettingsError::CommittedUnverified(_)) {
                                view.jump_baseline = None;
                            }
                            view.jump_status = Some(error.to_string());
                        }
                    }
                    view.readonly(view.pending.is_some(), cx);
                    cx.notify();
                });
            }),
        }))
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        let Some(plan) = self.prepare_save(window, cx, true)? else { return Ok(None); };
        let plan = std::rc::Rc::new(plan);
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let freezing = plan.clone();
        let checking = plan.clone();
        let root = self.root.clone();
        Ok(Some(settings_footer::Participant {
            changes: plan.changes.clone(),
            readback: None,
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| view.freeze_save(&freezing, token, cx));
            }),
            current: Box::new(move |id, cx| {
                let view = current.read(cx);
                checking.current(view, current.entity_id(), id)
                    && view.root.upgrade().is_some_and(|root| {
                        checking.installed(root.read(cx), current.entity_id(), &view.mount)
                    })
            }),
            settle: Box::new(move |result, cx, _| {
                let accepted = settle.update(cx, |view, cx| {
                    if !plan.receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                        || view.pending.is_none()
                    {
                        return false;
                    }
                    view.settle_save(&plan, &result, cx)
                });
                if accepted && let Ok(ack) = result {
                    let _ = root.update(cx, |root, cx| plan.project(root, &settle, &ack, cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
    }

    pub(super) fn footer_warning(&self) -> Option<&str> {
        self.status.as_deref().filter(|status| status.starts_with(TOPMOST_WARNING))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.root.upgrade() {
            root.read(cx).settings_footer.retire_feedback();
        }
        let plan = match self.prepare_save(window, cx, false) {
            Ok(Some(plan)) => plan,
            Ok(None) => return,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(root) = self.root.upgrade() else { return; };
        let root_state = root.read(cx);
        let Some(permit) = root_state.restart_admission.admit() else { return; };
        let workers = root_state.settings_save_workers.clone();
        let path = root_state.settings_path.clone();
        let (receiver, token) = match workers.begin_scoped_preferences_save(path, plan.changes.clone()) {
            Ok(value) => value,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.freeze_save(&plan, &token, cx);
        let root_owner = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err(ScopedSettingsError::Store(
                            "Settings writer ended without an acknowledgement.".into(),
                        ));
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            workers.acknowledge_boolean_preference_save(token.id());
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let mut terminal = None;
            let _ = entity.update(cx, |view, cx| {
                if !plan.current(view, cx.entity_id(), token.id()) {
                    return;
                }
                terminal = Some(view.settle_save(&plan, &result, cx));
            });
            if let Some(accepted) = terminal {
                let _ = root_owner.update(cx, |root, cx| {
                    if accepted && let Ok(ack) = &result {
                        plan.project(root, &entity, ack, cx);
                    }
                    let failed = !accepted && !matches!(result, Err(ScopedSettingsError::Cancelled));
                    root.finish_deferred_preference_close(failed, cx);
                });
            }
        })
        .detach();
    }
}

fn jump_route_verified(
    snapshot: &MainRouteSnapshot,
    desired: &JumpPreferences,
    active: &JumpPreferences,
) -> bool {
    matches!(snapshot, MainRouteSnapshot::Jump(saved) if &saved.values == desired && active == desired)
}

struct SearchSave {
    desired: Values,
    changes: Vec<Change>,
    receipt: settings_editor::SettingsOperationReceipt,
    attempt: u64,
}

impl SearchSave {
    fn current(&self, view: &SearchSettings, section: EntityId, id: u64) -> bool {
        save_settlement_is_current(
            &self.receipt,
            section,
            &view.mount,
            view.attempt,
            view.pending.as_ref().map(|(pending, _)| pending.id()),
            id,
        )
    }

    fn installed(&self, root: &RootWindow, section: EntityId, mount: &utility_mount::MountReceipt) -> bool {
        root.settings_operation_session_current(&self.receipt, section, mount, self.attempt)
            && root.settings_search.as_ref().is_some_and(|current| current.entity_id() == section)
    }

    fn project(
        &self,
        root: &mut RootWindow,
        entity: &Entity<SearchSettings>,
        ack: &ScopedSettingsAcknowledgement,
        cx: &mut Context<RootWindow>,
    ) {
        let view = entity.read(cx);
        if self.installed(root, entity.entity_id(), &view.mount) && view.attempt_is_current(self.attempt) {
            apply_root_acknowledgement(root, &self.changes, &self.desired, ack, cx);
        }
    }
}

const TOPMOST_WARNING: &str =
    "Search and Launcher settings saved. Could not apply Always on top to the current launcher";

fn apply_root_acknowledgement(
    root: &mut RootWindow,
    changes: &[Change],
    desired: &Values,
    ack: &ScopedSettingsAcknowledgement,
    cx: &mut Context<RootWindow>,
) {
    if changes
        .iter()
        .any(|change| change.field == Field::FollowMouse)
    {
        let mut placement = root
            .placement_preferences
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *placement = placement.with_preferences(
            desired.follow_mouse,
            desired.static_enabled,
            desired.static_position,
            desired.static_size,
        );
    }
    if apply_acknowledged(&mut root.search_catalog, changes, ack) {
        let (query_scale, list_scale) = changed_scales(changes);
        if query_scale.is_some() || list_scale.is_some() {
            root.apply_launcher_scales(query_scale, list_scale, cx);
        }
        if changes.iter().any(|change| change.field == Field::AlwaysOnTop)
            && let Err(error) = root.apply_launcher_topmost(desired.always_on_top, cx)
            && let Some(view) = &root.settings_search
        {
            view.update(cx, |view, cx| {
                view.status = Some(format!("{TOPMOST_WARNING}: {error}"));
                cx.notify();
            });
        }
        let query = root.query.read(cx).value().to_string();
        let policy = refresh_policy(changes, &query);
        if policy.completion {
            root.search_completion
                .reset_for_query(&root.search_catalog, &query);
        }
        if policy.rescore {
            root.refresh_launcher_results_with_viewport(query, false, cx);
        } else if root.launcher_results.query == query {
            if policy.relayout {
                root.retire_search_jump_mode();
                root.fresh_search_enter = None;
                root.launcher_results.selected = None;
                let layout = root
                    .search_catalog
                    .resolve_result_layout(&query, root.enabled_plugins.as_ref());
                let show_full_path = root
                    .enabled_capabilities
                    .as_ref()
                    .and_then(|caps| caps.get("folders"))
                    .is_some_and(|caps| caps.iter().any(|cap| cap == "show_full_path"));
                let aliases = if !layout.grid && !show_full_path {
                    root.search_catalog.providers.aliased_folder_rows()
                } else {
                    HashMap::new()
                };
                decorate_folder_descriptions(
                    &mut root.launcher_results.actions,
                    layout.grid,
                    show_full_path,
                    &aliases,
                );
                root.launcher_results.layout = layout;
                root.launcher_results_scroll = Default::default();
            }
            if policy.page_jump {
                root.launcher_results.page_jump = root.search_catalog.page_jump;
            }
        }
    }
    if root
        .settings_actions
        .as_ref()
        .is_none_or(|actions| !actions.read(cx).restart_draft(cx).dirty())
        && root
            .settings_hotkey
            .as_ref()
            .is_none_or(|view| !view.read(cx).dirty(cx))
    {
        clear_stale_settings_restart_status(&mut root.restart_status, true);
    }
    cx.notify();
}

fn accept_draft_ack(
    baseline: &mut Option<Values>,
    draft: &mut Option<Values>,
    desired: &Values,
    changes: &[Change],
    result: &Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
) -> bool {
    if !result
        .as_ref()
        .is_ok_and(|ack| settings_actions::ack_matches(changes, ack))
    {
        return false;
    }
    *baseline = Some(desired.clone());
    *draft = Some(desired.clone());
    true
}

fn read_settlement_is_current(
    receipt: &settings_editor::SettingsOperationReceipt,
    section: EntityId,
    current_mount: &utility_mount::MountReceipt,
    attempt: u64,
    reading: bool,
) -> bool {
    reading && receipt.session_current(section, current_mount, attempt)
}

fn save_settlement_is_current(
    receipt: &settings_editor::SettingsOperationReceipt,
    section: EntityId,
    current_mount: &utility_mount::MountReceipt,
    attempt: u64,
    pending: Option<u64>,
    received: u64,
) -> bool {
    receipt.session_current(section, current_mount, attempt) && pending == Some(received)
}

#[derive(Debug, PartialEq, Eq)]
struct RefreshPolicy {
    completion: bool,
    rescore: bool,
    relayout: bool,
    page_jump: bool,
}
fn changed_scales(changes: &[Change]) -> (Option<f32>, Option<f32>) {
    let value = |field| changes.iter().find_map(|change| match &change.desired {
        Value::Float(value) if change.field == field => Some(*value),
        _ => None,
    });
    (value(Field::QueryScale), value(Field::ListScale))
}

fn refresh_policy(changes: &[Change], query: &str) -> RefreshPolicy {
    let completion = changes
        .iter()
        .any(|change| change.field == Field::QueryAutocomplete);
    let scoring = changes.iter().any(|change| {
        matches!(
            change.field,
            Field::MatchExact | Field::FuzzyWeight | Field::UsageWeight
        )
    });
    let relayout = changes.iter().any(|change| {
        matches!(
            change.field,
            Field::GridEnabled | Field::GridRows | Field::GridColumns | Field::GridRespectCapability | Field::GridPluginOptOut
        )
    });
    let page_jump = changes.iter().any(|change| change.field == Field::PageJump);
    // A scalar evaluation can append history; preserve its current or pending
    // owner until the user changes the query. Calculator history is read-only.
    let scalar = calculator_search::scalar_expression(query).is_some();
    RefreshPolicy {
        completion,
        rescore: scoring && !scalar,
        relayout,
        page_jump,
    }
}

fn apply_acknowledged(
    catalog: &mut LauncherSearchCatalog,
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) -> bool {
    if !settings_actions::ack_matches(changes, ack) {
        return false;
    }
    for change in changes {
        match (&change.field, &change.desired) {
            (Field::QueryAutocomplete, Value::Bool(v)) => catalog.query_autocomplete = *v,
            (Field::MatchExact, Value::Bool(v)) => catalog.match_exact = *v,
            (Field::FuzzyWeight, Value::Float(v)) => catalog.fuzzy_weight = *v,
            (Field::UsageWeight, Value::Float(v)) => catalog.usage_weight = *v,
            (Field::PageJump, Value::Count(v)) => catalog.page_jump = *v,
            (Field::GridEnabled, Value::Bool(v)) => catalog.query_results_layout.enabled = *v,
            (Field::GridRows, Value::Count(v)) => catalog.query_results_layout.rows = *v,
            (Field::GridPluginOptOut, Value::Strings(v)) => catalog.query_results_layout.plugin_opt_out = v.clone(),
            (Field::GridColumns, Value::Count(v)) => catalog.query_results_layout.cols = *v,
            (Field::GridRespectCapability, Value::Bool(v)) => {
                catalog.query_results_layout.respect_plugin_capability = *v
            }
            (Field::LauncherIcon, Value::Bool(v)) => catalog.branding.icon = *v,
            (Field::LauncherTitle, Value::Bool(v)) => catalog.branding.title = *v,
            _ => {}
        }
    }
    true
}

impl SearchSettings {
    fn render_checkbox(&self, field: Field, label: &'static str, draft: &Values, busy: bool, cx: &Context<Self>) -> Checkbox {
        let checked = match field {
            Field::QueryAutocomplete => draft.autocomplete,
            Field::MatchExact => draft.exact,
            Field::GridEnabled => draft.grid,
            Field::GridRespectCapability => draft.respect,
            Field::AlwaysOnTop => draft.always_on_top,
            Field::LauncherIcon => draft.show_launcher_icon,
            Field::LauncherTitle => draft.show_launcher_title,
            Field::FollowMouse => draft.follow_mouse,
            Field::StaticLocationEnabled => displayed_static(draft.follow_mouse, draft.static_enabled),
            _ => false,
        };
        let disabled = busy || (field == Field::StaticLocationEnabled && draft.follow_mouse);
        let placement = matches!(field, Field::FollowMouse | Field::StaticLocationEnabled);
        let prefix = if placement { "launcher-placement" } else { "search-setting" };
        let weak = cx.weak_entity();
        let mount = self.mount.clone();
        Checkbox::new(SharedString::from(format!("{prefix}-{field:?}")))
            .checked(checked)
            .when_some(self.checkbox_focus.get(&field), |checkbox, focus| checkbox.track_focus(focus))
            .disabled(disabled)
            .accessibility_label(label)
            .on_change(move |state, _, _, app| {
                let _ = weak.update(app, |view, cx| {
                    if view.busy() || !mount.is_current() || !mount.matches(&view.mount) {
                        return;
                    }
                    if let Some(draft) = &mut view.draft {
                        let checked = state == CheckboxState::Checked;
                        match field {
                            Field::QueryAutocomplete => draft.autocomplete = checked,
                            Field::MatchExact => draft.exact = checked,
                            Field::GridEnabled => draft.grid = checked,
                            Field::GridRespectCapability => draft.respect = checked,
                            Field::AlwaysOnTop => draft.always_on_top = checked,
                            Field::LauncherIcon => draft.show_launcher_icon = checked,
                            Field::LauncherTitle => draft.show_launcher_title = checked,
                            Field::FollowMouse => {
                                if draft.follow_mouse != checked {
                                    draft.static_enabled = false;
                                }
                                draft.follow_mouse = checked;
                            }
                            Field::StaticLocationEnabled if !draft.follow_mouse => draft.static_enabled = checked,
                            _ => {}
                        }
                    }
                    view.status = None;
                    cx.notify();
                });
            })
            .child(settings_editor::checkbox_content(label, checked, cx))
    }
}

impl SearchSettings {
    fn projection_scroll(&self, projection: Projection) -> &ScrollHandle {
        match projection {
            Projection::Search => &self.search_scroll,
            Projection::Launcher => &self.launcher_scroll,
        }
    }

    // Numeric inputs own the draft, including incomplete edits and native host transfers.
    fn sync_scale_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_none() {
            return;
        }
        for index in 0..4 {
            let input_index = slider_input(index);
            let input = &self.inputs[input_index];
            let min = if index < 2 { 0.5 } else { 0.0 };
            let default = if index < 2 { 1.0 } else { 0.0 };
            let value = input.read(cx).value().as_str().trim().parse::<f32>()
                .ok().filter(|value| (min..=5.0).contains(value));
            if let Some(slider) = &self.scales[index] {
                if let Some(value) = value
                    && !matches!(slider.state.read(cx).value(), SliderValue::Single(old) if old == value)
                {
                    slider.state.update(cx, |state, cx| state.set_value(value, window, cx));
                }
                continue;
            }
            let state = cx.new(|_| SliderState::new().min(min).max(5.0).step(0.01)
                .default_value(value.unwrap_or(default)));
            let subscription = cx.subscribe_in(&state, window, move |view, state, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else { return };
                if !value.is_finite() || view.busy() || !view.mount.is_current() || view.draft.is_none()
                    || view.scales[index].as_ref().is_none_or(|slider| slider.state != *state)
                    || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
                    || !view.shell_installed(window.window_handle().window_id(), cx.entity_id(), cx)
                    || view.inputs[input_index].read(cx).presentation().is_readonly()
                {
                    return;
                }
                let text = ((*value * 100.0).round() / 100.0).clamp(min, 5.0).to_string();
                view.inputs[input_index].update(cx, |input, cx| input.set_value(text, window, cx));
                view.status = None;
                cx.notify();
            });
            self.scales[index] = Some(ScaleSlider { state, _subscription: subscription });
        }
    }

    fn render_projection(&self, projection: Projection, cx: &Context<Self>) -> impl IntoElement {
        use settings_editor::{MainSection, jump::field};
        let busy = self.busy();
        let section = match projection {
            Projection::Search => MainSection::SearchResults,
            Projection::Launcher => MainSection::LauncherWindow,
        };
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let jump = frame.as_ref().filter(|_| !busy);
        let preferences = jump.filter(|_| self.jump_baseline.is_some());
        let input = |index: usize, label: &'static str| {
            let editor = &self.inputs[index];
            let readonly = busy || (matches!(index, 12 | 13) && self.jump_baseline.is_none());
            field(jump.filter(|_| !readonly), section, INPUT_ORDER[index], TargetKind::TextEntry,
                editor.focus_handle(cx), Input::new(editor).with_size(Size::Small).readonly(readonly).aria_label(label), cx)
        };
        let scroll = self.projection_scroll(projection).clone();
        let line_height = px(appearance::current(cx).metrics.line_height);
        let mut panel = div()
            .id(match projection {
                Projection::Search => "settings-search-results",
                Projection::Launcher => "settings-launcher-window",
            })
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .max_h(px(350.0))
            .line_height(line_height)
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .on_scroll(move |event, _, cx| {
                settings_editor::settings_wheel_handoff(&scroll, event.delta, line_height, cx);
            });
        if let Some(draft) = &self.draft {
            let checkbox = |setting: Field, label: &'static str| {
                let control = self.render_checkbox(setting, label, draft, busy, cx);
                match (checkbox_order(setting, draft.follow_mouse), self.checkbox_focus.get(&setting)) {
                    (Some(order), Some(focus)) => field(jump, section, order, TargetKind::Checkbox, focus.clone(), control, cx),
                    _ => control.into_any_element(),
                }
            };
            for row in rendered_settings_rows(projection, draft.grid, !draft.follow_mouse && draft.static_enabled) {
                panel = match row {
                    SettingRow::Scale(index, _, _, label, numeric_label) => {
                        let Some(slider) = &self.scales[index] else { continue };
                        let state = &slider.state;
                        let progress = gpui::relative(state.read(cx).percentage().end);
                        let palette = appearance::current(cx).palette;
                        let fill = appearance::to_hsla(palette.control_fill);
                        let outline = appearance::to_hsla(palette.primary_text);
                        let slider = Slider::new(state).track_focus(&self.scale_focus[index])
                            .accessibility_label(label).disabled(busy)
                            .w(px(150.0)).h(px(24.0)).flex().items_center()
                            .child(SliderTrack::new(state).disabled(busy).w_full().h(px(24.0)).flex().items_center()
                                .child(SliderIndicator::new(state).relative().w_full().h(px(8.0)).bg(fill).rounded(px(4.0))
                                    .child(SliderThumb::new(state).disabled(busy).absolute().left(progress).top(px(-7.0)).ml(px(-8.0))
                                        .w(px(16.0)).h(px(22.0)).rounded(px(4.0)).border_1().border_color(outline).bg(fill))));
                        // Scope the slider's fixed track/thumb IDs and the editor to this row.
                        let row_id = if index < 2 { "settings-launcher-scale-row" } else { "settings-search-weight-row" };
                        panel.child(div().id((row_id, index))
                            .flex().flex_wrap().items_center().gap_2().flex_shrink_0()
                            .child(Label::new(label))
                            .child(field(jump, section, INPUT_ORDER[slider_input(index)] - 1, TargetKind::Slider,
                                self.scale_focus[index].clone(), slider, cx))
                            .child(div().id("scale-numeric-editor").w(px(72.0)).child(input(slider_input(index), numeric_label))))
                    }
                    SettingRow::JumpToggle => {
                        let checked = self.jump_enabled;
                        let palette = appearance::current(cx).palette;
                        let weak = cx.weak_entity();
                        let mount = self.mount.clone();
                        panel.child(field(preferences, section, 4, TargetKind::Checkbox, self.jump_focus.clone(), Checkbox::new("jump-mode-toggle")
                            .checked(checked).track_focus(&self.jump_focus)
                            .disabled(busy || self.jump_baseline.is_none())
                            .accessibility_label("Jump Mode")
                            .on_change(move |state, _, _, app| {
                                let _ = weak.update(app, |view, cx| {
                                    if view.busy() || !mount.is_current() || !mount.matches(&view.mount) { return; }
                                    view.jump_enabled = state == CheckboxState::Checked;
                                    view.jump_status = None;
                                    cx.notify();
                                });
                            })
                            .child(div().flex().items_center().gap_2()
                                .child(CheckboxIndicator::new().checked(checked).size(px(16.0)).rounded(px(3.0))
                                    .border_1().border_color(appearance::to_hsla(palette.control_border))
                                    .bg(appearance::to_hsla(palette.control_fill))
                                    .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent))
                                        .text_color(appearance::to_hsla(palette.primary_text)))
                                    .items_center().justify_center().child(if checked { "✓" } else { "" }))
                                .child(Label::new("Jump Mode"))), cx))
                    }
                    SettingRow::JumpReset => {
                        let mut controls = div().flex().flex_col().gap_1();
                        match self.jump_values(cx) {
                            Ok(values) => {
                                controls = controls.child(Label::new(format!(
                                    "{} displays hints; typing a full hint focuses a control. A fresh Enter activates it. Available in supported screens only.",
                                    values.chord.canonical_text()
                                )));
                                controls = controls.child(Label::new(format!("Sample hints: {}", jump_sample(&values.alphabet))));
                            }
                            Err(error) => controls = controls.child(Label::new(error)),
                        }
                        if let Some(status) = &self.jump_status {
                            controls = controls.child(Label::new(status.clone()));
                        }
                        controls = controls.child(field(preferences, section, 7, TargetKind::Button, self.jump_reset_focus.clone(),
                            Button::new("jump-reset").label("Reset Jump preferences")
                            .track_focus(&self.jump_reset_focus).disabled(busy || self.jump_baseline.is_none())
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.jump_enabled = false;
                                view.inputs[12].update(cx, |input, cx| input.set_value(multi_launcher::settings::JumpModeChord::default().canonical_text(), window, cx));
                                view.inputs[13].update(cx, |input, cx| input.set_value(multi_launcher::settings::HintAlphabet::default().canonical_text(), window, cx));
                                view.jump_status = None;
                                cx.notify();
                            })), cx));
                        let valid = self.jump_values(cx).is_ok();
                        controls = controls.child(field(preferences.filter(|_| valid), section, 8, TargetKind::Button,
                            self.jump_save_focus.clone(), Button::new("jump-save").label("Save Jump preferences")
                            .track_focus(&self.jump_save_focus)
                            .disabled(busy || self.jump_baseline.is_none() || !valid)
                            .on_click(cx.listener(|view, _, window, cx| view.save_jump(window, cx))), cx));
                        controls = controls.child(field(preferences, section, 9, TargetKind::Button, self.jump_cancel_focus.clone(),
                            Button::new("jump-cancel").label("Cancel Jump changes")
                            .track_focus(&self.jump_cancel_focus)
                            .disabled(busy || self.jump_baseline.is_none())
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(base) = &view.jump_baseline {
                                    view.jump_enabled = base.values.enabled;
                                    let chord = base.values.chord.canonical_text();
                                    let alphabet = base.values.alphabet.canonical_text();
                                    view.inputs[12].update(cx, |input, cx| input.set_value(chord, window, cx));
                                    view.inputs[13].update(cx, |input, cx| input.set_value(alphabet, window, cx));
                                    view.jump_status = None;
                                    cx.notify();
                                }
                            })), cx));
                        panel.child(controls)
                    }
                    SettingRow::Text(_, index, label) => panel.child(
                        div().id(("settings-text-row", index))
                            .flex().flex_col().gap_1().w_full()
                            .child(Label::new(label))
                            .child(input(index, label)),
                    ),
                    SettingRow::Number(_, index, label) => panel.child(
                        div().id(("settings-number-row", index))
                            .flex().items_center().gap_2()
                            .child(div().w(px(130.0)).flex_shrink_0().child(Label::new(label)))
                            .child(div().w(px(76.0)).min_w_0().child(
                                input(index, label),
                            )),
                    ),
                    SettingRow::Offscreen => panel.child(
                        div().id("settings-offscreen-position").flex().flex_wrap().items_center().gap_2()
                            .child(Label::new("Off-screen position"))
                            .children([(14, "X", "Off-screen position X"), (15, "Y", "Off-screen position Y")]
                                .into_iter().map(|(index, short, label)| {
                                    div().id(("settings-offscreen-axis", index)).flex().items_center().gap_1()
                                        .child(Label::new(short))
                                        .child(div().w(px(76.0)).child(input(index, label)))
                                })),
                    ),
                    SettingRow::GridSize => panel.child(
                        div().id("settings-grid-size").flex().flex_wrap().items_center().gap_2()
                            .child(Label::new("Grid size"))
                            .children([(8, "Rows", "Grid rows"), (3, "Columns", "Grid columns")]
                                .into_iter().map(|(index, short, label)| {
                                    div().id(("settings-grid-dimension", index)).flex().items_center().gap_1()
                                        .child(Label::new(short))
                                        .child(div().w(px(76.0)).child(input(index, label)))
                                })),
                    ),
                    SettingRow::NumberGroup(fields) => {
                        let snapshot_root = cx.weak_entity();
                        let snapshot_mount = self.mount.clone();
                        let mut group = div()
                            .id("settings-static-geometry-row")
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .w_full();
                        for &(_, index, short_label, accessible_label) in fields {
                            group = group.child(
                                div()
                                    .id(("settings-static-geometry-field", index))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(Label::new(short_label))
                                    .child(
                                        div().w(px(76.0)).child(
                                            input(index, accessible_label),
                                        ),
                                    ),
                            );
                        }
                        group = group.child(
                            field(jump, section, 18, TargetKind::Button, self.snapshot_focus.clone(),
                            Button::new("launcher-static-snapshot").track_focus(&self.snapshot_focus)
                                .label("Snapshot")
                                .accessibility_label("Snapshot launcher position and size")
                                .small()
                                .disabled(busy)
                                .on_click(move |_, window, app| {
                                    let mount = snapshot_mount.clone();
                                    let _ = snapshot_root.update(app, |view, cx| {
                                        if mount.is_current() && mount.matches(&view.mount) {
                                            view.snapshot_static_geometry(window, cx);
                                        }
                                    });
                                }), cx),
                        );
                        panel.child(group)
                    }
                    SettingRow::Checkbox(_, field, label) => panel.child(
                        checkbox(field, label),
                    ),
                    SettingRow::CheckboxGroup(fields) => {
                        let mut group = div().id("settings-launcher-branding-row")
                            .flex().flex_wrap().items_center().gap_2().w_full();
                        for &(_, field, label) in fields {
                            group = group.child(checkbox(field, label));
                        }
                        panel.child(group)
                    }
                };
            }
        }
        panel
    }

    fn snapshot_static_geometry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_pending_controls(window, cx);
        if self.busy()
            || !self.mount.is_current()
            || self
                .draft
                .as_ref()
                .is_none_or(|draft| draft.follow_mouse || !draft.static_enabled)
        {
            return;
        }

        let section = cx.entity_id();
        let window_id = window.window_handle().window_id();
        if window.has_active_dialog(cx) || !window.is_window_active() {
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let (native, receipt) = {
            let root = root_entity.read(cx);
            let current_section = root
                .settings_search
                .as_ref()
                .is_some_and(|view| view.entity_id() == section);
            if !current_section
                || !root.settings_section_present(settings_editor::MainSection::LauncherWindow)
                || !root
                    .settings_editor
                    .section_expanded(settings_editor::MainSection::LauncherWindow)
                || !root.settings_interaction_current(window, cx)
                || root.restart_admission.is_fenced()
            {
                return;
            }
            let Some(receipt) = root.capture_settings_operation(
                section,
                self.mount.clone(),
                self.attempt,
                window_id,
                cx,
            ) else {
                return;
            };
            if !root.settings_operation_visible_current(
                &receipt,
                section,
                &self.mount,
                self.attempt,
                window_id,
                cx,
            ) {
                return;
            }
            let Some(native) = root.native_window else {
                self.status = Some("Launcher window geometry is unavailable.".into());
                cx.notify();
                return;
            };
            (native, receipt)
        };

        let metrics = match checked_geometry_target(native)
            .ok_or_else(|| "the launcher HWND could not be checked".to_owned())
            .and_then(|target| native_window_metrics(target, 1.0))
        {
            Ok(Some(metrics)) => metrics,
            Ok(None) => {
                self.status = Some("Launcher window geometry is unavailable.".into());
                cx.notify();
                return;
            }
            Err(error) => {
                self.status = Some(format!("Could not snapshot launcher geometry: {error}"));
                cx.notify();
                return;
            }
        };
        let Some(geometry) = static_geometry_snapshot(metrics) else {
            self.status = Some("Launcher window geometry is invalid.".into());
            cx.notify();
            return;
        };

        let still_current = !window.has_active_dialog(cx)
            && window.is_window_active()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.settings_search
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == section)
                    && root
                        .settings_editor
                        .section_expanded(settings_editor::MainSection::LauncherWindow)
                    && root.settings_interaction_current(window, cx)
                    && root.settings_operation_visible_current(
                        &receipt,
                        section,
                        &self.mount,
                        self.attempt,
                        window_id,
                        cx,
                    )
            });
        if !still_current
            || !self.mount.is_current()
            || self.busy()
            || self
                .draft
                .as_ref()
                .is_none_or(|draft| draft.follow_mouse || !draft.static_enabled)
        {
            return;
        }

        for (input, value) in self.inputs[4..8].iter().zip(geometry) {
            input.update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
        }
        self.status = None;
        cx.notify();
    }

    fn render_shared_save(
        &self,
        compact: bool,
        jump: Option<&settings_editor::jump::PanelJump>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let mut bar = div().id("settings-search-launcher-save-bar").flex().items_center()
            .when(self.draft.is_none(), |bar| bar.track_focus(&self.focus));
        if self.draft.is_some() {
            let button = Button::new("settings-search-save")
                    .label(if self.pending.is_some() {
                        "Saving…"
                    } else if compact {
                        "Save Search"
                    } else {
                        "Save Search and Launcher"
                    })
                    .accessibility_label("Save Search and Launcher Settings")
                    .small()
                    .disabled(self.busy())
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx)));
            let button = if let Some(jump) = jump.filter(|_| !self.busy()) {
                let role = settings_editor::jump::Role::SearchSave;
                let focus = jump.focus(role);
                jump.wrap(button.track_focus(&focus), role, focus, cx)
            } else {
                button.into_any_element()
            };
            bar = bar.child(button);
        }
        bar
    }

    fn render_shared_save_status(&self) -> AnyElement {
        if !self.reading && self.status.is_none() {
            return Empty.into_any_element();
        }
        let mut row = div()
            .id("settings-search-save-acknowledgement")
            .flex()
            .flex_col()
            .max_h(px(66.0))
            .overflow_y_scroll()
            .gap_2()
            .min_w(px(0.0))
            .max_w_full();
        if self.reading {
            row = row.child(Label::new("Reading Search and Launcher settings…"));
        }
        if let Some(status) = &self.status {
            row = row.child(Label::new(status.clone()).id("settings-search-status").whitespace_normal().flex_shrink_0());
        }
        row.into_any_element()
    }
}

#[derive(IntoElement)]
pub(super) struct SettingsProjection {
    pub owner: Entity<SearchSettings>,
    pub projection: Projection,
}

impl RenderOnce for SettingsProjection {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |owner, cx| {
            owner.sync_pending_controls(window, cx);
            owner.sync_scale_sliders(window, cx);
            owner.render_projection(self.projection, cx).into_any_element()
        })
    }
}

#[derive(IntoElement)]
pub(super) struct SharedSettingsSave {
    pub owner: Entity<SearchSettings>,
    pub compact: bool,
    pub jump: Option<settings_editor::jump::PanelJump>,
}

impl RenderOnce for SharedSettingsSave {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |owner, cx| {
            owner.sync_pending_controls(window, cx);
            owner.render_shared_save(self.compact, self.jump.as_ref(), cx).into_any_element()
        })
    }
}

#[derive(IntoElement)]
pub(super) struct SharedSettingsSaveStatus {
    pub owner: Entity<SearchSettings>,
}

impl RenderOnce for SharedSettingsSaveStatus {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner
            .update(app, |owner, _| owner.render_shared_save_status())
    }
}
impl RootWindow {
    pub(super) fn open_search_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_search.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let focus = self.settings_search_focus_handle.clone();
        let view = cx.new(|cx| SearchSettings::new(root, host, focus, window, cx));
        self.settings_search = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        view.update(cx, |view, cx| view.read(path, workers, permit, revision, window, cx));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_conditional_search_follows_live_grid_and_placement_without_changing_hits() {
        use super::{Target::*, conditional_search_focus as resolve};
        for target in [Rows, Columns, Respect, PluginOptOut] {
            assert_eq!(resolve(target, false, false, false), Grid);
            assert_eq!(resolve(target, true, false, false), target);
        }
        for target in [StaticX, StaticY, StaticWidth, StaticHeight] {
            for enabled in [false, true] {
                assert_eq!(resolve(target, true, true, enabled), FollowMouse);
            }
            assert_eq!(resolve(target, true, false, false), StaticPosition);
            assert_eq!(resolve(target, true, false, true), target);
        }
        assert_eq!(resolve(StaticPosition, false, true, false), FollowMouse);
        assert_eq!(resolve(StaticPosition, false, false, false), StaticPosition);
        assert_eq!(resolve(OffscreenX, false, true, false), OffscreenX);
    }

    #[test]
    fn settings_footer_route_jump_requires_saved_and_active_preferences() {
        use super::{MainRouteSnapshot, Settings, jump_route_verified};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let snapshot = Settings::jump_preferences_snapshot(path).unwrap();
        let desired = snapshot.values.clone();
        let mut other = desired.clone();
        other.enabled = !desired.enabled;
        let saved = MainRouteSnapshot::Jump(snapshot);
        assert!(jump_route_verified(&saved, &desired, &desired));
        assert!(!jump_route_verified(&saved, &desired, &other));
        assert!(!jump_route_verified(&saved, &other, &other));
    }

    #[test]
    fn search_reveal_projects_inner_layout_bounds_into_the_short_outer_viewport() {
        use super::{Bounds, px, reveal_projection_row, settings_navigation::reveal_control_offset};
        use gpui_kit::{point, size};
        let rect = |top, height| Bounds::new(point(px(0.), px(top)), size(px(360.), px(height)));
        let outer = rect(90., 74.);
        let inner = rect(122., 350.);
        for (layout_top, old, expected) in [
            (260., 0., 0.),      // Only the outer viewport clips this row.
            (540., -20., -253.), // Both viewports need to move.
            (310., -300., -23.), // Above the viewport after manual scrolling.
            (540., -250., -250.), // Already visible within the projection.
        ] {
            let (next, row) = reveal_projection_row(inner, rect(layout_top, 20.), px(old), px(400.));
            assert_eq!(next, px(expected));
            assert_eq!(row.top(), px(layout_top + expected));
            let delta = reveal_control_offset(outer, row, px(-100.), px(900.)) + px(100.);
            assert!(row.top() + delta >= outer.top() && row.bottom() + delta <= outer.bottom());
        }
    }

    #[test]
    fn settings_search_jump_orders_separate_sliders_inputs_and_conditional_controls() {
        use super::{Field, INPUT_ORDER, checkbox_order, slider_input};
        assert_eq!(checkbox_order(Field::StaticLocationEnabled, true), None);
        assert_eq!(checkbox_order(Field::StaticLocationEnabled, false), Some(13));
        let pair = |index| {
            let editor = INPUT_ORDER[slider_input(index)];
            [editor - 1, editor]
        };
        assert_eq!(pair(2), [2, 3]);
        assert_eq!(pair(3), [4, 5]);
        assert_eq!(pair(0), [19, 20]);
        assert_eq!(pair(1), [21, 22]);
        assert_eq!([INPUT_ORDER[8], INPUT_ORDER[3]], [9, 10]);
        assert_eq!(&INPUT_ORDER[4..8], &[14, 15, 16, 17]);
        assert_eq!(&INPUT_ORDER[12..], &[5, 6, 10, 11]);
    }

    #[test]
    fn settings_search_focus_rows_follow_the_rendered_conditional_order() {
        use super::{Projection, SettingRow, Target, rendered_settings_rows};
        use Target::*;

        let basic = [Autocomplete, Fuzzy, FuzzyValue, Usage, UsageValue, Exact, Page, Grid];
        let window = [AlwaysOnTop, LauncherIcon, LauncherTitle, JumpMode, JumpChord,
            JumpAlphabet, JumpReset, OffscreenX, OffscreenY, FollowMouse, StaticPosition];
        let static_rows = [StaticX, StaticY, StaticWidth, StaticHeight];
        for grid in [false, true] {
            for static_geometry in [false, true] {
                let mut expected_search = basic.to_vec();
                if grid {
                    expected_search.extend([Rows, Columns, Respect, PluginOptOut]);
                }
                let mut expected_window = window.to_vec();
                if static_geometry {
                    expected_window.extend(static_rows);
                }
                expected_window.extend([QueryScale, QueryScaleValue, ListScale, ListScaleValue]);

                for (projection, expected) in [(Projection::Search, expected_search), (Projection::Launcher, expected_window)] {
                    let actual: Vec<_> = rendered_settings_rows(projection, grid, static_geometry)
                        .flat_map(|row| match row {
                            SettingRow::Scale(_, slider, value, ..) => vec![slider, value],
                            SettingRow::JumpToggle => vec![JumpMode],
                            SettingRow::JumpReset => vec![JumpReset],
                            SettingRow::Checkbox(target, ..) | SettingRow::Number(target, ..) | SettingRow::Text(target, ..) => vec![target],
                            SettingRow::CheckboxGroup(fields) => fields.iter().map(|(target, ..)| *target).collect(),
                            SettingRow::NumberGroup(fields) => fields.iter().map(|(target, ..)| *target).collect(),
                            SettingRow::GridSize => vec![Rows, Columns],
                            SettingRow::Offscreen => vec![OffscreenX, OffscreenY],
                        })
                        .collect();
                    assert_eq!(actual, expected, "grid={grid}, static={static_geometry}");
                }
            }
        }
    }

    #[test]
    fn search_weight_and_grid_controls_share_rows_but_keep_distinct_inputs() {
        use super::{Projection, Target, rendered_settings_rows};
        use Target::*;

        let rows: Vec<_> = rendered_settings_rows(Projection::Search, true, false).collect();
        for (slider, numeric, input) in [(Fuzzy, FuzzyValue, 0), (Usage, UsageValue, 1)] {
            let (index, row) = rows.iter().copied().enumerate()
                .find(|(_, row)| row.contains(slider)).unwrap();
            assert!(row.contains(numeric));
            assert_eq!(row.number_input(slider), None);
            assert_eq!(row.number_input(numeric), Some(input));
            assert_eq!(index, if slider == Fuzzy { 1 } else { 2 });
        }
        let row = rows.iter().find(|row| row.contains(Rows)).unwrap();
        assert!(row.contains(Columns));
        assert_eq!(row.number_input(Rows), Some(8));
        assert_eq!(row.number_input(Columns), Some(3));
    }

    #[test]
    fn jump_targets_and_sample_use_distinct_controls() {
        use super::{Projection, SettingRow, Target, jump_sample, rendered_settings_rows};
        use multi_launcher::settings::HintAlphabet;
        let rows: Vec<_> = rendered_settings_rows(Projection::Launcher, false, false).collect();
        assert!(rows.iter().any(|row| matches!(row, SettingRow::JumpToggle)));
        assert!(rows.iter().any(|row| matches!(row, SettingRow::JumpReset)));
        for (target, input) in [(Target::JumpChord, 12), (Target::JumpAlphabet, 13)] {
            assert_eq!(rows.iter().find_map(|row| row.number_input(target)), Some(input));
        }
        let sample = jump_sample(&HintAlphabet::parse("AB").unwrap());
        let hints: std::collections::HashSet<_> = sample.split_whitespace().collect();
        assert_eq!(hints.len(), 5);
        assert!(hints.iter().all(|hint| hint.bytes().all(|b| b == b'A' || b == b'B')));
    }

    #[test]
    fn launcher_geometry_targets_share_one_scroll_row_and_keep_distinct_inputs() {
        use super::{Projection, SettingRow, Target, rendered_settings_rows};
        use Target::*;

        let rows: Vec<_> = rendered_settings_rows(Projection::Launcher, false, true).collect();
        for (target, input) in [(StaticX, 4), (StaticY, 5), (StaticWidth, 6), (StaticHeight, 7)] {
            let found = rows.iter().copied().enumerate()
                .find(|(_, row)| row.contains(target))
                .and_then(|(index, row)| row.number_input(target).map(|input| (index, input)));
            assert_eq!(found, Some((9, input)));
        }
        assert_eq!(rows.iter().filter(|row| matches!(row, SettingRow::NumberGroup(_))).count(), 1);
        assert!(rendered_settings_rows(Projection::Launcher, false, false)
            .all(|row| !matches!(row, SettingRow::NumberGroup(_))));
        assert_eq!(
            rendered_settings_rows(Projection::Search, false, true).filter(|row| matches!(row, SettingRow::NumberGroup(_))).count(),
            0,
        );
    }

    #[test]
    fn launcher_branding_targets_share_a_wrapping_row_with_distinct_controls() {
        use super::{Field, Projection, Target, rendered_settings_rows};

        let rows: Vec<_> = rendered_settings_rows(Projection::Launcher, false, true).collect();
        let find = |target| rows.iter().copied().enumerate()
            .find(|(_, row)| row.contains(target))
            .and_then(|(index, row)| row.checkbox_field(target).map(|field| (index, field)));
        assert_eq!(find(Target::AlwaysOnTop), Some((0, Field::AlwaysOnTop)));
        assert_eq!(find(Target::LauncherIcon), Some((1, Field::LauncherIcon)));
        assert_eq!(find(Target::LauncherTitle), Some((1, Field::LauncherTitle)));
    }

    #[test]
    fn snapshot_uses_outer_origin_and_inner_size_in_logical_units() {
        let metrics = super::super::NativeWindowMetrics {
            outer: super::super::NativeWindowRect {
                left: 125,
                top: 137,
                right: 1378,
                bottom: 1002,
            },
            client_width: 1250,
            client_height: 825,
            scale_factor: 1.25,
        };
        assert_eq!(super::static_geometry_snapshot(metrics), Some([100, 109, 1000, 660]));
        assert_eq!(
            super::static_geometry_snapshot(super::super::NativeWindowMetrics {
                scale_factor: 0.0,
                ..metrics
            }),
            None,
        );
    }

    use super::{
        Values, apply_acknowledged, read_settlement_is_current, refresh_policy,
        resolve_count, resolve_float, save_settlement_is_current,
    };
    use multi_launcher::settings::{ScopedSetting as Field, ScopedSettingValue as Value, Settings};

    #[test]
    fn grid_fields_update_live_catalog_only_after_exact_ack() {
        use multi_launcher::settings::ScopedSettingsAcknowledgement;

        let settings = Settings::default();
        let baseline = Values::from_settings(&settings);
        let mut desired = baseline.clone();
        desired.rows = if baseline.rows == 7 { 8 } else { 7 };
        desired.plugin_opt_out = vec!["Note".into()];
        let changes = baseline.changes(&desired);
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let original = catalog.query_results_layout.clone();
        let wrong = ScopedSettingsAcknowledgement { values: vec![], persisted: true };
        assert!(!apply_acknowledged(&mut catalog, &changes, &wrong));
        assert_eq!(catalog.query_results_layout, original);
        let correct = ScopedSettingsAcknowledgement {
            values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
            persisted: true,
        };
        assert!(apply_acknowledged(&mut catalog, &changes, &correct));
        assert_eq!(catalog.query_results_layout.rows, desired.rows);
        assert_eq!(catalog.query_results_layout.plugin_opt_out, desired.plugin_opt_out);
        assert_eq!(catalog.query_results_layout.cols, original.cols);
    }

    #[test]
    fn launcher_scale_rows_reveal_the_slider_and_its_own_numeric_input() {
        use super::{Projection, Target::*, rendered_settings_rows};
        for geometry in [false, true] {
            let rows: Vec<_> = rendered_settings_rows(Projection::Launcher, false, geometry).collect();
            for (index, slider, value) in [(0, QueryScale, QueryScaleValue), (1, ListScale, ListScaleValue)] {
                let row = rows[9 + usize::from(geometry) + index];
                assert!(matches!(row, super::SettingRow::Scale(row_id, ..) if row_id == index));
                assert!(row.contains(slider) && row.contains(value));
                assert_eq!(row.number_input(slider), None);
                assert_eq!(row.number_input(value), Some(10 + index));
            }
        }
    }

    #[test]
    fn launcher_scale_draft_discard_restores_both_numeric_controls() {
        let before = Values::from_settings(&Settings {
            query_scale: Some(1.75), list_scale: Some(0.75), ..Settings::default()
        });
        let texts = before.texts();
        let mut draft = super::RestartDraft {
            jump_dirty: false, baseline: Some(before.clone()), draft: Some(before.clone()),
            placement_text_baseline: std::array::from_fn(|i| texts[i + 4].clone()),
            texts, busy: false,
        };
        for index in [10, 11] {
            draft.texts[index].clear();
            assert!(draft.dirty());
            draft.texts = before.texts();
            assert!(!draft.dirty());
            assert_eq!(&draft.texts[10..12], &["1.75", "0.75"]);
        }
    }

    #[test]
    fn launcher_scales_validate_and_settle_independently_without_refreshing_search() {
        use super::{changed_scales, resolve_scale, ScopedSettingsAcknowledgement};
        let settings = Settings { query_scale: None, list_scale: None, ..Settings::default() };
        let before = Values::from_settings(&settings);
        assert_eq!(&before.texts()[10..12], &["1", "1"]);
        assert_eq!(changed_scales(&before.changes(&before)), (None, None));
        for text in ["", "NaN", "inf", "0.49", "5.001"] {
            assert!(resolve_scale(text).is_err());
        }
        for (query, list, expected) in [
            ("0.5", "1", (Some(0.5), None)),
            ("1", "5", (None, Some(5.0))),
            ("1.25", "2", (Some(1.25), Some(2.0))),
        ] {
            let mut desired = before.clone();
            desired.query_scale = resolve_scale(query).unwrap();
            desired.list_scale = resolve_scale(list).unwrap();
            let changes = before.changes(&desired);
            assert_eq!(changed_scales(&changes), expected);
            let policy = refresh_policy(&changes, "apps");
            assert!(!policy.rescore && !policy.relayout && !policy.completion && !policy.page_jump);
            let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
            let mut ack = ScopedSettingsAcknowledgement {
                values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
                persisted: true,
            };
            assert!(apply_acknowledged(&mut catalog, &changes, &ack));
            ack.values[0].1 = Value::Float(1.0);
            assert!(!apply_acknowledged(&mut catalog, &changes, &ack));
        }
    }

    #[test]
    fn launcher_always_on_top_is_draft_only_until_exact_ack_and_never_refreshes_search() {
        use multi_launcher::settings::ScopedSettingsAcknowledgement;
        for initial in [false, true] {
            let settings = Settings { always_on_top: initial, ..Settings::default() };
            let original = Values::from_settings(&settings);
            let mut desired = original.clone();
            desired.always_on_top = !initial;
            let changes = original.changes(&desired);
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].field, Field::AlwaysOnTop);
            assert_eq!(changes[0].baseline, Value::Bool(initial));
            assert_eq!(changes[0].desired, Value::Bool(!initial));
            let policy = refresh_policy(&changes, "active query");
            assert!(!policy.completion && !policy.relayout && !policy.rescore && !policy.page_jump);
            let mut baseline = Some(original.clone());
            let mut draft = Some(desired.clone());
            let wrong = Ok(ScopedSettingsAcknowledgement {
                values: vec![(Field::AlwaysOnTop, Value::Bool(initial))], persisted: true,
            });
            assert!(!super::accept_draft_ack(&mut baseline, &mut draft, &desired, &changes, &wrong));
            assert_eq!(baseline.as_ref(), Some(&original));
            assert_eq!(draft.as_ref(), Some(&desired));
            assert_eq!(Values::from_settings(&settings), original);
            let exact = Ok(ScopedSettingsAcknowledgement {
                values: vec![(Field::AlwaysOnTop, Value::Bool(!initial))], persisted: true,
            });
            assert!(super::accept_draft_ack(&mut baseline, &mut draft, &desired, &changes, &exact));
            assert_eq!(baseline.as_ref(), Some(&desired));
            assert_eq!(baseline, draft);
        }
    }

    #[test]
    fn launcher_branding_changes_apply_independently_only_after_exact_ack() {
        use multi_launcher::settings::ScopedSettingsAcknowledgement;

        let mut settings = Settings::default();
        settings.show_launcher_icon = true;
        settings.show_launcher_title = true;
        let baseline = Values::from_settings(&settings);
        let mut desired = baseline.clone();
        desired.show_launcher_icon = false;
        let changes = baseline.changes(&desired);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::LauncherIcon);
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        catalog.branding = super::super::launcher_header::Branding { icon: true, title: true };
        let wrong = ScopedSettingsAcknowledgement {
            values: vec![(Field::LauncherTitle, Value::Bool(false))],
            persisted: true,
        };
        assert!(!apply_acknowledged(&mut catalog, &changes, &wrong));
        assert!(catalog.branding.icon && catalog.branding.title);
        let correct = ScopedSettingsAcknowledgement {
            values: vec![(Field::LauncherIcon, Value::Bool(false))],
            persisted: true,
        };
        assert!(apply_acknowledged(&mut catalog, &changes, &correct));
        assert!(!catalog.branding.icon && catalog.branding.title);
        desired = baseline.clone();
        desired.show_launcher_title = false;
        let changes = baseline.changes(&desired);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::LauncherTitle);
        let correct = ScopedSettingsAcknowledgement {
            values: vec![(Field::LauncherTitle, Value::Bool(false))],
            persisted: true,
        };
        assert!(apply_acknowledged(&mut catalog, &changes, &correct));
        assert!(!catalog.branding.icon && !catalog.branding.title);
    }

    #[test]
    fn exact_ack_changes_live_catalog_and_chooses_one_refresh() {
        use multi_launcher::settings::{
            ScopedSettingChange as Change, ScopedSettingsAcknowledgement,
        };
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let changes = vec![
            Change {
                field: Field::QueryAutocomplete,
                baseline: Value::Bool(true),
                desired: Value::Bool(false),
            },
            Change {
                field: Field::GridColumns,
                baseline: Value::Count(catalog.query_results_layout.cols),
                desired: Value::Count(4),
            },
        ];
        let wrong = ScopedSettingsAcknowledgement {
            values: vec![(Field::QueryAutocomplete, Value::Bool(false))],
            persisted: true,
        };
        assert!(!apply_acknowledged(&mut catalog, &changes, &wrong));
        assert!(catalog.query_autocomplete);
        let correct = ScopedSettingsAcknowledgement {
            values: changes
                .iter()
                .map(|change| (change.field, change.desired.clone()))
                .collect(),
            persisted: true,
        };
        assert!(apply_acknowledged(&mut catalog, &changes, &correct));
        assert!(!catalog.query_autocomplete);
        assert_eq!(catalog.query_results_layout.cols, 4);
        let both = refresh_policy(&changes, "needle");
        assert!(both.completion && both.relayout && !both.rescore);
        let autocomplete = refresh_policy(&changes[..1], "needle");
        assert!(autocomplete.completion && !autocomplete.relayout && !autocomplete.rescore);
        let layout = refresh_policy(&changes[1..], "=2+2");
        assert!(!layout.completion && layout.relayout && !layout.rescore);
        let score = [Change {
            field: Field::FuzzyWeight,
            baseline: Value::Float(1.0),
            desired: Value::Float(2.0),
        }];
        let scalar = refresh_policy(&score, "=2+2");
        assert!(!scalar.rescore && !scalar.relayout);
        assert!(refresh_policy(&score, "ordinary").rescore);
        assert!(refresh_policy(&score, "= history").rescore);
        let page = [Change {
            field: Field::PageJump,
            baseline: Value::Count(2),
            desired: Value::Count(3),
        }];
        let page_policy = refresh_policy(&page, "=2+2");
        assert!(page_policy.page_jump && !page_policy.relayout && !page_policy.rescore);
    }

    #[test]
    fn failed_or_wrong_ack_keeps_retryable_draft_until_exact_ack() {
        use multi_launcher::settings::{ScopedSettingsAcknowledgement, ScopedSettingsError};
        let mut baseline = Some(Values::from_settings(&Settings::default()));
        let mut desired = baseline.clone().unwrap();
        desired.exact = !desired.exact;
        let mut draft = Some(desired.clone());
        let changes = baseline.as_ref().unwrap().changes(&desired);
        let failure = Err(ScopedSettingsError::Store("failed".into()));
        assert!(!super::accept_draft_ack(
            &mut baseline,
            &mut draft,
            &desired,
            &changes,
            &failure
        ));
        assert_ne!(baseline, draft);
        let wrong = Ok(ScopedSettingsAcknowledgement {
            values: vec![],
            persisted: true,
        });
        assert!(!super::accept_draft_ack(
            &mut baseline,
            &mut draft,
            &desired,
            &changes,
            &wrong
        ));
        assert_ne!(baseline, draft);
        let exact = Ok(ScopedSettingsAcknowledgement {
            values: changes
                .iter()
                .map(|change| (change.field, change.desired.clone()))
                .collect(),
            persisted: true,
        });
        assert!(super::accept_draft_ack(
            &mut baseline,
            &mut draft,
            &desired,
            &changes,
            &exact
        ));
        assert_eq!(baseline, draft);
    }

    fn search_operation_fixture() -> (
        super::super::settings_editor::SettingsEditorState,
        super::super::utility_mount::MountOwner,
        super::super::utility_mount::MountReceipt,
        gpui_kit::EntityId,
        super::super::settings_editor::SettingsOperationReceipt,
    ) {
        let mut shell = super::super::settings_editor::SettingsEditorState::default();
        shell.attach(
            gpui_kit::WindowId::from(7),
            super::super::NativeWindow {
                identity: super::super::ForegroundIdentity {
                    hwnd: 11,
                    process_id: 12,
                    thread_id: 13,
                },
            },
        );
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let section = gpui_kit::EntityId::from(99);
        let receipt = shell
            .host_owner()
            .operation(section, mount.clone(), 5, 21, gpui_kit::WindowId::from(7))
            .expect("mounted Search should issue a receipt");
        (shell, owner, mount, section, receipt)
    }

    #[test]
    fn search_read_settlement_requires_exact_live_section_attempt() {
        let (mut shell, owner, mount, section, receipt) = search_operation_fixture();
        assert!(read_settlement_is_current(&receipt, section, &mount, 5, true));
        assert!(!read_settlement_is_current(&receipt, section, &mount, 5, false));
        assert!(!read_settlement_is_current(&receipt, section, &mount, 6, true));
        assert!(!read_settlement_is_current(
            &receipt,
            gpui_kit::EntityId::from(100),
            &mount,
            5,
            true,
        ));
        let replacement = owner.attach();
        assert!(!read_settlement_is_current(&receipt, section, &replacement, 5, true));
        shell.retire();
        assert!(!read_settlement_is_current(&receipt, section, &mount, 5, true));
    }

    #[test]
    fn search_save_settlement_requires_exact_receipt_and_acknowledgement() {
        let (mut shell, owner, mount, section, receipt) = search_operation_fixture();
        assert!(save_settlement_is_current(&receipt, section, &mount, 5, Some(7), 7));
        assert!(!save_settlement_is_current(&receipt, section, &mount, 5, None, 7));
        assert!(!save_settlement_is_current(&receipt, section, &mount, 5, Some(8), 7));
        assert!(!save_settlement_is_current(&receipt, section, &mount, 6, Some(7), 7));
        let replacement = owner.attach();
        assert!(!save_settlement_is_current(&receipt, section, &replacement, 5, Some(7), 7));
        shell.retire();
        assert!(!save_settlement_is_current(&receipt, section, &mount, 5, Some(7), 7));
    }

    #[test]
    fn numeric_controls_require_stock_ranges_and_preserve_hidden_or_untouched_values() {
        assert_eq!(resolve_float("0.10", 0.1), Ok(0.1));
        assert!(resolve_float("NaN", 0.1).is_err());
        assert!(resolve_float("5.1", 0.1).is_err());
        assert_eq!(resolve_float("7", 7.0), Ok(7.0));
        assert_eq!(resolve_count("invalid", 3, false), Ok(3));
        assert!(resolve_count("0", 3, true).is_err());
        assert!(resolve_count("101", 3, true).is_err());
    }
    #[test]
    fn grid_opt_out_preserves_hidden_values_and_parses_stock_list() {
        let baseline = vec!["Note".to_owned(), "Todo".to_owned()];
        assert_eq!(super::resolve_opt_out("other", &baseline, false), baseline);
        assert_eq!(super::resolve_opt_out("Note, Todo", &baseline, true), baseline);
        assert_eq!(
            super::resolve_opt_out(" Note, , FILE, Note ", &baseline, true),
            vec!["Note".to_owned(), "FILE".to_owned(), "Note".to_owned()]
        );
        assert!(super::resolve_opt_out(" , ", &baseline, true).is_empty());
    }
    #[test]
    fn changes_include_only_edited_search_values_and_preserve_other_grid_fields() {
        let settings = Settings::default();
        let before = Values::from_settings(&settings);
        let mut after = before.clone();
        after.fuzzy = 3.0;
        after.columns = 4;
        let changes = before.changes(&after);
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().any(
            |change| change.field == Field::FuzzyWeight && change.desired == Value::Float(3.0)
        ));
        assert!(
            changes
                .iter()
                .any(|change| change.field == Field::GridColumns
                    && change.desired == Value::Count(4))
        );
        assert!(!changes.iter().any(|change| matches!(change.field, Field::GridRows | Field::GridPluginOptOut)));
        let mut grid = before.clone();
        grid.rows = if before.rows == 7 { 8 } else { 7 };
        grid.plugin_opt_out = vec!["notes".into()];
        let changes = before.changes(&grid);
        assert!(changes.iter().any(|change| change.field == Field::GridRows
            && change.desired == Value::Count(grid.rows)));
        assert!(changes.iter().any(|change| change.field == Field::GridPluginOptOut
            && change.desired == Value::Strings(grid.plugin_opt_out.clone())));
        assert!(super::refresh_policy(&changes, "").relayout);
    }

    #[test]
    fn offscreen_position_is_sparse_signed_and_independent_of_static_geometry() {
        use super::{ORDINARY_SLOTS, Projection, Target, rendered_settings_rows, resolve_offscreen};
        let before = Values::from_settings(&Settings { offscreen_pos: None, ..Settings::default() });
        assert_eq!(&before.texts()[12..], &["2000", "2000"]);
        assert_eq!(resolve_offscreen("2000", "2000", None), Ok(None));
        assert_eq!(resolve_offscreen("2000", "2000", Some((1, 2))), Ok(Some((2000, 2000))));
        for invalid in ["", "0.5", "2147483648", "-2147483649"] {
            assert!(resolve_offscreen(invalid, "0", None).is_err());
            assert!(resolve_offscreen("0", invalid, None).is_err());
        }
        let mut after = before.clone();
        after.offscreen = resolve_offscreen("-2147483648", "2147483647", None).unwrap();
        let changes = before.changes(&after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::OffscreenPosition);
        assert_eq!(changes[0].baseline, Value::OptionalPair(None));
        assert_eq!(changes[0].desired, Value::OptionalPair(Some((i32::MIN, i32::MAX))));
        assert_eq!(&ORDINARY_SLOTS[12..], &[14, 15]);
        for geometry in [false, true] {
            let row = rendered_settings_rows(Projection::Launcher, false, geometry).nth(6).unwrap();
            assert_eq!(row.number_input(Target::OffscreenX), Some(14));
            assert_eq!(row.number_input(Target::OffscreenY), Some(15));
        }
    }

    #[test]
    fn placement_changes_include_the_whole_group_and_optional_signed_values() {
        let mut settings = Settings::default();
        settings.follow_mouse = false;
        settings.static_location_enabled = true;
        settings.static_pos = Some((-50, 20));
        settings.static_size = None;
        let before = Values::from_settings(&settings);
        let mut after = before.clone();
        after.follow_mouse = true;
        after.static_enabled = false;
        after.static_position = None;
        let changes = before.changes(&after);
        assert_eq!(changes.len(), 4);
        assert!(changes.iter().any(|change| change.field == Field::StaticPosition && change.baseline == Value::OptionalPair(Some((-50, 20))) && change.desired == Value::OptionalPair(None)));
        assert!(changes.iter().any(|change| change.field == Field::StaticSize && change.baseline == change.desired));
        assert_eq!(super::resolve_coordinate("-25", 4, true), Ok(-25));
        assert_eq!(super::resolve_coordinate("invalid", 4, false), Ok(4));
        assert!(super::resolve_coordinate("invalid", 4, true).is_err());
        assert!(!super::displayed_static(true, true));
        assert!(super::displayed_static(false, true));
    }

    #[test]
    fn settings_footer_search_prepares_all_ordinary_fields_before_accepting_an_ack() {
        let before = Values::from_settings(&Settings {
            follow_mouse: false,
            static_location_enabled: true,
            static_pos: Some((-50, 20)),
            static_size: Some((400, 220)),
            offscreen_pos: None,
            ..Settings::default()
        });
        let mut draft = before.clone();
        draft.autocomplete = !draft.autocomplete;
        let mut texts = before.texts();
        let placement = std::array::from_fn(|i| texts[i + 4].clone());
        texts[4] = "not a coordinate".into();
        assert!(before.resolve_draft(draft.clone(), &texts, &placement).is_err());
        texts[4] = "-1350".into();
        texts[12] = "invalid".into();
        assert!(before.resolve_draft(draft.clone(), &texts, &placement).is_err());
        texts[12] = "-3400".into();
        let desired = before.resolve_draft(draft.clone(), &texts, &placement).unwrap();
        assert_eq!(desired.static_position, Some((-1350, 20)));
        assert_eq!(desired.offscreen, Some((-3400, 2000)));
        let changes = before.changes(&desired);
        assert_eq!(changes.len(), 6);
        let mut ack = super::ScopedSettingsAcknowledgement {
            persisted: true,
            values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
        };
        let mut baseline = Some(before.clone());
        let mut retained = Some(draft.clone());
        let missing = ack.values.pop().unwrap();
        assert!(!super::accept_draft_ack(&mut baseline, &mut retained, &desired, &changes, &Ok(ack.clone())));
        assert_eq!(baseline, Some(before));
        assert_eq!(retained, Some(draft));
        ack.values.push(missing);
        assert!(super::accept_draft_ack(&mut baseline, &mut retained, &desired, &changes, &Ok(ack)));
        assert_eq!(baseline, Some(desired.clone()));
        assert_eq!(retained, Some(desired));
    }

    #[test]
    fn settings_footer_search_preserves_placement_scratch_on_formatting_only_edits() {
        let before = Values::from_settings(&Settings {
            fuzzy_weight: 0.1,
            static_location_enabled: false,
            static_pos: None,
            static_size: None,
            ..Settings::default()
        });
        let mut texts = before.texts();
        texts[4] = "-321".into();
        let placement = std::array::from_fn(|i| texts[i + 4].clone());
        texts[0] = "0.10".into();
        let desired = before.resolve_draft(before.clone(), &texts, &placement).unwrap();
        assert_eq!(desired, before);
        assert!(before.changes(&desired).is_empty());
    }

    #[test]
    fn hidden_placement_scratch_has_its_own_acknowledged_baseline() {
        let mut settings = Settings::default();
        settings.static_pos = None;
        settings.static_size = None;
        let values = Values::from_settings(&settings);
        let mut texts = values.texts();
        texts[4] = "-321".into();
        let mut draft = super::RestartDraft {
            jump_dirty: false,
            baseline: Some(values.clone()), draft: Some(values), texts,
            placement_text_baseline: ["0".into(), "0".into(), "400".into(), "220".into()], busy: false,
        };
        assert!(draft.dirty());
        draft.placement_text_baseline = std::array::from_fn(|i| draft.texts[i + 4].clone());
        assert!(!draft.dirty());
        assert_eq!(draft.texts[4], "-321");
    }
}
