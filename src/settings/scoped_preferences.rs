//! Typed sparse edits shared by the Settings frontends.
use super::*;
use crate::plugin::Plugin as _;
use crate::plugins::color_picker::ColorPickerPlugin;
use crate::mouse_gestures::service::{CancelBehavior, NoMatchBehavior, WheelCycleGate};
use crate::plugins::mouse_gestures::{MouseGestureSettings, normalize_ignore_window_titles};
use crate::plugins::note::{NoteExternalOpen, NotePluginSettings};
use crate::plugins::omni_search::OmniSearchSettings;
use crate::plugins::screenshot::ScreenshotPluginSettings;
use crate::settings::{ClipboardModifyPluginSettings, NoteViewMode};
use std::collections::HashSet;
use std::io::Write;

/// These three options configure one local Jump session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpPreferences {
    pub enabled: bool,
    pub chord: crate::settings::JumpModeChord,
    pub alphabet: crate::settings::HintAlphabet,
}

impl JumpPreferences {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            enabled: settings.experimental_jump_mode_enabled,
            chord: settings.jump_mode_activation_chord,
            alphabet: settings.jump_mode_hint_alphabet.clone(),
        }
    }

    pub fn parse(enabled: bool, chord: &str, alphabet: &str) -> Result<Self, String> {
        Ok(Self {
            enabled,
            chord: crate::settings::JumpModeChord::parse(chord)
                .map_err(|error| format!("Jump activation chord: {error}"))?,
            alphabet: crate::settings::HintAlphabet::parse(alphabet)
                .map_err(|error| format!("Jump hint alphabet: {error}"))?,
        })
    }

    pub(crate) fn validate_for(&self, settings: &Settings) -> Result<(), String> {
        self.validate_routes(
            Some(settings.hotkey()),
            settings.quit_hotkey(),
            settings.help_hotkey(),
            settings.recording_stop_hotkey.as_deref().and_then(crate::hotkey::parse_hotkey),
            settings.enabled_plugins.as_ref()
                .is_none_or(|plugins| plugins.contains("paste_sequence"))
                .then_some(&settings.paste_sequence),
        )
    }

    pub(crate) fn validate_routes(
        &self,
        launcher: Option<crate::hotkey::Hotkey>,
        quit: Option<crate::hotkey::Hotkey>,
        help: Option<crate::hotkey::Hotkey>,
        recording_stop: Option<crate::hotkey::Hotkey>,
        paste: Option<&crate::settings::PasteSequencePreferences>,
    ) -> Result<(), String> {
        use crate::hotkey::{parse_hotkey, validation::jump_chord_conflict};
        if !self.enabled { return Ok(()); }
        let bindings = [
            ("launcher hotkey", launcher),
            ("quit hotkey", quit),
            ("help hotkey", help),
            ("recording Stop hotkey", recording_stop),
        ];
        if let Some(message) = jump_chord_conflict(self.chord,
            bindings.into_iter().filter_map(|(name, value)| value.map(|hotkey| (name, hotkey))))
        {
            return Err(message);
        }
        if let Some(preferences) = paste {
            // The final resolver may omit optional defaults on conflict.
            // Saved Starts are checked against the current sequence store there.
            let defaults = crate::settings::PasteSequencePreferences::default();
            let controls = [
                ("Paste Sequence Next", preferences.next_hotkey.as_deref(), defaults.next_hotkey.as_deref()),
                ("Paste Sequence Cancel", preferences.cancel_hotkey.as_deref(), defaults.cancel_hotkey.as_deref()),
            ];
            if let Some(message) = jump_chord_conflict(self.chord,
                controls.into_iter().filter_map(|(name, configured, default)| {
                    let hotkey = configured.and_then(parse_hotkey)?;
                    (Some(hotkey) != default.and_then(parse_hotkey)).then_some((name, hotkey))
                }))
            {
                return Err(message);
            }
        }
        Ok(())
    }

    pub fn apply_to(&self, settings: &mut Settings) {
        settings.experimental_jump_mode_enabled = self.enabled;
        settings.jump_mode_activation_chord = self.chord;
        settings.jump_mode_hint_alphabet = self.alphabet.clone();
    }
}

const SCREENSHOT_KEYS: [&str; 4] = [
    "screenshot_dir",
    "screenshot_save_file",
    "screenshot_use_editor",
    "screenshot_auto_save",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotPreference {
    Directory,
    SaveFileOnCopy,
    UseEditor,
    AutoSave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenshotPreferencesError {
    Cancelled,
    Conflict(ScreenshotPreference),
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for ScreenshotPreferencesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Screenshot Settings save was canceled"),
            Self::Conflict(field) => {
                write!(f, "Screenshot {field:?} changed since Settings was opened")
            }
            Self::Store(message) => f.write_str(message),
            Self::CommittedUnverified(message) => write!(
                f,
                "Screenshot Settings were written but could not be verified; reload before retrying: {message}"
            ),
        }
    }
}
impl std::error::Error for ScreenshotPreferencesError {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ScreenshotMirrorShape {
    Missing,
    Object([Option<String>; SCREENSHOT_KEYS.len()]),
    Other(String),
}

/// A canonical Screenshot Settings draft baseline plus the legacy plugin leaves
/// that the stock Settings editor still projects back into those canonical fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotPreferencesSnapshot {
    pub values: ScreenshotPluginSettings,
    canonical_directory: Option<String>,
    mirror: ScreenshotMirrorShape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotPreferencesAcknowledgement {
    pub snapshot: ScreenshotPreferencesSnapshot,
    pub persisted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopedSetting {
    PreserveCommand,
    RequireConfirmDestructive,
    CalculationPadRememberSource,
    DisableTimerUpdates,
    TimerRefresh,
    ClearQueryAfterRun,
    HideAfterRun,
    EnableToasts,
    ToastDuration,
    ShowInlineErrors,
    ShowErrorToasts,
    DebugLogging,
    QueryAutocomplete,
    FuzzyWeight,
    UsageWeight,
    MatchExact,
    PageJump,
    GridEnabled,
    GridRows,
    GridColumns,
    GridRespectCapability,
    GridPluginOptOut,
    AlwaysOnTop,
    QueryScale,
    ListScale,
    LauncherIcon,
    LauncherTitle,
    FollowMouse,
    StaticLocationEnabled,
    StaticPosition,
    StaticSize,
    OffscreenPosition,
    DashboardEnabled,
    DashboardShowWhenEmpty,
    DashboardConfigPath,
    DashboardDefaultLocation,
    ReduceDashboardWorkWhenUnfocused,
    ShowDashboardDiagnostics,
    MouseGesturesEnabled,
    MouseGesturesPracticeMode,
    MouseGesturesDebugLogging,
    MouseGesturesShowTrail,
    MouseGesturesTrailColor,
    MouseGesturesTrailWidth,
    MouseGesturesTrailStartMove,
    MouseGesturesTrailInterval,
    MouseGesturesRecognitionInterval,
    MouseGesturesShowHint,
    MouseGesturesHintOffset,
    MouseGesturesCancelBehavior,
    MouseGesturesNoMatchBehavior,
    MouseGesturesWheelCycleGate,
    MouseGesturesIgnoreTitles,
    ClipboardModifyHideAfterApply,
    ClipboardModifyWidth,
    ClipboardModifyHeight,
    ClipboardModifyNavigationWidth,
    ClipboardModifySplitRatio,
    ClipboardModifyTemplateFilter,
    ClipboardModifyPipelineFilter,
    ClipboardModifyManagementSort,
    ClipboardModifyManagementSortAscending,

    ColorPickerColor,
    CalculatorSaveOnEnter,
    DiffWrapText,
    DiffSyntaxHighlighting,
    DiffIgnoreWhitespace,
    DiffCaseSensitive,
    DiffPaneSplit,
    DiffFolderSort,
    DiffFolderColumnWidths,
    ShellOpenInWezTerm,
    MkMacroEnabled,
    HistoryLimit,
    BrowserTabsRecalculate,
    VirtualDesktopTimeout,
    VirtualDesktopRules,
    NetworkRefresh,
    NetworkUnit,
    StopwatchPrecision,
    StopwatchRefreshRate,
    FileSearchConfiguration,
    NoteSaveOnClose,
    NoteConfirmDiscard,
    NoteAlwaysOverwrite,
    NoteImagesAsLinks,
    NoteRichMarkdownEnabled,
    NoteSplitViewEnabled,
    NoteTaskListsEnabled,
    NoteInteractiveCheckboxesEnabled,
    NoteCollapsibleSectionsEnabled,
    NoteCollapsedSectionsPersist,
    NoteCalloutsEnabled,
    NoteBacklinksEnabled,
    NoteAliasesEnabled,
    NoteTemplatesEnabled,
    NoteDefaultViewMode,
    NoteExternalOpen,
    NoteShowDetails,
    NoteMoreLimit,
    NotePanelSize,
    NoteOutlineSidebarEnabled,
    NoteOutlineSidebarDefaultOpen,
    NoteMaxOutlineDepth,
    PasteSequencesKeepDialogVisible,
    PasteSequencesEscapeCancelEnabled,
    RadialTooltipScope,
    RadialTooltipDelay,
    RadialExpectedLayoutDiagnostics,
    RadialEnabled,
    RadialSharedTapHold,
    RadialHoldThreshold,
    RadialDefaultMenu,
    RadialDefaultInteraction,
    RadialSubmenuPresentation,
    RadialSafetyPolicy,
    RadialGlobalItemInputs,
    RadialDefaultItemInputScope,
}

/// Path equality normalizes components. Settings edits, conflicts and
/// acknowledgements must also distinguish the original spelling on disk.
#[derive(Clone, Debug)]
pub struct FileSearchConfiguration(pub Box<crate::file_search::settings::FileSearchSettings>);

impl FileSearchConfiguration {
    pub fn matches(
        left: &crate::file_search::settings::FileSearchSettings,
        right: &crate::file_search::settings::FileSearchSettings,
    ) -> bool {
        left == right
            && left.ripgrep_executable_path.as_os_str() == right.ripgrep_executable_path.as_os_str()
            && left.everything_executable_path.as_os_str() == right.everything_executable_path.as_os_str()
            && left.global_search_roots.iter().zip(&right.global_search_roots)
                .all(|(a, b)| a.as_os_str() == b.as_os_str())
    }
}

impl PartialEq for FileSearchConfiguration {
    fn eq(&self, other: &Self) -> bool { Self::matches(&self.0, &other.0) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScopedSettingValue {
    /// History's stock plugin editor mirrors its value to the runtime limit.
    /// Retain both originals so a concurrent edit to either one conflicts.
    HistoryLimit { limit: usize, plugin: Option<usize> },
    VirtualDesktopRules(Vec<crate::virtual_desktop::rules::VirtualDesktopRule>),
    NetworkUnit(crate::settings::NetUnit),
    FileSearch(FileSearchConfiguration),
    DiffFolderSort(crate::diff::settings::FolderSortStateV1),
    DiffFolderColumnWidths(crate::diff::settings::FolderColumnWidthsV1),
    Bool(bool),
    Float(f32),
    Count(usize),
    Strings(Vec<String>),
    OptionalText(Option<String>),
    OptionalPair(Option<(i32, i32)>),
    Color([u8; 4]),
    Milliseconds(u64),
    FloatPair((f32, f32)),
    CancelBehavior(CancelBehavior),
    NoMatchBehavior(NoMatchBehavior),
    WheelCycleGate(WheelCycleGate),
    NoteViewMode(NoteViewMode),
    NoteExternalOpen(NoteExternalOpen),
    TooltipScope(crate::radial::model::TooltipScope),
    RadialMenu(Option<crate::radial::model::MenuId>),
    RadialInteraction(crate::radial::model::InteractionMode),
    RadialSubmenu(crate::radial::model::SubmenuPresentation),
    RadialSafety(crate::radial::model::RadialSafetyPolicy),
    RadialInputScope(crate::radial::model::TriggerScope),
}

// Keep the durable and live setting field lists in sync.
macro_rules! define_mouse_gesture_fields {
    ($($field:ident, $member:ident, $value:ident;)*) => {
        const MOUSE_GESTURE_FIELDS: &[ScopedSetting] = &[$(ScopedSetting::$field),*];

        impl ScopedSetting {
            fn mouse_key(self) -> Option<&'static str> {
                match self {
                    $(Self::$field => Some(stringify!($member)),)*
                    _ => None,
                }
            }

            fn mouse_value(self, settings: &MouseGestureSettings) -> ScopedSettingValue {
                match self {
                    $(Self::$field => ScopedSettingValue::$value(settings.$member.clone()),)*
                    _ => unreachable!("Expected a Mouse Gestures field"),
                }
            }

            fn copy_mouse_value(self, from: &MouseGestureSettings, to: &mut MouseGestureSettings) {
                match self {
                    $(Self::$field => to.$member = from.$member.clone(),)*
                    _ => unreachable!("Expected a Mouse Gestures field"),
                }
            }
        }
    };
}
define_mouse_gesture_fields! {
    MouseGesturesEnabled, enabled, Bool;
    MouseGesturesPracticeMode, practice_mode, Bool;
    MouseGesturesDebugLogging, debug_logging, Bool;
    MouseGesturesShowTrail, show_trail, Bool;
    MouseGesturesTrailColor, trail_color, Color;
    MouseGesturesTrailWidth, trail_width, Float;
    MouseGesturesTrailStartMove, trail_start_move_px, Float;
    MouseGesturesTrailInterval, trail_interval_ms, Milliseconds;
    MouseGesturesRecognitionInterval, recognition_interval_ms, Milliseconds;
    MouseGesturesShowHint, show_hint, Bool;
    MouseGesturesHintOffset, hint_offset, FloatPair;
    MouseGesturesCancelBehavior, cancel_behavior, CancelBehavior;
    MouseGesturesNoMatchBehavior, no_match_behavior, NoMatchBehavior;
    MouseGesturesWheelCycleGate, wheel_cycle_gate, WheelCycleGate;
    MouseGesturesIgnoreTitles, ignore_window_titles, Strings;
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScopedSettingChange {
    pub field: ScopedSetting,
    pub baseline: ScopedSettingValue,
    pub desired: ScopedSettingValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScopedSettingsAcknowledgement {
    pub values: Vec<(ScopedSetting, ScopedSettingValue)>,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MainPreferencesAcknowledgement {
    pub scoped: ScopedSettingsAcknowledgement,
    pub omni: Option<OmniPreferencesSnapshot>,
    pub screenshot: Option<ScreenshotPreferencesSnapshot>,
}

const PLACEMENT_FIELDS: [ScopedSetting; 4] = [
    ScopedSetting::FollowMouse,
    ScopedSetting::StaticLocationEnabled,
    ScopedSetting::StaticPosition,
    ScopedSetting::StaticSize,
];

enum PreferenceInstall {
    Strict { conflict: Option<ScopedSetting> },
    Conditional,
    Pretty(RawSettingsObject),
    Unchanged,
}

pub(super) struct MainCandidate {
    pub(super) bytes: Vec<u8>,
    pub(super) ack: MainPreferencesAcknowledgement,
    install: PreferenceInstall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PreferenceScope {
    Ordinary,
    Mouse,
    Route,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScopedSettingsError {
    Cancelled,
    Conflict(ScopedSetting),
    Invalid(ScopedSetting),
    Store(String),
    CommittedUnverified(String),
}
impl std::fmt::Display for ScopedSettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Settings save was canceled"),
            Self::Conflict(field) => write!(f, "{field:?} changed since the editor was opened"),
            Self::Invalid(field) => write!(f, "{field:?} has an invalid value"),
            Self::Store(message) => f.write_str(message),
            Self::CommittedUnverified(message) => write!(f, "Settings were written but could not be verified; reload before retrying: {message}"),
        }
    }
}
impl std::error::Error for ScopedSettingsError {}

impl ScopedSetting {
    fn keys(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::PreserveCommand => ("preserve_command", None),
            Self::RequireConfirmDestructive => ("require_confirm_destructive", None),
            Self::CalculationPadRememberSource => ("calculation_pad_remember_source", None),
            Self::DisableTimerUpdates => ("disable_timer_updates", None),
            Self::TimerRefresh => ("timer_refresh", None),
            Self::ClearQueryAfterRun => ("clear_query_after_run", None),
            Self::HideAfterRun => ("hide_after_run", None),
            Self::EnableToasts => ("enable_toasts", None),
            Self::ToastDuration => ("toast_duration", None),
            Self::ShowInlineErrors => ("show_inline_errors", None),
            Self::ShowErrorToasts => ("show_error_toasts", None),
            Self::DebugLogging => ("debug_logging", None),
            Self::QueryAutocomplete => ("query_autocomplete", None),
            Self::FuzzyWeight => ("fuzzy_weight", None),
            Self::UsageWeight => ("usage_weight", None),
            Self::MatchExact => ("match_exact", None),
            Self::PageJump => ("page_jump", None),
            Self::GridEnabled => ("query_results_layout", Some("enabled")),
            Self::GridRows => ("query_results_layout", Some("rows")),
            Self::GridColumns => ("query_results_layout", Some("cols")),
            Self::GridRespectCapability => {
                ("query_results_layout", Some("respect_plugin_capability"))
            }
            Self::GridPluginOptOut => ("query_results_layout", Some("plugin_opt_out")),
            Self::AlwaysOnTop => ("always_on_top", None),
            Self::QueryScale => ("query_scale", None),
            Self::ListScale => ("list_scale", None),
            Self::LauncherIcon => ("show_launcher_icon", None),
            Self::LauncherTitle => ("show_launcher_title", None),
            Self::FollowMouse => ("follow_mouse", None),
            Self::StaticLocationEnabled => ("static_location_enabled", None),
            Self::StaticPosition => ("static_pos", None),
            Self::StaticSize => ("static_size", None),
            Self::OffscreenPosition => ("offscreen_pos", None),
            Self::DashboardEnabled => ("dashboard", Some("enabled")),
            Self::DashboardShowWhenEmpty => ("dashboard", Some("show_when_query_empty")),
            Self::DashboardConfigPath => ("dashboard", Some("config_path")),
            Self::DashboardDefaultLocation => ("dashboard", Some("default_location")),
            Self::ReduceDashboardWorkWhenUnfocused => ("reduce_dashboard_work_when_unfocused", None),
            Self::ShowDashboardDiagnostics => ("show_dashboard_diagnostics", None),
            Self::ColorPickerColor => ("plugin_settings", Some("color_picker")),
            Self::CalculatorSaveOnEnter => ("plugin_settings", Some("calculator")),
            Self::DiffWrapText | Self::DiffSyntaxHighlighting | Self::DiffIgnoreWhitespace
            | Self::DiffCaseSensitive | Self::DiffPaneSplit | Self::DiffFolderSort
            | Self::DiffFolderColumnWidths => ("plugin_settings", Some("diff")),
            Self::ShellOpenInWezTerm => ("plugin_settings", Some("shell")),
            Self::MkMacroEnabled => ("plugin_settings", Some("mkmacro")),
            Self::HistoryLimit => ("history_limit", None),
            Self::BrowserTabsRecalculate => ("plugin_settings", Some("browser_tabs")),
            Self::VirtualDesktopTimeout | Self::VirtualDesktopRules => ("plugin_settings", Some("virtual_desktop")),
            Self::NetworkRefresh | Self::NetworkUnit => ("plugin_settings", Some("network")),
            Self::StopwatchPrecision | Self::StopwatchRefreshRate => ("plugin_settings", Some("stopwatch")),
            Self::FileSearchConfiguration => ("plugin_settings", Some("file_search")),
            Self::NoteSaveOnClose => ("note_save_on_close", None),
            Self::NoteConfirmDiscard => ("note_confirm_discard_unsaved_changes", None),
            Self::NoteAlwaysOverwrite => ("note_always_overwrite", None),
            Self::NoteImagesAsLinks => ("note_images_as_links", None),
            Self::NoteRichMarkdownEnabled => ("note", Some("rich_markdown_enabled")),
            Self::NoteSplitViewEnabled => ("note", Some("split_view_enabled")),
            Self::NoteTaskListsEnabled => ("note", Some("task_lists_enabled")),
            Self::NoteInteractiveCheckboxesEnabled => ("note", Some("interactive_checkboxes_enabled")),
            Self::NoteCollapsibleSectionsEnabled => ("note", Some("collapsible_sections_enabled")),
            Self::NoteCollapsedSectionsPersist => ("note", Some("collapsed_sections_persist")),
            Self::NoteCalloutsEnabled => ("note", Some("callouts_enabled")),
            Self::NoteBacklinksEnabled => ("note", Some("backlinks_enabled")),
            Self::NoteAliasesEnabled => ("note", Some("aliases_enabled")),
            Self::NoteTemplatesEnabled => ("note", Some("templates_enabled")),
            Self::NoteDefaultViewMode => ("note", Some("default_view_mode")),
            Self::NoteExternalOpen => ("plugin_settings", Some("note")),
            Self::NoteShowDetails => ("note_show_details", None),
            Self::NoteMoreLimit => ("note_more_limit", None),
            Self::NotePanelSize => ("note_panel_default_size", None),
            Self::NoteOutlineSidebarEnabled => ("note", Some("outline_sidebar_enabled")),
            Self::NoteOutlineSidebarDefaultOpen => ("note", Some("outline_sidebar_default_open")),
            Self::NoteMaxOutlineDepth => ("note", Some("max_outline_depth")),
            Self::PasteSequencesKeepDialogVisible => ("paste_sequence", Some("keep_dialog_visible_during_playback")),
            Self::PasteSequencesEscapeCancelEnabled => ("paste_sequence", Some("escape_cancel_enabled")),
            Self::RadialTooltipScope => ("radial", Some("tooltip_scope")),
            Self::RadialTooltipDelay => ("radial", Some("tooltip_delay_ms")),
            Self::RadialExpectedLayoutDiagnostics => ("radial", Some("show_expected_layout_diagnostics")),
            Self::RadialEnabled => ("radial", Some("enabled")),
            Self::RadialSharedTapHold => ("radial", Some("shared_tap_hold")),
            Self::RadialHoldThreshold => ("radial", Some("hold_threshold_ms")),
            Self::RadialDefaultMenu => ("radial", Some("default_menu_id")),
            Self::RadialDefaultInteraction => ("radial", Some("default_interaction")),
            Self::RadialSubmenuPresentation => ("radial", Some("default_submenu_presentation")),
            Self::RadialSafetyPolicy => ("radial", Some("safety_policy")),
            Self::RadialGlobalItemInputs => ("radial", Some("global_item_inputs")),
            Self::RadialDefaultItemInputScope => ("radial", Some("default_item_input_scope")),
            field => ("plugin_settings", field.clipboard_key().or_else(|| field.mouse_key())),
        }
    }
    pub fn value(self, settings: &Settings) -> ScopedSettingValue {
        use ScopedSettingValue::*;
        let clipboard = || settings.plugin_settings.get("clipboard_modify")
            .and_then(|value| serde_json::from_value::<ClipboardModifyPluginSettings>(value.clone()).ok())
            .unwrap_or_default();
        match self {
            Self::PreserveCommand => Bool(settings.preserve_command),
            Self::RequireConfirmDestructive => Bool(settings.require_confirm_destructive),
            Self::CalculationPadRememberSource => Bool(settings.calculation_pad_remember_source),
            Self::DisableTimerUpdates => Bool(settings.disable_timer_updates),
            Self::TimerRefresh => Float(settings.timer_refresh),
            Self::ClearQueryAfterRun => Bool(settings.clear_query_after_run),
            Self::HideAfterRun => Bool(settings.hide_after_run),
            Self::EnableToasts => Bool(settings.enable_toasts),
            Self::ToastDuration => Float(settings.toast_duration),
            Self::ShowInlineErrors => Bool(settings.show_inline_errors),
            Self::ShowErrorToasts => Bool(settings.show_error_toasts),
            Self::DebugLogging => Bool(settings.debug_logging),
            Self::QueryAutocomplete => Bool(settings.query_autocomplete),
            Self::FuzzyWeight => Float(settings.fuzzy_weight),
            Self::UsageWeight => Float(settings.usage_weight),
            Self::MatchExact => Bool(settings.match_exact),
            Self::PageJump => Count(settings.page_jump),
            Self::GridEnabled => Bool(settings.query_results_layout.enabled),
            Self::GridRows => Count(settings.query_results_layout.rows),
            Self::GridColumns => Count(settings.query_results_layout.cols),
            Self::GridRespectCapability => {
                Bool(settings.query_results_layout.respect_plugin_capability)
            }
            Self::GridPluginOptOut => Strings(settings.query_results_layout.plugin_opt_out.clone()),
            Self::AlwaysOnTop => Bool(settings.always_on_top),
            Self::QueryScale => Float(settings.query_scale.unwrap_or(1.0)),
            Self::ListScale => Float(settings.list_scale.unwrap_or(1.0)),
            Self::LauncherIcon => Bool(settings.show_launcher_icon),
            Self::LauncherTitle => Bool(settings.show_launcher_title),
            Self::FollowMouse => Bool(settings.follow_mouse),
            Self::StaticLocationEnabled => Bool(settings.static_location_enabled),
            Self::StaticPosition => OptionalPair(settings.static_pos),
            Self::StaticSize => OptionalPair(settings.static_size),
            Self::OffscreenPosition => OptionalPair(settings.offscreen_pos),
            Self::DashboardEnabled => Bool(settings.dashboard.enabled),
            Self::DashboardShowWhenEmpty => Bool(settings.dashboard.show_when_query_empty),
            Self::DashboardConfigPath => OptionalText(settings.dashboard.config_path.clone()),
            Self::DashboardDefaultLocation => OptionalText(settings.dashboard.default_location.clone()),
            Self::ReduceDashboardWorkWhenUnfocused => Bool(settings.reduce_dashboard_work_when_unfocused),
            Self::ShowDashboardDiagnostics => Bool(settings.show_dashboard_diagnostics),
            Self::MouseGesturesEnabled => Bool(settings.plugin_settings.get("mouse_gestures").and_then(|value| value.get("enabled")).and_then(serde_json::Value::as_bool).unwrap_or(true)),
            Self::MouseGesturesPracticeMode => Bool(settings.plugin_settings.get("mouse_gestures").and_then(|value| value.get("practice_mode")).and_then(serde_json::Value::as_bool).unwrap_or(false)),
            Self::ClipboardModifyWidth => Float(clipboard().dialog_width),
            Self::ClipboardModifyHeight => Float(clipboard().dialog_height),
            Self::ClipboardModifyNavigationWidth => Float(clipboard().navigation_width),
            Self::ClipboardModifySplitRatio => Float(clipboard().source_preview_split_ratio),
            Self::ClipboardModifyHideAfterApply => Bool(clipboard().hide_launcher_after_apply),
            Self::ClipboardModifyTemplateFilter => OptionalText(Some(clipboard().template_filter)),
            Self::ClipboardModifyPipelineFilter => OptionalText(Some(clipboard().pipeline_filter)),
            Self::ClipboardModifyManagementSort => OptionalText(Some(clipboard().management_sort_field)),
            Self::ClipboardModifyManagementSortAscending => Bool(clipboard().management_sort_ascending),
            Self::ColorPickerColor => Color(effective_color_picker_color(settings)),
            Self::ShellOpenInWezTerm => Bool(settings.plugin_settings.get("shell").and_then(|value| value.get("open_in_wezterm")).and_then(serde_json::Value::as_bool).unwrap_or(false)),
            Self::MkMacroEnabled => Bool(settings.mkmacro_enabled_preference().unwrap_or(false)),
            Self::HistoryLimit => HistoryLimit {
                limit: settings.history_limit,
                plugin: settings.plugin_settings.get("history")
                    .and_then(|value| value.get("max_entries"))
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| usize::try_from(value).ok()),
            },
            Self::CalculatorSaveOnEnter => Bool(settings.plugin_settings.get("calculator").and_then(|value| value.get("save_on_enter")).and_then(serde_json::Value::as_bool).unwrap_or(false)),
            Self::BrowserTabsRecalculate => Bool(settings.plugin_settings.get("browser_tabs").and_then(|value| value.get("recalc_each_query")).and_then(serde_json::Value::as_bool).unwrap_or(false)),
            Self::VirtualDesktopTimeout => Milliseconds(settings.plugin_settings.get("virtual_desktop")
                .and_then(|v| serde_json::from_value::<crate::plugins::virtual_desktop::VirtualDesktopPluginSettings>(v.clone()).ok())
                .unwrap_or_default().launch_timeout_ms),
            Self::VirtualDesktopRules => VirtualDesktopRules(settings.plugin_settings.get("virtual_desktop")
                .and_then(|v| serde_json::from_value::<crate::plugins::virtual_desktop::VirtualDesktopPluginSettings>(v.clone()).ok())
                .unwrap_or_default().auto_switch_rules),
            Self::StopwatchPrecision => Count(settings.stopwatch_preferences().precision as usize),
            Self::DiffWrapText => Bool(diff_preferences(settings).wrap_text),
            Self::DiffSyntaxHighlighting => Bool(diff_preferences(settings).syntax_highlighting),
            Self::DiffIgnoreWhitespace => Bool(diff_preferences(settings).ignore_whitespace),
            Self::DiffCaseSensitive => Bool(diff_preferences(settings).case_sensitive),
            Self::DiffPaneSplit => Float(diff_preferences(settings).pane_split),
            Self::DiffFolderSort => DiffFolderSort(diff_preferences(settings).folder_sort),
            Self::DiffFolderColumnWidths => DiffFolderColumnWidths(diff_preferences(settings).folder_column_widths.validated()),
            Self::StopwatchRefreshRate => Float(settings.stopwatch_preferences().refresh_rate),
            Self::NetworkRefresh => Float(settings.plugin_settings.get("network")
                .and_then(|v| serde_json::from_value::<crate::plugins::network::NetworkPluginSettings>(v.clone()).ok())
                .map_or(settings.net_refresh, |v| v.refresh_rate)),
            Self::NetworkUnit => NetworkUnit(settings.plugin_settings.get("network")
                .and_then(|v| serde_json::from_value::<crate::plugins::network::NetworkPluginSettings>(v.clone()).ok())
                .map_or(settings.net_unit, |v| v.unit)),
            Self::FileSearchConfiguration => {
                // The search window owns ui_preferences, including changes during editing.
                let mut config = settings.plugin_settings.get("file_search")
                    .and_then(|value| serde_json::from_value::<crate::file_search::settings::FileSearchSettings>(value.clone()).ok())
                    .unwrap_or_default();
                config.ui_preferences = Default::default();
                FileSearch(FileSearchConfiguration(Box::new(config)))
            }
            Self::NoteSaveOnClose => Bool(settings.note_save_on_close),
            Self::NoteConfirmDiscard => Bool(settings.note_confirm_discard_unsaved_changes),
            Self::NoteAlwaysOverwrite => Bool(settings.note_always_overwrite),
            Self::NoteImagesAsLinks => Bool(settings.note_images_as_links),
            Self::NoteRichMarkdownEnabled => Bool(settings.note.rich_markdown_enabled),
            Self::NoteSplitViewEnabled => Bool(settings.note.split_view_enabled),
            Self::NoteTaskListsEnabled => Bool(settings.note.task_lists_enabled),
            Self::NoteInteractiveCheckboxesEnabled => Bool(settings.note.interactive_checkboxes_enabled),
            Self::NoteCollapsibleSectionsEnabled => Bool(settings.note.collapsible_sections_enabled),
            Self::NoteCollapsedSectionsPersist => Bool(settings.note.collapsed_sections_persist),
            Self::NoteCalloutsEnabled => Bool(settings.note.callouts_enabled),
            Self::NoteBacklinksEnabled => Bool(settings.note.backlinks_enabled),
            Self::NoteAliasesEnabled => Bool(settings.note.aliases_enabled),
            Self::NoteTemplatesEnabled => Bool(settings.note.templates_enabled),
            Self::NoteDefaultViewMode => NoteViewMode(settings.note.default_view_mode),
            Self::NoteShowDetails => Bool(settings.note_show_details),
            Self::NoteMoreLimit => Count(settings.note_more_limit),
            Self::NotePanelSize => FloatPair(settings.note_panel_default_size),
            Self::NoteExternalOpen => NoteExternalOpen(settings.plugin_settings.get("note")
                .and_then(|value| serde_json::from_value::<NotePluginSettings>(value.clone()).ok()).unwrap_or_default().external_open),
            Self::NoteOutlineSidebarEnabled => Bool(settings.note.outline_sidebar_enabled),
            Self::NoteOutlineSidebarDefaultOpen => Bool(settings.note.outline_sidebar_default_open),
            Self::NoteMaxOutlineDepth => Count(settings.note.max_outline_depth),
            Self::PasteSequencesKeepDialogVisible => Bool(settings.paste_sequence.keep_dialog_visible_during_playback),
            Self::PasteSequencesEscapeCancelEnabled => Bool(settings.paste_sequence.escape_cancel_enabled),
            Self::RadialTooltipScope => TooltipScope(settings.radial.tooltip_scope),
            Self::RadialTooltipDelay => Milliseconds(settings.radial.tooltip_delay_ms),
            Self::RadialExpectedLayoutDiagnostics => Bool(settings.radial.show_expected_layout_diagnostics),
            Self::RadialEnabled => Bool(settings.radial.enabled),
            Self::RadialSharedTapHold => Bool(settings.radial.shared_tap_hold),
            Self::RadialHoldThreshold => Milliseconds(settings.radial.hold_threshold_ms),
            Self::RadialDefaultMenu => RadialMenu(settings.radial.default_menu_id.clone()),
            Self::RadialDefaultInteraction => RadialInteraction(settings.radial.default_interaction),
            Self::RadialSubmenuPresentation => RadialSubmenu(settings.radial.default_submenu_presentation),
            Self::RadialSafetyPolicy => RadialSafety(settings.radial.safety_policy),
            Self::RadialGlobalItemInputs => Bool(settings.radial.global_item_inputs),
            Self::RadialDefaultItemInputScope => RadialInputScope(settings.radial.default_item_input_scope),
            mouse => mouse.mouse_value(&effective_mouse_gesture_settings(settings).unwrap_or_default()),
        }
    }
    fn valid(self, value: &ScopedSettingValue) -> bool {
        use ScopedSettingValue::*;
        match (self, value) {
            (Self::VirtualDesktopTimeout, Milliseconds(v)) => (1_000..=30_000).contains(v),
            (Self::VirtualDesktopRules, VirtualDesktopRules(rules)) => {
                let mut ids = HashSet::new();
                rules.iter().all(|rule| !rule.id.trim().is_empty() && ids.insert(rule.id.clone()))
            }
            (Self::NetworkRefresh, Float(v)) => v.is_finite() && (0.1..=60.0).contains(v),
            (Self::NetworkUnit, NetworkUnit(_)) => true,
            (Self::StopwatchPrecision, Count(value)) => *value <= 9,
            (Self::HistoryLimit, HistoryLimit { limit, plugin: Some(plugin) }) => {
                limit == plugin && (10..=500).contains(limit)
            }
            (Self::DiffPaneSplit, Float(value)) => value.is_finite() && (0.1..=0.9).contains(value),
            (Self::DiffFolderSort, DiffFolderSort(_)) => true,
            (Self::DiffFolderColumnWidths, DiffFolderColumnWidths(value)) => *value == value.validated(),
            (Self::StopwatchRefreshRate, Float(value)) => value.is_finite() && (0.0..=5.0).contains(value),
            (Self::ToastDuration, Float(v)) => v.is_finite() && (0.1..=5.0).contains(v),
            (Self::TimerRefresh, Float(v)) => v.is_finite() && (0.1..=60.0).contains(v),
            (Self::QueryScale | Self::ListScale, Float(v)) => v.is_finite() && (0.5..=5.0).contains(v),
            (Self::FuzzyWeight | Self::UsageWeight, Float(v)) => {
                v.is_finite() && (0.0..=5.0).contains(v)
            }
            (Self::PageJump | Self::GridRows | Self::GridColumns, Count(v)) => {
                (1..=100).contains(v)
            }
            (Self::GridPluginOptOut, Strings(_)) => true,
            (Self::DashboardConfigPath | Self::DashboardDefaultLocation, OptionalText(_)) => true,
            (Self::StaticPosition | Self::StaticSize | Self::OffscreenPosition, OptionalPair(_)) => true,
            (
                Self::PreserveCommand
                | Self::RequireConfirmDestructive
                | Self::CalculationPadRememberSource
                | Self::DisableTimerUpdates
                | Self::ClearQueryAfterRun
                | Self::HideAfterRun
                | Self::EnableToasts
                | Self::ShowInlineErrors
                | Self::ShowErrorToasts
                | Self::DebugLogging
                | Self::QueryAutocomplete
                | Self::MatchExact
                | Self::GridEnabled
                | Self::GridRespectCapability
                | Self::AlwaysOnTop
                | Self::LauncherIcon
                | Self::LauncherTitle
                | Self::DashboardEnabled
                | Self::DashboardShowWhenEmpty
                | Self::ReduceDashboardWorkWhenUnfocused
                | Self::ShowDashboardDiagnostics
                | Self::PasteSequencesEscapeCancelEnabled
                | Self::PasteSequencesKeepDialogVisible
                | Self::CalculatorSaveOnEnter
                | Self::DiffWrapText | Self::DiffSyntaxHighlighting
                | Self::DiffIgnoreWhitespace | Self::DiffCaseSensitive
                | Self::ShellOpenInWezTerm
                | Self::MkMacroEnabled
                | Self::BrowserTabsRecalculate
                | Self::NoteSaveOnClose
                | Self::NoteConfirmDiscard
                | Self::NoteAlwaysOverwrite
                | Self::NoteImagesAsLinks
                | Self::NoteRichMarkdownEnabled
                | Self::NoteSplitViewEnabled
                | Self::NoteTaskListsEnabled
                | Self::NoteInteractiveCheckboxesEnabled
                | Self::NoteCollapsibleSectionsEnabled
                | Self::NoteCollapsedSectionsPersist
                | Self::NoteCalloutsEnabled
                | Self::NoteBacklinksEnabled
                | Self::NoteAliasesEnabled
                | Self::NoteTemplatesEnabled
                | Self::NoteOutlineSidebarEnabled
                | Self::NoteOutlineSidebarDefaultOpen
                | Self::NoteShowDetails,
                Bool(_),
            ) => true,
            (Self::FollowMouse | Self::StaticLocationEnabled | Self::MouseGesturesEnabled | Self::MouseGesturesPracticeMode | Self::MouseGesturesDebugLogging | Self::MouseGesturesShowTrail | Self::MouseGesturesShowHint | Self::ClipboardModifyHideAfterApply,
                Bool(_),
            ) => true,
            (Self::ClipboardModifyWidth, Float(value)) => (320.0..=2400.0).contains(value),
            (Self::ClipboardModifyHeight, Float(value)) => (240.0..=1600.0).contains(value),
            (Self::ClipboardModifyNavigationWidth, Float(value)) => (80.0..=500.0).contains(value),
            (Self::ClipboardModifySplitRatio, Float(value)) => (0.1..=0.9).contains(value),
            (Self::ClipboardModifyTemplateFilter | Self::ClipboardModifyPipelineFilter
                | Self::ClipboardModifyManagementSort, OptionalText(Some(_))) => true,
            (Self::ClipboardModifyManagementSortAscending, Bool(_)) => true,
            (Self::ColorPickerColor, Color(_)) => true,
            (Self::FileSearchConfiguration, FileSearch(FileSearchConfiguration(config))) => {
                config.validate_max_values().is_empty()
                    && config.max_search_results <= 10_000
                    && config.max_matches_per_content_file <= 1_000
                    && config.ui_preferences == Default::default()
            }
            (Self::RadialTooltipScope, TooltipScope(_)) | (Self::RadialExpectedLayoutDiagnostics, Bool(_)) => true,
            (Self::RadialTooltipDelay, Milliseconds(_)) => true,
            (Self::RadialEnabled | Self::RadialSharedTapHold | Self::RadialGlobalItemInputs, Bool(_)) => true,
            (Self::RadialHoldThreshold, Milliseconds(_)) => true,
            (Self::RadialDefaultMenu, RadialMenu(_)) | (Self::RadialDefaultInteraction, RadialInteraction(_))
            | (Self::RadialSubmenuPresentation, RadialSubmenu(_)) | (Self::RadialSafetyPolicy, RadialSafety(_))
            | (Self::RadialDefaultItemInputScope, RadialInputScope(_)) => true,
            (Self::NoteDefaultViewMode, NoteViewMode(_)) => true,
            (Self::NoteExternalOpen, NoteExternalOpen(_)) => true,
            (Self::NoteMaxOutlineDepth, Count(depth)) => (1..=6).contains(depth),
            (Self::NoteMoreLimit, Count(limit)) => *limit >= 1,
            (Self::NotePanelSize, FloatPair((width, height))) => {
                (200.0..=2000.0).contains(width) && (150.0..=1600.0).contains(height)
            }
            (Self::MouseGesturesTrailColor, Color(_))
            | (Self::MouseGesturesCancelBehavior, CancelBehavior(_))
            | (Self::MouseGesturesNoMatchBehavior, NoMatchBehavior(_))
            | (Self::MouseGesturesWheelCycleGate, WheelCycleGate(_)) => true,
            (Self::MouseGesturesTrailWidth, Float(v)) => (1.0..=20.0).contains(v),
            (Self::MouseGesturesTrailStartMove, Float(v)) => v.is_finite() && *v >= 0.0,
            (Self::MouseGesturesTrailInterval, Milliseconds(v)) => (4..=250).contains(v),
            (Self::MouseGesturesRecognitionInterval, Milliseconds(v)) => (4..=500).contains(v),
            (Self::MouseGesturesHintOffset, FloatPair((x, y))) => {
                (-200.0..=200.0).contains(x) && (-200.0..=200.0).contains(y)
            }
            (Self::MouseGesturesIgnoreTitles, Strings(titles)) => {
                !normalize_ignore_window_titles(&mut titles.clone())
            }
            _ => false,
        }
    }
}

impl ScopedSettingValue {
    fn raw(&self) -> Result<Box<serde_json::value::RawValue>, ScopedSettingsError> {
        let text = match self {
            Self::VirtualDesktopRules(value) => serde_json::to_string(value),
            Self::NetworkUnit(value) => serde_json::to_string(value),
            Self::Bool(value) => serde_json::to_string(value),
            Self::FileSearch(value) => serde_json::to_string(&value.0),
            Self::DiffFolderSort(value) => serde_json::to_string(value),
            Self::DiffFolderColumnWidths(value) => serde_json::to_string(value),
            Self::Float(value) => serde_json::to_string(value),
            Self::Count(value) => serde_json::to_string(value),
            Self::HistoryLimit { limit, .. } => serde_json::to_string(limit),
            Self::Strings(value) => serde_json::to_string(value),
            Self::OptionalText(value) => serde_json::to_string(value),
            Self::OptionalPair(value) => serde_json::to_string(value),
            Self::Color(value) => serde_json::to_string(value),
            Self::Milliseconds(value) => serde_json::to_string(value),
            Self::FloatPair(value) => serde_json::to_string(value),
            Self::CancelBehavior(value) => serde_json::to_string(value),
            Self::NoMatchBehavior(value) => serde_json::to_string(value),
            Self::WheelCycleGate(value) => serde_json::to_string(value),
            Self::NoteViewMode(value) => serde_json::to_string(value),
            Self::NoteExternalOpen(value) => serde_json::to_string(value),
            Self::TooltipScope(value) => serde_json::to_string(value),
            Self::RadialMenu(value) => serde_json::to_string(value),
            Self::RadialInteraction(value) => serde_json::to_string(value),
            Self::RadialSubmenu(value) => serde_json::to_string(value),
            Self::RadialSafety(value) => serde_json::to_string(value),
            Self::RadialInputScope(value) => serde_json::to_string(value),
        }
        .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        serde_json::value::RawValue::from_string(text)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))
    }
}

fn effective_color_picker_color(settings: &Settings) -> [u8; 4] {
    let default = || {
        ColorPickerPlugin::default()
            .default_settings()
            .and_then(|settings| {
                serde_json::from_value(settings.get("color")?.clone()).ok()
            })
            .unwrap_or([255, 0, 0, 255])
    };
    settings
        .plugin_settings
        .get("color_picker")
        .and_then(|settings| settings.get("color"))
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_else(default)
}

fn effective_mouse_gesture_settings(settings: &Settings) -> Result<MouseGestureSettings, ScopedSettingsError> {
    settings
        .plugin_settings
        .get("mouse_gestures")
        .map(|value| serde_json::from_value(value.clone())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Mouse Gestures settings: {error}"))))
        .unwrap_or_else(|| Ok(MouseGestureSettings::default()))
}

fn mouse_gesture_changes(
    baseline: &MouseGestureSettings,
    desired: &MouseGestureSettings,
) -> Vec<ScopedSettingChange> {
    MOUSE_GESTURE_FIELDS.iter().copied().filter_map(|field| {
        let baseline = field.mouse_value(baseline);
        let desired = field.mouse_value(desired);
        (baseline != desired).then_some(ScopedSettingChange { field, baseline, desired })
    }).collect()
}

fn unique_mouse_settings_root(bytes: &[u8]) -> Result<RawSettingsObject, ScopedSettingsError> {
    let text = std::str::from_utf8(bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
    super::omni_preferences::unique_object(text)
        .map_err(|error| ScopedSettingsError::Store(error.to_string()))
}

fn is_positional_settings(bytes: &[u8]) -> bool {
    bytes.iter().copied().find(|byte| !byte.is_ascii_whitespace()) == Some(b'[')
}

fn positional_settings_object(
    slots: &[Box<serde_json::value::RawValue>],
    fields: &[(String, Box<serde_json::value::RawValue>)],
) -> RawSettingsObject {
    fields.iter().zip(slots)
        .map(|((name, _), value)| (name.clone(), value.clone()))
        .collect()
}

fn mouse_gestures_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    mouse_gestures_objects_inner(root, false)
}

fn mouse_gestures_objects_inner(root: &RawSettingsObject, strict: bool) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let decode = |value: &serde_json::value::RawValue, label: &str| {
        if strict {
            super::omni_preferences::unique_object(value.get())
                .map_err(|error| ScopedSettingsError::Store(format!("Invalid {label}: {error}")))
        } else {
            serde_json::from_str(value.get())
                .map_err(|error| ScopedSettingsError::Store(format!("Invalid {label}: {error}")))
        }
    };
    let plugins = match root.get("plugin_settings") {
        None => RawSettingsObject::new(),
        Some(value) => decode(value, "plugin_settings")?,
    };
    let mouse = match plugins.get("mouse_gestures") {
        None => RawSettingsObject::new(),
        Some(value) => decode(value, "Mouse Gestures settings")?,
    };
    for key in ["enabled", "practice_mode"] {
        if let Some(value) = mouse.get(key) {
            serde_json::from_str::<bool>(value.get()).map_err(|error| ScopedSettingsError::Store(format!("Invalid Mouse Gestures {key}: {error}")))?;
        }
    }
    Ok((plugins, mouse))
}

fn color_picker_objects(
    root: &RawSettingsObject,
) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = match root.get("plugin_settings") {
        None => RawSettingsObject::new(),
        Some(value) => super::omni_preferences::unique_object(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?,
    };
    let color_picker = match plugins.get("color_picker") {
        None => RawSettingsObject::new(),
        Some(value) => super::omni_preferences::unique_object(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Color Picker settings: {error}")))?,
    };
    if let Some(value) = color_picker.get("color") {
        serde_json::from_str::<[u8; 4]>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Color Picker RGBA channels: {error}")))?;
    }
    Ok((plugins, color_picker))
}

fn file_search_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let object = |value: Option<&Box<serde_json::value::RawValue>>| {
        value.map(|value| super::omni_preferences::unique_object(value.get()))
            .transpose().map(Option::unwrap_or_default)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))
    };
    let plugins = object(root.get("plugin_settings"))?;
    let config = object(plugins.get("file_search"))?;
    if let Some(raw) = plugins.get("file_search") {
        serde_json::from_str::<crate::file_search::settings::FileSearchSettings>(raw.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid File Search settings: {error}")))?;
    }
    Ok((plugins, config))
}

