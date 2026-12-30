//! Checked, unsanitized Dashboard editor transactions.
use super::config::{DashboardConfig, GridConfig, SlotConfig, dashboard_config_transaction_guard};
use super::placement::{
    GRID_DIMENSION_MAX, Placement, PlacementError, PlacementOutcome, SplitDirection, check_exact,
    clamp_placement, compact_plan, nearest_fit, normalization_rejection, split_plan,
};
use super::widgets::{
    ClipboardRecentConfig, CommandHistoryConfig, FrequentCommandsConfig, NoteOpenMode,
    NotesTagsConfig, PinnedCommandsConfig, PinnedLayout, RecentCommandsConfig, RecentNotesConfig, QuickToolEntry,
    QuickToolsConfig, TodoSort, TodoStatusFilter, TodoWidgetConfig, TodoFocusConfig,
    TodoFocusStatusFilter, parse_todo_focus_tags, WeatherSiteConfig,
    WidgetRegistry,
};
use serde::de::{Deserializer, Error, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

mod monitor_properties;
mod notes_display_properties;
pub mod reference_properties;

pub use monitor_properties::{MonitorProperty, MonitorSettings};
pub use notes_display_properties::{NotesGraphProperty, NotesRecentProperty};

type RawObject = BTreeMap<String, Box<RawValue>>;

#[derive(Clone, Debug)]
enum Fields {
    Object(RawObject),
    Array(Vec<Box<RawValue>>),
}

#[derive(Clone, Debug)]
struct RawRecord {
    original: Box<RawValue>,
    fields: Fields,
    changed: bool,
}

impl RawRecord {
    fn parse(raw: Box<RawValue>) -> anyhow::Result<Self> {
        let fields = if raw.get().trim_start().starts_with('[') {
            Fields::Array(serde_json::from_str(raw.get())?)
        } else {
            Fields::Object(unique_object(raw.get().as_bytes())?)
        };
        Ok(Self {
            original: raw,
            fields,
            changed: false,
        })
    }

    fn get(&self, key: &str, index: usize) -> Option<&RawValue> {
        match &self.fields {
            Fields::Object(values) => values.get(key).map(AsRef::as_ref),
            Fields::Array(values) => values.get(index).map(AsRef::as_ref),
        }
    }

    fn set(
        &mut self,
        key: &str,
        index: usize,
        value: Option<Box<RawValue>>,
        defaults: &[Box<RawValue>],
    ) {
        match &mut self.fields {
            Fields::Object(values) => {
                if let Some(value) = value {
                    values.insert(key.into(), value);
                } else {
                    values.remove(key);
                }
            }
            Fields::Array(values) => {
                if value.is_none() && index >= values.len() {
                    return;
                }
                while values.len() <= index {
                    values.push(defaults[values.len()].clone());
                }
                values[index] = value.unwrap_or_else(|| defaults[index].clone());
            }
        }
        self.changed = true;
    }

    fn raw(&self) -> anyhow::Result<Box<RawValue>> {
        if !self.changed {
            return Ok(self.original.clone());
        }
        Ok(match &self.fields {
            Fields::Object(values) => to_raw_value(values)?,
            Fields::Array(values) => to_raw_value(values)?,
        })
    }
}

fn values(items: &[serde_json::Value]) -> Vec<Box<RawValue>> {
    items
        .iter()
        .map(|value| to_raw_value(value).expect("JSON values serialize"))
        .collect()
}

fn slot_defaults() -> Vec<Box<RawValue>> {
    values(&[
        serde_json::json!(null),
        serde_json::json!(""),
        serde_json::json!(0),
        serde_json::json!(0),
        serde_json::json!(1),
        serde_json::json!(1),
        serde_json::json!(null),
        serde_json::json!("scroll"),
    ])
}

fn unique_object(bytes: &[u8]) -> anyhow::Result<RawObject> {
    struct Unique(RawObject);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct ObjectVisitor;
            impl<'de> Visitor<'de> for ObjectVisitor {
                type Value = Unique;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("an object with unique keys")
                }
                fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Unique, M::Error> {
                    let mut object = RawObject::new();
                    while let Some((key, value)) = map.next_entry::<String, Box<RawValue>>()? {
                        if object.insert(key, value).is_some() {
                            return Err(M::Error::custom("duplicate dashboard member"));
                        }
                    }
                    Ok(Unique(object))
                }
            }
            deserializer.deserialize_map(ObjectVisitor)
        }
    }
    Ok(serde_json::from_slice::<Unique>(bytes)?.0)
}

fn quick_tools_raw_queries(
    settings: &RawObject,
    config: &QuickToolsConfig,
) -> anyhow::Result<Vec<Box<RawValue>>> {
    match settings.get("queries") {
        Some(raw) => Ok(serde_json::from_str(raw.get())?),
        None => Ok(config.queries.iter().map(to_raw_value).collect::<Result<_, _>>()?),
    }
}

