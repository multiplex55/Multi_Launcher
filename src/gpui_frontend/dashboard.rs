//! Profile-scoped, read-only Dashboard source. Rendering is owned separately.
use super::*;
use multi_launcher::dashboard::config::{DashboardConfig, OverflowMode};
use multi_launcher::dashboard::widgets::{
    ClipboardSnippetsConfig, FrequentCommandsConfig, NoteOpenMode, PinnedCommandsConfig, QuickToolsWidget, RecentCommandsConfig, RecentNoteRow, RecentNotesConfig,
    TempfilesConfig, WeatherSiteConfig, SystemStatusConfig, SnippetsFavoritesConfig, GestureCheatSheetConfig, GestureRecentConfig, NotesRecentConfig, project_recent_notes,
    recent_note_modified_ts,
};
use multi_launcher::plugins::note::{self, Note};
use multi_launcher::dashboard::{
    ActiveTimersConfig, DashboardLayout, QuickToolsConfig, WidgetAction, WidgetRegistry,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
mod active_timers;
mod stopwatch;
mod browser_tabs;
mod calendar;
pub(super) use calendar::OpenOrigin as CalendarOpenOrigin;
mod todo;
mod context_links;
mod notes_tags;
mod notes_recent;
mod notes_graph;
mod diagnostics;
mod process_list;
pub(super) use process_list::Origin as DashboardProcessOrigin;
mod window_list;
pub(super) use window_list::Origin as DashboardWindowOrigin;
mod scratchpad;
mod tempfiles;
mod weather;
pub(super) use weather::WeatherOrigin;
mod recent_commands;
mod command_history;
mod pinned_commands;
mod pinned_query_results;
pub(super) use pinned_query_results::StaticEngine as PinnedStaticEngine;
mod query_list;
pub(super) use pinned_query_results::Origin as PinnedResultOrigin;
use multi_launcher::dashboard::widgets::{PinnedQueryResultsConfig, QueryListConfig};
mod quick_tools;
pub(super) use quick_tools::ProjectionOwner;
pub(super) use pinned_commands::Draft as DashboardJumpDraft;
mod frequent_commands;
pub(super) use frequent_commands::SavedOrigin as FrequentSavedOrigin;
mod clipboard_snippets;
mod snippets_favorites;
pub(super) use snippets_favorites::Origin as FavoriteSnippetOrigin;
pub(super) use clipboard_snippets::DashboardOrigin as DashboardSnippetOrigin;
mod clipboard_history;
mod system_snapshot;
pub(super) mod recycle_bin;
pub(super) mod plugin_home;
mod now_playing;
pub(super) use now_playing::Origin as DashboardMediaOrigin;
mod gesture_health;
mod gesture_cards;
pub(super) use gesture_cards::FocusTarget as DashboardGestureFocusTarget;
mod volume;
mod system_controls;
mod system_actions;
mod layouts;
pub(super) use layouts::Origin as DashboardLayoutOrigin;
pub(super) use system_actions::Origin as DashboardSystemOrigin;
pub(super) use clipboard_history::CopyOrigin as ClipboardHistoryCopyOrigin;
pub(super) use recent_commands::ReplayOrigin as RecentCommandOrigin;
pub(super) use pinned_commands::{DocumentOrigin, SavedPinOrigin};
pub(super) use tempfiles::Origin as TempfilesOrigin;

/// Only the target classifier is shared. Each card still proves its own exact
/// saved catalog row and source (configured pin or usage-ranked command).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SavedActionKind {
    Application,
    Folder,
    Url,
}

impl SavedActionKind {
    fn classify(action: &Action) -> Option<(Self, multi_launcher::commands::ExternalCommand)> {
        if let Some(url) = external_launch::saved_url(action) {
            return Some((Self::Url, url));
        }
        if let Some(application) = external_launch::saved_local_application(action) {
            return Some((Self::Application, application));
        }
        super::saved_folder::candidate(action).map(|folder| (Self::Folder, folder))
    }