fn mkmacro_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let config = plugins.get("mkmacro").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid MkMacro settings: {error}")))?
        .unwrap_or_default();
    if let Some(value) = config.get("enabled") {
        serde_json::from_str::<bool>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid MkMacro enabled: {error}")))?;
    }
    Ok((plugins, config))
}

fn shell_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let shell = plugins.get("shell").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid Shell settings: {error}")))?
        .unwrap_or_default();
    if let Some(value) = shell.get("open_in_wezterm") {
        serde_json::from_str::<bool>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Shell open_in_wezterm: {error}")))?;
    }
    Ok((plugins, shell))
}

fn history_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let history = plugins.get("history").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid History settings: {error}")))?
        .unwrap_or_default();
    if let Some(value) = history.get("max_entries") {
        serde_json::from_str::<usize>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid History max_entries: {error}")))?;
    }
    Ok((plugins, history))
}

fn diff_preferences(settings: &Settings) -> crate::diff::settings::DiffConfigV1 {
    settings.plugin_settings.get("diff")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

fn diff_objects(
    root: &RawSettingsObject,
) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|raw| super::omni_preferences::unique_object(raw.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let Some(raw) = plugins.get("diff") else {
        return Ok((plugins, RawSettingsObject::new()));
    };
    let diff = super::omni_preferences::unique_object(raw.get())
        .map_err(|error| ScopedSettingsError::Store(format!("Invalid Diff settings: {error}")))?;
    for key in ["folder_sort", "folder_column_widths"] {
        if let Some(value) = diff.get(key) {
            super::omni_preferences::unique_object(value.get())
                .map_err(|error| ScopedSettingsError::Store(format!("Invalid Diff {key}: {error}")))?;
        }
    }
    let config: crate::diff::settings::DiffConfigV1 = serde_json::from_str(raw.get())
        .map_err(|error| ScopedSettingsError::Store(format!("Invalid Diff settings: {error}")))?;
    if config.version != crate::diff::settings::DIFF_CONFIG_VERSION {
        return Err(ScopedSettingsError::Store(format!("Unsupported Diff settings version {}", config.version)));
    }
    if !ScopedSetting::DiffPaneSplit.valid(&ScopedSettingValue::Float(config.pane_split)) {
        return Err(ScopedSettingsError::Invalid(ScopedSetting::DiffPaneSplit));
    }
    Ok((plugins, diff))
}

fn calculator_objects(
    root: &RawSettingsObject,
) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = match root.get("plugin_settings") {
        None => RawSettingsObject::new(),
        Some(value) => super::omni_preferences::unique_object(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?,
    };
    let calculator = match plugins.get("calculator") {
        None => RawSettingsObject::new(),
        Some(value) => super::omni_preferences::unique_object(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Calculator settings: {error}")))?,
    };
    if let Some(value) = calculator.get("save_on_enter") {
        serde_json::from_str::<bool>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Calculator save_on_enter: {error}")))?;
    }
    Ok((plugins, calculator))
}

fn browser_tabs_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let browser = plugins.get("browser_tabs").map(|value| super::omni_preferences::unique_object(value.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid Browser Tabs settings: {error}")))?
        .unwrap_or_default();
    if let Some(value) = browser.get("recalc_each_query") {
        serde_json::from_str::<bool>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Browser Tabs recalc_each_query: {error}")))?;
    }
    Ok((plugins, browser))
}

fn note_external_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject, NoteExternalOpen), ScopedSettingsError> {
    let plugins = root.get("plugin_settings").map(|raw| super::omni_preferences::unique_object(raw.get()))
        .transpose().map_err(|error| ScopedSettingsError::Store(format!("Invalid plugin_settings: {error}")))?
        .unwrap_or_default();
    let (note, external_open) = if let Some(raw) = plugins.get("note") {
        let note = super::omni_preferences::unique_object(raw.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Notes options: {error}")))?;
        let typed = serde_json::from_str::<NotePluginSettings>(raw.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid Notes options: {error}")))?;
        (note, typed.external_open)
    } else { (RawSettingsObject::new(), NotePluginSettings::default().external_open) };
    Ok((plugins, note, external_open))
}

pub(super) fn note_external_open_from_raw(settings: &Settings, bytes: &[u8]) -> Option<NoteExternalOpen> {
    let root = if bytes.iter().all(u8::is_ascii_whitespace) {
        RawSettingsObject::new()
    } else if is_positional_settings(bytes) {
        let slots = serde_json::from_slice::<Vec<Box<serde_json::value::RawValue>>>(bytes).ok()?;
        let fields = super::omni_preferences::ordered_fields(settings).ok()?;
        positional_settings_object(&slots, &fields)
    } else {
        super::omni_preferences::unique_object(std::str::from_utf8(bytes).ok()?).ok()?
    };
    note_external_objects(&root).ok().map(|(_, _, choice)| choice)
}

impl ScopedSetting {
    fn diff_key(self) -> Option<&'static str> {
        match self {
            Self::DiffWrapText => Some("wrap_text"),
            Self::DiffSyntaxHighlighting => Some("syntax_highlighting"),
            Self::DiffIgnoreWhitespace => Some("ignore_whitespace"),
            Self::DiffCaseSensitive => Some("case_sensitive"),
            Self::DiffPaneSplit => Some("pane_split"),
            Self::DiffFolderSort => Some("folder_sort"),
            Self::DiffFolderColumnWidths => Some("folder_column_widths"),
            _ => None,
        }
    }

    fn clipboard_key(self) -> Option<&'static str> {
        match self {
            Self::ClipboardModifyHideAfterApply => Some("hide_launcher_after_apply"),
            Self::ClipboardModifyWidth => Some("dialog_width"),
            Self::ClipboardModifyHeight => Some("dialog_height"),
            Self::ClipboardModifyNavigationWidth => Some("navigation_width"),
            Self::ClipboardModifySplitRatio => Some("source_preview_split_ratio"),
            Self::ClipboardModifyTemplateFilter => Some("template_filter"),
            Self::ClipboardModifyPipelineFilter => Some("pipeline_filter"),
            Self::ClipboardModifyManagementSort => Some("management_sort_field"),
            Self::ClipboardModifyManagementSortAscending => Some("management_sort_ascending"),
            _ => None,
        }
    }
}

fn clipboard_objects(root: &RawSettingsObject) -> Result<(RawSettingsObject, RawSettingsObject), ScopedSettingsError> {
    let object = |raw: Option<&Box<serde_json::value::RawValue>>, name: &str| -> Result<RawSettingsObject, ScopedSettingsError> {
        match raw {
            None => Ok(RawSettingsObject::new()),
            Some(value) => super::omni_preferences::unique_object(value.get())
                .map_err(|error| ScopedSettingsError::Store(format!("Invalid {name}: {error}"))),
        }
    };
    let plugins = object(root.get("plugin_settings"), "plugin_settings")?;
    let clipboard = object(plugins.get("clipboard_modify"), "clipboard_modify")?;
    if let Some(value) = plugins.get("clipboard_modify") {
        serde_json::from_str::<ClipboardModifyPluginSettings>(value.get())
            .map_err(|error| ScopedSettingsError::Store(format!("Invalid clipboard settings: {error}")))?;
    }
    Ok((plugins, clipboard))
}

fn screenshot_error(message: impl ToString) -> ScreenshotPreferencesError {
    ScreenshotPreferencesError::Store(message.to_string())
}

fn screenshot_optional_source(path: &Path) -> Result<Option<Vec<u8>>, ScreenshotPreferencesError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(screenshot_error(error)),
    }
}

fn screenshot_root_object(
    path: &Path,
    bytes: Option<&[u8]>,
) -> Result<
    (
        Settings,
        RawSettingsObject,
        bool,
        Vec<Box<serde_json::value::RawValue>>,
        Vec<(String, Box<serde_json::value::RawValue>)>,
    ),
    ScreenshotPreferencesError,
> {
    let source = bytes.unwrap_or_default();
    let settings = parse_effective_settings(path, source).map_err(screenshot_error)?;
    let positional = is_positional_settings(source);
    let (root, slots, fields) = if positional {
        let slots = serde_json::from_slice::<Vec<Box<serde_json::value::RawValue>>>(source)
            .map_err(screenshot_error)?;
        let fields =
            super::omni_preferences::ordered_fields(&settings).map_err(screenshot_error)?;
        let root = positional_settings_object(&slots, &fields);
        (root, slots, fields)
    } else if source.iter().all(u8::is_ascii_whitespace) {
        (RawSettingsObject::new(), Vec::new(), Vec::new())
    } else {
        let root = serde_json::from_slice::<RawSettingsObject>(source).map_err(screenshot_error)?;
        (root, Vec::new(), Vec::new())
    };
    Ok((settings, root, positional, slots, fields))
}

