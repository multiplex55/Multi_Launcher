//! Scoped transient Settings search and navigation to mounted controls.
#[path = "settings_navigation/measured.rs"]
pub(super) mod measured;
use super::*;
use gpui_kit::base::Selectable;
use settings_editor::MainSection;
use settings_hotkey::HotkeyFocus;
use gesture_settings::GestureTarget;
use multi_launcher::settings_editor::catalog::{
    BuiltinPluginEditorControl, SettingsAvailability, SettingsCatalog, SettingsCatalogEntry,
    SettingsControlId, SettingsOwner, ids,
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum SearchTarget {
    Main(Target),
    Plugin(BuiltinPluginEditorControl),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Gesture(GestureTarget),
    Mouse(&'static str),
    DashboardEditor,
    DashboardEnabled,
    DashboardConfigPath,
    DashboardDefaultLocation,
    DashboardShowWhenEmpty,
    DashboardReduceWork,
    DashboardDiagnostics,
    LauncherHotkey,
    QuitHotkey(HotkeyFocus),
    HelpHotkey(HotkeyFocus),
    RecordingStopHotkey(HotkeyFocus),
    PasteSequences,
    PasteNextEnabled,
    PasteNextHotkey,
    PasteCancelEnabled,
    PasteCancelHotkey,
    PasteEscapeCancel,
    PasteKeepVisible,
    OmniCategories,
    Autocomplete,
    Exact,
    Fuzzy,
    FuzzyValue,
    Usage,
    UsageValue,
    Page,
    Grid,
    Rows,
    Columns,
    PluginOptOut,
    Respect,
    PreserveCommand,
    RequireConfirmDestructive,
    CalculationPadRememberSource,
    ClearQuery,
    HideWindow,
    ClipboardHideAfterApply,
    ClipboardWidth,
    ClipboardHeight,
    ClipboardNavigationWidth,
    ClipboardSplitRatio,
    ClipboardTemplateFilter,
    ClipboardPipelineFilter,
    ClipboardManagementSort,
    ClipboardManagementSortAscending,
    Toasts,
    Duration,
    DurationValue,
    Inline,
    ErrorToasts,
    DebugLogging,
    DisableTimerUpdates,
    TimerRefresh,
    JumpMode,
    JumpChord,
    JumpAlphabet,
    JumpReset,
    AlwaysOnTop,
    QueryScale,
    QueryScaleValue,
    ListScale,
    ListScaleValue,
    LauncherIcon,
    LauncherTitle,
    Theme,
    ThemeField(theme_settings::SearchTarget),
    OffscreenX,
    OffscreenY,
    FollowMouse,
    StaticPosition,
    StaticX,
    StaticY,
    StaticWidth,
    StaticHeight,
    ScreenshotDirectory,
    ScreenshotSaveFile,
    ScreenshotUseEditor,
    ScreenshotAutoSave,
    ColorPickerColor,
    CalculatorSaveOnEnter,
    StopwatchPrecision,
    StopwatchRefreshRate,
    DiffWrapText,
    DiffSyntaxHighlighting,
    DiffIgnoreWhitespace,
    DiffCaseSensitive,
    DiffPaneSplit,
    HistoryLimit,
    MkMacroEnabled,
    ShellOpenInWezTerm,
    BrowserTabsRecalculate,
    NetworkRefresh,
    NetworkUnit,
    VirtualTimeout,
    VirtualEnabled,
    VirtualExecutable,
    VirtualPath,
    VirtualTitle,
    VirtualClass,
    VirtualTarget,
    RadialScope,
    RadialDelay,
    RadialDiagnostics,
    RadialEnabled,
    RadialShared,
    RadialThreshold,
    RadialMenu,
    RadialInteraction,
    RadialSubmenu,
    RadialRestoreSubmenu,
    RadialSafety,
    RadialGlobalInputs,
    RadialInputScope,
    FileSearch(settings_file_search::Control),
    NoteSaveOnClose,
    NoteShowDetails,
    NoteMoreLimit,
    NotePanelWidth,
    NotePanelHeight,
    NoteConfirmDiscard,
    NoteAlwaysOverwrite,
    NoteImagesAsLinks,
    NoteRichMarkdown,
    NoteSplitView,
    NoteTaskLists,
    NoteInteractiveCheckboxes,
    NoteCollapsibleSections,
    NoteRememberCollapsedSections,
    NoteCallouts,
    NoteBacklinks,
    NoteAliases,
    NoteTemplates,
    NoteDefaultViewMode,
    NoteOutlineSidebar,
    NoteOutlineDefaultOpen,
    NoteMaxOutlineDepth,
    NoteExternalOpen,
}

impl Target {
    fn from_id(id: &str) -> Option<Self> {
        if let Some(field) = theme_settings::SearchTarget::from_id(id) {
            return Some(Self::ThemeField(field));
        }
        Some(match id {
            "mouse_gestures.enabled" => Self::Gesture(GestureTarget::Enabled),
            "mouse_gestures.debug_logging" => Self::Gesture(GestureTarget::DebugLogging),
            "mouse_gestures.show_trail" => Self::Gesture(GestureTarget::ShowTrail),
            "mouse_gestures.trail_color" => Self::Gesture(GestureTarget::TrailColor),
            "mouse_gestures.trail_width" => Self::Gesture(GestureTarget::TrailWidth),
            "mouse_gestures.trail_interval" => Self::Gesture(GestureTarget::TrailInterval),
            "mouse_gestures.recognition_interval" => Self::Gesture(GestureTarget::RecognitionInterval),
            "mouse_gestures.show_hint" => Self::Gesture(GestureTarget::ShowHint),
            "mouse_gestures.hint_offset_x" => Self::Gesture(GestureTarget::HintOffsetX),
            "mouse_gestures.hint_offset_y" => Self::Gesture(GestureTarget::HintOffsetY),
            "mouse_gestures.wheel_cycle_gate" => Self::Gesture(GestureTarget::WheelCycleGate),
            "mouse_gestures.cancel_behavior" => Self::Gesture(GestureTarget::CancelBehavior),
            "mouse_gestures.no_match_behavior" => Self::Gesture(GestureTarget::NoMatchBehavior),
            "mouse_gestures.ignore_window_titles" => Self::Gesture(GestureTarget::IgnoreWindowTitles),
            ids::DASHBOARD_CUSTOMIZE => Self::DashboardEditor,
            ids::DASHBOARD_ENABLED => Self::DashboardEnabled,
            ids::DASHBOARD_PATH => Self::DashboardConfigPath,
            ids::DASHBOARD_DEFAULT_LOCATION => Self::DashboardDefaultLocation,
            ids::DASHBOARD_SHOW_WHEN_EMPTY => Self::DashboardShowWhenEmpty,
            ids::DASHBOARD_REDUCE_WORK => Self::DashboardReduceWork,
            ids::DASHBOARD_DIAGNOSTICS => Self::DashboardDiagnostics,
            ids::LAUNCHER_THEME_SETTINGS => Self::Theme,
            ids::HOTKEY_LAUNCHER => Self::LauncherHotkey,
            ids::HOTKEY_QUIT_ENABLED => Self::QuitHotkey(HotkeyFocus::Enable),
            ids::HOTKEY_QUIT_VALUE => Self::QuitHotkey(HotkeyFocus::Chord),
            ids::HOTKEY_HELP_ENABLED => Self::HelpHotkey(HotkeyFocus::Enable),
            ids::HOTKEY_HELP_VALUE => Self::HelpHotkey(HotkeyFocus::Chord),
            ids::HOTKEY_RECORDING_STOP_ENABLED => Self::RecordingStopHotkey(HotkeyFocus::Enable),
            ids::HOTKEY_RECORDING_STOP_VALUE => Self::RecordingStopHotkey(HotkeyFocus::Chord),
            ids::SECTION_PASTE_SEQUENCES => Self::PasteSequences,
            ids::PASTE_NEXT_ENABLED => Self::PasteNextEnabled,
            ids::PASTE_NEXT_HOTKEY => Self::PasteNextHotkey,
            ids::PASTE_CANCEL_ENABLED => Self::PasteCancelEnabled,
            ids::PASTE_CANCEL_HOTKEY => Self::PasteCancelHotkey,
            ids::PASTE_ESCAPE_CANCEL => Self::PasteEscapeCancel,
            ids::PASTE_KEEP_VISIBLE => Self::PasteKeepVisible,
            "plugin.omni_search.included_categories" => Self::OmniCategories,
            ids::SEARCH_AUTOCOMPLETE => Self::Autocomplete,
            ids::SEARCH_MATCH_EXACT => Self::Exact,
            ids::SEARCH_FUZZY_WEIGHT => Self::Fuzzy,
            ids::SEARCH_FUZZY_WEIGHT_VALUE => Self::FuzzyValue,
            ids::SEARCH_USAGE_WEIGHT => Self::Usage,
            ids::SEARCH_USAGE_WEIGHT_VALUE => Self::UsageValue,
            "search.page_jump" => Self::Page,
            ids::SEARCH_GRID_LAYOUT => Self::Grid,
            "search.grid_rows" => Self::Rows,
            "search.plugin_opt_out" => Self::PluginOptOut,
            "search.grid_columns" => Self::Columns,
            ids::SEARCH_RESPECT_PLUGIN_CAPABILITY => Self::Respect,
            ids::ACTIONS_PRESERVE_COMMAND => Self::PreserveCommand,
            ids::ACTIONS_CONFIRM_DESTRUCTIVE => Self::RequireConfirmDestructive,
            ids::CALCULATION_PAD_REMEMBER_SOURCE => Self::CalculationPadRememberSource,
            ids::ACTIONS_CLEAR_QUERY => Self::ClearQuery,
            ids::ACTIONS_HIDE_AFTER_RUN => Self::HideWindow,
            "plugin.clipboard_modify.hide_after_apply" => Self::ClipboardHideAfterApply,
            "plugin.clipboard_modify.dialog_width" => Self::ClipboardWidth,
            "plugin.clipboard_modify.dialog_height" => Self::ClipboardHeight,
            "plugin.clipboard_modify.navigation_width" => Self::ClipboardNavigationWidth,
            "plugin.clipboard_modify.source_preview_split" => Self::ClipboardSplitRatio,
            "plugin.clipboard_modify.template_filter" => Self::ClipboardTemplateFilter,
            "plugin.clipboard_modify.pipeline_filter" => Self::ClipboardPipelineFilter,
            "plugin.clipboard_modify.management_sort" => Self::ClipboardManagementSort,
            "plugin.clipboard_modify.management_sort_ascending" => Self::ClipboardManagementSortAscending,
            ids::FEEDBACK_TOASTS => Self::Toasts,
            ids::FEEDBACK_TOAST_DURATION => Self::Duration,
            ids::FEEDBACK_TOAST_DURATION_VALUE => Self::DurationValue,
            ids::FEEDBACK_INLINE_ERRORS => Self::Inline,
            ids::FEEDBACK_ERROR_TOASTS => Self::ErrorToasts,
            ids::FEEDBACK_DEBUG_LOGGING => Self::DebugLogging,
            ids::FEEDBACK_DISABLE_TIMER_UPDATES => Self::DisableTimerUpdates,
            "feedback.timer_refresh" => Self::TimerRefresh,
            "launcher.experimental_jump_mode" => Self::JumpMode,
            "launcher.jump_activation_chord" => Self::JumpChord,
            "launcher.jump_hint_alphabet" => Self::JumpAlphabet,
            "launcher.jump_reset" => Self::JumpReset,
            ids::LAUNCHER_ALWAYS_ON_TOP => Self::AlwaysOnTop,
            ids::LAUNCHER_QUERY_SCALE => Self::QueryScale,
            ids::LAUNCHER_QUERY_SCALE_VALUE => Self::QueryScaleValue,
            ids::LAUNCHER_LIST_SCALE => Self::ListScale,
            ids::LAUNCHER_LIST_SCALE_VALUE => Self::ListScaleValue,
            ids::LAUNCHER_SHOW_ICON => Self::LauncherIcon,
            ids::LAUNCHER_SHOW_TITLE => Self::LauncherTitle,
            ids::LAUNCHER_FOLLOW_MOUSE => Self::FollowMouse,
            "launcher.offscreen_x" => Self::OffscreenX,
            "launcher.offscreen_y" => Self::OffscreenY,
            ids::LAUNCHER_STATIC_POSITION => Self::StaticPosition,
            "launcher.static_x" => Self::StaticX,
            "launcher.static_y" => Self::StaticY,
            "launcher.static_width" => Self::StaticWidth,
            "launcher.static_height" => Self::StaticHeight,
            "plugin.screenshot.directory" => Self::ScreenshotDirectory,
            "plugin.screenshot.save_file" => Self::ScreenshotSaveFile,
            "plugin.screenshot.use_editor" => Self::ScreenshotUseEditor,
            "plugin.screenshot.auto_save" => Self::ScreenshotAutoSave,
            "plugin.color_picker.color" => Self::ColorPickerColor,
            "plugin.calculator.save_on_enter" => Self::CalculatorSaveOnEnter,
            "plugin.stopwatch.precision" => Self::StopwatchPrecision,
            "plugin.stopwatch.refresh_rate" => Self::StopwatchRefreshRate,
            "plugin.diff.wrap_text" => Self::DiffWrapText,
            "plugin.diff.syntax_highlighting" => Self::DiffSyntaxHighlighting,
            "plugin.diff.ignore_whitespace" => Self::DiffIgnoreWhitespace,
            "plugin.diff.case_sensitive" => Self::DiffCaseSensitive,
            "plugin.diff.pane_split" => Self::DiffPaneSplit,
            "plugin.history.max_entries" => Self::HistoryLimit,
            "plugin.mkmacro.enabled" => Self::MkMacroEnabled,
            "plugin.shell.open_in_wezterm" => Self::ShellOpenInWezTerm,
            "plugin.browser_tabs.recalculate_each_query" => Self::BrowserTabsRecalculate,
            "plugin.network.refresh_rate" => Self::NetworkRefresh,
            "plugin.network.units" => Self::NetworkUnit,
            "plugin.virtual_desktop.launch_timeout" => Self::VirtualTimeout,
            "plugin.virtual_desktop.rule.enabled" => Self::VirtualEnabled,
            "plugin.virtual_desktop.rule.executable" => Self::VirtualExecutable,
            "plugin.virtual_desktop.rule.process_path" => Self::VirtualPath,
            "plugin.virtual_desktop.rule.window_title" => Self::VirtualTitle,
            "plugin.virtual_desktop.rule.window_class" => Self::VirtualClass,
            "plugin.virtual_desktop.rule.target_desktop" => Self::VirtualTarget,
            "radial.tooltip_scope" => Self::RadialScope,
            "radial.tooltip_delay" => Self::RadialDelay,
            "radial.expected_layout_diagnostics" => Self::RadialDiagnostics,
            "radial.enabled" => Self::RadialEnabled,
            "radial.shared_tap_hold" => Self::RadialShared,
            "radial.hold_threshold" => Self::RadialThreshold,
            "radial.default_menu" => Self::RadialMenu,
            "radial.default_interaction" => Self::RadialInteraction,
            "radial.default_submenu_presentation" => Self::RadialSubmenu,
            "radial.restore_submenu_presentation" => Self::RadialRestoreSubmenu,
            "radial.safety_policy" => Self::RadialSafety,
            "radial.global_item_inputs" => Self::RadialGlobalInputs,
            "radial.default_item_input_scope" => Self::RadialInputScope,
            id if id.starts_with("plugin.file_search.") => Self::FileSearch(settings_file_search::Control::from_id(id)?),
            "notes.save_on_close" => Self::NoteSaveOnClose,
            "notes.show_details" => Self::NoteShowDetails,
            "notes.preview_limit" => Self::NoteMoreLimit,
            "notes.panel_width" => Self::NotePanelWidth,
            "notes.panel_height" => Self::NotePanelHeight,
            "notes.confirm_discard" => Self::NoteConfirmDiscard,
            "notes.always_overwrite" => Self::NoteAlwaysOverwrite,
            "notes.images_as_links" => Self::NoteImagesAsLinks,
            "notes.markdown" => Self::NoteRichMarkdown,
            "notes.split_view" => Self::NoteSplitView,
            "notes.task_lists" => Self::NoteTaskLists,
            "notes.interactive_checkboxes" => Self::NoteInteractiveCheckboxes,
            "notes.collapsible_sections" => Self::NoteCollapsibleSections,
            "notes.collapsed_sections_persist" => Self::NoteRememberCollapsedSections,
            "notes.callouts" => Self::NoteCallouts,
            "notes.backlinks" => Self::NoteBacklinks,
            "notes.aliases" => Self::NoteAliases,
            "notes.templates" => Self::NoteTemplates,
            "notes.default_view_mode" => Self::NoteDefaultViewMode,
            "notes.outline_sidebar" => Self::NoteOutlineSidebar,
            "notes.outline_default_open" => Self::NoteOutlineDefaultOpen,
            "notes.max_outline_depth" => Self::NoteMaxOutlineDepth,
            "plugin.notes.external_open" => Self::NoteExternalOpen,
            _ if id.starts_with("mouse.") => Self::Mouse(mouse_settings::control_id(id)?),
            _ => return None,
        })
    }
    fn search_section(self) -> bool {
        matches!(
            self,
            Self::Autocomplete
                | Self::Exact
                | Self::Fuzzy
                | Self::FuzzyValue
                | Self::Usage
                | Self::UsageValue
                | Self::Page
                | Self::Grid
                | Self::Rows
                | Self::PluginOptOut
                | Self::Columns
                | Self::Respect
        )
    }

    pub(super) fn main_section(self) -> Option<MainSection> {
        match self {
            Self::Gesture(_) => None,
            Self::DashboardEditor | Self::DashboardEnabled | Self::DashboardConfigPath | Self::DashboardDefaultLocation | Self::DashboardShowWhenEmpty | Self::DashboardReduceWork | Self::DashboardDiagnostics => Some(MainSection::Dashboard),
            Self::Mouse(_) => Some(MainSection::Mouse),
            Self::ScreenshotDirectory | Self::ScreenshotSaveFile | Self::ScreenshotUseEditor | Self::ScreenshotAutoSave => Some(MainSection::Screenshot),
            Self::ColorPickerColor => Some(MainSection::ColorPicker),
            Self::CalculatorSaveOnEnter => Some(MainSection::Calculator),
            Self::StopwatchPrecision | Self::StopwatchRefreshRate => Some(MainSection::Stopwatch),
            Self::DiffWrapText | Self::DiffSyntaxHighlighting | Self::DiffIgnoreWhitespace
            | Self::DiffCaseSensitive | Self::DiffPaneSplit => Some(MainSection::Diff),
            Self::HistoryLimit => Some(MainSection::History),
            Self::MkMacroEnabled => Some(MainSection::MkMacro),
            Self::ShellOpenInWezTerm => Some(MainSection::Shell),
            Self::BrowserTabsRecalculate => Some(MainSection::BrowserTabs),
            Self::NetworkRefresh | Self::NetworkUnit => Some(MainSection::Network),
            Self::VirtualTimeout | Self::VirtualEnabled | Self::VirtualExecutable | Self::VirtualPath | Self::VirtualTitle | Self::VirtualClass | Self::VirtualTarget => Some(MainSection::VirtualDesktop),
            Self::RadialScope | Self::RadialDelay | Self::RadialDiagnostics | Self::RadialEnabled
            | Self::RadialShared | Self::RadialThreshold | Self::RadialMenu | Self::RadialInteraction
            | Self::RadialSubmenu | Self::RadialRestoreSubmenu | Self::RadialSafety | Self::RadialGlobalInputs | Self::RadialInputScope => Some(MainSection::Radial),
            Self::FileSearch(_) => Some(MainSection::FileSearch),
            Self::ClipboardHideAfterApply | Self::ClipboardWidth | Self::ClipboardHeight | Self::ClipboardNavigationWidth
            | Self::ClipboardSplitRatio | Self::ClipboardTemplateFilter | Self::ClipboardPipelineFilter
            | Self::ClipboardManagementSort | Self::ClipboardManagementSortAscending => Some(MainSection::ClipboardModify),
            Self::NoteSaveOnClose | Self::NoteShowDetails | Self::NoteMoreLimit | Self::NotePanelWidth
            | Self::NotePanelHeight | Self::NoteConfirmDiscard | Self::NoteAlwaysOverwrite
            | Self::NoteImagesAsLinks | Self::NoteRichMarkdown | Self::NoteSplitView
            | Self::NoteTaskLists | Self::NoteInteractiveCheckboxes | Self::NoteCollapsibleSections
            | Self::NoteRememberCollapsedSections | Self::NoteCallouts
            | Self::NoteBacklinks | Self::NoteAliases | Self::NoteTemplates | Self::NoteDefaultViewMode
            | Self::NoteOutlineSidebar | Self::NoteOutlineDefaultOpen | Self::NoteMaxOutlineDepth | Self::NoteExternalOpen => Some(MainSection::Notes),
            Self::LauncherHotkey | Self::QuitHotkey(_) | Self::HelpHotkey(_) | Self::RecordingStopHotkey(_) => Some(MainSection::Hotkeys),
            Self::PasteSequences | Self::PasteNextEnabled | Self::PasteNextHotkey
            | Self::PasteCancelEnabled | Self::PasteCancelHotkey | Self::PasteEscapeCancel
            | Self::PasteKeepVisible => Some(MainSection::PasteSequences),
            Self::OmniCategories => Some(MainSection::Omni),
            Self::Theme | Self::ThemeField(_) | Self::JumpMode | Self::JumpChord | Self::JumpAlphabet | Self::JumpReset | Self::AlwaysOnTop | Self::LauncherIcon | Self::LauncherTitle
            | Self::OffscreenX | Self::OffscreenY | Self::FollowMouse | Self::StaticPosition | Self::StaticX | Self::StaticY
            | Self::StaticWidth | Self::StaticHeight | Self::QueryScale | Self::QueryScaleValue
            | Self::ListScale | Self::ListScaleValue => Some(MainSection::LauncherWindow),
            target if target.search_section() => Some(MainSection::SearchResults),
            _ => Some(MainSection::ActionsFeedback),
        }
    }

    fn dashboard_field(self) -> Option<multi_launcher::settings::ScopedSetting> {
        use multi_launcher::settings::ScopedSetting as Field;
        Some(match self {
            Self::DashboardEnabled => Field::DashboardEnabled,
            Self::DashboardConfigPath => Field::DashboardConfigPath,
            Self::DashboardDefaultLocation => Field::DashboardDefaultLocation,
            Self::DashboardShowWhenEmpty => Field::DashboardShowWhenEmpty,
            Self::DashboardReduceWork => Field::ReduceDashboardWorkWhenUnfocused,
            Self::DashboardDiagnostics => Field::ShowDashboardDiagnostics,
            _ => return None,
        })
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<String> {
    let Ok(Command::Dialog(DialogCommand::SettingsSearch { query: term })) = parse_action(action)
    else {
        return None;
    };
    let plugin = multi_launcher::plugins::settings::SettingsPlugin;
    if !search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .into_iter()
    .any(|(name, candidate)| name == "settings" && candidate == *action)
    {
        return None;
    }
    Some(term)
}

fn navigation_receipt_current(
    issued: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    issued_epoch: u64,
    current_epoch: u64,
    issued_query: &str,
    current_query: &str,
) -> bool {
    issued.is_current()
        && issued.matches(current)
        && issued_epoch == current_epoch
        && issued_query == current_query
}

#[derive(Default)]
struct DeliverySerial(u64);

impl DeliverySerial {
    fn issue(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1).max(1);
        self.0
    }

    fn is_current(&self, serial: u64) -> bool {
        serial != 0 && self.0 == serial
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SearchAvailability {
    Busy,
    Enabled,
    MalformedNoteOptions,
    PluginRequiresEnabled,
    RevealEnabled,
}

impl SearchAvailability {
    fn navigable(self) -> bool {
        matches!(self, Self::Enabled | Self::RevealEnabled)
    }

    fn disabled_reason(self) -> Option<&'static str> {
        match self {
            Self::Enabled | Self::Busy => None,
            Self::MalformedNoteOptions => Some("Stored Notes options are malformed; edit the stored value before changing this option. The original value is preserved."),
            Self::PluginRequiresEnabled | Self::RevealEnabled => None,
        }
    }
}

// Main Settings uses static seed IDs. Bind them to the installed catalog before
// resolving a prerequisite, and never infer membership from a missing editor.
fn disabled_plugin_prerequisite(
    catalog: &SettingsCatalog,
    source: &SettingsCatalogEntry,
    enabled: Option<&HashSet<String>>,
    available: impl FnOnce(&BuiltinPluginEditorControl) -> bool,
) -> Option<BuiltinPluginEditorControl> {
    use multi_launcher::plugin::PluginCatalogOrigin::Builtin;
    use multi_launcher::settings_editor::catalog::{PluginEditorControlKind, SettingsSection};
    let current = catalog.entry(source.id.as_str())?;
    let SettingsOwner::Plugin { name, origin: Builtin, epoch: Some(epoch) } = &current.owner else { return None; };
    if enabled?.contains(name) { return None; }
    match &source.section {
        SettingsSection::Plugin { name: owner, origin: Builtin, epoch: None } if owner == name
            && matches!(&source.owner, SettingsOwner::Plugin { name: seed, origin: Builtin, epoch: None } if seed == name) => {}
        SettingsSection::PluginEditor if current.owner == source.owner
            && SettingsCatalog::plugin_editor_control(current)
                .is_some_and(|control| matches!(control.kind, PluginEditorControlKind::Capability(_))) => {}
        _ => return None,
    }
    let entry = catalog.entry(&format!("plugin_editor.builtin.{name}.{epoch}.enabled"))?;
    if entry.owner != current.owner || !entry.availability.is_available() { return None; }
    let target = SettingsCatalog::plugin_editor_control(entry)?;
    (target.kind == PluginEditorControlKind::Enabled && available(&target)).then_some(target)
}

fn reveal_prerequisite(
    root: &RootWindow, catalog: &SettingsCatalog, entry: &SettingsCatalogEntry, cx: &App,
) -> Option<BuiltinPluginEditorControl> {
    if root.plugin_membership_pending.is_some() || root.settings_footer.busy()
        || root.plugin_editor.as_ref().is_some_and(|editor| {
            let editor = editor.read(cx);
            editor.rehosting() || editor.host_operation_pending()
        })
    { return None; }
    disabled_plugin_prerequisite(catalog, entry, root.enabled_plugins.as_ref(),
        |target| plugin_editor::exact_target_available(root, target))
}

fn search_result_availability(target: Target, enabled: bool, note_options_malformed: bool) -> Option<SearchAvailability> {
    if enabled { Some(SearchAvailability::Enabled) }
    else if target == Target::NoteExternalOpen && note_options_malformed { Some(SearchAvailability::MalformedNoteOptions) }
    else { None }
}

// Matches MAX_VISIBLE_SETTINGS_SEARCH_RESULTS in the stock Settings renderer.
const PAGE_SIZE: usize = 8;
// Several catalog entries can resolve to the same typed destination. Keep the
// first matching entry's identity, including when a prerequisite disables it.
type SearchRow = (SearchTarget, SettingsControlId, SearchAvailability);

fn result_context(entry: &SettingsCatalogEntry, availability: SearchAvailability) -> Vec<(&'static str, String)> {
    let owner = match &entry.owner {
        SettingsOwner::Application => "Application",
        SettingsOwner::Plugin { name, .. } => name.as_str(),
        SettingsOwner::Theme => "Theme",
        SettingsOwner::Mouse => "Mouse",
        SettingsOwner::BrightnessDialog => "Brightness",
    };
    let mut lines = vec![
        ("breadcrumb", format!("{owner} · {}", entry.breadcrumb.join(" › "))),
        ("help", entry.help.clone()),
    ];
    if !entry.synonyms.is_empty() {
        lines.push(("synonyms", format!("Also: {}", entry.synonyms.join(", "))));
    }
    let reason = match availability {
        SearchAvailability::RevealEnabled => Some(format!("Select to reveal Enable {owner} in Plugin Settings. It remains disabled.")),
        SearchAvailability::PluginRequiresEnabled => Some(format!("Enable {owner} in Plugin Settings first")),
        SearchAvailability::MalformedNoteOptions => availability.disabled_reason().map(str::to_owned),
        SearchAvailability::Enabled | SearchAvailability::Busy => match &entry.availability {
            SettingsAvailability::Conditional { prerequisite } => Some(prerequisite.clone()),
            _ => None,
        },
    };
    if let Some(reason) = reason { lines.push(("availability", reason)); }
    lines
}

fn result_row(entry: &SettingsCatalogEntry, availability: SearchAvailability, button: AnyElement) -> Div {
    let id = entry.id.as_str();
    let context = result_context(entry, availability).into_iter().map(|(part, text)| {
        Label::new(text).id(format!("settings-result-{id}-{part}"))
            .text_size(px(12.)).whitespace_normal()
    });
    div().flex().flex_wrap().items_start().gap_1().w_full().min_w_0().flex_shrink_0()
        .child(button)
        .child(div().flex().flex_col().flex_grow(1.).w(px(210.)).max_w_full().min_w_0().children(context))
}

#[derive(Default)]
struct ResultPages {
    suspended: bool,
    epoch: u64,
    generation: u64,
    page: usize,
    rows: Vec<SearchRow>,
    selected: Option<SearchTarget>,
}

impl ResultPages {
    fn retained_busy_row(&self, epoch: u64, id: &SettingsControlId, busy: bool) -> Option<SearchAvailability> {
        (busy && self.epoch == epoch && self.rows.iter().any(|(_, existing, state)| {
            existing == id && matches!(state, SearchAvailability::Enabled | SearchAvailability::Busy)
        })).then_some(SearchAvailability::Busy)
    }

    fn page_destination(&self, next: bool) -> Option<usize> {
        if self.suspended { return None; }
        let destination = if next { self.page + 1 } else { self.page.checked_sub(1)? };
        (destination < self.count()).then_some(destination)
    }

    fn count(&self) -> usize { self.rows.len().div_ceil(PAGE_SIZE) }

    fn visible(&self) -> &[SearchRow] {
        let start = self.page * PAGE_SIZE;
        &self.rows[start..(start + PAGE_SIZE).min(self.rows.len())]
    }

    fn select_page(&mut self, page: usize) {
        self.generation = self.generation.wrapping_add(1);
        self.page = page.min(self.count().saturating_sub(1));
        let rows = self.visible();
        self.selected = rows.iter().find(|row| row.2 == SearchAvailability::Enabled)
            .or_else(|| rows.iter().find(|row| row.2.navigable()))
            .or_else(|| rows.first()).map(|row| row.0.clone());
    }

    fn sync_host(&mut self, epoch: u64, rows: Option<Vec<SearchRow>>) -> bool {
        // Losing foreground authority is not an empty catalog. Retire painted
        // callbacks on both edges while keeping the page for revalidation.
        let changed = self.suspended != rows.is_none();
        self.suspended = rows.is_none();
        if changed { self.generation = self.generation.wrapping_add(1); }
        rows.is_some_and(|rows| self.sync(epoch, rows)) || changed
    }

    fn sync(&mut self, epoch: u64, rows: Vec<SearchRow>) -> bool {
        if self.epoch == epoch && self.rows == rows { return false; }
        // A save can change availability without changing the search. Keep
        // Enter tied to the selected catalog entry, even while it is busy.
        let selected = self.visible().iter().find(|row| {
            self.epoch == epoch && self.selected.as_ref() == Some(&row.0)
        }).map(|row| (row.0.clone(), row.1.clone()));
        let page = if self.epoch == epoch { self.page } else { 0 };
        self.epoch = epoch;
        self.rows = rows;
        self.select_page(page);
        if let Some((target, id)) = selected
            && self.visible().iter().any(|row| row.0 == target && row.1 == id)
        {
            self.selected = Some(target);
        }
        true
    }

    fn current(&self, generation: u64, epoch: u64, rows: &[SearchRow]) -> bool {
        !self.suspended && self.generation == generation && self.epoch == epoch && self.rows == rows
    }

    fn enabled(&self, target: &SearchTarget) -> bool {
        !self.suspended && self.visible().iter().any(|row| &row.0 == target && row.2.navigable())
    }

    fn jump_target(&self, epoch: u64, generation: u64, row: usize) -> Option<&SearchTarget> {
        if self.suspended || epoch != self.epoch || generation != self.generation { return None; }
        let (target, _, availability) = self.visible().get(row)?;
        availability.navigable().then_some(target)
    }
}

pub(super) struct SettingsNavigation {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    frame_mount: floating_workspace::MountIdentity,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    input: Entity<InputState>,
    _sub: Subscription,
    _watchers: Vec<Subscription>,
    query_epoch: u64,
    delivery_serial: DeliverySerial,
    enter_latched: bool,
    focus: FocusHandle,
    results_focus: HashMap<SearchTarget, FocusHandle>,
    page_focus: [FocusHandle; 2],
    last_reveal: Option<(WindowId, u64, FocusHandle)>,
    pages: ResultPages,
    catalog: SettingsCatalog,
    plugin_catalog: std::cell::OnceCell<SettingsCatalog>,
}
fn search_escape_clears(owns_focus: bool, query: &str) -> bool {
    owns_focus && !query.trim().is_empty()
}

impl SettingsNavigation {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        frame_mount: floating_workspace::MountIdentity,
        search: Option<Entity<settings_search::SearchSettings>>,
        actions: Option<Entity<settings_actions::ActionsSettings>>,
        hotkey: Option<Entity<settings_hotkey::SettingsHotkey>>,
        omni: Option<Entity<settings_omni::SettingsOmni>>,
        screenshot: Option<Entity<settings_screenshot::ScreenshotSettings>>,
        color_picker: Option<Entity<settings_color_picker::ColorPickerSettings>>,
        calculator: Option<Entity<settings_calculator::CalculatorSettings>>,
        stopwatch: Option<Entity<settings_stopwatch::StopwatchSettings>>,
        diff: Option<Entity<settings_diff::DiffSettings>>,
        history: Option<Entity<settings_history::HistorySettings>>,
        mkmacro: Option<Entity<settings_mkmacro::MkMacroSettings>>,
        shell: Option<Entity<settings_shell::ShellSettings>>,
        dashboard: Option<Entity<settings_dashboard::DashboardSettingsView>>,
        browser_tabs: Option<Entity<settings_browser_tabs::BrowserTabsSettings>>,
        radial: Option<Entity<settings_radial::RadialSettings>>,
        file_search: Option<Entity<settings_file_search::FileSearchSection>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings…"));
        let sub = cx.subscribe(&input, |view: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.query_epoch = view.query_epoch.wrapping_add(1);
                cx.notify();
            }
        });
        let mut watchers = Vec::new();
        if let Some(search) = search {
            watchers.push(cx.observe(&search, |_: &mut Self, _, cx| cx.notify()));
        }
        if let Some(actions) = actions {
            watchers.push(cx.observe(&actions, |_: &mut Self, _, cx| cx.notify()));
        }
        if let Some(hotkey) = hotkey {
            watchers.push(cx.observe(&hotkey, |_: &mut Self, _, cx| cx.notify()));
        }
        if let Some(omni) = omni { watchers.push(cx.observe(&omni, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(screenshot) = screenshot { watchers.push(cx.observe(&screenshot, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(color_picker) = color_picker { watchers.push(cx.observe(&color_picker, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(calculator) = calculator { watchers.push(cx.observe(&calculator, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(stopwatch) = stopwatch { watchers.push(cx.observe(&stopwatch, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(diff) = diff { watchers.push(cx.observe(&diff, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(history) = history { watchers.push(cx.observe(&history, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(mkmacro) = mkmacro { watchers.push(cx.observe(&mkmacro, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(shell) = shell { watchers.push(cx.observe(&shell, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(dashboard) = dashboard { watchers.push(cx.observe(&dashboard, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(browser_tabs) = browser_tabs { watchers.push(cx.observe(&browser_tabs, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(radial) = radial { watchers.push(cx.observe(&radial, |_: &mut Self, _, cx| cx.notify())); }
        if let Some(file_search) = file_search { watchers.push(cx.observe(&file_search, |_: &mut Self, _, cx| cx.notify())); }
        Self {
            root,
            host,
            frame_mount,
            owner,
            mount,
            input,
            _sub: sub,
            _watchers: watchers,
            query_epoch: 0,
            delivery_serial: DeliverySerial::default(),
            enter_latched: false,
            focus: cx.focus_handle(),
            results_focus: HashMap::new(),
            page_focus: std::array::from_fn(|_| cx.focus_handle()),
            last_reveal: None,
            pages: ResultPages::default(),
            catalog: SettingsCatalog::default(),
            plugin_catalog: std::cell::OnceCell::new(),
        }
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    pub(super) fn native_transfer_control(&self, cx: &App) -> settings_host::InputControl {
        settings_host::InputControl {
            slot: settings_host::InputSlot::Navigation,
            input: self.input.clone(),
            readonly: self.input.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn stage_native_transfer_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> settings_host::InputControl {
        let value = self.input.read(cx).value().to_string();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Search settings…");
            input.set_value(value, window, cx);
            input.set_readonly(true, cx);
            input
        });
        settings_host::InputControl {
            slot: settings_host::InputSlot::Navigation,
            input,
            readonly: self.input.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn install_native_transfer_control(
        &mut self,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        // Preserve the retained page, but retire clicks painted by the previous host.
        self.pages.generation = self.pages.generation.wrapping_add(1);
        self.delivery_serial.issue();
        self.input = input;
        self._sub = cx.subscribe(&self.input, |view: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.query_epoch = view.query_epoch.wrapping_add(1);
                cx.notify();
            }
        });
    }

    pub(super) fn set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mount.is_current() {
            return;
        }
        self.query_epoch = self.query_epoch.wrapping_add(1);
        self.input
            .update(cx, |input, cx| input.set_value(query, window, cx));
        self.input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    pub(super) fn query_snapshot(&self, cx: &App) -> (u64, String) {
        (self.query_epoch, self.input.read(cx).value().to_string())
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.input.focus_handle(cx).is_focused(window)
            || self.results_focus.values().any(|focus| focus.is_focused(window))
            || self.page_focus.iter().any(|focus| focus.is_focused(window))
    }
    pub(super) fn filter_focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
    pub(super) fn focus_filter(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.focus_handle(cx).focus(window, cx);
    }
    pub(super) fn filter_composing(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window) && self.input.read(cx).has_active_composition()
    }
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !search_escape_clears(self.owns_focus(window, cx), self.input.read(cx).value().as_str()) {
            return false;
        }
        self.query_epoch = self.query_epoch.wrapping_add(1);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        // Stock releases the edit on Escape. Keep the next Escape in Settings
        // without sending unprompted typing to either search field.
        self.focus.focus(window, cx);
        cx.notify();
        true
    }
    pub(super) fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query_epoch = self.query_epoch.wrapping_add(1);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }
    pub(super) fn release_enter(&mut self) {
        self.enter_latched = false;
    }
    fn sync_pages(&mut self, cx: &App) {
        let rows = self.matches(cx);
        if self.pages.sync_host(self.query_epoch, rows) {
            self.delivery_serial.issue();
        }
    }

    // Use the existing outer Settings viewport. Only reveal on a focus change,
    // so scrolling away from the focused result remains possible.
    fn reveal_search_focus(&mut self, window: &Window, cx: &Context<Self>) -> Option<FocusHandle> {
        let focus = window.focused(cx).filter(|focus| self.owns_focus(window, cx)
            && !self.pages.suspended && *focus != self.focus);
        let next = focus.clone().map(|focus| (window.window_handle().window_id(), self.pages.generation, focus));
        if self.last_reveal == next { return None; }
        self.last_reveal = next;
        focus
    }

    fn reveal_row(&self, row: Div, focus: Option<&FocusHandle>, cx: &Context<Self>) -> Div {
        let Some(focus) = focus.cloned() else { return row; };
        let nav = cx.weak_entity();
        let generation = self.pages.generation;
        let epoch = self.query_epoch;
        row.on_children_prepainted(move |bounds, window, _| {
            let Some(bounds) = bounds.into_iter().reduce(|a, b| a.union(&b)) else { return; };
            let nav = nav.clone();
            let focus = focus.clone();
            window.on_next_frame(move |window, app| {
                if !focus.is_focused(window) || !window.is_window_active() || window.has_active_dialog(app)
                    || window.has_active_prompt()
                { return; }
                let Some(nav) = nav.upgrade() else { return; };
                let view = nav.read(app);
                if view.pages.generation != generation || view.query_epoch != epoch || !view.mount.is_current()
                { return; }
                let Some(root) = view.root.upgrade() else { return; };
                let root = root.read(app);
                if root.settings_editor.showing_theme() || !root.settings_editor.is_current(view.frame_mount)
                    || !root.settings_editor.shell_receipt().is_some_and(|shell|
                        root.settings_shell_host_current(&shell, window.window_handle().window_id(), app))
                { return; }
                let scroll = &root.settings_panel_scroll;
                let offset = scroll.offset();
                let y = reveal_control_offset(scroll.bounds(), bounds, offset.y, scroll.max_offset().y);
                if y != offset.y {
                    scroll.set_offset(point(offset.x, y));
                    window.refresh();
                }
            });
        })
    }

    fn page_button(&self, next: bool, jump: Option<&settings_editor::jump::PanelJump>, cx: &mut Context<Self>) -> AnyElement {
        let generation = self.pages.generation;
        let destination = self.pages.page_destination(next);
        let disabled = destination.is_none();
        let focus = self.page_focus[next as usize].clone();
        let (epoch, query) = self.query_snapshot(cx);
        let issued = self.mount.clone();
        let button = Button::new(if next { "settings-next-results" } else { "settings-previous-results" })
            .track_focus(&focus).tab_stop(!disabled)
            .small().label(if next { "Next results" } else { "Previous results" }).disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if disabled || !window.is_window_active() || window.has_active_dialog(cx)
                    || window.has_active_prompt() || !navigation_receipt_current(&issued, &view.mount,
                        epoch, view.query_epoch, &query, view.input.read(cx).value().as_str())
                    || view.matches(cx).is_none_or(|rows| !view.pages.current(generation, epoch, &rows)) { return; }
                let Some(root) = view.root.upgrade() else { return; };
                let root = root.read(cx);
                if root.restart_admission.is_fenced() || !root.settings_interaction_current(window, cx)
                    || root.settings_navigation.as_ref().is_none_or(|nav| nav.entity_id() != cx.entity_id())
                    || root.capture_settings_operation(cx.entity_id(), issued.clone(), epoch,
                        window.window_handle().window_id(), cx).is_none() { return; }
                let Some(destination) = destination.filter(|page| view.pages.page_destination(next) == Some(*page)) else { return; };
                view.pages.select_page(destination);
                view.delivery_serial.issue();
                view.focus_filter(window, cx);
                cx.notify();
            }));
        if let Some(jump) = jump.filter(|_| !disabled) {
            jump.wrap(button, settings_editor::jump::Role::SearchPage { epoch, generation, next }, focus, cx)
        } else { button.into_any_element() }
    }

    fn submit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.input.focus_handle(cx).is_focused(window) {
            return false;
        }
        if self.enter_latched {
            return true;
        }
        self.enter_latched = true;
        let _ = self
            .root
            .update(cx, |root, _| root.pane_enter_latched = true);
        self.sync_pages(cx);
        let Some(target) = self.pages.selected.clone().filter(|target| self.pages.enabled(target)) else {
            return true;
        };
        let root = self.root.clone();
        let Some(root_entity) = root.upgrade() else {
            return true;
        };
        let Some(receipt) = root_entity.read(cx).capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            self.query_epoch,
            window.window_handle().window_id(),
            cx,
        ) else {
            return true;
        };
        if !receipt.host_current(
            &self.host,
            cx.entity_id(),
            &self.mount,
            self.query_epoch,
            window.window_handle().window_id(),
        ) {
            return true;
        }
        let frame_mount = self.frame_mount;
        let weak = cx.entity().downgrade();
        let issued = self.mount.clone();
        let epoch = self.query_epoch;
        let query = self.input.read(cx).value().to_string();
        let focus = self.input.focus_handle(cx);
        let destination = issued_destination(root_entity.read(cx), &target, cx);
        let serial = self.delivery_serial.issue();
        let generation = self.pages.generation;
        window.on_next_frame(move |window, app| {
            navigate(root, weak, receipt, frame_mount, issued, epoch, generation, serial, query, target, destination, focus, window, app)
        });
        true
    }

    fn matches(&self, cx: &App) -> Option<Vec<SearchRow>> {
        let root = self.root.upgrade()?;
        self.matches_for(root.read(cx), cx)
    }

    pub(super) fn jump_page_current(
        &self, root: &RootWindow, epoch: u64, generation: u64, next: bool, focus: &FocusHandle, cx: &App,
    ) -> bool {
        self.query_epoch == epoch && self.mount.is_current()
            && &self.page_focus[next as usize] == focus && self.pages.page_destination(next).is_some()
            && self.matches_for(root, cx).is_some_and(|rows| self.pages.current(generation, epoch, &rows))
    }

    // The Jump controller already holds the root update. Validate against that
    // owner, including catalog changes that have not painted a new page yet.
    pub(super) fn jump_result_current(
        &self, root: &RootWindow, epoch: u64, generation: u64, row: usize, focus: &FocusHandle, cx: &App,
    ) -> bool {
        self.query_epoch == epoch && self.mount.is_current()
            && self.pages.jump_target(epoch, generation, row)
                .is_some_and(|target| self.results_focus.get(target) == Some(focus))
            && self.matches_for(root, cx).as_ref() == Some(&self.pages.rows)
    }

    fn matches_for(&self, root: &RootWindow, cx: &App) -> Option<Vec<SearchRow>> {
        if !root.settings_editor.is_current(self.frame_mount)
            || root.settings_editor.shell_receipt().is_none_or(|shell| {
                !root.settings_shell_host_current(&shell, shell.window, cx)
            })
        {
            return None;
        }
        Some(self.catalog_rows(root, cx))
    }

    fn catalog_rows(&self, root: &RootWindow, cx: &App) -> Vec<SearchRow> {
        let query = self.input.read(cx).value();
        let note_options_malformed = root.settings_actions.as_ref().is_some_and(|view| {
            view.read(cx).note_external_open_is_malformed()
        });
        let mut seen = HashSet::new();
        let catalog = self.plugin_catalog.get_or_init(|| {
            SettingsCatalog::for_installed_builtins(root.search_catalog.providers.plugins())
        });
        let mut matches: Vec<_> = self.catalog
            .search(query.as_str())
            .into_iter()
            .filter_map(|entry| {
                let target = Target::from_id(entry.id.as_str())?;
                let availability = search_result_availability(target, search_destination(root, target, cx).is_some(), note_options_malformed)
                    .or_else(|| {
                        // Removing existing hits during a save shifts the control under the pointer.
                        let section = target.main_section()?;
                        if !root.settings_section_present(section) {
                            if !section.is_plugin() { return None; }
                            return reveal_prerequisite(root, catalog, entry, cx).map(|_| SearchAvailability::RevealEnabled);
                        }
                        let busy = match section {
                            MainSection::LauncherWindow if matches!(target, Target::Theme | Target::ThemeField(_)) => return None,
                            MainSection::LauncherWindow | MainSection::SearchResults => root.settings_search.as_ref()?.read(cx).busy(),
                            MainSection::ActionsFeedback | MainSection::ClipboardModify | MainSection::PasteSequences | MainSection::Notes =>
                                root.settings_actions.as_ref()?.read(cx).busy(),
                            MainSection::Hotkeys => root.settings_hotkey.as_ref()?.read(cx).busy(),
                            MainSection::Dashboard => root.settings_dashboard.as_ref()?.read(cx).busy(),
                            MainSection::Omni => root.settings_omni.as_ref()?.read(cx).busy(),
                            MainSection::Screenshot => root.settings_screenshot.as_ref()?.read(cx).busy(),
                            MainSection::ColorPicker => root.settings_color_picker.as_ref()?.read(cx).busy(),
                            MainSection::VirtualDesktop => root.settings_virtual_desktop.as_ref()?.read(cx).busy(),
                            MainSection::Network => root.settings_network.as_ref()?.read(cx).busy(),
                            MainSection::Radial => root.settings_radial.as_ref()?.read(cx).busy(),
                            MainSection::FileSearch => root.settings_file_search.as_ref()?.read(cx).busy(),
                            MainSection::Diff => root.settings_diff.as_ref()?.read(cx).busy(),
                            MainSection::Stopwatch => root.settings_stopwatch.as_ref()?.read(cx).busy(),
                            MainSection::Calculator => root.settings_calculator.as_ref()?.read(cx).busy(),
                            MainSection::History => root.settings_history.as_ref()?.read(cx).busy(),
                            MainSection::MkMacro => root.settings_mkmacro.as_ref()?.read(cx).busy(),
                            MainSection::Shell => root.settings_shell.as_ref()?.read(cx).busy(),
                            MainSection::BrowserTabs => root.settings_browser_tabs.as_ref()?.read(cx).busy(),
                            _ => return None,
                        };
                        self.pages.retained_busy_row(self.query_epoch, &entry.id, busy)
                    })?;
                seen.insert(target).then(|| (SearchTarget::Main(target), entry.id.clone(), availability))
            })
            .collect();
        matches.extend(catalog.search(query.as_str()).into_iter().filter_map(|entry| {
            let target = SettingsCatalog::plugin_editor_control(entry)?;
            plugin_editor::exact_target_installed(root, &target).then(|| {
                let availability = if plugin_editor::exact_target_available(root, &target) {
                    SearchAvailability::Enabled
                } else if reveal_prerequisite(root, catalog, entry, cx).is_some() {
                    SearchAvailability::RevealEnabled
                } else {
                    SearchAvailability::PluginRequiresEnabled
                };
                (SearchTarget::Plugin(target), entry.id.clone(), availability)
            })
        }));
        matches
    }

    fn resolve_hit(&self, root: &RootWindow, target: &SearchTarget, cx: &App) -> Option<SearchTarget> {
        let (_, id, availability) = self.pages.visible().iter().find(|row| &row.0 == target)?;
        match availability {
            SearchAvailability::Enabled => Some(target.clone()),
            SearchAvailability::RevealEnabled => {
                let catalog = self.plugin_catalog.get()?;
                let source = match target {
                    SearchTarget::Main(_) => &self.catalog,
                    SearchTarget::Plugin(_) => catalog,
                };
                reveal_prerequisite(root, catalog, source.entry(id.as_str())?, cx).map(SearchTarget::Plugin)
            }
            _ => None,
        }
    }
}

fn navigate(
    root: WeakEntity<RootWindow>,
    weak: WeakEntity<SettingsNavigation>,
    receipt: settings_editor::SettingsOperationReceipt,
    frame_mount: floating_workspace::MountIdentity,
    issued: utility_mount::MountReceipt,
    epoch: u64,
    generation: u64,
    serial: u64,
    expected_query: String,
    target: SearchTarget,
    destination: Option<Target>,
    focus: FocusHandle,
    window: &mut Window,
    app: &mut App,
) {
    let Some(nav) = weak.upgrade() else {
        return;
    };
    if window.has_active_dialog(app) || !window.is_window_active() {
        return;
    }
    let Some(root_entity) = root.upgrade() else {
        return;
    };
    let nav_state = nav.read(app);
    if nav_state.pages.generation != generation || !nav_state.delivery_serial.is_current(serial) || !navigation_receipt_current(
        &issued,
        &nav_state.mount,
        epoch,
        nav_state.query_epoch,
        &expected_query,
        nav_state.input.read(app).value().as_str(),
    ) || nav_state.matches(app).as_ref() != Some(&nav_state.pages.rows) || !nav_state.pages.enabled(&target)
    {
        return;
    }
    if !receipt.session_current(nav.entity_id(), &nav_state.mount, epoch) {
        return;
    }
    let state = root_entity.read(app);
    if !state.settings_operation_visible_current(
            &receipt,
            nav.entity_id(),
            &nav_state.mount,
            epoch,
            window.window_handle().window_id(),
            app,
        )
        || !issued.is_current()
        || !state.settings_editor.is_current(frame_mount)
        || state.settings_editor.showing_theme()
        || state.settings_editor.shell_receipt().is_none_or(|shell| {
            !state.settings_shell_host_current(&shell, window.window_handle().window_id(), app)
        })
        || state.restart_admission.is_fenced()
        || !state.root_visibility.active.load(Ordering::Acquire)
        || state
            .settings_navigation
            .as_ref()
            .is_none_or(|current| current.entity_id() != nav.entity_id())
        || !state.settings_interaction_current(window, app)
    {
        return;
    }
    // Resolve again at delivery. Keep each hit's original ID for paging, row
    // focus and Jump even when several controls share the same prerequisite.
    let hit = target;
    let Some(target) = nav_state.resolve_hit(state, &hit, app) else { return; };
    let target = match target {
        SearchTarget::Main(Target::ThemeField(field)) => {
            let Some(theme) = state.settings_theme.clone() else { return; };
            root_entity.update(app, |root, cx| root.open_settings_theme_section(window, cx));
            theme.update(app, |view, cx| view.focus_target(field, window, cx));
            return;
        }
        SearchTarget::Main(Target::Theme) => {
            root_entity.update(app, |root, cx| root.open_settings_theme_section(window, cx));
            return;
        }
        SearchTarget::Main(Target::Mouse(id)) => {
            MouseOpenRequest::Search(MouseSearchRequest {
                id, receipt, frame_mount, issued, epoch, serial, expected_query,
            }).dispatch(&root_entity, window, app);
            return;
        }
        SearchTarget::Main(Target::Gesture(target)) => {
            let request = GestureRequest {
                target, receipt, frame_mount, issued, epoch, serial, expected_query,
            };
            GestureOpenRequest::Search(request).dispatch(&root_entity, window, app);
            return;
        }
        SearchTarget::Main(target) => target,
        SearchTarget::Plugin(target) => {
            let origin = window.window_handle().window_id();
            let Some(launcher) = state.root_window else { return; };
            if launcher.window_id() == origin {
                root_entity.update(app, |root, cx| root.open_plugin_editor_exact(target, window, cx));
            } else {
                let request = PluginSearchRequest {
                    receipt, frame_mount, issued, epoch, generation, serial, expected_query, hit, target,
                };
                transfer_settings_request(&root_entity, window, app, request.receipt.shell_receipt().clone(),
                    request, PluginSearchRequest::current,
                    |request, root, window, cx| root.open_plugin_editor_exact(request.target, window, cx));
            }
            return;
        }
    };
    let requested = target;
    let Some(target) = current_destination(destination, search_destination(state, requested, app)) else { return; };
    focus.focus(window, app);
    let section = target.main_section();
    let revision = root_entity.update(app, |root, cx| {
        if let Some(section) = section && root.settings_editor.reveal_section(section) {
            window.refresh();
            cx.notify();
        }
        root.settings_editor.disclosure_revision()
    });
    let delivery = NavigationDelivery { root, weak, receipt, frame_mount, issued, epoch, serial, expected_query, requested, target, focus, section, revision };
    window.on_next_frame(move |window, app| delivery.deliver(2, window, app));
}

// Settings is a dedicated shell, separate from the utility it is opening.
// The launcher must actually have an active frame before it can host the
// destination, which may itself need to reveal an existing detached window.
fn transfer_settings_request<T: Clone + 'static>(
    entity: &Entity<RootWindow>, window: &mut Window, app: &mut App,
    shell: settings_editor::SettingsShellReceipt, request: T,
    current: fn(&T, &RootWindow, &App) -> bool,
    open: fn(T, &mut RootWindow, &mut Window, &mut Context<RootWindow>),
) {
    let source = window.window_handle();
    let Some(focus) = window.focused(app) else { return; };
    if shell.presentation != settings_editor::SettingsPresentation::Popout
        || shell.window != source.window_id() || !window.is_window_active()
        || window.has_active_dialog(app) || window.has_active_prompt()
        || checked_native_window(window).ok().flatten() != Some(shell.native)
        || current_foreground_identity() != Some(shell.native.identity)
    { return; }
    entity.update(app, |root, cx| {
        let (Some(launcher), Some(native)) = (root.root_window, root.native_window) else { return; };
        if launcher.window_id() == shell.window || !root.settings_interaction_current(window, cx)
            || !root.settings_shell_host_current(&shell, shell.window, cx) || !current(&request, root, cx)
        { return; }
        let Some(permit) = root.restart_admission.admit() else { return; };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let mount = shell.mount().clone();
        let origin = shell.native;
        let checked = request.clone();
        root.pending_settings_delivery = Some(utility_host::ForegroundDelivery::start(
            cx, permit, (source, origin), (launcher, native),
            move |root, expected, cx| {
                root.root_window == Some(launcher) && root.native_window == Some(native)
                    && !root.settings_footer.busy() && !root.settings_host.transition_pending()
                    && !root.settings_host.recovery_pending()
                    && root.settings_editor.shell_receipt().is_some_and(|live| live.matches_exact(&shell))
                    && root.settings_host.native_host_current(&shell, shell.window)
                    && current(&checked, root, cx)
                    && source.update(cx, |_, window, app| {
                        window.focused(app).as_ref() == Some(&focus)
                            && (expected != origin.identity || root.settings_interaction_current(window, app))
                    }).unwrap_or(false)
            },
            move || mount.is_current() && checked_hash_popup_visible(origin)
                && json_utility::native_host_current(&visibility, revision, Some(native), false),
            || true,
            move |root, window, cx| {
                if !current(&request, root, cx) { return false; }
                open(request, root, window, cx);
                true
            },
            |root, _, _| root.pending_settings_delivery = None,
        ));
    });
}

#[derive(Clone)]
struct PluginSearchRequest {
    receipt: settings_editor::SettingsOperationReceipt,
    frame_mount: floating_workspace::MountIdentity,
    issued: utility_mount::MountReceipt,
    epoch: u64,
    generation: u64,
    serial: u64,
    expected_query: String,
    hit: SearchTarget,
    target: BuiltinPluginEditorControl,
}

impl ResultPages {
    // One suspension is expected when the Settings window yields foreground.
    // A changed page, catalog or a second activation retires this handoff.
    fn transfer_current(&self, generation: u64, epoch: u64, hit: &SearchTarget, rows: &[SearchRow]) -> bool {
        self.generation == generation.wrapping_add(u64::from(self.suspended))
            && self.epoch == epoch && self.rows == rows
            && self.visible().iter().any(|row| &row.0 == hit && row.2.navigable())
    }
}

impl PluginSearchRequest {
    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        let Some(nav) = root.settings_navigation.as_ref() else { return false; };
        let state = nav.read(cx);
        !root.restart_admission.is_fenced() && !root.settings_editor.showing_theme()
            && root.settings_editor.is_current(self.frame_mount)
            && root.settings_operation_session_current(&self.receipt, nav.entity_id(), &state.mount, self.epoch)
            && root.root_visibility.is_current(self.receipt.visibility_revision(), true)
            && state.delivery_serial.is_current(self.serial)
            && navigation_receipt_current(&self.issued, &state.mount, self.epoch, state.query_epoch,
                &self.expected_query, state.input.read(cx).value().as_str())
            && state.pages.transfer_current(self.generation, self.epoch, &self.hit, &state.catalog_rows(root, cx))
            && matches!(state.resolve_hit(root, &self.hit, cx), Some(SearchTarget::Plugin(target)) if target == self.target)
            && plugin_editor::exact_target_available(root, &self.target)
    }
}

/// After handoff the destination owns the foreground. The initiating host must
/// still be mounted and visible, with the same query and most recent request.
#[derive(Clone)]
pub(super) struct GestureRequest {
    pub(super) target: GestureTarget,
    receipt: settings_editor::SettingsOperationReceipt,
    frame_mount: floating_workspace::MountIdentity,
    issued: utility_mount::MountReceipt,
    epoch: u64,
    serial: u64,
    expected_query: String,
}

#[derive(Clone)]
pub(super) struct MouseSearchRequest {
    id: &'static str,
    receipt: settings_editor::SettingsOperationReceipt,
    frame_mount: floating_workspace::MountIdentity,
    issued: utility_mount::MountReceipt,
    epoch: u64,
    serial: u64,
    expected_query: String,
}

#[derive(Clone)]
pub(super) enum MouseOpenRequest {
    Search(MouseSearchRequest),
    Section(settings_editor::MouseSectionOrigin),
}
impl MouseOpenRequest {
    fn shell(&self) -> &settings_editor::SettingsShellReceipt {
        match self {
            Self::Search(request) => request.receipt.shell_receipt(),
            Self::Section(origin) => &origin.shell,
        }
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        match self {
            Self::Section(origin) => origin.current(root),
            Self::Search(request) => {
                let Some(nav) = root.settings_navigation.as_ref() else { return false; };
                let state = nav.read(cx);
                let shell = request.receipt.shell_receipt();
                !root.restart_admission.is_fenced()
                    && !root.settings_host.transition_pending()
                    && !root.settings_host.recovery_pending()
                    && root.settings_section_present(MainSection::Mouse)
                    && root.settings_editor.is_current(request.frame_mount)
                    && root.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(shell))
                    && root.settings_operation_session_current(&request.receipt, nav.entity_id(), &state.mount, request.epoch)
                    && root.root_visibility.is_current(request.receipt.visibility_revision(), true)
                    && state.delivery_serial.is_current(request.serial)
                    && navigation_receipt_current(&request.issued, &state.mount, request.epoch, state.query_epoch,
                        &request.expected_query, state.input.read(cx).value().as_str())
                    && state.catalog.search(&request.expected_query).iter().any(|entry|
                        Target::from_id(entry.id.as_str()) == Some(Target::Mouse(request.id)))
                    && match shell.presentation {
                        settings_editor::SettingsPresentation::Attached => root.settings_shell_host_current(shell, shell.window, cx),
                        settings_editor::SettingsPresentation::Popout => root.settings_host.native_host_current(shell, shell.window)
                            && checked_hash_popup_visible(shell.native),
                    }
            }
        }
    }
    pub(super) fn dispatch(self, entity: &Entity<RootWindow>, window: &mut Window, app: &mut App) {
        if !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(app) { return; }
        let state = entity.read(app);
        let Some(launcher) = state.root_window else { return; };
        let origin = window.window_handle().window_id();
        let shell = self.shell();
        if !self.current(state, app) || !state.settings_interaction_current(window, app)
            || !state.settings_shell_host_current(shell, origin, app)
            || checked_native_window(window).ok().flatten() != Some(shell.native)
            || current_foreground_identity() != Some(shell.native.identity)
        { return; }
        if launcher.window_id() == origin {
            entity.update(app, |root, cx| self.open(root, window, cx));
        } else {
            transfer_settings_request(entity, window, app, shell.clone(), self, Self::current,
                |request, root, window, cx| request.open(root, window, cx));
        }
    }
    fn open(self, root: &mut RootWindow, window: &mut Window, cx: &mut Context<RootWindow>) {
        root.open_mouse_settings_from_request(self, window, cx);
    }
    pub(super) fn group(&self) -> Option<mouse_settings::Group> {
        match self {
            Self::Search(request) => Some(mouse_settings::control_group(request.id)),
            Self::Section(_) => None,
        }
    }
}

impl GestureRequest {
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        let Some(nav) = root.settings_navigation.as_ref() else { return false; };
        let state = nav.read(cx);
        let shell = self.receipt.shell_receipt();
        !root.restart_admission.is_fenced()
            && root.gesture_owner.is_some()
            && !root.settings_host.transition_pending()
            && root.settings_editor.is_current(self.frame_mount)
            && root.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(shell))
            && root.settings_operation_session_current(&self.receipt, nav.entity_id(), &state.mount, self.epoch)
            && root.root_visibility.is_current(self.receipt.visibility_revision(), true)
            && state.delivery_serial.is_current(self.serial)
            && navigation_receipt_current(
                &self.issued, &state.mount, self.epoch, state.query_epoch,
                &self.expected_query, state.input.read(cx).value().as_str(),
            )
            && match shell.presentation {
                settings_editor::SettingsPresentation::Attached =>
                    root.settings_shell_host_current(shell, shell.window, cx),
                settings_editor::SettingsPresentation::Popout =>
                    root.settings_host.native_host_current(shell, shell.window)
                        && checked_hash_popup_visible(shell.native),
            }
    }

}

#[derive(Clone)]
pub(super) enum GestureOpenRequest {
    Search(GestureRequest),
    Section(settings_editor::GestureSectionOrigin),
}

impl GestureOpenRequest {
    pub(super) fn into_navigation(self) -> Option<GestureRequest> {
        match self {
            Self::Search(request) => Some(request),
            Self::Section(_) => None,
        }
    }

    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        match self {
            Self::Search(request) => request.current(root, cx),
            Self::Section(origin) => origin.current(root),
        }
    }

    pub(super) fn section_current(&self, root: &RootWindow) -> bool {
        match self {
            Self::Search(_) => true,
            Self::Section(origin) => origin.current(root),
        }
    }

    fn shell(&self) -> &settings_editor::SettingsShellReceipt {
        match self {
            Self::Search(request) => request.receipt.shell_receipt(),
            Self::Section(origin) => &origin.shell,
        }
    }

    pub(super) fn dispatch(self, entity: &Entity<RootWindow>, window: &mut Window, app: &mut App) {
        if !window.is_window_active() || window.has_active_dialog(app) {
            return;
        }
        let state = entity.read(app);
        let Some(launcher) = state.root_window else { return; };
        let origin = window.window_handle().window_id();
        let shell = self.shell();
        if !self.current(state, app)
            || !state.settings_interaction_current(window, app)
            || !state.settings_shell_host_current(shell, origin, app)
            || checked_native_window(window).ok().flatten() != Some(shell.native)
            || current_foreground_identity() != Some(shell.native.identity)
        {
            return;
        }
        if launcher.window_id() == origin {
            entity.update(app, |root, cx| root.open_gesture_settings_from_settings(self, window, cx));
        } else {
            transfer_settings_request(entity, window, app, shell.clone(), self, Self::current,
                |request, root, window, cx| root.open_gesture_settings_from_settings(request, window, cx));
        }
    }
}

struct NavigationDelivery {
    root: WeakEntity<RootWindow>,
    weak: WeakEntity<SettingsNavigation>,
    receipt: settings_editor::SettingsOperationReceipt,
    frame_mount: floating_workspace::MountIdentity,
    issued: utility_mount::MountReceipt,
    epoch: u64,
    serial: u64,
    expected_query: String,
    requested: Target,
    target: Target,
    focus: FocusHandle,
    section: Option<MainSection>,
    revision: u64,
}

pub(super) fn reveal_control_offset(viewport: Bounds<Pixels>, row: Bounds<Pixels>, offset: Pixels, max: Pixels) -> Pixels {
    if row.top() >= viewport.top() && row.bottom() <= viewport.bottom() {
        return offset;
    }
    let spare = (viewport.size.height - row.size.height).max(px(0.));
    (offset + viewport.top() + spare / 2. - row.top()).clamp(-max.max(px(0.)), px(0.))
}

impl NavigationDelivery {
    fn deliver(self, retries: u8, window: &mut Window, app: &mut App) {
        let Some(nav) = self.weak.upgrade() else { return; };
        let wait_for_render = self.root.update(app, |root, cx| {
            let modal_open = window.has_active_dialog(cx);
            let state = nav.read(cx);
            let window_id = window.window_handle().window_id();
            if !root.settings_editor.is_current(self.frame_mount)
                || root.settings_navigation.as_ref().is_none_or(|current| current.entity_id() != nav.entity_id())
                || root.restart_admission.is_fenced()
                || modal_open
                || !window.is_window_active()
                || !self.focus.is_focused(window)
                || !state.delivery_serial.is_current(self.serial)
                || !root.settings_interaction_current(window, cx)
                || !root.settings_operation_visible_current(&self.receipt, nav.entity_id(), &state.mount, self.epoch, window_id, cx)
                || !navigation_receipt_current(
                    &self.issued, &state.mount, self.epoch, state.query_epoch,
                    &self.expected_query, state.input.read(cx).value().as_str(),
                )
                || !search_delivery_current(
                    self.requested, self.target,
                    state.catalog.search(&self.expected_query).iter()
                        .filter_map(|entry| Target::from_id(entry.id.as_str())),
                    search_destination(root, self.requested, cx),
                )
            {
                return false;
            }
            let Some(section) = self.section else {
                if root.settings_editor.disclosure_revision() != self.revision {
                    return false;
                }
                let Some(item) = root.settings_editor.dashboard_scroll_item(window_id, self.revision) else {
                    return true;
                };
                root.settings_panel_scroll.scroll_to_item(item);
                root.settings_dashboard_focus_handle.focus(window, cx);
                window.refresh();
                cx.notify();
                return false;
            };
            if root.settings_editor.disclosure_revision() != self.revision || !root.settings_editor.section_expanded(section) {
                return false;
            }
            if !root.settings_editor.disclosure_rendered(window_id, self.revision) {
                return true;
            }
            if !root.settings_section_present(section) { return false; }
            let presence = MainSection::ORDER.map(|section| root.settings_section_visible(section, cx));
            let Some(header) = root.settings_editor.section_scroll_bounds(window_id, self.revision, section, presence) else {
                if let Some(item) = section.scroll_item(|section| root.settings_section_present(section)) {
                    root.settings_panel_scroll.scroll_to_top_of_item(item);
                }
                window.refresh();
                return true;
            };
            if section == MainSection::VirtualDesktop
                && root.settings_virtual_desktop.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.prepare_search_row(self.target, window, cx))
                })
            {
                window.refresh();
                return true;
            }
            let focused = match section {
                MainSection::Hotkeys => root.settings_hotkey.as_ref().is_some_and(|view| {
                    use multi_launcher::settings::StockShortcut;
                    let (shortcut, target) = match self.target {
                        Target::QuitHotkey(target) => (Some(StockShortcut::Quit), target),
                        Target::HelpHotkey(target) => (Some(StockShortcut::QuickHelp), target),
                        Target::RecordingStopHotkey(target) => (Some(StockShortcut::RecordingStop), target),
                        Target::LauncherHotkey => (None, HotkeyFocus::Chord),
                        _ => return false,
                    };
                    view.update(cx, |view, cx| view.select_stock(shortcut, true, cx) && view.focus_target(target, window, cx))
                }),
                MainSection::LauncherWindow | MainSection::SearchResults => root.settings_search.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::ActionsFeedback | MainSection::ClipboardModify | MainSection::PasteSequences | MainSection::Notes => root.settings_actions.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::Dashboard if self.target == Target::DashboardEditor => {
                    root.settings_dashboard_action_available(cx) && {
                        root.settings_dashboard_focus_handle.focus(window, cx);
                        true
                    }
                }
                MainSection::Dashboard => root.settings_dashboard.as_ref().is_some_and(|view| {
                    self.target.dashboard_field().is_some_and(|field| {
                        view.update(cx, |view, cx| view.focus_control(field, window, cx))
                    })
                }),
                MainSection::Omni => root.settings_omni.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(window, cx))
                }),
                MainSection::Screenshot => root.settings_screenshot.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::ColorPicker => root.settings_color_picker.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                // The dedicated gesture editor receives navigation before inline delivery.
                MainSection::MouseGestures | MainSection::Mouse => false,
                MainSection::FileSearch => root.settings_file_search.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::VirtualDesktop => root.settings_virtual_desktop.as_ref().is_some_and(|view| view.update(cx, |view, cx| view.focus_control(self.target, window, cx))),
                MainSection::Network => root.settings_network.as_ref().is_some_and(|view| view.update(cx, |view, cx| view.focus_control(self.target, window, cx))),
                MainSection::BrowserTabs => root.settings_browser_tabs.as_ref().is_some_and(|view| { view.update(cx, |view, cx| view.focus_control(window, cx)) }),
                MainSection::History => root.settings_history.as_ref().is_some_and(|view| view.update(cx, |view, cx| view.focus_control(window, cx))),
                MainSection::MkMacro => root.settings_mkmacro.as_ref().is_some_and(|view| view.update(cx, |view, cx| view.focus_control(window, cx))),
                MainSection::Shell => root.settings_shell.as_ref().is_some_and(|view| view.update(cx, |view, cx| view.focus_control(window, cx))),
                MainSection::Calculator => root.settings_calculator.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(window, cx))
                }),
                MainSection::Stopwatch => root.settings_stopwatch.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::Diff => root.settings_diff.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
                MainSection::Radial => root.settings_radial.as_ref().is_some_and(|view| {
                    view.update(cx, |view, cx| view.focus_control(self.target, window, cx))
                }),
            };
            if focused {
                let scroll = &root.settings_panel_scroll;
                // On short hosts even an entire inner scroll viewport may not fit.
                let measured = match section {
                    MainSection::Diff => root.settings_diff.as_ref()
                        .and_then(|view| view.read(cx).focused_search_row(self.target, window, cx)),
                    MainSection::VirtualDesktop => root.settings_virtual_desktop.as_ref()
                        .and_then(|view| view.read(cx).focused_search_row(self.target, window, cx)),
                    MainSection::Network => root.settings_network.as_ref()
                        .and_then(|view| view.read(cx).focused_search_row(self.target, window, cx)),
                    MainSection::Screenshot => root.settings_screenshot.as_ref()
                        .and_then(|view| view.read(cx).focused_search_row(self.target, window, cx)),
                    MainSection::LauncherWindow | MainSection::SearchResults => root.settings_search
                        .as_ref().and_then(|view| view.read(cx).focused_search_row(self.target, window, cx)),
                    MainSection::ClipboardModify => root.settings_actions.as_ref()
                        .and_then(|view| view.read(cx).focused_clipboard_row(window)),
                    MainSection::Notes => root.settings_actions.as_ref()
                        .and_then(|view| view.read(cx).focused_note_row(window)),
                    MainSection::PasteSequences => root.settings_actions.as_ref()
                        .and_then(|view| view.read(cx).focused_playback_row(window)),
                    MainSection::ActionsFeedback => root.settings_actions.as_ref()
                        .and_then(|view| view.read(cx).focused_action_row(window)),
                    _ => None,
                };
                if let Some(row) = measured {
                    let mut offset = scroll.offset();
                    offset.y = reveal_control_offset(scroll.bounds(), row, offset.y, scroll.max_offset().y);
                    scroll.set_offset(offset);
                } else if section.is_plugin() {
                    let mut offset = scroll.offset();
                    offset.y = (offset.y + scroll.bounds().top() - header.top())
                        .clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(offset);
                } else if let Some(item) = section.scroll_item(|section| root.settings_section_present(section)) {
                    scroll.scroll_to_top_of_item(item);
                }
                cx.notify();
            }
            false
        }).unwrap_or(false);
        if wait_for_render && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(retries - 1, window, app));
        }
    }
}

impl RootWindow {
    pub(super) fn open_theme_settings_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_menu_open || self.restart_admission.is_fenced()
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.native_window.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                && current_foreground_identity() == Some(native.identity))
        { return; }
        let was_open = self.settings_editor.open;
        self.root_menu_action_routed_focus = true;
        if self.open_settings_editor(window, cx, SettingsOpenOrigin::Menu, None) {
            if !was_open {
                self.standalone_theme = self.settings_theme.as_ref().map(|view| view.entity_id());
            }
            self.open_settings_theme_section(window, cx);
            if !was_open {
                self.schedule_remembered_settings_popout(None, None, window, cx);
            }
        } else {
            self.request_settings_popup_entry(settings_host::PopupEntry::Theme, None, window, cx);
        }
    }

    pub(super) fn open_settings_theme_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.settings_editor.shell_receipt() else { return; };
        if !self.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
            || self.restart_admission.is_fenced() || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
        { return; }
        let Some(theme) = self.settings_theme.clone() else { return; };
        self.settings_editor.set_attached_collapsed(false);
        if self.settings_editor.show_theme(true) {
            self.sync_settings_page_geometry(cx);
        }
        theme.read(cx).editor_focus().focus(window, cx);
        window.refresh();
        cx.notify();
    }

    pub(super) fn close_theme_editor(&mut self, id: gpui::EntityId, cx: &mut Context<Self>) {
        let Some(shell) = self.settings_editor.shell_receipt() else { return; };
        let popup = shell.presentation == settings_editor::SettingsPresentation::Popout;
        let Some(host) = (if popup { self.native_settings_source_window(&shell) } else { self.root_window }) else { return; };
        let root = cx.weak_entity();
        cx.defer(move |app| {
            let _ = host.update(app, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let window_id = window.window_handle().window_id();
                    if !root.settings_shell_host_current(&shell, window_id, cx)
                        || !root.settings_editor.showing_theme()
                        || root.settings_theme.as_ref().is_none_or(|view| view.entity_id() != id
                            || view.read(cx).busy() || view.read(cx).dirty())
                        || root.restart_admission.is_fenced()
                        || window.has_active_dialog(cx) || window.has_active_prompt()
                    { return; }
                    if root.standalone_theme == Some(id) {
                        root.cancel_settings_editor(window, cx, true);
                        if popup && root.settings_should_remove_native_now(window_id) {
                            window.remove_window();
                        }
                    } else {
                        root.return_to_general_settings(window, cx);
                    }
                });
            });
        });
    }

    pub(super) fn return_to_general_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_editor.show_theme(false) {
            self.standalone_theme = None;
            self.sync_settings_page_geometry(cx);
            if let Some(navigation) = self.settings_navigation.clone() {
                navigation.update(cx, |view, cx| view.focus_filter(window, cx));
            }
            window.refresh();
            cx.notify();
        }
    }

    pub(super) fn open_settings_playback_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = Target::PasteSequences;
        let Some(section) = target.main_section() else { return; };
        let Some(shell) = self.settings_editor.shell_receipt() else { return; };
        if !self.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
            || self.restart_admission.is_fenced() || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        self.settings_editor.reveal_section(section);
        let Some(item) = section.scroll_item(|section| self.settings_section_present(section)) else { return; };
        self.settings_editor.queue_playback_reveal(self.settings_entry_epoch.receipt(), item);
        window.refresh();
        cx.notify();
    }
}


fn issued_destination(root: &RootWindow, hit: &SearchTarget, cx: &App) -> Option<Target> {
    match hit {
        SearchTarget::Main(target) => search_destination(root, *target, cx),
        SearchTarget::Plugin(_) => None,
    }
}

fn current_destination(issued: Option<Target>, live: Option<Target>) -> Option<Target> {
    issued.filter(|target| Some(*target) == live)
}

// A result keeps its catalog identity even when the current draft points
// focus at a prerequisite. Never deliver a queued reveal to a changed route.
fn search_delivery_current(
    requested: Target,
    destination: Target,
    mut hits: impl Iterator<Item = Target>,
    current: Option<Target>,
) -> bool {
    current_destination(Some(destination), current).is_some() && hits.any(|hit| hit == requested)
}

fn search_destination(root: &RootWindow, target: Target, cx: &App) -> Option<Target> {
    use Target::*;
    match target {
        Rows | Columns | Respect | PluginOptOut | StaticPosition | StaticX | StaticY | StaticWidth | StaticHeight =>
            root.settings_search.as_ref()?.read(cx).search_destination(target),
        Duration | DurationValue | TimerRefresh =>
            root.settings_actions.as_ref()?.read(cx).search_destination(target),
        _ => target_available(root, target, cx).then_some(target),
    }
}

fn target_available(root: &RootWindow, target: Target, cx: &App) -> bool {
    if let Target::ThemeField(field) = target {
        return root.settings_theme.as_ref().is_some_and(|view| view.read(cx).can_focus_target(field));
    }
    if matches!(target, Target::Gesture(_)) {
        return root.gesture_owner.is_some();
    }
    if target.main_section().is_some_and(|section| section.is_plugin() && !root.settings_section_present(section)) {
        return false;
    }
    match target.main_section() {
        None => root.settings_dashboard_action_available(cx),
        Some(MainSection::Hotkeys) => root.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::LauncherWindow) if target == Target::Theme => root.settings_theme.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::LauncherWindow | MainSection::SearchResults) => root.settings_search.as_ref().is_some_and(|view| view.read(cx).can_focus(target)),
        Some(MainSection::ActionsFeedback | MainSection::ClipboardModify | MainSection::PasteSequences | MainSection::Notes) => root.settings_actions.as_ref().is_some_and(|view| view.read(cx).can_focus(target)),
        Some(MainSection::Dashboard) if target == Target::DashboardEditor => root.settings_dashboard_action_available(cx),
        Some(MainSection::Dashboard) => root.settings_dashboard.as_ref().is_some_and(|view| {
            target.dashboard_field().is_some_and(|field| view.read(cx).can_focus(field))
        }),
        Some(MainSection::Omni) => root.settings_omni.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Screenshot) => root.settings_screenshot.as_ref().is_some_and(|view| view.read(cx).can_focus(target)),
        Some(MainSection::ColorPicker) => root.settings_color_picker.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::VirtualDesktop) => root.settings_virtual_desktop.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Network) => root.settings_network.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::BrowserTabs) => root.settings_browser_tabs.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Calculator) => root.settings_calculator.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Stopwatch) => root.settings_stopwatch.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Diff) => root.settings_diff.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::History) => root.settings_history.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::MkMacro) => root.settings_mkmacro.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Shell) => root.settings_shell.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::Radial) => root.settings_radial.as_ref().is_some_and(|view| view.read(cx).can_focus()),
        Some(MainSection::FileSearch) => root.settings_file_search.as_ref().is_some_and(|view| view.read(cx).enabled()),
        Some(MainSection::Mouse) => root.settings_section_present(MainSection::Mouse),
        Some(MainSection::MouseGestures) => false,
    }
}