    fn available(self, action: &Action, verified_folders: &[Action]) -> bool {
        self != Self::Folder || verified_folders.contains(action)
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum SlotIdentity {
    Id {
        id: String,
        widget: String,
        occurrence: usize,
    },
    Position {
        widget: String,
        row: usize,
        col: usize,
        occurrence: usize,
    },
}

#[derive(Clone, Debug)]
pub(super) enum Widget {
    Diagnostics,
    Calendar(calendar::Config),
    Timers(ActiveTimersConfig),
    Stopwatch(multi_launcher::dashboard::widgets::StopwatchConfig),
    BrowserTabs(multi_launcher::dashboard::widgets::BrowserTabsConfig),
    ClipboardRecent { count: usize, valid: bool },
    ClipboardSnippets(ClipboardSnippetsConfig),
    SnippetsFavorites { config: SnippetsFavoritesConfig, valid: bool },
    SystemStatus(SystemStatusConfig),
    RecycleBin { config: multi_launcher::dashboard::widgets::RecycleBinConfig, valid: bool },
    PluginHome { config: multi_launcher::dashboard::widgets::PluginHomeConfig, valid: bool },
    NowPlaying { config: multi_launcher::dashboard::widgets::NowPlayingConfig, valid: bool },
    GestureHealth,
    GestureCheatSheet { config: GestureCheatSheetConfig, valid: bool },
    GestureRecent { config: GestureRecentConfig, valid: bool },
    Volume(multi_launcher::dashboard::widgets::VolumeConfig),
    SystemControls { config: multi_launcher::dashboard::widgets::SystemControlsConfig, valid: bool },
    SystemActions { config: multi_launcher::dashboard::widgets::SystemConfig, valid: bool },
    Layouts { config: multi_launcher::dashboard::widgets::LayoutsConfig, valid: bool },
    RecentNotes(RecentNotesConfig),
    NotesRecent { config: NotesRecentConfig, valid: bool },
    NotesGraph { config: multi_launcher::dashboard::widgets::NotesGraphConfig, valid: bool },
    Scratchpad { config: multi_launcher::dashboard::widgets::ScratchpadConfig, valid: bool },
    Processes { config: multi_launcher::dashboard::widgets::ProcessesConfig, valid: bool },
    Windows { config: multi_launcher::dashboard::widgets::WindowsConfig, valid: bool },
    WindowsOverview { config: multi_launcher::dashboard::widgets::WindowsOverviewConfig, valid: bool },
    NotesTags(multi_launcher::dashboard::widgets::NotesTagsConfig),
    RecentCommands(RecentCommandsConfig),
    CommandHistory(multi_launcher::dashboard::widgets::CommandHistoryConfig),
    PinnedCommands(PinnedCommandsConfig),
    PinnedResults(PinnedQueryResultsConfig),
    QueryList(QueryListConfig),
    FrequentCommands(FrequentCommandsConfig),
    Todo(multi_launcher::dashboard::widgets::TodoWidgetConfig),
    TodoFocus(multi_launcher::dashboard::widgets::TodoFocusConfig),
    ContextLinks,
    Tempfiles(TempfilesConfig),
    Weather(WeatherSiteConfig),
    QuickTools {
        config: QuickToolsConfig,
        actions: Vec<QuickTool>,
    },
}

#[derive(Clone, Debug)]
pub(super) struct QuickTool {
    pub index: usize,
    pub occurrence: usize,
    pub action: WidgetAction,
}

#[derive(Clone, Debug)]
pub(super) struct Slot {
    pub identity: SlotIdentity,
    pub widget: Widget,
    pub overflow: OverflowMode,
    pub row: usize,
    pub col: usize,
    pub col_span: usize,
    pub row_span: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub generation: u64,
    pub layout: DashboardLayout,
    pub slots: Vec<Slot>,
    pinned_favorites: Option<Arc<Vec<multi_launcher::plugins::fav::FavEntry>>>,
    pinned_favorites_stamp: Option<(u64, u64)>,
}

#[derive(Default)]
pub(super) struct UiState {
    diagnostics: diagnostics::State,
    slots: HashMap<SlotIdentity, ScrollHandle>,
    clipboard_scrollbar_dragging: HashMap<SlotIdentity, Rc<Cell<bool>>>,
    clipboard_history_scroll: HashMap<SlotIdentity, ScrollHandle>,
    focuses: HashMap<(SlotIdentity, usize, usize), ToolFocus>,
    recent_notes_request: u64,
    recent_notes_target: Option<(u64, u64)>,
    recent_notes: Option<RecentNotesSnapshot>,
    notes_graph: notes_graph::State,
    scratchpad: scratchpad::State,
    processes: process_list::State,
    windows: window_list::State,
    todo: todo::UiState,
    context_links: context_links::UiState,
    notes_tags: notes_tags::UiState,
    calendar: calendar::UiState,
    tempfiles: tempfiles::UiState,
    stopwatch: stopwatch::UiState,
    browser_tabs: browser_tabs::UiState,
    pinned_commands: pinned_commands::UiState,
    command_history: command_history::UiState,
    pinned_results: pinned_query_results::UiState,
    system_status: system_snapshot::Schedule,
    system_actions: system_actions::Schedule,
    layouts: layouts::State,
    recycle_bin: recycle_bin::Schedule,
    now_playing: now_playing::State,
    gesture_health: gesture_health::Schedule,
    gesture_cards: gesture_cards::MutationState,
    volume: volume::State,
    quick_tool_echo: Option<quick_tools::SearchEcho>,
    pending_quick_tool_calculator: Option<quick_tools::PendingCalculator>,
    pending_quick_tool_omni: Option<quick_tools::PendingOmni>,
    pending_quick_tool_window: Option<quick_tools::PendingWindow>,
    pending_quick_tool_file: Option<quick_tools::PendingFile>,
    pending_quick_tool_tempfile: Option<quick_tools::PendingTempfile>,
    pending_quick_tool_projection: Option<quick_tools::PendingProjection>,
}

struct RecentNotesSnapshot {
    layout: u64,
    version: u64,
    request: u64,
    rows: Result<HashMap<SlotIdentity, Vec<RecentNoteRow>>, String>,
    unique_slugs: std::collections::HashSet<String>,
}

#[derive(Clone)]
pub(super) struct RecentNoteOrigin {
    slot: SlotIdentity,
    layout: u64,
    version: u64,
    request: u64,
    epoch: u64,
    revision: u64,
    index: usize,
    mode: NoteOpenMode,
    note: Arc<Note>,
}

impl RecentNoteOrigin {
    fn is_notes_recent(&self) -> bool {
        match &self.slot {
            SlotIdentity::Id { widget, .. } | SlotIdentity::Position { widget, .. } => widget == "notes_recent",
        }
    }

    fn is_notes_graph(&self) -> bool {
        matches!(&self.slot, SlotIdentity::Id { widget, .. } | SlotIdentity::Position { widget, .. } if widget == "notes_graph")
    }

}

fn slot_heading(identity: &SlotIdentity) -> String {
    match identity {
        SlotIdentity::Id { id, .. } => id.clone(),
        SlotIdentity::Position { widget, row, col, .. } => format!("{widget} ({row}, {col})"),
    }
}

fn matching_recent_note(snapshot: &RecentNotesSnapshot, origin: &RecentNoteOrigin) -> bool {
    snapshot.layout == origin.layout
        && snapshot.version == origin.version
        && snapshot.request == origin.request
        && (!origin.is_notes_recent() || snapshot.unique_slugs.contains(&origin.note.slug))
        && snapshot.rows.as_ref().ok()
            .and_then(|slots| slots.get(&origin.slot))
            .and_then(|rows| rows.get(origin.index))
            .is_some_and(|row| row.note == origin.note)
}

struct ToolFocus {
    handle: FocusHandle,
    _subscription: Subscription,
    stamp: (u64, u64, u64, usize),
}

fn body_visible(enabled: bool, show_empty: bool, query: &str) -> bool {
    enabled && show_empty && query.trim().is_empty()
}

fn current_slot(snapshot: &Snapshot, generation: u64, identity: &SlotIdentity) -> bool {
    snapshot.generation == generation
        && snapshot.slots.iter().any(|slot| &slot.identity == identity)
}

fn manual_outcome(action: &Action) -> Option<CommandOutcome> {
    let invocation = parse_command(action.clone(), None, ActivationSource::Dashboard).ok()?;
    let Command::Query(command @ QueryCommand::Set { .. }) = invocation.command else {
        return None;
    };
    let outcome = handle_query(&command, ActivationSource::Dashboard);
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

fn matching_tool(
    snapshot: &Snapshot,
    generation: u64,
    identity: &SlotIdentity,
    index: usize,
    occurrence: usize,
    action: &Action,
) -> bool {
    current_slot(snapshot, generation, identity)
        && snapshot
            .slots
            .iter()
            .find(|slot| &slot.identity == identity)
            .is_some_and(|slot| match &slot.widget {
                Widget::QuickTools { actions, .. } => actions.iter().any(|tool| {
                    tool.index == index
                        && tool.occurrence == occurrence
                        && &tool.action.action == action
                }),
                _ => false,
            })
}

fn timer_recent_limit(slots: &[Slot]) -> Option<usize> {
    slots.iter().filter_map(|slot| match &slot.widget {
        // The stock heading appears for a nonempty queue even if a raw
        // configured count of zero hides its rows.
        Widget::Timers(config) if config.show_completed_recently => Some(config.count.max(1)),
        _ => None,
    }).max()
}

fn running_rows(
    rows: &[multi_launcher::plugins::timer_session::TimerRow],
    count: usize,
) -> Vec<multi_launcher::plugins::timer_session::TimerRow> {
    let mut running: Vec<_> = rows.iter()
        .filter(|row| !row.paused && !row.remaining.is_zero()).cloned().collect();
    running.sort_by_key(|row| row.remaining);
    running.truncate(count);
    running
}

fn format_remaining(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 3600 {
        format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn command_viewport(
    overflow: OverflowMode,
    scroll: &ScrollHandle,
    slot_index: usize,
) -> Stateful<Div> {
    let viewport = div()
        .id(SharedString::from(format!("dashboard-command-viewport-{slot_index}")))
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0));
    match overflow {
        OverflowMode::Clip => viewport.overflow_hidden(),
        OverflowMode::Scroll | OverflowMode::Auto => viewport
            .overflow_y_scroll()
            .track_scroll(scroll)
            .vertical_scrollbar(scroll),
    }
}

fn runtime_key(slot: &SlotIdentity) -> (&str, Option<&str>, usize, usize, usize) {
    match slot {
        SlotIdentity::Id { id, widget, occurrence } => (widget.as_str(), Some(id.as_str()), 0, 0, *occurrence),
        SlotIdentity::Position { widget, row, col, occurrence } => (widget.as_str(), None, *row, *col, *occurrence),
    }
}

fn retain_widget_runtime_config(previous: &[Slot], next: &mut [Slot]) -> Vec<(SlotIdentity, SlotIdentity)> {
    // Timers and Clipboard + Snippets retain constructor settings. Recent
    // Clipboard accepts live settings but ignores malformed updates.
    let mut reusable: HashMap<_, _> = previous.iter()
        .filter(|slot| matches!(&slot.widget, Widget::Calendar(_) | Widget::Timers(_) | Widget::ClipboardSnippets(_) | Widget::ClipboardRecent { .. } | Widget::SnippetsFavorites { .. } | Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. } | Widget::NotesRecent { .. } | Widget::NotesGraph { .. } | Widget::Scratchpad { .. } | Widget::Windows { .. } | Widget::WindowsOverview { .. } | Widget::RecycleBin { .. } | Widget::NowPlaying { .. } | Widget::PluginHome { .. }))
        .map(|slot| (runtime_key(&slot.identity), slot))
        .collect();
    let mut retained_clipboard = Vec::new();
    for slot in next {
        let Some(previous) = reusable.remove(&runtime_key(&slot.identity)) else { continue; };
        match (&mut slot.widget, &previous.widget) {
            (Widget::PluginHome { config, valid }, Widget::PluginHome { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::NowPlaying { config, valid }, Widget::NowPlaying { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::RecycleBin { config, valid }, Widget::RecycleBin { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::Calendar(config), Widget::Calendar(old)) if !config.valid
                || (config.settings == old.settings && slot.row == previous.row
                    && slot.col == previous.col && slot.row_span == previous.row_span
                    && slot.col_span == previous.col_span && slot.overflow == previous.overflow) => {
                config.runtime = old.runtime.clone();
            }
            (Widget::Timers(config), Widget::Timers(old)) => *config = old.clone(),
            (Widget::ClipboardRecent { count, valid: false }, Widget::ClipboardRecent { count: old, .. }) => *count = *old,
            (Widget::SnippetsFavorites { config, valid: false }, Widget::SnippetsFavorites { config: old, .. }) => *config = old.clone(),
            (Widget::GestureCheatSheet { config, valid: false }, Widget::GestureCheatSheet { config: old, .. }) => *config = old.clone(),
            (Widget::GestureRecent { config, valid: false }, Widget::GestureRecent { config: old, .. }) => *config = old.clone(),
            (Widget::NotesRecent { config, valid: false }, Widget::NotesRecent { config: old, .. }) => *config = old.clone(),
            (Widget::NotesGraph { config, valid: false }, Widget::NotesGraph { config: old, .. }) => *config = old.clone(),
            (Widget::Scratchpad { config, valid: false }, Widget::Scratchpad { config: old, .. }) => *config = old.clone(),
            (Widget::SystemControls { config, valid }, Widget::SystemControls { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::SystemActions { config, valid }, Widget::SystemActions { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::Layouts { config, valid }, Widget::Layouts { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::Windows { config, valid }, Widget::Windows { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::WindowsOverview { config, valid }, Widget::WindowsOverview { config: old, valid: old_valid }) if !*valid => {
                *config = old.clone(); *valid = *old_valid;
            }
            (Widget::ClipboardSnippets(config), Widget::ClipboardSnippets(old)) => {
                *config = old.clone();
                retained_clipboard.push((previous.identity.clone(), slot.identity.clone()));
            }
            _ => {}
        }
    }
    retained_clipboard
}

fn project(layout: &DashboardLayout) -> Vec<Slot> {
    let mut occurrences = HashMap::new();
    layout
        .slots
        .iter()
        .filter_map(|slot| {
            let widget = match slot.widget.as_str() {
                "diagnostics" => Widget::Diagnostics,
                "calendar" => Widget::Calendar(calendar::Config::new(&slot.settings)),
                "timers" => Widget::Timers(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "browser_tabs" => Widget::BrowserTabs(serde_json::from_value(slot.settings.clone()).unwrap_or_default()),
                "stopwatch" => Widget::Stopwatch(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "clipboard_snippets" => Widget::ClipboardSnippets(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "snippets_favorites" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::SnippetsFavorites { config: config.unwrap_or_default(), valid }
                }
                "system_status" => Widget::SystemStatus(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "recycle_bin" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::RecycleBin { config: config.unwrap_or_default(), valid }
                }
                "plugin_home" => {
                    let config = if slot.settings.is_null() {
                        Ok(multi_launcher::dashboard::widgets::PluginHomeConfig::default())
                    } else { serde_json::from_value(slot.settings.clone()) };
                    let valid = config.is_ok();
                    Widget::PluginHome { config: config.unwrap_or_default(), valid }
                }
                "now_playing" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::NowPlaying { config: config.unwrap_or_default(), valid }
                }
                "gesture_health" => Widget::GestureHealth,
                "gesture_cheat_sheet" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::GestureCheatSheet { config: config.unwrap_or_default(), valid }
                }
                "gesture_recent" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::GestureRecent { config: config.unwrap_or_default(), valid }
                }
                "volume" => Widget::Volume(serde_json::from_value(slot.settings.clone()).unwrap_or_default()),
                "system_controls" => {
                    let config = if slot.settings.is_null() {
                        Ok(multi_launcher::dashboard::widgets::SystemControlsConfig::default())
                    } else { serde_json::from_value(slot.settings.clone()) };
                    let valid = config.is_ok();
                    Widget::SystemControls { config: config.unwrap_or_default(), valid }
                }
                "system" => {
                    let config = if slot.settings.is_null() {
                        Ok(multi_launcher::dashboard::widgets::SystemConfig::default())
                    } else { serde_json::from_value(slot.settings.clone()) };
                    let valid = config.is_ok();
                    Widget::SystemActions { config: config.unwrap_or_default(), valid }
                }
                "layouts" => {
                    let config = if slot.settings.is_null() { Ok(multi_launcher::dashboard::widgets::LayoutsConfig::default()) }
                        else { serde_json::from_value(slot.settings.clone()) };
                    let valid = config.is_ok();
                    Widget::Layouts { config: config.unwrap_or_default(), valid }
                }
                "clipboard_recent" => clipboard_history::recent_widget(&slot.settings),
                "notes_tags" => Widget::NotesTags(serde_json::from_value(slot.settings.clone()).unwrap_or_default()),
                "recent_notes" => Widget::RecentNotes(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "notes_recent" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::NotesRecent { config: config.unwrap_or_default(), valid }
                }
                "notes_graph" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::NotesGraph { config: config.unwrap_or_default(), valid }
                }
                "scratchpad" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::Scratchpad { config: config.unwrap_or_default(), valid }
                }
                "processes" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::Processes { config: config.unwrap_or_default(), valid }
                }
                "windows" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::Windows { config: config.unwrap_or_default(), valid }
                }
                "windows_overview" => {
                    let config = serde_json::from_value(slot.settings.clone());
                    let valid = config.is_ok();
                    Widget::WindowsOverview { config: config.unwrap_or_default(), valid }
                }
                "command_history" => Widget::CommandHistory(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "recent_commands" => Widget::RecentCommands(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "pinned_commands" => Widget::PinnedCommands(pinned_commands::configured(&slot.settings)),
                "query_list" => Widget::QueryList(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "pinned_query_results" => Widget::PinnedResults(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "frequent_commands" => Widget::FrequentCommands(frequent_commands::configured(&slot.settings)),
                "todo" => Widget::Todo(todo::configured_card(&slot.settings)),
                "todo_focus" => Widget::TodoFocus(
                    multi_launcher::dashboard::widgets::TodoFocusWidget::normalized_config(
                        serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                    ),
                ),
                "context_links" => Widget::ContextLinks,
                "tempfiles" => Widget::Tempfiles(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "weather_site" => Widget::Weather(
                    serde_json::from_value(slot.settings.clone()).unwrap_or_default(),
                ),
                "quick_tools" => {
                    let config: QuickToolsConfig =
                        serde_json::from_value(slot.settings.clone()).unwrap_or_default();
                    let mut duplicates = HashMap::new();
                    let actions: Vec<QuickTool> = config
                        .queries
                        .iter()
                        .enumerate()
                        .filter_map(|(index, entry)| {
                            let action = QuickToolsWidget::action_for(entry)?;
                            let occurrence = duplicates
                                .entry(action.action.action.clone())
                                .or_insert(0usize);
                            let tool = QuickTool {
                                index,
                                occurrence: *occurrence,
                                action,
                            };
                            *occurrence += 1;
                            Some(tool)
                        })
                        .collect();
                    if actions.is_empty() {
                        return None;
                    }
                    Widget::QuickTools { config, actions }
                }
                _ => return None,
            };
            let key = (
                slot.id.clone(),
                slot.widget.clone(),
                if slot.id.is_some() { 0 } else { slot.row },
                if slot.id.is_some() { 0 } else { slot.col },
            );
            let occurrence = occurrences.entry(key).or_insert(0usize);
            let identity = if let Some(id) = &slot.id {
                SlotIdentity::Id {
                    id: id.clone(),
                    widget: slot.widget.clone(),
                    occurrence: *occurrence,
                }
            } else {
                SlotIdentity::Position {
                    widget: slot.widget.clone(),
                    row: slot.row,
                    col: slot.col,
                    occurrence: *occurrence,
                }
            };
            *occurrence += 1;
            Some(Slot {
                identity,
                widget,
                overflow: slot.overflow,
                row: slot.row,
                col: slot.col,
                col_span: slot.col_span,
                row_span: slot.row_span,
            })
        })
        .collect()
}

#[derive(Default)]
struct LayoutReader {
    // Keep transient read and watcher errors out of the accepted layout.
    accepted: Option<DashboardLayout>,
}

impl LayoutReader {
    fn read(&mut self, path: &std::path::Path, registry: &WidgetRegistry) -> DashboardLayout {
        let next = if let Some(previous) = &self.accepted {
            match DashboardLayout::reload(path, registry) {
                Ok(next) => next,
                Err(error) => {
                    let mut retained = previous.clone();
                    retained.warnings.insert(0, error.to_string());
                    return retained;
                }
            }
        } else {
            let (initial, present) = DashboardLayout::initial_with_presence(path, registry);
            if !present {
                return initial;
            }
            initial
        };
        // A document identical to the fresh defaults still establishes presence.
        self.accepted = Some(next.clone());
        next
    }
}

#[derive(Clone)]
struct SourcePolicy {
    enabled: bool,
    show_when_empty: bool,
    reduce_work_when_unfocused: bool,
    path: Arc<std::path::PathBuf>,
    revision: u64,
}

impl SourcePolicy {
    fn shows_dashboard(&self) -> bool {
        self.enabled && self.show_when_empty
    }
}

pub(super) struct Source {
    default_location: Mutex<Option<String>>,
    policy: Arc<Mutex<SourcePolicy>>,
    clipboard_path: std::path::PathBuf,
    clipboard_epoch: Arc<AtomicU64>,
    clipboard_history: Arc<Mutex<Option<clipboard_history::Snapshot>>>,
    system_snapshot: Arc<system_snapshot::Bridge>,
    state: Arc<Mutex<Option<Arc<Snapshot>>>>,
    active: Arc<AtomicBool>,
    pinned_choices_subscribers: Arc<AtomicU64>,
    pinned_favorites_epoch: Arc<AtomicU64>,
    wake: Arc<HashWakeSignal>,
    sender: SyncSender<()>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone)]
pub(super) struct TimerActionOrigin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
}

impl TimerActionOrigin {
    pub(super) fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && snapshot.slots.iter().any(|slot| {
                    slot.identity == self.slot && matches!(&slot.widget, Widget::Timers(_))
                })
        })
    }
}

#[derive(Clone)]
pub(super) struct TempfilesMutationOrigin {
    pub card: TempfilesOrigin,
    state: Arc<Mutex<Option<Arc<Snapshot>>>>,
    active: Arc<AtomicBool>,
}

pub(super) struct PinnedChoicesSubscription {
    count: Arc<AtomicU64>,
    sender: SyncSender<()>,
}

impl Drop for PinnedChoicesSubscription {
    fn drop(&mut self) {
        if self.count.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _ = self.sender.try_send(());
        }
    }
}

impl TempfilesMutationOrigin {
    pub(super) fn current(&self) -> bool {
        let snapshot = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.active.load(Ordering::Acquire)
            && snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.generation == self.card.generation
                    && snapshot.slots.iter().any(|slot| {
                        slot.identity == self.card.slot && matches!(&slot.widget, Widget::Tempfiles(_))
                    })
            })
    }
}

impl Source {
    pub fn start(
        settings: multi_launcher::settings::DashboardSettings,
        reduce_work_when_unfocused: bool,
        clipboard_path: std::path::PathBuf,
        wake: Arc<HashWakeSignal>,
    ) -> Self {
        let path = Arc::new(
            DashboardConfig::path_for(settings.config_path.as_deref().unwrap_or("dashboard.json")),
        );
        let state = Arc::new(Mutex::new(None::<Arc<Snapshot>>));
        let clipboard_epoch = Arc::new(AtomicU64::new(1));
        let clipboard_history = Arc::new(Mutex::new(None));
        let system_snapshot = Arc::new(system_snapshot::Bridge::default());
        let policy = Arc::new(Mutex::new(SourcePolicy {
            enabled: settings.enabled,
            show_when_empty: settings.show_when_query_empty,
            reduce_work_when_unfocused,
            path: path.clone(),
            revision: 0,
        }));
        let active = Arc::new(AtomicBool::new(true));
        let pinned_choices_subscribers = Arc::new(AtomicU64::new(0));
        let pinned_favorites_epoch = Arc::new(AtomicU64::new(1));
        let (sender, receiver) = sync_channel::<()>(1);
        let worker = {
            let mut path = path;
            let clipboard_path = clipboard_path.clone();
            let clipboard_epoch = clipboard_epoch.clone();
            let clipboard_history = clipboard_history.clone();
            let system_snapshot = system_snapshot.clone();
            let state = state.clone();
            let shared_policy = policy.clone();
            let active = active.clone();
            let pinned_choices_subscribers = pinned_choices_subscribers.clone();
            let pinned_favorites_epoch = pinned_favorites_epoch.clone();
            let wake = wake.clone();
            let sender = sender.clone();
            std::thread::spawn(move || {
                let install = |path: &std::path::Path| {
                    let callback_active = active.clone();
                    let callback_sender = sender.clone();
                    multi_launcher::common::json_watch::watch_json(path, move || {
                        if callback_active.load(Ordering::Acquire) {
                            let _ = callback_sender.try_send(());
                        }
                    })
                };
                let mut watcher = install(&path);
                let mut clipboard_watch = clipboard_history::Watch::new(clipboard_path, clipboard_epoch, clipboard_history);
                let mut system_worker = system_snapshot::Worker::default();
                let mut favorite_watcher = None;
                let mut favorite_revision = 0u64;
                let mut last_favorites = None;
                let registry = WidgetRegistry::with_defaults();
                let mut reader = LayoutReader::default();
                let mut previous: Option<DashboardLayout> = None;
                let mut generation = 0u64;
                let mut policy_revision = 0;
                let mut slots = Vec::new();
                loop {
                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    let policy = shared_policy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                    // A rapid A → B → A switch can coalesce into one wake. The
                    // path identity still changes, so discard all prior file state.
                    if !Arc::ptr_eq(&path, &policy.path) {
                        path = policy.path.clone();
                        watcher = install(&path);
                        reader = LayoutReader::default();
                        previous = None;
                        slots.clear();
                    } else if previous.is_some() && watcher.is_err() {
                        watcher = install(&path);
                    }
                    let mut layout = reader.read(&path, &registry);
                    if let Err(error) = &watcher {
                        layout.warnings.push(format!("Dashboard watch failed: {error}"));
                    }
                    if previous.as_ref().is_none_or(|last| last.config != layout.config || last.slots != layout.slots) {
                        let mut projected = project(&layout);
                        let retained = retain_widget_runtime_config(&slots, &mut projected);
                        system_worker.remap_slots(retained);
                        slots = projected;
                    }
                    if policy.revision != policy_revision || previous.as_ref() != Some(&layout) {
                        policy_revision = policy.revision;
                        generation = generation.wrapping_add(1);
                    }
                    let dashboard_enabled = policy.shows_dashboard();
                    system_worker.refresh(&slots, generation, dashboard_enabled, &system_snapshot, &active, &wake);
                    clipboard_watch.refresh(pinned_choices_subscribers.load(Ordering::Acquire) > 0
                        || (dashboard_enabled && slots.iter().any(|slot| slot.widget.clipboard_count().is_some())), &sender, &active);
                    let has_pins = slots.iter().any(|slot| {
                        matches!(&slot.widget, Widget::PinnedCommands(config) if !config.action_ids.is_empty())
                    });
                    let needs_favorites = has_pins || slots.iter().any(|slot| dashboard_enabled
                        && matches!(&slot.widget, Widget::SnippetsFavorites { config, .. } if config.count > 0))
                        || pinned_choices_subscribers.load(Ordering::Acquire) > 0;
                    if needs_favorites && favorite_watcher.is_none() {
                        let callback_active = active.clone();
                        let callback_sender = sender.clone();
                        let callback_epoch = pinned_favorites_epoch.clone();
                        favorite_watcher = multi_launcher::common::json_watch::watch_json(
                            multi_launcher::plugins::fav::FAV_FILE,
                            move || {
                                if callback_active.load(Ordering::Acquire) {
                                    callback_epoch.fetch_add(1, Ordering::AcqRel);
                                    let _ = callback_sender.try_send(());
                                }
                            },
                        ).ok();
                    } else if !needs_favorites && favorite_watcher.is_some() {
                        pinned_favorites_epoch.fetch_add(1, Ordering::AcqRel);
                        favorite_watcher = None;
                    }
                    let observed_epoch = pinned_favorites_epoch.load(Ordering::Acquire);
                    let mut pinned_favorites = needs_favorites.then(|| {
                        multi_launcher::plugins::fav::load_favs(multi_launcher::plugins::fav::FAV_FILE)
                            .ok().map(Arc::new)
                    }).flatten();
                    if pinned_favorites_epoch.load(Ordering::Acquire) != observed_epoch {
                        pinned_favorites = None;
                    }
                    let current_favorites = (observed_epoch, pinned_favorites.clone());
                    if last_favorites.as_ref() != Some(&current_favorites) {
                        favorite_revision = favorite_revision.wrapping_add(1);
                        last_favorites = Some(current_favorites);
                    }
                    let pinned_favorites_stamp = (favorite_watcher.is_some() && pinned_favorites.is_some())
                        .then_some((favorite_revision, observed_epoch));
                    let snapshot = Snapshot {
                        generation,
                        slots: slots.clone(),
                        layout: layout.clone(),
                        pinned_favorites,
                        pinned_favorites_stamp,
                    };
                    previous = Some(layout);
                    let mut published = state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    // The path or visibility may change during projection. Never
                    // republish receipts retired by a concurrent settings save.
                    if shared_policy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).revision
                        != policy_revision
                    {
                        continue;
                    }
                    *published = Some(Arc::new(snapshot));
                    drop(published);
                    wake.notify();
                    if receiver.recv().is_err() || !active.load(Ordering::Acquire) {
                        break;
                    }
                }
                drop(watcher);
            })
        };
        Self {
            default_location: Mutex::new(settings.default_location),
            policy,
            clipboard_path,
            clipboard_epoch,
            clipboard_history,
            system_snapshot,
            state,
            active,
            pinned_choices_subscribers,
            pinned_favorites_epoch,
            wake,
            sender,
            worker: Mutex::new(Some(worker)),
        }
    }