fn screenshot_mirror(
    root: &RawSettingsObject,
) -> Result<ScreenshotMirrorShape, ScreenshotPreferencesError> {
    let plugins = match root.get("plugin_settings") {
        Some(value) => super::omni_preferences::unique_object(value.get())
            .map_err(|error| screenshot_error(format!("Invalid plugin_settings: {error}")))?,
        None => RawSettingsObject::new(),
    };
    let Some(value) = plugins.get("screenshot") else {
        return Ok(ScreenshotMirrorShape::Missing);
    };
    if !value.get().trim_start().starts_with('{') {
        return Ok(ScreenshotMirrorShape::Other(value.get().to_owned()));
    }
    let object = super::omni_preferences::unique_object(value.get()).map_err(|error| {
        screenshot_error(format!("Invalid Screenshot plugin settings: {error}"))
    })?;
    let leaves = std::array::from_fn(|index| {
        object
            .get(SCREENSHOT_KEYS[index])
            .map(|value| value.get().to_owned())
    });
    Ok(ScreenshotMirrorShape::Object(leaves))
}

fn screenshot_field_value(
    values: &ScreenshotPluginSettings,
    field: ScreenshotPreference,
) -> serde_json::Value {
    match field {
        ScreenshotPreference::Directory => serde_json::Value::String(values.screenshot_dir.clone()),
        ScreenshotPreference::SaveFileOnCopy => {
            serde_json::Value::Bool(values.screenshot_save_file)
        }
        ScreenshotPreference::UseEditor => serde_json::Value::Bool(values.screenshot_use_editor),
        ScreenshotPreference::AutoSave => serde_json::Value::Bool(values.screenshot_auto_save),
    }
}

fn screenshot_fields_changed(
    baseline: &ScreenshotPluginSettings,
    desired: &ScreenshotPluginSettings,
) -> Vec<ScreenshotPreference> {
    [
        ScreenshotPreference::Directory,
        ScreenshotPreference::SaveFileOnCopy,
        ScreenshotPreference::UseEditor,
        ScreenshotPreference::AutoSave,
    ]
    .into_iter()
    .filter(|field| {
        screenshot_field_value(baseline, *field) != screenshot_field_value(desired, *field)
    })
    .collect()
}

fn screenshot_field_key(field: ScreenshotPreference) -> &'static str {
    match field {
        ScreenshotPreference::Directory => "screenshot_dir",
        ScreenshotPreference::SaveFileOnCopy => "screenshot_save_file",
        ScreenshotPreference::UseEditor => "screenshot_use_editor",
        ScreenshotPreference::AutoSave => "screenshot_auto_save",
    }
}

fn screenshot_mirror_leaf(
    mirror: &ScreenshotMirrorShape,
    field: ScreenshotPreference,
) -> Option<&str> {
    let ScreenshotMirrorShape::Object(leaves) = mirror else {
        return None;
    };
    let index = match field {
        ScreenshotPreference::Directory => 0,
        ScreenshotPreference::SaveFileOnCopy => 1,
        ScreenshotPreference::UseEditor => 2,
        ScreenshotPreference::AutoSave => 3,
    };
    leaves[index].as_deref()
}

fn screenshot_mirror_projected_values(
    mirror: &ScreenshotMirrorShape,
    changed: &[ScreenshotPreference],
    desired: &ScreenshotPluginSettings,
) -> Option<ScreenshotPluginSettings> {
    let mut object = RawSettingsObject::new();
    for field in [
        ScreenshotPreference::Directory,
        ScreenshotPreference::SaveFileOnCopy,
        ScreenshotPreference::UseEditor,
        ScreenshotPreference::AutoSave,
    ] {
        let raw = if changed.contains(&field) {
            screenshot_raw_value(desired, field).ok()?
        } else {
            serde_json::value::RawValue::from_string(
                screenshot_mirror_leaf(mirror, field)?.to_owned(),
            )
            .ok()?
        };
        object.insert(screenshot_field_key(field).to_owned(), raw);
    }
    let bytes = serde_json::to_vec(&object).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn screenshot_raw_value(
    values: &ScreenshotPluginSettings,
    field: ScreenshotPreference,
) -> Result<Box<serde_json::value::RawValue>, ScreenshotPreferencesError> {
    let value = screenshot_field_value(values, field);
    serde_json::value::to_raw_value(&value).map_err(screenshot_error)
}

fn screenshot_set_canonical(
    root: &mut RawSettingsObject,
    values: &ScreenshotPluginSettings,
    field: ScreenshotPreference,
) -> Result<(), ScreenshotPreferencesError> {
    let value = match field {
        ScreenshotPreference::Directory if values.screenshot_dir.trim().is_empty() => {
            serde_json::Value::Null
        }
        _ => screenshot_field_value(values, field),
    };
    root.insert(
        screenshot_field_key(field).to_owned(),
        serde_json::value::to_raw_value(&value).map_err(screenshot_error)?,
    );
    Ok(())
}

fn screenshot_snapshot_from_parts(
    settings: Settings,
    root: &RawSettingsObject,
) -> Result<ScreenshotPreferencesSnapshot, ScreenshotPreferencesError> {
    let mirror = screenshot_mirror(root)?;
    Ok(ScreenshotPreferencesSnapshot {
        values: ScreenshotPluginSettings {
            screenshot_dir: settings.screenshot_dir.clone().unwrap_or_default(),
            screenshot_save_file: settings.screenshot_save_file,
            screenshot_use_editor: settings.screenshot_use_editor,
            screenshot_auto_save: settings.screenshot_auto_save,
        },
        canonical_directory: settings.screenshot_dir,
        mirror,
    })
}

fn screenshot_canonical_field_matches(
    actual: &ScreenshotPreferencesSnapshot,
    baseline: &ScreenshotPreferencesSnapshot,
    field: ScreenshotPreference,
) -> bool {
    match field {
        ScreenshotPreference::Directory => {
            actual.canonical_directory == baseline.canonical_directory
        }
        _ => {
            screenshot_field_value(&actual.values, field)
                == screenshot_field_value(&baseline.values, field)
        }
    }
}

pub(super) fn screenshot_snapshot_from_bytes(
    path: &Path,
    bytes: Option<&[u8]>,
) -> Result<ScreenshotPreferencesSnapshot, ScreenshotPreferencesError> {
    let (settings, root, _, _, _) = screenshot_root_object(path, bytes)?;
    screenshot_snapshot_from_parts(settings, &root)
}

fn normalized_screenshot(
    baseline: &ScreenshotPreferencesSnapshot,
    desired: &ScreenshotPluginSettings,
) -> ScreenshotPluginSettings {
    let mut normalized = desired.clone();
    if normalized.screenshot_dir != baseline.values.screenshot_dir
        && normalized.screenshot_dir.trim().is_empty()
    {
        normalized.screenshot_dir.clear();
    }
    normalized
}

impl Settings {
    /// Read Screenshot's canonical fields and the legacy plugin leaves that
    /// the stock Settings editor projects back into them.
    pub fn screenshot_preferences_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<ScreenshotPreferencesSnapshot, ScreenshotPreferencesError> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = screenshot_optional_source(path)?;
        screenshot_snapshot_from_bytes(path, bytes.as_deref())
    }

    pub fn save_screenshot_preferences_checked(
        path: impl AsRef<Path>,
        baseline: &ScreenshotPreferencesSnapshot,
        desired: &ScreenshotPluginSettings,
    ) -> Result<ScreenshotPreferencesAcknowledgement, ScreenshotPreferencesError> {
        Self::save_screenshot_preferences_inner(path.as_ref(), baseline, desired, None)
    }

    pub(crate) fn save_screenshot_preferences_cancellable(
        path: &Path,
        baseline: &ScreenshotPreferencesSnapshot,
        desired: &ScreenshotPluginSettings,
        token: &SettingsBooleanSaveToken,
    ) -> Result<ScreenshotPreferencesAcknowledgement, ScreenshotPreferencesError> {
        if !token.mark_waiting_for_settings() {
            return Err(ScreenshotPreferencesError::Cancelled);
        }
        Self::save_screenshot_preferences_inner(path, baseline, desired, Some(token))
    }

    fn save_screenshot_preferences_inner(
        path: &Path,
        baseline: &ScreenshotPreferencesSnapshot,
        desired: &ScreenshotPluginSettings,
        token: Option<&SettingsBooleanSaveToken>,
    ) -> Result<ScreenshotPreferencesAcknowledgement, ScreenshotPreferencesError> {
        let _transaction = transaction_guard();
        if token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            return Err(ScreenshotPreferencesError::Cancelled);
        }
        let original = screenshot_optional_source(path)?;
        let (next, candidate) =
            Self::screenshot_candidate(path, original.as_deref(), baseline, desired)?;
        let Some(candidate) = candidate else {
            if screenshot_optional_source(path)? != original {
                return Err(screenshot_error(
                    "Settings changed while reading Screenshot preferences; reload and retry",
                ));
            }
            return Ok(ScreenshotPreferencesAcknowledgement {
                snapshot: next,
                persisted: false,
            });
        };
        Self::install_screenshot_candidate(path, original, candidate, next, token)
    }

    fn screenshot_candidate(
        path: &Path,
        original: Option<&[u8]>,
        baseline: &ScreenshotPreferencesSnapshot,
        desired: &ScreenshotPluginSettings,
    ) -> Result<(ScreenshotPreferencesSnapshot, Option<Vec<u8>>), ScreenshotPreferencesError> {
        let (settings, root, positional, mut slots, fields) =
            screenshot_root_object(path, original)?;
        let actual = screenshot_snapshot_from_parts(settings, &root)?;

        let normalized = normalized_screenshot(baseline, desired);
        let changed = screenshot_fields_changed(&baseline.values, &normalized);
        if changed.is_empty() {
            return Ok((actual, None));
        }
        if matches!(baseline.mirror, ScreenshotMirrorShape::Other(_))
            || matches!(actual.mirror, ScreenshotMirrorShape::Other(_))
        {
            return Err(screenshot_error(
                "Screenshot plugin settings are not a JSON object; repair the Screenshot entry before saving",
            ));
        }

        let mut mirror_write = changed.clone();
        if let Some(projected) =
            screenshot_mirror_projected_values(&baseline.mirror, &changed, &normalized)
        {
            for field in [
                ScreenshotPreference::Directory,
                ScreenshotPreference::SaveFileOnCopy,
                ScreenshotPreference::UseEditor,
                ScreenshotPreference::AutoSave,
            ] {
                if screenshot_field_value(&projected, field)
                    != screenshot_field_value(&normalized, field)
                    && !mirror_write.contains(&field)
                {
                    mirror_write.push(field);
                }
            }
        }

        for field in &mirror_write {
            if !screenshot_canonical_field_matches(&actual, baseline, *field)
                || screenshot_mirror_leaf(&actual.mirror, *field)
                    != screenshot_mirror_leaf(&baseline.mirror, *field)
            {
                return Err(ScreenshotPreferencesError::Conflict(*field));
            }
        }

        let mut root = if positional {
            root
        } else if original.is_none_or(|bytes| bytes.iter().all(u8::is_ascii_whitespace)) {
            // A new profile starts with Settings::default(). An existing JSON
            // object lacking these two fields instead loads None and false.
            let mut initial = RawSettingsObject::new();
            for field in [ScreenshotPreference::Directory, ScreenshotPreference::SaveFileOnCopy] {
                screenshot_set_canonical(&mut initial, &actual.values, field)?;
            }
            initial
        } else {
            let text = std::str::from_utf8(original.unwrap_or_default())
                .map_err(screenshot_error)?;
            super::omni_preferences::unique_object(text)
                .map_err(|error| screenshot_error(format!("Invalid Settings object: {error}")))?
        };

        let mut plugins = match root.get("plugin_settings") {
            Some(value) => super::omni_preferences::unique_object(value.get())
                .map_err(|error| screenshot_error(format!("Invalid plugin_settings: {error}")))?,
            None => RawSettingsObject::new(),
        };
        let mut screenshot = match plugins.get("screenshot") {
            Some(value) if value.get().trim_start().starts_with('{') => {
                super::omni_preferences::unique_object(value.get()).map_err(|error| {
                    screenshot_error(format!("Invalid Screenshot plugin settings: {error}"))
                })?
            }
            Some(_) => {
                return Err(screenshot_error(
                    "Screenshot plugin settings are not a JSON object; repair the Screenshot entry before saving",
                ));
            }
            None => RawSettingsObject::new(),
        };

        for field in &mirror_write {
            screenshot.insert(
                screenshot_field_key(*field).to_owned(),
                screenshot_raw_value(&normalized, *field)?,
            );
        }
        plugins.insert(
            "screenshot".into(),
            super::raw_value(&screenshot).map_err(screenshot_error)?,
        );
        root.insert(
            "plugin_settings".into(),
            super::raw_value(&plugins).map_err(screenshot_error)?,
        );

        for field in &changed {
            screenshot_set_canonical(&mut root, &normalized, *field)?;
        }

        let candidate = if positional {
            for key in changed
                .iter()
                .map(|field| screenshot_field_key(*field))
                .chain(std::iter::once("plugin_settings"))
            {
                let Some(index) = fields.iter().position(|(name, _)| name == key) else {
                    return Err(screenshot_error(format!(
                        "Settings schema has no {key} field"
                    )));
                };
                while slots.len() <= index {
                    slots.push(fields[slots.len()].1.clone());
                }
                if let Some(value) = root.get(key) {
                    slots[index] = value.clone();
                }
            }
            serde_json::to_vec(&slots).map_err(screenshot_error)?
        } else {
            serde_json::to_vec(&root).map_err(screenshot_error)?
        };
        let next = screenshot_snapshot_from_bytes(path, Some(&candidate))?;
        if next.values != normalized {
            return Err(screenshot_error(
                "Screenshot Settings verification did not match the requested values",
            ));
        }

        Ok((next, Some(candidate)))
    }

    fn install_screenshot_candidate(
        path: &Path,
        original: Option<Vec<u8>>,
        candidate: Vec<u8>,
        next: ScreenshotPreferencesSnapshot,
        token: Option<&SettingsBooleanSaveToken>,
    ) -> Result<ScreenshotPreferencesAcknowledgement, ScreenshotPreferencesError> {
        let claimed = std::cell::Cell::new(false);
        let changed_while_saving = std::cell::Cell::new(false);
        let cancelled = std::cell::Cell::new(false);
        let current = || {
            if screenshot_optional_source(path).ok().as_ref() != Some(&original) {
                changed_while_saving.set(true);
                return false;
            }
            if !claimed.get() && token.is_some_and(|token| !token.begin_irrevocable_commit()) {
                cancelled.set(true);
                return false;
            }
            claimed.set(true);
            true
        };
        if original.is_some() {
            let result = crate::common::atomic_file::save_atomic_if(path, &candidate, current);
            if cancelled.get() {
                return Err(ScreenshotPreferencesError::Cancelled);
            }
            if changed_while_saving.get() {
                return Err(screenshot_error(
                    "Settings changed while saving Screenshot preferences; reload and retry",
                ));
            }
            result.map_err(screenshot_error)?;
        } else {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(screenshot_error)?;
            staged.write_all(&candidate).map_err(screenshot_error)?;
            staged.flush().map_err(screenshot_error)?;
            staged.as_file().sync_all().map_err(screenshot_error)?;
            if !current() {
                if cancelled.get() {
                    return Err(ScreenshotPreferencesError::Cancelled);
                }
                return Err(screenshot_error(
                    "Settings changed while saving Screenshot preferences; reload and retry",
                ));
            }
            staged
                .persist_noclobber(path)
                .map_err(|error| screenshot_error(error.error))?;
        }
        let verified = (|| {
            let bytes = screenshot_optional_source(path)?
                .ok_or_else(|| screenshot_error("Settings disappeared after Screenshot save"))?;
            if bytes != candidate {
                return Err(screenshot_error("Settings changed after Screenshot save"));
            }
            let readback = screenshot_snapshot_from_bytes(path, Some(&bytes))?;
            if readback != next {
                return Err(screenshot_error(
                    "Screenshot Settings readback differs from the committed values",
                ));
            }
            Ok(readback)
        })()
        .map_err(|error: ScreenshotPreferencesError| {
            ScreenshotPreferencesError::CommittedUnverified(error.to_string())
        })?;
        Ok(ScreenshotPreferencesAcknowledgement {
            snapshot: verified,
            persisted: true,
        })
    }
}

impl Settings {
    pub fn mkmacro_enabled_preference(&self) -> Result<bool, String> {
        let default = crate::plugins::mkmacro::MkMacroPluginSettings::default().enabled;
        let Some(value) = self.plugin_settings.get("mkmacro") else { return Ok(default) };
        let config = value.as_object().ok_or("MkMacro settings must be an object.")?;
        match config.get("enabled") {
            Some(value) => value.as_bool().ok_or_else(|| "MkMacro enabled must be a boolean.".into()),
            None => Ok(default),
        }
    }

    pub fn history_limit_preferences(&self) -> Result<ScopedSettingValue, String> {
        let value = ScopedSetting::HistoryLimit.value(self);
        if let Some(history) = self.plugin_settings.get("history") {
            let config = history.as_object().ok_or("History settings must be an object.")?;
            if config.contains_key("max_entries")
                && matches!(value, ScopedSettingValue::HistoryLimit { plugin: None, .. })
            {
                return Err("History max_entries must be a nonnegative integer.".into());
            }
        }
        Ok(value)
    }

    pub fn stopwatch_preferences(&self) -> crate::plugins::stopwatch::StopwatchPluginSettings {
        self.plugin_settings.get("stopwatch")
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    }