fn read(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotToken(u64);

/// A checked layout proposal failed validation. Stale draft receipts, storage
/// failures and malformed raw records are separate errors, not placement advice.
#[derive(Debug)]
pub struct LayoutRejection(String);

impl std::fmt::Display for LayoutRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LayoutRejection {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashboardPlacementProblem {
    EmptyGrid,
    OutsideGrid { token: SlotToken },
    Overlap { first: SlotToken, second: SlotToken, row: usize, col: usize },
}

#[derive(Clone, Debug)]
pub struct DraftSlot {
    pub token: SlotToken,
    pub slot: SlotConfig,
    raw: RawRecord,
    placement_changed: bool,
    compact_clip_grid: Option<(u8, u8)>,
}

impl DraftSlot {
    pub fn editor_label(&self, index: usize) -> Cow<'_, str> {
        match self.slot.id.as_deref() {
            Some(id) => Cow::Borrowed(id),
            None => Cow::Owned(format!("slot-{index}")),
        }
    }

    fn set_placement(&mut self, placement: Placement) -> anyhow::Result<bool> {
        let current = Placement::from(&self.slot);
        anyhow::ensure!(
            placement.row_span > 0 && placement.col_span > 0,
            "Dashboard spans must be positive"
        );
        if current == placement {
            return Ok(false);
        }
        let defaults = slot_defaults();
        for (key, index, changed, value) in [
            ("row", 2, current.row != placement.row, to_raw_value(&placement.row)?),
            ("col", 3, current.col != placement.col, to_raw_value(&placement.col)?),
            ("row_span", 4, current.row_span != placement.row_span, to_raw_value(&placement.row_span)?),
            ("col_span", 5, current.col_span != placement.col_span, to_raw_value(&placement.col_span)?),
        ] {
            if changed {
                self.raw.set(key, index, Some(value), &defaults);
            }
        }
        self.slot.row = placement.row;
        self.slot.col = placement.col;
        self.slot.row_span = placement.row_span;
        self.slot.col_span = placement.col_span;
        self.placement_changed = true;
        self.compact_clip_grid = None;
        Ok(true)
    }
}

fn command_history_settings(
    slot: &DraftSlot,
) -> anyhow::Result<(CommandHistoryConfig, RawObject)> {
    anyhow::ensure!(
        slot.slot.widget == "command_history",
        "Command History slot changed"
    );
    let config = if slot.slot.settings.is_null() {
        CommandHistoryConfig::default()
    } else {
        serde_json::from_value::<CommandHistoryConfig>(slot.slot.settings.clone())?
    };
    let settings = match slot.raw.get("settings", 6) {
        None => RawObject::new(),
        Some(value) if value.get().trim() == "null" => RawObject::new(),
        Some(value) => unique_object(value.get().as_bytes())?,
    };
    Ok((config, settings))
}

fn clipboard_recent_settings(
    slot: &DraftSlot,
) -> anyhow::Result<(ClipboardRecentConfig, RawObject)> {
    anyhow::ensure!(
        slot.slot.widget == "clipboard_recent",
        "Recent Clipboard Items slot changed"
    );
    match slot.raw.get("settings", 6) {
        None => Ok((ClipboardRecentConfig::default(), RawObject::new())),
        Some(value) if value.get().trim() == "null" => {
            Ok((ClipboardRecentConfig::default(), RawObject::new()))
        }
        Some(value) => {
            let raw = unique_object(value.get().as_bytes())?;
            let config = serde_json::from_value(slot.slot.settings.clone())?;
            Ok((config, raw))
        }
    }
}

/// Immutable receipt for the canonical file underlying a Dashboard draft.
/// Presentation workers can carry it without retaining the draft mutex.
#[derive(Clone, Debug)]
pub struct DashboardBaselineReceipt {
    path: PathBuf,
    preimage: Option<Vec<u8>>,
}

impl DashboardBaselineReceipt {
    /// The caller must not already hold the canonical Dashboard write lock.
    pub fn is_current(&self) -> anyhow::Result<bool> {
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _guard = dashboard_config_transaction_guard();
        Ok(read(&self.path)? == self.preimage)
    }
}

#[derive(Debug)]
pub struct DashboardDraft {
    path: PathBuf,
    preimage: Option<Vec<u8>>,
    root: RawRecord,
    grid: GridConfig,
    baseline_grid: GridConfig,
    grid_raw: RawRecord,
    grid_changed: bool,
    slots_changed: bool,
    slots: Vec<DraftSlot>,
    next_token: u64,
    committed_unverified: bool,
}

pub enum QueryListProperty {
    Materialize,
    Edit(super::widgets::QueryListConfig),
    Reset,
}

pub struct QueryListEdit {
    pub changed: bool,
    pub config: super::widgets::QueryListConfig,
    pub parse_error: Option<String>,
}

pub enum PinnedResultsProperty {
    Materialize { fallback: Option<String> },
    Edit(super::widgets::PinnedQueryResultsConfig),
    Reset,
}

pub struct PinnedResultsEdit {
    pub changed: bool,
    pub config: super::widgets::PinnedQueryResultsConfig,
    pub parse_error: Option<String>,
}

pub enum TempfilesProperty {
    Materialize,
    /// Settle all currently visible fields against one checked slot, including a
    /// pending minimum interval if this action hides the throttle control.
    Edit {
        limit: usize,
        interval: f32,
        mode: super::widgets::RefreshMode,
        throttle: Option<f32>,
    },
    Reset,
}

pub struct TempfilesEdit {
    pub changed: bool,
    pub config: super::widgets::TempfilesConfig,
    pub parse_error: Option<String>,
}

pub enum WeatherProperty {
    Materialize,
    /// None leaves that field untouched. A blank submitted string clears it.
    Edit { location: Option<String>, url: Option<String> },
    UseDefault,
    Reset,
}

pub struct WeatherEdit {
    pub changed: bool,
    pub config: WeatherSiteConfig,
    pub parse_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarMode {
    Day,
    #[default]
    Week,
    Month,
}

/// Typed Calendar settings carried by the checked Dashboard editor.
/// Its serialized defaults are checked against the registered widget defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarSettings {
    pub mode: CalendarMode,
    pub default_date: Option<String>,
    pub range_days: u32,
    pub show_completed: bool,
    pub show_tags: bool,
    pub max_items: usize,
    pub compact: bool,
}

impl Default for CalendarSettings {
    fn default() -> Self {
        Self {
            mode: CalendarMode::Week,
            default_date: None,
            range_days: 7,
            show_completed: true,
            show_tags: true,
            max_items: 8,
            compact: false,
        }
    }
}

pub enum CalendarProperty {
    Materialize,
    Edit(CalendarSettings),
    Reset,
}

pub struct CalendarEdit {
    pub changed: bool,
    pub config: CalendarSettings,
    pub parse_error: Option<String>,
}

#[derive(Clone, Copy)]
pub enum NotesTagsProperty {
    Count(usize),
    ShowCounts(bool),
    Reset,
}

pub enum RecentNotesProperty {
    Count(usize),
    FilterTag(String),
    ShowSnippet(bool),
    OpenMode(NoteOpenMode),
    Reset,
}

#[derive(Clone)]
pub enum ScratchpadProperty {
    Interval(f32),
    Mode(super::widgets::RefreshMode),
    Throttle(f32),
    ManualOnly(bool),
    Debounce(f32),
    Path(String),
    Reset,
}

pub enum RecentCommandsProperty {
    Count(usize),
    Reset,
}

#[derive(Clone, Copy)]
pub enum CommandHistoryProperty {
    Count(usize),
    ShowPinnedOnly(bool),
    ShowFilter(bool),
    Reset,
}

pub enum FrequentCommandsProperty {
    Count(usize),
    Reset,
}

#[derive(Clone)]
pub enum QuickToolsProperty {
    Materialize,
    PreferredColumns(usize),
    VisibleRows(usize),
    ReplaceQuery { index: usize, expected: QuickToolEntry, query: String },
    SetAutoSubmit { index: usize, expected: QuickToolEntry, auto_submit: bool },
    MoveUp { index: usize, expected: QuickToolEntry },
    MoveDown { index: usize, expected: QuickToolEntry },
    Remove { index: usize, expected: QuickToolEntry },
    Add,
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum ClipboardSnippetsProperty {
    Materialize,
    ClipboardCount(usize),
    SnippetCount(usize),
    ShowSystem(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum SystemStatusProperty {
    Materialize,
    Interval(f32),
    Mode(super::widgets::RefreshMode),
    Throttle(f32),
    ManualOnly(bool),
    Cpu(bool),
    Memory(bool),
    Disk(bool),
    Network(bool),
    Volume(bool),
    Brightness(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum SystemControlsProperty {
    Interval(f32),
    Mode(super::widgets::RefreshMode),
    Throttle(f32),
    ManualOnly(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum SystemActionsProperty {
    Interval(f32),
    Mode(super::widgets::RefreshMode),
    Throttle(f32),
    ManualOnly(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum LayoutsProperty {
    Interval(f32),
    Mode(super::widgets::RefreshMode),
    Throttle(f32),
    Health(bool),
    Autosave(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum NowPlayingProperty {
    Play(bool),
    Pause(bool),
    Previous(bool),
    Next(bool),
    Reset,
}

#[derive(Clone, Debug)]
pub enum PluginHomeProperty {
    Plugin(Option<String>),
    Mode(super::widgets::PluginHomeMode),
    QuerySeed(Option<String>),
    Limit(usize),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum ClipboardRecentProperty {
    Materialize,
    Count(usize),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum TimersProperty {
    Materialize,
    Count(usize),
    ShowRecentCompletions(bool),
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum BrowserTabsProperty {
    Edit {
        limit: usize,
        interval: f32,
        mode: crate::dashboard::widgets::RefreshMode,
        throttle: f32,
        manual: bool,
    },
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub enum StopwatchProperty {
    Edit {
        interval: f32,
        mode: crate::dashboard::widgets::RefreshMode,
        throttle: f32,
        manual: bool,
    },
    Reset,
}

pub enum PinnedCommandsProperty {
    Replace { index: usize, expected: String, key: String },
    Remove { index: usize, expected: String },
    Add(String),
    Seed(String),
    Layout(PinnedLayout),
    Reset { first_choice: Option<String> },
}

#[derive(Clone)]
pub enum TodoProperty {
    Count(usize),
    ShowProgress(bool),
    Status(TodoStatusFilter),
    MinimumPriority(u8),
    Sort(TodoSort),
    Query(String),
    Reset,
}

#[derive(Clone)]
pub enum TodoFocusProperty {
    Status(TodoFocusStatusFilter),
    MinimumPriority(u8),
    FilterTags(String),
    Query(String),
    Reset,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    Conflict,
    Revoked,
    Invalid(String),
    Store(String),
    CommittedUnverified,
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str("Dashboard changed; reload before saving"),
            Self::Revoked => f.write_str("Dashboard editor is no longer current"),
            Self::Invalid(error) | Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified => f.write_str(
                "Dashboard was written but could not be verified; reload before retrying",
            ),
        }
    }
}
impl std::error::Error for SaveError {}

impl DashboardDraft {
    /// Load the exact source without stock sanitization or any write.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let _permit = crate::common::repair_watch::require_path_read(path)?;
        let _guard = dashboard_config_transaction_guard();
        let preimage = read(path)?;
        let raw = match &preimage {
            None => serde_json::to_vec(&DashboardConfig::default())?,
            Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => {
                serde_json::to_vec(&DashboardConfig::default())?
            }
            Some(bytes) => bytes.clone(),
        };
        let config: DashboardConfig = serde_json::from_slice(&raw)?;
        let root = RawRecord::parse(RawValue::from_string(String::from_utf8(raw)?)?)?;
        let grid_raw = RawRecord::parse(match root.get("grid", 1) {
            Some(value) => value.to_owned(),
            None => RawValue::from_string("{}".into())?,
        })?;
        let raw_slots: Vec<Box<RawValue>> = match root.get("slots", 2) {
            Some(value) => serde_json::from_str(value.get())?,
            None => Vec::new(),
        };
        anyhow::ensure!(
            raw_slots.len() == config.slots.len(),
            "Dashboard slot shape changed"
        );
        let mut slots = Vec::with_capacity(raw_slots.len());
        for (index, (raw, slot)) in raw_slots.into_iter().zip(config.slots).enumerate() {
            slots.push(DraftSlot {
                token: SlotToken(index as u64 + 1),
                slot,
                raw: RawRecord::parse(raw)?,
                placement_changed: false,
                compact_clip_grid: None,
            });
        }
        Ok(Self {
            path: path.to_owned(),
            preimage,
            root,
            baseline_grid: config.grid.clone(),
            grid: config.grid,
            grid_raw,
            grid_changed: false,
            slots_changed: false,
            next_token: slots.len() as u64 + 1,
            slots,
            committed_unverified: false,
        })
    }

    pub fn grid(&self) -> &GridConfig {
        &self.grid
    }
    pub fn slots(&self) -> &[DraftSlot] {
        &self.slots
    }

    pub fn command_history_config(
        &self,
        token: SlotToken,
    ) -> anyhow::Result<CommandHistoryConfig> {
        let slot = self
            .slots
            .iter()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        command_history_settings(slot).map(|(config, _)| config)
    }

    pub fn clipboard_recent_config(
        &self,
        token: SlotToken,
    ) -> anyhow::Result<ClipboardRecentConfig> {
        let slot = self
            .slots
            .iter()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        clipboard_recent_settings(slot).map(|(config, _)| config)
    }

    pub fn durable_baseline(&self) -> DashboardBaselineReceipt {
        DashboardBaselineReceipt { path: self.path.clone(), preimage: self.preimage.clone() }
    }
    pub fn set_grid(&mut self, grid: GridConfig) {
        self.grid_changed |= self.grid != grid;
        self.grid = grid;
    }

    /// Clamp every slot for the accepted grid edit before publishing any part
    /// of it. Overlaps remain editable and are checked by Save.
    pub fn resize_grid(&mut self, expected: &GridConfig, proposed: GridConfig) -> anyhow::Result<bool> {
        anyhow::ensure!(&self.grid == expected, "Dashboard grid changed");
        if proposed == *expected {
            return Ok(false);
        }
        let in_range = |dimension| (1..=GRID_DIMENSION_MAX).contains(&dimension);
        anyhow::ensure!(
            (proposed.rows == expected.rows || in_range(proposed.rows))
                && (proposed.cols == expected.cols || in_range(proposed.cols)),
            "Dashboard grid dimensions must be between 1 and {GRID_DIMENSION_MAX}"
        );
        let placements = self.slots.iter().map(|item| clamp_placement(&proposed, Placement::from(&item.slot)));
        let updates = self.stage_placements(placements)?;
        self.set_grid(proposed);
        self.publish_placements(updates);
        Ok(true)
    }

    pub fn set_query_list_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: QueryListProperty,
    ) -> anyhow::Result<QueryListEdit> {
        use super::widgets::{QueryListConfig, RefreshMode};
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "query_list", "Query List slot changed");
        let mut parse_error = None;
        let (mut config, mut raw) = if matches!(property, QueryListProperty::Reset) || slot.slot.settings.is_null() {
            (QueryListConfig::default(), RawObject::new())
        } else {
            // Match edit_typed_settings: replace a malformed scalar or array with
            // the typed defaults, but never flatten an ambiguous object.
            let raw = if slot.slot.settings.is_object() {
                let value = slot.raw.get("settings", 6).ok_or_else(|| anyhow::anyhow!("Query List settings changed"))?;
                unique_object(value.get().as_bytes())?
            } else {
                anyhow::ensure!(matches!(property, QueryListProperty::Materialize), "Invalid Query List settings");
                parse_error = Some("Failed to parse settings: expected a Query List object.".to_owned());
                RawObject::new()
            };
            let config = if parse_error.is_some() {
                QueryListConfig::default()
            } else {
                match serde_json::from_value::<QueryListConfig>(slot.slot.settings.clone()) {
                    Ok(config) => config,
                    Err(error) if matches!(property, QueryListProperty::Materialize) => {
                        parse_error = Some(format!("Failed to parse settings: {error}"));
                        QueryListConfig::default()
                    }
                    Err(error) => return Err(error.into()),
                }
            };
            (config, raw)
        };
        if let QueryListProperty::Edit(mut edit) = property {
            anyhow::ensure!((1..=25).contains(&edit.count) && (1000..=300000).contains(&edit.refresh_ms),
                "Query List count or interval is out of range.");
            if config.refresh_mode == RefreshMode::Throttled {
                anyhow::ensure!((1.0..=300.0).contains(&edit.refresh_throttle_secs),
                    "Minimum interval must be 1 to 300 seconds.");
            } else {
                edit.refresh_throttle_secs = config.refresh_throttle_secs;
            }
            edit.manual_refresh_only = config.manual_refresh_only;
            config = edit;
        }
        if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
            config.refresh_mode = RefreshMode::Manual;
        }
        config.manual_refresh_only = config.refresh_mode == RefreshMode::Manual;
        config.count = config.count.clamp(1, 25);
        config.refresh_ms = config.refresh_ms.clamp(1000, 300000);
        if config.refresh_mode == RefreshMode::Throttled {
            config.refresh_throttle_secs = config.refresh_throttle_secs.clamp(1., 300.);
        }
        anyhow::ensure!(config.refresh_throttle_secs.is_finite(), "Minimum interval must be finite");
        let typed = to_raw_value(&config)?;
        raw.extend(unique_object(typed.get().as_bytes())?);
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        let changed = slot.slot.settings != settings;
        if changed {
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(QueryListEdit { changed, config, parse_error })
    }

    pub fn set_pinned_results_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: PinnedResultsProperty,
    ) -> anyhow::Result<PinnedResultsEdit> {
        use super::widgets::{PinnedQueryResultsConfig, RefreshMode};
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "pinned_query_results", "Pinned query slot changed");
        let mut parse_error = None;
        let (mut config, mut raw) = if matches!(property, PinnedResultsProperty::Reset) || slot.slot.settings.is_null() {
            (PinnedQueryResultsConfig::default(), RawObject::new())
        } else {
            let value = slot.raw.get("settings", 6).ok_or_else(|| anyhow::anyhow!("Pinned query settings changed"))?;
            let raw = unique_object(value.get().as_bytes())?;
            let config = match serde_json::from_value::<PinnedQueryResultsConfig>(slot.slot.settings.clone()) {
                Ok(config) => config,
                Err(error) if matches!(property, PinnedResultsProperty::Materialize { .. }) => {
                    parse_error = Some(format!("Failed to parse settings: {error}"));
                    PinnedQueryResultsConfig::default()
                }
                Err(error) => return Err(error.into()),
            };
            (config, raw)
        };
        match property {
            PinnedResultsProperty::Materialize { fallback: Some(engine) } => config.engine = engine,
            PinnedResultsProperty::Edit(mut edit) => {
                anyhow::ensure!((1..=30).contains(&edit.limit)
                    && (1.0..=300.0).contains(&edit.refresh_interval_secs),
                    "Pinned result limit or refresh interval is out of range.");
                if config.refresh_mode == RefreshMode::Throttled {
                    anyhow::ensure!((1.0..=300.0).contains(&edit.refresh_throttle_secs),
                        "Minimum interval must be 1 to 300 seconds.");
                } else {
                    edit.refresh_throttle_secs = config.refresh_throttle_secs;
                }
                edit.manual_refresh_only = config.manual_refresh_only;
                config = edit;
            }
            _ => {}
        }
        if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
            config.refresh_mode = RefreshMode::Manual;
        }
        config.manual_refresh_only = config.refresh_mode == RefreshMode::Manual;
        config.limit = config.limit.clamp(1, 30);
        config.refresh_interval_secs = config.refresh_interval_secs.clamp(1., 300.);
        if config.refresh_mode == RefreshMode::Throttled {
            config.refresh_throttle_secs = config.refresh_throttle_secs.clamp(1., 300.);
        }
        anyhow::ensure!(config.refresh_interval_secs.is_finite() && config.refresh_throttle_secs.is_finite(),
            "Pinned result refresh values must be finite");
        raw.insert("engine".into(), to_raw_value(&config.engine)?);
        raw.insert("query".into(), to_raw_value(&config.query)?);
        raw.insert("limit".into(), to_raw_value(&config.limit)?);
        raw.insert("refresh_interval_secs".into(), to_raw_value(&config.refresh_interval_secs)?);
        raw.insert("refresh_mode".into(), to_raw_value(&config.refresh_mode)?);
        raw.insert("refresh_throttle_secs".into(), to_raw_value(&config.refresh_throttle_secs)?);
        raw.insert("manual_refresh_only".into(), to_raw_value(&config.manual_refresh_only)?);
        raw.insert("click_behavior".into(), to_raw_value(&config.click_behavior)?);
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        let changed = slot.slot.settings != settings;
        if changed {
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(PinnedResultsEdit { changed, config, parse_error })
    }

    pub fn set_tempfiles_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: TempfilesProperty,
    ) -> anyhow::Result<TempfilesEdit> {
        use super::widgets::{RefreshMode, TempfilesConfig};
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "tempfiles", "Tempfiles slot changed");
        let mut parse_error = None;
        let (mut config, mut raw) = if matches!(property, TempfilesProperty::Reset) || slot.slot.settings.is_null() {
            (TempfilesConfig::default(), RawObject::new())
        } else {
            let value = slot.raw.get("settings", 6).ok_or_else(|| anyhow::anyhow!("Tempfiles settings changed"))?;
            let raw = unique_object(value.get().as_bytes())?;
            let config = match serde_json::from_value::<TempfilesConfig>(slot.slot.settings.clone()) {
                Ok(config) => config,
                Err(error) if matches!(property, TempfilesProperty::Materialize) => {
                    parse_error = Some(format!("Failed to parse settings: {error}"));
                    TempfilesConfig::default()
                }
                Err(error) => return Err(error.into()),
            };
            (config, raw)
        };
        if let TempfilesProperty::Edit { limit, interval, mode, throttle } = property {
            anyhow::ensure!((1..=50).contains(&limit), "Show between 1 and 50 temporary files.");
            anyhow::ensure!((1.0..=300.0).contains(&interval), "Refresh every 1 to 300 seconds.");
            anyhow::ensure!(throttle.is_some() == (config.refresh_mode == RefreshMode::Throttled),
                "Tempfiles refresh mode changed");
            if let Some(seconds) = throttle {
                anyhow::ensure!((1.0..=300.0).contains(&seconds), "Minimum interval must be 1 to 300 seconds.");
                config.refresh_throttle_secs = seconds;
            }
            config.limit = limit;
            config.refresh_interval_secs = interval;
            config.refresh_mode = mode;
        }
        // Stock refresh_settings_ui applies the legacy flag after the mode choice.
        // Manual -> Auto therefore stays Manual until a different mode clears it.
        if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
            config.refresh_mode = RefreshMode::Manual;
        }
        config.manual_refresh_only = config.refresh_mode == RefreshMode::Manual;
        config.limit = config.limit.clamp(1, 50);
        config.refresh_interval_secs = config.refresh_interval_secs.clamp(1.0, 300.0);
        if config.refresh_mode == RefreshMode::Throttled {
            config.refresh_throttle_secs = config.refresh_throttle_secs.clamp(1.0, 300.0);
        }
        anyhow::ensure!(config.refresh_interval_secs.is_finite() && config.refresh_throttle_secs.is_finite(),
            "Tempfiles refresh values must be finite");
        raw.insert("limit".into(), to_raw_value(&config.limit)?);
        raw.insert("refresh_interval_secs".into(), to_raw_value(&config.refresh_interval_secs)?);
        raw.insert("refresh_mode".into(), to_raw_value(&config.refresh_mode)?);
        raw.insert("refresh_throttle_secs".into(), to_raw_value(&config.refresh_throttle_secs)?);
        raw.insert("manual_refresh_only".into(), to_raw_value(&config.manual_refresh_only)?);
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        let changed = slot.slot.settings != settings;
        if changed {
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(TempfilesEdit { changed, config, parse_error })
    }

    pub fn set_weather_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        default_location: Option<&str>,
        property: WeatherProperty,
    ) -> anyhow::Result<WeatherEdit> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "weather_site", "Weather slot changed");
        let mut parse_error = None;
        let (mut config, mut raw) = if matches!(property, WeatherProperty::Reset) || slot.slot.settings.is_null() {
            (WeatherSiteConfig::default(), RawObject::new())
        } else {
            // Keep raw opaque members intact. Non-object data requires explicit Reset.
            let value = slot.raw.get("settings", 6).ok_or_else(|| anyhow::anyhow!("Weather settings changed"))?;
            let raw = unique_object(value.get().as_bytes())?;
            let config = match serde_json::from_value(slot.slot.settings.clone()) {
                Ok(config) => config,
                Err(error) if matches!(property, WeatherProperty::Materialize) => {
                    parse_error = Some(format!("Failed to parse settings: {error}"));
                    WeatherSiteConfig::default()
                }
                Err(error) => return Err(error.into()),
            };
            (config, raw)
        };
        match property {
            WeatherProperty::Materialize | WeatherProperty::Reset => {}
            WeatherProperty::Edit { location, url } => {
                if let Some(location) = location {
                    config.location = WeatherSiteConfig::edited_text(location);
                }
                if let Some(url) = url {
                    config.url = WeatherSiteConfig::edited_text(url);
                }
            }
            WeatherProperty::UseDefault => {
                let location = default_location.ok_or_else(|| anyhow::anyhow!("Dashboard default location unavailable"))?;
                config.location = Some(location.to_owned());
            }
        }
        // Stock fills missing fields on the next settings pass, before any further edit.
        config.materialize(default_location);
        raw.insert("location".into(), to_raw_value(&config.location)?);
        raw.insert("url".into(), to_raw_value(&config.url)?);
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        let changed = slot.slot.settings != settings;
        if changed {
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(WeatherEdit { changed, config, parse_error })
    }

    pub fn set_calendar_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: CalendarProperty,
    ) -> anyhow::Result<CalendarEdit> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "calendar", "Calendar slot changed");

        let mut parse_error = None;
        let reset = matches!(&property, CalendarProperty::Reset);
        let (mut config, mut raw) = if reset || slot.slot.settings.is_null() {
            (CalendarSettings::default(), RawObject::new())
        } else if slot.slot.settings.is_object() {
            let value = slot
                .raw
                .get("settings", 6)
                .ok_or_else(|| anyhow::anyhow!("Calendar settings changed"))?;
            let raw = unique_object(value.get().as_bytes())?;
            let config = match serde_json::from_value::<CalendarSettings>(
                slot.slot.settings.clone(),
            ) {
                Ok(config) => config,
                Err(error) if matches!(&property, CalendarProperty::Materialize) => {
                    parse_error = Some(format!("Failed to parse settings: {error}"));
                    CalendarSettings::default()
                }
                Err(error) => return Err(error.into()),
            };
            (config, raw)
        } else {
            anyhow::ensure!(
                matches!(&property, CalendarProperty::Materialize),
                "Invalid Calendar settings; reset to defaults before editing"
            );
            parse_error = Some("Failed to parse settings: expected a Calendar object.".into());
            (CalendarSettings::default(), RawObject::new())
        };

        match property {
            CalendarProperty::Materialize | CalendarProperty::Reset => {}
            CalendarProperty::Edit(edit) => {
                anyhow::ensure!(
                    (1..=30).contains(&edit.range_days),
                    "Calendar range must be between 1 and 30 days."
                );
                anyhow::ensure!(
                    (1..=50).contains(&edit.max_items),
                    "Calendar item limit must be between 1 and 50."
                );
                config = edit;
            }
        }

        // Match the stock bounded drag controls when a saved value is outside its
        // range. Ordinary edits are validated above rather than silently clamped.
        config.range_days = config.range_days.clamp(1, 30);
        config.max_items = config.max_items.clamp(1, 50);
        raw.extend(unique_object(to_raw_value(&config)?.get().as_bytes())?);

        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        // Decoding into Value hides duplicate keys. A confirmed reset must
        // replace ambiguous raw settings even when the last values are defaults.
        let changed = slot.slot.settings != settings
            || (reset && slot.raw.get("settings", 6)
                .is_some_and(|raw| unique_object(raw.get().as_bytes()).is_err()));
        if changed {
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(CalendarEdit {
            changed,
            config,
            parse_error,
        })
    }

    pub fn set_notes_tags_property(
        &mut self, token: SlotToken, property: NotesTagsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "notes_tags", "Notes Tags slot changed");
        let updated = match property {
            NotesTagsProperty::Reset => to_raw_value(&NotesTagsConfig::default())?,
            property => {
                if !slot.slot.settings.is_null() {
                    serde_json::from_value::<NotesTagsConfig>(slot.slot.settings.clone())?;
                }
                let mut settings = match slot.raw.get("settings", 6) {
                    None => RawObject::new(),
                    Some(value) if value.get().trim() == "null" => RawObject::new(),
                    Some(value) => unique_object(value.get().as_bytes())?,
                };
                let (key, value) = match property {
                    NotesTagsProperty::Count(count) => {
                        anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 tags.");
                        ("count", to_raw_value(&count)?)
                    }
                    NotesTagsProperty::ShowCounts(show) => ("show_counts", to_raw_value(&show)?),
                    NotesTagsProperty::Reset => unreachable!(),
                };
                if settings.get(key).is_some_and(|current| current.get() == value.get()) {
                    return Ok(false);
                }
                settings.insert(key.into(), value);
                to_raw_value(&settings)?
            }
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_recent_notes_property(
        &mut self,
        token: SlotToken,
        property: RecentNotesProperty,
    ) -> anyhow::Result<bool> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(
            slot.slot.widget == "recent_notes",
            "Recent Notes slot changed"
        );
        let raw = slot.raw.get("settings", 6);
        if matches!(property, RecentNotesProperty::Reset) {
            let updated = to_raw_value(&RecentNotesConfig::default())?;
            let settings = serde_json::from_str(updated.get())?;
            if slot.slot.settings == settings {
                return Ok(false);
            }
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
            return Ok(true);
        }
        let mut settings = match raw {
            None => RawObject::new(),
            Some(value) if value.get() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        let changes = match property {
            RecentNotesProperty::Count(count) => {
                anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 notes.");
                vec![("count", to_raw_value(&count)?)]
            }
            RecentNotesProperty::FilterTag(tag) => {
                let tag = tag.trim();
                vec![(
                    "filter_tag",
                    to_raw_value(&(!tag.is_empty()).then_some(tag))?,
                )]
            }
            RecentNotesProperty::ShowSnippet(show) => vec![("show_snippet", to_raw_value(&show)?)],
            RecentNotesProperty::OpenMode(mode) => vec![("open_mode", to_raw_value(&mode)?)],
            RecentNotesProperty::Reset => unreachable!(),
        };
        let mut changed = false;
        for (key, value) in changes {
            if settings
                .get(key)
                .is_none_or(|current| current.get() != value.get())
            {
                settings.insert(key.into(), value);
                changed = true;
            }
        }
        if changed {
            let updated = to_raw_value(&settings)?;
            slot.slot.settings = serde_json::from_str(updated.get())?;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(changed)
    }

    pub fn set_command_history_property(
        &mut self,
        token: SlotToken,
        property: CommandHistoryProperty,
    ) -> anyhow::Result<bool> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(
            slot.slot.widget == "command_history",
            "Command History slot changed"
        );

        if matches!(property, CommandHistoryProperty::Reset) {
            let updated = to_raw_value(&CommandHistoryConfig::default())?;
            let settings = serde_json::from_str(updated.get())?;
            let has_duplicate_members = slot
                .raw
                .get("settings", 6)
                .is_some_and(|raw| {
                    raw.get().trim_start().starts_with('{')
                        && unique_object(raw.get().as_bytes()).is_err()
                });
            if slot.slot.settings == settings && !has_duplicate_members {
                return Ok(false);
            }
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
            return Ok(true);
        }

        let (_, mut settings) = command_history_settings(slot)?;
        let (key, value) = match property {
            CommandHistoryProperty::Count(count) => {
                anyhow::ensure!(
                    (1..=50).contains(&count),
                    "Show between 1 and 50 history items."
                );
                ("count", to_raw_value(&count)?)
            }
            CommandHistoryProperty::ShowPinnedOnly(show) => {
                ("show_pinned_only", to_raw_value(&show)?)
            }
            CommandHistoryProperty::ShowFilter(show) => ("show_filter", to_raw_value(&show)?),
            CommandHistoryProperty::Reset => unreachable!(),
        };
        if settings
            .get(key)
            .is_some_and(|current| current.get() == value.get())
        {
            return Ok(false);
        }
        settings.insert(key.into(), value);
        let updated = to_raw_value(&settings)?;
        slot.slot.settings = serde_json::from_str(updated.get())?;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_recent_commands_property(
        &mut self, token: SlotToken, property: RecentCommandsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "recent_commands", "Recent Commands slot changed");
        let updated = match property {
            RecentCommandsProperty::Reset => to_raw_value(&RecentCommandsConfig::default())?,
            RecentCommandsProperty::Count(count) => {
                anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 recent commands.");
                if !slot.slot.settings.is_null() {
                    serde_json::from_value::<RecentCommandsConfig>(slot.slot.settings.clone())?;
                }
                let mut settings = match slot.raw.get("settings", 6) {
                    None => RawObject::new(),
                    Some(value) if value.get().trim() == "null" => RawObject::new(),
                    Some(value) => unique_object(value.get().as_bytes())?,
                };
                let count = to_raw_value(&count)?;
                if settings.get("count").is_some_and(|current| current.get() == count.get()) {
                    return Ok(false);
                }
                settings.insert("count".into(), count);
                to_raw_value(&settings)?
            }
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_frequent_commands_property(
        &mut self, token: SlotToken, property: FrequentCommandsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "frequent_commands", "Frequent Commands slot changed");
        let updated = match property {
            FrequentCommandsProperty::Reset => to_raw_value(&FrequentCommandsConfig::default())?,
            FrequentCommandsProperty::Count(count) => {
                anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 frequent commands.");
                if !slot.slot.settings.is_null() {
                    serde_json::from_value::<FrequentCommandsConfig>(slot.slot.settings.clone())?;
                }
                let mut settings = match slot.raw.get("settings", 6) {
                    None => RawObject::new(),
                    Some(value) if value.get().trim() == "null" => RawObject::new(),
                    Some(value) => unique_object(value.get().as_bytes())?,
                };
                let count = to_raw_value(&count)?;
                if settings.get("count").is_some_and(|current| current.get() == count.get()) {
                    return Ok(false);
                }
                settings.insert("count".into(), count);
                to_raw_value(&settings)?
            }
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    /// Apply a checked Quick Tools edit to the exact selected draft slot.
    /// Row operations also carry the complete expected entry so duplicate query
    /// values remain independently addressable and stale reorder callbacks fail.
    pub fn set_quick_tools_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: QuickToolsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "quick_tools", "Quick Tools slot changed");

        if matches!(&property, QuickToolsProperty::Reset) {
            let updated = to_raw_value(&QuickToolsConfig::default())?;
            let settings = serde_json::from_str(updated.get())?;
            if slot.slot.settings == settings {
                return Ok(false);
            }
            slot.slot.settings = settings;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
            return Ok(true);
        }

        let raw_value = slot.raw.get("settings", 6);
        let mut settings = match raw_value {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        let config = if slot.slot.settings.is_null() {
            QuickToolsConfig::default()
        } else {
            serde_json::from_value::<QuickToolsConfig>(slot.slot.settings.clone())?
        };

        match property {
            QuickToolsProperty::Materialize => {
                if settings.get("queries").is_none() {
                    settings.insert("queries".into(), to_raw_value(&config.queries)?);
                }
                if settings.get("preferred_columns").is_none() {
                    settings.insert("preferred_columns".into(), to_raw_value(&config.preferred_columns)?);
                }
                if settings.get("visible_rows").is_none() {
                    settings.insert("visible_rows".into(), to_raw_value(&config.visible_rows)?);
                }
            }
            QuickToolsProperty::PreferredColumns(columns) => {
                anyhow::ensure!((1..=8).contains(&columns), "Preferred columns must be between 1 and 8.");
                if config.preferred_columns == columns {
                    return Ok(false);
                }
                settings.insert("preferred_columns".into(), to_raw_value(&columns)?);
            }
            QuickToolsProperty::VisibleRows(rows) => {
                anyhow::ensure!((1..=12).contains(&rows), "Visible rows must be between 1 and 12.");
                if config.visible_rows == rows {
                    return Ok(false);
                }
                settings.insert("visible_rows".into(), to_raw_value(&rows)?);
            }
            QuickToolsProperty::ReplaceQuery { index, expected, query } => {
                let entry = config.queries.get(index)
                    .filter(|entry| **entry == expected)
                    .ok_or_else(|| anyhow::anyhow!("Quick Tools row changed"))?;
                if entry.query == query {
                    return Ok(false);
                }
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                let raw = queries.get(index).ok_or_else(|| anyhow::anyhow!("Quick Tools row changed"))?;
                let updated = if raw.get().trim_start().starts_with('"') {
                    to_raw_value(&query)?
                } else {
                    let mut row = unique_object(raw.get().as_bytes())?;
                    row.insert("query".into(), to_raw_value(&query)?);
                    to_raw_value(&row)?
                };
                queries[index] = updated;
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::SetAutoSubmit { index, expected, auto_submit } => {
                let entry = config.queries.get(index)
                    .filter(|entry| **entry == expected)
                    .ok_or_else(|| anyhow::anyhow!("Quick Tools row changed"))?;
                if entry.auto_submit == auto_submit {
                    return Ok(false);
                }
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                let raw = queries.get(index).ok_or_else(|| anyhow::anyhow!("Quick Tools row changed"))?;
                let updated = if raw.get().trim_start().starts_with('"') {
                    to_raw_value(&QuickToolEntry { query: entry.query.clone(), auto_submit })?
                } else {
                    let mut row = unique_object(raw.get().as_bytes())?;
                    row.insert("auto_submit".into(), to_raw_value(&auto_submit)?);
                    to_raw_value(&row)?
                };
                queries[index] = updated;
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::MoveUp { index, expected } => {
                anyhow::ensure!(index > 0 && config.queries.get(index) == Some(&expected), "Quick Tools row changed");
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                queries.swap(index, index - 1);
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::MoveDown { index, expected } => {
                anyhow::ensure!(index + 1 < config.queries.len() && config.queries.get(index) == Some(&expected), "Quick Tools row changed");
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                queries.swap(index, index + 1);
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::Remove { index, expected } => {
                anyhow::ensure!(config.queries.get(index) == Some(&expected), "Quick Tools row changed");
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                queries.remove(index);
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::Add => {
                let mut queries = quick_tools_raw_queries(&settings, &config)?;
                anyhow::ensure!(queries.len() == config.queries.len(), "Quick Tools rows changed");
                queries.push(to_raw_value(&QuickToolEntry { query: String::new(), auto_submit: false })?);
                settings.insert("queries".into(), to_raw_value(&queries)?);
            }
            QuickToolsProperty::Reset => unreachable!(),
        }

        let updated = to_raw_value(&settings)?;
        let parsed = serde_json::from_str(updated.get())?;
        if slot.slot.settings == parsed {
            return Ok(false);
        }
        slot.slot.settings = parsed;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_scratchpad_property(&mut self, token: SlotToken, expected: &SlotConfig, property: ScratchpadProperty) -> anyhow::Result<bool> {
        use super::widgets::ScratchpadConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "scratchpad", "Scratchpad slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(_) if matches!(property, ScratchpadProperty::Reset) && !slot.slot.settings.is_object() => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => match unique_object(value.get().as_bytes()) {
                Ok(raw) => raw,
                Err(_) if matches!(property, ScratchpadProperty::Reset) => RawObject::new(),
                Err(error) => return Err(error),
            },
        };
        if !matches!(property, ScratchpadProperty::Reset) && !slot.slot.settings.is_null() {
            let _: ScratchpadConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        let change = match property {
            ScratchpadProperty::Interval(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh interval must be 1 to 300 seconds.");
                Some(("refresh_interval_secs", to_raw_value(&value)?))
            }
            ScratchpadProperty::Mode(value) => {
                raw.insert("manual_refresh_only".into(), to_raw_value(&(value == super::widgets::RefreshMode::Manual))?);
                Some(("refresh_mode", to_raw_value(&value)?))
            }
            ScratchpadProperty::Throttle(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh throttle must be 1 to 300 seconds.");
                Some(("refresh_throttle_secs", to_raw_value(&value)?))
            }
            ScratchpadProperty::ManualOnly(value) => Some(("manual_refresh_only", to_raw_value(&value)?)),
            ScratchpadProperty::Debounce(value) => {
                anyhow::ensure!((0.1..=5.0).contains(&value), "Save debounce must be 0.1 to 5 seconds.");
                Some(("debounce_secs", to_raw_value(&value)?))
            }
            ScratchpadProperty::Path(value) => Some(("storage_path", to_raw_value(&(!value.trim().is_empty()).then_some(value))?)),
            ScratchpadProperty::Reset => {
                for key in ["refresh_interval_secs", "refresh_mode", "refresh_throttle_secs", "manual_refresh_only", "debounce_secs", "storage_path"] { raw.remove(key); }
                None
            }
        };
        if let Some((key, value)) = change { raw.insert(key.into(), value); }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_plugin_home_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: PluginHomeProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "plugin_home", "Plugin Home slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => match unique_object(value.get().as_bytes()) {
                Ok(raw) => raw,
                Err(_) if matches!(property, PluginHomeProperty::Reset) => RawObject::new(),
                Err(error) => return Err(error),
            },
        };
        if !matches!(property, PluginHomeProperty::Reset) && !slot.slot.settings.is_null() {
            let _: super::widgets::PluginHomeConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        let change = match property {
            PluginHomeProperty::Plugin(value) => Some(("plugin", to_raw_value(&value)?)),
            PluginHomeProperty::Mode(value) => Some(("mode", to_raw_value(&value)?)),
            PluginHomeProperty::QuerySeed(value) => Some(("query_seed", to_raw_value(&value)?)),
            PluginHomeProperty::Limit(value) => {
                anyhow::ensure!((1..=25).contains(&value), "Plugin result limit must be between 1 and 25");
                Some(("limit", to_raw_value(&value)?))
            }
            PluginHomeProperty::Reset => {
                for key in ["plugin", "mode", "query_seed", "limit"] { raw.remove(key); }
                None
            }
        };
        if let Some((key, value)) = change { raw.insert(key.into(), value); }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_now_playing_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: NowPlayingProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "now_playing", "Now Playing slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if !matches!(property, NowPlayingProperty::Reset) && !slot.slot.settings.is_null() {
            let _: super::widgets::NowPlayingConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        let change = match property {
            NowPlayingProperty::Play(value) => Some(("show_play", value)),
            NowPlayingProperty::Pause(value) => Some(("show_pause", value)),
            NowPlayingProperty::Previous(value) => Some(("show_prev", value)),
            NowPlayingProperty::Next(value) => Some(("show_next", value)),
            NowPlayingProperty::Reset => {
                for key in ["show_play", "show_pause", "show_prev", "show_next"] { raw.remove(key); }
                None
            }
        };
        if let Some((key, value)) = change { raw.insert(key.into(), to_raw_value(&value)?); }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_system_controls_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: SystemControlsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "system_controls", "System Controls slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if !matches!(property, SystemControlsProperty::Reset) && !slot.slot.settings.is_null() {
            let _: super::widgets::SystemControlsConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        match property {
            SystemControlsProperty::Interval(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh every 1 to 300 seconds.");
                raw.insert("refresh_interval_secs".into(), to_raw_value(&value)?);
            }
            SystemControlsProperty::Mode(value) => {
                raw.insert("refresh_mode".into(), to_raw_value(&value)?);
                raw.insert("manual_refresh_only".into(), to_raw_value(&(value == super::widgets::RefreshMode::Manual))?);
            }
            SystemControlsProperty::Throttle(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Minimum interval must be 1 to 300 seconds.");
                raw.insert("refresh_throttle_secs".into(), to_raw_value(&value)?);
            }
            SystemControlsProperty::ManualOnly(value) => {
                raw.insert("manual_refresh_only".into(), to_raw_value(&value)?);
            }
            SystemControlsProperty::Reset => {
                for key in ["refresh_interval_secs", "refresh_mode", "refresh_throttle_secs", "manual_refresh_only"] {
                    raw.remove(key);
                }
            }
        }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_layouts_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: LayoutsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "layouts", "Layouts slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if !matches!(property, LayoutsProperty::Reset) && !slot.slot.settings.is_null() {
            let _: super::widgets::LayoutsConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        match property {
            LayoutsProperty::Interval(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh every 1 to 300 seconds.");
                raw.insert("refresh_interval_secs".into(), to_raw_value(&value)?);
            }
            LayoutsProperty::Mode(value) => { raw.insert("refresh_mode".into(), to_raw_value(&value)?); }
            LayoutsProperty::Throttle(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Minimum interval must be 1 to 300 seconds.");
                raw.insert("refresh_throttle_secs".into(), to_raw_value(&value)?);
            }
            LayoutsProperty::Health(value) => { raw.insert("show_health_indicator".into(), to_raw_value(&value)?); }
            LayoutsProperty::Autosave(value) => { raw.insert("autosave_on_change".into(), to_raw_value(&value)?); }
            LayoutsProperty::Reset => {
                for key in ["refresh_interval_secs", "refresh_mode", "refresh_throttle_secs", "show_health_indicator", "autosave_on_change"] {
                    raw.remove(key);
                }
            }
        }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_system_actions_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: SystemActionsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "system", "System Actions slot changed");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if !matches!(property, SystemActionsProperty::Reset) && !slot.slot.settings.is_null() {
            let _: super::widgets::SystemConfig = serde_json::from_value(slot.slot.settings.clone())?;
        }
        match property {
            SystemActionsProperty::Interval(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh every 1 to 300 seconds.");
                raw.insert("refresh_interval_secs".into(), to_raw_value(&value)?);
            }
            SystemActionsProperty::Mode(value) => {
                raw.insert("refresh_mode".into(), to_raw_value(&value)?);
                raw.insert("manual_refresh_only".into(), to_raw_value(&(value == super::widgets::RefreshMode::Manual))?);
            }
            SystemActionsProperty::Throttle(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Minimum interval must be 1 to 300 seconds.");
                raw.insert("refresh_throttle_secs".into(), to_raw_value(&value)?);
            }
            SystemActionsProperty::ManualOnly(value) => {
                raw.insert("manual_refresh_only".into(), to_raw_value(&value)?);
            }
            SystemActionsProperty::Reset => {
                for key in ["refresh_interval_secs", "refresh_mode", "refresh_throttle_secs", "manual_refresh_only"] {
                    raw.remove(key);
                }
            }
        }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_system_status_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: SystemStatusProperty,
    ) -> anyhow::Result<bool> {
        use super::widgets::SystemStatusConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(matches!(slot.slot.widget.as_str(), "system_status" | "volume"), "System refresh slot changed");
        let volume = slot.slot.widget == "volume";
        anyhow::ensure!(!volume || matches!(property, SystemStatusProperty::Materialize | SystemStatusProperty::Interval(_) | SystemStatusProperty::Mode(_) | SystemStatusProperty::Throttle(_) | SystemStatusProperty::ManualOnly(_) | SystemStatusProperty::Reset), "Unsupported Volume property");
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if !matches!(property, SystemStatusProperty::Reset) {
            if !slot.slot.settings.is_null() {
                if volume {
                    let _: super::widgets::VolumeConfig = serde_json::from_value(slot.slot.settings.clone())?;
                } else {
                    let _: SystemStatusConfig = serde_json::from_value(slot.slot.settings.clone())?;
                }
            }
        }
        let change = match property {
            SystemStatusProperty::Materialize => None,
            SystemStatusProperty::Interval(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Refresh every 1 to 300 seconds.");
                Some(("refresh_interval_secs", to_raw_value(&value)?))
            }
            SystemStatusProperty::Mode(value) => {
                raw.insert("manual_refresh_only".into(), to_raw_value(&(value == super::widgets::RefreshMode::Manual))?);
                Some(("refresh_mode", to_raw_value(&value)?))
            }
            SystemStatusProperty::Throttle(value) => {
                anyhow::ensure!((1.0..=300.0).contains(&value), "Minimum interval must be 1 to 300 seconds.");
                Some(("refresh_throttle_secs", to_raw_value(&value)?))
            }
            SystemStatusProperty::ManualOnly(value) => Some(("manual_refresh_only", to_raw_value(&value)?)),
            SystemStatusProperty::Cpu(value) => Some(("show_cpu", to_raw_value(&value)?)),
            SystemStatusProperty::Memory(value) => Some(("show_memory", to_raw_value(&value)?)),
            SystemStatusProperty::Disk(value) => Some(("show_disk", to_raw_value(&value)?)),
            SystemStatusProperty::Network(value) => Some(("show_network", to_raw_value(&value)?)),
            SystemStatusProperty::Volume(value) => Some(("show_volume", to_raw_value(&value)?)),
            SystemStatusProperty::Brightness(value) => Some(("show_brightness", to_raw_value(&value)?)),
            SystemStatusProperty::Reset => {
                for key in ["refresh_interval_secs", "refresh_mode", "refresh_throttle_secs",
                    "manual_refresh_only", "show_cpu", "show_memory", "show_disk", "show_network",
                    "show_volume", "show_brightness"] {
                    if !volume || !key.starts_with("show_") { raw.remove(key); }
                }
                None
            }
        };
        if let Some((key, value)) = change { raw.insert(key.into(), value); }
        let updated = to_raw_value(&raw)?;
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_clipboard_snippets_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: ClipboardSnippetsProperty,
    ) -> anyhow::Result<bool> {
        use crate::dashboard::widgets::ClipboardSnippetsConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "clipboard_snippets", "Clipboard and Snippets slot changed");
        let updated = if matches!(property, ClipboardSnippetsProperty::Reset) {
            to_raw_value(&ClipboardSnippetsConfig::default())?
        } else {
            let (mut config, mut raw) = match slot.raw.get("settings", 6) {
                None => (ClipboardSnippetsConfig::default(), RawObject::new()),
                Some(value) if value.get().trim() == "null" => (ClipboardSnippetsConfig::default(), RawObject::new()),
                Some(value) => (serde_json::from_value(slot.slot.settings.clone())?, unique_object(value.get().as_bytes())?),
            };
            match property {
                ClipboardSnippetsProperty::Materialize => {}
                ClipboardSnippetsProperty::ClipboardCount(count) => {
                    anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 clipboard items.");
                    config.clipboard_count = count;
                }
                ClipboardSnippetsProperty::SnippetCount(count) => {
                    anyhow::ensure!(count <= 50, "Show between 0 and 50 snippets.");
                    config.snippet_count = count;
                }
                ClipboardSnippetsProperty::ShowSystem(show) => config.show_system = show,
                ClipboardSnippetsProperty::Reset => unreachable!(),
            }
            raw.insert("clipboard_count".into(), to_raw_value(&config.clipboard_count)?);
            raw.insert("snippet_count".into(), to_raw_value(&config.snippet_count)?);
            raw.insert("show_system".into(), to_raw_value(&config.show_system)?);
            to_raw_value(&raw)?
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_clipboard_recent_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: ClipboardRecentProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "clipboard_recent", "Recent Clipboard Items slot changed");

        let reset = matches!(property, ClipboardRecentProperty::Reset);
        let updated = if reset {
            to_raw_value(&ClipboardRecentConfig::default())?
        } else {
            let (mut config, mut raw) = clipboard_recent_settings(slot)?;
            match property {
                ClipboardRecentProperty::Materialize => {
                    config.count = config.count.clamp(1, 50);
                }
                ClipboardRecentProperty::Count(count) => {
                    anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 clipboard items.");
                    config.count = count;
                }
                ClipboardRecentProperty::Reset => unreachable!(),
            }
            raw.insert("count".into(), to_raw_value(&config.count)?);
            to_raw_value(&raw)?
        };
        let settings = serde_json::from_str(updated.get())?;
        let duplicate_settings = reset
            && slot.raw.get("settings", 6)
                .is_some_and(|value| unique_object(value.get().as_bytes()).is_err());
        if slot.slot.settings == settings && !duplicate_settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_browser_tabs_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: BrowserTabsProperty,
    ) -> anyhow::Result<bool> {
        use crate::dashboard::widgets::BrowserTabsConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "browser_tabs", "BrowserTabs slot changed");
        let updated = match property {
            BrowserTabsProperty::Reset => to_raw_value(&BrowserTabsConfig::default())?,
            BrowserTabsProperty::Edit { limit, interval, mode, throttle, manual } => {
                anyhow::ensure!(interval.is_finite() && throttle.is_finite()
                    && (1.0..=300.0).contains(&interval) && (1.0..=300.0).contains(&throttle),
                    "Refresh intervals must be between 1 and 300 seconds.");
                let mut raw = match slot.raw.get("settings", 6) {
                    None => RawObject::new(),
                    Some(value) if value.get().trim() == "null" => RawObject::new(),
                    Some(value) => unique_object(value.get().as_bytes())?,
                };
                anyhow::ensure!((1..=50).contains(&limit), "Show between 1 and 50 tabs.");
                raw.insert("limit".into(), to_raw_value(&limit)?);
                raw.insert("refresh_interval_secs".into(), to_raw_value(&interval)?);
                raw.insert("refresh_mode".into(), to_raw_value(&mode)?);
                raw.insert("refresh_throttle_secs".into(), to_raw_value(&throttle)?);
                raw.insert("manual_refresh_only".into(), to_raw_value(&manual)?);
                to_raw_value(&raw)?
            }
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_stopwatch_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: StopwatchProperty,
    ) -> anyhow::Result<bool> {
        use crate::dashboard::widgets::StopwatchConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "stopwatch", "Stopwatch slot changed");
        let updated = match property {
            StopwatchProperty::Reset => to_raw_value(&StopwatchConfig::default())?,
            StopwatchProperty::Edit { interval, mode, throttle, manual } => {
                anyhow::ensure!(interval.is_finite() && throttle.is_finite()
                    && (1.0..=300.0).contains(&interval) && (1.0..=300.0).contains(&throttle),
                    "Refresh intervals must be between 1 and 300 seconds.");
                let mut raw = match slot.raw.get("settings", 6) {
                    None => RawObject::new(),
                    Some(value) if value.get().trim() == "null" => RawObject::new(),
                    Some(value) => unique_object(value.get().as_bytes())?,
                };
                raw.insert("refresh_interval_secs".into(), to_raw_value(&interval)?);
                raw.insert("refresh_mode".into(), to_raw_value(&mode)?);
                raw.insert("refresh_throttle_secs".into(), to_raw_value(&throttle)?);
                raw.insert("manual_refresh_only".into(), to_raw_value(&manual)?);
                to_raw_value(&raw)?
            }
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_timers_property(
        &mut self, token: SlotToken, expected: &SlotConfig, property: TimersProperty,
    ) -> anyhow::Result<bool> {
        use crate::dashboard::widgets::ActiveTimersConfig;
        let slot = self.slots.iter_mut().find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "timers", "Timers slot changed");
        let updated = if matches!(property, TimersProperty::Reset) {
            to_raw_value(&ActiveTimersConfig::default())?
        } else {
            let (mut config, mut raw) = match slot.raw.get("settings", 6) {
                None => (ActiveTimersConfig::default(), RawObject::new()),
                Some(value) if value.get().trim() == "null" => (ActiveTimersConfig::default(), RawObject::new()),
                Some(value) => (serde_json::from_value(slot.slot.settings.clone())?, unique_object(value.get().as_bytes())?),
            };
            match property {
                TimersProperty::Materialize => {}
                TimersProperty::Count(count) => {
                    anyhow::ensure!((1..=20).contains(&count), "Show between 1 and 20 timers.");
                    config.count = count;
                }
                TimersProperty::ShowRecentCompletions(show) => config.show_completed_recently = show,
                TimersProperty::Reset => unreachable!(),
            }
            raw.insert("count".into(), to_raw_value(&config.count)?);
            raw.insert("show_completed_recently".into(), to_raw_value(&config.show_completed_recently)?);
            to_raw_value(&raw)?
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_pinned_commands_property(
        &mut self, token: SlotToken, property: PinnedCommandsProperty,
    ) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "pinned_commands", "Pinned Commands slot changed");
        let updated = if let PinnedCommandsProperty::Reset { first_choice } = property {
            let defaults = PinnedCommandsConfig {
                action_ids: first_choice.into_iter().collect(),
                ..PinnedCommandsConfig::default()
            };
            to_raw_value(&defaults)?
        } else {
            let raw = slot.raw.get("settings", 6);
            let mut settings = match raw {
                None => RawObject::new(),
                Some(value) if value.get().trim() == "null" => RawObject::new(),
                Some(value) => unique_object(value.get().as_bytes())?,
            };
            let mut config = if slot.slot.settings.is_null() {
                PinnedCommandsConfig::default()
            } else {
                serde_json::from_value(slot.slot.settings.clone())?
            };
            let (field, value) = match property {
                PinnedCommandsProperty::Layout(layout) => {
                    if config.layout == layout { return Ok(false); }
                    ("layout", to_raw_value(&layout)?)
                }
                operation => {
                    match operation {
                        PinnedCommandsProperty::Replace { index, expected, key } => {
                            let current = config.action_ids.get_mut(index).filter(|current| **current == expected)
                                .ok_or_else(|| anyhow::anyhow!("Pinned action row changed"))?;
                            if *current == key { return Ok(false); }
                            *current = key;
                        }
                        PinnedCommandsProperty::Remove { index, expected } => {
                            anyhow::ensure!(config.action_ids.get(index) == Some(&expected), "Pinned action row changed");
                            config.action_ids.remove(index);
                        }
                        PinnedCommandsProperty::Add(key) => config.action_ids.push(key),
                        PinnedCommandsProperty::Seed(key) => {
                            if !config.action_ids.is_empty() { return Ok(false); }
                            config.action_ids.push(key);
                        }
                        PinnedCommandsProperty::Layout(_) | PinnedCommandsProperty::Reset { .. } => unreachable!(),
                    }
                    ("action_ids", to_raw_value(&config.action_ids)?)
                }
            };
            settings.insert(field.into(), value);
            to_raw_value(&settings)?
        };
        let settings = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings { return Ok(false); }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_todo_focus_property(&mut self, token: SlotToken, property: TodoFocusProperty) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "todo_focus", "Todo Focus slot changed");
        let mut settings = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) if matches!(property, TodoFocusProperty::Reset)
                && !value.get().trim_start().starts_with('{') => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        let changes = match property {
            TodoFocusProperty::Status(status) => vec![
                ("status", to_raw_value(&status)?),
                ("show_done", to_raw_value(&false)?),
            ],
            TodoFocusProperty::MinimumPriority(priority) => vec![("min_priority", to_raw_value(&priority)?)],
            TodoFocusProperty::FilterTags(tags) => vec![("filter_tags", to_raw_value(&parse_todo_focus_tags(&tags))?)],
            TodoFocusProperty::Query(query) => vec![("query", to_raw_value(&(!query.trim().is_empty()).then_some(query))?)],
            TodoFocusProperty::Reset => {
                let defaults = TodoFocusConfig::default();
                vec![
                    ("status", to_raw_value(&defaults.status)?),
                    ("min_priority", to_raw_value(&defaults.min_priority)?),
                    ("filter_tags", to_raw_value(&defaults.filter_tags)?),
                    ("show_done", to_raw_value(&defaults.show_done)?),
                    ("query", to_raw_value(&defaults.query)?),
                ]
            }
        };
        let mut changed = false;
        for (key, value) in changes {
            if settings.get(key).is_none_or(|current| current.get() != value.get()) {
                settings.insert(key.into(), value);
                changed = true;
            }
        }
        if changed {
            let updated = to_raw_value(&settings)?;
            slot.slot.settings = serde_json::from_str(updated.get())?;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(changed)
    }

    pub fn set_todo_property(&mut self, token: SlotToken, property: TodoProperty) -> anyhow::Result<bool> {
        let slot = self.slots.iter_mut().find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == "todo", "Todo slot changed");
        let mut settings = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value) if matches!(property, TodoProperty::Reset)
                && !value.get().trim_start().starts_with('{') => RawObject::new(),
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        let changes = match property {
            TodoProperty::Count(count) => {
                anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 todos.");
                vec![("count", to_raw_value(&count)?)]
            }
            TodoProperty::ShowProgress(show) => vec![("show_progress", to_raw_value(&show)?)],
            TodoProperty::Status(status) => vec![("status", to_raw_value(&status)?)],
            TodoProperty::MinimumPriority(priority) => vec![("min_priority", to_raw_value(&priority)?)],
            TodoProperty::Sort(sort) => vec![("sort", to_raw_value(&sort)?)],
            TodoProperty::Query(query) => {
                vec![("query", to_raw_value(&(!query.trim().is_empty()).then_some(query))?)]
            }
            TodoProperty::Reset => {
                let defaults = TodoWidgetConfig::default();
                vec![
                    ("count", to_raw_value(&defaults.count)?),
                    ("show_progress", to_raw_value(&defaults.show_progress)?),
                    ("status", to_raw_value(&defaults.status)?),
                    ("min_priority", to_raw_value(&defaults.min_priority)?),
                    ("filter_tags", to_raw_value(&defaults.filter_tags)?),
                    ("show_done", to_raw_value(&defaults.show_done)?),
                    ("sort", to_raw_value(&defaults.sort)?),
                    ("query", to_raw_value(&defaults.query)?),
                ]
            }
        };
        let mut changed = false;
        for (key, value) in changes {
            if settings.get(key).is_none_or(|current| current.get() != value.get()) {
                settings.insert(key.into(), value);
                changed = true;
            }
        }
        if changed {
            let updated = to_raw_value(&settings)?;
            slot.slot.settings = serde_json::from_str(updated.get())?;
            slot.raw.set("settings", 6, Some(updated), &slot_defaults());
            self.slots_changed = true;
        }
        Ok(changed)
    }

    pub fn set_placement(
        &mut self,
        token: SlotToken,
        row: i32,
        col: i32,
        row_span: u8,
        col_span: u8,
    ) -> anyhow::Result<()> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        self.slots_changed |= slot.set_placement(Placement { row, col, row_span, col_span })?;
        Ok(())
    }

    /// Explicit nearest placement for the exact checked slot on which the
    /// frontend rendered the action.
    pub fn place_nearest(
        &mut self,
        token: SlotToken,
        expected: Placement,
    ) -> anyhow::Result<PlacementOutcome> {
        self.check_placement_target(token, expected)?;
        let placement = self.nearest_placement(token, expected)?;
        let changed = self.apply_placement(token, expected, placement)?;
        Ok(PlacementOutcome::Placed { changed })
    }

    /// Accept a valid exact placement, or apply the stock nearest placement
    /// after a rejection when Snap On Edit is enabled.
    pub fn place_checked(
        &mut self,
        token: SlotToken,
        expected: Placement,
        proposed: Placement,
        snap_on_rejection: bool,
        registry: &WidgetRegistry,
    ) -> anyhow::Result<PlacementOutcome> {
        self.check_placement_target(token, expected)?;
        let (placement, snapped) = self.placement_candidate(token, proposed, snap_on_rejection, registry)?;
        let changed = self.apply_placement(token, expected, placement)?;
        Ok(if snapped { PlacementOutcome::Snapped { changed } } else { PlacementOutcome::Placed { changed } })
    }

    /// Stock's inline row edits carry the projected label with the edited slot.
    /// The label write belongs to the same draft transaction as placement.
    pub fn place_inline_numeric(
        &mut self, token: SlotToken, expected: &SlotConfig, expected_label: &str, proposed: Placement,
        snap_on_rejection: bool, registry: &WidgetRegistry,
    ) -> anyhow::Result<PlacementOutcome> {
        let index = self.check_metadata_target(token, expected, expected_label)?;
        let original = Placement::from(expected);
        self.check_placement_target(token, original)?;
        if original == proposed {
            return Ok(PlacementOutcome::Placed { changed: false });
        }
        let (placement, snapped) = self.placement_candidate(token, proposed, snap_on_rejection, registry)?;
        let mut slot = self.slots[index].clone();
        let mut changed = slot.set_placement(placement)?;
        if slot.slot.id.is_none() {
            slot.raw.set("id", 0, Some(to_raw_value(expected_label)?), &slot_defaults());
            slot.slot.id = Some(expected_label.to_owned());
            changed = true;
        }
        if changed {
            self.slots[index] = slot;
            self.slots_changed = true;
        }
        Ok(if snapped { PlacementOutcome::Snapped { changed } } else { PlacementOutcome::Placed { changed } })
    }

    fn placement_candidate(
        &self, token: SlotToken, proposed: Placement, snap_on_rejection: bool, registry: &WidgetRegistry,
    ) -> anyhow::Result<(Placement, bool)> {
        match self.check_exact_placement(token, proposed, registry) {
            Ok(()) => Ok((proposed, false)),
            Err(_) if snap_on_rejection => Ok((self.nearest_placement(token, proposed)?, true)),
            Err(error) => Err(error),
        }
    }

    fn check_exact_placement(
        &self, token: SlotToken, proposed: Placement, registry: &WidgetRegistry,
    ) -> anyhow::Result<()> {
        let neighbors = self.slots.iter().filter(|item| item.token != token)
            .map(|item| Placement::from(&item.slot));
        check_exact(&self.grid, proposed, neighbors)?;
        let slots = self.slots.iter().map(|item| {
            let mut slot = item.slot.clone();
            if item.token == token {
                slot.row = proposed.row;
                slot.col = proposed.col;
                slot.row_span = proposed.row_span;
                slot.col_span = proposed.col_span;
            }
            slot
        }).collect();
        let config = DashboardConfig { version: 1, grid: self.grid.clone(), slots };
        if let Some(warning) = normalization_rejection(&config, registry) {
            anyhow::bail!(LayoutRejection(warning));
        }
        Ok(())
    }

    fn check_placement_target(&self, token: SlotToken, expected: Placement) -> Result<(), PlacementError> {
        let matches = self.slots.iter().find(|item| item.token == token)
            .is_some_and(|item| Placement::from(&item.slot) == expected);
        if !matches {
            return Err(PlacementError::SlotChanged);
        }
        if self.grid.rows == 0 || self.grid.cols == 0 {
            return Err(PlacementError::EmptyGrid);
        }
        Ok(())
    }

    fn nearest_placement(&self, token: SlotToken, preferred: Placement) -> Result<Placement, PlacementError> {
        let neighbors = self.slots.iter().filter(|item| item.token != token).map(|item| Placement::from(&item.slot));
        nearest_fit(&self.grid, preferred, neighbors)
    }

    fn apply_placement(&mut self, token: SlotToken, expected: Placement, placement: Placement) -> anyhow::Result<bool> {
        if expected == placement {
            return Ok(false);
        }
        self.set_placement(token, placement.row, placement.col, placement.row_span, placement.col_span)?;
        Ok(true)
    }

    pub fn compact_layout(&mut self, registry: &WidgetRegistry) -> anyhow::Result<bool> {
        anyhow::ensure!(self.grid.rows > 0 && self.grid.cols > 0, PlacementError::EmptyGrid);
        let planned = compact_plan(&self.placement_config(), registry)
            .map_err(|message| LayoutRejection(message.into()))?;
        let mut updated = self.stage_placements(planned.iter().map(Placement::from))?;
        for (_, item) in &mut updated {
            let placement = Placement::from(&item.slot);
            // Stock Compact accepts terminal-cell clipping from normalization
            // and persists the original planned span.
            if placement.row + i32::from(placement.row_span) > i32::from(self.grid.rows)
                || placement.col + i32::from(placement.col_span) > i32::from(self.grid.cols)
            {
                item.compact_clip_grid = Some((self.grid.rows, self.grid.cols));
            }
        }
        Ok(self.publish_placements(updated))
    }

    fn stage_placements(
        &self,
        placements: impl IntoIterator<Item = Placement>,
    ) -> anyhow::Result<Vec<(usize, DraftSlot)>> {
        let mut updated = Vec::new();
        for (index, (item, placement)) in self.slots.iter().zip(placements).enumerate() {
            if Placement::from(&item.slot) != placement {
                let mut item = item.clone();
                item.set_placement(placement)?;
                updated.push((index, item));
            }
        }
        Ok(updated)
    }

    fn publish_placements(&mut self, updated: Vec<(usize, DraftSlot)>) -> bool {
        let changed = !updated.is_empty();
        for (index, item) in updated {
            self.slots[index] = item;
        }
        self.slots_changed |= changed;
        changed
    }

    pub fn split_slot(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        direction: SplitDirection,
        registry: &WidgetRegistry,
    ) -> anyhow::Result<SlotToken> {
        let index = self.slots.iter().position(|item| item.token == token && &item.slot == expected)
            .ok_or(PlacementError::SlotChanged)?;
        let (primary, appended) = split_plan(expected, direction)
            .map_err(|message| LayoutRejection(message.into()))?;
        let mut config = self.placement_config();
        config.slots[index] = primary;
        config.slots.push(appended.clone());
        for index in [index, config.slots.len() - 1] {
            let neighbors = config.slots.iter().enumerate().filter(|(i, _)| *i != index)
                .map(|(_, slot)| Placement::from(slot));
            check_exact(&config.grid, Placement::from(&config.slots[index]), neighbors)?;
        }
        if let Some(warning) = normalization_rejection(&config, registry) {
            anyhow::bail!(LayoutRejection(warning));
        }
        let mut primary = self.slots[index].clone();
        primary.set_placement(Placement::from(&config.slots[index]))?;
        let raw = RawRecord::parse(to_raw_value(&appended)?)?;
        let token = SlotToken(self.next_token);
        let next_token = self.next_token.checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot limit reached"))?;
        self.slots[index] = primary;
        self.slots.push(DraftSlot {
            token,
            slot: appended,
            raw,
            placement_changed: true,
            compact_clip_grid: None,
        });
        self.next_token = next_token;
        self.slots_changed = true;
        Ok(token)
    }

    /// Stock editor warnings without replacing the raw draft with normalized slots.
    pub fn normalization_warnings(&self, registry: &WidgetRegistry) -> Vec<String> {
        super::layout::normalize_slots(&self.placement_config(), registry).1
    }

    fn placement_config(&self) -> DashboardConfig {
        DashboardConfig {
            version: 1,
            grid: self.grid.clone(),
            slots: self.slots.iter().map(|item| item.slot.clone()).collect(),
        }
    }

    pub fn set_slot_label(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        expected_label: &str,
        label: &str,
    ) -> anyhow::Result<bool> {
        let index = self.check_metadata_target(token, expected, expected_label)?;
        if label == expected_label {
            return Ok(false);
        }
        let raw_label = to_raw_value(label)?;
        let item = &mut self.slots[index];
        item.raw.set("id", 0, Some(raw_label), &slot_defaults());
        item.slot.id = Some(label.to_owned());
        self.slots_changed = true;
        Ok(true)
    }

    pub fn set_slot_widget(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        expected_label: &str,
        widget: &str,
        registry: &WidgetRegistry,
    ) -> anyhow::Result<bool> {
        let index = self.check_metadata_target(token, expected, expected_label)?;
        anyhow::ensure!(registry.contains(widget), "Unknown dashboard widget: {widget}");
        if widget == expected.widget {
            return Ok(false);
        }
        let raw_widget = to_raw_value(widget)?;
        let fallback = expected.id.is_none().then(|| to_raw_value(expected_label)).transpose()?;
        let defaults = slot_defaults();
        let item = &mut self.slots[index];
        if let Some(raw_label) = fallback {
            item.raw.set("id", 0, Some(raw_label), &defaults);
            item.slot.id = Some(expected_label.to_owned());
        }
        item.raw.set("widget", 1, Some(raw_widget), &defaults);
        item.slot.widget = widget.to_owned();
        self.slots_changed = true;
        Ok(true)
    }

    fn check_metadata_target(
        &self,
        token: SlotToken,
        expected: &SlotConfig,
        expected_label: &str,
    ) -> anyhow::Result<usize> {
        self.slots
            .iter()
            .enumerate()
            .find(|(index, item)| {
                item.token == token
                    && &item.slot == expected
                    && item.editor_label(*index) == expected_label
            })
            .map(|(index, _)| index)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))
    }

    pub fn add(
        &mut self,
        widget: &str,
        row: i32,
        col: i32,
        registry: &WidgetRegistry,
    ) -> anyhow::Result<SlotToken> {
        let settings = registry
            .default_settings(widget)
            .ok_or_else(|| anyhow::anyhow!("Unknown dashboard widget"))?;
        let mut slot = SlotConfig::with_widget(widget, row, col);
        slot.settings = settings;
        self.append_slot(slot)
    }

    /// Stock Add creates an ordinary Weather Site slot, even at an occupied origin.
    pub fn add_default_slot(&mut self) -> anyhow::Result<SlotToken> {
        self.append_slot(SlotConfig::with_widget("weather_site", 0, 0))
    }

    fn append_slot(&mut self, slot: SlotConfig) -> anyhow::Result<SlotToken> {
        let raw = RawRecord::parse(to_raw_value(&slot)?)?;
        let token = SlotToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot limit reached"))?;
        self.slots.push(DraftSlot {
            token,
            slot,
            raw,
            placement_changed: true,
            compact_clip_grid: None,
        });
        self.slots_changed = true;
        Ok(token)
    }

    pub fn remove(&mut self, token: SlotToken) -> anyhow::Result<()> {
        let index = self
            .slots
            .iter()
            .position(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        self.slots.remove(index);
        self.slots_changed = true;
        Ok(())
    }

    /// Stock Swap moves widget, settings and id, while placement belongs to the cells.
    pub fn swap(&mut self, first: SlotToken, second: SlotToken) -> anyhow::Result<()> {
        let a = self
            .slots
            .iter()
            .position(|slot| slot.token == first)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        let b = self
            .slots
            .iter()
            .position(|slot| slot.token == second)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        if a == b {
            return Ok(());
        }
        let (left, right) = if a < b {
            let (left, right) = self.slots.split_at_mut(b);
            (&mut left[a], &mut right[0])
        } else {
            let (left, right) = self.slots.split_at_mut(a);
            (&mut right[0], &mut left[b])
        };
        let defaults = slot_defaults();
        for (key, index) in [("widget", 1), ("settings", 6), ("id", 0)] {
            let l = left.raw.get(key, index).map(ToOwned::to_owned);
            let r = right.raw.get(key, index).map(ToOwned::to_owned);
            if l.as_deref().map(RawValue::get) == r.as_deref().map(RawValue::get) {
                continue;
            }
            left.raw.set(key, index, r, &defaults);
            right.raw.set(key, index, l, &defaults);
        }
        std::mem::swap(&mut left.slot.widget, &mut right.slot.widget);
        std::mem::swap(&mut left.slot.settings, &mut right.slot.settings);
        std::mem::swap(&mut left.slot.id, &mut right.slot.id);
        std::mem::swap(&mut left.token, &mut right.token);
        self.slots_changed = true;
        Ok(())
    }

    fn visit_placement_problems(&self, mut visit: impl FnMut(DashboardPlacementProblem) -> bool) {
        let rows = usize::from(self.grid.rows);
        let cols = usize::from(self.grid.cols);
        if rows == 0 || cols == 0 {
            visit(DashboardPlacementProblem::EmptyGrid);
            return;
        }
        let mut occupied = vec![Vec::<SlotToken>::new(); rows * cols];
        for item in &self.slots {
            let slot = &item.slot;
            let origin = usize::try_from(slot.row).ok().zip(usize::try_from(slot.col).ok())
                .filter(|(row, col)| *row < rows && *col < cols);
            let Some((row, col)) = origin else {
                if !visit(DashboardPlacementProblem::OutsideGrid { token: item.token }) {
                    return;
                }
                continue;
            };
            let row_span = usize::from(slot.row_span.max(1));
            let col_span = usize::from(slot.col_span.max(1));
            let strict = item.placement_changed
                && item.compact_clip_grid != Some((self.grid.rows, self.grid.cols));
            let end_row = row
                + if strict {
                    row_span
                } else {
                    row_span.min(rows - row)
                };
            let end_col = col
                + if strict {
                    col_span
                } else {
                    col_span.min(cols - col)
                };
            if (end_row > rows || end_col > cols)
                && !visit(DashboardPlacementProblem::OutsideGrid { token: item.token })
            {
                return;
            }
            for row in row..end_row.min(rows) {
                for col in col..end_col.min(cols) {
                    let cell = &mut occupied[row * cols + col];
                    for &first in cell.iter() {
                        if !visit(DashboardPlacementProblem::Overlap {
                            first, second: item.token, row, col,
                        }) {
                            return;
                        }
                    }
                    cell.push(item.token);
                }
            }
        }
    }

    pub fn placement_problems(&self, limit: usize) -> Vec<DashboardPlacementProblem> {
        let mut problems = Vec::new();
        if limit != 0 {
            self.visit_placement_problems(|problem| {
                problems.push(problem);
                problems.len() < limit
            });
        }
        problems
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let mut failure = None;
        self.visit_placement_problems(|problem| {
            failure = Some(problem);
            false
        });
        match failure {
            None => Ok(()),
            Some(DashboardPlacementProblem::EmptyGrid) => anyhow::bail!("Dashboard grid must have rows and columns"),
            Some(DashboardPlacementProblem::OutsideGrid { token }) => {
                if self.slots.iter().any(|item| item.token == token && (item.slot.row < 0 || item.slot.col < 0)) {
                    anyhow::bail!("Invalid dashboard slot placement");
                }
                anyhow::bail!("Dashboard slot exceeds the grid");
            }
            Some(DashboardPlacementProblem::Overlap { .. }) => anyhow::bail!("Dashboard slots overlap"),
        }
    }

    pub fn save(&mut self, current: impl Fn() -> bool) -> Result<(), SaveError> {
        self.save_inner(current, || true, read)
    }

    /// Claim the registered writer only at the final checked publication edge.
    pub fn save_with_claim(
        &mut self,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<(), SaveError> {
        self.save_inner(current, claim, read)
    }

    fn save_inner(
        &mut self,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
        readback: impl FnOnce(&Path) -> std::io::Result<Option<Vec<u8>>>,
    ) -> Result<(), SaveError> {
        if self.committed_unverified {
            return Err(SaveError::CommittedUnverified);
        }
        self.validate()
            .map_err(|error| SaveError::Invalid(error.to_string()))?;
        let _permit = crate::common::repair_watch::require_path_read(&self.path)
            .map_err(|error| SaveError::Store(error.to_string()))?;
        let _guard = dashboard_config_transaction_guard();
        if read(&self.path).map_err(|error| SaveError::Store(error.to_string()))? != self.preimage {
            return Err(SaveError::Conflict);
        }
        if !current() {
            return Err(SaveError::Revoked);
        }
        let mut root = self.root.clone();
        let mut grid = self.grid_raw.clone();
        let root_defaults = values(&[
            serde_json::json!(1),
            serde_json::json!(GridConfig::default()),
            serde_json::json!([]),
        ]);
        let grid_defaults = values(&[serde_json::json!(3), serde_json::json!(3)]);
        if self.grid_changed && self.grid != self.baseline_grid {
            if self.grid.rows != self.baseline_grid.rows {
                grid.set(
                    "rows",
                    0,
                    Some(
                        to_raw_value(&self.grid.rows)
                            .map_err(|error| SaveError::Store(error.to_string()))?,
                    ),
                    &grid_defaults,
                );
            }
            if self.grid.cols != self.baseline_grid.cols {
                grid.set(
                    "cols",
                    1,
                    Some(
                        to_raw_value(&self.grid.cols)
                            .map_err(|error| SaveError::Store(error.to_string()))?,
                    ),
                    &grid_defaults,
                );
            }
            root.set(
                "grid",
                1,
                Some(
                    grid.raw()
                        .map_err(|error| SaveError::Store(error.to_string()))?,
                ),
                &root_defaults,
            );
        }
        if self.slots_changed {
            let slots: Vec<Box<RawValue>> = self
                .slots
                .iter()
                .map(|slot| slot.raw.raw())
                .collect::<anyhow::Result<_>>()
                .map_err(|error| SaveError::Store(error.to_string()))?;
            root.set(
                "slots",
                2,
                Some(to_raw_value(&slots).map_err(|error| SaveError::Store(error.to_string()))?),
                &root_defaults,
            );
        }
        let candidate = root
            .raw()
            .map_err(|error| SaveError::Store(error.to_string()))?
            .get()
            .as_bytes()
            .to_vec();
        let exact = || read(&self.path).ok().as_ref() == Some(&self.preimage) && current();
        let claimed = std::cell::Cell::new(false);
        let final_check = || {
            exact()
                && (claimed.get() || {
                    let accepted = claim();
                    claimed.set(accepted);
                    accepted
                })
        };
        let result: anyhow::Result<()> = if self.preimage.is_some() {
            crate::common::atomic_file::save_atomic_if(&self.path, &candidate, final_check)
        } else {
            (|| {
                let parent = self
                    .path
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                anyhow::ensure!(exact(), "Dashboard save superseded");
                std::fs::create_dir_all(parent)?;
                anyhow::ensure!(exact(), "Dashboard save superseded");
                let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                staged.write_all(&candidate)?;
                staged.flush()?;
                staged.as_file().sync_all()?;
                anyhow::ensure!(final_check(), "Dashboard save superseded");
                staged
                    .persist_noclobber(&self.path)
                    .map_err(|error| error.error)?;
                Ok(())
            })()
        };
        if let Err(error) = result {
            if !current() {
                return Err(SaveError::Revoked);
            }
            if read(&self.path).ok().as_ref() != Some(&self.preimage) {
                return Err(SaveError::Conflict);
            }
            return Err(SaveError::Store(error.to_string()));
        }
        self.committed_unverified = true;
        if readback(&self.path).ok().flatten().as_deref() != Some(candidate.as_slice()) {
            return Err(SaveError::CommittedUnverified);
        }
        self.preimage = Some(candidate);
        self.root = root;
        self.grid_raw = grid;
        self.baseline_grid = self.grid.clone();
        self.grid_changed = false;
        self.slots_changed = false;
        for slot in &mut self.slots {
            slot.raw =
                RawRecord::parse(slot.raw.raw().map_err(|_| SaveError::CommittedUnverified)?)
                    .map_err(|_| SaveError::CommittedUnverified)?;
            slot.placement_changed = false;
            slot.compact_clip_grid = None;
        }
        self.committed_unverified = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommandHistoryProperty, DashboardDraft, FrequentCommandsProperty, PinnedCommandsProperty,
        RecentCommandsProperty, RecentNotesProperty, SaveError, TodoProperty,
    };
    use super::DashboardPlacementProblem;
    use super::{
        ClipboardRecentProperty, ClipboardSnippetsProperty, QuickToolsProperty, TimersProperty,
    };

    #[::core::prelude::v1::test]
    fn browser_tabs_properties_preserve_unknown_fields_and_reject_other_slot() {
        use super::BrowserTabsProperty as Property;
        use crate::dashboard::widgets::RefreshMode;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let seed = r#"{"slots":[{"id":"same","widget":"browser_tabs","row":0,"col":0,"settings":{"opaque":{"v":[1,2]}}},{"id":"same","widget":"browser_tabs","row":1,"col":0,"settings":{"other":true}}]}"#;
        std::fs::write(&path, seed).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let other = draft.slots()[1].token;
        let edit = Property::Edit { limit: 20, interval: 5.0, mode: RefreshMode::Manual, throttle: 2.0, manual: true };
        assert!(draft.set_browser_tabs_property(other, &expected, edit).is_err());
        assert!(draft.set_browser_tabs_property(token, &expected, edit).unwrap());
        assert!(draft.set_browser_tabs_property(token, &expected, edit).is_err());
        let current = draft.slots()[0].slot.clone();
        let invalid = Property::Edit { limit: 51, interval: 5.0, mode: RefreshMode::Auto, throttle: 2.0, manual: false };
        assert!(draft.set_browser_tabs_property(token, &current, invalid).is_err());
        assert_eq!(draft.slots()[0].slot.settings["opaque"]["v"], serde_json::json!([1, 2]));
        assert_eq!(draft.slots()[1].slot.settings["other"], true);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), seed);
    }
    #[test]
    fn query_list_preserves_literal_query_raw_siblings_and_checked_refresh_policy() {
        use super::QueryListProperty as Prop;
        use crate::dashboard::widgets::{QueryListConfig, RefreshMode};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let seed = br#"{"slots":[{"id":"same","widget":"query_list","row":0,"col":0,"settings":{"manual_refresh_only":true,"opaque":{ "v": [1,2] }}},{"id":"same","widget":"query_list","row":0,"col":1,"settings":{"witness":true}}]}"#;
        std::fs::write(&path, seed).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let other = draft.slots()[1].token;
        assert!(draft.set_query_list_property(other, &expected, Prop::Reset).is_err());
        let apply = |draft: &mut DashboardDraft, property| {
            let live = draft.slots()[0].slot.clone();
            draft.set_query_list_property(token, &live, property).unwrap().config
        };
        let mut config = apply(&mut draft, Prop::Materialize);
        assert_eq!(config.refresh_mode, RefreshMode::Manual);
        assert_eq!((config.count, config.refresh_ms, config.show_desc), (6, 2000, true));
        assert!(draft.set_query_list_property(token, &expected, Prop::Reset).is_err());
        config.refresh_mode = RefreshMode::Auto;
        let mut config = apply(&mut draft, Prop::Edit(config));
        assert_eq!(config.refresh_mode, RefreshMode::Manual);
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 29.;
        let mut config = apply(&mut draft, Prop::Edit(config));
        assert!(!config.manual_refresh_only);
        assert_eq!(config.refresh_throttle_secs, 5.);
        config.count = 25;
        config.set_refresh_seconds(12.5679);
        assert_eq!(config.refresh_ms, 12567);
        config.refresh_throttle_secs = 7.5;
        config.query = "  literal query  ".into();
        config.show_desc = false;
        let live = draft.slots()[0].slot.clone();
        for invalid in [
            QueryListConfig { count: 26, ..config.clone() },
            QueryListConfig { refresh_ms: 999, ..config.clone() },
            QueryListConfig { refresh_throttle_secs: f32::NAN, ..config.clone() },
        ] {
            assert!(draft.set_query_list_property(token, &live, Prop::Edit(invalid)).is_err());
            assert_eq!(draft.slots()[0].slot, live);
        }
        assert_eq!(apply(&mut draft, Prop::Edit(config.clone())), config);
        assert_eq!(sibling.get(), draft.slots()[1].raw.raw().unwrap().get());
        assert_eq!(std::fs::read(&path).unwrap(), seed);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "v": [1,2] }"#));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        let settings = &saved["slots"][0]["settings"];
        assert!(settings.get("refresh_interval_secs").is_none());
        assert_eq!(serde_json::from_value::<QueryListConfig>(settings.clone()).unwrap(), config);
        assert_eq!(apply(&mut draft, Prop::Reset), QueryListConfig::default());
        assert!(draft.slots()[0].slot.settings.get("opaque").is_none());
    }

    #[test]
    fn query_list_materializes_defaults_with_diagnostic_and_rejects_duplicate_keys() {
        use super::QueryListProperty as Prop;
        use crate::dashboard::widgets::QueryListConfig;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        for (settings, diagnostic) in [
            ("null", false), ("{}", false), ("[1]", true), ("false", true),
            (r#"{"query":9,"opaque":true}"#, true),
        ] {
            let seed = format!(r#"{{"slots":[{{"widget":"query_list","row":0,"col":0,"settings":{settings}}}]}}"#);
            std::fs::write(&path, &seed).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
            let edit = draft.set_query_list_property(token, &expected, Prop::Materialize).unwrap();
            assert_eq!(edit.parse_error.is_some(), diagnostic);
            assert_eq!(edit.config, QueryListConfig::default());
            if settings.contains("opaque") {
                assert_eq!(draft.slots()[0].slot.settings["opaque"], true);
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), seed);
        }
        let bounds = br#"{"slots":[{"widget":"query_list","row":0,"col":0,"settings":{"count":0,"refresh_ms":400000,"refresh_mode":"throttled","refresh_throttle_secs":0.5}}]}"#;
        std::fs::write(&path, bounds).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let clamped = draft.set_query_list_property(token, &expected, Prop::Materialize).unwrap().config;
        assert_eq!((clamped.count, clamped.refresh_ms, clamped.refresh_throttle_secs), (1, 300000, 1.));
        let live = draft.slots()[0].slot.clone();
        assert!(!draft.set_query_list_property(token, &live, Prop::Materialize).unwrap().changed);
        let seed = br#"{"slots":[{"widget":"query_list","row":0,"col":0,"settings":{"count":4,"count":8}}]}"#;
        std::fs::write(&path, seed).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        assert!(draft.set_query_list_property(token, &expected, Prop::Materialize).is_err());
        assert_eq!(draft.slots()[0].slot, expected);
        assert_eq!(draft.set_query_list_property(token, &expected, Prop::Reset).unwrap().config,
            QueryListConfig::default());
        assert_eq!(std::fs::read(&path).unwrap(), seed);
    }

    #[test]
    fn pinned_results_preserve_raw_siblings_and_checked_refresh_policy() {
        use super::PinnedResultsProperty as Prop;
        use crate::dashboard::widgets::{ClickBehavior, RefreshMode};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let seed = br#"{"slots":[{"widget":"pinned_query_results","row":0,"col":0,"settings":{"engine":"emoji","query":"original","manual_refresh_only":true,"opaque":{ "v": [1,2] }}},{"widget":"pinned_query_results","row":0,"col":1,"settings":{"engine":"absent","witness":true}}]}"#;
        std::fs::write(&path, seed).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let apply = |draft: &mut DashboardDraft, property| {
            let live = draft.slots()[0].slot.clone();
            draft.set_pinned_results_property(token, &live, property).unwrap().config
        };
        let mut cfg = apply(&mut draft, Prop::Materialize { fallback: None });
        assert_eq!(cfg.refresh_mode, RefreshMode::Manual);
        assert!(draft.set_pinned_results_property(token, &expected, Prop::Reset).is_err());
        cfg.refresh_mode = RefreshMode::Auto;
        let mut cfg = apply(&mut draft, Prop::Edit(cfg));
        assert_eq!(cfg.refresh_mode, RefreshMode::Manual);
        cfg.refresh_mode = RefreshMode::Throttled;
        cfg.refresh_throttle_secs = 19.;
        let mut cfg = apply(&mut draft, Prop::Edit(cfg));
        assert!(!cfg.manual_refresh_only);
        assert_eq!(cfg.refresh_throttle_secs, 5.);
        cfg.refresh_throttle_secs = 7.5;
        cfg.limit = 30;
        cfg.query = "  literal query  ".into();
        cfg.refresh_interval_secs = 12.5;
        cfg.click_behavior = ClickBehavior::FillQuery;
        let mut invalid = cfg.clone();
        invalid.limit = 31;
        let live = draft.slots()[0].slot.clone();
        assert!(draft.set_pinned_results_property(token, &live, Prop::Edit(invalid)).is_err());
        assert_eq!(apply(&mut draft, Prop::Edit(cfg.clone())), cfg);
        assert_eq!(cfg.engine, "emoji");
        assert_eq!(sibling.get(), draft.slots()[1].raw.raw().unwrap().get());
        assert_eq!(std::fs::read(&path).unwrap(), seed);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "v": [1,2] }"#));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(serde_json::from_value::<crate::dashboard::widgets::PinnedQueryResultsConfig>(
            saved["slots"][0]["settings"].clone()).unwrap(), cfg);
    }

    #[test]
    fn pinned_results_malformed_object_merges_but_array_requires_reviewed_reset() {
        use super::PinnedResultsProperty as Prop;
        use crate::dashboard::widgets::PinnedQueryResultsConfig;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, r#"{"slots":[{"widget":"pinned_query_results","row":0,"col":0,"settings":{"query":4,"opaque":true}},{"widget":"pinned_query_results","row":0,"col":1,"settings":[1]}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let edit = draft.set_pinned_results_property(token, &expected, Prop::Materialize { fallback: Some("folders".into()) }).unwrap();
        assert!(edit.parse_error.is_some());
        assert_eq!(edit.config.engine, "folders");
        assert_eq!(draft.slots()[0].slot.settings["opaque"], true);
        let (token, expected) = (draft.slots()[1].token, draft.slots()[1].slot.clone());
        assert!(draft.set_pinned_results_property(token, &expected, Prop::Materialize { fallback: None }).is_err());
        assert_eq!(draft.set_pinned_results_property(token, &expected, Prop::Reset).unwrap().config, PinnedQueryResultsConfig::default());
    }

    #[test]
    fn tempfiles_checked_edits_preserve_opaque_settings_sibling_and_legacy_mode() {
        use super::TempfilesProperty as Prop;
        use crate::dashboard::widgets::{RefreshMode, TempfilesConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = br#"{"slots":[{"widget":"tempfiles","row":0,"col":0,"settings":{"witness":{ "x": [1,2] }}},{"widget":"timers","row":0,"col":1,"settings":{"count":6}}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let (other, wrong) = (draft.slots()[1].token, draft.slots()[1].slot.clone());
        assert!(draft.set_tempfiles_property(other, &wrong, Prop::Materialize).is_err());
        let apply = |draft: &mut DashboardDraft, property| {
            let live = draft.slots()[0].slot.clone();
            draft.set_tempfiles_property(token, &live, property).unwrap()
        };
        let initial = apply(&mut draft, Prop::Materialize);
        assert!(initial.changed && initial.parse_error.is_none());
        assert_eq!(initial.config, TempfilesConfig::default());
        assert!(!apply(&mut draft, Prop::Materialize).changed);
        assert!(draft.set_tempfiles_property(token, &expected, Prop::Reset).is_err());
        let edit = |mode, throttle| Prop::Edit { limit: 1, interval: 12.5, mode, throttle };
        let manual = apply(&mut draft, edit(RefreshMode::Manual, None));
        assert!(manual.config.manual_refresh_only);
        let direct_auto = apply(&mut draft, edit(RefreshMode::Auto, None));
        assert_eq!(direct_auto.config.refresh_mode, RefreshMode::Manual);
        assert!(!direct_auto.changed);
        let throttled = apply(&mut draft, edit(RefreshMode::Throttled, None));
        assert!(!throttled.config.manual_refresh_only);
        assert_eq!(throttled.config.refresh_throttle_secs, 5.);
        let auto = apply(&mut draft, edit(RefreshMode::Auto, Some(7.5)));
        assert_eq!(auto.config.refresh_mode, RefreshMode::Auto);
        let restored = apply(&mut draft, edit(RefreshMode::Throttled, None));
        assert_eq!(restored.config.refresh_throttle_secs, 7.5);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(sibling.get(), draft.slots()[1].raw.raw().unwrap().get());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "x": [1,2] }"#));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["slots"][0]["settings"], serde_json::json!({
            "witness": {"x":[1,2]}, "limit": 1, "refresh_interval_secs": 12.5,
            "refresh_mode": "throttled", "refresh_throttle_secs": 7.5, "manual_refresh_only": false
        }));
        assert_eq!(saved["slots"][1]["settings"]["count"], 6);
    }

    #[test]
    fn tempfiles_invalid_fields_preserve_unknown_keys_and_nonobjects_require_reset() {
        use super::TempfilesProperty as Prop;
        use crate::dashboard::widgets::RefreshMode;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = br#"{"slots":[{"widget":"tempfiles","row":0,"col":0,"settings":{"witness":1,"refresh_mode":"Manual"}},{"widget":"tempfiles","row":0,"col":1,"settings":[1]},{"widget":"tempfiles","row":1,"col":0,"settings":{"manual_refresh_only":true}}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let apply = |draft: &mut DashboardDraft, index: usize, property| {
            let slot = &draft.slots()[index];
            let (token, expected) = (slot.token, slot.slot.clone());
            draft.set_tempfiles_property(token, &expected, property)
        };
        let projected = apply(&mut draft, 0, Prop::Materialize).unwrap();
        assert!(projected.parse_error.is_some());
        assert_eq!(projected.config.refresh_mode, RefreshMode::Auto);
        assert_eq!(draft.slots()[0].slot.settings["witness"], 1);
        let checked = draft.slots()[0].slot.clone();
        for (limit, interval, throttle) in [(0, 10., None), (51, 10., None), (8, f32::NAN, None),
            (8, 301., None), (8, 10., Some(2.5))] {
            assert!(apply(&mut draft, 0, Prop::Edit { limit, interval, mode: RefreshMode::Auto, throttle }).is_err());
        }
        assert_eq!(draft.slots()[0].slot, checked);
        assert!(apply(&mut draft, 1, Prop::Materialize).is_err());
        assert_eq!(draft.slots()[1].slot.settings, serde_json::json!([1]));
        assert!(apply(&mut draft, 1, Prop::Reset).unwrap().changed);
        let legacy = apply(&mut draft, 2, Prop::Materialize).unwrap();
        assert_eq!(legacy.config.refresh_mode, RefreshMode::Manual);
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn weather_defaults_literal_edits_and_reset_preserve_exact_checked_target() {
        use super::WeatherProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = br#"{"slots":[{"id":"first","widget":"weather_site","row":0,"col":0,"settings":{"opaque":{ "witness": [1,2] }}},{"widget":"timers","row":0,"col":1,"settings":{"count":7}}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let (other, other_slot) = (draft.slots()[1].token, draft.slots()[1].slot.clone());
        let default = Some("Fixture City");
        assert!(draft.set_weather_property(other, &other_slot, default, Prop::Materialize).is_err());
        let result = draft.set_weather_property(token, &expected, default, Prop::Materialize).unwrap();
        assert!(result.changed && result.parse_error.is_none());
        assert_eq!(result.config.location.as_deref(), default);
        assert_eq!(result.config.url.as_deref(), Some("https://www.google.com/search?q=weather+Fixture City"));
        assert!(draft.set_weather_property(token, &expected, default, Prop::Reset).is_err());
        let apply = |draft: &mut DashboardDraft, property| {
            let live = draft.slots()[0].slot.clone();
            draft.set_weather_property(token, &live, default, property).unwrap()
        };
        assert!(!apply(&mut draft, Prop::Materialize).changed);
        let result = apply(&mut draft, Prop::Edit {
            location: Some("  other city  ".into()), url: Some(" fixture ".into()),
        });
        assert_eq!(result.config.location.as_deref(), Some("  other city  "));
        let result = apply(&mut draft, Prop::UseDefault);
        assert_eq!(result.config.location.as_deref(), default);
        assert_eq!(result.config.url.as_deref(), Some(" fixture "));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(sibling.get(), draft.slots()[1].raw.raw().unwrap().get());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "witness": [1,2] }"#));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["slots"][0]["settings"]["url"], " fixture ");
        assert_eq!(saved["slots"][1]["settings"]["count"], 7);
        let result = apply(&mut draft, Prop::Reset);
        assert_eq!(result.config.location.as_deref(), default);
        assert_eq!(result.config.url.as_deref(), Some("https://www.google.com/search?q=weather+Fixture City"));
        assert!(draft.slots()[0].slot.settings.get("opaque").is_none());
    }

    #[test]
    fn weather_none_empty_and_first_typed_location_have_distinct_default_semantics() {
        use super::WeatherProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, r#"{"slots":[{"widget":"weather_site","row":0,"col":0,"settings":null}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let mut apply = |default, property| {
            let expected = draft.slots()[0].slot.clone();
            draft.set_weather_property(token, &expected, default, property)
        };
        let blank = apply(None, Prop::Materialize).unwrap();
        assert!(blank.changed && blank.config.location.is_none() && blank.config.url.is_none());
        assert!(apply(None, Prop::UseDefault).is_err());
        let loc = |text: &str| Prop::Edit { location: Some(text.into()), url: None };
        let url = |text: &str| Prop::Edit { location: None, url: Some(text.into()) };
        let seeded = apply(None, loc("x")).unwrap().config;
        assert_eq!(seeded.url.as_deref(), Some("https://www.google.com/search?q=weather+x"));
        let later = apply(None, loc("xy")).unwrap().config;
        assert_eq!(later.location.as_deref(), Some("xy"));
        assert_eq!(later.url, seeded.url);
        let rematerialized = apply(None, url("  ")).unwrap().config;
        assert_eq!(rematerialized.url.as_deref(), Some("https://www.google.com/search?q=weather+xy"));
        assert!(apply(None, loc(" ")).unwrap().config.location.is_none());
        assert!(apply(None, url("")).unwrap().config.url.is_none());
        let empty = apply(Some(""), Prop::Materialize).unwrap().config;
        assert_eq!(empty.location.as_deref(), Some(""));
        assert_eq!(empty.url.as_deref(), Some("https://www.google.com/search?q=weather+"));
        let cleared = apply(Some("New City"), loc("")).unwrap().config;
        assert_eq!(cleared.location.as_deref(), Some("New City"));
        assert_eq!(cleared.url, empty.url);
    }

    #[test]
    fn weather_wrong_field_warns_and_merges_but_non_object_requires_reviewed_reset() {
        use super::WeatherProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, r#"{"slots":[{"widget":"weather_site","row":0,"col":0,"settings":{"location":7,"url":"bad projection","opaque":true}},{"widget":"weather_site","row":0,"col":1,"settings":[1,2]}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let result = draft.set_weather_property(token, &expected, Some("Home"), Prop::Materialize).unwrap();
        assert!(result.parse_error.unwrap().contains("Failed to parse settings"));
        assert_eq!(result.config.location.as_deref(), Some("Home"));
        assert_eq!(result.config.url.as_deref(), Some("https://www.google.com/search?q=weather+Home"));
        assert_eq!(draft.slots()[0].slot.settings["opaque"], true);
        let (token, expected) = (draft.slots()[1].token, draft.slots()[1].slot.clone());
        assert!(draft.set_weather_property(token, &expected, None, Prop::Materialize).is_err());
        assert_eq!(draft.slots()[1].slot, expected);
        assert!(draft.set_weather_property(token, &expected, None, Prop::Reset).unwrap().changed);
        assert_eq!(draft.slots()[1].slot.settings, serde_json::json!({"location":null,"url":null}));
        std::fs::write(&path, b"{").unwrap();
        assert!(DashboardDraft::load(&path).is_err());
    }

    #[test]
    fn calendar_checked_edits_preserve_opaque_settings_sibling_and_slot_authority() {
        use super::{CalendarMode, CalendarProperty as Prop, CalendarSettings};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = br#"{"slots":[{"id":"calendar","widget":"calendar","row":0,"col":0,"settings":{"mode":"week","default_date":"  today  ","opaque":{"witness":[1,2]}}},{"id":"timers","widget":"timers","row":0,"col":1,"settings":{"count":6,"opaque":{"sibling":true}}}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        let (sibling_token, sibling_expected) =
            (draft.slots()[1].token, draft.slots()[1].slot.clone());
        let sibling_raw = draft.slots()[1].raw.raw().unwrap().get().to_owned();

        assert!(
            draft
                .set_calendar_property(sibling_token, &sibling_expected, Prop::Materialize)
                .is_err()
        );
        let materialized = draft
            .set_calendar_property(token, &expected, Prop::Materialize)
            .unwrap();
        assert!(materialized.changed);
        assert!(materialized.parse_error.is_none());
        assert_eq!(
            materialized.config,
            CalendarSettings {
                mode: CalendarMode::Week,
                default_date: Some("  today  ".into()),
                ..CalendarSettings::default()
            }
        );
        assert_eq!(
            serde_json::to_value(CalendarSettings::default()).unwrap(),
            crate::dashboard::widgets::WidgetRegistry::with_defaults()
                .default_settings("calendar")
                .unwrap()
        );
        assert!(
            draft
                .set_calendar_property(token, &expected, Prop::Reset)
                .is_err(),
                "the original slot receipt must be stale after materialization"
        );

        let mut unrelated_edit = materialized.config;
        unrelated_edit.mode = CalendarMode::Day;
        let live = draft.slots()[0].slot.clone();
        let unrelated = draft
            .set_calendar_property(token, &live, Prop::Edit(unrelated_edit))
            .unwrap();
        assert_eq!(
            unrelated.config.default_date.as_deref(),
            Some("  today  "),
            "editing another property must not normalize an untouched date"
        );

        let mut edited = unrelated.config;
        edited.mode = CalendarMode::Month;
        edited.default_date = Some("next mon".into());
        edited.range_days = 30;
        edited.show_completed = false;
        edited.show_tags = false;
        edited.max_items = 12;
        edited.compact = true;
        let live = draft.slots()[0].slot.clone();
        let result = draft
            .set_calendar_property(token, &live, Prop::Edit(edited.clone()))
            .unwrap();
        assert!(result.changed);
        assert_eq!(
            result.config,
            CalendarSettings {
                default_date: Some("next mon".into()),
                ..edited
            }
        );
        assert_eq!(
            draft.slots()[0].slot.settings["opaque"],
            serde_json::json!({"witness":[1,2]})
        );
        assert_eq!(
            sibling_raw,
            draft.slots()[1].raw.raw().unwrap().get()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);

        draft.save(|| true).unwrap();
        let saved_bytes = std::fs::read(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&saved_bytes).unwrap();
        let settings = &saved["slots"][0]["settings"];
        assert_eq!(settings["mode"], "month");
        assert_eq!(settings["default_date"], "next mon");
        assert_eq!(settings["range_days"], 30);
        assert_eq!(settings["show_completed"], false);
        assert_eq!(settings["show_tags"], false);
        assert_eq!(settings["max_items"], 12);
        assert_eq!(settings["compact"], true);
        assert_eq!(settings["opaque"], serde_json::json!({"witness":[1,2]}));
        assert_eq!(
            saved["slots"][1]["settings"],
            serde_json::json!({"count":6,"opaque":{"sibling":true}})
        );

        let live = draft.slots()[0].slot.clone();
        let reset = draft
            .set_calendar_property(token, &live, Prop::Reset)
            .unwrap();
        assert!(reset.changed);
        assert_eq!(reset.config, CalendarSettings::default());
        assert_eq!(
            draft.slots()[0].slot.settings,
            serde_json::to_value(CalendarSettings::default()).unwrap()
        );
        assert_eq!(
            sibling_raw,
            draft.slots()[1].raw.raw().unwrap().get()
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            saved_bytes
        );
    }

    #[test]
    fn calendar_reset_repairs_duplicate_keys_even_when_decoded_settings_are_defaults() {
        use super::{CalendarProperty as Prop, CalendarSettings};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let defaults = serde_json::to_string(&CalendarSettings::default()).unwrap();
        let duplicate = defaults.replacen('{', r#"{"range_days":999,"#, 1);
        let original = format!(
            r#"{{"slots":[{{"widget":"calendar","row":0,"col":0,"settings":{duplicate}}}]}}"#
        );
        std::fs::write(&path, &original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        assert_eq!(expected.settings, serde_json::to_value(CalendarSettings::default()).unwrap());
        assert!(draft.set_calendar_property(token, &expected, Prop::Materialize).is_err());
        assert!(draft.set_calendar_property(token, &expected, Prop::Reset).unwrap().changed);
        assert!(!draft.set_calendar_property(token, &expected, Prop::Reset).unwrap().changed);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        draft.save(|| true).unwrap();
        let mut reopened = DashboardDraft::load(&path).unwrap();
        let token = reopened.slots()[0].token;
        assert!(!reopened.set_calendar_property(token, &expected, Prop::Materialize).unwrap().changed);
    }

    #[test]
    fn calendar_materialization_repairs_malformed_values_and_rejects_ambiguous_edits() {
        use super::{CalendarProperty as Prop, CalendarSettings};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        for (settings, opaque) in [
            (r#"{"mode":9,"opaque":true}"#, Some(serde_json::json!(true))),
            ("[1,2]", None),
        ] {
            let original = format!(
                r#"{{"slots":[{{"widget":"calendar","row":0,"col":0,"settings":{settings}}}]}}"#
            );
            std::fs::write(&path, &original).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
            let result = draft
                .set_calendar_property(token, &expected, Prop::Materialize)
                .unwrap();
            assert!(result.changed);
            assert!(result.parse_error.is_some());
            assert_eq!(result.config, CalendarSettings::default());
            let mut expected_settings =
                serde_json::to_value(CalendarSettings::default()).unwrap();
            if let Some(opaque) = opaque {
                expected_settings["opaque"] = opaque;
            }
            assert_eq!(draft.slots()[0].slot.settings, expected_settings);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }

        let duplicate = br#"{"slots":[{"widget":"calendar","row":0,"col":0,"settings":{"mode":"day","mode":"month","opaque":true}}]}"#;
        std::fs::write(&path, duplicate).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let (token, expected) = (draft.slots()[0].token, draft.slots()[0].slot.clone());
        assert!(
            draft
                .set_calendar_property(token, &expected, Prop::Materialize)
                .is_err()
        );
        assert_eq!(draft.slots()[0].slot, expected);
        assert!(
            draft
                .set_calendar_property(token, &expected, Prop::Reset)
                .unwrap()
                .changed
        );
        assert_eq!(
            draft.slots()[0].slot.settings,
            serde_json::to_value(CalendarSettings::default()).unwrap()
        );

        let single = br#"{"slots":[{"widget":"calendar","row":0,"col":0,"settings":{}}]}"#;
        std::fs::write(&path, single).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let materialized = draft
            .set_calendar_property(token, &expected, Prop::Materialize)
            .unwrap();
        let mut invalid = materialized.config.clone();
        invalid.range_days = 31;
        let live = draft.slots()[0].slot.clone();
        assert!(
            draft
                .set_calendar_property(token, &live, Prop::Edit(invalid))
                .is_err()
        );
        let mut invalid = materialized.config.clone();
        invalid.max_items = 51;
        assert!(
            draft
                .set_calendar_property(token, &live, Prop::Edit(invalid))
                .is_err()
        );
        assert_eq!(draft.slots()[0].slot, live);
    }

    #[test]
    fn now_playing_properties_preserve_siblings_and_opaque_settings() {
        use super::NowPlayingProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"now_playing","row":0,"col":0,"settings":{"opaque":[1,2]}},
            {"widget":"now_playing","row":1,"col":0,"settings":null}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let initial = draft.slots()[0].slot.clone();
        assert!(draft.set_now_playing_property(token, &initial, Prop::Play(false)).unwrap());
        assert!(draft.set_now_playing_property(token, &initial, Prop::Pause(false)).is_err());
        for property in [Prop::Pause(false), Prop::Previous(false), Prop::Next(false)] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_now_playing_property(token, &expected, property).unwrap());
        }
        let expected = draft.slots()[0].slot.clone();
        assert_eq!(expected.settings["opaque"], serde_json::json!([1,2]));
        assert!(draft.set_now_playing_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"opaque":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
    }

    #[::core::prelude::v1::test]
    fn plugin_home_edits_preserve_unknown_and_reject_stale_or_invalid_changes() {
        use super::PluginHomeProperty as Prop;
        use crate::dashboard::widgets::PluginHomeMode;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"plugin_home","row":0,"col":0,"settings":{"opaque":[1,2]}},
            {"widget":"plugin_home","row":1,"col":0,"settings":{"plugin":"other"}}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let sibling = draft.slots()[1].raw.raw().unwrap();
        assert!(draft.set_plugin_home_property(token, &expected, Prop::Limit(0)).is_err());
        assert!(draft.set_plugin_home_property(token, &expected, Prop::Plugin(Some("Exact".into()))).unwrap());
        assert!(draft.set_plugin_home_property(token, &expected, Prop::Mode(PluginHomeMode::Search)).is_err());
        for property in [Prop::Mode(PluginHomeMode::Search), Prop::QuerySeed(Some(" seed ".into())), Prop::Limit(7)] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_plugin_home_property(token, &expected, property).unwrap());
        }
        let expected = draft.slots()[0].slot.clone();
        assert_eq!(expected.settings["query_seed"], " seed ");
        assert!(draft.set_plugin_home_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"opaque":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
    }

    #[::core::prelude::v1::test]
    fn system_controls_refresh_edits_preserve_opaque_and_siblings() {
        use super::SystemControlsProperty as Prop;
        use crate::dashboard::widgets::{RefreshMode, SystemControlsConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"system_controls","row":0,"col":0,"settings":{"show_cpu":"opaque","custom":[1,2]}},
            {"widget":"system_status","row":1,"col":0,"settings":null}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let expected = draft.slots()[0].slot.clone();
        let default: SystemControlsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(default.refresh_interval_secs, 5.0);
        assert!(draft.set_system_controls_property(token, &expected, Prop::Interval(f32::NAN)).is_err());
        assert!(draft.set_system_controls_property(token, &expected, Prop::Throttle(301.0)).is_err());
        assert!(draft.set_system_controls_property(token, &expected, Prop::Mode(RefreshMode::Throttled)).unwrap());
        assert!(draft.set_system_controls_property(token, &expected, Prop::Reset).is_err());
        for property in [Prop::Interval(2.5), Prop::Throttle(8.0), Prop::ManualOnly(true)] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_system_controls_property(token, &expected, property).unwrap());
        }
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_system_controls_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"show_cpu":"opaque","custom":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
        draft.save(|| true).unwrap();
    }

    #[test]
    fn system_status_sparse_edits_preserve_unknown_and_reset_known_fields() {
        use super::SystemStatusProperty as Prop;
        use crate::dashboard::widgets::{RefreshMode, SystemStatusConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"system_status","row":0,"col":0,"settings":{"show_cpu":false,"opaque":[1,2]}},
            {"widget":"system_status","row":1,"col":0,"settings":null}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_system_status_property(token, &expected, Prop::Interval(f32::NAN)).is_err());
        assert!(draft.set_system_status_property(token, &expected, Prop::Throttle(301.0)).is_err());
        assert!(draft.set_system_status_property(token, &expected, Prop::Memory(false)).unwrap());
        assert!(draft.set_system_status_property(token, &expected, Prop::Reset).is_err());
        for property in [Prop::Mode(RefreshMode::Throttled), Prop::Throttle(8.0), Prop::Interval(2.5),
            Prop::Network(false), Prop::Volume(false), Prop::Brightness(false), Prop::Disk(false)] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_system_status_property(token, &expected, property).unwrap());
        }
        let expected = draft.slots()[0].slot.clone();
        let config: SystemStatusConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.refresh_mode, RefreshMode::Throttled);
        assert!(!config.show_cpu && !config.show_memory && !config.show_disk && !config.show_network
            && !config.show_volume && !config.show_brightness);
        assert_eq!(expected.settings["opaque"], serde_json::json!([1, 2]));
        assert!(draft.set_system_status_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"opaque":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
        draft.save(|| true).unwrap();
    }

    #[test]
    fn volume_sparse_refresh_preserves_unknown_fields() {
        use super::SystemStatusProperty as Prop;
        use crate::dashboard::widgets::{RefreshMode, VolumeConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"widget":"volume","row":0,"col":0,"settings":{"show_cpu":"opaque","custom":42}}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_system_status_property(token, &expected, Prop::Cpu(false)).is_err());
        assert!(draft.set_system_status_property(token, &expected, Prop::Mode(RefreshMode::Manual)).unwrap());
        let expected = draft.slots()[0].slot.clone();
        let config: VolumeConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.refresh_interval_secs, 5.0);
        assert!(config.manual_refresh_only);
        assert!(draft.set_system_status_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"show_cpu":"opaque","custom":42}));
    }

    #[test]
    fn dashboard_clipboard_snippets_materializes_and_preserves_exact_settings() {
        use ClipboardSnippetsProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let source = br#"{"slots":[{"widget":"clipboard_snippets","row":0,"col":0},{"widget":"clipboard_snippets","row":1,"col":0,"settings":null},{"widget":"clipboard_snippets","row":2,"col":0,"settings":{"opaque":[1,2]}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        for (index, show) in [(0, true), (1, true), (2, false)] {
            let (token, expected) = (draft.slots()[index].token, draft.slots()[index].slot.clone());
            assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::Materialize).unwrap());
            assert_eq!(draft.slots()[index].slot.settings["clipboard_count"], 5);
            assert_eq!(draft.slots()[index].slot.settings["snippet_count"], 3);
            assert_eq!(draft.slots()[index].slot.settings["show_system"], show);
        }
        let sibling_raw = draft.slots()[1].raw.raw().unwrap();
        let (token, expected) = (draft.slots()[2].token, draft.slots()[2].slot.clone());
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::ClipboardCount(0)).is_err());
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::SnippetCount(51)).is_err());
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::SnippetCount(0)).unwrap());
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::Reset).is_err());
        let expected = draft.slots()[2].slot.clone();
        assert_eq!(expected.settings["opaque"], serde_json::json!([1,2]));
        assert_eq!(expected.settings["snippet_count"], 0);
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::ShowSystem(true)).unwrap());
        let expected = draft.slots()[2].slot.clone();
        assert_eq!(expected.settings["show_system"], true);
        assert!(draft.set_clipboard_snippets_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[2].slot.settings, serde_json::json!({"clipboard_count":5,"snippet_count":3,"show_system":true}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling_raw.get());
        draft.save(|| true).unwrap();
    }

    #[test]
    fn dashboard_clipboard_recent_count_edits_and_resets_only_the_exact_slot() {
        use ClipboardRecentProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let source = br#"{"root_opaque":{"keep":[1, 2]},"slots":[
            {"id":"primary","widget":"clipboard_recent","row":0,"col":0,"settings":{"count":6,"opaque":{"keep":[1, 2]}}},
            ["array-sibling","clipboard_recent",1,0,1,1,{"count":14,"neighbor":true}],
            {"widget":"timers","row":2,"col":0,"settings":{"count":3,"sibling":true}}
        ]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[0].token;
        let other_recent = draft.slots()[1].token;
        let timer = draft.slots()[2].token;
        let sibling_raw = draft.slots()[1].raw.raw().unwrap();
        let timer_slot = draft.slots()[2].slot.clone();
        let initial_file = std::fs::read_to_string(&path).unwrap();

        let stale = draft.slots()[0].slot.clone();
        assert!(draft
            .set_clipboard_recent_property(other_recent, &stale, Prop::Count(10))
            .is_err());
        assert!(draft
            .set_clipboard_recent_property(timer, &timer_slot, Prop::Count(10))
            .is_err());
        for invalid in [0, 51] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft
                .set_clipboard_recent_property(selected, &expected, Prop::Count(invalid))
                .is_err());
        }

        assert!(draft
            .set_clipboard_recent_property(selected, &stale, Prop::Count(1))
            .unwrap());
        assert!(draft
            .set_clipboard_recent_property(selected, &stale, Prop::Count(20))
            .is_err());
        let live = draft.slots()[0].slot.clone();
        assert!(draft
            .set_clipboard_recent_property(selected, &live, Prop::Count(50))
            .unwrap());
        let live = draft.slots()[0].slot.clone();
        assert!(!draft
            .set_clipboard_recent_property(selected, &live, Prop::Count(50))
            .unwrap());
        assert_eq!(
            draft.slots()[0].slot.settings["opaque"],
            serde_json::json!({"keep":[1, 2]})
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial_file);

        draft.save(|| true).unwrap();
        let count_saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(count_saved["slots"][0]["settings"]["count"], 50);
        assert_eq!(
            count_saved["slots"][0]["settings"]["opaque"],
            serde_json::json!({"keep":[1, 2]})
        );
        assert_eq!(count_saved["slots"][1][6]["count"], 14);
        assert_eq!(
            count_saved["slots"][1][6]["neighbor"],
            serde_json::json!(true)
        );

        let expected = draft.slots()[0].slot.clone();
        assert!(draft
            .set_clipboard_recent_property(selected, &expected, Prop::Reset)
            .unwrap());
        assert_eq!(
            draft.slots()[0].slot.settings,
            serde_json::json!({"count": 6})
        );
        assert_eq!(draft.slots()[1].slot.settings["count"], 14);
        assert_eq!(draft.slots()[2].slot, timer_slot);
        assert_eq!(
            draft.slots()[1].raw.raw().unwrap().get(),
            sibling_raw.get()
        );

        draft.save(|| true).unwrap();
        let saved_text = std::fs::read_to_string(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&saved_text).unwrap();
        assert_eq!(saved["root_opaque"], serde_json::json!({"keep":[1, 2]}));
        assert_eq!(saved["slots"][0]["settings"], serde_json::json!({"count": 6}));
        assert_eq!(
            saved["slots"][1][6],
            serde_json::json!({"count": 14, "neighbor": true})
        );
        assert_eq!(
            saved["slots"][2]["settings"],
            serde_json::json!({"count": 3, "sibling": true})
        );
    }

    #[test]
    fn dashboard_clipboard_recent_count_materializes_defaults_and_reset_repairs_invalid_settings() {
        use ClipboardRecentProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let source = br#"{"slots":[
            {"widget":"clipboard_recent","row":0,"col":0},
            {"widget":"clipboard_recent","row":1,"col":0,"settings":null},
            {"widget":"clipboard_recent","row":2,"col":0,"settings":{"opaque":{"keep":[1, 2]}}},
            {"widget":"clipboard_recent","row":3,"col":0,"settings":{"count":"invalid","opaque":true}},
            {"widget":"clipboard_recent","row":4,"col":0,"settings":{"count":6,"count":6}}
        ]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();

        for index in 0..3 {
            let token = draft.slots()[index].token;
            let expected = draft.slots()[index].slot.clone();
            assert!(draft
                .set_clipboard_recent_property(token, &expected, Prop::Materialize)
                .unwrap());
            assert_eq!(draft.slots()[index].slot.settings["count"], 6);
            let materialized = draft.slots()[index].slot.clone();
            assert!(!draft
                .set_clipboard_recent_property(token, &materialized, Prop::Materialize)
                .unwrap());
        }
        assert_eq!(
            draft.slots()[2].slot.settings["opaque"],
            serde_json::json!({"keep":[1, 2]})
        );

        for index in [3, 4] {
            let token = draft.slots()[index].token;
            let expected = draft.slots()[index].slot.clone();
            assert!(draft.clipboard_recent_config(token).is_err());
            assert!(draft
                .set_clipboard_recent_property(token, &expected, Prop::Count(7))
                .is_err());
            assert!(draft
                .set_clipboard_recent_property(token, &expected, Prop::Reset)
                .unwrap());
            assert_eq!(draft.slots()[index].slot.settings, serde_json::json!({"count": 6}));
        }
    }

    #[test]
    fn dashboard_clipboard_recent_materialize_clamps_loaded_counts_to_stock_range() {
        use ClipboardRecentProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let source = br#"{"slots":[
            {"widget":"clipboard_recent","row":0,"col":0,"settings":{"count":0,"opaque":"low"}},
            {"widget":"clipboard_recent","row":1,"col":0,"settings":{"count":51,"opaque":"high"}}
        ]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        for (index, expected_count) in [(0usize, 1usize), (1, 50)] {
            let token = draft.slots()[index].token;
            let expected = draft.slots()[index].slot.clone();
            assert!(draft
                .set_clipboard_recent_property(token, &expected, Prop::Materialize)
                .unwrap());
            assert_eq!(
                draft.clipboard_recent_config(token).unwrap().count,
                expected_count
            );
            let expected_opaque = if index == 0 {
                serde_json::json!("low")
            } else {
                serde_json::json!("high")
            };
            assert_eq!(
                draft.slots()[index].slot.settings["opaque"],
                expected_opaque
            );
        }
        draft.save(|| true).unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["slots"][0]["settings"]["count"], 1);
        assert_eq!(saved["slots"][1]["settings"]["count"], 50);
    }

    use crate::dashboard::widgets::{NoteOpenMode, PinnedLayout, TodoSort, TodoStatusFilter, WidgetRegistry};
    use crate::dashboard::config::GridConfig;
    use crate::dashboard::placement::{Placement, PlacementError, PlacementOutcome, SplitDirection};

    #[test]
    fn dashboard_inline_placement_materializes_only_its_checked_fallback_id() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"slots":[{"widget":"timers","row":0,"col":0},{"widget":"weather_site","row":0,"col":0,"settings":{"keep":7}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let (token, expected) = (draft.slots()[1].token, draft.slots()[1].slot.clone());
        let original = Placement::from(&expected);
        assert!(!draft.place_inline_numeric(token, &expected, "slot-1", original, false, &registry).unwrap().changed());
        assert!(draft.slots()[1].slot.id.is_none());
        let proposed = Placement { row: 2, ..original };
        assert!(draft.place_inline_numeric(token, &expected, "slot-0", proposed, false, &registry).is_err());
        assert!(draft.place_inline_numeric(token, &expected, "slot-1", proposed, false, &registry).unwrap().changed());
        assert_eq!(draft.slots()[1].slot.id.as_deref(), Some("slot-1"));
        assert_eq!(draft.slots()[1].slot.settings, serde_json::json!({"keep": 7}));
        assert!(draft.slots()[0].slot.id.is_none());
        draft.save(|| true).unwrap();
    }

    #[::core::prelude::v1::test]
    fn layouts_settings_preserve_unknown_and_reject_stale_slot() {
        use super::LayoutsProperty as Prop;
        use crate::dashboard::widgets::{LayoutsConfig, RefreshMode};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"layouts","row":0,"col":0,"settings":{"custom":[1,2]}},
            {"widget":"layouts","row":1,"col":0,"settings":{"other":true}}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let expected = draft.slots()[0].slot.clone();
        let defaults: LayoutsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(defaults.refresh_interval_secs, 30.0);
        assert!(defaults.show_health_indicator && !defaults.autosave_on_change);
        assert!(draft.set_layouts_property(token, &expected, Prop::Interval(f32::NAN)).is_err());
        assert!(draft.set_layouts_property(token, &expected, Prop::Mode(RefreshMode::Throttled)).unwrap());
        assert!(draft.set_layouts_property(token, &expected, Prop::Reset).is_err());
        for prop in [Prop::Interval(2.0), Prop::Throttle(8.0), Prop::Health(false), Prop::Autosave(true), Prop::Reset] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_layouts_property(token, &expected, prop).unwrap());
        }
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"custom":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
    }

    #[::core::prelude::v1::test]
    fn system_actions_refresh_edits_preserve_opaque_and_siblings() {
        use super::SystemActionsProperty as Prop;
        use crate::dashboard::widgets::{RefreshMode, SystemConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"widget":"system","row":0,"col":0,"settings":{"show_cpu":"opaque","custom":[1,2]}},
            {"widget":"system_status","row":1,"col":0,"settings":null}
        ]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].raw.raw().unwrap();
        let expected = draft.slots()[0].slot.clone();
        let default: SystemConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(default.refresh_interval_secs, 30.0);
        assert!(draft.set_system_actions_property(token, &expected, Prop::Interval(f32::NAN)).is_err());
        assert!(draft.set_system_actions_property(token, &expected, Prop::Throttle(301.0)).is_err());
        assert!(draft.set_system_actions_property(token, &expected, Prop::Mode(RefreshMode::Throttled)).unwrap());
        assert!(draft.set_system_actions_property(token, &expected, Prop::Reset).is_err());
        for property in [Prop::Interval(2.5), Prop::Throttle(8.0), Prop::ManualOnly(true)] {
            let expected = draft.slots()[0].slot.clone();
            assert!(draft.set_system_actions_property(token, &expected, property).unwrap());
        }
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_system_actions_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"show_cpu":"opaque","custom":[1,2]}));
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
        draft.save(|| true).unwrap();
    }

    #[::core::prelude::v1::test]
    fn scratchpad_properties_preserve_unknown_fields_and_reject_stale_slot() {
        use super::ScratchpadProperty as Prop;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"widget":"scratchpad","row":0,"col":0,"settings":{"opaque":42}}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_scratchpad_property(token, &expected, Prop::Debounce(f32::NAN)).is_err());
        assert!(draft.set_scratchpad_property(token, &expected, Prop::Path("nested/pad.json".into())).unwrap());
        assert!(draft.set_scratchpad_property(token, &expected, Prop::Debounce(0.2)).is_err());
        assert_eq!(draft.slots()[0].slot.settings["opaque"], 42);
        let current = draft.slots()[0].slot.clone();
        assert!(draft.set_scratchpad_property(token, &current, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings["opaque"], 42);
    }

    #[::core::prelude::v1::test]
    fn dashboard_timers_properties_materialize_edit_and_reset_exact_slot() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"slots":[{"widget":"timers","row":0,"col":0},{"widget":"timers","row":0,"col":1,"settings":null},{"widget":"timers","row":2,"col":0,"settings":{"opaque":[1,2]}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        for (index, show) in [(0, true), (1, true), (2, false)] {
            let (token, expected) = (draft.slots()[index].token, draft.slots()[index].slot.clone());
            assert!(draft.set_timers_property(token, &expected, TimersProperty::Materialize).unwrap());
            assert_eq!(draft.slots()[index].slot.settings["count"], 5);
            assert_eq!(draft.slots()[index].slot.settings["show_completed_recently"], show);
        }
        let (token, expected) = (draft.slots()[2].token, draft.slots()[2].slot.clone());
        assert!(draft.set_timers_property(token, &expected, TimersProperty::Count(21)).is_err());
        assert!(draft.set_timers_property(token, &expected, TimersProperty::Count(12)).unwrap());
        assert!(draft.set_timers_property(token, &expected, TimersProperty::Reset).is_err());
        let expected = draft.slots()[2].slot.clone();
        assert_eq!(expected.settings["opaque"], serde_json::json!([1,2]));
        let sibling = draft.slots()[0].slot.clone();
        assert!(draft.set_timers_property(token, &expected, TimersProperty::Reset).unwrap());
        assert_eq!(draft.slots()[2].slot.settings, serde_json::json!({"count":5,"show_completed_recently":true}));
        assert_eq!(draft.slots()[0].slot, sibling);
        draft.save(|| true).unwrap();
    }

    #[test]
    fn dashboard_quick_tools_properties_keep_defaults_legacy_rows_and_opaque_settings() {
        use QuickToolsProperty as Prop;
        use crate::dashboard::widgets::{QuickToolEntry, QuickToolsConfig};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"opaque":{"keep":true},"slots":[{"widget":"quick_tools","row":0,"col":0},{"widget":"quick_tools","row":1,"col":0,"settings":{"queries":["duplicate",{"query":"duplicate","auto_submit":true},""],"preferred_columns":3,"visible_rows":2,"opaque":[1,2]}},{"widget":"timers","row":2,"col":0,"settings":{"count":7,"keep":"sibling"}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();

        let default_token = draft.slots()[0].token;
        let default_slot = draft.slots()[0].slot.clone();
        let default_config = QuickToolsConfig::default();
        assert!(default_slot.settings.is_null());
        assert!(!draft.set_quick_tools_property(default_token, &default_slot, Prop::PreferredColumns(default_config.preferred_columns)).unwrap());
        assert!(draft.slots()[0].slot.settings.is_null());
        assert!(draft.set_quick_tools_property(default_token, &default_slot, Prop::PreferredColumns(0)).is_err());
        assert!(draft.set_quick_tools_property(default_token, &default_slot, Prop::VisibleRows(13)).is_err());
        assert!(draft.set_quick_tools_property(default_token, &default_slot, Prop::PreferredColumns(8)).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"preferred_columns":8}));
        let stale_slot = default_slot;
        assert!(draft.set_quick_tools_property(default_token, &stale_slot, Prop::VisibleRows(4)).is_err());

        let token = draft.slots()[1].token;
        let expected = draft.slots()[1].slot.clone();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::PreferredColumns(4)).unwrap());
        let expected = draft.slots()[1].slot.clone();
        assert!(expected.settings["queries"][0].is_string());
        assert_eq!(expected.settings["queries"][2], "");
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.queries[0], QuickToolEntry { query: "duplicate".into(), auto_submit: false });
        assert_eq!(config.queries[1], QuickToolEntry { query: "duplicate".into(), auto_submit: true });
        assert_eq!(config.queries[2], QuickToolEntry { query: String::new(), auto_submit: false });
        assert!(draft.set_quick_tools_property(token, &expected, Prop::MoveDown {
            index: 0,
            expected: config.queries[1].clone(),
        }).is_err());
        assert!(draft.set_quick_tools_property(token, &expected, Prop::MoveDown {
            index: 0,
            expected: config.queries[0].clone(),
        }).unwrap());
        let expected = draft.slots()[1].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::ReplaceQuery {
            index: 0,
            expected: config.queries[0].clone(),
            query: "moved duplicate".into(),
        }).unwrap());
        let expected = draft.slots()[1].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.queries[0].query, "moved duplicate");
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Remove {
            index: 1,
            expected: config.queries[1].clone(),
        }).unwrap());
        let expected = draft.slots()[1].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::SetAutoSubmit {
            index: 0,
            expected: config.queries[0].clone(),
            auto_submit: false,
        }).unwrap());
        let expected = draft.slots()[1].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.queries[0].auto_submit, false);
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Add).unwrap());
        let expected = draft.slots()[1].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert_eq!(config.queries.last().unwrap(), &QuickToolEntry { query: String::new(), auto_submit: false });
        assert_eq!(draft.slots()[2].slot.settings["keep"], "sibling");
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Reset).unwrap());
        let reset: QuickToolsConfig = serde_json::from_value(draft.slots()[1].slot.settings.clone()).unwrap();
        assert_eq!(reset, QuickToolsConfig::default());
        assert_eq!(draft.slots()[1].slot.settings, serde_json::to_value(QuickToolsConfig::default()).unwrap());
        draft.save(|| true).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["opaque"], serde_json::json!({"keep": true}));
        assert_eq!(saved["slots"][2]["settings"]["keep"], "sibling");
    }

    #[test]
    fn dashboard_quick_tools_materialize_selected_defaults_only_on_checked_save() {
        use QuickToolsProperty as Prop;
        use crate::dashboard::widgets::QuickToolsConfig;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"version":1,"opaque":{"keep":true},"slots":[{"id":"visited","widget":"quick_tools","row":0,"col":0,"settings":{"witness":{"owner":"selected"}}},{"id":"unvisited","widget":"quick_tools","row":0,"col":1},{"id":"timers-witness","widget":"timers","row":1,"col":0,"settings":{"count":6,"show_completed_recently":false,"witness":"keep-timers"}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();

        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Materialize).unwrap());
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Materialize).is_err());

        let materialized = draft.slots()[0].slot.settings.clone();
        let mut expected_settings = serde_json::to_value(QuickToolsConfig::default()).unwrap();
        expected_settings["witness"] = serde_json::json!({"owner":"selected"});
        assert_eq!(materialized, expected_settings);
        assert!(draft.slots()[1].slot.settings.is_null());
        assert_eq!(std::fs::read(&path).unwrap(), source.to_vec());

        let expected = draft.slots()[0].slot.clone();
        assert!(!draft.set_quick_tools_property(token, &expected, Prop::Materialize).unwrap());
        draft.save(|| true).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["opaque"], serde_json::json!({"keep":true}));
        assert_eq!(saved["slots"][0]["settings"], expected_settings);
        assert!(!saved["slots"][1].as_object().unwrap().contains_key("settings"));
        assert_eq!(saved["slots"][2]["settings"], serde_json::json!({
            "count":6,
            "show_completed_recently":false,
            "witness":"keep-timers"
        }));
    }

    #[test]
    fn dashboard_quick_tools_materialize_preserves_custom_values_and_legacy_rows() {
        use QuickToolsProperty as Prop;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"slots":[{"id":"custom","widget":"quick_tools","row":0,"col":0,"settings":{"queries":["legacy query",{"query":"custom","auto_submit":true,"vendor":{"keep":7}}],"preferred_columns":5,"witness":[1,2]}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();

        assert!(draft.set_quick_tools_property(token, &expected, Prop::Materialize).unwrap());
        let settings = draft.slots()[0].slot.settings.clone();
        assert_eq!(settings["queries"], serde_json::json!([
            "legacy query",
            {"query":"custom","auto_submit":true,"vendor":{"keep":7}}
        ]));
        assert_eq!(settings["preferred_columns"], 5);
        assert_eq!(settings["visible_rows"], 2);
        assert_eq!(settings["witness"], serde_json::json!([1,2]));
        draft.save(|| true).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["slots"][0]["settings"]["queries"], settings["queries"]);
        assert_eq!(saved["slots"][0]["settings"]["preferred_columns"], 5);
        assert_eq!(saved["slots"][0]["settings"]["visible_rows"], 2);
        assert_eq!(saved["slots"][0]["settings"]["witness"], serde_json::json!([1,2]));
    }

    #[test]
    fn dashboard_quick_tools_reset_recovers_invalid_selected_settings() {
        use QuickToolsProperty as Prop;
        use crate::dashboard::widgets::QuickToolsConfig;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"slots":[{"widget":"quick_tools","row":0,"col":0,"settings":[1,2]},{"widget":"timers","row":1,"col":0,"settings":{"keep":true}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Materialize).is_err());
        assert_eq!(draft.slots()[0].slot, expected);
        assert!(draft.set_quick_tools_property(token, &expected, Prop::PreferredColumns(4)).is_err());
        assert!(draft.set_quick_tools_property(token, &expected, Prop::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::to_value(QuickToolsConfig::default()).unwrap());
        assert_eq!(draft.slots()[1].slot.settings, serde_json::json!({"keep": true}));
        draft.save(|| true).unwrap();
    }

    #[test]
    fn dashboard_quick_tools_row_edits_preserve_opaque_and_legacy_rows() {
        use QuickToolsProperty as Prop;
        use crate::dashboard::widgets::{QuickToolEntry, QuickToolsConfig};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"slots":[{"widget":"quick_tools","row":0,"col":0,"settings":{"queries":[{"query":"move me","auto_submit":false,"opaque_row":{"keep":[1,2]}},"legacy untouched",{"query":"last","vendor":"kept"}]}}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();

        assert!(draft.set_quick_tools_property(token, &expected, Prop::MoveDown {
            index: 0,
            expected: config.queries[0].clone(),
        }).unwrap());
        let expected = draft.slots()[0].slot.clone();
        assert_eq!(expected.settings["queries"][0], "legacy untouched");
        assert_eq!(expected.settings["queries"][1]["opaque_row"], serde_json::json!({"keep": [1, 2]}));
        assert_eq!(expected.settings["queries"][2]["vendor"], "kept");
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::ReplaceQuery {
            index: 1,
            expected: config.queries[1].clone(),
            query: "edited".into(),
        }).unwrap());
        let expected = draft.slots()[0].slot.clone();
        assert_eq!(expected.settings["queries"][0], "legacy untouched");
        assert_eq!(expected.settings["queries"][1]["query"], "edited");
        assert_eq!(expected.settings["queries"][1]["opaque_row"], serde_json::json!({"keep": [1, 2]}));
        let config: QuickToolsConfig = serde_json::from_value(expected.settings.clone()).unwrap();
        assert!(draft.set_quick_tools_property(token, &expected, Prop::SetAutoSubmit {
            index: 1,
            expected: config.queries[1].clone(),
            auto_submit: true,
        }).unwrap());
        let expected = draft.slots()[0].slot.clone();
        assert_eq!(expected.settings["queries"][0], "legacy untouched");
        assert_eq!(expected.settings["queries"][1]["auto_submit"], true);
        assert_eq!(expected.settings["queries"][1]["opaque_row"], serde_json::json!({"keep": [1, 2]}));
        draft.save(|| true).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["slots"][0]["settings"]["queries"][0], "legacy untouched");
        assert_eq!(saved["slots"][0]["settings"]["queries"][1]["opaque_row"], serde_json::json!({"keep": [1, 2]}));
    }

    #[test]
    fn dashboard_normalization_warnings_preserve_unknown_slots_and_separate_save_conflicts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = r#"{"grid":{"rows":2,"cols":2},"slots":[
            {"id":"anchor","widget":"timers","row":0,"col":0,"opaque":1},
            {"id":"repair","widget":"quick_tools","row":0,"col":0,"opaque":2},
            {"widget":"unavailable","row":1,"col":1}
        ]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let anchor = draft.slots()[0].token;
        let repair = draft.slots()[1].token;
        let origin = Placement::from(&draft.slots()[1].slot);
        assert_eq!(draft.normalization_warnings(&registry), [
            "slot 'repair' overlaps another slot at row 0, col 0",
            "dropping unknown widget 'unavailable'",
        ]);
        assert_eq!(draft.placement_problems(32), [DashboardPlacementProblem::Overlap {
            first: anchor, second: repair, row: 0, col: 0,
        }]);
        assert!(draft.place_nearest(repair, origin).unwrap().changed());
        assert_eq!(Placement::from(&draft.slots()[0].slot), origin);
        assert_eq!(Placement::from(&draft.slots()[1].slot), Placement { col: 1, ..origin });
        assert!(draft.placement_problems(32).is_empty());
        assert_eq!(draft.normalization_warnings(&registry), ["dropping unknown widget 'unavailable'"]);
        assert!(!draft.place_nearest(anchor, origin).unwrap().changed());
        assert_eq!(draft.slots()[2].slot.widget, "unavailable");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
    }

    #[test]
    fn dashboard_stock_add_preserves_raw_clean_save_and_requires_overlap_repair() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"grid":{"rows":3,"cols":3},"opaque":{"keep":true},"slots":[{"id":"Origin","widget":"timers","row":0,"col":0,"extra":[9]}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let origin = draft.slots()[0].token;
        draft.save(|| true).unwrap();
        let clean = std::fs::read(&path).unwrap();
        let data = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();
        assert_eq!(data(&clean), data(source));
        let added = draft.add_default_slot().unwrap();
        assert_ne!(origin, added);
        assert_eq!(draft.slots()[0].token, origin);
        assert_eq!(draft.placement_problems(32), [DashboardPlacementProblem::Overlap {
            first: origin, second: added, row: 0, col: 0,
        }]);
        assert!(matches!(draft.save(|| true), Err(SaveError::Invalid(_))));
        assert_eq!(std::fs::read(&path).unwrap(), clean);
        let expected = Placement::from(&draft.slots()[1].slot);
        assert_eq!(expected, Placement { row: 0, col: 0, row_span: 1, col_span: 1 });
        assert!(draft.place_nearest(added, expected).unwrap().changed());
        draft.save(|| true).unwrap();
        let saved = data(&std::fs::read(&path).unwrap());
        let stock = &saved["slots"][1];
        assert_eq!(stock["widget"], "weather_site");
        assert!(stock.get("id").is_some_and(serde_json::Value::is_null));
        assert_eq!(stock["settings"], serde_json::json!({}));
        assert_eq!(stock["overflow"], "scroll");
        assert_eq!(saved["slots"][0], data(source)["slots"][0]);
        assert_eq!(saved["opaque"], data(source)["opaque"]);
    }

    #[test]
    fn dashboard_repeated_add_requires_removing_excess_before_strict_repair() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let source = br#"{"grid":{"rows":3,"cols":3},"slots":[{"widget":"timers","row":0,"col":0}]}"#;
        std::fs::write(&path, source).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let origin = draft.slots()[0].token;
        let first = draft.add_default_slot().unwrap();
        let second = draft.add_default_slot().unwrap();
        let original = Placement::from(&draft.slots()[1].slot);
        let registry = WidgetRegistry::with_defaults();
        assert_eq!(draft.placement_problems(32).len(), 3);
        assert_eq!(
            draft.place_nearest(second, original).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::InvalidNeighbors),
        );
        assert_eq!(
            draft.place_checked(second, original, original, true, &registry).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::InvalidNeighbors),
        );

        let proposed = Placement { col: 2, ..original };
        assert!(draft.place_checked(second, original, proposed, false, &registry)
            .unwrap_err().to_string().contains("overlaps"));
        assert_eq!(Placement::from(&draft.slots()[2].slot), original);
        draft.remove(second).unwrap();
        assert_eq!(draft.placement_problems(32), [DashboardPlacementProblem::Overlap {
            first: origin, second: first, row: 0, col: 0,
        }]);
        assert!(matches!(draft.save(|| true), Err(SaveError::Invalid(_))));
        assert_eq!(std::fs::read(&path).unwrap(), source);
        assert!(draft.place_checked(first, original, Placement { row: 1, ..original }, false, &registry)
            .unwrap().changed());
        assert!(draft.placement_problems(32).is_empty());
        let third = draft.add_default_slot().unwrap();
        assert_eq!(draft.place_checked(third, original, original, true, &registry).unwrap(),
            PlacementOutcome::Snapped { changed: true });
        assert!(draft.placement_problems(32).is_empty());
        draft.save(|| true).unwrap();
    }

    #[test]
    fn dashboard_durable_baseline_receipt_ignores_unsaved_draft_but_refuses_old_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let baseline = draft.durable_baseline();
        assert!(baseline.is_current().unwrap());
        let token = draft.slots()[0].token;
        draft.set_placement(token, 1, 0, 1, 1).unwrap();
        assert!(baseline.is_current().unwrap());
        draft.save(|| true).unwrap();
        assert!(!baseline.is_current().unwrap());
        assert!(draft.durable_baseline().is_current().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!draft.durable_baseline().is_current().unwrap());
    }

    #[test]
    fn dashboard_checked_placement_keeps_identity_spans_and_raw_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let sibling = r#"{"id":"blocker","widget":"recent_commands","row":1,"col":1,"opaque":[2, 3]}"#;
        let initial = format!(r#"{{"slots":[["selected","timers",1,1,1,2,{{"opaque": [1, 2]}}],{sibling}]}}"#);
        std::fs::write(&path, &initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let sibling_token = draft.slots()[1].token;
        let original = Placement::from(&draft.slots()[0].slot);
        let registry = WidgetRegistry::with_defaults();
        assert_eq!(draft.place_nearest(token, original).unwrap(), PlacementOutcome::Placed { changed: true });
        let nearest = Placement { row: 0, ..original };
        assert_eq!(Placement::from(&draft.slots()[0].slot), nearest);
        assert_eq!(
            draft.place_checked(token, nearest, original, true, &registry).unwrap(),
            PlacementOutcome::Snapped { changed: false },
        );
        assert_eq!(
            draft.place_checked(token, original, nearest, true, &registry).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::SlotChanged),
        );
        assert_eq!(draft.slots()[0].token, token);
        assert_eq!(draft.slots()[1].token, sibling_token);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(sibling));
        assert!(saved.contains(r#"{"opaque": [1, 2]}"#));
    }

    #[test]
    fn dashboard_checked_placement_rolls_back_no_fit_and_invalid_neighbors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = r#"{"grid":{"rows":2,"cols":2},"slots":[{"widget":"timers","row":0,"col":0,"row_span":2,"col_span":2},["blocker","recent_commands",1,1,1,1,{"opaque":[1, 2]}]]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[0].token;
        let neighbor = draft.slots()[1].token;
        let original = Placement::from(&draft.slots()[0].slot);
        let raw_before = draft.slots()[0].raw.raw().unwrap().get().to_owned();
        let registry = WidgetRegistry::with_defaults();
        for attempt in [draft.place_nearest(selected, original), draft.place_checked(selected, original, original, true, &registry)] {
            assert_eq!(attempt.unwrap_err().downcast_ref::<PlacementError>(), Some(&PlacementError::NoSpace));
        }
        assert!(!draft.slots_changed);
        assert!(!draft.slots()[0].placement_changed);
        draft.set_placement(neighbor, 1, 1, 2, 1).unwrap();
        let raw_neighbor = draft.slots()[1].raw.raw().unwrap().get().to_owned();
        assert_eq!(
            draft.place_nearest(selected, original).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::InvalidNeighbors),
        );
        assert_eq!(draft.slots()[0].raw.raw().unwrap().get(), raw_before);
        assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), raw_neighbor);
        assert!(!draft.slots()[0].placement_changed);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
    }

    #[test]
    fn dashboard_checked_placement_exact_checks_unknown_cells_but_normalizes_known_neighbors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = r#"{"slots":[{"widget":"timers","row":0,"col":0},{"widget":"retired_widget","row":1,"col":1,"row_span":4,"col_span":4},{"widget":"retired_widget","row":1,"col":1},{"widget":"retired_widget","row":9,"col":0}]}"#;
        let registry = WidgetRegistry::with_defaults();
        std::fs::write(&path, initial).unwrap();
        let mut unknown = DashboardDraft::load(&path).unwrap();
        let token = unknown.slots()[0].token;
        let original = Placement::from(&unknown.slots()[0].slot);
        let open_cell = Placement { col: 1, ..original };
        assert_eq!(
            unknown.place_checked(token, original, open_cell, false, &registry).unwrap(),
            PlacementOutcome::Placed { changed: true },
        );
        assert_eq!(
            unknown.place_checked(token, open_cell, Placement { row: 2, col: 2, ..open_cell }, false, &registry)
                .unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::Overlap),
        );
        assert_eq!(
            unknown.place_nearest(token, open_cell).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::InvalidNeighbors),
        );
        assert_eq!(Placement::from(&unknown.slots()[0].slot), open_cell);

        let known = initial.replace("retired_widget", "recent_commands");
        std::fs::write(&path, &known).unwrap();
        let mut known_draft = DashboardDraft::load(&path).unwrap();
        let token = known_draft.slots()[0].token;
        let error = known_draft.place_checked(token, original, open_cell, false, &registry).unwrap_err();
        assert!(error.to_string().contains("overlaps"));
        assert_eq!(
            known_draft.place_checked(token, original, open_cell, true, &registry).unwrap_err().downcast_ref::<PlacementError>(),
            Some(&PlacementError::InvalidNeighbors),
        );
        assert!(!known_draft.slots_changed);
        assert_eq!(Placement::from(&known_draft.slots()[0].slot), original);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), known);
    }

    #[test]
    fn pinned_commands_properties_scope_duplicates_add_layout_and_seed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = r#"{"slots":[["pin","pinned_commands",0,0,1,1,{"action_ids":["query:one","FAV:Legacy","query:one"],"layout":"list","opaque":{"keep": [1, 2]}}],{"widget":"pinned_commands","row":1,"col":0,"settings":{"opaque":true}},{"widget":"timers","row":2,"col":0}]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[0].token;
        let empty = draft.slots()[1].token;
        let unrelated = draft.slots()[2].token;
        assert!(draft.set_pinned_commands_property(unrelated, PinnedCommandsProperty::Add("fav:First".into())).is_err());
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Remove { index: 2, expected: "FAV:Legacy".into() }).is_err());
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Replace {
            index: 1, expected: "FAV:Legacy".into(), key: "fav:First".into(),
        }).unwrap());
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Remove { index: 2, expected: "query:one".into() }).unwrap());
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Add("fav:First".into())).unwrap());
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Layout(PinnedLayout::Grid)).unwrap());
        assert!(draft.set_pinned_commands_property(empty, PinnedCommandsProperty::Seed("fav:First".into())).unwrap());
        assert!(!draft.set_pinned_commands_property(empty, PinnedCommandsProperty::Seed("fav:Changed".into())).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{"keep": [1, 2]}"#));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["slots"][0][6]["action_ids"], serde_json::json!(["query:one", "fav:First", "fav:First"]));
        assert_eq!(saved["slots"][0][6]["layout"], "grid");
        assert_eq!(saved["slots"][1]["settings"], serde_json::json!({"action_ids":["fav:First"], "opaque":true}));
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Reset {
            first_choice: Some("fav:First".into()),
        }).unwrap());
        draft.save(|| true).unwrap();
        let reset: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(reset["slots"][0][6], serde_json::json!({"action_ids":["fav:First"], "layout":"list"}));
        assert_eq!(reset["slots"][1], saved["slots"][1]);
        assert!(draft.set_pinned_commands_property(selected, PinnedCommandsProperty::Reset {
            first_choice: None,
        }).unwrap());
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!({"action_ids":[], "layout":"list"}));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(), reset);
    }

    #[test]
    fn command_history_properties_preserve_opaque_settings_and_exact_slot() {
        use CommandHistoryProperty as Property;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        let initial = r#"{"slots":[["history","command_history",0,0,1,1,{"count":8,"show_pinned_only":false,"opaque":{"keep": [1, 2]}}],{"id":"history","widget":"command_history","row":1,"col":0,"settings":{"count":4,"show_filter":false,"sibling":true}},{"widget":"recent_commands","row":2,"col":0,"settings":{"count":3}}]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let history = draft.slots()[0].token;
        let sibling = draft.slots()[1].token;
        let other_widget = draft.slots()[2].token;

        assert!(draft
            .set_command_history_property(other_widget, Property::Count(10))
            .is_err());
        for invalid in [0, 51] {
            assert!(draft
                .set_command_history_property(history, Property::Count(invalid))
                .is_err());
        }
        assert!(draft
            .set_command_history_property(history, Property::Count(50))
            .unwrap());
        assert!(draft
            .set_command_history_property(history, Property::ShowPinnedOnly(true))
            .unwrap());
        assert!(draft
            .set_command_history_property(history, Property::ShowFilter(false))
            .unwrap());
        assert!(!draft
            .set_command_history_property(history, Property::ShowFilter(false))
            .unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        draft.save(|| true).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#"{"keep": [1, 2]}"#));
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            saved["slots"][0][6],
            serde_json::json!({
                "count": 50,
                "show_pinned_only": true,
                "show_filter": false,
                "opaque": {"keep": [1, 2]}
            })
        );
        assert_eq!(
            saved["slots"][1]["settings"],
            serde_json::json!({"count": 4, "show_filter": false, "sibling": true})
        );
        assert_eq!(saved["slots"][2]["settings"]["count"], 3);

        assert!(draft
            .set_command_history_property(history, Property::Reset)
            .unwrap());
        draft.save(|| true).unwrap();
        let reset: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            reset["slots"][0][6],
            serde_json::json!({
                "count": 8,
                "show_pinned_only": false,
                "show_filter": true
            })
        );
        assert_eq!(reset["slots"][1]["settings"], saved["slots"][1]["settings"]);
        assert_eq!(reset["slots"][2]["settings"]["count"], 3);
        assert_ne!(history, sibling);
    }

    #[test]
    fn command_history_malformed_settings_require_reset_and_reset_repairs_duplicates() {
        use CommandHistoryProperty as Property;

        let directory = tempfile::tempdir().unwrap();
        let malformed_path = directory.path().join("malformed.json");
        std::fs::write(
            &malformed_path,
            r#"{"slots":[{"widget":"command_history","row":0,"col":0,"settings":[1,2]}]}"#,
        )
        .unwrap();
        let mut malformed = DashboardDraft::load(&malformed_path).unwrap();
        let malformed_token = malformed.slots()[0].token;
        assert!(malformed
            .set_command_history_property(malformed_token, Property::Count(12))
            .is_err());
        assert!(malformed
            .set_command_history_property(malformed_token, Property::Reset)
            .unwrap());
        assert_eq!(
            malformed.slots()[0].slot.settings,
            serde_json::json!({
                "count": 8,
                "show_pinned_only": false,
                "show_filter": true
            })
        );

        let duplicate_path = directory.path().join("duplicate.json");
        std::fs::write(
            &duplicate_path,
            r#"{"slots":[{"widget":"command_history","row":0,"col":0,"settings":{"count":8,"count":8,"show_pinned_only":false,"show_filter":true}}]}"#,
        )
        .unwrap();
        let mut duplicate = DashboardDraft::load(&duplicate_path).unwrap();
        let duplicate_token = duplicate.slots()[0].token;
        assert!(
            duplicate
                .command_history_config(duplicate_token)
                .is_err()
        );
        assert!(duplicate
            .set_command_history_property(duplicate_token, Property::ShowFilter(false))
            .is_err());
        assert!(duplicate
            .set_command_history_property(duplicate_token, Property::Reset)
            .unwrap());
        duplicate.save(|| true).unwrap();
        let raw_settings = duplicate.slots()[0]
            .raw
            .get("settings", 6)
            .expect("Reset writes Command History settings");
        assert!(super::unique_object(raw_settings.get().as_bytes()).is_ok());
        let reset: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&duplicate_path).unwrap()).unwrap();
        assert_eq!(
            reset["slots"][0]["settings"],
            serde_json::json!({
                "count": 8,
                "show_pinned_only": false,
                "show_filter": true
            })
        );

        let mut reopened = DashboardDraft::load(&duplicate_path).unwrap();
        let reopened_token = reopened.slots()[0].token;
        let config = reopened.command_history_config(reopened_token).unwrap();
        assert_eq!(config.count, 8);
        assert!(!config.show_pinned_only);
        assert!(config.show_filter);
        assert!(reopened
            .set_command_history_property(reopened_token, Property::ShowFilter(false))
            .unwrap());
        reopened.save(|| true).unwrap();
        let edited: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&duplicate_path).unwrap()).unwrap();
        assert_eq!(edited["slots"][0]["settings"]["count"], 8);
        assert_eq!(edited["slots"][0]["settings"]["show_pinned_only"], false);
        assert_eq!(edited["slots"][0]["settings"]["show_filter"], false);
    }

    #[test]
    fn recent_commands_properties_preserve_raw_counts_opaque_fields_and_exact_slot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let initial = r#"{"slots":[["commands","recent_commands",0,0,1,1,{"count":0,"fixture_opaque":{"keep": [1, 2]}}],{"widget":"recent_commands","row":1,"col":0,"settings":{"count":51}},{"widget":"timers","row":2,"col":0}]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[0].token;
        let same_widget = draft.slots()[1].token;
        let wrong = draft.slots()[2].token;
        let mut grid = draft.grid().clone();
        grid.rows += 1;
        draft.set_grid(grid);
        draft.save(|| true).unwrap();
        let after_unrelated_save = std::fs::read_to_string(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&after_unrelated_save).unwrap();
        assert_eq!(saved["slots"][0][6]["count"], 0);
        assert_eq!(saved["slots"][1]["settings"]["count"], 51);

        for invalid in [0, 51] {
            assert!(draft.set_recent_commands_property(selected, RecentCommandsProperty::Count(invalid)).is_err());
        }
        assert!(draft.set_recent_commands_property(wrong, RecentCommandsProperty::Count(2)).is_err());
        assert!(draft.set_recent_commands_property(selected, RecentCommandsProperty::Count(2)).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after_unrelated_save);
        draft.save(|| true).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(text.contains(r#"{"keep": [1, 2]}"#));
        assert_eq!(saved["slots"][0][6]["count"], 2);
        assert_eq!(saved["slots"][1]["settings"]["count"], 51);
        assert!(draft.set_recent_commands_property(same_widget, RecentCommandsProperty::Reset).unwrap());
        draft.save(|| true).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["slots"][0][6]["count"], 2);
        assert_eq!(saved["slots"][1]["settings"]["count"], 5);
    }

    #[test]
    fn frequent_commands_properties_preserve_unknown_data_validate_and_reset_exact_slot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let initial = r#"{"slots":[["frequent-a","frequent_commands",0,0,1,1,{"count":5,"opaque":{"keep":[1,2]}}],{"widget":"frequent_commands","row":1,"col":0,"settings":{"count":7,"sibling":true}},{"widget":"recent_commands","row":2,"col":0,"settings":{"count":4}}]}"#;
        std::fs::write(&path, initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[0].token;
        let sibling = draft.slots()[1].token;
        let other_widget = draft.slots()[2].token;

        assert!(draft.set_frequent_commands_property(other_widget, FrequentCommandsProperty::Count(2)).is_err());
        for invalid in [0, 51] {
            assert!(draft.set_frequent_commands_property(selected, FrequentCommandsProperty::Count(invalid)).is_err());
        }
        for count in [1, 50] {
            assert!(draft.set_frequent_commands_property(selected, FrequentCommandsProperty::Count(count)).unwrap());
            draft.save(|| true).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(value["slots"][0][6]["count"], count);
            assert_eq!(value["slots"][0][6]["opaque"], serde_json::json!({"keep":[1,2]}));
            assert_eq!(value["slots"][1]["settings"], serde_json::json!({"count":7,"sibling":true}));
            assert_eq!(value["slots"][2]["settings"]["count"], 4);
        }

        assert!(draft.set_frequent_commands_property(sibling, FrequentCommandsProperty::Reset).unwrap());
        draft.save(|| true).unwrap();
        let reset: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(reset["slots"][0][6], serde_json::json!({"count":50,"opaque":{"keep":[1,2]}}));
        assert_eq!(reset["slots"][1]["settings"], serde_json::json!({"count":5}));
        assert_eq!(reset["slots"][2]["settings"]["count"], 4);

        for (index, settings, changed) in [
            (0, None, true),
            (1, Some("null"), true),
            (2, Some("{}"), true),
            (3, Some(r#"{"count":5}"#), false),
        ] {
            let one = dir.path().join(format!("reset-{index}.json"));
            let source = match settings {
                None => r#"{"slots":[{"widget":"frequent_commands","row":0,"col":0}]}"#.to_owned(),
                Some(settings) => format!(r#"{{"slots":[{{"widget":"frequent_commands","row":0,"col":0,"settings":{settings}}}]}}"#),
            };
            std::fs::write(&one, source).unwrap();
            let mut candidate = DashboardDraft::load(&one).unwrap();
            let token = candidate.slots()[0].token;
            assert_eq!(candidate.set_frequent_commands_property(token, FrequentCommandsProperty::Reset).unwrap(), changed);
            assert_eq!(candidate.slots()[0].slot.settings, serde_json::json!({"count":5}));
        }

        let stale_path = dir.path().join("stale.json");
        std::fs::write(&stale_path, r#"{"slots":[{"widget":"frequent_commands","row":0,"col":0}]}"#).unwrap();
        let mut stale = DashboardDraft::load(&stale_path).unwrap();
        let removed = stale.slots()[0].token;
        stale.remove(removed).unwrap();
        stale.add_default_slot().unwrap();
        assert!(stale.set_frequent_commands_property(removed, FrequentCommandsProperty::Count(2)).is_err());
    }

    #[test]
    fn todo_focus_properties_preserve_unknown_fields_and_exact_slot() {
        use crate::dashboard::checked_editor::TodoFocusProperty;
        use crate::dashboard::widgets::TodoFocusStatusFilter;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let sibling = r#"[null,"todo_focus",1,0,1,1,{"other":true}]"#;
        let original = format!(r#"{{"slots":[[null,"todo_focus",0,0,1,1,{{"show_done":true,"opaque":{{ "x": [1,2] }}}}],{sibling}]}}"#);
        std::fs::write(&path, &original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let first = draft.slots()[0].token;
        let second = draft.slots()[1].token;
        assert!(draft.set_todo_focus_property(first, TodoFocusProperty::Status(TodoFocusStatusFilter::Open)).unwrap());
        assert!(draft.set_todo_focus_property(first, TodoFocusProperty::FilterTags(" home, , work ".into())).unwrap());
        assert_eq!(draft.slots()[0].slot.settings["filter_tags"], serde_json::json!(["home", "work"]));
        assert_eq!(draft.slots()[0].slot.settings["show_done"], false);
        assert!(draft.set_todo_focus_property(first, TodoFocusProperty::MinimumPriority(255)).unwrap());
        assert!(draft.set_todo_focus_property(first, TodoFocusProperty::Reset).unwrap());
        assert_eq!(draft.slots()[0].slot.settings["query"], "todo");
        assert!(draft.set_todo_property(second, super::TodoProperty::Reset).is_err());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "x": [1,2] }"#));
        assert!(saved.contains(sibling));
    }

    #[test]
    fn todo_properties_scope_edits_and_reset_to_the_exact_slot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let sibling = r#"{"widget":"timers", "row":1,"col":1,"opaque":[1, 2]}"#;
        let initial = format!(
            r#"{{"slots":[["todo","todo",0,0,1,1,{{"opaque":{{ "x": [1,2] }},"count":2,"filter_tags":["home"],"show_done":true}}],{sibling}]}}"#
        );
        std::fs::write(&path, &initial).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let wrong = draft.slots()[1].token;
        assert!(draft.set_todo_property(wrong, TodoProperty::Count(3)).is_err());
        assert!(draft.set_todo_property(token, TodoProperty::Count(51)).is_err());
        assert!(draft.set_todo_property(token, TodoProperty::Count(3)).unwrap());
        assert!(draft.set_todo_property(token, TodoProperty::Status(TodoStatusFilter::Done)).unwrap());
        assert!(draft.set_todo_property(token, TodoProperty::Sort(TodoSort::Created)).unwrap());
        assert!(draft.set_todo_property(token, TodoProperty::Query("todo list".into())).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
        draft.save(|| true).unwrap();
        let edited: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(edited["slots"][0][6]["filter_tags"][0], "home");
        assert_eq!(edited["slots"][0][6]["show_done"], true);
        assert!(draft.set_todo_property(token, TodoProperty::Reset).unwrap());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(sibling));
        assert!(saved.contains(r#"{ "x": [1,2] }"#));
        let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
        let settings = &value["slots"][0][6];
        assert_eq!(settings["count"], 5);
        assert_eq!(settings["status"], "open");
        assert!(settings["query"].is_null());
        assert_eq!(settings["filter_tags"], serde_json::json!([]));
        assert_eq!(settings["show_done"], false);
    }

    #[test]
    fn notes_tags_sparse_fields_validate_and_reset() {
        use super::NotesTagsProperty as Property;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = r#"{"slots":[["tags","notes_tags",0,0,1,1,{"opaque":{ "x": [1,2] }}],{"widget":"notes_tags","row":1,"col":0,"settings":[1,2]}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let other = draft.slots()[1].token;
        assert!(draft.set_notes_tags_property(token, Property::Count(0)).is_err());
        assert!(draft.set_notes_tags_property(token, Property::Count(51)).is_err());
        assert!(draft.set_notes_tags_property(other, Property::ShowCounts(false)).is_err());
        assert!(draft.set_notes_tags_property(token, Property::Count(12)).unwrap());
        assert!(draft.set_notes_tags_property(token, Property::ShowCounts(false)).unwrap());
        assert!(!draft.set_notes_tags_property(token, Property::Count(12)).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "x": [1,2] }"#));
        let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(value["slots"][0][6]["count"], 12);
        assert_eq!(value["slots"][0][6]["show_counts"], false);
        assert!(draft.set_notes_tags_property(token, Property::Reset).unwrap());
        assert!(draft.slots()[0].slot.settings.get("opaque").is_none());
        assert_eq!(draft.slots()[0].slot.settings["count"], 10);
        assert_eq!(draft.slots()[0].slot.settings["show_counts"], true);
        assert!(draft.set_notes_tags_property(other, Property::Reset).unwrap());
    }
    #[test]
    fn recent_notes_fields_preserve_positional_slot_and_unknown_settings_until_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original =
            r#"{"slots":[["notes","recent_notes",0,0,1,1,{"opaque":{ "x": [1,2] },"count":2}],"#;
        let sibling = r#"{"widget":"timers", "row":1,"col":1,"opaque":[1, 2]}"#;
        let original = format!("{original}{sibling}]}}");
        std::fs::write(&path, &original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let wrong = draft.slots()[1].token;
        assert!(
            draft
                .set_recent_notes_property(wrong, RecentNotesProperty::Count(3))
                .is_err()
        );
        assert!(
            draft
                .set_recent_notes_property(token, RecentNotesProperty::Count(51))
                .is_err()
        );
        assert!(
            draft
                .set_recent_notes_property(token, RecentNotesProperty::Count(3))
                .unwrap()
        );
        assert!(
            draft
                .set_recent_notes_property(
                    token,
                    RecentNotesProperty::FilterTag("  Science  ".into())
                )
                .unwrap()
        );
        assert!(
            draft
                .set_recent_notes_property(token, RecentNotesProperty::ShowSnippet(false))
                .unwrap()
        );
        assert!(
            draft
                .set_recent_notes_property(
                    token,
                    RecentNotesProperty::OpenMode(NoteOpenMode::Query)
                )
                .unwrap()
        );
        assert!(
            !draft
                .set_recent_notes_property(token, RecentNotesProperty::FilterTag("Science".into()))
                .unwrap()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(sibling));
        assert!(saved.contains(r#"{ "x": [1,2] }"#));
        let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(value["slots"][0][2], 0);
        assert_eq!(value["slots"][0][6]["count"], 3);
        assert_eq!(value["slots"][0][6]["filter_tag"], "Science");
        assert_eq!(value["slots"][0][6]["show_snippet"], false);
        assert_eq!(value["slots"][0][6]["open_mode"], "query");
        draft
            .set_recent_notes_property(token, RecentNotesProperty::Reset)
            .unwrap();
        assert!(draft.slots()[0].slot.settings.get("opaque").is_none());
        assert_eq!(draft.slots()[0].slot.settings["count"], 5);
    }

    #[test]
    fn recent_notes_malformed_settings_require_explicit_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            r#"{"slots":[{"widget":"recent_notes","row":0,"col":0,"settings":[1,2]}]}"#,
        )
        .unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        assert!(
            draft
                .set_recent_notes_property(token, RecentNotesProperty::Count(3))
                .is_err()
        );
        assert_eq!(draft.slots()[0].slot.settings, serde_json::json!([1, 2]));
        assert!(
            draft
                .set_recent_notes_property(token, RecentNotesProperty::Reset)
                .unwrap()
        );
        assert_eq!(draft.slots()[0].slot.settings["open_mode"], "panel");
    }

    #[test]
    fn dashboard_checked_grid_resize_keeps_conflicts_in_draft_and_preserves_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let slots = r#"[{"widget":"timers","row":1,"col":1,"extra":true},["moved","quick_tools",2,2,1,1,{"opaque": [1, 2]}]]"#;
        for original in [
            format!(r#"{{"grid":{{"rows":3,"cols":3,"unknown":[9]}},"slots":{slots}}}"#),
            format!(r#"[1,[3,3],{slots}]"#),
        ] {
            std::fs::write(&path, &original).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let expected = draft.grid().clone();
            let first = draft.slots()[0].token;
            let second = draft.slots()[1].token;
            assert!(!draft.resize_grid(&expected, expected.clone()).unwrap());
            assert!(!draft.grid_changed && !draft.slots_changed);
            assert!(draft.resize_grid(&expected, GridConfig { rows: 13, cols: 2 }).is_err());
            assert!(!draft.grid_changed && !draft.slots_changed);
            let shrunk = GridConfig { rows: 2, cols: 2 };
            assert!(draft.resize_grid(&expected, shrunk.clone()).unwrap());
            assert_eq!(draft.grid(), &shrunk);
            assert!(draft.resize_grid(&expected, shrunk).is_err());
            assert_eq!(draft.slots()[0].token, first);
            assert_eq!(draft.slots()[1].token, second);
            assert_eq!(draft.slots()[1].slot.row, 1);
            assert_eq!(draft.slots()[1].slot.col, 1);
            assert!(matches!(draft.save(|| true), Err(SaveError::Invalid(_))));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
            draft.set_placement(second, 0, 0, 1, 1).unwrap();
            draft.save(|| true).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains(r#"{"widget":"timers","row":1,"col":1,"extra":true}"#));
            assert!(saved.contains(r#"["moved","quick_tools",0,0,1,1,{"opaque": [1, 2]}]"#));
            if original.starts_with('[') {
                assert!(saved.starts_with("[1,[2,2],"));
            } else {
                assert!(saved.contains(r#""unknown":[9]"#));
            }
        }
    }

    #[test]
    fn dashboard_checked_compact_keeps_stock_order_and_clipped_span() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, r#"{"grid":{"rows":2,"cols":3},"slots":[["first","timers",0,1,1,2,{"opaque": [1, 2]}],{"id":"second","widget":"quick_tools","row":1,"col":0,"col_span":2,"extra":true}]}"#).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let first = draft.slots()[0].token;
        let second = draft.slots()[1].token;
        assert!(draft.compact_layout(&registry).unwrap());
        assert_eq!(draft.slots()[0].token, first);
        assert_eq!(draft.slots()[1].token, second);
        assert_eq!(Placement::from(&draft.slots()[0].slot), Placement { row: 0, col: 0, row_span: 1, col_span: 2 });
        assert_eq!(Placement::from(&draft.slots()[1].slot), Placement { row: 0, col: 2, row_span: 1, col_span: 2 });
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{"opaque": [1, 2]}"#));
        assert!(saved.contains(r#""extra":true"#));

        // The next Compact starts with a clipped original span, so it first
        // applies the stock initial clamp, then settles to a false no-op.
        assert!(draft.compact_layout(&registry).unwrap());
        assert!(!draft.compact_layout(&registry).unwrap());
    }

    #[test]
    fn dashboard_checked_compact_and_split_fail_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = r#"{"grid":{"rows":1,"cols":1},"slots":[[null,"timers",0,0,1,3],[null,"quick_tools",0,0]]}"#;
        std::fs::write(&path, original).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let next_token = draft.next_token;
        assert!(draft.compact_layout(&registry).is_err());
        assert!(draft.split_slot(token, &expected, SplitDirection::Vertical, &registry).is_err());
        assert!(!draft.slots_changed);
        assert_eq!(draft.next_token, next_token);
        assert_eq!(draft.slots()[0].slot, expected);
        assert_eq!(draft.slots().len(), 2);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn dashboard_checked_compact_clipping_requires_the_planned_grid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = r#"{"grid":{"rows":2,"cols":3},"slots":[[null,"timers",0,0],[null,"quick_tools",1,0,1,3]]}"#;
        std::fs::write(&path, original).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let mut draft = DashboardDraft::load(&path).unwrap();
        assert!(draft.compact_layout(&registry).unwrap());
        assert_eq!(draft.slots()[1].slot.col, 1);
        assert_eq!(draft.slots()[1].slot.col_span, 3);
        draft.set_grid(GridConfig { rows: 2, cols: 2 });
        assert!(matches!(draft.save(|| true), Err(SaveError::Invalid(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        draft.set_grid(GridConfig { rows: 2, cols: 3 });
        draft.save(|| true).unwrap();
        let committed = DashboardDraft::load(&path).unwrap();
        assert_eq!(committed.slots()[1].slot.col, 1);
        assert_eq!(committed.slots()[1].slot.col_span, 3);
    }

    #[test]
    fn dashboard_checked_split_odd_spans_keep_original_identity_and_append_weather() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let sibling = r#"[null,"quick_tools",0,3,1,1,{"other":17}]"#;
        let original = format!(r#"{{"grid":{{"rows":4,"cols":4}},"slots":[{{"id":"kept","widget":"timers","row":0,"col":0,"row_span":3,"col_span":3,"settings":{{"opaque": [1, 2]}},"overflow":"clip","extra":true}},{sibling}]}}"#);
        let registry = WidgetRegistry::with_defaults();
        for (direction, primary, appended) in [
            (SplitDirection::Horizontal, Placement { row: 0, col: 0, row_span: 1, col_span: 3 }, Placement { row: 1, col: 0, row_span: 2, col_span: 3 }),
            (SplitDirection::Vertical, Placement { row: 0, col: 0, row_span: 3, col_span: 1 }, Placement { row: 0, col: 1, row_span: 3, col_span: 2 }),
        ] {
            std::fs::write(&path, &original).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let token = draft.slots()[0].token;
            let sibling_token = draft.slots()[1].token;
            let expected = draft.slots()[0].slot.clone();
            let new_token = draft.split_slot(token, &expected, direction, &registry).unwrap();
            assert_ne!(new_token, token);
            assert_eq!(draft.slots()[0].token, token);
            assert_eq!(draft.slots()[1].token, sibling_token);
            assert_eq!(draft.slots()[2].token, new_token);
            assert_eq!(Placement::from(&draft.slots()[0].slot), primary);
            let weather = &draft.slots()[2].slot;
            assert_eq!(Placement::from(weather), appended);
            assert_eq!(weather.widget, "weather_site");
            assert_eq!(weather.id, None);
            assert_eq!(weather.settings, serde_json::json!({}));
            assert_eq!(weather.overflow, crate::dashboard::config::OverflowMode::Scroll);
            assert!(draft.split_slot(token, &expected, direction, &registry).is_err());
            draft.save(|| true).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains(sibling));
            assert!(saved.contains(r#"{"opaque": [1, 2]}"#));
            assert!(saved.contains(r#""extra":true"#));
        }
    }

    #[test]
    fn checked_slot_metadata_preserves_projected_fallback_until_widget_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let sibling = r#"[null,"timers",1,0,1,1,{"other": [3, 4]}]"#;
        let original = format!(r#"{{"slots":[{{"widget":"quick_tools","row":0,"col":0,"settings":{{"opaque": [1, 2]}},"extra":true}},{sibling}]}}"#);
        std::fs::write(&path, &original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let baseline = draft.durable_baseline();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let registry = WidgetRegistry::with_defaults();
        assert_eq!(draft.slots()[0].editor_label(0), "slot-0");
        assert!(!draft.set_slot_label(token, &expected, "slot-0", "slot-0").unwrap());
        assert!(!draft.set_slot_widget(token, &expected, "slot-0", "quick_tools", &registry).unwrap());
        draft.save(|| true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(draft.set_slot_widget(token, &expected, "slot-0", "recent_commands", &registry).unwrap());
        assert_eq!(draft.slots()[0].token, token);
        assert!(baseline.is_current().unwrap());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(sibling));
        assert!(saved.contains(r#"{"opaque": [1, 2]}"#));
        let decoded: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(decoded["slots"][0]["id"], "slot-0");
        assert_eq!(decoded["slots"][0]["widget"], "recent_commands");
        assert_eq!(decoded["slots"][0]["extra"], true);
        assert!(!baseline.is_current().unwrap());
    }

    #[test]
    fn checked_slot_metadata_rejects_stale_target_and_keeps_exact_label_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, r#"{"slots":[[null,"timers",0,0],[null,"quick_tools",1,0,1,1,{"keep": 7}]]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let removed = draft.slots()[0].token;
        let token = draft.slots()[1].token;
        let expected = draft.slots()[1].slot.clone();
        let registry = WidgetRegistry::with_defaults();
        draft.remove(removed).unwrap();
        assert!(draft.set_slot_label(removed, &expected, "slot-0", "stale").is_err());
        assert!(draft.set_slot_label(token, &expected, "slot-1", "stale").is_err());
        assert!(draft.set_slot_widget(token, &expected, "slot-0", "unknown_widget", &registry).is_err());
        assert_eq!(draft.slots()[0].slot, expected);
        assert!(draft.set_slot_label(token, &expected, "slot-0", " Café metadata ").unwrap());
        assert!(draft.set_slot_widget(token, &expected, " Café metadata ", "timers", &registry).is_err());
        draft.save(|| true).unwrap();
        assert_eq!(DashboardDraft::load(&path).unwrap().slots()[0].slot.id.as_deref(), Some(" Café metadata "));
        let current = draft.slots()[0].slot.clone();
        assert!(draft.set_slot_label(token, &current, " Café metadata ", "").unwrap());
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"["","quick_tools",1,0,1,1,{"keep": 7}]"#));
    }

    #[test]
    fn raw_slots_keep_unknown_fields_and_swap_exact_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = br#"{"unknown":{"duplicate":1,"duplicate":2},"grid":{"rows":2,"cols":2,"extra":[1,2]},"slots":[{"id":"same","widget":"unknown_widget","row":0,"col":0,"settings":{"x":1,"x":2},"cell":"a"},{"id":"same","widget":"timers","row":1,"col":0,"settings":{"count":7},"cell":"b"}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let a = draft.slots()[0].token;
        let b = draft.slots()[1].token;
        assert_ne!(a, b);
        draft.swap(a, b).unwrap();
        assert_eq!(draft.slots()[0].slot.widget, "timers");
        assert_eq!(draft.slots()[0].token, b);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{"duplicate":1,"duplicate":2}"#));
        assert!(saved.contains(r#"{"x":1,"x":2}"#));
        let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(value["slots"][0]["cell"], "a");
        assert_eq!(value["slots"][1]["cell"], "b");
        assert_eq!(value["slots"][1]["widget"], "unknown_widget");
        assert_eq!(value["grid"]["extra"], serde_json::json!([1, 2]));
        draft.remove(b).unwrap();
        assert!(draft.remove(b).is_err());
        assert_eq!(draft.slots()[0].token, a);
    }

    #[test]
    fn checked_save_refuses_conflicts_and_preserves_corrupt_or_competing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, b"{bad").unwrap();
        assert!(DashboardDraft::load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{bad");
        std::fs::remove_file(&path).unwrap();
        let mut missing = DashboardDraft::load(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(missing.save(|| false), Err(SaveError::Revoked));
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(missing.save(|| true), Err(SaveError::Conflict));
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        let mut draft = DashboardDraft::load(&path).unwrap();
        let registry = WidgetRegistry::with_defaults();
        let first = draft.add("timers", 0, 0, &registry).unwrap();
        draft.add("quick_tools", 0, 0, &registry).unwrap();
        assert!(matches!(draft.save(|| true), Err(SaveError::Invalid(_))));
        draft.set_placement(first, 1, 0, 1, 1).unwrap();
        std::fs::write(&path, b"{\"version\":1}").unwrap();
        assert_eq!(draft.save(|| true), Err(SaveError::Conflict));

        let late_path = dir.path().join("late.json");
        let mut late = DashboardDraft::load(&late_path).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = late.save(|| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 3 {
                std::fs::write(&late_path, b"{\"external\":true}").unwrap();
            }
            true
        });
        assert_eq!(result, Err(SaveError::Conflict));
        assert_eq!(std::fs::read(&late_path).unwrap(), b"{\"external\":true}");
    }

    #[test]
    fn unverified_commit_blocks_retry_until_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let mut draft = DashboardDraft::load(&path).unwrap();
        assert_eq!(
            draft.save_inner(
                || true,
                || true,
                |_| Err(std::io::Error::other("readback failed"))
            ),
            Err(SaveError::CommittedUnverified)
        );
        assert!(path.exists());
        assert_eq!(draft.save(|| true), Err(SaveError::CommittedUnverified));
        assert!(DashboardDraft::load(&path).is_ok());
    }

    #[test]
    fn sparse_and_positional_drafts_preserve_untouched_raw_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse.json");
        std::fs::write(&path, br#"{"extra":1,"slots":[{ "widget" : "timers", "row":0, "col":0 },{"widget":"quick_tools","row":1,"col":0,"row_span":0}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let second = draft.slots()[1].token;
        draft.remove(second).unwrap();
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "widget" : "timers", "row":0, "col":0 }"#));
        let root: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert!(root.get("grid").is_none());
        assert!(root["slots"][0].get("row_span").is_none());
        let empty_path = dir.path().join("empty-object.json");
        std::fs::write(&empty_path, b"{}").unwrap();
        let mut empty = DashboardDraft::load(&empty_path).unwrap();
        empty.save(|| true).unwrap();
        assert_eq!(std::fs::read(&empty_path).unwrap(), b"{}");

        let positional = dir.path().join("positional.json");
        std::fs::write(
            &positional,
            br#"[1,[3,3],[[null,"timers",0,0,0,0],[null,"quick_tools",1,0]]]"#,
        )
        .unwrap();
        let mut draft = DashboardDraft::load(&positional).unwrap();
        assert!(draft.validate().is_ok());
        let first = draft.slots()[0].token;
        let second = draft.slots()[1].token;
        draft.set_placement(second, 2, 0, 1, 1).unwrap();
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&positional).unwrap();
        assert!(saved.starts_with('['));
        assert!(saved.contains(r#"[null,"timers",0,0,0,0]"#));
        assert_eq!(draft.slots()[0].token, first);
        assert_eq!(
            DashboardDraft::load(&positional).unwrap().slots()[1]
                .slot
                .row,
            2
        );
    }

    #[test]
    fn missing_parent_is_created_only_after_authorized_save() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("nested").join("dashboard");
        let path = parent.join("layout.json");
        let mut draft = DashboardDraft::load(&path).unwrap();
        assert_eq!(draft.save(|| false), Err(SaveError::Revoked));
        assert!(!parent.exists());
        draft.save(|| true).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn sparse_swap_and_second_save_keep_acknowledged_placement_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"[1,[3,3],[[null,"timers",0,0],[null,"quick_tools",1,0]]]"#,
        )
        .unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let a = draft.slots()[0].token;
        let b = draft.slots()[1].token;
        draft.swap(a, b).unwrap();
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"[null,"quick_tools",0,0]"#));
        assert!(saved.contains(r#"[null,"timers",1,0]"#));
        draft.set_placement(b, 0, 0, 2, 1).unwrap();
        draft.set_placement(a, 2, 0, 1, 1).unwrap();
        draft.save(|| true).unwrap();
        draft.set_grid(crate::dashboard::config::GridConfig { rows: 1, cols: 3 });
        draft.remove(a).unwrap();
        assert!(draft.validate().is_ok());
        draft.save(|| true).unwrap();
        assert!(DashboardDraft::load(&path).unwrap().validate().is_ok());
    }
}