    fn policy(&self) -> SourcePolicy {
        self.policy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub(super) fn visibility(&self) -> (bool, bool, bool) {
        let policy = self.policy();
        (policy.enabled, policy.show_when_empty, policy.reduce_work_when_unfocused)
    }

    pub(super) fn enabled(&self) -> bool {
        self.policy().enabled
    }

    fn reduce_work_when_unfocused(&self) -> bool {
        self.policy().reduce_work_when_unfocused
    }

    pub(super) fn default_location(&self) -> Option<String> {
        self.default_location.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub(super) fn default_location_current(&self, displayed: &str) -> bool {
        self.default_location.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_deref() == Some(displayed)
    }

    fn set_preferences(
        &self,
        enabled: bool,
        show_when_empty: bool,
        reduce: bool,
        location: Option<String>,
        path: Option<std::path::PathBuf>,
    ) -> bool {
        // Take the same publication lock as worker-side action claims before
        // retiring the old generation, including a rapid off/on round trip.
        let mut published = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut policy = self.policy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut current = self.default_location.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed_path = path.filter(|next| next != policy.path.as_ref());
        if !self.active.load(Ordering::Acquire)
            || (changed_path.is_none() && *current == location && (policy.enabled, policy.show_when_empty, policy.reduce_work_when_unfocused)
                == (enabled, show_when_empty, reduce))
        {
            return false;
        }
        if changed_path.is_some() || policy.shows_dashboard() != (enabled && show_when_empty) {
            policy.revision = policy.revision.wrapping_add(1);
            *published = None;
        }
        if let Some(path) = changed_path {
            policy.path = Arc::new(path);
        }
        *current = location;
        drop(current);
        policy.enabled = enabled;
        policy.show_when_empty = show_when_empty;
        policy.reduce_work_when_unfocused = reduce;
        drop(policy);
        drop(published);
        self.request_reload();
        true
    }

    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn tempfile_mutation_origin(&self, card: TempfilesOrigin) -> TempfilesMutationOrigin {
        TempfilesMutationOrigin { card, state: self.state.clone(), active: self.active.clone() }
    }

    pub fn path(&self) -> std::path::PathBuf {
        self.policy().path.as_ref().clone()
    }

    pub fn request_reload(&self) {
        if self.active.load(Ordering::Acquire) {
            let _ = self.sender.try_send(());
        }
    }

    pub(super) fn subscribe_pinned_choices(&self) -> PinnedChoicesSubscription {
        if self.pinned_choices_subscribers.fetch_add(1, Ordering::AcqRel) == 0 {
            self.request_reload();
        }
        PinnedChoicesSubscription {
            count: self.pinned_choices_subscribers.clone(),
            sender: self.sender.clone(),
        }
    }

    pub(super) fn wake_pinned_choices(&self) {
        if self.pinned_choices_subscribers.load(Ordering::Acquire) > 0 {
            self.wake.notify();
        }
    }

    pub(super) fn pinned_choice_revision(&self) -> Option<u64> {
        let snapshot = self.snapshot()?;
        let (revision, observed) = snapshot.pinned_favorites_stamp?;
        (observed == self.pinned_favorites_epoch.load(Ordering::Acquire)).then_some(revision)
    }

    pub(super) fn pinned_choice_favorites(&self) -> Option<(u64, Arc<Vec<multi_launcher::plugins::fav::FavEntry>>)> {
        let snapshot = self.snapshot()?;
        let (revision, observed) = snapshot.pinned_favorites_stamp?;
        let favorites = snapshot.pinned_favorites.clone()?;
        (observed == self.pinned_favorites_epoch.load(Ordering::Acquire)).then_some((revision, favorites))
    }

    pub(super) fn radial_clipboard_rows(&self) -> Option<((u64, u64), Arc<Vec<String>>)> {
        self.current_clipboard_history().map(|snapshot| snapshot.rows_with_version())
    }

    pub(super) fn radial_data_snapshot(&self) -> Option<Arc<multi_launcher::dashboard::DashboardDataSnapshot>> {
        self.system_snapshot.snapshot()
    }

    fn claim(&self, predicate: impl FnOnce(&Snapshot) -> bool) -> bool {
        let snapshot = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.active.load(Ordering::Acquire) && snapshot.as_deref().is_some_and(predicate)
    }

    pub fn shutdown(&self) {
        {
            let _published = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.active.store(false, Ordering::Release);
        }
        let _ = self.sender.try_send(());
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = worker.join();
        }
        self.wake.close();
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(IntoElement)]
struct DashboardBody {
    root: WeakEntity<RootWindow>,
    width: f32,
    spacing: f32,
    jump: Option<DashboardJumpDraft>,
}

impl RenderOnce for DashboardBody {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                root.dashboard_body_owned(cx)
                    .then(|| root.build_dashboard_body(self.width, self.spacing, self.jump, window, cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| gpui::Empty.into_any_element())
    }
}

impl RootWindow {
    pub(super) fn apply_dashboard_preferences(
        &mut self,
        enabled: bool,
        show_when_empty: bool,
        reduce: bool,
        location: Option<String>,
        path: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let was_visible = self.dashboard_body_owned(cx);
        if !self.dashboard_source.set_preferences(enabled, show_when_empty, reduce, location, path) {
            return;
        }
        self.invalidate_dashboard_actions();
        if let Some(editor) = &self.dashboard_editor {
            editor.update(cx, |_, cx| cx.notify());
        }
        self.refresh_dashboard_timer_recent_limit();
        if was_visible != self.dashboard_body_owned(cx) {
            let query = self.query.read(cx).value().to_string();
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
        cx.notify();
    }

    pub(super) fn dashboard_needs_notes(&self) -> bool {
        self.dashboard_source.policy().shows_dashboard()
            && self.dashboard_source.snapshot().is_some_and(|layout| {
                layout.slots.iter().any(|slot| matches!(&slot.widget, Widget::RecentNotes(_) | Widget::NotesRecent { .. } | Widget::NotesGraph { .. } | Widget::NotesTags(_) | Widget::ContextLinks))
            })
    }

    pub(super) fn refresh_dashboard_recent_notes(&mut self, force: bool, cx: &mut Context<Self>) {
        self.refresh_dashboard_context_links(cx);
        self.refresh_dashboard_notes_tags(force, cx);
        let Some(layout) = self.dashboard_source.snapshot() else { return; };
        let configs: Vec<_> = layout.slots.iter().filter_map(|slot| match &slot.widget {
            Widget::RecentNotes(config) => Some((slot.identity.clone(), config.clone())),
            Widget::NotesRecent { config, .. } => Some((slot.identity.clone(), RecentNotesConfig {
                count: config.count, filter_tag: None, show_snippet: config.show_snippet,
                open_mode: NoteOpenMode::Panel,
            })),
            _ => None,
        }).collect();
        let has_graph = layout.slots.iter().any(|slot| matches!(&slot.widget, Widget::NotesGraph { .. }));
        if (configs.is_empty() && !has_graph) || !self.dashboard_source.policy().shows_dashboard()
            || self.restart_admission.is_fenced()
        {
            self.dashboard_ui.recent_notes_target = None;
            self.dashboard_ui.recent_notes = None;
            self.dashboard_ui.notes_graph.clear();
            return;
        }
        self.ensure_notes_owner(cx);
        let generation = layout.generation;
        let version = note::note_version();
        if !force && self.dashboard_ui.recent_notes_target == Some((generation, version)) {
            return;
        }
        self.dashboard_ui.recent_notes_target = Some((generation, version));
        self.dashboard_ui.recent_notes_request = self.dashboard_ui.recent_notes_request.wrapping_add(1);
        let request = self.dashboard_ui.recent_notes_request;
        let task = cx.background_executor().spawn(async move {
            let (version, notes) = note::note_cache_snapshot_with_version().map_err(|error| error.to_string())?;
            let unique_slugs = notes_recent::unique_slugs(&notes);
            let recent: Vec<_> = notes.iter().filter(|note| {
                configs.iter().any(|(_, config)| config.matches_tag(note))
            }).map(|note| {
                let modified = recent_note_modified_ts(note);
                (Arc::new(note.clone()), modified)
            }).collect();
            let rows = configs.into_iter().map(|(identity, config)| {
                (identity, project_recent_notes(&config, &recent))
            }).collect();
            Ok::<_, String>((version, rows, unique_slugs, Arc::new(notes)))
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                if root.restart_admission.is_fenced()
                    || root.dashboard_ui.recent_notes_request != request
                    || root.dashboard_ui.recent_notes_target != Some((generation, version))
                    || note::note_version() != version
                    || !root.dashboard_source.snapshot().is_some_and(|layout| layout.generation == generation)
                {
                    return;
                }
                let (rows, unique_slugs, notes) = match result {
                    Ok((current, rows, unique_slugs, notes)) if current == version => (Ok(rows), unique_slugs, notes),
                    Ok(_) => return,
                    Err(error) => (Err(error), Default::default(), Arc::new(Vec::new())),
                };
                if rows.is_ok() {
                    if let Some(layout) = root.dashboard_source.snapshot() {
                        root.dashboard_ui.notes_graph.sync(&layout, &notes, version);
                    }
                } else {
                    root.dashboard_ui.notes_graph.clear();
                }
                root.dashboard_ui.recent_notes = Some(RecentNotesSnapshot {
                    layout: generation, version, request, rows, unique_slugs,
                });
                cx.notify();
            });
        }).detach();
    }

    #[inline(never)]
    fn dashboard_recent_notes_tile(
        &mut self,
        slot: &Slot,
        config: &RecentNotesConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
        let mut tile = div().flex().flex_col().gap_1().min_h(px(0.0)).flex_1()
            .child(Label::new(slot_heading(&slot.identity)));
        let Some(notes) = self.dashboard_ui.recent_notes.as_ref().filter(|notes| {
            notes.layout == generation && notes.request == self.dashboard_ui.recent_notes_request
        }) else {
            return tile.child(Label::new("Loading notes…")).into_any_element();
        };
        let rows = match &notes.rows {
            Ok(rows) => rows.get(&slot.identity).map(Vec::as_slice).unwrap_or_default(),
            Err(error) => return tile.child(Label::new(format!("Could not load recent notes: {error}"))).into_any_element(),
        };
        if rows.is_empty() {
            return tile.child(Label::new("No notes found")).into_any_element();
        }
        let mut list = div().id("dashboard-recent-notes-list")
            .flex().flex_col().gap_1().min_h(px(0.0)).flex_1()
            .overflow_y_scroll().track_scroll(&scroll);
        for (index, row) in rows.iter().enumerate() {
            let origin = RecentNoteOrigin {
                slot: slot.identity.clone(),
                layout: generation,
                version: notes.version,
                request: notes.request,
                epoch,
                revision,
                index,
                mode: config.open_mode,
                note: row.note.clone(),
            };
            let (action, query_override) = row.action(config.open_mode);
            let label = row.title.clone();
            list = list.child(div().id(SharedString::from(format!("dashboard-recent-note-{index}")))
                .flex().flex_col().min_w(px(0.0)).flex_shrink_0().items_start()
                .child(Button::new("dashboard-recent-note-open").label(label.clone())
                    .accessibility_label(label.clone()).tooltip(label).small().tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if window.has_active_dialog(cx)
                            || !root.dashboard_recent_note_current(&origin, &origin.note, origin.version, window, cx)
                        {
                            return;
                        }
                        let Some(permit) = root.restart_admission.admit() else { return; };
                        match origin.mode {
                            NoteOpenMode::Panel => root.open_checked_note(
                                (*origin.note).clone(), origin.version,
                                note_editor::OpenOrigin::Dashboard { source: origin.clone() }, window, cx,
                            ),
                            NoteOpenMode::Query => {
                                if let Some(outcome) = manual_outcome(&action) {
                                    let _ = root.apply_query_set_outcome(outcome, permit, window, cx);
                                }
                            }
                            NoteOpenMode::Dialog => {
                                if let Some(query) = query_override.clone()
                                    && root.apply_query_set_outcome(CommandOutcome::query(query), permit, window, cx).is_ok()
                                {
                                    root.open_quick_notes(window, cx);
                                }
                            }
                        }
                    })))
                .children(config.show_snippet.then(|| Label::new(row.snippet.clone()).text_size(px(12.0))))
                .children((!row.note.tags.is_empty()).then(|| Label::new(format!("#{}", row.note.tags.join(" #"))).text_size(px(12.0))))
            );
        }
        tile = tile.child(list);
        tile.into_any_element()
    }

    pub(super) fn dashboard_recent_note_current(
        &self,
        origin: &RecentNoteOrigin,
        expected: &Note,
        version: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        !self.notes_membership_pending() && origin.note.as_ref() == expected
            && origin.version == version
            && note::note_version() == version
            && self.dashboard_ui.recent_notes_request == origin.request
            && self.dashboard_action_current(origin.layout, &origin.slot, origin.epoch, origin.revision, window, cx)
            && self.dashboard_ui.recent_notes.as_ref().is_some_and(|rows| {
                if origin.is_notes_graph() {
                    rows.layout == origin.layout && rows.version == origin.version && rows.request == origin.request
                        && rows.unique_slugs.contains(&origin.note.slug)
                        && self.dashboard_ui.notes_graph.matches(origin)
                } else { matching_recent_note(rows, origin) }
            })
            && self.dashboard_source.claim(|snapshot| {
                current_slot(snapshot, origin.layout, &origin.slot)
                    && snapshot.slots.iter().any(|slot| {
                        slot.identity == origin.slot && match &slot.widget {
                            Widget::RecentNotes(config) => config.open_mode == origin.mode && !origin.is_notes_recent(),
                            Widget::NotesRecent { .. } => origin.is_notes_recent() && origin.mode == NoteOpenMode::Panel,
                            Widget::NotesGraph { .. } => origin.is_notes_graph() && origin.mode == NoteOpenMode::Panel,
                            _ => false,
                        }
                    })
            })
    }

    pub(super) fn dashboard_body_owned(&self, cx: &App) -> bool {
        let policy = self.dashboard_source.policy();
        body_visible(
            policy.enabled,
            policy.show_when_empty,
            self.query.read(cx).value().as_str(),
        )
    }

    pub(super) fn invalidate_dashboard_actions(&mut self) {
        self.invalidate_dashboard_actions_inner(false, false, false);
    }

    pub(super) fn invalidate_dashboard_actions_on_deactivation(&mut self) {
        let preserve_process_handoff = self.external_launch.dashboard_process_handoff_current();
        let preserve_window_handoff = self.external_launch.dashboard_window_handoff_current();
        let preserve_layout_picker = self.preserve_dashboard_layout_picker_on_deactivation();
        self.invalidate_dashboard_actions_inner(preserve_process_handoff, preserve_window_handoff, preserve_layout_picker);
    }

    fn invalidate_dashboard_actions_inner(&mut self, preserve_process_handoff: bool, preserve_window_handoff: bool, preserve_layout_picker: bool) {
        self.recycle_clean.retire_dashboard();
        self.dashboard_ui.now_playing.revoke();
        if preserve_window_handoff { self.dashboard_ui.windows.revoke_paint(); }
        else { self.dashboard_ui.windows.revoke(); }
        if preserve_process_handoff {
            self.dashboard_ui.processes.revoke_paint();
        } else {
            self.dashboard_ui.processes.revoke();
        }
        self.dashboard_ui.scratchpad.revoke_copy();
        self.revoke_dashboard_gesture_mutation();
        self.dashboard_epoch = self.dashboard_epoch.wrapping_add(1);
        self.retire_dashboard_pending_quick_tool();
        self.retire_dashboard_pinned_jump();
        self.dashboard_ui.notes_tags.clear();
        self.dashboard_ui.todo.cancel_pending();
        self.dashboard_ui.calendar.cancel_pending();
        self.dashboard_ui.tempfiles.cancel_pending();
        self.dashboard_ui.browser_tabs.cancel_pending();
        self.dashboard_ui.pinned_results.cancel_pending();
        self.dashboard_ui.system_status.clear();
        self.dashboard_ui.system_actions.clear();
        if !preserve_layout_picker { self.dashboard_ui.layouts.retire(); }
        self.dashboard_ui.recycle_bin.clear();
        self.dashboard_ui.gesture_health.clear();
        self.retire_dashboard_brightness();
        self.dashboard_ui.volume.clear();
        self.dashboard_source.system_snapshot.visibility(false, &self.dashboard_source.sender);
    }

    pub(super) fn dashboard_timer_origin_current(
        &self,
        origin: &TimerActionOrigin,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dashboard_action_current(
            origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx,
        ) && origin.layout_current()
    }

    fn dashboard_action_current(
        &self,
        generation: u64,
        identity: &SlotIdentity,
        epoch: u64,
        revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dashboard_scope_current(generation, identity, epoch, revision, window, cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    fn dashboard_scope_current(
        &self,
        generation: u64,
        identity: &SlotIdentity,
        epoch: u64,
        revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dashboard_body_owned(cx)
            && !self.restart_admission.is_fenced()
            && self.dashboard_epoch == epoch
            && self
                .root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && window.is_window_active()
            && self.native_window.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &self.root_visibility,
                        revision,
                        Some(native),
                        false,
                    )
            })
            && self
                .dashboard_source
                .snapshot()
                .is_some_and(|snapshot| current_slot(&snapshot, generation, identity))
    }

    fn dashboard_heartbeat(&self) -> Duration {
        let eligible = self.root_visibility.visible.load(Ordering::Acquire)
            && (!self.dashboard_source.reduce_work_when_unfocused()
                || self.root_visibility.active.load(Ordering::Acquire));
        let now = std::time::Instant::now();
        let ordinary = self.dashboard_ui.pinned_results.heartbeat(eligible, now);
        let heartbeat = self.dashboard_source.snapshot().and_then(|snapshot|
            self.dashboard_ui.system_status.heartbeat(&snapshot.slots, snapshot.generation, eligible, now)
        ).map_or(ordinary, |wait| ordinary.min(wait))
            .min(self.dashboard_source.snapshot().and_then(|snapshot|
                self.dashboard_ui.recycle_bin.heartbeat(&snapshot.slots, snapshot.generation, eligible, now)
            ).unwrap_or(ordinary))
            .min(self.dashboard_source.snapshot().and_then(|snapshot|
                self.dashboard_ui.system_actions.heartbeat(&snapshot.slots, snapshot.generation, eligible && self.system_membership_enabled(), now)
            ).unwrap_or(ordinary))
            .min(self.dashboard_source.snapshot().and_then(|snapshot|
                self.dashboard_ui.layouts.heartbeat(&snapshot.slots, snapshot.generation, eligible, now)
            ).unwrap_or(ordinary))
            .min(self.dashboard_ui.gesture_health.heartbeat(eligible, now))
            .min(self.dashboard_ui.volume.heartbeat(eligible, now));
        let heartbeat = if eligible && self.dashboard_source.snapshot().is_some_and(|snapshot| diagnostics::configured(&snapshot.slots)) {
            heartbeat.min(multi_launcher::dashboard::DIAGNOSTICS_REFRESH_INTERVAL)
        } else { heartbeat };
        if eligible && self.dashboard_ui.notes_graph.needs_tick() {
            heartbeat.min(Duration::from_millis(16))
        } else { heartbeat }
    }

    fn drive_dashboard_system(&mut self, snapshot: &Snapshot, visible: bool) {
        self.drive_dashboard_system_actions(snapshot, visible);
        self.dashboard_source.system_snapshot.visibility(visible, &self.dashboard_source.sender);
        if self.dashboard_ui.gesture_health.drive(&snapshot.slots, snapshot.generation, visible, std::time::Instant::now()) {
            self.dashboard_source.system_snapshot.request(snapshot.generation, &self.dashboard_source.sender);
            self.dashboard_source.system_snapshot.refresh_gestures(&self.dashboard_source.sender);
        }
        if self.dashboard_ui.system_status.drive(&snapshot.slots, snapshot.generation, visible, std::time::Instant::now()) {
            self.dashboard_source.system_snapshot.request(snapshot.generation, &self.dashboard_source.sender);
            self.dashboard_source.system_snapshot.refresh(&self.dashboard_source.sender);
        }
        self.dashboard_ui.recycle_bin.drive(&snapshot.slots, snapshot.generation, visible,
            std::time::Instant::now(), &self.dashboard_source.system_snapshot, &self.dashboard_source.sender);
    }

    pub(super) fn dashboard_tick(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_ticking {
            return;
        }
        self.dashboard_ticking = true;
        let mut delay = self.dashboard_heartbeat();
        cx.spawn(async move |root, cx| {
            loop {
                cx.background_executor().timer(delay).await;
                let next = root
                    .update(cx, |root, cx| {
                        if let Some(snapshot) = root.dashboard_source.snapshot() {
                            let visible = root.root_visibility.visible.load(Ordering::Acquire)
                                && root.dashboard_body_owned(cx)
                                && (!root.dashboard_source.reduce_work_when_unfocused()
                                    || root.root_visibility.active.load(Ordering::Acquire));
                            root.drive_dashboard_system(&snapshot, visible);
                            root.drive_dashboard_layouts(&snapshot, visible, cx);
                            root.drive_dashboard_volume(&snapshot, visible, cx);
                            root.drive_dashboard_processes(false, cx);
                            root.drive_dashboard_windows(false, cx);
                            root.sample_dashboard_diagnostics(&snapshot, visible);
                            if visible { root.dashboard_ui.notes_graph.step(); }
                        }
                        let keep = root.root_visibility.visible.load(Ordering::Acquire)
                            && root.dashboard_body_owned(cx)
                            && root.dashboard_source.snapshot().is_some_and(|snapshot| {
                                (root.dashboard_timer_rows.iter().any(|row| !row.paused)
                                    && snapshot.slots.iter().any(|slot| matches!(&slot.widget, Widget::Timers(_))))
                                    || ((!root.dashboard_source.reduce_work_when_unfocused()
                                        || root.root_visibility.active.load(Ordering::Acquire))
                                        && (diagnostics::configured(&snapshot.slots) || root.dashboard_ui.notes_graph.needs_tick() || root.dashboard_ui.tempfiles.needs_tick(&snapshot)
                                             || browser_tabs::needs_tick(&snapshot, root.browser_tabs_membership_enabled()) || stopwatch::needs_tick(&snapshot)
                                             || command_history::enabled(&snapshot)
                                             || calendar::enabled(&snapshot)
                                             || (process_list::enabled(&snapshot) && root.dashboard_processes_enabled())
                                             || (window_list::enabled(&snapshot) && root.window_search_membership_enabled())
                                             || root.dashboard_ui.system_status.heartbeat(
                                                 &snapshot.slots, snapshot.generation, true, std::time::Instant::now()).is_some()
                                             || (root.system_membership_enabled() && root.dashboard_ui.system_actions.heartbeat(
                                                 &snapshot.slots, snapshot.generation, true, std::time::Instant::now()).is_some())
                                             || root.dashboard_ui.layouts.heartbeat(
                                                 &snapshot.slots, snapshot.generation, true, std::time::Instant::now()).is_some()
                                             || root.dashboard_ui.recycle_bin.heartbeat(
                                                 &snapshot.slots, snapshot.generation, true, std::time::Instant::now()).is_some()
                                             || root.dashboard_ui.volume.needs_tick() || root.dashboard_ui.pinned_results.needs_tick()))
                            });
                        if !keep {
                            root.dashboard_ticking = false;
                        }
                        cx.notify();
                        keep.then(|| root.dashboard_heartbeat())
                    })
                    .ok().flatten();
                let Some(next) = next else { break; };
                delay = next;
            }
        })
        .detach();
    }

    fn retire_clipboard_scrollbar_drags(&self) {
        for drag_in_progress in self.dashboard_ui.clipboard_scrollbar_dragging.values() {
            drag_in_progress.set(false);
        }
    }

    pub(super) fn render_dashboard(
        &mut self,
        width: f32,
        spacing: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> (Option<AnyElement>, Option<DashboardJumpDraft>) {
        self.prune_todo_filter_popup(window, cx);
        let body_owned = self.dashboard_body_owned(cx);
        if !body_owned || !self.root_visibility.visible.load(Ordering::Acquire) {
            self.dashboard_ui.diagnostics.clear();
            self.dashboard_ui.processes.revoke();
            self.dashboard_ui.windows.revoke();
            if self.root_visibility.visible.load(Ordering::Acquire) {
                self.dashboard_ui.scratchpad.revoke_dashboard_copy();
            } else {
                self.dashboard_ui.scratchpad.revoke_copy();
            }
            self.retire_clipboard_scrollbar_drags();
            self.retire_dashboard_brightness();
            self.dashboard_ui.volume.clear();
            self.dashboard_ui.system_status.clear();
            self.dashboard_ui.system_actions.clear();
            self.dashboard_ui.layouts.retire();
            self.dashboard_ui.recycle_bin.clear();
            self.dashboard_source.system_snapshot.visibility(false, &self.dashboard_source.sender);
        }
        if !body_owned { return (None, None); }
        let jump = self.dashboard_source.snapshot().and_then(|snapshot| {
            let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
            self.begin_dashboard_pinned_jump(snapshot.generation, self.dashboard_epoch, revision, window)
        });
        // GPUI lays out the child after the launcher render method has returned.
        (Some(DashboardBody {
            root: cx.weak_entity(),
            width,
            spacing,
            jump: jump.clone(),
        }.into_any_element()), jump)
    }

    fn build_dashboard_body(
        &mut self,
        width: f32,
        spacing: f32,
        jump: Option<DashboardJumpDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(snapshot) = self.dashboard_source.snapshot() else {
            self.retire_clipboard_scrollbar_drags();
            return div()
                .id("dashboard-body")
                .role(Role::Group)
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    div()
                        .id("dashboard-loading")
                        .role(Role::Status)
                        .child(Label::new("Loading Dashboard…")),
                )
                .into_any_element();
        };
        self.prepare_dashboard_scratchpad(&snapshot, window, cx);
        self.drive_dashboard_processes(false, cx);
        self.drive_dashboard_windows(false, cx);
        let has_timers = snapshot
            .slots
            .iter()
            .any(|slot| matches!(&slot.widget, Widget::Timers(_)));
        let live_timers = self.timer_session.as_ref()
            .filter(|_| has_timers && !self.timer_busy.load(Ordering::Acquire))
            .and_then(|session| session.try_rows());
        let timer_rows_current = live_timers.is_some();
        if let Some(rows) = live_timers {
            self.dashboard_timer_rows = rows;
        }
        let running = running_rows(&self.dashboard_timer_rows, usize::MAX);
        let recent_timers = if self.timer_completion_dialog_enabled() {
            None
        } else {
            self.timer_session.as_ref().and_then(|session| self.timer_finished.recent_messages(session))
        };
        if has_timers && !running.is_empty() && self.root_visibility.visible.load(Ordering::Acquire)
        {
            self.dashboard_tick(cx);
        }
        let metrics = appearance::current(cx).metrics;
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        let columns = f32::from(snapshot.layout.config.grid.cols.max(1));
        let rows = f32::from(snapshot.layout.config.grid.rows.max(1));
        let epoch = self.dashboard_epoch;
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let mut live_slots = HashSet::new();
        let mut live_clipboard_history = HashSet::new();
        let mut live_focuses = HashSet::new();
        let mut body = div()
            .id("dashboard-body")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .flex_1()
            .min_h(px(0.0));
        let generation = snapshot.generation;
        let system_visible = self.root_visibility.visible.load(Ordering::Acquire)
            && (!self.dashboard_source.reduce_work_when_unfocused() || window.is_window_active());
        self.sample_dashboard_diagnostics(&snapshot, system_visible);
        self.record_dashboard_diagnostics_render(window, cx);
        if system_visible && diagnostics::configured(&snapshot.slots) { self.dashboard_tick(cx); }
        self.drive_dashboard_system(&snapshot, system_visible);
        self.drive_dashboard_layouts(&snapshot, system_visible, cx);
        self.drive_dashboard_volume(&snapshot, system_visible, cx);
        self.refresh_dashboard_calendar(&snapshot, cx);
        let jump = jump.filter(|draft| self.dashboard_jump_draft_matches(draft, generation));
        let system_snapshot = if system_visible && snapshot.slots.iter().any(system_snapshot::enabled) {
            self.dashboard_source.system_snapshot.request(generation, &self.dashboard_source.sender);
            self.dashboard_source.system_snapshot.snapshot()
        } else {
            None
        };
        let has_history_card = command_history::enabled(&snapshot);
        self.refresh_dashboard_history_pins(has_history_card, window, cx);
        let history = snapshot.slots.iter().any(|slot| matches!(&slot.widget, Widget::RecentCommands(_))
            || matches!(&slot.widget, Widget::CommandHistory(config) if !config.show_pinned_only))
            .then(recent_commands::history_snapshot).flatten();
        if jump.is_some() {
            self.bind_dashboard_command_jump(history.as_ref(), snapshot.pinned_favorites_stamp, cx);
        }
        for (index, warning) in snapshot.layout.warnings.iter().enumerate() {
            body = body.child(
                Label::new(warning.clone())
                    .id(SharedString::from(format!("dashboard-warning-{index}"))),
            );
        }
        let mut grid = div()
            .id("dashboard-grid")
            .relative()
            .mt(px(3.0))
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden();
        let mut entries: Vec<_> = snapshot.slots.iter().enumerate().collect();
        entries.sort_by_key(|(_, slot)| (slot.row, slot.col));
        let measure_diagnostics = system_visible
            && (self.show_dashboard_diagnostics || diagnostics::configured(&snapshot.slots));
        for (slot_index, slot) in entries {
            // Measure GPUI card construction only while Diagnostics is visible.
            let diagnostic_start = measure_diagnostics.then(std::time::Instant::now);
            let card_width = width * slot.col_span as f32 / columns;
            let framed_card_padding_x = 6.0;
            let framed_card = matches!(
                &slot.widget,
                Widget::RecentCommands(_) | Widget::CommandHistory(_) | Widget::PinnedCommands(_) | Widget::FrequentCommands(_)
                    | Widget::ClipboardSnippets(_) | Widget::SnippetsFavorites { .. } | Widget::ClipboardRecent { .. } | Widget::QuickTools { .. } | Widget::Weather(_)
                    | Widget::PinnedResults(_) | Widget::QueryList(_) | Widget::Scratchpad { .. } | Widget::Calendar(_) | Widget::ContextLinks
                    | Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. }
            );
            let card_heading = framed_card.then(|| slot_heading(&slot.identity));
            let mut card = div()
                .id(SharedString::from(format!(
                    "dashboard-slot-{}-{slot_index}",
                    snapshot.generation
                )))
                .absolute()
                .left(gpui::relative(slot.col as f32 / columns))
                .top(gpui::relative(slot.row as f32 / rows))
                .w(gpui::relative(slot.col_span as f32 / columns))
                .h(gpui::relative(slot.row_span as f32 / rows))
                .border_1()
                .border_color(border)
                .rounded_sm()
                .p_1()
                .when(framed_card, |card| card.px(px(framed_card_padding_x)).pt(px(10.0)))
                .flex()
                .flex_col()
                .gap_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .when(framed_card, |card| card.overflow_hidden())
                .when(!framed_card, |card| card.overflow_y_scroll());
            let results = pinned_query_results::Spec::from_widget(&slot.widget).map(|spec| {
                self.dashboard_query_results_tile(
                    slot, &spec, generation, epoch, revision, jump.clone(), window, cx,
                )
            }).or_else(|| {
                matches!(&slot.widget, Widget::Scratchpad { .. }).then(|| {
                    self.dashboard_scratchpad_tile(slot, generation, epoch, revision, jump.clone(), cx)
                })
            });
            let (refresh, results) = results.unzip();
            card = card.when_some(card_heading, |card, heading| {
                card.child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .when(refresh.is_some(), |header| header.flex().items_center().gap_2())
                        .child(Label::new(heading).text_size(px(metrics.heading_text_size)))
                        .children(refresh),
                )
            });
            match &slot.widget {
                Widget::Diagnostics => {
                    card = card.child(self.dashboard_ui.diagnostics.tile(&slot.identity));
                }
                Widget::Calendar(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_calendar_tile(slot, config, generation, epoch, revision, jump.clone(), cx)));
                }
                Widget::ClipboardSnippets(_) | Widget::ClipboardRecent { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let drag_in_progress = self.dashboard_ui.clipboard_scrollbar_dragging
                        .entry(slot.identity.clone())
                        .or_insert_with(|| Rc::new(Cell::new(false)))
                        .clone();
                    if slot.overflow == OverflowMode::Clip { drag_in_progress.set(false); }
                    live_clipboard_history.insert(slot.identity.clone());
                    let history_scroll = self.dashboard_ui.clipboard_history_scroll.entry(slot.identity.clone()).or_default().clone();
                    let foreground = appearance::to_hsla(appearance::current(cx).palette.primary_text);
                    let history = self.dashboard_clipboard_history_tile(slot, generation, epoch, revision, &history_scroll, cx);
                    let extra = match &slot.widget {
                        Widget::ClipboardSnippets(config) => Some([
                            self.dashboard_clipboard_snippets_tile(slot, config, generation, epoch, revision, cx),
                            system_snapshot::tile(config, system_snapshot.as_deref(), cx),
                        ]),
                        _ => None,
                    };
                    card = card.child(clipboard_history::card_viewport(
                        slot.overflow, &scroll, &drag_in_progress, slot_index, foreground,
                        std::iter::once(history).chain(extra.into_iter().flatten()),
                    ));
                }
                Widget::SystemStatus(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let identity = slot.identity.clone();
                    let refresh = Button::new(SharedString::from(format!("dashboard-system-refresh-{slot_index}")))
                        .label("Refresh").small().on_click(cx.listener(move |root, _, window, cx| {
                            if !window.has_active_dialog(cx)
                                && root.dashboard_action_current(generation, &identity, epoch, revision, window, cx)
                            {
                                root.dashboard_ui.system_status.request(&identity);
                                if let Some(snapshot) = root.dashboard_source.snapshot() {
                                    root.drive_dashboard_system(&snapshot, true);
                                }
                                root.dashboard_tick(cx);
                                cx.notify();
                            }
                        }));
                    let refresh = self.dashboard_ui.pinned_commands.wrap_card_control(
                        refresh, &slot.identity, pinned_commands::CardControl::Refresh, jump.clone(), cx);
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(system_snapshot::status_tile(&slot.identity, config, system_snapshot.as_deref(), refresh)));
                }
                Widget::PluginHome { config, valid } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_plugin_home_tile(slot, config, *valid, generation, epoch, revision, cx)));
                }
                Widget::RecycleBin { config: _, valid } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_recycle_bin_tile(slot, *valid, generation, epoch, revision, jump.clone(), cx)));
                }
                Widget::NowPlaying { config, valid } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_now_playing_tile(slot, config, *valid, generation, epoch, revision, jump.clone(), cx)));
                }
                Widget::SystemControls { valid, .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_system_controls_tile(slot, *valid, generation, epoch, revision, window, cx)));
                }
                Widget::SystemActions { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_system_actions_tile(slot, generation, epoch, revision, jump.clone(), cx)));
                }
                Widget::Layouts { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_layouts_tile(slot, generation, epoch, revision, cx)));
                }
                Widget::Volume(_) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_volume_tile(slot, generation, epoch, revision, window, cx)));
                }
                Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_gesture_cards_tile(slot, generation, epoch, revision, system_snapshot.as_deref(), cx)));
                }
                Widget::GestureHealth => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let add_available = self.dashboard_gesture_add_available(cx);
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(gesture_health::tile(&slot.identity, system_snapshot.as_deref(), |target| {
                            let identity = slot.identity.clone();
                            Button::new(SharedString::from(format!("dashboard-gesture-{slot_index}-{}", target.label())))
                                .label(target.label()).small().disabled(target == gesture_health::Target::Add && !add_available)
                                .on_click(cx.listener(move |root, _, window, cx| {
                                    root.dispatch_dashboard_gesture(target, generation, &identity, epoch, revision, window, cx);
                                })).into_any_element()
                        })));
                }
                Widget::Todo(_) | Widget::TodoFocus(_) => {
                    live_slots.insert(slot.identity.clone());
                    card = card.child(todo::TodoCard::new(
                        cx.weak_entity(), slot.clone(), snapshot.generation, epoch, revision, jump.clone(),
                    ));
                }
                Widget::ContextLinks => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_context_links_tile(slot, snapshot.generation, epoch, revision, cx)));
                }
                Widget::Tempfiles(config) => {
                    live_slots.insert(slot.identity.clone());
                    card = card.child(self.dashboard_tempfile_tile(slot, config, generation, epoch, revision, jump.clone(), window, cx));
                }
                Widget::NotesTags(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_notes_tags_tile(slot, config, snapshot.generation, epoch, revision, cx)));
                }
                Widget::RecentNotes(config) => {
                    live_slots.insert(slot.identity.clone());
                    card = card.child(self.dashboard_recent_notes_tile(slot, config, snapshot.generation, epoch, revision, cx));
                }
                Widget::NotesRecent { config, .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_notes_recent_tile(slot, config, snapshot.generation, epoch, revision, cx)));
                }
                Widget::NotesGraph { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_notes_graph_tile(slot, generation, epoch, revision, cx)));
                    if self.dashboard_ui.notes_graph.needs_tick()
                        && self.root_visibility.visible.load(Ordering::Acquire)
                        && (!self.dashboard_source.reduce_work_when_unfocused() || window.is_window_active())
                    { self.dashboard_tick(cx); }
                }
                Widget::Scratchpad { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index).children(results));
                }
                Widget::Processes { config, valid } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_process_list_tile(slot, config, *valid, generation, epoch, revision, cx)));
                    self.dashboard_tick(cx);
                }
                Widget::Windows { .. } | Widget::WindowsOverview { .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_window_list_tile(slot, generation, epoch, revision, cx)));
                    self.dashboard_tick(cx);
                }
                Widget::Weather(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let viewport = command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_weather_tile(slot, config, generation, epoch, revision, cx));
                    card = card.child(viewport);
                }
                Widget::CommandHistory(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_command_history_tile(
                            slot, config, generation, epoch, revision, history.as_ref(), jump.clone(), window, cx,
                        )));
                }
                Widget::RecentCommands(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let viewport = command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_recent_commands_tile(
                            slot, config, generation, epoch, revision, history.as_ref(), jump.clone(), cx,
                        ));
                    card = card.child(viewport);
                }
                Widget::PinnedResults(_) | Widget::QueryList(_) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let both_axes = matches!(&slot.widget, Widget::QueryList(_)) && slot.overflow != OverflowMode::Clip;
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .when(both_axes, |viewport| viewport.overflow_x_scroll()).children(results));
                }
                Widget::PinnedCommands(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let viewport = command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_pinned_commands_tile(
                            slot, config, generation, epoch, revision, snapshot.pinned_favorites.as_ref(),
                            snapshot.pinned_favorites_stamp.map(|(revision, _)| revision),
                            jump.clone(), cx,
                        ));
                    card = card.child(viewport);
                }
                Widget::SnippetsFavorites { config, .. } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    card = card.child(command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_snippets_favorites_tile(slot, config, generation, epoch, revision,
                            snapshot.pinned_favorites.as_ref(), snapshot.pinned_favorites_stamp, cx)));
                }
                Widget::FrequentCommands(config) => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self.dashboard_ui.slots.entry(slot.identity.clone()).or_default().clone();
                    let viewport = command_viewport(slot.overflow, &scroll, slot_index)
                        .child(self.dashboard_frequent_commands_tile(
                            slot, config, generation, epoch, revision, cx,
                        ));
                    card = card.child(viewport);
                }
                Widget::BrowserTabs(config) => {
                    card = card.child(browser_tabs::render(&mut self.dashboard_ui.browser_tabs, slot, snapshot.generation, epoch, revision, slot_index, config, self.search_catalog.providers.browser_tabs.settings(), super::browser_tabs::enabled(plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending).as_deref(), self.enabled_capabilities.as_ref()), self.root_visibility.visible.load(Ordering::Acquire), cx));
                }
                Widget::Stopwatch(config) => {
                    card = card.child(stopwatch::render(
                        &mut self.dashboard_ui.stopwatch, slot, snapshot.generation, epoch, revision, slot_index, config, cx,
                    ));
                }
                Widget::Timers(config) => {
                    let identity = slot.identity.clone();
                    let generation = snapshot.generation;
                    let heading = slot_heading(&identity);
                    let new_timer = Button::new(SharedString::from(format!(
                            "dashboard-new-timer-{slot_index}"
                        )))
                        .label("New Timer")
                        .small()
                        .on_click(cx.listener(move |root, _, window, cx| {
                            if window.has_active_dialog(cx)
                                || !root.dashboard_action_current(
                                    generation, &identity, epoch, revision, window, cx,
                                )
                            {
                                return;
                            }
                            if let Some(_permit) = root.restart_admission.admit()
                                && root.dashboard_source.claim(|snapshot| {
                                    current_slot(snapshot, generation, &identity)
                                        && snapshot.slots.iter().any(|slot| {
                                            slot.identity == identity
                                                && matches!(
                                                    &slot.widget,
                                                    Widget::Timers(_)
                                                )
                                        })
                                })
                            {
                                root.open_timer(false, window, cx);
                            }
                        }));
                    let new_timer = self.wrap_dashboard_jump_new_timer(
                        new_timer, &slot.identity, jump.clone(), cx,
                    );
                    card = card.child(div().flex().items_center().gap_2()
                        .child(Label::new(heading).text_size(px(metrics.heading_text_size)))
                        .child(new_timer));
                    if running.is_empty() {
                        card = card.child(Label::new("No running timers"));
                    }
                    let projection = self.timer_session.clone().map(|session| {
                        active_timers::Projection::new(session, &running, config.count, timer_rows_current)
                    });
                    if jump.is_some() && let Some(card) = &projection {
                        self.dashboard_ui.pinned_commands.bind_timer_card(&slot.identity, card.clone(), cx);
                    }
                    let origin = TimerActionOrigin {
                        source: self.dashboard_source.clone(),
                        slot: slot.identity.clone(),
                        generation,
                        epoch,
                        revision,
                    };
                    for (index, timer) in running.iter().take(config.count).enumerate() {
                        use multi_launcher::plugins::timer_session::DashboardTimerAction;
                        let Some(projection) = &projection else { break; };
                        let time = format_remaining(timer.remaining);
                        let mut button = |operation| self.dashboard_timer_button(
                            &origin, projection, slot_index, index, operation, jump.clone(), cx,
                        );
                        let row = div()
                            .id(SharedString::from(format!("dashboard-timer-{slot_index}-{}-{}", timer.id, timer.generation)))
                            .flex().items_center().gap_x(px(4.0))
                            .child(Label::new(format!("{} – {time} left", timer.label)))
                            .child(Label::new(multi_launcher::plugins::timer::format_ts(timer.start_ts))
                                .text_size(px(metrics.small_text_size)));
                        card = card.child(row.child(button(DashboardTimerAction::Pause(timer.id)))
                            .child(button(DashboardTimerAction::Cancel(timer.id))));
                    }
                    if config.show_completed_recently
                        && let Some(recent_timers) = recent_timers.as_ref().filter(|messages| !messages.is_empty())
                    {
                        card = card.child(
                            div().flex().flex_col().gap_1().border_t_1().border_color(border).pt_1()
                                .child(Label::new("Recently completed"))
                                .children(recent_timers.iter().take(config.count).enumerate().map(|(index, message)| {
                                    Label::new(message.clone()).text_size(px(metrics.small_text_size)).id(SharedString::from(format!("dashboard-timer-completed-{slot_index}-{index}")))
                                })),
                        );
                    }
                }
                Widget::QuickTools { config, actions } => {
                    live_slots.insert(slot.identity.clone());
                    let scroll = self
                        .dashboard_ui
                        .slots
                        .entry(slot.identity.clone())
                        .or_default()
                        .clone();
                    if actions.is_empty() {
                        grid = grid.child(card.child(Label::new("Add tools in the widget settings.")));
                        continue;
                    }
                    let viewport_width = (card_width - 2.0 * (framed_card_padding_x + 1.0)).max(0.0);
                    let per_row = multi_launcher::dashboard::widgets::effective_columns(
                        config.preferred_columns,
                        viewport_width,
                        spacing,
                    ).min(actions.len());
                    let horizontal_gaps = spacing * per_row.saturating_sub(1) as f32;
                    let cell_width = ((viewport_width - horizontal_gaps) / per_row as f32).max(0.0);
                    let row_height = metrics.row_min_height.max(metrics.body_text_size + 2.0 * metrics.button_padding_y);
                    let visible_rows = config.visible_rows.max(1);
                    let scroll_height = row_height * visible_rows as f32
                        + metrics.item_spacing_y * visible_rows.saturating_sub(1) as f32;
                    let mut tools = div()
                        .id(SharedString::from(format!("dashboard-tools-{slot_index}")))
                        .flex()
                        .flex_col()
                        .gap_y(px(metrics.item_spacing_y))
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .max_h(px(scroll_height));
                    for (tool_row_index, chunk) in actions.chunks(per_row).enumerate() {
                        let mut tool_row = div().flex().flex_shrink_0().gap_x(px(spacing)).w_full();
                        for (column, tool) in chunk.iter().enumerate() {
                            let identity = slot.identity.clone();
                            let generation = snapshot.generation;
                            let index = tool.index;
                            let occurrence = tool.occurrence;
                            let focus_key = (identity.clone(), index, occurrence);
                            live_focuses.insert(focus_key.clone());
                            let stamp = (generation, epoch, revision, tool_row_index);
                            let existing = self.dashboard_ui.focuses.remove(&focus_key);
                            let focus = existing
                                .as_ref()
                                .map(|entry| entry.handle.clone())
                                .unwrap_or_else(|| cx.focus_handle());
                            let entry = if let Some(entry) =
                                existing.filter(|entry| entry.stamp == stamp)
                            {
                                entry
                            } else {
                                let focus_identity = identity.clone();
                                let inner = scroll.clone();
                                let subscription =
                                    cx.on_focus(&focus, window, move |root, window, cx| {
                                        if root.dashboard_action_current(
                                            generation,
                                            &focus_identity,
                                            epoch,
                                            revision,
                                            window,
                                            cx,
                                        ) {
                                            inner.scroll_to_item(tool_row_index);
                                            cx.notify();
                                        }
                                    });
                                ToolFocus {
                                    handle: focus.clone(),
                                    _subscription: subscription,
                                    stamp,
                                }
                            };
                            self.dashboard_ui.focuses.insert(focus_key, entry);
                            let action = tool.action.action.clone();
                            let label = action.label.clone();
                            let auto = tool.action.query_override.is_none();
                            let painted = snapshot.clone();
                            let button = Button::new(SharedString::from(format!(
                                        "dashboard-tool-{slot_index}-{index}-{occurrence}"
                                    )))
                                    .map(|button| if auto {
                                        button.accessibility_label(format!("{label} — Auto submit enabled"))
                                            .tooltip(format!("{label} ↵\nAuto submit enabled"))
                                            .child(div().flex_1().min_w(px(0.)).text_ellipsis().child(label))
                                            .child("↵")
                                    } else {
                                        button.accessibility_label(label.clone()).label(label.clone()).tooltip(label)
                                    })
                                    .track_focus(&focus)
                                    .small()
                                    .w(px(cell_width))
                                    .h(px(row_height))
                                    .flex_shrink_0()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .on_click(cx.listener(move |root, _, window, cx| {
                                        if window.has_active_dialog(cx) || window.has_active_prompt()
                                            || !root.dashboard_action_current(
                                                generation, &identity, epoch, revision, window, cx,
                                            )
                                        {
                                            return;
                                        }
                                        if auto {
                                            root.submit_dashboard_quick_tool(
                                                &painted, &identity, index, occurrence, &action,
                                                epoch, revision, window, cx,
                                            );
                                            return;
                                        }
                                        let Some(outcome) = manual_outcome(&action) else {
                                            return;
                                        };
                                        if let Some(permit) = root.restart_admission.admit()
                                            && root.dashboard_source.claim(|snapshot| {
                                                matching_tool(
                                                    snapshot, generation, &identity, index,
                                                    occurrence, &action,
                                                )
                                            })
                                        {
                                            let _ = root.apply_query_set_outcome(
                                                outcome, permit, window, cx,
                                            );
                                        }
                                    }));
                            let button = self.wrap_dashboard_jump_quick_tool(
                                button,
                                &slot.identity,
                                generation,
                                epoch,
                                revision,
                                tool,
                                tool_row_index * per_row + column,
                                &focus,
                                jump.clone(),
                                cx,
                            );
                            tool_row = tool_row.child(button);
                        }
                        tools = tools.child(tool_row);
                    }
                    card = card.child(tools);
                }
            }
            if let Some(start) = diagnostic_start {
                self.dashboard_ui.diagnostics.record(&slot.identity, start, std::time::Instant::now());
            }
            grid = grid.child(card);
        }
        self.dashboard_ui
            .slots
            .retain(|key, _| live_slots.contains(key));
        for (key, drag_in_progress) in &self.dashboard_ui.clipboard_scrollbar_dragging {
            if !live_clipboard_history.contains(key) { drag_in_progress.set(false); }
        }
        self.dashboard_ui.clipboard_scrollbar_dragging
            .retain(|key, _| live_clipboard_history.contains(key));
        self.dashboard_ui.clipboard_history_scroll.retain(|key, _| live_clipboard_history.contains(key));
        self.dashboard_ui.todo.retain(&live_slots);
        self.dashboard_ui.calendar.retain(&live_slots);
        self.dashboard_ui.tempfiles.retain(&live_slots);
        self.dashboard_ui.stopwatch.retain(&snapshot);
        self.dashboard_ui.browser_tabs.retain(&snapshot);
        self.dashboard_ui.pinned_results.retain(&live_slots);
        self.dashboard_ui.command_history.retain(&live_slots);
        if (has_history_card || browser_tabs::needs_tick(&snapshot, self.browser_tabs_membership_enabled()) || stopwatch::needs_tick(&snapshot) || self.dashboard_ui.tempfiles.needs_tick(&snapshot) || self.dashboard_ui.pinned_results.needs_tick()
            || self.dashboard_ui.volume.needs_tick() || self.dashboard_ui.system_status.heartbeat(&snapshot.slots, generation, system_visible, std::time::Instant::now()).is_some()
            || (self.system_membership_enabled() && self.dashboard_ui.system_actions.heartbeat(&snapshot.slots, generation, system_visible, std::time::Instant::now()).is_some())
            || self.dashboard_ui.layouts.heartbeat(&snapshot.slots, generation, system_visible, std::time::Instant::now()).is_some()
            || self.dashboard_ui.recycle_bin.heartbeat(&snapshot.slots, generation, system_visible, std::time::Instant::now()).is_some())
            && self.root_visibility.visible.load(Ordering::Acquire)
            && (!self.dashboard_source.reduce_work_when_unfocused() || window.is_window_active())
        {
            self.dashboard_tick(cx);
        }
        self.dashboard_ui
            .focuses
            .retain(|key, _| live_focuses.contains(key));
        body.child(grid).children(self.publish_dashboard_pinned_jump(jump, cx)).into_any_element()
    }

    fn refresh_dashboard_timer_recent_limit(&mut self) {
        let limit = if self.dashboard_source.policy().shows_dashboard() {
            self.dashboard_source.snapshot().and_then(|snapshot| timer_recent_limit(&snapshot.slots))
        } else {
            None
        };
        if self.timer_finished.set_recent_limit(limit) && !self.timer_completion_dialog_enabled() {
            self.timer_wake.notify();
        }
    }

    pub(super) fn start_dashboard_wake(
        &mut self,
        wake: Arc<HashWakeSignal>,
        cx: &mut Context<Self>,
    ) {
        self.refresh_dashboard_timer_recent_limit();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                let Ok(editor) = root.update(cx, |root, cx| {
                    root.drive_dashboard_scratchpad(cx);
                    root.drive_dashboard_processes(false, cx);
                    root.refresh_dashboard_recent_notes(false, cx);
                    root.refresh_dashboard_timer_recent_limit();
                    cx.notify();
                    root.dashboard_editor.as_ref().and_then(|editor| {
                        let view = editor.read(cx);
                        view.open.then(|| (editor.clone(), view.host))
                    })
                }) else {
                    break;
                };
                if let Some((editor, host)) = editor {
                    let _ = host.update(cx, |_, window, app| {
                        editor.update(app, |view, cx| view.activate_pinned_commands_properties(window, cx));
                    });
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::super::wake::HashWakeSignal;
    use super::{
        Note, NoteOpenMode, RecentNoteOrigin, RecentNoteRow, RecentNotesSnapshot, SlotIdentity,
        Snapshot, Source, Widget, body_visible, current_slot, format_remaining, manual_outcome,
        matching_recent_note, matching_tool, project, running_rows, slot_heading,
    };
    use multi_launcher::dashboard::{DashboardLayout, WidgetRegistry};
    use std::sync::Arc;

    #[test]
    fn dashboard_tempfile_mutations_revoke_on_layout_publication_before_repaint() {
        use super::{AtomicBool, Mutex, TempfilesMutationOrigin, TempfilesOrigin};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"id":"temp","widget":"tempfiles","row":0,"col":0}]}"#).unwrap();
        let layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let slots = project(&layout);
        let card = TempfilesOrigin { slot: slots[0].identity.clone(), generation: 5, epoch: 1, revision: 1, listing: 1 };
        let snapshot = Snapshot { generation: 5, layout, slots, pinned_favorites: None, pinned_favorites_stamp: None };
        let state = Arc::new(Mutex::new(Some(Arc::new(snapshot.clone()))));
        let origin = TempfilesMutationOrigin { card, state: state.clone(), active: Arc::new(AtomicBool::new(true)) };
        let clear_origin = super::super::tempfile_clear::Origin::Dashboard {
            card: origin.clone(),
            authority: Arc::new(AtomicBool::new(true)),
        };
        assert!(origin.current());
        assert!(clear_origin.worker_scope_current());

        // Publishing the replacement revokes the worker immediately, even if
        // the rendered card has not yet dropped its previous listing.
        *state.lock().unwrap() = Some(Arc::new(Snapshot { generation: 6, ..snapshot }));
        assert!(!origin.current());
        assert!(!clear_origin.worker_scope_current());
        assert!(super::super::tempfile_clear::Origin::Search { generation: 5, index: 0 }.worker_scope_current());
    }

    #[test]
    fn recent_note_receipt_rejects_stale_layout_request_version_and_row() {
        let slot = SlotIdentity::Id { id: "panel".into(), widget: "recent_notes".into(), occurrence: 0 };
        let note = Arc::new(Note {
            title: "Current note".into(), path: "review.md".into(), content: "Original body".into(),
            tags: Vec::new(), links: Vec::new(), slug: "review".into(), alias: None,
            aliases: Vec::new(), entity_refs: Vec::new(),
        });
        let snapshot = RecentNotesSnapshot {
            layout: 3, version: 5, request: 7,
            unique_slugs: std::collections::HashSet::from([note.slug.clone()]),
            rows: Ok(std::collections::HashMap::from([(
                slot.clone(), vec![RecentNoteRow { note: note.clone(), title: note.title.clone(), snippet: String::new() }],
            )])),
        };
        let receipt = RecentNoteOrigin {
            slot, layout: 3, version: 5, request: 7, epoch: 9, revision: 11,
            index: 0, mode: NoteOpenMode::Panel, note: note.clone(),
        };
        assert!(matching_recent_note(&snapshot, &receipt));
        let query_row = snapshot.rows.as_ref().unwrap().get(&receipt.slot).unwrap()[0].action(NoteOpenMode::Query).0;
        let outcome = manual_outcome(&query_row).expect("literal stock query outcome");
        assert_eq!(super::query_set_outcome_text(&outcome), Some("note open "));
        for stale in [
            RecentNoteOrigin { layout: 2, ..receipt.clone() },
            RecentNoteOrigin { version: 4, ..receipt.clone() },
            RecentNoteOrigin { request: 6, ..receipt.clone() },
            RecentNoteOrigin { index: 1, ..receipt.clone() },
            RecentNoteOrigin {
                note: Arc::new(Note { content: "Changed body".into(), ..(*note).clone() }),
                ..receipt
            },
        ] {
            assert!(!matching_recent_note(&snapshot, &stale));
        }
    }

    #[test]
    fn projection_preserves_stock_manual_tools_and_slot_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"id":"tools","widget":"quick_tools","row":0,"col":0,"settings":{"queries":["  sys  ","sys",{"query":"danger","auto_submit":true}," ","net"],"preferred_columns":2,"visible_rows":3}},{"widget":"active_timers","row":1,"col":0}]}"#).unwrap();
        let layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let slots = project(&layout);
        assert_eq!(slots.len(), 2);
        assert_eq!(slot_heading(&slots[0].identity), "tools");
        assert_eq!(
            slots[0].identity,
            SlotIdentity::Id {
                id: "tools".into(),
                widget: "quick_tools".into(),
                occurrence: 0
            }
        );
        let Widget::QuickTools { config, actions } = &slots[0].widget else {
            panic!("expected tools");
        };
        assert_eq!((config.preferred_columns, config.visible_rows), (2, 3));
        assert_eq!(
            actions
                .iter()
                .map(|tool| (
                    tool.index,
                    tool.occurrence,
                    tool.action.action.action.as_str()
                ))
                .collect::<Vec<_>>(),
            vec![
                (0, 0, "query:sys"),
                (1, 1, "query:sys"),
                (2, 0, "queryexec:danger"),
                (4, 0, "query:net")
            ]
        );
        assert!(
            matches!(slots[1].identity, SlotIdentity::Position { ref widget, row: 1, col: 0, occurrence: 0 } if widget == "timers")
        );
        assert_eq!(slot_heading(&slots[1].identity), "timers (1, 0)");
        assert!(matches!(&slots[1].widget, Widget::Timers(_)));
        let identity = slots[0].identity.clone();
        let snapshot = Snapshot {
            generation: 4,
            layout,
            slots,
            pinned_favorites: None,
            pinned_favorites_stamp: None,
        };
        assert!(current_slot(&snapshot, 4, &identity));
        assert!(!current_slot(&snapshot, 3, &identity));
        assert!(body_visible(true, true, " \t"));
        assert!(!body_visible(true, true, "o"));
        assert!(!body_visible(false, true, ""));
        assert!(!body_visible(true, false, ""));
        assert!(body_visible(true, true, ""));
        let Widget::QuickTools { actions, .. } = &snapshot.slots[0].widget else {
            unreachable!()
        };
        let first = &actions[0];
        let outcome = manual_outcome(&first.action.action).unwrap();
        assert_eq!(super::query_set_outcome_text(&outcome), Some("sys"));
        assert!(matching_tool(
            &snapshot,
            4,
            &identity,
            first.index,
            first.occurrence,
            &first.action.action
        ));
        assert!(!matching_tool(
            &snapshot,
            3,
            &identity,
            first.index,
            first.occurrence,
            &first.action.action
        ));
        assert!(!matching_tool(
            &snapshot,
            4,
            &identity,
            first.index,
            1,
            &first.action.action
        ));
        let second = &actions[1];
        assert!(matching_tool(
            &snapshot,
            4,
            &identity,
            second.index,
            second.occurrence,
            &second.action.action,
        ));
        assert!(!matching_tool(
            &snapshot,
            5,
            &identity,
            second.index,
            second.occurrence,
            &second.action.action,
        ));
        assert!(!matching_tool(
            &snapshot,
            4,
            &identity,
            second.index,
            second.occurrence,
            &multi_launcher::actions::Action {
                args: Some("stale occurrence payload".into()),
                ..second.action.action.clone()
            },
        ));
        let auto = multi_launcher::dashboard::QuickToolEntry {
            query: "danger".into(),
            auto_submit: true,
        };
        assert!(
            manual_outcome(
                &multi_launcher::dashboard::widgets::QuickToolsWidget::action_for(&auto)
                    .unwrap()
                    .action
            )
            .is_none()
        );
        let mut empty = snapshot.layout.clone();
        empty.slots.retain(|slot| slot.widget == "quick_tools");
        empty.slots[0].settings = serde_json::json!({"queries":[
            " ", {"query":"danger","auto_submit":true}, {"query":" danger ","auto_submit":true}
        ]});
        let projected = project(&empty);
        let Widget::QuickTools { actions, .. } = &projected[0].widget else { unreachable!() };
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].action.action.action, "queryexec:danger");
        assert_eq!((actions[1].index, actions[1].occurrence), (2, 1));
        let auto_snapshot = Snapshot {
            generation: 5, slots: projected, layout: empty.clone(),
            pinned_favorites: None, pinned_favorites_stamp: None,
        };
        let action = super::QuickToolsWidget::action_for(&auto).unwrap().action;
        assert!(matching_tool(&auto_snapshot, 5, &identity, 2, 1, &action));
        assert!(!matching_tool(&auto_snapshot, 5, &identity, 2, 0, &action));
        assert!(!matching_tool(&auto_snapshot, 4, &identity, 2, 1, &action));
        empty.slots[0].settings = serde_json::json!({"queries":[" ", ""]});
        assert!(project(&empty).is_empty());
        assert!(body_visible(true, true, ""));
    }

    #[test]
    fn now_playing_retains_exact_slot_on_malformed_live_update() {
        let slot = |id: &str, config, valid| super::Slot {
            identity: SlotIdentity::Id { id: id.into(), widget: "now_playing".into(), occurrence: 0 },
            widget: Widget::NowPlaying { config, valid },
            overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1,
        };
        let config = multi_launcher::dashboard::widgets::NowPlayingConfig { show_prev: false, ..Default::default() };
        let before = [slot("a", config, true)];
        let mut after = [slot("a", Default::default(), false), slot("b", Default::default(), false)];
        super::retain_widget_runtime_config(&before, &mut after);
        assert!(matches!(&after[0].widget, Widget::NowPlaying { config, valid: true } if !config.show_prev));
        assert!(matches!(&after[1].widget, Widget::NowPlaying { valid: false, .. }));
    }

    #[test]
    fn timer_runtime_config_survives_stock_key_reuse_and_refreshes_on_replacement() {
        let timer = |id: Option<&str>, row, count, show_completed_recently| super::Slot {
            identity: if let Some(id) = id {
                SlotIdentity::Id { id: id.into(), widget: "timers".into(), occurrence: 0 }
            } else {
                SlotIdentity::Position { widget: "timers".into(), row, col: 0, occurrence: 0 }
            },
            widget: Widget::Timers(super::ActiveTimersConfig { count, show_completed_recently }),
            overflow: Default::default(), row, col: 0, row_span: 1, col_span: 1,
        };
        let before = [timer(Some("timer card"), 0, 1, true), timer(None, 1, 2, false)];
        let mut after = [timer(Some("timer card"), 2, 3, false), timer(None, 0, 4, true)];
        super::retain_widget_runtime_config(&before, &mut after);
        let config = |slot: &super::Slot| match &slot.widget {
            Widget::Timers(config) => (config.count, config.show_completed_recently),
            _ => panic!("expected Timer widget"),
        };
        assert_eq!(config(&after[0]), (1, true));
        assert_eq!(after[0].row, 2);
        assert_eq!(config(&after[1]), (4, true));
        assert_eq!(super::timer_recent_limit(&after), Some(4));

        let mut restarted = [timer(Some("timer card"), 2, 3, false)];
        super::retain_widget_runtime_config(&[], &mut restarted);
        assert_eq!(config(&restarted[0]), (3, false));
    }

    #[test]
    fn clipboard_runtime_config_retains_counts_and_system_until_stock_key_replacement() {
        let clipboard = |id: Option<&str>, row, clipboard_count, snippet_count, show_system| super::Slot {
            identity: if let Some(id) = id {
                SlotIdentity::Id { id: id.into(), widget: "clipboard_snippets".into(), occurrence: 0 }
            } else {
                SlotIdentity::Position { widget: "clipboard_snippets".into(), row, col: 0, occurrence: 0 }
            },
            widget: Widget::ClipboardSnippets(super::ClipboardSnippetsConfig { clipboard_count, snippet_count, show_system }),
            overflow: Default::default(), row, col: 0, row_span: 1, col_span: 1,
        };
        let before = [clipboard(Some("card"), 0, 5, 3, true), clipboard(None, 1, 2, 1, false)];
        let canonical = [clipboard(Some("card"), 2, 1, 0, false), clipboard(None, 3, 4, 7, true)];
        let mut runtime = canonical.clone();
        let retained = super::retain_widget_runtime_config(&before, &mut runtime);
        let values = |slot: &super::Slot| match &slot.widget {
            Widget::ClipboardSnippets(config) => (config.clipboard_count, config.snippet_count, config.show_system),
            _ => panic!("expected Clipboard and Snippets widget"),
        };
        assert_eq!(values(&canonical[0]), (1, 0, false));
        assert_eq!(values(&runtime[0]), (5, 3, true));
        assert_eq!(runtime[0].row, 2);
        assert_eq!(values(&runtime[1]), (4, 7, true));
        assert_eq!(retained, [(before[0].identity.clone(), runtime[0].identity.clone())]);
    }

    #[test]
    fn timer_recent_limit_uses_largest_opted_in_card_and_zero_count_heading() {
        let timer = |count, show_completed_recently| super::Slot {
            identity: SlotIdentity::Position { widget: "timers".into(), row: 0, col: 0, occurrence: 0 },
            widget: Widget::Timers(super::ActiveTimersConfig { count, show_completed_recently }),
            overflow: Default::default(),
            row: 0, col: 0, row_span: 1, col_span: 1,
        };
        assert_eq!(super::timer_recent_limit(&[]), None);
        assert_eq!(super::timer_recent_limit(&[timer(16, false)]), None);
        assert_eq!(super::timer_recent_limit(&[timer(0, true)]), Some(1));
        assert_eq!(super::timer_recent_limit(&[timer(1, true), timer(8, true), timer(16, false)]), Some(8));
    }

    #[test]
    fn timer_projection_filters_sorts_caps_and_formats() {
        use multi_launcher::plugins::timer_session::{TimerKind, TimerRow};
        let row = |id, seconds, paused| TimerRow {
            id,
            generation: 1,
            label: id.to_string(),
            remaining: std::time::Duration::from_secs(seconds),
            start_ts: 1_900_000_000 + id,
            kind: TimerKind::Countdown,
            paused,
        };
        let rows = vec![row(1u64, 3701, false), row(2, 20, true), row(3, 65, false)];
        let selected = running_rows(&rows, 1);
        assert_eq!(
            selected.iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(selected[0].start_ts, 1_900_000_003);
        assert_eq!(format_remaining(selected[0].remaining), "01:05");
        assert_eq!(format_remaining(rows[0].remaining), "01:01:41");
    }

    #[test]
    fn dashboard_visibility_updates_live_worker_and_retires_previous_card_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let history = dir.path().join("clipboard_history.json");
        let layout = br#"{"slots":[{"widget":"clipboard_recent","row":0,"col":0}]}"#;
        std::fs::write(&path, layout).unwrap();
        std::fs::write(&history, br#"["fixture row"]"#).unwrap();
        let settings = multi_launcher::settings::DashboardSettings {
            enabled: false,
            show_when_query_empty: true,
            default_location: Some("fixture".into()),
            config_path: Some(path.to_string_lossy().into_owned()),
        };
        let source = Source::start(settings, true, history, Arc::new(HashWakeSignal::default()));
        let wait_for_publication = |previous: Option<u64>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot()
                    && Some(snapshot.generation) != previous
                {
                    break snapshot;
                }
                assert!(std::time::Instant::now() < deadline, "Dashboard visibility refresh timed out");
                std::thread::yield_now();
            }
        };
        let first = wait_for_publication(None);
        assert_eq!(source.visibility(), (false, true, true));
        assert!(source.current_clipboard_history().is_none());
        assert!(!source.set_preferences(false, true, true, Some("fixture".into()), None));
        assert!(source.set_preferences(true, true, true, Some("fixture".into()), None));
        let visible = wait_for_publication(Some(first.generation));
        assert_eq!(source.current_clipboard_history().unwrap().rows_with_version().1[0], "fixture row");
        assert!(source.set_preferences(true, true, false, Some("fixture".into()), None));
        assert!(!source.reduce_work_when_unfocused());
        assert!(source.claim(|snapshot| snapshot.generation == visible.generation));

        assert!(source.set_preferences(true, false, false, Some("fixture".into()), None));
        assert!(source.enabled());
        assert!(!source.policy().shows_dashboard());
        assert!(!source.claim(|snapshot| snapshot.generation == visible.generation));
        let hidden = wait_for_publication(Some(visible.generation));
        assert!(source.current_clipboard_history().is_none());
        assert!(source.set_preferences(true, true, false, Some("fixture".into()), None));
        assert!(source.set_preferences(false, true, false, Some("fixture".into()), None));
        assert!(source.set_preferences(true, true, false, Some("fixture".into()), None));
        let restored = wait_for_publication(Some(hidden.generation));
        assert_ne!(visible.generation, restored.generation);
        assert!(source.current_clipboard_history().is_some());
        assert_eq!(source.path(), path);
        assert_eq!(source.default_location().as_deref(), Some("fixture"));
        assert!(source.set_preferences(true, true, false, Some("London".into()), None));
        assert_eq!(source.default_location().as_deref(), Some("London"));
        assert!(!source.default_location_current("fixture"));
        assert!(source.default_location_current("London"));
        assert!(source.claim(|snapshot| snapshot.generation == restored.generation));
        assert!(source.set_preferences(true, true, false, None, None));
        assert_eq!(source.default_location(), None);
        assert!(!source.default_location_current("London"));
        source.shutdown();
        assert!(!source.set_preferences(false, false, true, Some("fixture".into()), None));
        assert_eq!(std::fs::read(path).unwrap(), layout);
    }

    #[test]
    fn dashboard_path_switch_retires_claims_and_rebinds_the_live_watcher() {
        use multi_launcher::common::atomic_file::save_atomic;
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        let missing = dir.path().join("absent.json");
        let timers = br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#;
        let tools = br#"{"slots":[{"widget":"quick_tools","row":0,"col":0}]}"#;
        let weather = br#"{"slots":[{"widget":"weather_site","row":0,"col":0}]}"#;
        std::fs::write(&first, timers).unwrap();
        std::fs::write(&second, tools).unwrap();
        let settings = multi_launcher::settings::DashboardSettings {
            enabled: true,
            show_when_query_empty: true,
            default_location: Some("Oslo".into()),
            config_path: Some(first.to_string_lossy().into_owned()),
        };
        let source = Source::start(
            settings, false, dir.path().join("history.json"), Arc::new(HashWakeSignal::default()),
        );
        let switch = |path: &std::path::Path| {
            source.set_preferences(true, true, false, Some("Oslo".into()), Some(path.to_owned()))
        };
        let wait = |matches: &dyn Fn(&Snapshot) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot() && matches(&snapshot) {
                    break snapshot;
                }
                assert!(std::time::Instant::now() < deadline, "Dashboard path switch timed out");
                std::thread::yield_now();
            }
        };
        let initial = wait(&|_| true);
        assert!(matches!(&initial.slots[0].widget, Widget::Timers(_)));
        assert!(!switch(&first));
        assert!(source.claim(|snapshot| snapshot.generation == initial.generation));
        assert!(switch(&second));
        assert!(!source.claim(|snapshot| snapshot.generation == initial.generation));
        let switched = wait(&|_| true);
        assert!(matches!(&switched.slots[0].widget, Widget::QuickTools { .. }));
        assert_eq!(source.path(), second);
        assert_eq!(source.visibility(), (true, true, false));
        assert_eq!(source.default_location().as_deref(), Some("Oslo"));

        // Force a wake after changing only the retired file, then rely on
        // actual watcher delivery for the new one.
        save_atomic(&first, weather).unwrap();
        source.request_reload();
        let unchanged = wait(&|snapshot| !std::ptr::eq(snapshot, switched.as_ref()));
        assert_eq!(unchanged.generation, switched.generation);
        assert!(matches!(&unchanged.slots[0].widget, Widget::QuickTools { .. }));
        save_atomic(&second, timers).unwrap();
        let updated = wait(&|snapshot| snapshot.generation != switched.generation);
        assert!(matches!(&updated.slots[0].widget, Widget::Timers(_)));

        assert!(switch(&first));
        assert!(switch(&second));
        assert!(!source.claim(|snapshot| snapshot.generation == updated.generation));
        let restored = wait(&|_| true);
        assert_ne!(restored.generation, updated.generation);
        assert!(matches!(&restored.slots[0].widget, Widget::Timers(_)));

        assert!(switch(&missing));
        let fresh = wait(&|_| true);
        assert_eq!(fresh.layout, DashboardLayout::initial(&missing, &WidgetRegistry::with_defaults()));
        assert!(!missing.exists());
        source.shutdown();
        assert!(!switch(&first));
        assert_eq!(source.path(), missing);
    }

    #[test]
    fn source_shutdown_joins_worker_without_creating_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(path.to_string_lossy().into_owned());
        let source = Source::start(settings, true, dir.path().join("clipboard_history.json"), Arc::new(HashWakeSignal::default()));
        source.shutdown();
        assert!(!source.active.load(std::sync::atomic::Ordering::Acquire));
        assert!(source.worker.lock().unwrap().is_none());
        assert!(!path.exists());
    }

    #[test]
    fn layout_reader_distinguishes_fresh_wakes_from_removed_documents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let registry = WidgetRegistry::with_defaults();
        let mut reader = super::LayoutReader::default();
        let fresh = reader.read(&path, &registry);
        assert!(fresh.warnings.is_empty());
        assert_eq!(reader.read(&path, &registry), fresh);
        assert!(!path.exists());

        std::fs::write(&path, b"{bad").unwrap();
        assert!(reader.read(&path, &registry).warnings[0].contains("failed to load"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reader.read(&path, &registry), fresh);

        std::fs::write(&path, b" ").unwrap();
        assert_eq!(reader.read(&path, &registry), fresh);
        std::fs::remove_file(&path).unwrap();
        let removed = reader.read(&path, &registry);
        assert!(removed.warnings[0].contains("was removed"));
        assert_eq!(removed.slots, fresh.slots);
        assert_eq!(reader.read(&path, &registry), removed);
        assert!(!path.exists());

        let custom = br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#;
        std::fs::write(&path, custom).unwrap();
        let recovered = reader.read(&path, &registry);
        assert!(recovered.warnings.is_empty());
        assert_eq!(recovered.slots.len(), 1);
        std::fs::write(&path, b"{bad").unwrap();
        let invalid = reader.read(&path, &registry);
        assert!(invalid.warnings[0].contains("failed to load"));
        assert_eq!(invalid.config, recovered.config);
        assert_eq!(std::fs::read(&path).unwrap(), b"{bad");
        std::fs::remove_file(&path).unwrap();
        let removed = reader.read(&path, &registry);
        assert!(removed.warnings[0].contains("was removed"));
        assert_eq!(removed.slots, recovered.slots);
        std::fs::write(&path, custom).unwrap();
        assert_eq!(reader.read(&path, &registry), recovered);
    }

    #[test]
    fn source_reload_retains_bad_layout_and_publishes_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        multi_launcher::common::atomic_file::save_atomic(&path, br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#).unwrap();
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(path.to_string_lossy().into_owned());
        let source = Source::start(settings, true, dir.path().join("clipboard_history.json"), Arc::new(HashWakeSignal::default()));
        let wait = |predicate: &dyn Fn(&super::Snapshot) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot() {
                    if predicate(&snapshot) {
                        break snapshot;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "Dashboard worker did not publish"
                );
                std::thread::yield_now();
            }
        };
        let first = wait(&|snapshot| !snapshot.slots.is_empty());
        // Publish complete documents so the watcher cannot observe the
        // temporary empty file created by an in-place truncate and write.
        multi_launcher::common::atomic_file::save_atomic(&path, b"{bad").unwrap();
        // Explicit wake exercises the same coalesced worker path without depending on OS delivery timing.
        let _ = source.sender.try_send(());
        let invalid = wait(&|snapshot| {
            snapshot.generation != first.generation && !snapshot.layout.warnings.is_empty()
        });
        assert_eq!(invalid.slots[0].identity, first.slots[0].identity);
        multi_launcher::common::atomic_file::save_atomic(
            &path,
            br#"{"slots":[{"widget":"quick_tools","row":0,"col":0}]}"#,
        )
        .unwrap();
        let _ = source.sender.try_send(());
        let recovered = wait(&|snapshot| {
            snapshot.generation != invalid.generation
                && matches!(&snapshot.slots[0].widget, Widget::QuickTools { .. })
        });
        assert!(recovered.layout.warnings.is_empty());
        source.shutdown();
    }

    #[test]
    fn explicit_save_reload_rebinds_missing_parent_watch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new-parent").join("dashboard.json");
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(path.to_string_lossy().into_owned());
        let source = Source::start(settings, true, dir.path().join("clipboard_history.json"), Arc::new(HashWakeSignal::default()));
        let wait = |predicate: &dyn Fn(&super::Snapshot) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot() {
                    if predicate(&snapshot) {
                        break;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "Dashboard source did not settle"
                );
                std::thread::yield_now();
            }
        };
        wait(&|snapshot| {
            snapshot
                .layout
                .warnings
                .iter()
                .any(|warning| warning.contains("watch failed"))
        });
        let mut draft =
            multi_launcher::dashboard::checked_editor::DashboardDraft::load(&path).unwrap();
        draft.save(|| true).unwrap();
        source.request_reload();
        wait(&|snapshot| {
            !snapshot
                .layout
                .warnings
                .iter()
                .any(|warning| warning.contains("watch failed"))
        });
        source.shutdown();
    }
}