    pub fn read_mouse_gesture_settings(
        path: impl AsRef<Path>,
    ) -> Result<MouseGestureSettings, ScopedSettingsError> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = read_exact_bytes(path)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        let settings = parse_effective_settings(path, &bytes)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        if !bytes.iter().all(u8::is_ascii_whitespace) {
            let raw = if is_positional_settings(&bytes) {
                let slots = serde_json::from_slice::<Vec<Box<serde_json::value::RawValue>>>(&bytes)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
                let fields = super::omni_preferences::ordered_fields(&settings)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
                positional_settings_object(&slots, &fields)
            } else {
                unique_mouse_settings_root(&bytes)?
            };
            mouse_gestures_objects_inner(&raw, true)?;
        }
        effective_mouse_gesture_settings(&settings)
    }

    pub fn save_mouse_gesture_settings_checked(
        path: impl AsRef<Path>,
        baseline: &MouseGestureSettings,
        desired: &MouseGestureSettings,
    ) -> Result<ScopedSettingsAcknowledgement, ScopedSettingsError> {
        Self::save_scoped_preferences_inner(path.as_ref(), &mouse_gesture_changes(baseline, desired), None, true)
    }

    pub(crate) fn merge_mouse_gesture_settings(
        current: &MouseGestureSettings,
        baseline: &MouseGestureSettings,
        desired: &MouseGestureSettings,
    ) -> Result<MouseGestureSettings, ScopedSettingsError> {
        let mut merged = current.clone();
        for change in mouse_gesture_changes(baseline, desired) {
            if !change.field.valid(&change.desired) {
                return Err(ScopedSettingsError::Invalid(change.field));
            }
            let actual = change.field.mouse_value(current);
            if actual != change.baseline && actual != change.desired {
                return Err(ScopedSettingsError::Conflict(change.field));
            }
            change.field.copy_mouse_value(desired, &mut merged);
        }
        Ok(merged)
    }

    pub fn read_mouse_gesture_preferences(path: impl AsRef<Path>) -> Result<(bool, bool), String> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = read_exact_bytes(path).map_err(|error| error.to_string())?;
        let settings = parse_effective_settings(path, &bytes).map_err(|error| error.to_string())?;
        if !bytes.iter().all(u8::is_ascii_whitespace) {
            let raw: RawSettingsObject = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            mouse_gestures_objects(&raw).map_err(|error| error.to_string())?;
        }
        let ScopedSettingValue::Bool(enabled) = ScopedSetting::MouseGesturesEnabled.value(&settings) else { unreachable!() };
        let ScopedSettingValue::Bool(practice) = ScopedSetting::MouseGesturesPracticeMode.value(&settings) else { unreachable!() };
        Ok((enabled, practice))
    }

    /// Validate durable gesture leaves under the Settings transaction through
    /// the caller's live application step, without rewriting the file.
    pub fn with_checked_mouse_gesture_preferences<T>(
        path: impl AsRef<Path>, enabled: Option<bool>, practice: Option<bool>,
        apply: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = read_exact_bytes(path).map_err(|error| error.to_string())?;
        let settings = parse_effective_settings(path, &bytes).map_err(|error| error.to_string())?;
        if !bytes.iter().all(u8::is_ascii_whitespace) {
            let raw: RawSettingsObject = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            mouse_gestures_objects(&raw).map_err(|error| error.to_string())?;
        }
        if enabled.is_some_and(|value| ScopedSetting::MouseGesturesEnabled.value(&settings) != ScopedSettingValue::Bool(value))
            || practice.is_some_and(|value| ScopedSetting::MouseGesturesPracticeMode.value(&settings) != ScopedSettingValue::Bool(value)) {
            return Err("Mouse Gestures settings changed; reload before applying.".into());
        }
        apply()
    }

    pub fn save_scoped_preferences_checked(
        path: impl AsRef<Path>,
        changes: &[ScopedSettingChange],
    ) -> Result<ScopedSettingsAcknowledgement, ScopedSettingsError> {
        Self::save_scoped_preferences_inner(path.as_ref(), changes, None, false)
    }
    pub(crate) fn save_scoped_preferences_cancellable(
        path: &Path,
        changes: &[ScopedSettingChange],
        token: &SettingsBooleanSaveToken,
    ) -> Result<ScopedSettingsAcknowledgement, ScopedSettingsError> {
        if !token.mark_waiting_for_settings() {
            return Err(ScopedSettingsError::Cancelled);
        }
        Self::save_scoped_preferences_inner(path, changes, Some(token), false)
    }
    fn save_scoped_preferences_inner(
        path: &Path,
        changes: &[ScopedSettingChange],
        token: Option<&SettingsBooleanSaveToken>,
        dedicated_mouse: bool,
    ) -> Result<ScopedSettingsAcknowledgement, ScopedSettingsError> {
        Self::save_main_preferences_inner(path, changes, None, None, token, dedicated_mouse)
            .map(|ack| ack.scoped)
    }

    pub(crate) fn save_main_preferences_cancellable(
        path: &Path,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        token: &SettingsBooleanSaveToken,
    ) -> Result<MainPreferencesAcknowledgement, ScopedSettingsError> {
        if !token.mark_waiting_for_settings() {
            return Err(ScopedSettingsError::Cancelled);
        }
        Self::save_main_preferences_inner(path, changes, omni, screenshot, Some(token), false)
    }

    fn save_main_preferences_inner(
        path: &Path,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        token: Option<&SettingsBooleanSaveToken>,
        dedicated_mouse: bool,
    ) -> Result<MainPreferencesAcknowledgement, ScopedSettingsError> {
        let _transaction = transaction_guard();
        if token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            return Err(ScopedSettingsError::Cancelled);
        }
        let original = super::launcher_hotkey::source(path)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        let scope = if dedicated_mouse { PreferenceScope::Mouse } else { PreferenceScope::Ordinary };
        let candidate = Self::main_preferences_candidate(
            path, original.as_deref(), changes, omni, screenshot, scope,
        )?;
        candidate.install(path, original, changes, token)
    }

    /// Compose the complete settings document in memory. A listener may need
    /// to prepare a new route before the caller is allowed to install a byte.
    pub(super) fn main_preferences_candidate(
        path: &Path,
        original: Option<&[u8]>,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        scope: PreferenceScope,
    ) -> Result<MainCandidate, ScopedSettingsError> {
        let dedicated_mouse = scope == PreferenceScope::Mouse;
        let mut seen = HashSet::new();
        for change in changes {
            if !seen.insert(change.field)
                || !change.field.valid(&change.desired)
                || std::mem::discriminant(&change.baseline)
                    != std::mem::discriminant(&change.desired)
            {
                return Err(ScopedSettingsError::Invalid(change.field));
            }
        }
        let placement = PLACEMENT_FIELDS;
        let grouped = placement.iter().any(|field| seen.contains(field));
        let timer_field = [ScopedSetting::DisableTimerUpdates, ScopedSetting::TimerRefresh]
            .into_iter().find(|field| seen.contains(field));
        let launcher_field = [ScopedSetting::AlwaysOnTop, ScopedSetting::LauncherIcon,
            ScopedSetting::LauncherTitle, ScopedSetting::QueryScale, ScopedSetting::ListScale,
            ScopedSetting::OffscreenPosition]
            .into_iter().find(|field| seen.contains(field));
        let dashboard_field = [ScopedSetting::DashboardEnabled, ScopedSetting::DashboardShowWhenEmpty,
            ScopedSetting::DashboardConfigPath, ScopedSetting::DashboardDefaultLocation,
            ScopedSetting::ReduceDashboardWorkWhenUnfocused, ScopedSetting::ShowDashboardDiagnostics]
            .into_iter().find(|field| seen.contains(field));
        let clipboard_group = seen.iter().any(|field| field.clipboard_key().is_some());
        let color_picker_group = seen.contains(&ScopedSetting::ColorPickerColor);
        let shell_group = seen.contains(&ScopedSetting::ShellOpenInWezTerm);
        let calculator_group = seen.contains(&ScopedSetting::CalculatorSaveOnEnter);
        let browser_group = seen.contains(&ScopedSetting::BrowserTabsRecalculate);
        let specialized_field = [ScopedSetting::MkMacroEnabled, ScopedSetting::HistoryLimit, ScopedSetting::VirtualDesktopTimeout, ScopedSetting::VirtualDesktopRules,
            ScopedSetting::NetworkRefresh, ScopedSetting::NetworkUnit,
            ScopedSetting::StopwatchPrecision, ScopedSetting::StopwatchRefreshRate].into_iter().find(|field| seen.contains(field))
            .or_else(|| changes.iter().map(|change| change.field).find(|field| field.diff_key().is_some()));
        let file_search_group = seen.contains(&ScopedSetting::FileSearchConfiguration);
        let note_preview_field = [ScopedSetting::NoteRichMarkdownEnabled, ScopedSetting::NoteSplitViewEnabled,
            ScopedSetting::NoteTaskListsEnabled, ScopedSetting::NoteInteractiveCheckboxesEnabled,
            ScopedSetting::NoteCollapsibleSectionsEnabled, ScopedSetting::NoteCollapsedSectionsPersist,
            ScopedSetting::NoteCalloutsEnabled, ScopedSetting::NoteBacklinksEnabled,
            ScopedSetting::NoteAliasesEnabled, ScopedSetting::NoteTemplatesEnabled,
            ScopedSetting::NoteDefaultViewMode,
            ScopedSetting::NoteOutlineSidebarEnabled, ScopedSetting::NoteOutlineSidebarDefaultOpen, ScopedSetting::NoteMaxOutlineDepth]
            .into_iter().find(|field| seen.contains(field));
        let note_external = seen.contains(&ScopedSetting::NoteExternalOpen);
        let note_field = [ScopedSetting::NoteSaveOnClose, ScopedSetting::NoteConfirmDiscard,
            ScopedSetting::NoteAlwaysOverwrite, ScopedSetting::NoteImagesAsLinks,
            ScopedSetting::NoteMoreLimit, ScopedSetting::NotePanelSize]
            .into_iter().find(|field| seen.contains(field)).or(note_preview_field)
            .or(note_external.then_some(ScopedSetting::NoteExternalOpen))
            .or(seen.contains(&ScopedSetting::NoteShowDetails).then_some(ScopedSetting::NoteShowDetails));
        let paste_field = [ScopedSetting::PasteSequencesKeepDialogVisible, ScopedSetting::PasteSequencesEscapeCancelEnabled]
            .into_iter().find(|field| seen.contains(field));
        let radial_field = [ScopedSetting::RadialTooltipScope, ScopedSetting::RadialTooltipDelay, ScopedSetting::RadialExpectedLayoutDiagnostics,
            ScopedSetting::RadialEnabled, ScopedSetting::RadialSharedTapHold, ScopedSetting::RadialHoldThreshold,
            ScopedSetting::RadialDefaultMenu, ScopedSetting::RadialDefaultInteraction, ScopedSetting::RadialSubmenuPresentation,
            ScopedSetting::RadialSafetyPolicy, ScopedSetting::RadialGlobalItemInputs, ScopedSetting::RadialDefaultItemInputScope]
            .into_iter().find(|field| seen.contains(field));
        let has_snapshots = omni.is_some() || screenshot.is_some();
        let strict_group = scope == PreferenceScope::Route || has_snapshots || specialized_field.is_some() || radial_field.is_some() || dedicated_mouse || clipboard_group || color_picker_group || calculator_group || shell_group || browser_group || file_search_group || launcher_field.is_some() || dashboard_field.is_some() || note_field.is_some() || paste_field.is_some()
            || seen.contains(&ScopedSetting::PreserveCommand)
            || seen.contains(&ScopedSetting::CalculationPadRememberSource)
            || timer_field.is_some() || seen.contains(&ScopedSetting::RequireConfirmDestructive)
            || seen.contains(&ScopedSetting::DebugLogging);
        let strict_conflict_field = if dedicated_mouse {
            changes.first().map_or(ScopedSetting::MouseGesturesEnabled, |change| change.field)
        } else if let Some(field) = specialized_field {
            field
        } else if let Some(field) = radial_field {
            field
        } else if clipboard_group {
            changes.iter().find(|change| change.field.clipboard_key().is_some()).unwrap().field
        } else if color_picker_group {
            ScopedSetting::ColorPickerColor
        } else if shell_group {
            ScopedSetting::ShellOpenInWezTerm
        } else if calculator_group {
            ScopedSetting::CalculatorSaveOnEnter
        } else if browser_group {
            ScopedSetting::BrowserTabsRecalculate
        } else if file_search_group {
            ScopedSetting::FileSearchConfiguration
        } else if let Some(field) = launcher_field {
            field
        } else if let Some(field) = dashboard_field {
            field
        } else if let Some(field) = note_field {
            field
        } else if let Some(field) = paste_field {
            field
        } else if seen.contains(&ScopedSetting::PreserveCommand) {
            ScopedSetting::PreserveCommand
        } else if seen.contains(&ScopedSetting::CalculationPadRememberSource) {
            ScopedSetting::CalculationPadRememberSource
        } else if let Some(field) = timer_field {
            field
        } else if seen.contains(&ScopedSetting::DebugLogging) {
            ScopedSetting::DebugLogging
        } else {
            ScopedSetting::RequireConfirmDestructive
        };
        let mouse_group = dedicated_mouse || seen.iter().any(|field| field.mouse_key().is_some());
        let typed_mouse_group = dedicated_mouse || seen.iter().any(|field| field.mouse_key().is_some()
            && !matches!(field, ScopedSetting::MouseGesturesEnabled | ScopedSetting::MouseGesturesPracticeMode));
        if grouped && !placement.iter().all(|field| seen.contains(field)) {
            return Err(ScopedSettingsError::Invalid(ScopedSetting::FollowMouse));
        }
        // Both specialized editors validate their raw baselines against the
        // original source. Only their disjoint edits flow into the sparse patch.
        let mut staged = None;
        let screenshot = if let Some((baseline, desired)) = screenshot {
            let (next, candidate) = Self::screenshot_candidate(
                path, original, baseline, desired,
            ).map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            if next.values != normalized_screenshot(baseline, desired) {
                return Err(ScopedSettingsError::Store(
                    "Screenshot Settings changed since the editor was opened. Reload and retry.".into(),
                ));
            }
            staged = candidate;
            Some(next)
        } else {
            None
        };
        let omni = if let Some((baseline, desired)) = omni {
            let (next, candidate) = Self::omni_candidate(
                path, original, baseline, desired, staged.as_deref(),
            ).map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            staged = candidate.or(staged);
            Some(next)
        } else {
            None
        };
        let snapshot_changed = staged.is_some();
        let bytes = staged.unwrap_or_else(|| original.unwrap_or_default().to_vec());
        let settings = parse_effective_settings(path, &bytes)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        for field in [ScopedSetting::QueryScale, ScopedSetting::ListScale] {
            if seen.contains(&field) && !field.valid(&field.value(&settings)) {
                return Err(ScopedSettingsError::Invalid(field));
            }
        }
        let positional = if strict_group && is_positional_settings(&bytes) {
            Some(serde_json::from_slice::<Vec<Box<serde_json::value::RawValue>>>(&bytes)
                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
        } else { None };
        let fields = if positional.is_some() {
            Some(super::omni_preferences::ordered_fields(&settings).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
        } else { None };
        let positional_root = positional.as_ref().zip(fields.as_ref())
            .map(|(values, fields)| positional_settings_object(values, fields));
        if (launcher_field.is_some() || dashboard_field.is_some() || paste_field.is_some() || note_field.is_some() || seen.contains(&ScopedSetting::PreserveCommand)
            || seen.contains(&ScopedSetting::CalculationPadRememberSource)
            || timer_field.is_some() || seen.contains(&ScopedSetting::RequireConfirmDestructive)
            || seen.contains(&ScopedSetting::DebugLogging))
            && !bytes.iter().all(u8::is_ascii_whitespace)
        {
            let root = if let Some(root) = &positional_root { root.clone() } else {
                super::omni_preferences::unique_object(std::str::from_utf8(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?
            };
            if note_external { note_external_objects(&root)?; }
            if dashboard_field.is_some() && let Some(dashboard) = root.get("dashboard") {
                super::omni_preferences::unique_object(dashboard.get())
                    .map_err(|error| ScopedSettingsError::Store(format!("Invalid Dashboard settings: {error}")))?;
            }
            if note_preview_field.is_some() && let Some(note) = root.get("note") {
                super::omni_preferences::unique_object(note.get())
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            }
        }
        if radial_field.is_some() && !bytes.iter().all(u8::is_ascii_whitespace) {
            let root = if let Some(root) = &positional_root { root.clone() } else {
                super::omni_preferences::unique_object(std::str::from_utf8(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?
            };
            if let Some(radial) = root.get("radial") {
                super::omni_preferences::unique_object(radial.get())
                    .map_err(|error| ScopedSettingsError::Store(format!("Invalid Radial settings: {error}")))?;
            }
        }
        if clipboard_group {
            let root = if let Some(root) = &positional_root { root.clone() }
                else if bytes.iter().all(u8::is_ascii_whitespace) { RawSettingsObject::new() }
                else { super::omni_preferences::unique_object(std::str::from_utf8(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))? };
            clipboard_objects(&root)?;
        }
        if color_picker_group && !bytes.iter().all(u8::is_ascii_whitespace) {
            let root = if let Some(root) = &positional_root { root.clone() }
                else { super::omni_preferences::unique_object(std::str::from_utf8(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))? };
            color_picker_objects(&root)?;
        }
        if (calculator_group || shell_group || file_search_group || specialized_field.is_some()) && !bytes.iter().all(u8::is_ascii_whitespace) {
            let root = if let Some(root) = &positional_root { root.clone() }
                else { super::omni_preferences::unique_object(std::str::from_utf8(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))? };
            if specialized_field.is_some() {
                if seen.contains(&ScopedSetting::MkMacroEnabled) {
                    mkmacro_objects(&root)?;
                }
                if seen.contains(&ScopedSetting::HistoryLimit) {
                    history_objects(&root)?;
                }
                if seen.iter().any(|field| field.diff_key().is_some()) {
                    diff_objects(&root)?;
                }
                let plugins = root.get("plugin_settings").map(|v| super::omni_preferences::unique_object(v.get()))
                    .transpose().map_err(|e| ScopedSettingsError::Store(e.to_string()))?.unwrap_or_default();
                for (key, fields) in [("virtual_desktop", [ScopedSetting::VirtualDesktopTimeout, ScopedSetting::VirtualDesktopRules]),
                    ("network", [ScopedSetting::NetworkRefresh, ScopedSetting::NetworkUnit]),
                    ("stopwatch", [ScopedSetting::StopwatchPrecision, ScopedSetting::StopwatchRefreshRate])] {
                    if fields.iter().any(|field| seen.contains(field)) {
                        if let Some(raw) = plugins.get(key) {
                            super::omni_preferences::unique_object(raw.get()).map_err(|e| ScopedSettingsError::Store(format!("Invalid {key} settings: {e}")))?;
                            if key == "virtual_desktop" {
                                serde_json::from_str::<crate::plugins::virtual_desktop::VirtualDesktopPluginSettings>(raw.get())
                                    .map_err(|e| ScopedSettingsError::Store(format!("Invalid Virtual Desktop settings: {e}")))?;
                            } else if key == "stopwatch" {
                                serde_json::from_str::<crate::plugins::stopwatch::StopwatchPluginSettings>(raw.get())
                                    .map_err(|e| ScopedSettingsError::Store(format!("Invalid Stopwatch settings: {e}")))?;
                                for field in fields {
                                    if !field.valid(&field.value(&settings)) {
                                        return Err(ScopedSettingsError::Invalid(field));
                                    }
                                }
                            } else {
                                let network = super::omni_preferences::unique_object(raw.get())
                                    .map_err(|e| ScopedSettingsError::Store(e.to_string()))?;
                                if let Some(rate) = network.get("refresh_rate") {
                                    serde_json::from_str::<f32>(rate.get())
                                        .map_err(|e| ScopedSettingsError::Store(format!("Invalid Network refresh rate: {e}")))?;
                                }
                                if let Some(unit) = network.get("unit") {
                                    serde_json::from_str::<crate::settings::NetUnit>(unit.get())
                                        .map_err(|e| ScopedSettingsError::Store(format!("Invalid Network unit: {e}")))?;
                                }
                            }
                        }
                    }
                }
            }
            if calculator_group { calculator_objects(&root)?; }
            if shell_group { shell_objects(&root)?; }
            if file_search_group { file_search_objects(&root)?; }
        }
        if mouse_group && !bytes.iter().all(u8::is_ascii_whitespace) {
            let root: RawSettingsObject = if let Some(root) = &positional_root { root.clone() }
            else if dedicated_mouse {
                unique_mouse_settings_root(&bytes)?
            } else {
                serde_json::from_slice(&bytes).map_err(|error| ScopedSettingsError::Store(error.to_string()))?
            };
            mouse_gestures_objects_inner(&root, dedicated_mouse)?;
        }
        if typed_mouse_group {
            effective_mouse_gesture_settings(&settings)?;
        }
        let mut pending = Vec::new();
        let mut escape_already_matched = false;
        for change in changes.iter().filter(|change| change.desired != change.baseline || (grouped && placement.contains(&change.field)) || change.field.clipboard_key().is_some()) {
            let actual = change.field.value(&settings);
            // A stale macro toggle must not authorize a live change to the Search provider.
            if actual == change.desired && change.desired != change.baseline
                && change.field.clipboard_key().is_none() && change.field != ScopedSetting::MkMacroEnabled {
                escape_already_matched |= change.field == ScopedSetting::PasteSequencesEscapeCancelEnabled;
                continue;
            }
            if actual != change.baseline {
                return Err(ScopedSettingsError::Conflict(change.field));
            }
            if change.desired != change.baseline { pending.push(change); }
        }
        // Escape is adopted live only after this request writes the leaf. A
        // different edit must not lend its persisted receipt to a stale toggle.
        if escape_already_matched && (scope == PreferenceScope::Route || snapshot_changed || !pending.is_empty()) {
            return Err(ScopedSettingsError::Conflict(ScopedSetting::PasteSequencesEscapeCancelEnabled));
        }
        let values = changes
            .iter()
            .filter(|change| change.desired != change.baseline || (grouped && placement.contains(&change.field)) || change.field.clipboard_key().is_some())
            .map(|change| (change.field, change.desired.clone()))
            .collect();
        if pending.is_empty() && !snapshot_changed {
            return Ok(MainCandidate {
                bytes,
                install: PreferenceInstall::Unchanged,
                ack: MainPreferencesAcknowledgement {
                    scoped: ScopedSettingsAcknowledgement { values, persisted: false },
                    omni,
                    screenshot,
                },
            });
        }
        let raw_source = if bytes.iter().all(u8::is_ascii_whitespace) {
            serde_json::to_vec(&settings)
                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?
        } else {
            bytes.clone()
        };
        let mut root: RawSettingsObject = if let Some(root) = positional_root { root } else if strict_group && bytes.iter().all(u8::is_ascii_whitespace) { RawSettingsObject::new() } else { match serde_json::from_slice(&raw_source) {
            Ok(root) => root,
            Err(_) => raw_object(
                raw_value(&settings)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?
                    .as_ref(),
            )
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?,
        }};
        for change in pending {
            if matches!(change.field, ScopedSetting::VirtualDesktopTimeout | ScopedSetting::VirtualDesktopRules
                | ScopedSetting::NetworkRefresh | ScopedSetting::NetworkUnit
                | ScopedSetting::StopwatchPrecision | ScopedSetting::StopwatchRefreshRate) {
                let plugin = if matches!(change.field, ScopedSetting::VirtualDesktopTimeout | ScopedSetting::VirtualDesktopRules) {
                    "virtual_desktop"
                } else if matches!(change.field, ScopedSetting::StopwatchPrecision | ScopedSetting::StopwatchRefreshRate) {
                    "stopwatch"
                } else { "network" };
                let mut plugins = root.get("plugin_settings").map(|v| super::omni_preferences::unique_object(v.get()))
                    .transpose().map_err(|e| ScopedSettingsError::Store(e.to_string()))?.unwrap_or_default();
                let mut config = plugins.get(plugin).map(|v| super::omni_preferences::unique_object(v.get()))
                    .transpose().map_err(|e| ScopedSettingsError::Store(e.to_string()))?.unwrap_or_default();
                if plugin == "network" {
                    config.entry("refresh_rate".into()).or_insert(ScopedSetting::NetworkRefresh.value(&settings).raw()?);
                    config.entry("unit".into()).or_insert(ScopedSetting::NetworkUnit.value(&settings).raw()?);
                } else if plugin == "stopwatch" && !plugins.contains_key(plugin) {
                    config.insert("precision".into(), ScopedSetting::StopwatchPrecision.value(&settings).raw()?);
                    config.insert("refresh_rate".into(), ScopedSetting::StopwatchRefreshRate.value(&settings).raw()?);
                }
                let key = match change.field {
                    ScopedSetting::VirtualDesktopTimeout => "launch_timeout_ms",
                    ScopedSetting::VirtualDesktopRules => "auto_switch_rules",
                    ScopedSetting::StopwatchPrecision => "precision",
                    ScopedSetting::NetworkRefresh | ScopedSetting::StopwatchRefreshRate => "refresh_rate",
                    _ => "unit",
                };
                if let ScopedSettingValue::VirtualDesktopRules(rules) = &change.desired {
                    let old: Vec<Box<serde_json::value::RawValue>> = config.get(key)
                        .map(|v| serde_json::from_str(v.get())).transpose()
                        .map_err(|e| ScopedSettingsError::Store(e.to_string()))?.unwrap_or_default();
                    let ScopedSettingValue::VirtualDesktopRules(baseline) = &change.baseline else {
                        return Err(ScopedSettingsError::Invalid(change.field));
                    };
                    if baseline.len() != old.len() {
                        return Err(ScopedSettingsError::Conflict(change.field));
                    }
                    let mut identified = baseline.clone();
                    crate::virtual_desktop::rules::normalize_rule_ids(&mut identified);
                    let old_by_id: std::collections::BTreeMap<_, _> = identified.iter()
                        .zip(old.iter()).map(|(rule, raw)| (rule.id.as_str(), raw)).collect();
                    let mut merged = Vec::new();
                    for rule in rules {
                        let mut object = old_by_id.get(rule.id.as_str())
                            .map(|raw| super::omni_preferences::unique_object(raw.get()))
                            .transpose().map_err(|e| ScopedSettingsError::Store(e.to_string()))?
                            .unwrap_or_default();
                        let previous = serde_json::from_str::<crate::virtual_desktop::rules::VirtualDesktopRule>(
                            &serde_json::to_string(&object).map_err(|e| ScopedSettingsError::Store(e.to_string()))?
                        ).ok();
                        let typed = raw_value(rule).map_err(|e| ScopedSettingsError::Store(e.to_string()))?;
                        let fields = super::omni_preferences::unique_object(typed.get()).map_err(|e| ScopedSettingsError::Store(e.to_string()))?;
                        for (name, value) in fields {
                            let unchanged = previous.as_ref().is_some_and(|old| match name.as_str() {
                                "id" => old.id == rule.id,
                                "enabled" => old.enabled == rule.enabled,
                                "executable" => old.executable == rule.executable,
                                "process_path" => old.process_path == rule.process_path,
                                "title" => old.title == rule.title,
                                "class_name" => old.class_name == rule.class_name,
                                "target" => old.target == rule.target,
                                _ => false,
                            });
                            let has_alias = match name.as_str() {
                                "executable" => object.contains_key("process") || object.contains_key("application"),
                                "process_path" => object.contains_key("path"),
                                "title" => object.contains_key("window_title"),
                                "class_name" => object.contains_key("window_class"),
                                _ => false,
                            };
                            if unchanged && !object.is_empty() && !has_alias { continue; }
                            match name.as_str() {
                                "executable" => { object.remove("process"); object.remove("application"); }
                                "process_path" => { object.remove("path"); }
                                "title" => { object.remove("window_title"); }
                                "class_name" => { object.remove("window_class"); }
                                "target" => {
                                    if let (Some(old), Some(target)) = (object.get("target"), &rule.target) {
                                        if let Ok(mut binding) = super::omni_preferences::unique_object(old.get()) {
                                            binding.insert("id".into(), raw_value(&target.id).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                                            if let Some(name) = &target.cached_name {
                                                binding.insert("cached_name".into(), raw_value(name).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                                            } else { binding.remove("cached_name"); }
                                            object.insert("target".into(), raw_value(&binding).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                                            continue;
                                        }
                                    }
                                }
                                _ => {}
                            }
                            object.insert(name, value);
                        }
                        merged.push(raw_value(&object).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                    }
                    config.insert(key.into(), raw_value(&merged).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                } else {
                    config.insert(key.into(), change.desired.raw()?);
                }
                plugins.insert(plugin.into(), raw_value(&config).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|e| ScopedSettingsError::Store(e.to_string()))?);
                continue;
            }
            if let Some(key) = change.field.clipboard_key() {
                let (mut plugins, mut clipboard) = clipboard_objects(&root)?;
                clipboard.insert(key.into(), change.desired.raw()?);
                plugins.insert("clipboard_modify".into(), raw_value(&clipboard).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::ColorPickerColor {
                let (mut plugins, mut color_picker) = color_picker_objects(&root)?;
                color_picker.insert("color".into(), change.desired.raw()?);
                plugins.insert("color_picker".into(), raw_value(&color_picker).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::NoteExternalOpen {
                let (mut plugins, mut note, _) = note_external_objects(&root)?;
                note.insert("external_open".into(), change.desired.raw()?);
                plugins.insert("note".into(), raw_value(&note).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::FileSearchConfiguration {
                let (mut plugins, mut config) = file_search_objects(&root)?;
                let fields = |value: &ScopedSettingValue| {
                    serde_json::from_str::<RawSettingsObject>(value.raw()?.get())
                        .map_err(|error| ScopedSettingsError::Store(error.to_string()))
                };
                let baseline = fields(&change.baseline)?;
                for (key, value) in fields(&change.desired)? {
                    if key == "ui_preferences" || baseline.get(&key).is_some_and(|old| old.get() == value.get()) { continue; }
                    if key == "global_search_roots" { config.remove("global_content_search_roots"); }
                    config.insert(key, value);
                }
                plugins.insert("file_search".into(), raw_value(&config).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::MkMacroEnabled {
                let (mut plugins, mut config) = mkmacro_objects(&root)?;
                config.insert("enabled".into(), change.desired.raw()?);
                plugins.insert("mkmacro".into(), raw_value(&config).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::HistoryLimit {
                let (mut plugins, mut history) = history_objects(&root)?;
                history.insert("max_entries".into(), change.desired.raw()?);
                plugins.insert("history".into(), raw_value(&history).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("history_limit".into(), change.desired.raw()?);
                continue;
            }
            if change.field == ScopedSetting::ShellOpenInWezTerm {
                let (mut plugins, mut shell) = shell_objects(&root)?;
                shell.insert("open_in_wezterm".into(), change.desired.raw()?);
                plugins.insert("shell".into(), raw_value(&shell).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if let Some(key) = change.field.diff_key() {
                let (mut plugins, mut diff) = diff_objects(&root)?;
                if matches!(change.field, ScopedSetting::DiffFolderSort | ScopedSetting::DiffFolderColumnWidths) {
                    // Keep unknown future table settings and untouched legacy spellings.
                    let object = |value: &ScopedSettingValue| -> Result<RawSettingsObject, ScopedSettingsError> {
                        super::omni_preferences::unique_object(value.raw()?.get())
                            .map_err(|error| ScopedSettingsError::Store(error.to_string()))
                    };
                    let baseline = object(&change.baseline)?;
                    let desired = object(&change.desired)?;
                    let mut nested = diff.get(key).map(|raw| super::omni_preferences::unique_object(raw.get()))
                        .transpose().map_err(|error| ScopedSettingsError::Store(error.to_string()))?.unwrap_or_default();
                    for (name, value) in desired {
                        if baseline.get(&name).is_none_or(|old| old.get() != value.get()) {
                            nested.insert(name, value);
                        }
                    }
                    diff.insert(key.into(), raw_value(&nested).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                } else {
                    diff.insert(key.into(), change.desired.raw()?);
                }
                plugins.insert("diff".into(), raw_value(&diff).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::CalculatorSaveOnEnter {
                let (mut plugins, mut calculator) = calculator_objects(&root)?;
                calculator.insert("save_on_enter".into(), change.desired.raw()?);
                plugins.insert("calculator".into(), raw_value(&calculator).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if change.field == ScopedSetting::BrowserTabsRecalculate {
                let (mut plugins, mut browser) = browser_tabs_objects(&root)?;
                browser.insert("recalc_each_query".into(), change.desired.raw()?);
                plugins.insert("browser_tabs".into(), raw_value(&browser).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".into(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            if let Some(member) = change.field.mouse_key() {
                let (mut plugins, mut mouse) = mouse_gestures_objects(&root)?;
                mouse.insert(member.to_owned(), change.desired.raw()?);
                plugins.insert("mouse_gestures".to_owned(), raw_value(&mouse).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                root.insert("plugin_settings".to_owned(), raw_value(&plugins).map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                continue;
            }
            let (key, member) = change.field.keys();
            if let Some(member) = member {
                let mut nested: RawSettingsObject = match root.get(key) {
                    Some(value) if matches!(key, "paste_sequence" | "note" | "radial" | "dashboard") => super::omni_preferences::unique_object(value.get())
                        .map_err(|error| ScopedSettingsError::Store(error.to_string()))?,
                    Some(value) => match serde_json::from_str(value.get()) {
                        Ok(object) => object,
                        Err(_) => raw_object(
                            raw_value(&settings.query_results_layout)
                                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?
                                .as_ref(),
                        )
                        .map_err(|error| ScopedSettingsError::Store(error.to_string()))?,
                    },
                    None if key == "radial" => {
                        // An absent radial object uses the Rust default, while an
                        // existing object without this field uses the legacy Cascade default.
                        let mut nested = RawSettingsObject::new();
                        if settings.radial.default_submenu_presentation != crate::radial::model::SubmenuPresentation::Cascade {
                            nested.insert("default_submenu_presentation".into(), raw_value(&settings.radial.default_submenu_presentation)
                                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?);
                        }
                        nested
                    }
                    None => RawSettingsObject::new(),
                };
                nested.insert(member.to_owned(), change.desired.raw()?);
                let raw = serde_json::to_string(&nested)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
                root.insert(
                    key.to_owned(),
                    serde_json::value::RawValue::from_string(raw)
                        .map_err(|error| ScopedSettingsError::Store(error.to_string()))?,
                );
            } else {
                root.insert(key.to_owned(), change.desired.raw()?);
            }
        }
        let candidate = if let (Some(mut values), Some(fields)) = (positional, fields) {
            for (index, (name, _)) in fields.iter().enumerate() {
                if let Some(value) = root.get(name) {
                    while values.len() <= index { values.push(fields[values.len()].1.clone()); }
                    values[index] = value.clone();
                }
            }
            serde_json::to_vec(&values)
        } else { serde_json::to_vec(&root) }
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        let candidate_settings = parse_effective_settings(path, &candidate)
            .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        // A combined receipt can be projected only if the final candidate still
        // owns the exact canonical values and mirror bytes from both stages.
        if let Some(expected) = &omni {
            let actual = super::omni_preferences::snapshot_from_bytes(path, Some(&candidate))
                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            if &actual != expected {
                return Err(ScopedSettingsError::Store("Omni Search Settings verification failed.".into()));
            }
        }
        if let Some(expected) = &screenshot {
            let actual = screenshot_snapshot_from_bytes(path, Some(&candidate))
                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            if &actual != expected {
                return Err(ScopedSettingsError::Store("Screenshot Settings verification failed.".into()));
            }
        }
        if radial_field.is_some() && changes.iter().any(|change| change.baseline != change.desired
            && (change.field == ScopedSetting::RadialDefaultMenu
                || (change.field == ScopedSetting::RadialEnabled && candidate_settings.radial.enabled)))
        {
            if let Some(menu) = &candidate_settings.radial.default_menu_id {
                use crate::radial::store::{CandidateState, RadialStore, StoreError};
                let root = crate::platform::app_data::AppDataRoot::from_settings_path(path)
                    .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
                let store = RadialStore::new(&root).map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
                let document = match store.reload() {
                    Ok(document) => document,
                    Err(StoreError::Candidate(CandidateState::Missing | CandidateState::Empty)) => store.snapshot()
                        .map_err(|error| ScopedSettingsError::Store(error.to_string()))?,
                    Err(error) => return Err(ScopedSettingsError::Store(format!("Could not verify radial menus: {error}"))),
                };
                if !document.menus.iter().any(|entry| &entry.id == menu) {
                    return Err(ScopedSettingsError::Invalid(ScopedSetting::RadialDefaultMenu));
                }
            }
        }
        if radial_field.is_some() && candidate_settings.radial.enabled
            && !(crate::radial::settings::MIN_TOOLTIP_DELAY_MS..=crate::radial::settings::MAX_TOOLTIP_DELAY_MS)
                .contains(&candidate_settings.radial.tooltip_delay_ms)
        {
            return Err(ScopedSettingsError::Invalid(ScopedSetting::RadialTooltipDelay));
        }
        if radial_field.is_some() && candidate_settings.radial.enabled {
            use crate::radial::{model::TriggerScope, settings::{MIN_HOLD_THRESHOLD_MS, MAX_HOLD_THRESHOLD_MS}};
            if !(MIN_HOLD_THRESHOLD_MS..=MAX_HOLD_THRESHOLD_MS).contains(&candidate_settings.radial.hold_threshold_ms) {
                return Err(ScopedSettingsError::Invalid(ScopedSetting::RadialHoldThreshold));
            }
            if !candidate_settings.radial.global_item_inputs && candidate_settings.radial.default_item_input_scope == TriggerScope::Global {
                return Err(ScopedSettingsError::Invalid(ScopedSetting::RadialDefaultItemInputScope));
            }
        }
        if changes
            .iter()
            .filter(|change| change.desired != change.baseline || (grouped && placement.contains(&change.field)) || change.field.clipboard_key().is_some())
            .any(|change| change.field.value(&candidate_settings) != change.desired)
        {
            return Err(ScopedSettingsError::Store(
                "Settings patch did not produce the requested values".into(),
            ));
        }
        let install = if strict_group {
            PreferenceInstall::Strict { conflict: (!has_snapshots).then_some(strict_conflict_field) }
        } else if grouped || mouse_group {
            PreferenceInstall::Conditional
        } else {
            PreferenceInstall::Pretty(root)
        };
        Ok(MainCandidate {
            bytes: candidate, install,
            ack: MainPreferencesAcknowledgement {
                scoped: ScopedSettingsAcknowledgement { values, persisted: true },
                omni,
                screenshot,
            },
        })
    }
}

impl MainCandidate {
    fn install(
        self,
        path: &Path,
        original: Option<Vec<u8>>,
        changes: &[ScopedSettingChange],
        token: Option<&SettingsBooleanSaveToken>,
    ) -> Result<MainPreferencesAcknowledgement, ScopedSettingsError> {
        let Self { bytes: candidate, ack, install } = self;
        if token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            return Err(ScopedSettingsError::Cancelled);
        }
        if let PreferenceInstall::Strict { conflict } = install {
            use std::io::Write;
            let claimed = std::cell::Cell::new(false);
            let failure = std::cell::RefCell::new(None);
            let current = || {
                if !claimed.get() && token.is_some_and(|token| !token.begin_irrevocable_commit()) {
                    *failure.borrow_mut() = Some(ScopedSettingsError::Cancelled);
                    return false;
                }
                claimed.set(true);
                let now = match std::fs::read(path) { Ok(value) => Some(value), Err(error) if error.kind() == std::io::ErrorKind::NotFound => None, Err(error) => { *failure.borrow_mut() = Some(ScopedSettingsError::Store(error.to_string())); return false; } };
                if now != original {
                    *failure.borrow_mut() = Some(conflict.map_or_else(
                        || ScopedSettingsError::Store("Settings changed while saving. Reload and retry.".into()),
                        ScopedSettingsError::Conflict,
                    ));
                    return false;
                }
                true
            };
            let result = if original.is_some() {
                crate::common::atomic_file::save_atomic_if(path, &candidate, current).map_err(|error| error.to_string())
            } else {
                let parent = path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
                (|| -> std::io::Result<()> {
                    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                    staged.write_all(&candidate)?;
                    staged.flush()?;
                    staged.as_file().sync_all()?;
                    if !current() { return Err(std::io::Error::other("Settings save superseded")); }
                    staged.persist_noclobber(path).map_err(|error| error.error)?;
                    Ok(())
                })().map_err(|error| error.to_string())
            };
            if let Some(error) = failure.into_inner() { return Err(error); }
            result.map_err(ScopedSettingsError::Store)?;
            match std::fs::read(path) {
                Ok(readback) if readback == candidate => {},
                Ok(_) => return Err(ScopedSettingsError::CommittedUnverified("Settings changed after installation".into())),
                Err(error) => return Err(ScopedSettingsError::CommittedUnverified(error.to_string())),
            }
        } else if matches!(install, PreferenceInstall::Conditional) {
            let bytes = original.unwrap_or_default();
            let placement = PLACEMENT_FIELDS;
            let failure = std::cell::RefCell::new(None);
            let committed = std::cell::Cell::new(false);
            let result = crate::common::atomic_file::save_atomic_if(path, &candidate, || {
                let error = match read_exact_bytes(path) {
                    Ok(current) if current == bytes => if !committed.get() && token.is_some_and(|token| !token.begin_irrevocable_commit()) { Some(ScopedSettingsError::Cancelled) } else { committed.set(true); None },
                    Ok(current) => match parse_effective_settings(path, &current) {
                        Ok(settings) => changes.iter().find(|change| (placement.contains(&change.field) || change.field.mouse_key().is_some() || change.field.clipboard_key().is_some()) && change.field.value(&settings) != change.baseline).map(|change| ScopedSettingsError::Conflict(change.field)).or_else(|| Some(ScopedSettingsError::Store("Settings changed while saving; retry the save".into()))),
                        Err(error) => Some(ScopedSettingsError::Store(error.to_string())),
                    },
                    Err(error) => Some(ScopedSettingsError::Store(error.to_string())),
                };
                if let Some(error) = error { *failure.borrow_mut() = Some(error); false } else { true }
            });
            if let Some(error) = failure.into_inner() { return Err(error); }
            result.map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        } else if let PreferenceInstall::Pretty(root) = install {
            if token.is_some_and(|token| !token.begin_irrevocable_commit()) { return Err(ScopedSettingsError::Cancelled); }
            save_json_atomic(path, &root).map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
        } else {
            let now = super::launcher_hotkey::source(path)
                .map_err(|error| ScopedSettingsError::Store(error.to_string()))?;
            if now != original {
                return Err(ScopedSettingsError::Store("Settings changed while reading; reload and retry".into()));
            }
        }
        Ok(ack)
    }
}
#[cfg(test)]
mod tests {
    use super::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value, *,
    };

    fn footer_omni_edit(path: &Path) -> (OmniPreferencesSnapshot, OmniSearchSettings) {
        let baseline = Settings::omni_preferences_snapshot(path).unwrap();
        let mut desired = baseline.values.clone();
        desired.include_notes = !desired.include_notes;
        (baseline, desired)
    }

    fn footer_screenshot_edit(path: &Path) -> (ScreenshotPreferencesSnapshot, ScreenshotPluginSettings) {
        let baseline = Settings::screenshot_preferences_snapshot(path).unwrap();
        let mut desired = baseline.values.clone();
        desired.screenshot_dir = "fixture-output".into();
        (baseline, desired)
    }

    #[test]
    fn settings_footer_mixed_snapshots_preserve_raw_siblings_and_return_cold_baselines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let source = r#"{"query_autocomplete":false,"screenshot_dir":"before","plugin_settings":{"omni_search":{"include_notes":true,"future":123456789012345678901},"screenshot":{"screenshot_dir":"before","opaque":987654321098765432109},"other":{"v":2}}}"#;
        std::fs::write(&path, source).unwrap();
        let omni = footer_omni_edit(&path);
        let mut screenshot = footer_screenshot_edit(&path);
        screenshot.1.screenshot_dir = "   ".into();
        let edits = [
            change(Field::QueryAutocomplete, Value::Bool(false), Value::Bool(true)),
            change(Field::MkMacroEnabled, Value::Bool(true), Value::Bool(false)),
        ];
        let ack = Settings::save_main_preferences_cancellable(
            &path, &edits, Some(&omni), Some(&screenshot), &SettingsBooleanSaveToken::new(1),
        ).unwrap();
        assert!(ack.scoped.persisted);
        assert_eq!(ack.scoped.values, vec![
            (Field::QueryAutocomplete, Value::Bool(true)),
            (Field::MkMacroEnabled, Value::Bool(false)),
        ]);
        let cold = Settings::read_current(&path).unwrap();
        assert!(cold.query_autocomplete);
        assert!(!cold.mkmacro_enabled_preference().unwrap());
        assert_eq!(cold.screenshot_dir, None);
        let next_omni = Settings::omni_preferences_snapshot(&path).unwrap();
        let next_screenshot = Settings::screenshot_preferences_snapshot(&path).unwrap();
        assert_eq!(next_omni.values, omni.1);
        assert_eq!(next_screenshot.values.screenshot_dir, "");
        assert_eq!(ack.omni.as_ref(), Some(&next_omni));
        assert_eq!(ack.screenshot.as_ref(), Some(&next_screenshot));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("123456789012345678901"));
        assert!(raw.contains("987654321098765432109"));
        assert_eq!(cold.plugin_settings["other"]["v"], 2);
        assert_eq!(cold.plugin_settings["screenshot"]["screenshot_dir"], "");
        let unchanged = Settings::save_main_preferences_cancellable(
            &path, &[], Some(&(next_omni.clone(), next_omni.values)),
            Some(&(next_screenshot.clone(), next_screenshot.values)), &SettingsBooleanSaveToken::new(2),
        ).unwrap();
        assert!(!unchanged.scoped.persisted);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    }

    #[test]
    fn settings_footer_snapshot_conflicts_and_ambiguous_sources_never_commit_partial_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let source = r#"{"query_autocomplete":false,"screenshot_auto_save":true,"plugin_settings":{"omni_search":{"include_notes":true},"screenshot":{"screenshot_dir":"old"}}}"#;
        std::fs::write(&path, source).unwrap();
        let omni = footer_omni_edit(&path);
        let screenshot = footer_screenshot_edit(&path);
        let edits = [change(Field::QueryAutocomplete, Value::Bool(false), Value::Bool(true))];
        for stale in [
            source.replace(r#""include_notes":true"#, r#""include_notes":true,"include_apps":true"#),
            source.replace(r#""include_notes":true"#, r#""include_notes":false,"include_notes":true"#),
            source.replace(r#""screenshot_dir":"old""#, r#""screenshot_dir":"external""#),
            source.replace(r#"{"screenshot_dir":"old"}"#, "null"),
            source.replace(r#""screenshot_auto_save":true"#, r#""screenshot_auto_save":false"#),
            source.replace(r#""plugin_settings":"#, r#""plugin_settings":{},"plugin_settings":"#),
            source.replace(r#""query_autocomplete":false"#, r#""query_autocomplete":false,"query_autocomplete":false"#),
        ] {
            assert_ne!(stale, source);
            std::fs::write(&path, &stale).unwrap();
            assert!(Settings::save_main_preferences_cancellable(
                &path, &edits, Some(&omni), Some(&screenshot), &SettingsBooleanSaveToken::new(3),
            ).is_err(), "accepted {stale}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), stale);
        }
    }

    #[test]
    fn settings_footer_snapshot_only_writes_create_missing_store_and_honor_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        for use_omni in [false, true] {
            let path = dir.path().join(if use_omni { "omni.json" } else { "screenshot.json" });
            let omni = use_omni.then(|| footer_omni_edit(&path));
            let screenshot = (!use_omni).then(|| footer_screenshot_edit(&path));
            let save = |token: &SettingsBooleanSaveToken| Settings::save_main_preferences_cancellable(
                &path, &[], omni.as_ref(), screenshot.as_ref(), token,
            );
            let token = SettingsBooleanSaveToken::new(4);
            assert!(token.request_cancel());
            assert_eq!(save(&token), Err(ScopedSettingsError::Cancelled));
            assert!(!path.exists());
            let token = SettingsBooleanSaveToken::new(5);
            let ack = save(&token).unwrap();
            assert!(!token.request_cancel());
            assert!(ack.scoped.persisted && ack.scoped.values.is_empty());
            assert_eq!(ack.omni, use_omni.then(|| Settings::omni_preferences_snapshot(&path).unwrap()));
            assert_eq!(ack.screenshot, (!use_omni).then(|| Settings::screenshot_preferences_snapshot(&path).unwrap()));
        }
    }

    #[test]
    fn settings_footer_screenshot_first_write_preserves_profile_defaults_only_for_blank_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for source in ["", "  \n\t", "{}"] {
            std::fs::write(&path, source).unwrap();
            let baseline = Settings::screenshot_preferences_snapshot(&path).unwrap();
            let mut desired = baseline.values.clone();
            desired.screenshot_use_editor = !desired.screenshot_use_editor;
            let saved = Settings::save_screenshot_preferences_checked(&path, &baseline, &desired).unwrap();
            assert!(saved.persisted);
            assert_eq!(saved.snapshot.values, desired);
            assert_eq!(saved.snapshot, Settings::screenshot_preferences_snapshot(&path).unwrap());
            let raw: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            for key in ["screenshot_dir", "screenshot_save_file"] {
                assert_eq!(raw.contains_key(key), source != "{}");
            }
        }
    }

    #[test]
    fn settings_footer_already_matched_escape_cannot_borrow_another_edits_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let source = r#"{"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null,"escape_cancel_enabled":false},"query_autocomplete":false}"#;
        std::fs::write(&path, source).unwrap();
        let field = Field::PasteSequencesEscapeCancelEnabled;
        let escape = change(field, Value::Bool(true), Value::Bool(false));
        let search = change(Field::QueryAutocomplete, Value::Bool(false), Value::Bool(true));
        let omni = footer_omni_edit(&path);
        let screenshot = footer_screenshot_edit(&path);
        for (changes, omni, screenshot) in [
            (vec![escape.clone(), search.clone()], None, None),
            (vec![search, escape.clone()], None, None),
            (vec![escape.clone()], Some(&omni), None),
            (vec![escape.clone()], None, Some(&screenshot)),
        ] {
            assert_eq!(
                Settings::save_main_preferences_cancellable(
                    &path, &changes, omni, screenshot, &SettingsBooleanSaveToken::new(7),
                ),
                Err(ScopedSettingsError::Conflict(field)),
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
        let ack = Settings::save_main_preferences_cancellable(
            &path, &[escape], None, None, &SettingsBooleanSaveToken::new(8),
        ).unwrap();
        assert!(!ack.scoped.persisted);
        assert_eq!(ack.scoped.values, [(field, Value::Bool(false))]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn settings_footer_mixed_positional_snapshot_retains_legacy_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.query_autocomplete = false;
        settings.plugin_settings.insert("untouched".into(), serde_json::json!({"other": 33}));
        std::fs::write(&path, super::super::legacy_positional_settings(&settings)).unwrap();
        let omni = footer_omni_edit(&path);
        let screenshot = footer_screenshot_edit(&path);
        let ack = Settings::save_main_preferences_cancellable(
            &path, &[change(Field::QueryAutocomplete, Value::Bool(false), Value::Bool(true))],
            Some(&omni), Some(&screenshot), &SettingsBooleanSaveToken::new(6),
        ).unwrap();
        assert!(ack.scoped.persisted);
        assert!(is_positional_settings(&std::fs::read(&path).unwrap()));
        let cold = Settings::read_current(&path).unwrap();
        assert!(cold.query_autocomplete);
        assert_eq!(cold.plugin_settings["untouched"]["other"], 33);
        assert_eq!(ack.omni.unwrap(), Settings::omni_preferences_snapshot(&path).unwrap());
        assert_eq!(ack.screenshot.unwrap(), Settings::screenshot_preferences_snapshot(&path).unwrap());
    }

    #[test]
    fn dashboard_preferences_path_and_diagnostics_preserve_siblings_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{"dashboard":{"enabled":false,"config_path":"old.json","default_location":"Paris","future":{"wide":123456789012345678901}},"show_dashboard_diagnostics":false,"opaque":7}"#;
        std::fs::write(&path, original).unwrap();
        let changes = [
            Change {
                field: Field::DashboardConfigPath,
                baseline: Value::OptionalText(Some("old.json".into())),
                desired: Value::OptionalText(Some("  new.json  ".into())),
            },
            Change {
                field: Field::ShowDashboardDiagnostics,
                baseline: Value::Bool(false),
                desired: Value::Bool(true),
            },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, changes.iter().map(|change| (change.field, change.desired.clone())).collect::<Vec<_>>());
        let settings = Settings::read_current(&path).unwrap();
        for change in &changes {
            assert_eq!(change.field.value(&settings), change.desired);
        }
        let root: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let dashboard = super::super::omni_preferences::unique_object(root["dashboard"].get()).unwrap();
        assert_eq!(dashboard["enabled"].get(), "false");
        assert_eq!(dashboard["default_location"].get(), r#""Paris""#);
        assert_eq!(dashboard["future"].get(), r#"{"wide":123456789012345678901}"#);
        assert_eq!(root["opaque"].get(), "7");
        let bytes = std::fs::read(&path).unwrap();
        let repeated = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(repeated.values, ack.values);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let clear = Change {
            field: Field::DashboardConfigPath,
            baseline: changes[0].desired.clone(),
            desired: Value::OptionalText(None),
        };
        let cleared = Settings::save_scoped_preferences_checked(&path, &[clear]).unwrap();
        assert_eq!(cleared.values, vec![(Field::DashboardConfigPath, Value::OptionalText(None))]);
        assert_eq!(Settings::read_current(&path).unwrap().dashboard.config_path, None);
    }

    #[test]
    fn dashboard_preferences_path_and_diagnostics_refuse_conflicts_and_invalid_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let changes = [
            Change { field: Field::DashboardConfigPath, baseline: Value::OptionalText(Some("old.json".into())), desired: Value::OptionalText(Some("new.json".into())) },
            Change { field: Field::ShowDashboardDiagnostics, baseline: Value::Bool(false), desired: Value::Bool(true) },
        ];
        for original in [
            r#"{"dashboard":{"config_path":3},"show_dashboard_diagnostics":false}"#,
            r#"{"dashboard":{"config_path":"old.json","config_path":"other.json"}}"#,
            r#"{"dashboard":{"config_path":"old.json"},"show_dashboard_diagnostics":"false"}"#,
            r#"{"dashboard":{"config_path":"old.json"},"show_dashboard_diagnostics":false,"show_dashboard_diagnostics":true}"#,
        ] {
            std::fs::write(&path, original).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &changes).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let original = r#"{"dashboard":{"config_path":"other.json"},"show_dashboard_diagnostics":false}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changes),
            Err(ScopedSettingsError::Conflict(Field::DashboardConfigPath)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        for (field, baseline) in [
            (Field::DashboardConfigPath, Value::OptionalText(Some("other.json".into()))),
            (Field::ShowDashboardDiagnostics, Value::Bool(false)),
        ] {
            let invalid = Change { field, baseline, desired: Value::Count(1) };
            assert_eq!(Settings::save_scoped_preferences_checked(&path, &[invalid]),
                Err(ScopedSettingsError::Invalid(field)));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn dashboard_preferences_path_and_diagnostics_preserve_legacy_slots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        let original = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &original).unwrap();
        let before: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&original).unwrap();
        let fields = super::super::omni_preferences::ordered_fields(&defaults).unwrap();
        let dashboard = fields.iter().position(|(name, _)| name == "dashboard").unwrap();
        let diagnostics = fields.iter().position(|(name, _)| name == "show_dashboard_diagnostics").unwrap();
        let changes = [
            Change { field: Field::DashboardConfigPath, baseline: Field::DashboardConfigPath.value(&defaults), desired: Value::OptionalText(Some("custom.json".into())) },
            Change { field: Field::ShowDashboardDiagnostics, baseline: Field::ShowDashboardDiagnostics.value(&defaults), desired: Value::Bool(true) },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        let after: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let last = dashboard.max(diagnostics);
        assert_eq!(after.len(), last + 1);
        assert!(before.len() <= dashboard.min(diagnostics));
        for (index, prior) in before.iter().enumerate() {
            assert_eq!(after[index].get(), prior.get());
        }
        for index in before.len()..=last {
            if index != dashboard && index != diagnostics {
                assert_eq!(after[index].get(), fields[index].1.get());
            }
        }
        let settings = Settings::read_current(&path).unwrap();
        for change in &changes {
            assert_eq!(change.field.value(&settings), change.desired);
        }
    }

    #[test]
    fn dashboard_preferences_default_location_roundtrips_and_clears_without_changing_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{"dashboard":{"enabled":false,"config_path":"custom.json","default_location":"Paris","future":{"wide":123456789012345678901}},"opaque":7}"#;
        std::fs::write(&path, original).unwrap();
        let location = Field::DashboardDefaultLocation;
        let change = Change {
            field: location,
            baseline: Value::OptionalText(Some("Paris".into())),
            desired: Value::OptionalText(Some("  New York  ".into())),
        };
        let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(location, change.desired.clone())]);
        assert_eq!(location.value(&Settings::read_current(&path).unwrap()), change.desired);
        let bytes = std::fs::read(&path).unwrap();
        let root: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
        let dashboard = super::super::omni_preferences::unique_object(root["dashboard"].get()).unwrap();
        assert_eq!(dashboard["enabled"].get(), "false");
        assert_eq!(dashboard["config_path"].get(), r#""custom.json""#);
        assert_eq!(dashboard["future"].get(), r#"{"wide":123456789012345678901}"#);
        assert_eq!(root["opaque"].get(), "7");
        let repeated = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(repeated.values, ack.values);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        let clear = Change { field: location, baseline: change.desired, desired: Value::OptionalText(None) };
        let ack = Settings::save_scoped_preferences_checked(&path, &[clear]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(location, Value::OptionalText(None))]);
        assert_eq!(location.value(&Settings::read_current(&path).unwrap()), Value::OptionalText(None));
        let root: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let dashboard = super::super::omni_preferences::unique_object(root["dashboard"].get()).unwrap();
        assert_eq!(dashboard["default_location"].get(), "null");
        assert_eq!(dashboard["config_path"].get(), r#""custom.json""#);
    }

    #[test]
    fn dashboard_preferences_default_location_rejects_conflicts_and_invalid_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let change = Change {
            field: Field::DashboardDefaultLocation,
            baseline: Value::OptionalText(Some("Paris".into())),
            desired: Value::OptionalText(Some("London".into())),
        };
        for original in [
            r#"{"dashboard":{"default_location":3}}"#,
            r#"{"dashboard":{"default_location":"Paris","default_location":"Rome"}}"#,
            r#"{"dashboard":{"default_location":"Paris","future":1,"future":2}}"#,
        ] {
            std::fs::write(&path, original).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let original = r#"{"dashboard":{"default_location":"Rome","enabled":true}}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[change]),
            Err(ScopedSettingsError::Conflict(Field::DashboardDefaultLocation))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let invalid = Change { field: Field::DashboardDefaultLocation, baseline: Value::OptionalText(Some("Rome".into())), desired: Value::Bool(true) };
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[invalid]),
            Err(ScopedSettingsError::Invalid(Field::DashboardDefaultLocation))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn dashboard_preferences_default_location_preserves_legacy_positional_slots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        let original = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &original).unwrap();
        let before: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&original).unwrap();
        let fields = super::super::omni_preferences::ordered_fields(&defaults).unwrap();
        let dashboard = fields.iter().position(|(name, _)| name == "dashboard").unwrap();
        let field = Field::DashboardDefaultLocation;
        let change = Change {
            field,
            baseline: field.value(&defaults),
            desired: Value::OptionalText(Some("Reykjavík".into())),
        };
        let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(field, change.desired.clone())]);
        let after: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(after.len(), dashboard + 1);
        for (index, prior) in before.iter().enumerate() {
            assert_eq!(prior.get(), after[index].get());
        }
        for index in before.len()..dashboard {
            assert_eq!(after[index].get(), fields[index].1.get());
        }
        assert_eq!(field.value(&Settings::read_current(&path).unwrap()), change.desired);
    }

    #[test]
    fn dashboard_preferences_patch_only_requested_leaves_and_preserve_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{"dashboard":{"enabled":true,"show_when_query_empty":true,"config_path":"custom.json","default_location":"top-right","future":{"wide":123456789012345678901}},"reduce_dashboard_work_when_unfocused":true,"opaque":7}"#;
        std::fs::write(&path, original).unwrap();
        let fields = [
            Field::DashboardEnabled,
            Field::DashboardShowWhenEmpty,
            Field::ReduceDashboardWorkWhenUnfocused,
        ];
        let settings = Settings::read_current(&path).unwrap();
        let changes: Vec<_> = fields.into_iter().map(|field| Change {
            field,
            baseline: field.value(&settings),
            desired: Value::Bool(false),
        }).collect();
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, fields.map(|field| (field, Value::Bool(false))));
        let bytes = std::fs::read(&path).unwrap();
        let raw: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
        let dashboard = super::super::omni_preferences::unique_object(raw["dashboard"].get()).unwrap();
        assert_eq!(dashboard["config_path"].get(), r#""custom.json""#);
        assert_eq!(dashboard["default_location"].get(), r#""top-right""#);
        assert_eq!(dashboard["future"].get(), r#"{"wide":123456789012345678901}"#);
        assert_eq!(raw["opaque"].get(), "7");
        let repeated = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(repeated.values, ack.values);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn dashboard_preferences_reject_invalid_or_conflicting_batches_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let change = Change { field: Field::DashboardEnabled, baseline: Value::Bool(true), desired: Value::Bool(false) };
        for original in [
            r#"{"dashboard":{"enabled":"bad"}}"#,
            r#"{"dashboard":{"enabled":true,"enabled":false}}"#,
            r#"{"dashboard":{"enabled":true,"future":1,"future":2}}"#,
            r#"{"dashboard":null}"#,
        ] {
            std::fs::write(&path, original).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let original = r#"{"dashboard":{"enabled":true},"toast_duration":2.0}"#;
        std::fs::write(&path, original).unwrap();
        let conflict = Change { field: Field::ToastDuration, baseline: Value::Float(1.0), desired: Value::Float(3.0) };
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change, conflict]),
            Err(ScopedSettingsError::Conflict(Field::ToastDuration)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn dashboard_preferences_preserve_legacy_positional_slots_and_create_missing_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        let original = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &original).unwrap();
        let before: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&original).unwrap();
        let fields = super::super::omni_preferences::ordered_fields(&defaults).unwrap();
        let dashboard = fields.iter().position(|(name, _)| name == "dashboard").unwrap();
        let reduce = fields.iter().position(|(name, _)| name == "reduce_dashboard_work_when_unfocused").unwrap();
        let changes = [Field::DashboardEnabled, Field::ReduceDashboardWorkWhenUnfocused].map(|field| {
            let baseline = field.value(&defaults);
            let Value::Bool(value) = baseline else { unreachable!() };
            Change { field, baseline, desired: Value::Bool(!value) }
        });
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        let after: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        // The legacy fixture ends at pinned_panels, before the Dashboard slots.
        assert!(before.len() <= reduce && reduce < dashboard);
        assert_eq!(after.len(), dashboard + 1);
        for (index, prior) in before.iter().enumerate() {
            assert_eq!(prior.get(), after[index].get());
        }
        for index in before.len()..dashboard {
            if index != reduce {
                assert_eq!(after[index].get(), fields[index].1.get());
            }
        }
        let saved = parse_effective_settings(&path, &std::fs::read(&path).unwrap()).unwrap();
        for change in &changes {
            assert_eq!(change.field.value(&saved), change.desired);
        }
        std::fs::remove_file(&path).unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        let raw: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw.len(), 2);
    }

    #[::core::prelude::v1::test]
    fn radial_tooltip_patch_preserves_siblings_and_detects_conflicts() {
        use crate::radial::model::TooltipScope;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"radial":{"tooltip_scope":"all_cells","tooltip_delay_ms":300,"future":123456789012345678901},"other":7}"#).unwrap();
        let change = Change {
            field: Field::RadialTooltipScope,
            baseline: Value::TooltipScope(TooltipScope::AllCells),
            desired: Value::TooltipScope(TooltipScope::TruncatedOnly),
        };
        // A concurrent edit to a sibling must survive the scoped save.
        std::fs::write(&path, br#"{"radial":{"tooltip_scope":"all_cells","tooltip_delay_ms":725,"future":123456789012345678901},"other":7}"#).unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).unwrap();
        assert_eq!(ack.values, vec![(change.field, change.desired.clone())]);
        let bytes = std::fs::read_to_string(&path).unwrap();
        assert!(bytes.contains("123456789012345678901"));
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.radial.tooltip_scope, TooltipScope::TruncatedOnly);
        assert_eq!(saved.radial.tooltip_delay_ms, 725);
        std::fs::write(&path, br#"{"radial":{"tooltip_scope":"off"}}"#).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change]),
            Err(ScopedSettingsError::Conflict(Field::RadialTooltipScope)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[::core::prelude::v1::test]
    fn radial_tooltip_delay_bounds_and_diagnostics_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"radial":{"tooltip_delay_ms":300}}"#).unwrap();
        let delay = |value| Change { field: Field::RadialTooltipDelay,
            baseline: Value::Milliseconds(300), desired: Value::Milliseconds(value) };
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[delay(5001)]),
            Err(ScopedSettingsError::Invalid(Field::RadialTooltipDelay)));
        let diagnostics = Change { field: Field::RadialExpectedLayoutDiagnostics,
            baseline: Value::Bool(false), desired: Value::Bool(true) };
        Settings::save_scoped_preferences_checked(&path, &[delay(0), diagnostics]).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.radial.tooltip_delay_ms, 0);
        assert!(saved.radial.show_expected_layout_diagnostics);
        assert!(Field::RadialTooltipDelay.valid(&Value::Milliseconds(5000)));
    }

    #[::core::prelude::v1::test]
    fn radial_disabled_preserves_legacy_delay_while_editing_other_fields() {
        use crate::radial::model::TooltipScope;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let source = r#"{"radial":{"enabled":false,"tooltip_delay_ms":7000,"tooltip_scope":"all_cells","future":{"x":1}}}"#;
        std::fs::write(&path, source).unwrap();
        let changes = [
            Change { field: Field::RadialTooltipScope, baseline: Value::TooltipScope(TooltipScope::AllCells),
                desired: Value::TooltipScope(TooltipScope::Off) },
            Change { field: Field::RadialExpectedLayoutDiagnostics, baseline: Value::Bool(false), desired: Value::Bool(true) },
        ];
        Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.radial.tooltip_delay_ms, 7000);
        assert_eq!(saved.radial.tooltip_scope, TooltipScope::Off);
        assert!(saved.radial.show_expected_layout_diagnostics);
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["radial"]["future"], serde_json::json!({"x": 1}));

        let enabled = source.replace("false", "true");
        std::fs::write(&path, &enabled).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changes),
            Err(ScopedSettingsError::Invalid(Field::RadialTooltipDelay)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), enabled);
    }

    #[test]
    fn file_search_configuration_checked_patch_preserves_live_ui_and_opaque_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"file_search":{"global_content_search_roots":["old"]}}}"#).unwrap();
        let field = Field::FileSearchConfiguration;
        let baseline = field.value(&Settings::read_current(&path).unwrap());
        let Value::FileSearch(FileSearchConfiguration(mut config)) = baseline.clone() else { panic!() };
        config.global_search_roots = vec!["new".into()];
        config.max_search_results = 17;
        let change = Change { field, baseline, desired: Value::FileSearch(FileSearchConfiguration(config)) };
        std::fs::write(&path, br#"{"plugin_settings":{"file_search":{"global_content_search_roots":["old"],"ui_preferences":{"whole_word":true,"future":3},"future":7},"other":4}}"#).unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).unwrap();
        assert_eq!(ack.values, vec![(field, change.desired.clone())]);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.plugin_settings["file_search"], serde_json::json!({
            "global_search_roots":["new"],"max_search_results":17,"future":7,
            "ui_preferences":{"whole_word":true,"future":3}
        }));
        assert_eq!(saved.plugin_settings["other"], 4);
        for invalid in [r#"{"max_search_results":18}"#, r#"{"max_search_results":"bad"}"#, r#"{"case_sensitive":true,"case_sensitive":false}"#] {
            let source = format!(r#"{{"plugin_settings":{{"file_search":{invalid}}}}}"#);
            std::fs::write(&path, &source).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }

    #[test]
    fn file_search_configuration_preserves_spelling_for_dirty_conflict_and_readback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let field = Field::FileSearchConfiguration;
        for key in ["ripgrep_executable_path", "everything_executable_path", "global_search_roots"] {
            let source = |spelling: &str| {
                let value = if key == "global_search_roots" { serde_json::json!([spelling]) } else { serde_json::json!(spelling) };
                serde_json::json!({"plugin_settings":{"file_search":{(key):value}}}).to_string()
            };
            let read = || field.value(&Settings::read_current(&path).unwrap());
            std::fs::write(&path, source("dir/item")).unwrap();
            let baseline = read();
            std::fs::write(&path, source("dir//item")).unwrap();
            let desired = read();
            assert_ne!(baseline, desired);
            let change = Change { field, baseline, desired: desired.clone() };
            let concurrent = source("dir/./item");
            std::fs::write(&path, &concurrent).unwrap();
            assert_eq!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&change)),
                Err(ScopedSettingsError::Conflict(field)));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), concurrent);
            std::fs::write(&path, source("dir/item")).unwrap();
            let ack = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
            assert!(ack.persisted);
            assert_eq!(ack.values, vec![(field, desired.clone())]);
            assert_eq!(read(), desired);
            let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(raw, serde_json::from_str::<serde_json::Value>(&source("dir//item")).unwrap());
        }
    }

    #[test]
    fn launcher_scales_preserve_implicit_siblings_and_acknowledge_only_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for (source, field, desired, expected) in [
            (r#"{"query_scale":null}"#, Field::ListScale, 5.0, serde_json::json!({"query_scale":null,"list_scale":5.0})),
            (r#"{"query_scale":null}"#, Field::QueryScale, 0.5, serde_json::json!({"query_scale":0.5})),
        ] {
            std::fs::write(&path, source).unwrap();
            let unedited = change(field, Value::Float(1.0), Value::Float(1.0));
            let ack = Settings::save_scoped_preferences_checked(&path, &[unedited]).unwrap();
            assert!(!ack.persisted && ack.values.is_empty());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
            let edit = change(field, Value::Float(1.0), Value::Float(desired));
            let ack = Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
            assert_eq!(ack.values, vec![(field, Value::Float(desired))]);
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap(), expected);
        }
    }

    #[test]
    fn launcher_scales_reject_invalid_and_conflicting_changes_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for field in [Field::QueryScale, Field::ListScale] {
            for value in [0.49, 5.01, f32::NAN, f32::INFINITY] {
                assert!(!field.valid(&Value::Float(value)));
            }
        }
        let edits = [
            change(Field::QueryScale, Value::Float(1.0), Value::Float(2.0)),
            change(Field::ListScale, Value::Float(1.0), Value::Float(3.0)),
        ];
        for source in [r#"{"query_scale":0}"#, r#"{"list_scale":6}"#,
            r#"{"query_scale":"1"}"#, r#"{"unknown":1,"unknown":2}"#] {
            std::fs::write(&path, source).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &edits).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
        let source = r#"{"list_scale":2.5}"#;
        std::fs::write(&path, source).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &edits),
            Err(ScopedSettingsError::Conflict(Field::ListScale)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn launcher_scales_preserve_legacy_positional_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.list_scale = None;
        std::fs::write(&path, super::super::legacy_positional_settings(&settings)).unwrap();
        let edit = change(Field::QueryScale, Value::Float(1.0), Value::Float(1.75));
        Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
        settings.query_scale = Some(1.75);
        assert_eq!(std::fs::read(&path).unwrap(), super::super::legacy_positional_settings(&settings));
    }

    #[test]
    fn always_on_top_is_independent_and_only_acknowledges_the_requested_leaf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"follow_mouse":false,"opaque":{"x":42}}"#).unwrap();
        assert!(Settings::read_current(&path).unwrap().always_on_top);
        let changes = [change(Field::AlwaysOnTop, Value::Bool(true), Value::Bool(false))];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(Field::AlwaysOnTop, Value::Bool(false))]);
        let raw = std::fs::read(&path).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&raw).unwrap(),
            serde_json::json!({"always_on_top":false,"follow_mouse":false,"opaque":{"x":42}}));
        let repeated = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(repeated.values, ack.values);
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn always_on_top_rejects_invalid_sources_and_does_not_partially_commit_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let top = change(Field::AlwaysOnTop, Value::Bool(true), Value::Bool(false));
        for original in [r#"{"always_on_top":"true"}"#, r#"{"always_on_top":true,"always_on_top":false}"#,
            r#"{"opaque":1,"opaque":2}"#] {
            std::fs::write(&path, original).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&top)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let original = br#"{"always_on_top":true,"toast_duration":2.0}"#;
        std::fs::write(&path, original).unwrap();
        let changes = [top, change(Field::ToastDuration, Value::Float(1.0), Value::Float(3.0))];
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changes),
            Err(ScopedSettingsError::Conflict(Field::ToastDuration)));
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn always_on_top_preserves_other_legacy_positional_slots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.always_on_top = false;
        let original = super::super::legacy_positional_settings(&settings);
        std::fs::write(&path, &original).unwrap();
        let changes = [change(Field::AlwaysOnTop, Value::Bool(false), Value::Bool(true))];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert_eq!(ack.values, vec![(Field::AlwaysOnTop, Value::Bool(true))]);
        assert!(Settings::read_current(&path).unwrap().always_on_top);
        let before: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&original).unwrap();
        let after: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        let changed: Vec<_> = before.iter().zip(&after).filter(|(a, b)| a.get() != b.get())
            .map(|(a, b)| (a.get(), b.get())).collect();
        assert_eq!(changed, [("false", "true")]);
    }

    #[test]
    fn launcher_branding_persists_only_changed_keys_and_rejects_invalid_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"show_launcher_icon":true,"show_launcher_title":false,"opaque":{"wide":123456789012345678901}}"#;
        std::fs::write(&path, original).unwrap();
        let icon = change(Field::LauncherIcon, Value::Bool(true), Value::Bool(false));
        let token = SettingsBooleanSaveToken::new(555);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, std::slice::from_ref(&icon), &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let ack = Settings::save_scoped_preferences_checked(&path, &[icon.clone()]).unwrap();
        assert_eq!(ack.values, vec![(Field::LauncherIcon, Value::Bool(false))]);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains(r#""opaque":{"wide":123456789012345678901}"#));
        let saved = Settings::read_current(&path).unwrap();
        assert!(!saved.show_launcher_icon && !saved.show_launcher_title);
        let title = change(Field::LauncherTitle, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, &[title.clone()]).unwrap();
        assert_eq!(ack.values, vec![(Field::LauncherTitle, Value::Bool(true))]);
        let saved = Settings::read_current(&path).unwrap();
        assert!(!saved.show_launcher_icon && saved.show_launcher_title);
        let duplicate = br#"{"show_launcher_icon":true,"show_launcher_icon":false}"#;
        std::fs::write(&path, duplicate).unwrap();
        assert!(Settings::save_scoped_preferences_checked(&path, &[icon]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), duplicate);
    }

    #[test]
    fn launcher_branding_preserves_legacy_positional_slots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        let original = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &original).unwrap();
        let changes = [
            change(Field::LauncherIcon, Value::Bool(defaults.show_launcher_icon), Value::Bool(!defaults.show_launcher_icon)),
            change(Field::LauncherTitle, Value::Bool(defaults.show_launcher_title), Value::Bool(!defaults.show_launcher_title)),
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert_eq!(ack.values.len(), 2);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.show_launcher_icon, !defaults.show_launcher_icon);
        assert_eq!(saved.show_launcher_title, !defaults.show_launcher_title);
        let raw = std::fs::read(&path).unwrap();
        assert!(is_positional_settings(&raw));
    }

    #[test]
    fn note_save_policy_writes_only_the_requested_top_level_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"note_save_on_close":true,"note_confirm_discard_unsaved_changes":true,"note_always_overwrite":false,"note":{"opaque":{"wide":123456789012345678901}},"note_images_as_links":true}"#).unwrap();
        let changes = [
            change(Field::NoteSaveOnClose, Value::Bool(true), Value::Bool(false)),
            change(Field::NoteConfirmDiscard, Value::Bool(true), Value::Bool(false)),
            change(Field::NoteAlwaysOverwrite, Value::Bool(false), Value::Bool(true)),
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, changes.iter().map(|change| (change.field, change.desired.clone())).collect::<Vec<_>>());
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains(r#""note":{"opaque":{"wide":123456789012345678901}}"#));
        let saved = Settings::read_current(&path).unwrap();
        assert!(!saved.note_save_on_close && !saved.note_confirm_discard_unsaved_changes);
        assert!(saved.note_always_overwrite && saved.note_images_as_links);
        let matched = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(!matched.persisted);
        assert_eq!(matched.values, ack.values);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        let duplicate = br#"{"note_always_overwrite":false,"opaque":1,"opaque":2}"#;
        std::fs::write(&path, duplicate).unwrap();
        assert!(Settings::save_scoped_preferences_checked(&path, &changes[2..]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), duplicate);
    }

    #[test]
    fn typed_mouse_gesture_save_is_sparse_and_rejects_stale_changed_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"plugin_settings":{"mouse_gestures":{"custom":{"wide":123456789012345678901},"practice_mode":true},"other":{"opaque":[1,2,3]}}}"#,
        )
        .unwrap();
        let baseline = Settings::read_mouse_gesture_settings(&path).unwrap();
        let desired = MouseGestureSettings {
            trail_width: 4.0,
            ..baseline.clone()
        };
        Settings::save_scoped_preferences_checked(
            &path,
            &[change(Field::MouseGesturesPracticeMode, Value::Bool(true), Value::Bool(false))],
        )
        .unwrap();
        let ack = Settings::save_mouse_gesture_settings_checked(&path, &baseline, &desired).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(Field::MouseGesturesTrailWidth, Value::Float(4.0))]);
        let bytes = std::fs::read(&path).unwrap();
        let raw = unique_mouse_settings_root(&bytes).unwrap();
        let (plugins, mouse) = mouse_gestures_objects(&raw).unwrap();
        assert_eq!(plugins["other"].get(), r#"{"opaque":[1,2,3]}"#);
        assert_eq!(mouse["custom"].get(), r#"{"wide":123456789012345678901}"#);
        assert!(!Settings::read_mouse_gesture_settings(&path).unwrap().practice_mode);
        let stale = MouseGestureSettings { trail_width: 6.0, ..baseline.clone() };
        assert_eq!(
            Settings::save_mouse_gesture_settings_checked(&path, &baseline, &stale),
            Err(ScopedSettingsError::Conflict(Field::MouseGesturesTrailWidth))
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn typed_mouse_gesture_live_merge_preserves_unchanged_leaves() {
        let baseline = MouseGestureSettings::default();
        let current = MouseGestureSettings { practice_mode: true, ..baseline.clone() };
        let desired = MouseGestureSettings { show_trail: false, ..baseline.clone() };
        let merged = Settings::merge_mouse_gesture_settings(&current, &baseline, &desired).unwrap();
        assert!(merged.practice_mode);
        assert!(!merged.show_trail);
        let invalid = MouseGestureSettings { recognition_interval_ms: 501, ..desired };
        assert_eq!(
            Settings::merge_mouse_gesture_settings(&current, &baseline, &invalid),
            Err(ScopedSettingsError::Invalid(Field::MouseGesturesRecognitionInterval))
        );
    }

    #[test]
    fn typed_mouse_gesture_settings_roundtrip_legacy_positional_slots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        let positional = super::super::legacy_positional_settings(&defaults);
        let mut before: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&positional).unwrap();
        let fields = super::super::omni_preferences::ordered_fields(&defaults).unwrap();
        let plugin_index = fields.iter().position(|(name, _)| name == "plugin_settings").unwrap();
        before[plugin_index] = serde_json::value::RawValue::from_string(
            r#"{"mouse_gestures":{"enabled":true,"custom":{"wide":123456789012345678901}},"other":{"opaque":[1,2,3]}}"#.into(),
        ).unwrap();
        std::fs::write(&path, serde_json::to_vec(&before).unwrap()).unwrap();

        let baseline = Settings::read_mouse_gesture_settings(&path).unwrap();
        let desired = MouseGestureSettings { enabled: false, ..baseline.clone() };
        let ack = Settings::save_mouse_gesture_settings_checked(&path, &baseline, &desired).unwrap();
        assert_eq!(ack.values, vec![(Field::MouseGesturesEnabled, Value::Bool(false))]);
        assert!(!Settings::read_mouse_gesture_settings(&path).unwrap().enabled);

        let after: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        for (index, (prior, saved)) in before.iter().zip(&after).enumerate() {
            if index != plugin_index {
                assert_eq!(prior.get(), saved.get());
            }
        }
        let (plugins, mouse) =
            mouse_gestures_objects(&positional_settings_object(&after, &fields)).unwrap();
        assert_eq!(plugins["other"].get(), r#"{"opaque":[1,2,3]}"#);
        assert_eq!(mouse["custom"].get(), r#"{"wide":123456789012345678901}"#);
    }

    #[test]
    fn typed_mouse_gesture_bool_save_rejects_malformed_external_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let baseline = Settings::read_mouse_gesture_settings(&path).unwrap();
        let desired = MouseGestureSettings { enabled: false, ..baseline.clone() };
        let malformed = br#"{"plugin_settings":{"mouse_gestures":{"trail_width":"wrong"}}}"#;
        std::fs::write(&path, malformed).unwrap();

        assert!(Settings::save_mouse_gesture_settings_checked(&path, &baseline, &desired).is_err());
        assert!(Settings::read_mouse_gesture_settings(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
        Settings::save_scoped_preferences_checked(
            &path,
            &[change(Field::MouseGesturesEnabled, Value::Bool(true), Value::Bool(false))],
        ).unwrap();
        assert_eq!(Settings::read_mouse_gesture_preferences(&path).unwrap(), (false, false));
    }

    #[test]
    fn mkmacro_enabled_default_sparse_save_and_stale_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(Settings::default().mkmacro_enabled_preference().unwrap());
        let source = r#"{"plugin_settings":{"mkmacro":{"future":{"wide":123456789012345678901}},"other":2},"opaque":7}"#;
        std::fs::write(&path, source).unwrap();
        assert!(Settings::read_current(&path).unwrap().mkmacro_enabled_preference().unwrap());
        let save = |enabled: bool| Settings::save_scoped_preferences_checked(&path, &[
            change(Field::MkMacroEnabled, Value::Bool(!enabled), Value::Bool(enabled)),
        ]);
        for enabled in [false, true] {
            let ack = save(enabled).unwrap();
            assert!(ack.persisted);
            assert_eq!(ack.values, [(Field::MkMacroEnabled, Value::Bool(enabled))]);
            let cold = Settings::read_current(&path).unwrap();
            assert_eq!(cold.mkmacro_enabled_preference().unwrap(), enabled);
            let stock: crate::plugins::mkmacro::MkMacroPluginSettings =
                serde_json::from_value(cold.plugin_settings["mkmacro"].clone()).unwrap();
            assert_eq!(stock.enabled, enabled);
            let bytes = std::fs::read(&path).unwrap();
            let root: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
            let (plugins, config) = mkmacro_objects(&root).unwrap();
            assert_eq!(root["opaque"].get(), "7");
            assert_eq!(plugins["other"].get(), "2");
            assert_eq!(config["future"].get(), r#"{"wide":123456789012345678901}"#);
            assert_eq!(save(enabled), Err(ScopedSettingsError::Conflict(Field::MkMacroEnabled)));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn mkmacro_enabled_rejects_malformed_and_duplicate_masks_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let edit = change(Field::MkMacroEnabled, Value::Bool(true), Value::Bool(false));
        for (raw, malformed) in [("null", true), ("[]", true), (r#"{"enabled":null}"#, true),
                    (r#"{"enabled":"true"}"#, true), (r#"{"enabled":true,"enabled":true}"#, false)] {
            let source = format!(r#"{{"plugin_settings":{{"mkmacro":{raw}}}}}"#);
            std::fs::write(&path, &source).unwrap();
            if malformed {
                assert!(Settings::read_current(&path).unwrap().mkmacro_enabled_preference().is_err());
            }
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&edit)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }

    #[test]
    fn history_limit_sparse_creation_and_stock_readback_cover_both_boundaries() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut baseline = Settings::default().history_limit_preferences().unwrap();
        assert_eq!(baseline, Value::HistoryLimit { limit: 100, plugin: None });
        for limit in [10, 500] {
            let desired = Value::HistoryLimit { limit, plugin: Some(limit) };
            let edit = change(Field::HistoryLimit, baseline, desired.clone());
            let save = || Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&edit)).unwrap();
            let ack = save();
            assert!(ack.persisted);
            assert_eq!(ack.values, [(Field::HistoryLimit, desired.clone())]);
            let cold = Settings::read_current(&path).unwrap();
            assert_eq!(cold.history_limit, limit);
            let stock: crate::plugins::history::HistoryPluginSettings =
                serde_json::from_value(cold.plugin_settings["history"].clone()).unwrap();
            assert_eq!(stock.max_entries, limit);
            baseline = cold.history_limit_preferences().unwrap();
            assert_eq!(baseline, desired);
            assert!(!save().persisted);
        }
        let root: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(root.len(), 2);
    }

    #[test]
    fn settings_footer_cross_section_conflict_preserves_every_draft_on_disk() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = r#"{"query_autocomplete":false,"clear_query_after_run":false,"history_limit":65,"plugin_settings":{"history":{"max_entries":60},"mkmacro":{"enabled":true,"future":123456789012345678901}}}"#;
        let edits = [
            change(Field::QueryAutocomplete, Value::Bool(false), Value::Bool(true)),
            change(Field::ClearQueryAfterRun, Value::Bool(false), Value::Bool(true)),
            change(Field::MkMacroEnabled, Value::Bool(true), Value::Bool(false)),
            change(
                Field::HistoryLimit,
                Value::HistoryLimit { limit: 65, plugin: Some(60) },
                Value::HistoryLimit { limit: 18, plugin: Some(18) },
            ),
        ];
        let stale = source.replace(":60}", ":61}");
        std::fs::write(&path, &stale).unwrap();
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &edits),
            Err(ScopedSettingsError::Conflict(Field::HistoryLimit))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), stale);
        std::fs::write(&path, source).unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &edits).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values.len(), edits.len());
        let cold = Settings::read_current(&path).unwrap();
        for edit in edits {
            assert_eq!(edit.field.value(&cold), edit.desired);
            assert!(ack.values.contains(&(edit.field, edit.desired)));
        }
        assert!(std::fs::read_to_string(path).unwrap().contains("123456789012345678901"));
    }

    #[test]
    fn history_limit_preserves_raw_siblings_and_refuses_either_stale_leaf() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = r#"{"history_limit":65,"plugin_settings":{"history":{"max_entries":60,"future":{"wide":123456789012345678901}},"other":{"v":2}},"opaque":9}"#;
        std::fs::write(&path, source).unwrap();
        let baseline = Settings::read_current(&path).unwrap().history_limit_preferences().unwrap();
        assert_eq!(baseline, Value::HistoryLimit { limit: 65, plugin: Some(60) });
        let edit = change(Field::HistoryLimit, baseline, Value::HistoryLimit { limit: 70, plugin: Some(70) });
        let save = || Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&edit));
        for changed in [source.replace(":65", ":70"), source.replace(":60", ":70"), source.replace("\"max_entries\":60,", "")] {
            std::fs::write(&path, &changed).unwrap();
            assert_eq!(save(), Err(ScopedSettingsError::Conflict(Field::HistoryLimit)));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
        }
        std::fs::write(&path, source.replace(":9}", ":11}")).unwrap();
        assert!(save().unwrap().persisted);
        let root: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let (plugins, history) = history_objects(&root).unwrap();
        assert_eq!(root["opaque"].get(), "11");
        assert_eq!(plugins["other"].get(), r#"{"v":2}"#);
        assert_eq!(history["future"].get(), r#"{"wide":123456789012345678901}"#);
    }

    #[test]
    fn history_limit_refuses_malformed_data_and_invalid_or_unpaired_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let save = |limit, plugin| {
            let edit = change(Field::HistoryLimit, Value::HistoryLimit { limit: 100, plugin: None },
                Value::HistoryLimit { limit, plugin });
            Settings::save_scoped_preferences_checked(&path, &[edit])
        };
        for (limit, plugin) in [(9, Some(9)), (501, Some(501)), (50, None), (50, Some(51))] {
            assert_eq!(save(limit, plugin), Err(ScopedSettingsError::Invalid(Field::HistoryLimit)));
        }
        assert!(!path.exists());
        for source in [
            r#"{"history_limit":"100"}"#,
            r#"{"plugin_settings":{"history":null}}"#,
            r#"{"plugin_settings":{"history":{"max_entries":"100"}}}"#,
            r#"{"plugin_settings":{"history":{"max_entries":100,"max_entries":100}}}"#,
            r#"{"plugin_settings":{"history":{},"history":{}}}"#,
        ] {
            std::fs::write(&path, source).unwrap();
            assert!(save(50, Some(50)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
        let mut settings = Settings::default();
        for malformed in [serde_json::json!(false), serde_json::json!({"max_entries": "100"})] {
            settings.plugin_settings.insert("history".into(), malformed);
            assert!(settings.history_limit_preferences().is_err());
        }
    }

    #[test]
    fn stopwatch_sparse_creation_round_trips_stock_settings_and_boundaries() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for (edit, precision, rate) in [
            (change(Field::StopwatchPrecision, Value::Count(2), Value::Count(0)), 0, 1.0),
            (change(Field::StopwatchPrecision, Value::Count(2), Value::Count(9)), 9, 1.0),
            (change(Field::StopwatchRefreshRate, Value::Float(1.0), Value::Float(0.0)), 2, 0.0),
            (change(Field::StopwatchRefreshRate, Value::Float(1.0), Value::Float(5.0)), 2, 5.0),
        ] {
            std::fs::write(&path, b"{}").unwrap();
            let ack = Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
            assert_eq!(ack.values.len(), 1);
            let saved = Settings::read_current(&path).unwrap();
            let config: crate::plugins::stopwatch::StopwatchPluginSettings =
                serde_json::from_value(saved.plugin_settings["stopwatch"].clone()).unwrap();
            assert_eq!((config.precision, config.refresh_rate), (precision, rate));
        }
    }

    #[test]
    fn stopwatch_disjoint_saves_preserve_unknown_fields_and_reject_stale_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"other":{"opaque":123456789012345678901},"stopwatch":{"precision":2,"refresh_rate":1.0,"future":17}}}"#).unwrap();
        let precision = change(Field::StopwatchPrecision, Value::Count(2), Value::Count(4));
        let refresh = change(Field::StopwatchRefreshRate, Value::Float(1.0), Value::Float(0.5));
        Settings::save_scoped_preferences_checked(&path, &[precision]).unwrap();
        Settings::save_scoped_preferences_checked(&path, &[refresh]).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.plugin_settings["stopwatch"]["future"], 17);
        let config = settings.stopwatch_preferences();
        assert_eq!((config.precision, config.refresh_rate), (4, 0.5));
        for stale in [
            change(Field::StopwatchPrecision, Value::Count(2), Value::Count(3)),
            change(Field::StopwatchRefreshRate, Value::Float(1.0), Value::Float(0.0)),
        ] {
            let field = stale.field;
            assert_eq!(Settings::save_scoped_preferences_checked(&path, &[stale]), Err(ScopedSettingsError::Conflict(field)));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        }
    }

    #[test]
    fn stopwatch_rejects_invalid_inputs_and_malformed_or_duplicate_sources() {
        assert!(!Field::StopwatchPrecision.valid(&Value::Count(10)));
        for rate in [-0.1, 5.1, f32::NAN, f32::INFINITY] {
            assert!(!Field::StopwatchRefreshRate.valid(&Value::Float(rate)));
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for plugin in [
            r#"{"precision":2}"#,
            r#"{"precision":2,"refresh_rate":"1"}"#,
            r#"{"precision":2,"refresh_rate":6}"#,
            r#"{"precision":2,"precision":2,"refresh_rate":1}"#,
            r#"{},"stopwatch":{"precision":2,"refresh_rate":1}"#,
        ] {
            let raw = format!(r#"{{"plugin_settings":{{"stopwatch":{plugin}}}}}"#);
            std::fs::write(&path, &raw).unwrap();
            let edit = change(Field::StopwatchPrecision, Value::Count(2), Value::Count(3));
            assert!(Settings::save_scoped_preferences_checked(&path, &[edit]).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
    }

    #[test]
    fn diff_preferences_missing_file_uses_stock_defaults_and_sparse_writes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let defaults = Settings::default();
        let edits = [
            change(Field::DiffWrapText, Value::Bool(false), Value::Bool(true)),
            change(Field::DiffSyntaxHighlighting, Value::Bool(true), Value::Bool(false)),
            change(Field::DiffIgnoreWhitespace, Value::Bool(false), Value::Bool(true)),
            change(Field::DiffCaseSensitive, Value::Bool(true), Value::Bool(false)),
            change(Field::DiffPaneSplit, Value::Float(0.5), Value::Float(0.1)),
        ];
        for edit in &edits {
            assert_eq!(edit.field.value(&defaults), edit.baseline);
        }
        Settings::save_scoped_preferences_checked(&path, &edits[..1]).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw, serde_json::json!({"plugin_settings":{"diff":{"wrap_text":true}}}));
        Settings::save_scoped_preferences_checked(&path, &edits[1..]).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        for edit in edits {
            assert_eq!(edit.field.value(&saved), edit.desired);
        }
    }

    #[test]
    fn diff_preferences_preserve_disjoint_nested_data_and_reject_stale_split() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let raw = br#"{"plugin_settings":{"other":{"keep":7},"diff":{"version":1,"future":123456789012345678901,"folder_sort":{"column":"size","extra":3},"wrap_text":true}}}"#;
        std::fs::write(&path, raw).unwrap();
        let split = change(Field::DiffPaneSplit, Value::Float(0.5), Value::Float(0.9));
        Settings::save_scoped_preferences_checked(&path, &[split]).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.plugin_settings["other"]["keep"], 7);
        let diff = &settings.plugin_settings["diff"];
        assert_eq!(diff["folder_sort"], serde_json::json!({"column":"size","extra":3}));
        assert_eq!(diff["wrap_text"], true);
        let stale = [
            change(Field::DiffWrapText, Value::Bool(true), Value::Bool(false)),
            change(Field::DiffPaneSplit, Value::Float(0.5), Value::Float(0.3)),
        ];
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &stale),
            Err(ScopedSettingsError::Conflict(Field::DiffPaneSplit)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn diff_preferences_reject_invalid_split_malformed_and_unsupported_settings() {
        for split in [0.09, 0.91, f32::NAN, f32::INFINITY] {
            assert!(!Field::DiffPaneSplit.valid(&Value::Float(split)));
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for diff in [
            "null", r#"{"version":2}"#, r#"{"pane_split":0.01}"#,
            r#"{"wrap_text":false,"wrap_text":true}"#, r#"{"case_sensitive":0}"#,
            r#"{"folder_sort":{"column":"invalid"}}"#,
        ] {
            let raw = format!(r#"{{"plugin_settings":{{"diff":{diff}}}}}"#);
            std::fs::write(&path, &raw).unwrap();
            let edit = change(Field::DiffWrapText, Value::Bool(false), Value::Bool(true));
            assert!(Settings::save_scoped_preferences_checked(&path, &[edit]).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
    }

    fn change(field: Field, baseline: Value, desired: Value) -> Change {
        Change {
            field,
            baseline,
            desired,
        }
    }
    #[test]
    fn preserve_command_sparse_roundtrip_retains_opaque_siblings_and_exact_ack() {
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"opaque":{"number":123456789012345678901},"hide_after_run":true}"#).unwrap();
        assert!(!Settings::read_current(&path).unwrap().preserve_command);
        let enable = change(Field::PreserveCommand, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, &[enable.clone()]).unwrap();
        assert!(ack.persisted); assert_eq!(ack.values, vec![(Field::PreserveCommand, Value::Bool(true))]);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901")); assert!(Settings::read_current(&path).unwrap().hide_after_run);
        let no_op = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert!(!no_op.persisted); assert_eq!(no_op.values, vec![(Field::PreserveCommand, Value::Bool(true))]);
        let disable = change(Field::PreserveCommand, Value::Bool(true), Value::Bool(false));
        let ack = Settings::save_scoped_preferences_checked(&path, &[disable]).unwrap();
        assert!(ack.persisted); assert_eq!(ack.values, vec![(Field::PreserveCommand, Value::Bool(false))]);
        assert!(!Settings::read_current(&path).unwrap().preserve_command);
    }

    #[test]
    fn timer_refresh_checkbox_preserves_legacy_interval_and_unknown_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"timer_refresh":90.00,"opaque":{"wide":123456789012345678901}}"#).unwrap();
        let toggle = change(Field::DisableTimerUpdates, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, &[toggle]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(Field::DisableTimerUpdates, Value::Bool(true))]);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#""timer_refresh":90.00"#));
        assert!(saved.contains(r#""opaque":{"wide":123456789012345678901}"#));
        let changes = [
            change(Field::DisableTimerUpdates, Value::Bool(true), Value::Bool(false)),
            change(Field::TimerRefresh, Value::Float(90.0), Value::Float(60.0)),
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert_eq!(ack.values, vec![(Field::DisableTimerUpdates, Value::Bool(false)),
            (Field::TimerRefresh, Value::Float(60.0))]);
        let settings = Settings::read_current(&path).unwrap();
        assert!(!settings.disable_timer_updates);
        assert_eq!(settings.timer_refresh, 60.0);
    }

    #[test]
    fn timer_refresh_invalid_source_or_stale_interval_rejects_the_whole_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for value in [0.09, 60.1, f32::NAN, f32::INFINITY] {
            assert!(!Field::TimerRefresh.valid(&Value::Float(value)));
        }
        let changes = [
            change(Field::DisableTimerUpdates, Value::Bool(false), Value::Bool(true)),
            change(Field::TimerRefresh, Value::Float(1.0), Value::Float(0.1)),
        ];
        for source in [r#"{"timer_refresh":"1"}"#, r#"{"disable_timer_updates":0}"#,
            r#"{"opaque":1,"opaque":2}"#] {
            std::fs::write(&path, source).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &changes).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
        let source = r#"{"timer_refresh":2.0}"#;
        std::fs::write(&path, source).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changes),
            Err(ScopedSettingsError::Conflict(Field::TimerRefresh)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn timer_refresh_sparse_and_legacy_writes_preserve_the_checkbox() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let edits = [change(Field::TimerRefresh, Value::Float(1.0), Value::Float(0.1))];
        std::fs::write(&path, b"{}").unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &edits).unwrap();
        assert_eq!(ack.values, vec![(Field::TimerRefresh, Value::Float(0.1))]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"timer_refresh":0.1}"#);
        let mut settings = Settings::default();
        settings.disable_timer_updates = true;
        std::fs::write(&path, super::super::legacy_positional_settings(&settings)).unwrap();
        Settings::save_scoped_preferences_checked(&path, &edits).unwrap();
        settings.timer_refresh = 0.1;
        assert_eq!(std::fs::read(&path).unwrap(), super::super::legacy_positional_settings(&settings));
    }

    #[test]
    fn calculation_pad_remember_source_shares_the_config_menu_leaf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let field = Field::CalculationPadRememberSource;
        let preference = SettingsBooleanPreference::CalculationPadRememberSource;
        std::fs::write(&path, br#"{"opaque":{"wide":123456789012345678901}}"#).unwrap();
        assert_eq!(field.value(&Settings::read_current(&path).unwrap()), Value::Bool(false));
        let enable = change(field, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(field, Value::Bool(true))]);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#""opaque":{"wide":123456789012345678901}"#));
        assert!(Settings::read_current(&path).unwrap().calculation_pad_remember_source);
        let stale = SettingsBooleanSaveRequest::new(preference, false, false);
        assert!(matches!(Settings::save_boolean_preference_checked(&path, stale),
            Err(SettingsBooleanSaveError::Conflict { expected: false, actual: true, .. })));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);

        let disable = SettingsBooleanSaveRequest::new(preference, true, false);
        Settings::save_boolean_preference_checked(&path, disable).unwrap();
        let menu_saved = std::fs::read(&path).unwrap();
        let same = change(field, Value::Bool(true), Value::Bool(false));
        let ack = Settings::save_scoped_preferences_checked(&path, &[same]).unwrap();
        assert!(!ack.persisted);
        assert_eq!(ack.values, vec![(field, Value::Bool(false))]);
        assert_eq!(std::fs::read(&path).unwrap(), menu_saved);
    }

    #[test]
    fn calculation_pad_remember_source_rejects_invalid_types_and_ambiguous_sources() {
        let field = Field::CalculationPadRememberSource;
        assert!(!field.valid(&Value::Float(1.0)));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let changes = [change(field, Value::Bool(false), Value::Bool(true))];
        for source in [r#"{"calculation_pad_remember_source":"false"}"#,
            r#"{"calculation_pad_remember_source":false,"calculation_pad_remember_source":true}"#,
            r#"{"opaque":1,"opaque":2}"#] {
            std::fs::write(&path, source).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &changes).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }

    #[test]
    fn require_confirm_destructive_sparse_roundtrip_preserves_siblings_and_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let raw = br#"{"opaque":{"number":123456789012345678901},"preserve_command":false}"#;
        std::fs::write(&path, raw).unwrap();

        let settings = Settings::read_current(&path).unwrap();
        assert!(settings.require_confirm_destructive);
        assert_eq!(
            Field::RequireConfirmDestructive.value(&settings),
            Value::Bool(true)
        );

        let disable = change(
            Field::RequireConfirmDestructive,
            Value::Bool(true),
            Value::Bool(false),
        );
        let ack = Settings::save_scoped_preferences_checked(&path, &[disable]).unwrap();
        assert!(ack.persisted);
        assert_eq!(
            ack.values,
            vec![(Field::RequireConfirmDestructive, Value::Bool(false))]
        );
        assert!(!Settings::read_current(&path)
            .unwrap()
            .require_confirm_destructive);

        let enable = change(
            Field::RequireConfirmDestructive,
            Value::Bool(false),
            Value::Bool(true),
        );
        let ack = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert!(ack.persisted);
        assert_eq!(
            ack.values,
            vec![(Field::RequireConfirmDestructive, Value::Bool(true))]
        );
        assert!(Settings::read_current(&path)
            .unwrap()
            .require_confirm_destructive);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        assert!(saved.contains("\"preserve_command\":false"));
    }

    #[test]
    fn require_confirm_destructive_legacy_false_is_retained_and_positional_save_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"require_confirm_destructive":false,"opaque":7}"#)
            .unwrap();
        assert!(!Settings::read_current(&path)
            .unwrap()
            .require_confirm_destructive);

        let mut legacy_settings = Settings::default();
        legacy_settings.require_confirm_destructive = false;
        let positional = super::super::legacy_positional_settings(&legacy_settings);
        std::fs::write(&path, &positional).unwrap();
        assert!(!Settings::read_current(&path)
            .unwrap()
            .require_confirm_destructive);

        let enable = change(
            Field::RequireConfirmDestructive,
            Value::Bool(false),
            Value::Bool(true),
        );
        let ack = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert!(ack.persisted);
        assert_eq!(
            ack.values,
            vec![(Field::RequireConfirmDestructive, Value::Bool(true))]
        );
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved.is_array());
        assert!(Settings::read_current(&path)
            .unwrap()
            .require_confirm_destructive);
    }

    #[test]
    fn require_confirm_destructive_rejects_duplicate_keys_conflicts_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let duplicate = br#"{"require_confirm_destructive":true,"require_confirm_destructive":false,"opaque":1}"#;
        std::fs::write(&path, duplicate).unwrap();
        let enable = change(
            Field::RequireConfirmDestructive,
            Value::Bool(false),
            Value::Bool(true),
        );
        assert!(Settings::save_scoped_preferences_checked(&path, &[enable]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), duplicate);

        let raw = br#"{"require_confirm_destructive":true,"toast_duration":2.0,"opaque":123456789012345678901}"#;
        std::fs::write(&path, raw).unwrap();
        let disable = change(
            Field::RequireConfirmDestructive,
            Value::Bool(true),
            Value::Bool(false),
        );
        let stale_sibling = change(
            Field::ToastDuration,
            Value::Float(1.0),
            Value::Float(3.0),
        );
        assert_eq!(
            Settings::save_scoped_preferences_checked(
                &path,
                &[disable.clone(), stale_sibling],
            ),
            Err(ScopedSettingsError::Conflict(Field::ToastDuration))
        );
        assert_eq!(std::fs::read(&path).unwrap(), raw);

        let token = SettingsBooleanSaveToken::new(909);
        assert!(token.request_cancel());
        assert_eq!(
            Settings::save_scoped_preferences_cancellable(&path, &[disable], &token),
            Err(ScopedSettingsError::Cancelled)
        );
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn preserve_command_refuses_duplicate_opaque_keys_without_rewrite() {
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("settings.json");
        let raw = br#"{"preserve_command":false,"opaque":1,"opaque":2}"#;
        std::fs::write(&path, raw).unwrap();
        let edit = change(Field::PreserveCommand, Value::Bool(false), Value::Bool(true));
        assert!(Settings::save_scoped_preferences_checked(&path, &[edit]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn preserve_command_legacy_and_mixed_conflict_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        assert!(!defaults.preserve_command);
        let positional = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &positional).unwrap();
        let enable = change(Field::PreserveCommand, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert_eq!(ack.values, vec![(Field::PreserveCommand, Value::Bool(true))]);
        assert!(Settings::read_current(&path).unwrap().preserve_command);
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(json.is_array());
        let before = std::fs::read(&path).unwrap();
        let disable = change(Field::PreserveCommand, Value::Bool(true), Value::Bool(false));
        let other = change(Field::ToastDuration, Value::Float(4.0), Value::Float(2.0));
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[disable.clone(), other]),
            Err(ScopedSettingsError::Conflict(Field::ToastDuration))
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let token = SettingsBooleanSaveToken::new(42);
        assert!(token.request_cancel());
        assert_eq!(
            Settings::save_scoped_preferences_cancellable(&path, &[disable], &token),
            Err(ScopedSettingsError::Cancelled)
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn mixed_conflict_keeps_exact_source_and_commits_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let raw = br#"{ "clear_query_after_run": false, "toast_duration": 2.0, "opaque": 123456789012345678901 }"#;
        std::fs::write(&path, raw).unwrap();
        let result = Settings::save_scoped_preferences_checked(
            &path,
            &[
                change(
                    Field::ClearQueryAfterRun,
                    Value::Bool(false),
                    Value::Bool(true),
                ),
                change(Field::ToastDuration, Value::Float(1.0), Value::Float(3.0)),
            ],
        );
        assert_eq!(
            result,
            Err(ScopedSettingsError::Conflict(Field::ToastDuration))
        );
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn debug_logging_sparse_roundtrip_preserves_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let raw = br#"{"preserve_command":false,"opaque":{"wide":123456789012345678901}}"#;
        std::fs::write(&path, raw).unwrap();
        assert_eq!(Field::DebugLogging.value(&Settings::read_current(&path).unwrap()), Value::Bool(false));

        let enable = change(Field::DebugLogging, Value::Bool(false), Value::Bool(true));
        let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&enable)).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(Field::DebugLogging, Value::Bool(true))]);
        assert!(Settings::read_current(&path).unwrap().debug_logging);
        let saved = std::fs::read(&path).unwrap();
        let root: RawSettingsObject = serde_json::from_slice(&saved).unwrap();
        assert_eq!(root.len(), 3);
        assert_eq!(root["preserve_command"].get(), "false");
        assert_eq!(root["opaque"].get(), r#"{"wide":123456789012345678901}"#);
        let repeated = Settings::save_scoped_preferences_checked(&path, &[enable]).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(std::fs::read(&path).unwrap(), saved);

        let disable = change(Field::DebugLogging, Value::Bool(true), Value::Bool(false));
        assert!(Settings::save_scoped_preferences_checked(&path, &[disable]).unwrap().persisted);
        assert!(!Settings::read_current(&path).unwrap().debug_logging);
    }

    #[test]
    fn debug_logging_rejects_invalid_sources_and_conflicting_batches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let enable = change(Field::DebugLogging, Value::Bool(false), Value::Bool(true));
        for original in [
            r#"{"debug_logging":"false"}"#,
            r#"{"debug_logging":false,"debug_logging":true}"#,
            r#"{"debug_logging":false,"opaque":1,"opaque":2}"#,
        ] {
            std::fs::write(&path, original).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&enable)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let original = r#"{"debug_logging":false,"toast_duration":2.0}"#;
        std::fs::write(&path, original).unwrap();
        let conflict = change(Field::ToastDuration, Value::Float(1.0), Value::Float(3.0));
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[enable, conflict]),
            Err(ScopedSettingsError::Conflict(Field::ToastDuration))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

        let stale = change(Field::DebugLogging, Value::Bool(true), Value::Bool(true));
        // An untouched draft must leave a concurrent edit alone.
        let ack = Settings::save_scoped_preferences_checked(&path, &[stale]).unwrap();
        assert!(!ack.persisted);
        assert!(ack.values.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let invalid = change(Field::DebugLogging, Value::Bool(false), Value::Count(1));
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[invalid]),
            Err(ScopedSettingsError::Invalid(Field::DebugLogging))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
    #[test]
    fn nested_and_top_level_patches_keep_opaque_siblings_and_ack_without_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"query_results_layout":{"enabled":false,"custom":123456789012345678901},"opaque":{"n":123456789012345678901}}"#).unwrap();
        let changes = [
            change(Field::GridEnabled, Value::Bool(false), Value::Bool(true)),
            change(Field::EnableToasts, Value::Bool(true), Value::Bool(false)),
        ];
        assert!(
            Settings::save_scoped_preferences_checked(&path, &changes)
                .unwrap()
                .persisted
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        assert!(
            Settings::read_current(&path)
                .unwrap()
                .query_results_layout
                .enabled
        );
        assert!(!Settings::read_current(&path).unwrap().enable_toasts);
        assert!(
            !Settings::save_scoped_preferences_checked(&path, &changes)
                .unwrap()
                .persisted
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }
    #[test]
    fn absent_grid_object_writes_only_the_owned_leaf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"opaque":{"n":123456789012345678901}}"#).unwrap();
        let change = change(Field::GridEnabled, Value::Bool(false), Value::Bool(true));
        assert!(
            Settings::save_scoped_preferences_checked(&path, &[change])
                .unwrap()
                .persisted
        );
        let raw: super::RawSettingsObject =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let nested: super::RawSettingsObject =
            serde_json::from_str(raw["query_results_layout"].get()).unwrap();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested["enabled"].get(), "true");
        assert!(raw["opaque"].get().contains("123456789012345678901"));
    }

    #[test]
    fn checked_patch_accepts_valid_legacy_positional_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::default();
        std::fs::write(&path, super::super::legacy_positional_settings(&defaults)).unwrap();
        let change = change(
            Field::HideAfterRun,
            Value::Bool(defaults.hide_after_run),
            Value::Bool(!defaults.hide_after_run),
        );
        assert!(
            Settings::save_scoped_preferences_checked(&path, &[change])
                .unwrap()
                .persisted
        );
        assert_eq!(
            Settings::read_current(path).unwrap().hide_after_run,
            !defaults.hide_after_run
        );
    }

    #[test]
    fn missing_defaults_and_cancel_preserve_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings::read_current(&path).unwrap();
        let changes = [change(
            Field::HideAfterRun,
            Value::Bool(defaults.hide_after_run),
            Value::Bool(!defaults.hide_after_run),
        )];
        let token = SettingsBooleanSaveToken::new(99);
        assert!(token.request_cancel());
        assert_eq!(
            Settings::save_scoped_preferences_cancellable(&path, &changes, &token),
            Err(ScopedSettingsError::Cancelled)
        );
        assert!(!path.exists());
        assert!(
            Settings::save_scoped_preferences_checked(&path, &changes)
                .unwrap()
                .persisted
        );
        assert_eq!(
            Settings::read_current(path).unwrap().hide_after_run,
            !defaults.hide_after_run
        );
    }

    #[test]
    fn offscreen_position_creates_missing_file_with_only_signed_coordinates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let edit = change(
            Field::OffscreenPosition,
            Value::OptionalPair(Settings::default().offscreen_pos),
            Value::OptionalPair(Some((-3200, 140))),
        );
        Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, serde_json::json!({"offscreen_pos": [-3200, 140]}));
        assert_eq!(Settings::read_current(&path).unwrap().offscreen_pos, Some((-3200, 140)));
    }

    #[test]
    fn offscreen_position_preserves_disjoint_placement_and_rejects_stale_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let baseline = Settings::read_current(&path).unwrap().offscreen_pos;
        std::fs::write(&path, br#"{"static_pos":[42,20],"opaque":123456789012345678901}"#).unwrap();
        let edit = change(
            Field::OffscreenPosition,
            Value::OptionalPair(baseline),
            Value::OptionalPair(Some((21, -4400))),
        );
        Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let current = Settings::read_current(&path).unwrap();
        assert_eq!(current.static_pos, Some((42, 20)));
        assert_eq!(current.offscreen_pos, Some((21, -4400)));
        let stale = change(
            Field::OffscreenPosition,
            Value::OptionalPair(baseline),
            Value::OptionalPair(Some((-10, -20))),
        );
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &[stale]),
            Err(ScopedSettingsError::Conflict(Field::OffscreenPosition))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn placement_group_checks_untouched_dependencies_and_keeps_opaque_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let raw = br#"{"follow_mouse":false,"static_location_enabled":true,"static_pos":[-40,20],"static_size":[600,400],"opaque":123456789012345678901}"#;
        std::fs::write(&path, raw).unwrap();
        let changes = [
            change(Field::FollowMouse, Value::Bool(false), Value::Bool(true)),
            change(Field::StaticLocationEnabled, Value::Bool(true), Value::Bool(false)),
            change(Field::StaticPosition, Value::OptionalPair(Some((-40, 20))), Value::OptionalPair(None)),
            change(Field::StaticSize, Value::OptionalPair(Some((600, 400))), Value::OptionalPair(None)),
        ];
        let token = SettingsBooleanSaveToken::new(123);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, &changes, &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert_eq!(ack.values.len(), 4);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert!(settings.follow_mouse);
        assert!(!settings.static_location_enabled);
        assert_eq!(settings.static_pos, None);
        assert_eq!(settings.static_size, None);
        std::fs::write(&path, raw).unwrap();
        let mut changed = changes.clone();
        changed[3].desired = changed[3].baseline.clone();
        std::fs::write(&path, br#"{"follow_mouse":false,"static_location_enabled":true,"static_pos":[-40,20],"static_size":[601,400]}"#).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changed), Err(ScopedSettingsError::Conflict(Field::StaticSize)));
    }

    #[test]
    fn mouse_gesture_leaves_preserve_raw_siblings_and_reject_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"plugin_settings":{"mouse_gestures":{"custom":{"wide":123456789012345678901}},"other":{"opaque":[1,2,3]}},"extra":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let changes = [
            change(Field::MouseGesturesEnabled, Value::Bool(true), Value::Bool(false)),
            change(Field::MouseGesturesPracticeMode, Value::Bool(false), Value::Bool(true)),
        ];
        let token = SettingsBooleanSaveToken::new(444);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, &changes, &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert_eq!(ack.values.len(), 2);
        let raw: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let (plugins, mouse) = mouse_gestures_objects(&raw).unwrap();
        assert_eq!(mouse["enabled"].get(), "false");
        assert_eq!(mouse["practice_mode"].get(), "true");
        assert_eq!(mouse["custom"].get(), "{\"wide\":123456789012345678901}");
        assert_eq!(plugins["other"].get(), "{\"opaque\":[1,2,3]}");
        assert_eq!(raw["extra"].get(), "123456789012345678901");
        for invalid in [br#"{"plugin_settings":{"mouse_gestures":false}}"#.as_slice(), br#"{"plugin_settings":{"mouse_gestures":{"enabled":"yes"}}}"#.as_slice()] {
            std::fs::write(&path, invalid).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &changes).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), invalid);
        }
    }

    #[test]
    fn paste_playback_escape_checked_save_preserves_all_other_bindings_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"paste_sequence":{"keep_dialog_visible_during_playback":false,"next_hotkey":null,"cancel_hotkey":null,"escape_cancel_enabled":true,"opaque":123456789012345678901},"opaque_root":[1,2]}"#;
        std::fs::write(&path, original).unwrap();
        let field = Field::PasteSequencesEscapeCancelEnabled;
        let change = Change { field, baseline: Value::Bool(true), desired: Value::Bool(false) };
        let ack = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, [(field, Value::Bool(false))]);
        let bytes = std::fs::read(&path).unwrap();
        let before: RawSettingsObject = serde_json::from_slice(original).unwrap();
        let after: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
        let original_paste = raw_object(&before["paste_sequence"]).unwrap();
        let written_paste = raw_object(&after["paste_sequence"]).unwrap();
        for sibling in ["next_hotkey", "cancel_hotkey", "keep_dialog_visible_during_playback", "opaque"] {
            assert_eq!(original_paste[sibling].get(), written_paste[sibling].get());
        }
        assert_eq!(before["opaque_root"].get(), after["opaque_root"].get());
        let repeated = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        assert!(!repeated.persisted);
        assert_eq!(repeated.values, [(field, Value::Bool(false))]);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn paste_playback_visibility_checked_save_preserves_sparse_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"paste_sequence":{"keep_dialog_visible_during_playback":false,"next_hotkey":null,"cancel_hotkey":null,"escape_cancel_enabled":false,"opaque":{"wide":123456789012345678901}},"opaque_root":[1,2]}"#;
        std::fs::write(&path, original).unwrap();
        let field = Field::PasteSequencesKeepDialogVisible;
        let change = Change { field, baseline: Value::Bool(false), desired: Value::Bool(true) };
        let cancelled = SettingsBooleanSaveToken::new(778);
        assert!(cancelled.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, &[change.clone()], &cancelled), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let ack = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(field, Value::Bool(true))]);
        let bytes = std::fs::read(&path).unwrap();
        let before: RawSettingsObject = serde_json::from_slice(original).unwrap();
        let after: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
        let paste_before = raw_object(&before["paste_sequence"]).unwrap();
        let paste_after = raw_object(&after["paste_sequence"]).unwrap();
        for sibling in ["next_hotkey", "cancel_hotkey", "escape_cancel_enabled", "opaque"] {
            assert_eq!(paste_after[sibling].get(), paste_before[sibling].get());
        }
        assert_eq!(after["opaque_root"].get(), before["opaque_root"].get());
        assert_eq!(field.value(&parse_effective_settings(&path, &bytes).unwrap()), Value::Bool(true));
        let invalid = br#"{"paste_sequence":{"keep_dialog_visible_during_playback":false,"opaque":1,"opaque":2}}"#;
        std::fs::write(&path, invalid).unwrap();
        let change = Change { field, baseline: Value::Bool(false), desired: Value::Bool(true) };
        assert!(Settings::save_scoped_preferences_checked(&path, &[change]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), invalid);
    }

    #[test]
    fn clipboard_modify_management_round_trips_exact_text_and_preserves_raw_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"preserve_command":false,"plugin_settings":{"clipboard_modify":{"pipeline_filter":"old","dialog_width":777,"extra":{"wide":123456789012345678901}},"other":{"v":1}}}"#;
        std::fs::write(&path, original).unwrap();
        let text = |s: &str| Value::OptionalText(Some(s.to_owned()));
        let defaults = Settings::default();
        for (field, value) in [
            (Field::ClipboardModifyTemplateFilter, text("")),
            (Field::ClipboardModifyPipelineFilter, text("")),
            (Field::ClipboardModifyManagementSort, text("name")),
            (Field::ClipboardModifyManagementSortAscending, Value::Bool(true)),
        ] {
            assert_eq!(field.value(&defaults), value);
            assert!(!field.valid(&Value::OptionalText(None)));
        }
        let changes = [
            Change { field: Field::PreserveCommand, baseline: Value::Bool(false), desired: Value::Bool(true) },
            Change { field: Field::ClipboardModifyTemplateFilter, baseline: text(""), desired: text("  東  ") },
            Change { field: Field::ClipboardModifyPipelineFilter, baseline: text("old"), desired: text("") },
            Change { field: Field::ClipboardModifyManagementSort, baseline: text("name"), desired: text("custom field") },
            Change { field: Field::ClipboardModifyManagementSortAscending, baseline: Value::Bool(true), desired: Value::Bool(false) },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, changes.iter().map(|c| (c.field, c.desired.clone())).collect::<Vec<_>>());
        let bytes = std::fs::read(&path).unwrap();
        let cold = parse_effective_settings(&path, &bytes).unwrap();
        for change in changes {
            assert_eq!(change.field.value(&cold), change.desired);
        }
        let before: RawSettingsObject = serde_json::from_slice(original).unwrap();
        let after: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
        let (before_plugins, before_config) = clipboard_objects(&before).unwrap();
        let (after_plugins, after_config) = clipboard_objects(&after).unwrap();
        assert_eq!(before_plugins["other"].get(), after_plugins["other"].get());
        for sibling in ["dialog_width", "extra"] {
            assert_eq!(before_config[sibling].get(), after_config[sibling].get());
        }
        assert_eq!(after_config["pipeline_filter"].get(), r#""""#);
        assert_eq!(after_config["management_sort_field"].get(), r#""custom field""#);
        assert!(!after_config.contains_key("management_sort"));
    }

    #[test]
    fn clipboard_modify_management_rejects_stale_or_malformed_mixed_saves_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let field = Field::ClipboardModifyTemplateFilter;
        let changes = [
            Change { field: Field::PreserveCommand, baseline: Value::Bool(false), desired: Value::Bool(true) },
            Change { field, baseline: Value::OptionalText(Some(String::new())), desired: Value::OptionalText(Some("new".into())) },
        ];
        for (config, stale) in [
            (r#"{"template_filter":"new"}"#, true),
            (r#"{"template_filter":"external"}"#, true),
            (r#"{"template_filter":null}"#, false),
            (r#"{"pipeline_filter":42}"#, false),
            (r#"{"management_sort_field":false}"#, false),
            (r#"{"management_sort_ascending":"yes"}"#, false),
            (r#"{"template_filter":"","template_filter":""}"#, false),
        ] {
            let source = format!(r#"{{"preserve_command":false,"plugin_settings":{{"clipboard_modify":{config}}}}}"#);
            std::fs::write(&path, &source).unwrap();
            let result = Settings::save_scoped_preferences_checked(&path, &changes);
            if stale {
                assert_eq!(result, Err(ScopedSettingsError::Conflict(field)));
            } else {
                assert!(result.is_err(), "{config}");
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }

    #[test]
    fn clipboard_layout_sparse_validation_and_conflicts() {
        let fields = [
            (Field::ClipboardModifyWidth, 320.0, 2400.0),
            (Field::ClipboardModifyHeight, 240.0, 1600.0),
            (Field::ClipboardModifyNavigationWidth, 80.0, 500.0),
            (Field::ClipboardModifySplitRatio, 0.1, 0.9),
        ];
        for (field, minimum, maximum) in fields {
            assert!(field.valid(&Value::Float(minimum)));
            assert!(field.valid(&Value::Float(maximum)));
            assert!(!field.valid(&Value::Float(f32::NAN)));
            assert!(!field.valid(&Value::Float(f32::INFINITY)));
            assert!(!field.valid(&Value::Float(minimum - 1.0)));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"plugin_settings":{"clipboard_modify":{"dialog_width":777.0,"navigation_width":123.0,"opaque":{"wide":123456789012345678901}},"other":{"v":1}}}"#;
        std::fs::write(&path, original).unwrap();
        let change = Change {
            field: Field::ClipboardModifyWidth,
            baseline: Value::Float(777.0),
            desired: Value::Float(888.0),
        };
        let token = SettingsBooleanSaveToken::new(778);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, &[change.clone()], &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let ack = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert_eq!(ack.values, vec![(Field::ClipboardModifyWidth, Value::Float(888.0))]);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let parsed: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(parsed["plugin_settings"]["clipboard_modify"]["navigation_width"], 123.0);
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change]), Err(ScopedSettingsError::Conflict(Field::ClipboardModifyWidth)));
    }

    #[test]
    fn clipboard_visibility_checked_sparse_and_positional_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let change = Change { field: Field::ClipboardModifyHideAfterApply, baseline: Value::Bool(true), desired: Value::Bool(false) };
        let original = br#"{"plugin_settings":{"clipboard_modify":{"opaque":{"wide":123456789012345678901}},"other":{"v":1}},"opaque":7}"#;
        std::fs::write(&path, original).unwrap();
        let token = SettingsBooleanSaveToken::new(777);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, &[change.clone()], &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let ack = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert!(ack.persisted);
        assert_eq!(ack.values, vec![(Field::ClipboardModifyHideAfterApply, Value::Bool(false))]);
        let bytes = std::fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("123456789012345678901"));
        assert_eq!(Field::ClipboardModifyHideAfterApply.value(&parse_effective_settings(&path, &bytes).unwrap()), Value::Bool(false));
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change.clone()]), Err(ScopedSettingsError::Conflict(Field::ClipboardModifyHideAfterApply)));
        for invalid in [br#"{"plugin_settings":{"clipboard_modify":{"hide_launcher_after_apply":"bad"}}}"#.as_slice(), br#"{"plugin_settings":{"clipboard_modify":{"dialog_width":"bad"}}}"#.as_slice(), br#"{"plugin_settings":{"clipboard_modify":{"hide_launcher_after_apply":true,"hide_launcher_after_apply":false}}}"#.as_slice()] {
            std::fs::write(&path, invalid).unwrap();
            let no_op = Change { desired: Value::Bool(true), ..change.clone() };
            assert!(Settings::save_scoped_preferences_checked(&path, &[no_op]).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), invalid);
        }
        let defaults = Settings::default();
        let positional = super::super::legacy_positional_settings(&defaults);
        std::fs::write(&path, &positional).unwrap();
        let before: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&positional).unwrap();
        let fields = super::super::omni_preferences::ordered_fields(&defaults).unwrap();
        let plugin_index = fields.iter().position(|(name, _)| name == "plugin_settings").unwrap();
        let mouse = Change { field: Field::MouseGesturesEnabled, baseline: Value::Bool(true), desired: Value::Bool(false) };
        Settings::save_scoped_preferences_checked(&path, &[change.clone(), mouse]).unwrap();
        let after: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        for index in 0..before.len() { if index != plugin_index { assert_eq!(before[index].get(), after[index].get()); } }
        let parsed = parse_effective_settings(&path, &std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(Field::ClipboardModifyHideAfterApply.value(&parsed), Value::Bool(false));
        assert_eq!(Field::MouseGesturesEnabled.value(&parsed), Value::Bool(false));
        std::fs::remove_file(&path).unwrap();
        Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        let missing_created = std::fs::read(&path).unwrap();
        let root: RawSettingsObject = serde_json::from_slice(&missing_created).unwrap();
        assert_eq!(root.len(), 1);
        std::fs::write(&path, b" ").unwrap();
        Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        let root: RawSettingsObject = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(root.len(), 1);
    }

    #[test]
    fn mouse_gesture_apply_checks_current_durable_leaves_without_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let bytes = br#"{"plugin_settings":{"mouse_gestures":{"enabled":false,"practice_mode":true}},"opaque":7}"#;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(Settings::read_mouse_gesture_preferences(&path).unwrap(), (false, true));
        assert_eq!(Settings::with_checked_mouse_gesture_preferences(&path, Some(false), Some(true), || Ok(42)).unwrap(), 42);
        assert!(Settings::with_checked_mouse_gesture_preferences(&path, Some(true), None, || -> Result<(), String> { panic!("stale preferences must not apply") }).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn diff_folder_table_preferences_preserve_nested_data_and_reject_conflicts() {
        use crate::diff::settings::{FolderColumnWidthsV1, FolderSortColumn, FolderSortStateV1};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"diff":{"version":1,"folder_sort":{"column":"size","extra":3},"folder_column_widths":{"left_path":222,"extra":123456789012345678901}}}}"#).unwrap();
        let before = Settings::read_current(&path).unwrap();
        let sort = FolderSortStateV1 { column: FolderSortColumn::LeftSize, descending: true };
        let mut widths = FolderColumnWidthsV1::default();
        widths.left_path = 333.0;
        let changes = [
            change(Field::DiffFolderSort, Field::DiffFolderSort.value(&before), Value::DiffFolderSort(sort)),
            change(Field::DiffFolderColumnWidths, Field::DiffFolderColumnWidths.value(&before), Value::DiffFolderColumnWidths(widths)),
        ];
        Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let after = Settings::read_current(&path).unwrap();
        let diff = &after.plugin_settings["diff"];
        assert_eq!(diff["folder_sort"], serde_json::json!({"column":"size", "descending":true, "extra":3}));
        assert_eq!(diff["folder_column_widths"]["left_path"], 333.0);
        for edit in &changes { assert_eq!(edit.field.value(&after), edit.desired); }
        let stale = change(Field::DiffFolderSort, changes[0].baseline.clone(), Value::DiffFolderSort(FolderSortStateV1 {
            column: FolderSortColumn::RightModified, descending: false,
        }));
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[stale]), Err(ScopedSettingsError::Conflict(Field::DiffFolderSort)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        widths.left_path = f32::NAN;
        assert!(!Field::DiffFolderColumnWidths.valid(&Value::DiffFolderColumnWidths(widths)));
    }
}