impl Render for SettingsNavigation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_pages(cx);
        let generation = self.pages.generation;
        let reveal = self.reveal_search_focus(window, cx);
        let matches = self.pages.visible().to_vec();
        for (target, _, availability) in &matches {
            let handle = self.results_focus
                .entry(target.clone())
                .or_insert_with(|| cx.focus_handle());
            if !self.pages.suspended && availability.navigable() && handle.is_focused(window) {
                self.pages.selected = Some(target.clone());
            }
        }
        let epoch = self.query_epoch;
        let query = self.input.read(cx).value().to_string();
        let filter = Input::new(&self.input).aria_label("Search settings");
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let filter = if let Some(jump) = &jump {
            let focus = self.input.focus_handle(cx);
            jump.wrap(filter, settings_editor::jump::Role::Filter, focus, cx)
        } else {
            filter.into_any_element()
        };
        let mut panel = div()
            .id("settings-navigation")
            .flex_shrink_0().min_w_0()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .capture_action(cx.listener(
                |view, action: &gpui_kit::base::input::Enter, window, cx| {
                    if !action.secondary && !action.shift && view.submit_selected(window, cx) {
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "enter"
                    || event.keystroke.modifiers != Modifiers::default()
                    || !view.input.focus_handle(cx).is_focused(window)
                {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    view.submit_selected(window, cx);
                }
            }))
            .child(Label::new("Search settings").font_weight(gpui_kit::FontWeight::SEMIBOLD))
            .child(self.reveal_row(div().w_full().child(filter),
                reveal.as_ref().filter(|focus| **focus == self.input.focus_handle(cx)), cx))
            .child(Label::new("Enter focuses or opens the selected setting without changing it. With search focused, Escape clears it. Unavailable results stay disabled and are never enabled automatically.").text_sm());
        if !self.pages.suspended && !query.trim().is_empty() && matches.is_empty() {
            panel = panel.child(Label::new("No matching settings.").text_sm());
        }
        if self.pages.count() > 1 {
            let pager = div().flex().flex_wrap().items_center().gap_2()
                .child(self.page_button(false, jump.as_ref(), cx))
                .child(Label::new(format!("Page {} of {}", self.pages.page + 1, self.pages.count())))
                .child(self.page_button(true, jump.as_ref(), cx));
            panel = panel.child(self.reveal_row(pager, reveal.as_ref().filter(|focus| self.page_focus.contains(focus)), cx));
        }
        for (row, (target, id, availability)) in matches.into_iter().enumerate() {
            let selected = self.pages.selected.as_ref() == Some(&target);
            let catalog = match &target {
                SearchTarget::Main(_) => Some(&self.catalog),
                SearchTarget::Plugin(_) => self.plugin_catalog.get(),
            };
            let Some(entry) = catalog.and_then(|catalog| catalog.entry(id.as_str())) else { continue; };
            let row_id = SharedString::from(format!("settings-result-row-{}", id.as_str()));
            let button = Button::new(SharedString::from(format!("settings-result-{}", id.as_str())))
                .small().label(entry.label.clone()).selected(selected);
            if !availability.navigable() {
                panel = panel.child(result_row(entry, availability, button.disabled(true).tab_stop(false).into_any_element()).id(row_id));
                continue;
            }
            let Some(focus) = self.results_focus.get(&target).cloned() else {
                continue;
            };
            let jump_focus = focus.clone();
            let reveal_focus = reveal.as_ref().filter(|handle| **handle == focus);
            let issued = self.mount.clone();
            let expected_query = query.clone();
            let weak = cx.entity().downgrade();
            let root = self.root.clone();
            let host = self.host.clone();
            let frame_mount = self.frame_mount;
            let button = button
                    .tab_stop(true)
                    .track_focus(&focus)
                    .on_click(move |_, window, app| {
                        if window.has_active_dialog(app) || !window.is_window_active() { return; }
                        let Some(nav) = weak.upgrade() else { return; };
                        let section = nav.entity_id();
                        let Some(root_entity) = root.upgrade() else { return; };
                        let Some(receipt) = root_entity.read(app).capture_settings_operation(
                            section,
                            issued.clone(),
                            epoch,
                            window.window_handle().window_id(),
                            app,
                        ) else { return; };
                        if !receipt.host_current(
                            &host,
                            section,
                            &issued,
                            epoch,
                            window.window_handle().window_id(),
                        ) {
                            return;
                        }
                        let current = nav.read(app);
                        if !navigation_receipt_current(
                            &issued, &current.mount, epoch, current.query_epoch, &expected_query,
                            current.input.read(app).value().as_str(),
                        ) || current.matches(app).is_none_or(|rows| !current.pages.current(generation, epoch, &rows))
                            || !current.pages.enabled(&target) {
                            return;
                        }
                        let destination = issued_destination(root_entity.read(app), &target, app);
                        let serial = nav.update(app, |view, cx| {
                            view.pages.selected = Some(target.clone());
                            cx.notify();
                            view.delivery_serial.issue()
                        });
                        let root = root.clone();
                        let weak = weak.clone();
                        let issued = issued.clone();
                        let expected_query = expected_query.clone();
                        let focus = focus.clone();
                        let target = target.clone();
                        window.on_next_frame(move |window, app| {
                            navigate(root, weak, receipt, frame_mount, issued, epoch, generation, serial, expected_query, target, destination, focus, window, app);
                        });
                    });
            // Preserve Button's native fresh Enter click and the same checked
            // navigation receipt as a pointer click. Jump only moves focus.

            let button = if let Some(jump) = jump.as_ref()
                && self.pages.jump_target(epoch, generation, row).is_some()
            {
                jump.wrap(button, settings_editor::jump::Role::SearchResult { epoch, generation, row }, jump_focus, cx)
            } else { button.into_any_element() };
            panel = panel.child(self.reveal_row(result_row(entry, availability, button), reveal_focus, cx).id(row_id));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_conditional_first_frame_rejects_redirect_before_expansion() {
        use super::{Target::*, current_destination};
        for (issued, changed) in [
            (Grid, Rows), (StaticPosition, FollowMouse), (StaticX, StaticPosition),
            (DurationValue, Toasts), (DisableTimerUpdates, TimerRefresh),
        ] {
            assert_eq!(current_destination(Some(issued), Some(issued)), Some(issued));
            assert_eq!(current_destination(Some(issued), Some(changed)), None);
            assert_eq!(current_destination(Some(changed), Some(issued)), None);
            assert_eq!(current_destination(Some(issued), None), None);
            assert_eq!(current_destination(None, Some(issued)), None);
        }
    }

    #[test]
    fn settings_conditional_delivery_rejects_stale_hit_route_and_unavailable_owner() {
        use super::{Target::*, search_delivery_current as current};
        for (requested, prerequisite) in [
            (Rows, Grid), (Columns, Grid), (PluginOptOut, Grid), (Respect, Grid),
            (StaticX, FollowMouse), (StaticHeight, StaticPosition),
            (Duration, Toasts), (DurationValue, Toasts), (TimerRefresh, DisableTimerUpdates),
        ] {
            let hits = || std::iter::once(requested);
            assert!(current(requested, prerequisite, hits(), Some(prerequisite)));
            assert!(!current(requested, prerequisite, hits(), Some(requested)));
            assert!(!current(requested, requested, hits(), Some(prerequisite)));
            assert!(!current(requested, prerequisite, hits(), None));
            assert!(!current(requested, prerequisite, std::iter::once(prerequisite), Some(prerequisite)));
        }
    }

    use super::{DeliverySerial, MainSection, SearchAvailability, Target, current_provider,
        navigation_receipt_current, search_result_availability};
    use super::{InstalledLauncherProviders, SettingsCatalog};
    use multi_launcher::settings_editor::catalog::PluginEditorControlKind;
    use multi_launcher::settings::PluginCapabilityLeaf;

    fn settings_page_rows() -> Vec<super::SearchRow> {
        let mut seen = std::collections::HashSet::new();
        SettingsCatalog::default().entries().iter().filter_map(|entry| {
            let target = Target::from_id(entry.id.as_str())?;
            seen.insert(target).then(|| (super::SearchTarget::Main(target), entry.id.clone(), SearchAvailability::Enabled))
        }).take(19).collect()
    }

    #[test]
    fn settings_calendar_search_keeps_distinct_hits_and_reveals_only_the_disabled_owner() {
        use super::{SearchTarget, disabled_plugin_prerequisite, result_context};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let installed = SettingsCatalog::for_installed_builtins(providers.plugins());
        let main = SettingsCatalog::default();
        let disabled = std::collections::HashSet::new();
        let mut rows = Vec::new();
        for entry in main.search("calendar") {
            let Some(target) = Target::from_id(entry.id.as_str()) else { continue; };
            assert_eq!(target, Target::OmniCategories);
            let prerequisite = disabled_plugin_prerequisite(&installed, entry, Some(&disabled), |_| true).unwrap();
            assert_eq!(prerequisite.name, "omni_search");
            assert_eq!(prerequisite.kind, PluginEditorControlKind::Enabled);
            assert!(result_context(entry, SearchAvailability::RevealEnabled).last().unwrap().1
                .contains("Enable omni_search in Plugin Settings. It remains disabled."));
            rows.push((SearchTarget::Main(target), entry.id.clone(), SearchAvailability::RevealEnabled));
        }
        for entry in installed.search("calendar") {
            let Some(target) = SettingsCatalog::plugin_editor_control(entry) else { continue; };
            assert_eq!(target.name, "calendar");
            let prerequisite = disabled_plugin_prerequisite(&installed, entry, Some(&disabled), |_| true);
            let availability = if target.kind == PluginEditorControlKind::Enabled {
                assert!(prerequisite.is_none());
                SearchAvailability::Enabled
            } else {
                let prerequisite = prerequisite.unwrap();
                assert_eq!(prerequisite.name, "calendar");
                assert_eq!(prerequisite.kind, PluginEditorControlKind::Enabled);
                assert_ne!(target.id, prerequisite.id);
                SearchAvailability::RevealEnabled
            };
            rows.push((SearchTarget::Plugin(target), entry.id.clone(), availability));
        }
        assert_eq!(rows.len(), 3);
        assert!(disabled.is_empty());
        let mut pages = super::ResultPages::default();
        pages.sync(1, rows.clone());
        assert_eq!(pages.selected.as_ref(), Some(&rows.iter()
            .find(|row| row.2 == SearchAvailability::Enabled).unwrap().0));
        let generation = pages.generation;
        for (index, row) in rows.iter().enumerate() {
            assert!(pages.enabled(&row.0));
            assert_eq!(pages.jump_target(1, generation, index), Some(&row.0));
        }
        rows[0].2 = SearchAvailability::Enabled;
        pages.sync(1, rows);
        assert!(pages.jump_target(1, generation, 0).is_none());
    }

    #[test]
    fn settings_calendar_prerequisite_rejects_enabled_missing_ambiguous_and_stale_sources() {
        use super::disabled_plugin_prerequisite;
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let installed = SettingsCatalog::for_installed_builtins(providers.plugins());
        let duplicate = SettingsCatalog::for_installed_builtins(providers.plugins().chain(providers.plugins()));
        let main = SettingsCatalog::default();
        let source = main.entry("plugin.omni_search.included_categories").unwrap();
        let enabled = std::collections::HashSet::from(["omni_search".to_owned()]);
        let disabled = std::collections::HashSet::new();
        assert!(disabled_plugin_prerequisite(&installed, source, None, |_| true).is_none());
        assert!(disabled_plugin_prerequisite(&installed, source, Some(&enabled), |_| true).is_none());
        assert!(disabled_plugin_prerequisite(&installed, source, Some(&disabled), |_| false).is_none());
        assert!(disabled_plugin_prerequisite(&main, source, Some(&disabled), |_| true).is_none());
        assert!(disabled_plugin_prerequisite(&duplicate, source, Some(&disabled), |_| true).is_none());
        let mut stale = installed.search("calendar").into_iter().find(|entry| {
            SettingsCatalog::plugin_editor_control(entry).is_some_and(|target| {
                target.kind == PluginEditorControlKind::Capability(PluginCapabilityLeaf::Search)
            })
        }).unwrap().clone();
        stale.owner = super::SettingsOwner::Application;
        assert!(disabled_plugin_prerequisite(&installed, &stale, Some(&disabled), |_| true).is_none());
    }

    #[test]
    fn settings_result_context_preserves_stock_details_and_disabled_reasons() {
        let catalog = SettingsCatalog::default();
        let diff = catalog.entry("plugin.diff.pane_split").unwrap();
        let lines = super::result_context(diff, SearchAvailability::Enabled);
        assert_eq!(lines[0].1, format!("diff · {}", diff.breadcrumb.join(" › ")));
        assert_eq!(lines[1].1, diff.help);
        assert_eq!(lines[2].1, format!("Also: {}", diff.synonyms.join(", ")));
        assert_eq!(lines, super::result_context(diff, SearchAvailability::Busy));
        let notes = catalog.entry("plugin.notes.external_open").unwrap();
        let malformed = super::result_context(notes, SearchAvailability::MalformedNoteOptions);
        assert_eq!(malformed[1].1, notes.help);
        assert_eq!(malformed.last().unwrap().1, SearchAvailability::MalformedNoteOptions.disabled_reason().unwrap());
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let plugins = SettingsCatalog::for_installed_builtins(providers.plugins());
        let entry = plugins.search("hash search").into_iter().find(|entry| {
            SettingsCatalog::plugin_editor_control(entry).is_some_and(|target| target.name == "hash_generator")
        }).unwrap();
        let disabled = super::result_context(entry, SearchAvailability::PluginRequiresEnabled);
        assert_eq!(disabled[1].1, entry.help);
        assert_eq!(disabled.last().unwrap().1, "Enable hash_generator in Plugin Settings first");
        assert_eq!(disabled.iter().any(|line| line.0 == "synonyms"), !entry.synonyms.is_empty());
    }

    #[::core::prelude::v1::test]
    fn settings_search_enter_preserves_selected_hit_across_busy_and_ready_transitions() {
        let mut rows = settings_page_rows();
        let mut pages = super::ResultPages::default();
        pages.sync(1, rows.clone());
        let selected = rows[3].0.clone();
        pages.selected = Some(selected.clone());
        rows[3].2 = pages.retained_busy_row(1, &rows[3].1, true).unwrap();
        pages.sync(1, rows.clone());
        assert_eq!(pages.selected.as_ref(), Some(&selected));
        assert!(!pages.enabled(&selected));
        assert!(pages.enabled(&rows[0].0));
        rows[3].2 = SearchAvailability::Enabled;
        pages.sync(1, rows.clone());
        assert_eq!(pages.selected.as_ref(), Some(&selected));
        assert!(pages.enabled(&selected));
        pages.sync(2, rows.clone());
        assert_eq!(pages.selected.as_ref(), Some(&rows[0].0));
    }

    #[test]
    fn settings_page_jump_tracks_enabled_direction_and_busy_rows_keep_their_positions() {
        let mut rows = settings_page_rows();
        let mut pages = super::ResultPages::default();
        pages.sync_host(1, Some(rows.clone()));
        assert_eq!(pages.page_destination(false), None);
        assert_eq!(pages.page_destination(true), Some(1));
        pages.select_page(1);
        let generation = pages.generation;
        assert_eq!(pages.page_destination(false), Some(0));
        assert_eq!(pages.page_destination(true), Some(2));
        let id = rows[8].1.clone();
        assert_eq!(pages.retained_busy_row(2, &id, true), None);
        assert_eq!(pages.retained_busy_row(1, &id, false), None);
        rows[8].2 = pages.retained_busy_row(1, &id, true).unwrap();
        pages.sync_host(1, Some(rows.clone()));
        assert_eq!(pages.visible()[0].1, id);
        assert!(!pages.enabled(&rows[8].0));
        assert!(!pages.current(generation, 1, &rows));
        assert_eq!(pages.jump_target(1, pages.generation, 0), None);
        assert_eq!(pages.retained_busy_row(1, &id, true), Some(SearchAvailability::Busy));
        pages.select_page(2);
        assert_eq!(pages.page_destination(true), None);
        pages.sync_host(1, None);
        assert_eq!(pages.page_destination(false), None);
        assert_eq!(pages.page_destination(true), None);
    }

    #[test]
    fn settings_result_jump_excludes_disabled_suspended_and_superseded_rows() {
        let mut rows = settings_page_rows();
        rows[1].2 = SearchAvailability::PluginRequiresEnabled;
        let mut pages = super::ResultPages::default();
        pages.sync_host(1, Some(rows.clone()));
        let first = pages.generation;
        assert_eq!(pages.jump_target(1, first, 0), Some(&rows[0].0));
        assert_eq!(pages.jump_target(1, first, 1), None);
        assert_eq!(pages.jump_target(1, first, 8), None);
        assert_eq!(pages.jump_target(2, first, 0), None);
        assert!(!pages.sync_host(1, Some(rows.clone())));
        assert_eq!(pages.jump_target(1, first, 2), Some(&rows[2].0));
        pages.select_page(1);
        assert_eq!(pages.jump_target(1, first, 0), None);
        let second = pages.generation;
        assert_eq!(pages.jump_target(1, second, 0), Some(&rows[8].0));
        rows[8].2 = SearchAvailability::PluginRequiresEnabled;
        pages.sync_host(1, Some(rows.clone()));
        assert_eq!(pages.jump_target(1, second, 1), None);
        assert_eq!(pages.jump_target(1, pages.generation, 0), None);
        pages.sync_host(1, None);
        assert_eq!(pages.jump_target(1, pages.generation, 1), None);
    }

    #[test]
    fn settings_navigation_reveals_measured_rows_in_tall_sections() {
        use super::{Bounds, point, px, reveal_control_offset, size};
        let rect = |top, height| Bounds::new(point(px(0.), px(top)), size(px(320.), px(height)));
        let viewport = rect(100., 300.);
        for (top, height, expected) in [
            (130., 40., -200.), // already visible
            (490., 40., -460.), // below the viewport
            (80., 40., -50.),   // above the viewport
            (950., 40., -500.), // clamp at the end
            (-50., 40., 0.),    // clamp at the start
            (110., 350., -210.), // oversized row starts at the top
        ] {
            assert_eq!(reveal_control_offset(viewport, rect(top, height), px(-200.), px(500.)), px(expected));
        }
    }

    #[test]
    fn settings_navigation_pages_reach_late_hits_and_keep_selection_on_the_visible_page() {
        let mut rows = settings_page_rows();
        assert_eq!(rows.len(), 19);
        rows[16].2 = SearchAvailability::PluginRequiresEnabled;
        let mut pages = super::ResultPages::default();
        assert!(pages.sync(1, rows.clone()));
        assert_eq!(pages.count(), 3);
        assert_eq!(pages.visible(), &rows[..8]);
        assert_eq!(pages.selected.as_ref(), Some(&rows[0].0));
        let first = pages.generation;
        pages.select_page(1);
        assert_eq!(pages.visible(), &rows[8..16]);
        assert!(!pages.enabled(&rows[0].0));
        pages.select_page(usize::MAX);
        assert_eq!(pages.visible(), &rows[16..]);
        assert_eq!(pages.selected.as_ref(), Some(&rows[17].0));
        assert!(!pages.enabled(&rows[16].0));
        assert!(pages.enabled(&rows[18].0));
        pages.selected = Some(rows[18].0.clone());
        assert!(!pages.sync(1, rows.clone()));
        assert_eq!(pages.selected.as_ref(), Some(&rows[18].0));
        pages.select_page(0);
        assert!(!pages.current(first, 1, &rows));
    }

    #[test]
    fn settings_plugin_handoff_allows_one_departure_but_rejects_changed_catalog_page_or_host() {
        let mut rows = settings_page_rows();
        rows[11].2 = SearchAvailability::RevealEnabled;
        let hit = rows[11].0.clone();
        let mut pages = super::ResultPages::default();
        pages.sync_host(7, Some(rows.clone()));
        pages.select_page(1);
        let issued = pages.generation;
        assert!(pages.transfer_current(issued, 7, &hit, &rows));
        assert!(!pages.transfer_current(issued, 8, &hit, &rows));
        assert!(!pages.transfer_current(issued, 7, &rows[0].0, &rows));
        assert!(pages.sync_host(7, None));
        assert!(!pages.enabled(&hit));
        assert!(pages.transfer_current(issued, 7, &hit, &rows));
        let mut changed = rows.clone();
        changed[11].2 = SearchAvailability::Enabled;
        assert!(!pages.transfer_current(issued, 7, &hit, &changed));
        assert!(pages.sync_host(7, Some(rows.clone())));
        assert!(!pages.transfer_current(issued, 7, &hit, &rows));
        let reissued = pages.generation;
        pages.select_page(0);
        assert!(!pages.transfer_current(reissued, 7, &hit, &rows));
    }

    #[test]
    fn settings_navigation_pages_revalidate_after_inactive_popout_without_losing_selection() {
        let rows = settings_page_rows();
        let mut pages = super::ResultPages::default();
        pages.sync_host(1, Some(rows.clone()));
        pages.select_page(1);
        pages.selected = Some(rows[11].0.clone());
        let issued = pages.generation;
        assert!(pages.sync_host(1, None));
        assert!(!pages.enabled(&rows[11].0));
        assert!(!pages.sync_host(1, None));
        let inactive = pages.generation;
        assert!(pages.sync_host(1, Some(rows.clone())));
        assert_eq!(pages.page, 1);
        assert_eq!(pages.selected.as_ref(), Some(&rows[11].0));
        assert!(pages.enabled(&rows[11].0));
        assert!(!pages.current(issued, 1, &rows));
        assert!(!pages.current(inactive, 1, &rows));
        pages.sync_host(1, None);
        pages.sync_host(1, Some(Vec::new()));
        assert_eq!((pages.page, pages.count(), pages.selected), (0, 0, None));
    }

    #[test]
    fn settings_navigation_pages_reject_stale_catalog_and_reset_on_query_change() {
        let mut rows = settings_page_rows();
        let mut pages = super::ResultPages::default();
        pages.sync(1, rows.clone());
        pages.select_page(2);
        let last = pages.generation;
        assert!(!pages.current(last, 2, &rows));
        rows.truncate(16);
        assert!(!pages.current(last, 1, &rows));
        pages.sync(1, rows.clone());
        assert_eq!((pages.page, pages.count()), (1, 2));
        assert_eq!(pages.selected.as_ref(), Some(&rows[8].0));
        let issued = pages.generation;
        for row in &mut rows[8..] { row.2 = SearchAvailability::PluginRequiresEnabled; }
        assert!(!pages.current(issued, 1, &rows));
        pages.sync(1, rows.clone());
        assert!(!pages.enabled(pages.selected.as_ref().unwrap()));
        pages.sync(2, rows.clone());
        assert_eq!(pages.page, 0);
        assert!(pages.enabled(&rows[0].0));
        pages.sync(3, Vec::new());
        assert!(pages.visible().is_empty());
        assert_eq!((pages.page, pages.count(), pages.selected), (0, 0, None));
    }

    #[test]
    fn search_escape_only_clears_a_focused_nonblank_query() {
        assert!(super::search_escape_clears(true, " utility window sizes "));
        assert!(!super::search_escape_clears(false, "theme"));
        assert!(!super::search_escape_clears(true, "  "));
        assert!(!super::search_escape_clears(true, ""));
    }

    #[test]
    fn plugin_editor_search_resolves_stateless_utility_enabled_controls() {
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let catalog = SettingsCatalog::for_installed_builtins(providers.plugins());
        for (query, name) in [("help enabled", "help"), ("activity enabled", "activity"),
            ("markdown enabled", "markdown_studio"), ("emoji enabled", "emoji"),
            ("asciiart enabled", "asciiart"), ("lorem enabled", "lorem"),
            ("convert_panel enabled", "convert_panel"), ("qr enabled", "qr"),
            ("crop enabled", "crop"), ("folder_size enabled", "folder_size"),
            ("batch_rename enabled", "batch_rename"), ("search_replace enabled", "search_replace"),
            ("duplicate_finder enabled", "duplicate_finder"),
            ("image_compare enabled", "image_compare"), ("ocr enabled", "ocr"),
            ("dropcalc enabled", "dropcalc"), ("settings enabled", "settings"),
            ("keys enabled", "keys"), ("random enabled", "random"), ("data enabled", "data"),
            ("brightness enabled", "brightness"), ("volume enabled", "volume"),
            ("explorer_tabs enabled", "explorer_tabs"), ("macros enabled", "macros"),
            ("link enabled", "link"), ("mouse enabled", "mouse"), ("color_picker enabled", "color_picker"),
            ("stopwatch enabled", "stopwatch"), ("pinboard enabled", "pinboard"),
            #[cfg(windows)] ("zip_extractor enabled", "zip_extractor"),
            #[cfg(windows)] ("file_lock enabled", "file_lock"),
            #[cfg(windows)] ("downloads_triage enabled", "downloads_triage"),
            #[cfg(windows)] ("file_operations enabled", "file_operations")] {
            let target = catalog.search(query).into_iter()
                .filter_map(SettingsCatalog::plugin_editor_control)
                .find(|target| target.name == name && target.kind == PluginEditorControlKind::Enabled)
                .expect("installed plugin Enabled target");
            assert!(target.id.as_str().ends_with(".enabled"));
        }
    }

    #[test]
    fn plugin_editor_search_resolves_distinct_stock_hash_controls() {
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let catalog = SettingsCatalog::for_installed_builtins(providers.plugins());
        let target_for = |query| {
            catalog.search(query).into_iter()
                .filter_map(SettingsCatalog::plugin_editor_control)
                .find(|target| target.name == "hash_generator")
                .expect("Hash Generator editor target")
        };
        let enabled = target_for("hash enabled");
        let search = target_for("hash search");
        assert_eq!(enabled.kind, PluginEditorControlKind::Enabled);
        assert_eq!(search.kind, PluginEditorControlKind::Capability(PluginCapabilityLeaf::Search));
        assert_ne!(enabled.id, search.id);
        assert!(enabled.id.as_str().ends_with(".enabled"));
        assert!(search.id.as_str().ends_with(".capability.search"));
        assert!(SettingsCatalog::for_installed_builtins(std::iter::empty())
            .search("hash enabled").into_iter().all(|entry| {
                SettingsCatalog::plugin_editor_control(entry).is_none()
            }));
    }

    #[test]
    fn settings_search_resolves_exact_timer_completion_dialog_control() {
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let catalog = SettingsCatalog::for_installed_builtins(providers.plugins());
        let capability = catalog.search("timer completion dialog").into_iter()
            .filter_map(SettingsCatalog::plugin_editor_control)
            .find(|target| target.name == "timer")
            .expect("Timer completion dialog control");
        assert_eq!(capability.kind, PluginEditorControlKind::Capability(PluginCapabilityLeaf::TimerCompletionDialog));
        assert!(capability.id.as_str().ends_with(".capability.completion_dialog"));
    }

    #[test]
    fn settings_search_keeps_malformed_external_open_as_a_disabled_result() {
        let target = Target::NoteExternalOpen;
        assert_eq!(search_result_availability(target, true, false), Some(SearchAvailability::Enabled));
        assert_eq!(search_result_availability(target, false, false), None);
        let malformed = search_result_availability(target, false, true).unwrap();
        assert_eq!(malformed, SearchAvailability::MalformedNoteOptions);
        assert_eq!(malformed.disabled_reason(), Some("Stored Notes options are malformed; edit the stored value before changing this option. The original value is preserved."));
        assert_eq!(search_result_availability(Target::NoteDefaultViewMode, false, true), None);
    }

    #[test]
    fn notes_preview_preferences_route_to_notes_settings() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        for (query, id, expected) in [
            ("save note on close", "notes.save_on_close", Target::NoteSaveOnClose),
            ("show note details by default", "notes.show_details", Target::NoteShowDetails),
            ("tag and link preview limit", "notes.preview_limit", Target::NoteMoreLimit),
            ("default note panel width", "notes.panel_width", Target::NotePanelWidth),
            ("default note panel height", "notes.panel_height", Target::NotePanelHeight),
            ("confirm before discarding note changes", "notes.confirm_discard", Target::NoteConfirmDiscard),
            ("always overwrite existing notes", "notes.always_overwrite", Target::NoteAlwaysOverwrite),
            ("display images as links", "notes.images_as_links", Target::NoteImagesAsLinks),
            ("rich markdown", "notes.markdown", Target::NoteRichMarkdown),
            ("split view", "notes.split_view", Target::NoteSplitView),
            ("task lists", "notes.task_lists", Target::NoteTaskLists),
            ("interactive checkboxes", "notes.interactive_checkboxes", Target::NoteInteractiveCheckboxes),
            ("collapsible sections", "notes.collapsible_sections", Target::NoteCollapsibleSections),
            ("callouts", "notes.callouts", Target::NoteCallouts),
            ("backlinks", "notes.backlinks", Target::NoteBacklinks),
            ("aliases", "notes.aliases", Target::NoteAliases),
            ("templates", "notes.templates", Target::NoteTemplates),
            ("default view mode", "notes.default_view_mode", Target::NoteDefaultViewMode),
            ("note outline sidebar", "notes.outline_sidebar", Target::NoteOutlineSidebar),
            ("open note outline by default", "notes.outline_default_open", Target::NoteOutlineDefaultOpen),
            ("maximum note outline depth", "notes.max_outline_depth", Target::NoteMaxOutlineDepth),
            ("open externally", "plugin.notes.external_open", Target::NoteExternalOpen),
            ("remember collapsed sections", "notes.collapsed_sections_persist", Target::NoteRememberCollapsedSections),
        ] {
            let entry = catalog.search(query).into_iter()
                .find(|entry| entry.id.as_str() == id)
                .unwrap_or_else(|| panic!("stock Notes Settings query {query:?} did not find {id:?}"));
            let target = Target::from_id(entry.id.as_str());
            assert_eq!(target, Some(expected));
            assert_eq!(target.and_then(Target::main_section), Some(MainSection::Notes));
        }
    }
    use multi_launcher::plugin::Plugin;
    use multi_launcher::settings_editor::catalog::ids;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn settings_navigation_new_intent_supersedes_same_query_delivery() {
        let mut serial = DeliverySerial::default();
        assert!(!serial.is_current(0));
        let first = serial.issue();
        assert!(serial.is_current(first));
        let newest = serial.issue();
        assert!(!serial.is_current(first));
        assert!(serial.is_current(newest));
    }

    #[test]
    fn preserve_command_catalog_maps_to_actions_control() {
        assert_eq!(Target::from_id(multi_launcher::settings_editor::catalog::ids::ACTIONS_PRESERVE_COMMAND), Some(Target::PreserveCommand));
        assert!(multi_launcher::settings_editor::catalog::SettingsCatalog::default().search("preserve command").iter().any(|entry| Target::from_id(entry.id.as_str()) == Some(Target::PreserveCommand)));
    }

    #[test]
    fn destructive_confirmation_catalog_maps_to_actions_feedback_control() {
        assert_eq!(
            Target::from_id(multi_launcher::settings_editor::catalog::ids::ACTIONS_CONFIRM_DESTRUCTIVE),
            Some(Target::RequireConfirmDestructive)
        );
        assert!(multi_launcher::settings_editor::catalog::SettingsCatalog::default()
            .search("Require confirm for destructive actions")
            .iter()
            .any(|entry| Target::from_id(entry.id.as_str()) == Some(Target::RequireConfirmDestructive)));
    }

    #[test]
    fn timer_refresh_catalog_routes_to_actions() {
        let catalog = super::SettingsCatalog::default();
        for (query, target) in [("Disable timer refresh", Target::DisableTimerUpdates), ("timer interval", Target::TimerRefresh)] {
            assert!(catalog.search(query).iter().any(|entry| Target::from_id(entry.id.as_str()) == Some(target)));
            assert_eq!(target.main_section(), Some(MainSection::ActionsFeedback));
        }
    }

    #[test]
    fn feedback_duration_and_debug_catalog_route_to_distinct_actions_controls() {
        let catalog = SettingsCatalog::default();
        for (query, id, target) in [
            ("Toast duration", ids::FEEDBACK_TOAST_DURATION, Target::Duration),
            ("Toast duration value", ids::FEEDBACK_TOAST_DURATION_VALUE, Target::DurationValue),
            ("Debug logging", ids::FEEDBACK_DEBUG_LOGGING, Target::DebugLogging),
        ] {
            let entry = catalog.search(query).into_iter().find(|entry| entry.id.as_str() == id)
                .expect("Feedback control is searchable");
            assert_eq!(Target::from_id(entry.id.as_str()), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::ActionsFeedback));
        }
    }

    #[test]
    fn calculation_pad_recovery_routes_to_actions_and_feedback() {
        let catalog = super::SettingsCatalog::default();
        for query in ["Remember last Calculation Pad source", "calculator recovery"] {
            let results = catalog.search(query);
            let entry = results.iter().find(|entry| entry.id.as_str() == super::ids::CALCULATION_PAD_REMEMBER_SOURCE)
                .expect("Calculation Pad source recovery is searchable");
            assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::CalculationPadRememberSource));
        }
        assert_eq!(Target::CalculationPadRememberSource.main_section(), Some(MainSection::ActionsFeedback));
    }

    #[test]
    fn hotkey_search_catalog_preserves_exact_enable_and_chord_targets() {
        use super::{HotkeyFocus, ids};
        for (id, target) in [
            (ids::HOTKEY_QUIT_ENABLED, Target::QuitHotkey(HotkeyFocus::Enable)),
            (ids::HOTKEY_QUIT_VALUE, Target::QuitHotkey(HotkeyFocus::Chord)),
            (ids::HOTKEY_HELP_ENABLED, Target::HelpHotkey(HotkeyFocus::Enable)),
            (ids::HOTKEY_HELP_VALUE, Target::HelpHotkey(HotkeyFocus::Chord)),
            (ids::HOTKEY_RECORDING_STOP_ENABLED, Target::RecordingStopHotkey(HotkeyFocus::Enable)),
            (ids::HOTKEY_RECORDING_STOP_VALUE, Target::RecordingStopHotkey(HotkeyFocus::Chord)),
        ] {
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Hotkeys));
        }
    }

    #[test]
    fn clipboard_modify_catalog_maps_to_visibility_control() {
        assert_eq!(Target::from_id("plugin.clipboard_modify.hide_after_apply"), Some(Target::ClipboardHideAfterApply));
        assert!(multi_launcher::settings_editor::catalog::SettingsCatalog::default().search("clipboard modify").iter().any(|entry| Target::from_id(entry.id.as_str()) == Some(Target::ClipboardHideAfterApply)));
        for (id, target) in [
            ("plugin.clipboard_modify.hide_after_apply", Target::ClipboardHideAfterApply),
            ("plugin.clipboard_modify.dialog_width", Target::ClipboardWidth),
            ("plugin.clipboard_modify.dialog_height", Target::ClipboardHeight),
            ("plugin.clipboard_modify.navigation_width", Target::ClipboardNavigationWidth),
            ("plugin.clipboard_modify.source_preview_split", Target::ClipboardSplitRatio),
            ("plugin.clipboard_modify.template_filter", Target::ClipboardTemplateFilter),
            ("plugin.clipboard_modify.pipeline_filter", Target::ClipboardPipelineFilter),
            ("plugin.clipboard_modify.management_sort", Target::ClipboardManagementSort),
            ("plugin.clipboard_modify.management_sort_ascending", Target::ClipboardManagementSortAscending),
        ] {
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::ClipboardModify));
        }
    }

    #[test]
    fn omni_category_catalog_maps_to_search_apps_target() {
        assert_eq!(super::Target::from_id("plugin.omni_search.included_categories"), Some(super::Target::OmniCategories));
        assert!(multi_launcher::settings_editor::catalog::SettingsCatalog::default().search("omni search").iter().any(|entry| super::Target::from_id(entry.id.as_str()) == Some(super::Target::OmniCategories)));
    }

    #[test]
    fn typed_settings_admission_requires_exact_installed_provider_row() {
        let query = "settings   toast duration";
        let plugin = multi_launcher::plugins::settings::SettingsPlugin;
        let action = super::super::search_providers::search_routed(
            [&plugin as &dyn Plugin],
            query,
            None,
            None,
        )
        .remove(0)
        .1;
        assert_eq!(
            current_provider(query, &action, None, None).as_deref(),
            action.args.as_deref()
        );
        assert!(current_provider("settings toast", &action, None, None).is_none());
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(current_provider(query, &forged, None, None).is_none());
        assert!(current_provider(query, &action, Some(&HashSet::new()), None).is_none());
        let no_search = HashMap::from([("settings".to_owned(), Vec::new())]);
        assert!(current_provider(query, &action, None, Some(&no_search)).is_none());
    }
    #[test]
    fn navigation_rejects_stale_query_and_retired_mount() {
        let owner = super::super::utility_mount::MountOwner::default();
        let first = owner.attach();
        assert!(navigation_receipt_current(
            &first, &first, 1, 1, "toast", "toast"
        ));
        assert!(!navigation_receipt_current(
            &first, &first, 1, 2, "toast", "toast"
        ));
        assert!(!navigation_receipt_current(
            &first, &first, 1, 1, "toast", "other"
        ));
        let next = owner.attach();
        assert!(!navigation_receipt_current(
            &first, &next, 1, 1, "toast", "toast"
        ));
    }
    #[test]
    fn catalog_mapping_only_exposes_implemented_controls() {
        assert_eq!(
            Target::from_id("search.autocomplete"),
            Some(Target::Autocomplete)
        );
        assert_eq!(
            Target::from_id("feedback.toast_duration/value"),
            Some(Target::DurationValue)
        );
        assert_eq!(Target::from_id(ids::FEEDBACK_TOAST_DURATION), Some(Target::Duration));
        assert_eq!(Target::from_id(ids::FEEDBACK_DEBUG_LOGGING), Some(Target::DebugLogging));
        assert_eq!(Target::DebugLogging.main_section(), Some(MainSection::ActionsFeedback));
        assert_eq!(Target::from_id("search.grid_rows"), Some(Target::Rows));
        assert_eq!(Target::from_id("search.plugin_opt_out"), Some(Target::PluginOptOut));
        assert_eq!(Target::from_id("plugins.toggle_sections"), None);
    }

    #[test]
    fn real_catalog_routes_only_exact_gesture_controls() {
        use super::GestureTarget::*;
        let catalog = SettingsCatalog::default();
        let rows = catalog.search("mouse gesture");
        for (id, target) in [
            ("mouse_gestures.enabled", Enabled),
            ("mouse_gestures.debug_logging", DebugLogging),
            ("mouse_gestures.show_trail", ShowTrail),
            ("mouse_gestures.trail_color", TrailColor),
            ("mouse_gestures.trail_width", TrailWidth),
            ("mouse_gestures.trail_interval", TrailInterval),
            ("mouse_gestures.recognition_interval", RecognitionInterval),
            ("mouse_gestures.show_hint", ShowHint),
            ("mouse_gestures.hint_offset_x", HintOffsetX),
            ("mouse_gestures.hint_offset_y", HintOffsetY),
            ("mouse_gestures.wheel_cycle_gate", WheelCycleGate),
            ("mouse_gestures.cancel_behavior", CancelBehavior),
            ("mouse_gestures.no_match_behavior", NoMatchBehavior),
            ("mouse_gestures.ignore_window_titles", IgnoreWindowTitles),
        ] {
            assert!(rows.iter().any(|entry| entry.id.as_str() == id), "{id}");
            assert_eq!(Target::from_id(id), Some(Target::Gesture(target)));
            assert_eq!(Target::Gesture(target).main_section(), None);
        }
        for id in ["mouse_gestures", "mouse_gestures.practice_mode", "mouse_gestures.trail_width.value",
            "mouse_gestures.ignore_window_titles.secret", "plugin.mouse_gestures.enabled"] {
            assert_eq!(Target::from_id(id), None);
        }
    }

    #[test]
    fn search_weight_catalog_routes_slider_and_numeric_editor_separately() {
        let catalog = SettingsCatalog::default();
        for (query, slider_id, slider, value_id, value) in [
            ("fuzzy weight", ids::SEARCH_FUZZY_WEIGHT, Target::Fuzzy, ids::SEARCH_FUZZY_WEIGHT_VALUE, Target::FuzzyValue),
            ("usage weight", ids::SEARCH_USAGE_WEIGHT, Target::Usage, ids::SEARCH_USAGE_WEIGHT_VALUE, Target::UsageValue),
        ] {
            let entries = catalog.search(query);
            for (id, target) in [(slider_id, slider), (value_id, value)] {
                assert!(entries.iter().any(|entry| entry.id.as_str() == id));
                assert_eq!(Target::from_id(id), Some(target));
                assert_eq!(target.main_section(), Some(MainSection::SearchResults));
            }
            assert_ne!(slider, value);
        }
    }

    #[test]
    fn real_catalog_routes_launcher_placement_controls() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        for (query, expected) in [
            ("off-screen position x", Target::OffscreenX),
            ("off-screen position y", Target::OffscreenY),
            ("follow mouse", Target::FollowMouse),
            ("use static position", Target::StaticPosition),
            ("static position x", Target::StaticX),
            ("static window height", Target::StaticHeight),
        ] {
            assert_eq!(expected.main_section(), Some(MainSection::LauncherWindow));
            assert!(catalog.search(query).iter().any(|entry| Target::from_id(entry.id.as_str()) == Some(expected)));
        }
    }

    #[test]
    fn real_catalog_routes_launcher_branding_controls() {
        use super::ids;
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        for (query, id, target) in [
            ("always on top", ids::LAUNCHER_ALWAYS_ON_TOP, Target::AlwaysOnTop),
            ("topmost", ids::LAUNCHER_ALWAYS_ON_TOP, Target::AlwaysOnTop),
            ("query text scale", ids::LAUNCHER_QUERY_SCALE, Target::QueryScale),
            ("query text scale value", ids::LAUNCHER_QUERY_SCALE_VALUE, Target::QueryScaleValue),
            ("result text scale", ids::LAUNCHER_LIST_SCALE, Target::ListScale),
            ("result text scale value", ids::LAUNCHER_LIST_SCALE_VALUE, Target::ListScaleValue),
            ("show launcher icon", ids::LAUNCHER_SHOW_ICON, Target::LauncherIcon),
            ("show launcher title", ids::LAUNCHER_SHOW_TITLE, Target::LauncherTitle),
        ] {
            assert!(catalog.search(query).iter().any(|entry| entry.id.as_str() == id));
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::LauncherWindow));
        }
    }

    #[test]
    fn dashboard_search_routes_to_customize_action() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        assert!(catalog.search("dashboard").into_iter()
            .any(|entry| super::Target::from_id(entry.id.as_str()) == Some(super::Target::DashboardEditor)));
    }

    #[test]
    fn real_catalog_routes_launcher_hotkey_control() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        assert!(catalog.search("launcher hotkey").iter().any(|entry| Target::from_id(entry.id.as_str()) == Some(Target::LauncherHotkey)));
    }

    #[test]
    fn screenshot_settings_fields_route_to_the_screenshot_panel() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let targets = [
            ("plugin.screenshot.directory", Target::ScreenshotDirectory),
            ("plugin.screenshot.save_file", Target::ScreenshotSaveFile),
            ("plugin.screenshot.use_editor", Target::ScreenshotUseEditor),
            ("plugin.screenshot.auto_save", Target::ScreenshotAutoSave),
        ];
        for (id, target) in targets {
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Screenshot));
            assert!(catalog
                .search("screenshot")
                .iter()
                .any(|entry| entry.id.as_str() == id));
        }
    }

    #[test]
    fn color_picker_default_search_routes_to_its_plugin_settings_section() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let entry = catalog
            .search("color picker")
            .into_iter()
            .find(|entry| entry.id.as_str() == "plugin.color_picker.color")
            .expect("the stock Color Picker Settings search entry is registered");
        assert_eq!(entry.label, "Color picker selected color");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::ColorPickerColor));
        assert_eq!(Target::ColorPickerColor.main_section(), Some(MainSection::ColorPicker));
    }

    #[test]
    fn file_search_settings_routes_stock_collection_and_ripgrep_targets() {
        use super::settings_file_search::Control;
        let catalog = SettingsCatalog::default();
        for (query, id, field) in [
            ("global file search roots", "plugin.file_search.global_roots", Control::Roots),
            ("ripgrep", "plugin.file_search.ripgrep", Control::Ripgrep),
        ] {
            let entry = catalog.search(query).into_iter().find(|entry| entry.id.as_str() == id).unwrap();
            let target = Target::from_id(entry.id.as_str()).unwrap();
            assert_eq!(target, Target::FileSearch(field));
            assert_eq!(target.main_section(), Some(MainSection::FileSearch));
        }
    }

    #[::core::prelude::v1::test]
    fn theme_settings_search_routes_to_launcher_appearance() {
        let catalog = SettingsCatalog::default();
        let entry = catalog.search("theme settings").into_iter()
            .find(|entry| entry.id.as_str() == ids::LAUNCHER_THEME_SETTINGS)
            .expect("the stock Theme Settings entry is searchable");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::Theme));
        assert_eq!(Target::Theme.main_section(), Some(MainSection::LauncherWindow));
        for id in ["theme.mode", "theme.saved_palette", "theme.text_color", "theme.typography_scale"] {
            let entry = catalog.entries().iter().find(|entry| entry.id.as_str() == id).unwrap();
            let target = Target::from_id(entry.id.as_str()).unwrap();
            assert!(matches!(target, Target::ThemeField(_)), "{id}");
            assert_eq!(target.main_section(), Some(MainSection::LauncherWindow));
        }
        assert_eq!(Target::from_id("theme.unknown"), None);
    }

    #[test]
    fn diff_settings_search_routes_five_stock_fields_to_distinct_controls() {
        let catalog = SettingsCatalog::default();
        for (query, id, target) in [
            ("Wrap diff text", "plugin.diff.wrap_text", Target::DiffWrapText),
            ("Diff syntax highlighting", "plugin.diff.syntax_highlighting", Target::DiffSyntaxHighlighting),
            ("Ignore whitespace in diffs", "plugin.diff.ignore_whitespace", Target::DiffIgnoreWhitespace),
            ("Case-sensitive diff matching", "plugin.diff.case_sensitive", Target::DiffCaseSensitive),
            ("Diff pane split", "plugin.diff.pane_split", Target::DiffPaneSplit),
        ] {
            let entry = catalog.search(query).into_iter().find(|entry| entry.id.as_str() == id)
                .expect("the stock Diff setting is searchable");
            assert_eq!(Target::from_id(entry.id.as_str()), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Diff));
        }
    }

    #[test]
    fn stopwatch_settings_search_routes_precision_and_refresh_to_distinct_controls() {
        let catalog = SettingsCatalog::default();
        for (query, id, target) in [
            ("Stopwatch precision", "plugin.stopwatch.precision", Target::StopwatchPrecision),
            ("Stopwatch refresh rate", "plugin.stopwatch.refresh_rate", Target::StopwatchRefreshRate),
        ] {
            let entry = catalog.search(query).into_iter().find(|entry| entry.id.as_str() == id)
                .expect("the stock Stopwatch setting is searchable");
            assert_eq!(Target::from_id(entry.id.as_str()), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Stopwatch));
        }
        assert_eq!(MainSection::ORDER[9], MainSection::Stopwatch);
    }

    #[test]
    fn calculator_save_on_enter_routes_stock_settings_search_to_its_mounted_control() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let entry = catalog.search("calculator save on enter").into_iter()
            .find(|entry| entry.id.as_str() == "plugin.calculator.save_on_enter")
            .expect("the stock Calculator Settings search entry is registered");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::CalculatorSaveOnEnter));
        assert_eq!(Target::CalculatorSaveOnEnter.main_section(), Some(MainSection::Calculator));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_enabled_search_routes_to_the_stock_checkbox() {
        let catalog = SettingsCatalog::default();
        for query in ["Enable mouse and keyboard macros", "Enable mouse/keyboard macros"] {
            let entry = catalog.search(query).into_iter()
                .find(|entry| entry.id.as_str() == "plugin.mkmacro.enabled")
                .expect("Both the catalog and checkbox labels must be searchable");
            assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::MkMacroEnabled));
        }
        assert_eq!(Target::MkMacroEnabled.main_section(), Some(MainSection::MkMacro));
    }

    #[::core::prelude::v1::test]
    fn history_limit_search_routes_to_the_mounted_slider() {
        let catalog = SettingsCatalog::default();
        let entry = catalog.search("history limit").into_iter()
            .find(|entry| entry.id.as_str() == "plugin.history.max_entries")
            .expect("History limit is searchable");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::HistoryLimit));
        assert_eq!(Target::HistoryLimit.main_section(), Some(MainSection::History));
    }

    #[test]
    fn shell_wezterm_search_routes_to_its_mounted_control() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let entry = catalog.search("shell open commands in wezterm").into_iter()
            .find(|entry| entry.id.as_str() == "plugin.shell.open_in_wezterm")
            .expect("Shell setting is searchable");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::ShellOpenInWezTerm));
        assert_eq!(Target::ShellOpenInWezTerm.main_section(), Some(MainSection::Shell));
    }

    #[::core::prelude::v1::test]
    fn browser_tabs_recalculate_routes_to_its_mounted_control() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let entry = catalog.search("browser tabs recalculate each query").into_iter()
            .find(|entry| entry.id.as_str() == "plugin.browser_tabs.recalculate_each_query")
            .expect("Browser Tabs setting is searchable");
        assert_eq!(Target::from_id(entry.id.as_str()), Some(Target::BrowserTabsRecalculate));
        assert_eq!(Target::BrowserTabsRecalculate.main_section(), Some(MainSection::BrowserTabs));
    }

    #[::core::prelude::v1::test]
    fn radial_tooltip_search_routes_to_mounted_controls() {
        let catalog = SettingsCatalog::default();
        for (query, id, target) in [
            ("radial tooltip scope", "radial.tooltip_scope", Target::RadialScope),
            ("radial tooltip delay", "radial.tooltip_delay", Target::RadialDelay),
            ("radial expected layout diagnostics", "radial.expected_layout_diagnostics", Target::RadialDiagnostics),
        ] {
            let entry = catalog.search(query).into_iter().find(|entry| entry.id.as_str() == id).unwrap();
            assert_eq!(Target::from_id(entry.id.as_str()), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Radial));
        }
    }

    #[::core::prelude::v1::test]
    fn radial_general_controls_route_to_the_radial_section() {
        let catalog = SettingsCatalog::default();
        for (id, target) in [
            ("radial.enabled", Target::RadialEnabled),
            ("radial.shared_tap_hold", Target::RadialShared),
            ("radial.hold_threshold", Target::RadialThreshold),
            ("radial.default_menu", Target::RadialMenu),
            ("radial.default_interaction", Target::RadialInteraction),
            ("radial.default_submenu_presentation", Target::RadialSubmenu),
            ("radial.restore_submenu_presentation", Target::RadialRestoreSubmenu),
            ("radial.safety_policy", Target::RadialSafety),
            ("radial.global_item_inputs", Target::RadialGlobalInputs),
            ("radial.default_item_input_scope", Target::RadialInputScope),
        ] {
            assert!(catalog.entry(id).is_some());
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Radial));
        }
    }

    #[test]
    fn paste_playback_settings_uses_the_stock_typed_section() {
        assert_eq!(Target::from_id(ids::SECTION_PASTE_SEQUENCES), Some(Target::PasteSequences));
        assert_eq!(Target::PasteSequences.main_section(), Some(MainSection::PasteSequences));
    }

    #[test]
    fn settings_navigation_playback_controls_keep_distinct_stock_targets() {
        let catalog = SettingsCatalog::default();
        for (id, target) in [
            (ids::PASTE_NEXT_ENABLED, Target::PasteNextEnabled),
            (ids::PASTE_NEXT_HOTKEY, Target::PasteNextHotkey),
            (ids::PASTE_CANCEL_ENABLED, Target::PasteCancelEnabled),
            (ids::PASTE_CANCEL_HOTKEY, Target::PasteCancelHotkey),
            (ids::PASTE_ESCAPE_CANCEL, Target::PasteEscapeCancel),
            (ids::PASTE_KEEP_VISIBLE, Target::PasteKeepVisible),
        ] {
            assert!(catalog.entry(id).is_some());
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::PasteSequences));
        }
    }

    #[test]
    fn typed_target_scroll_indexes_match_floating_settings_body_children() {
        let target_scroll_item = |target: Target| target.main_section().and_then(|section| section.scroll_item(|_| true));
        assert_eq!(target_scroll_item(Target::LauncherHotkey), Some(2));
        assert_eq!(target_scroll_item(Target::Autocomplete), Some(5));
        assert_eq!(target_scroll_item(Target::StaticY), Some(4));
        assert_eq!(target_scroll_item(Target::PreserveCommand), Some(6));
        assert_eq!(target_scroll_item(Target::CalculationPadRememberSource), Some(6));
        assert_eq!(target_scroll_item(Target::OmniCategories), Some(9));
        assert_eq!(target_scroll_item(Target::ColorPickerColor), Some(9));
        assert_eq!(target_scroll_item(Target::CalculatorSaveOnEnter), Some(9));
        assert_eq!(target_scroll_item(Target::StopwatchPrecision), Some(9));
        assert_eq!(target_scroll_item(Target::StopwatchRefreshRate), Some(9));
        assert_eq!(target_scroll_item(Target::DiffPaneSplit), Some(9));
        assert_eq!(target_scroll_item(Target::DashboardEditor), Some(7));
        assert_eq!(MainSection::ActionsFeedback.scroll_item(|section| section != MainSection::Hotkeys), Some(5));
    }

    #[test]
    fn dashboard_search_targets_reveal_the_dashboard_section() {
        use multi_launcher::settings::ScopedSetting as Field;
        use super::ids;
        for (id, target, field) in [
            (ids::DASHBOARD_ENABLED, Target::DashboardEnabled, Field::DashboardEnabled),
            (ids::DASHBOARD_PATH, Target::DashboardConfigPath, Field::DashboardConfigPath),
            (ids::DASHBOARD_DEFAULT_LOCATION, Target::DashboardDefaultLocation, Field::DashboardDefaultLocation),
            (ids::DASHBOARD_SHOW_WHEN_EMPTY, Target::DashboardShowWhenEmpty, Field::DashboardShowWhenEmpty),
            (ids::DASHBOARD_REDUCE_WORK, Target::DashboardReduceWork, Field::ReduceDashboardWorkWhenUnfocused),
            (ids::DASHBOARD_DIAGNOSTICS, Target::DashboardDiagnostics, Field::ShowDashboardDiagnostics),
        ] {
            assert_eq!(Target::from_id(id), Some(target));
            assert_eq!(target.main_section(), Some(MainSection::Dashboard));
            assert_eq!(target.dashboard_field(), Some(field));
        }
        let catalog = SettingsCatalog::default();
        assert!(catalog.search("dashboard default location").iter().any(|entry|
            Target::from_id(entry.id.as_str()) == Some(Target::DashboardDefaultLocation)
        ));
        assert!(catalog.search("dashboard configuration path").iter().any(|entry|
            Target::from_id(entry.id.as_str()) == Some(Target::DashboardConfigPath)
        ));
        assert!(catalog.search("dashboard diagnostics").iter().any(|entry|
            Target::from_id(entry.id.as_str()) == Some(Target::DashboardDiagnostics)
        ));
        assert_eq!(Target::DashboardEditor.main_section(), Some(MainSection::Dashboard));
        assert_eq!(Target::DashboardEditor.dashboard_field(), None);
    }
}