#[cfg(test)]
mod note_detail_preferences_tests {
    use super::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        ScopedSettingsError, Settings,
    };

    #[test]
    fn note_feature_toggles_are_sparse_and_preserve_concurrent_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for (field, key) in [
            (Field::NoteBacklinksEnabled, "backlinks_enabled"),
            (Field::NoteAliasesEnabled, "aliases_enabled"),
            (Field::NoteTemplatesEnabled, "templates_enabled"),
        ] {
            let edit = Change { field, baseline: Value::Bool(true), desired: Value::Bool(false) };
            std::fs::write(&path, br#"{"note":{"callouts_enabled":false,"future":7},"plugin_settings":{"note":{"opaque":123456789012345678901}}}"#).unwrap();
            let ack = Settings::save_scoped_preferences_checked(&path, std::slice::from_ref(&edit)).unwrap();
            assert!(ack.persisted);
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("123456789012345678901"));
            let raw: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(raw["note"], serde_json::json!({"callouts_enabled":false,"future":7,(key):false}));
            assert!(raw["plugin_settings"]["note"]["opaque"].is_number());
            assert_eq!(field.value(&Settings::read_current(&path).unwrap()), Value::Bool(false));
            let converged = Settings::save_scoped_preferences_checked(&path, &[edit]).unwrap();
            assert!(!converged.persisted);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        }
    }

    #[test]
    fn note_feature_toggle_is_not_written_with_stale_note_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let raw = br#"{"note_more_limit":9,"note":{"templates_enabled":true}}"#;
        std::fs::write(&path, raw).unwrap();
        let changes = [
            Change { field: Field::NoteTemplatesEnabled, baseline: Value::Bool(true), desired: Value::Bool(false) },
            Change { field: Field::NoteMoreLimit, baseline: Value::Count(4), desired: Value::Count(12) },
        ];
        assert_eq!(
            Settings::save_scoped_preferences_checked(&path, &changes),
            Err(ScopedSettingsError::Conflict(Field::NoteMoreLimit))
        );
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn note_details_save_is_sparse_checked_and_preserves_legacy_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note_show_details":false,"note_more_limit":4,"note_panel_default_size":[500.0,360.0],"plugin_settings":{"note":{"future":123456789012345678901}},"opaque":{"keep":7}}"#).unwrap();
        let before = Settings::read_current(&path).unwrap();
        let changes = [
            Change { field: Field::NoteShowDetails, baseline: Field::NoteShowDetails.value(&before), desired: Value::Bool(true) },
            Change { field: Field::NoteMoreLimit, baseline: Field::NoteMoreLimit.value(&before), desired: Value::Count(9) },
            Change { field: Field::NotePanelSize, baseline: Field::NotePanelSize.value(&before), desired: Value::FloatPair((2000.0, 150.0)) },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        for change in &changes {
            assert!(ack.values.contains(&(change.field, change.desired.clone())));
            assert_eq!(change.field.value(&Settings::read_current(&path).unwrap()), change.desired);
        }
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let raw: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(raw["opaque"], serde_json::json!({"keep":7}));
        let conflicting = Change { field: Field::NoteMoreLimit, baseline: Value::Count(4), desired: Value::Count(12) };
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[conflicting]), Err(ScopedSettingsError::Conflict(Field::NoteMoreLimit)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn note_details_reject_invalid_bounds_without_writing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = br#"{"note_more_limit":4,"note_panel_default_size":[500.0,360.0]}"#;
        std::fs::write(&path, original).unwrap();
        for change in [
            Change { field: Field::NoteMoreLimit, baseline: Value::Count(4), desired: Value::Count(0) },
            Change { field: Field::NotePanelSize, baseline: Value::FloatPair((500.0, 360.0)), desired: Value::FloatPair((199.0, 360.0)) },
            Change { field: Field::NotePanelSize, baseline: Value::FloatPair((500.0, 360.0)), desired: Value::FloatPair((500.0, 1601.0)) },
        ] {
            let field = change.field;
            assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change]), Err(ScopedSettingsError::Invalid(field)));
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
    }
}

#[cfg(test)]
mod radial_general_preferences_tests {
    use super::{ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value, ScopedSettingsError, Settings};
    use crate::radial::model::{MenuId, RadialSafetyPolicy, TriggerScope};

    #[test]
    fn general_preferences_preserve_sparse_siblings_and_reject_conflicts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = br#"{"radial":{"enabled":true,"hold_threshold_ms":350,"future":123456789012345678901},"other":7}"#;
        std::fs::write(&path, original).unwrap();
        let changes = [
            Change { field: Field::RadialHoldThreshold, baseline: Value::Milliseconds(350), desired: Value::Milliseconds(2000) },
            Change { field: Field::RadialSafetyPolicy, baseline: Value::RadialSafety(RadialSafetyPolicy::InheritLauncher), desired: Value::RadialSafety(RadialSafetyPolicy::AlwaysConfirmDestructive) },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack.persisted);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("123456789012345678901"));
        let raw: super::RawSettingsObject = serde_json::from_str(&saved).unwrap();
        assert_eq!(raw["other"].get(), "7");
        assert!(!super::raw_object(&raw["radial"]).unwrap().contains_key("shared_tap_hold"));
        std::fs::write(&path, br#"{"radial":{"hold_threshold_ms":500},"other":8}"#).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &changes), Err(ScopedSettingsError::Conflict(Field::RadialHoldThreshold)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn general_preferences_validate_enabled_bounds_scope_and_current_menu() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = br#"{"radial":{"enabled":true,"hold_threshold_ms":350,"global_item_inputs":false}}"#;
        std::fs::write(&path, original).unwrap();
        for (change, field) in [
            (Change { field: Field::RadialHoldThreshold, baseline: Value::Milliseconds(350), desired: Value::Milliseconds(99) }, Field::RadialHoldThreshold),
            (Change { field: Field::RadialHoldThreshold, baseline: Value::Milliseconds(350), desired: Value::Milliseconds(2001) }, Field::RadialHoldThreshold),
            (Change { field: Field::RadialDefaultItemInputScope, baseline: Value::RadialInputScope(TriggerScope::MenuLocal), desired: Value::RadialInputScope(TriggerScope::Global) }, Field::RadialDefaultItemInputScope),
            (Change { field: Field::RadialDefaultMenu, baseline: Value::RadialMenu(None), desired: Value::RadialMenu(Some(MenuId::new("removed-menu"))) }, Field::RadialDefaultMenu),
        ] {
            assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change]), Err(ScopedSettingsError::Invalid(field)));
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
        let changes = [
            Change { field: Field::RadialGlobalItemInputs, baseline: Value::Bool(false), desired: Value::Bool(true) },
            Change { field: Field::RadialDefaultItemInputScope, baseline: Value::RadialInputScope(TriggerScope::MenuLocal), desired: Value::RadialInputScope(TriggerScope::Global) },
        ];
        assert!(Settings::save_scoped_preferences_checked(&path, &changes).unwrap().persisted);
    }

    #[test]
    fn first_radial_leaf_preserves_effective_new_settings_submenu_default() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"other":7}"#).unwrap();
        let before = Settings::read_current(&path).unwrap().radial.default_submenu_presentation;
        let change = Change { field: Field::RadialExpectedLayoutDiagnostics, baseline: Value::Bool(false), desired: Value::Bool(true) };
        Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        assert_eq!(Settings::read_current(&path).unwrap().radial.default_submenu_presentation, before);
    }

    #[test]
    fn unrelated_radial_save_preserves_disabled_legacy_global_scope() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"radial":{"enabled":false,"global_item_inputs":false,"default_item_input_scope":"global","future":7}}"#).unwrap();
        let change = Change { field: Field::RadialExpectedLayoutDiagnostics, baseline: Value::Bool(false), desired: Value::Bool(true) };
        Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.radial.default_item_input_scope, TriggerScope::Global);
        assert!(!saved.radial.global_item_inputs);
    }
}

#[cfg(test)]
mod color_picker_preferences_tests {
    use super::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        ScopedSettingsError, Settings,
    };

    #[test]
    fn color_picker_save_preserves_exact_translucent_srgba_and_sibling_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"plugin_settings":{"color_picker":{"color":[40,80,120,128],"future":{"keep":1}},"sibling":{"keep":true}},"opaque":{"keep":7}}"#,
        )
        .unwrap();

        let baseline = Field::ColorPickerColor.value(&Settings::read_current(&path).unwrap());
        assert_eq!(baseline, Value::Color([40, 80, 120, 128]));
        let desired = Value::Color([17, 93, 201, 96]);
        let acknowledgement = Settings::save_scoped_preferences_checked(
            &path,
            &[Change {
                field: Field::ColorPickerColor,
                baseline,
                desired: desired.clone(),
            }],
        )
        .unwrap();

        assert_eq!(acknowledgement.values, vec![(Field::ColorPickerColor, desired.clone())]);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::ColorPickerColor.value(&saved), desired);
        assert_eq!(
            saved.plugin_settings.get("color_picker"),
            Some(&serde_json::json!({"color":[17,93,201,96],"future":{"keep":1}})),
        );
        assert_eq!(
            saved.plugin_settings.get("sibling"),
            Some(&serde_json::json!({"keep":true})),
        );
    }

    #[test]
    fn color_picker_save_rejects_a_concurrent_default_change() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"color_picker":{"color":[40,80,120,128]}}}"#).unwrap();
        let baseline = Field::ColorPickerColor.value(&Settings::read_current(&path).unwrap());
        std::fs::write(&path, br#"{"plugin_settings":{"color_picker":{"color":[1,2,3,96]}}}"#).unwrap();

        let result = Settings::save_scoped_preferences_checked(
            &path,
            &[Change {
                field: Field::ColorPickerColor,
                baseline,
                desired: Value::Color([17, 93, 201, 96]),
            }],
        );

        assert_eq!(result, Err(ScopedSettingsError::Conflict(Field::ColorPickerColor)));
        assert_eq!(
            std::fs::read(&path).unwrap(),
            br#"{"plugin_settings":{"color_picker":{"color":[1,2,3,96]}}}"#,
        );
    }
}

#[cfg(test)]
mod calculator_preferences_tests {
    use super::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        Settings,
    };

    #[test]
    fn calculator_save_on_enter_is_sparse_checked_and_preserves_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"plugin_settings":{"calculator":{"future":{"keep":1}},"sibling":{"keep":true}},"opaque":{"keep":7}}"#,
        ).unwrap();
        let baseline = Field::CalculatorSaveOnEnter.value(&Settings::read_current(&path).unwrap());
        assert_eq!(baseline, Value::Bool(false));
        let desired = Value::Bool(true);
        let acknowledgement = Settings::save_scoped_preferences_checked(&path, &[Change {
            field: Field::CalculatorSaveOnEnter, baseline, desired: desired.clone(),
        }]).unwrap();
        assert_eq!(acknowledgement.values, vec![(Field::CalculatorSaveOnEnter, desired.clone())]);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::CalculatorSaveOnEnter.value(&saved), desired);
        assert_eq!(saved.plugin_settings.get("calculator"), Some(&serde_json::json!({"save_on_enter":true,"future":{"keep":1}})));
        assert_eq!(saved.plugin_settings.get("sibling"), Some(&serde_json::json!({"keep":true})));
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw.get("opaque"), Some(&serde_json::json!({"keep":7})));
    }

    #[test]
    fn calculator_save_on_enter_rejects_malformed_and_accepts_idempotent_save_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let change = |baseline, desired| Change {
            field: Field::CalculatorSaveOnEnter, baseline, desired,
        };
        std::fs::write(&path, br#"{"plugin_settings":{"calculator":{"save_on_enter":false,"future":1}}}"#).unwrap();
        let baseline = Field::CalculatorSaveOnEnter.value(&Settings::read_current(&path).unwrap());
        let malformed = br#"{"plugin_settings":{"calculator":{"save_on_enter":"yes","future":1}}}"#;
        std::fs::write(&path, malformed).unwrap();
        assert!(Settings::save_scoped_preferences_checked(&path, &[change(baseline.clone(), Value::Bool(true))]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), malformed);

        std::fs::write(&path, br#"{"plugin_settings":{"calculator":{"save_on_enter":true}}}"#).unwrap();
        let before = std::fs::read(&path).unwrap();
        let acknowledgement = Settings::save_scoped_preferences_checked(&path, &[change(Value::Bool(false), Value::Bool(true))]).unwrap();
        assert!(!acknowledgement.persisted);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[cfg(test)]
mod browser_tabs_preferences_tests {
    use super::{ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value, Settings};

    #[::core::prelude::v1::test]
    fn browser_tabs_recalculate_preserves_sparse_settings_and_rejects_malformed_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"browser_tabs":{"future":1},"sibling":true}}"#).unwrap();
        let baseline = Field::BrowserTabsRecalculate.value(&Settings::read_current(&path).unwrap());
        assert_eq!(baseline, Value::Bool(false));
        let change = Change { field: Field::BrowserTabsRecalculate, baseline, desired: Value::Bool(true) };
        let acknowledgement = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert_eq!(acknowledgement.values, vec![(Field::BrowserTabsRecalculate, Value::Bool(true))]);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(saved.plugin_settings.get("browser_tabs"), Some(&serde_json::json!({"recalc_each_query":true,"future":1})));
        assert_eq!(saved.plugin_settings.get("sibling"), Some(&serde_json::json!(true)));
        let malformed = br#"{"plugin_settings":{"browser_tabs":{"recalc_each_query":"yes"}}}"#;
        std::fs::write(&path, malformed).unwrap();
        assert!(Settings::save_scoped_preferences_checked(&path, &[change]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
    }
}

#[cfg(test)]
mod virtual_network_preferences_tests {
    use super::{ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value, ScopedSettingsError, Settings, SettingsBooleanSaveToken};
    use crate::settings::NetUnit;
    use crate::virtual_desktop::rules::VirtualDesktopRule;

    #[test]
    fn defaults_bounds_and_units_are_typed() {
        let settings = Settings::default();
        assert_eq!(Field::VirtualDesktopTimeout.value(&settings), Value::Milliseconds(10_000));
        assert_eq!(Field::VirtualDesktopRules.value(&settings), Value::VirtualDesktopRules(vec![]));
        assert_eq!(Field::NetworkRefresh.value(&settings), Value::Float(1.0));
        assert_eq!(Field::NetworkUnit.value(&settings), Value::NetworkUnit(NetUnit::Auto));
        for rate in [0.1, 1.0, 60.0] {
            assert!(Field::NetworkRefresh.valid(&Value::Float(rate)));
        }
        for rate in [0.0, 60.1, f32::NAN, f32::INFINITY] {
            assert!(!Field::NetworkRefresh.valid(&Value::Float(rate)));
        }
        for unit in [NetUnit::Auto, NetUnit::B, NetUnit::Kb, NetUnit::Mb] {
            assert!(Field::NetworkUnit.valid(&Value::NetworkUnit(unit)));
        }
        let rule = VirtualDesktopRule { id: "one".into(), ..Default::default() };
        assert!(!Field::VirtualDesktopRules.valid(&Value::VirtualDesktopRules(vec![rule.clone(), rule])));
    }

    #[test]
    fn sparse_save_preserves_unknown_rules_and_siblings_and_detects_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"plugin_settings":{"virtual_desktop":{"launch_timeout_ms":10000,"auto_switch_rules":[{"id":"one","enabled":false,"process":"app.exe","future":123456789012345678901},{"id":"two","enabled":false,"executable":"other.exe"}],"future":7},"network":{"refresh_rate":2.0,"unit":"kb","future":9}},"other":42}"#;
        std::fs::write(&path, original).unwrap();
        let settings = Settings::read_current(&path).unwrap();
        let baseline = Field::VirtualDesktopRules.value(&settings);
        let Value::VirtualDesktopRules(mut rules) = baseline.clone() else { panic!() };
        rules[0].enabled = true;
        let change = Change { field: Field::VirtualDesktopRules, baseline, desired: Value::VirtualDesktopRules(rules) };
        let token = SettingsBooleanSaveToken::new(501);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_scoped_preferences_cancellable(&path, std::slice::from_ref(&change), &token), Err(ScopedSettingsError::Cancelled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let ack = Settings::save_scoped_preferences_checked(&path, &[change.clone()]).unwrap();
        assert!(ack.persisted);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("123456789012345678901"));
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::VirtualDesktopRules.value(&saved), change.desired);
        assert_eq!(saved.plugin_settings["network"], settings.plugin_settings["network"]);
        assert_eq!(saved.plugin_settings["virtual_desktop"]["future"], 7);
        let mut external = saved.clone();
        external.plugin_settings.get_mut("virtual_desktop").unwrap()["auto_switch_rules"][0]["enabled"] = false.into();
        external.plugin_settings.get_mut("virtual_desktop").unwrap()["auto_switch_rules"][0]["executable"] = "changed.exe".into();
        std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(Settings::save_scoped_preferences_checked(&path, &[change]), Err(ScopedSettingsError::Conflict(Field::VirtualDesktopRules)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn network_merges_independent_fields_and_keeps_legacy_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"net_unit":"kb","net_refresh":3.0,"plugin_settings":{"other":{"x":1}}}"#).unwrap();
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(Field::NetworkUnit.value(&settings), Value::NetworkUnit(NetUnit::Kb));
        let change = Change { field: Field::NetworkRefresh, baseline: Field::NetworkRefresh.value(&settings), desired: Value::Float(4.0) };
        let ack = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        assert!(ack.persisted);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::NetworkRefresh.value(&saved), Value::Float(4.0));
        assert_eq!(Field::NetworkUnit.value(&saved), Value::NetworkUnit(NetUnit::Kb));
        assert_eq!(saved.plugin_settings["other"]["x"], 1);
    }

    #[test]
    fn network_refresh_save_keeps_concurrently_changed_unit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"network":{"refresh_rate":1.0,"unit":"b","future":7}}}"#).unwrap();
        let baseline = Settings::read_current(&path).unwrap();
        let change = Change {
            field: Field::NetworkRefresh,
            baseline: Field::NetworkRefresh.value(&baseline),
            desired: Value::Float(4.0),
        };
        std::fs::write(&path, br#"{"plugin_settings":{"network":{"refresh_rate":1.0,"unit":"mb","future":7}}}"#).unwrap();
        Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::NetworkRefresh.value(&saved), Value::Float(4.0));
        assert_eq!(Field::NetworkUnit.value(&saved), Value::NetworkUnit(NetUnit::Mb));
        assert_eq!(saved.plugin_settings["network"]["future"], 7);
    }

    #[test]
    fn legacy_rule_delete_and_add_preserves_only_the_surviving_raw_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"virtual_desktop":{"auto_switch_rules":[{"process":"first.exe","future":"first"},{"process":"second.exe","future":"second"}]}}}"#).unwrap();
        let settings = Settings::read_current(&path).unwrap();
        let baseline = Field::VirtualDesktopRules.value(&settings);
        let Value::VirtualDesktopRules(mut rules) = baseline.clone() else { panic!() };
        crate::virtual_desktop::rules::normalize_rule_ids(&mut rules);
        let reserved = rules.clone();
        rules.remove(0);
        rules.push(VirtualDesktopRule {
            id: crate::virtual_desktop::rules::next_rule_id(&reserved),
            executable: "new.exe".into(),
            ..Default::default()
        });
        let change = Change { field: Field::VirtualDesktopRules, baseline, desired: Value::VirtualDesktopRules(rules) };
        Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
        let saved = Settings::read_current(&path).unwrap();
        let rows = saved.plugin_settings["virtual_desktop"]["auto_switch_rules"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["executable"], "second.exe");
        assert_eq!(rows[0]["future"], "second");
        assert_eq!(rows[1]["executable"], "new.exe");
        assert!(rows[1].get("future").is_none());
    }
}

#[cfg(test)]
mod shell_preferences_tests {
    use super::{ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value, Settings};

    #[test]
    fn shell_wezterm_save_preserves_siblings_and_legacy_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"shell":{"future":{"keep":1}},"other":{"keep":true}},"opaque":7}"#).unwrap();
        let baseline = Field::ShellOpenInWezTerm.value(&Settings::read_current(&path).unwrap());
        assert_eq!(baseline, Value::Bool(false));
        let ack = Settings::save_scoped_preferences_checked(&path, &[Change {
            field: Field::ShellOpenInWezTerm, baseline, desired: Value::Bool(true),
        }]).unwrap();
        assert_eq!(ack.values, vec![(Field::ShellOpenInWezTerm, Value::Bool(true))]);
        let saved = Settings::read_current(&path).unwrap();
        assert_eq!(Field::ShellOpenInWezTerm.value(&saved), Value::Bool(true));
        assert_eq!(saved.plugin_settings.get("shell"), Some(&serde_json::json!({"future":{"keep":1},"open_in_wezterm":true})));
        assert_eq!(saved.plugin_settings.get("other"), Some(&serde_json::json!({"keep":true})));
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw.get("opaque"), Some(&serde_json::json!(7)));
    }

    #[test]
    fn shell_wezterm_rejects_malformed_and_preserves_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for malformed in [
            br#"{"plugin_settings":{"shell":{"open_in_wezterm":"yes"}}}"#.as_slice(),
            br#"{"plugin_settings":{"shell":{"open_in_wezterm":false,"open_in_wezterm":true}}}"#.as_slice(),
            br#"{"plugin_settings":{"shell":[]}}"#.as_slice(),
            br#"{"plugin_settings":{"shell":{},"shell":{}}}"#.as_slice(),
        ] {
            std::fs::write(&path, malformed).unwrap();
            assert!(Settings::save_scoped_preferences_checked(&path, &[Change {
                field: Field::ShellOpenInWezTerm, baseline: Value::Bool(false), desired: Value::Bool(true),
            }]).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), malformed);
        }
    }

    #[test]
    fn shell_wezterm_already_saved_is_acknowledged_without_rewriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let bytes = br#"{"plugin_settings":{"shell":{"open_in_wezterm":true}}}"#;
        std::fs::write(&path, bytes).unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &[Change {
            field: Field::ShellOpenInWezTerm, baseline: Value::Bool(false), desired: Value::Bool(true),
        }]).unwrap();
        assert!(!ack.persisted);
        assert_eq!(ack.values, vec![(Field::ShellOpenInWezTerm, Value::Bool(true))]);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}
