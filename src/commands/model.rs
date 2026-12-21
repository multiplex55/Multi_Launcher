use crate::actions::Action;
use crate::clipboard_modify::actions::{
    ClipboardModifyActionPayload, ClipboardModifySectionPayload,
};
use crate::common::entity_ref::EntityRef;
use crate::diff::query::DiffOpenPayload;
use crate::file_search::actions::{FileSearchModePayload, FileSearchStartPayload};
use crate::mouse_gestures::selection::{GestureFocusArgs, GestureToggleArgs};
use crate::paste_sequence::SequenceId;
use crate::persistence::{PersistentStoreId, RecoveryTarget};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationSource {
    Enter,
    Click,
    Dashboard,
    Gesture,
    Macro,
    HotFolder,
    RadialRelease,
    RadialShortcut,
    RadialHotstring,
    Hotkey,
}

impl ActivationSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Click => "click",
            Self::Dashboard => "dashboard",
            Self::Gesture => "gesture",
            Self::Macro => "macro",
            Self::HotFolder => "hot_folder",
            Self::RadialRelease => "radial_release",
            Self::RadialShortcut => "radial_shortcut",
            Self::RadialHotstring => "radial_hotstring",
            Self::Hotkey => "hotkey",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandInvocation {
    pub command: Command,
    pub original_action: Action,
    pub query_override: Option<String>,
    pub source: ActivationSource,
}

impl CommandInvocation {
    pub fn domain(&self) -> &'static str {
        self.command.domain()
    }
    pub fn kind_name(&self) -> &'static str {
        self.command.kind_name()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Launcher(LauncherCommand),
    Radial(RadialCommand),
    Query(QueryCommand),
    Dialog(DialogCommand),
    Calendar(CalendarCommand),
    Note(NoteCommand),
    Link(LinkCommand),
    Todo(TodoCommand),
    MouseGesture(MouseGestureCommand),
    MultiManager(MultiManagerCommand),
    FileSearch(FileSearchCommand),
    Diff(DiffCommand),
    ClipboardModify(ClipboardModifyCommand),
    Screenshot(ScreenshotCommand),
    Pinboard(PinboardCommand),
    Recording(RecordingCommand),
    ScreenDraw(ScreenDrawCommand),
    CoordinateTool(CoordinateToolCommand),
    Shell(ShellCommand),
    Clipboard(ClipboardCommand),
    Calculator(CalculatorCommand),
    Storage(StorageCommand),
    Timer(TimerCommand),
    System(SystemCommand),
    BrowserTab(BrowserTabCommand),
    Media(MediaCommand),
    Layout(LayoutCommand),
    Macro(MacroCommand),
    Crop(CropCommand),
    JsonUtility(JsonUtilityCommand),
    ZipExtractor(ZipExtractorCommand),
    XmlToolkit(XmlToolkitCommand),
    TableUtility(TableUtilityCommand),
    BatchRename(BatchRenameCommand),
    SearchReplace(SearchReplaceCommand),
    HashGenerator(HashGeneratorCommand),
    ColorPick(ColorPickCommand),
    Ocr(OcrCommand),
    Data(DataCommand),
    HotFolder(HotFolderCommand),
    PasteSequence(PasteSequenceCommand),
    ExplorerTabs(ExplorerTabsCommand),
    VirtualDesktop(VirtualDesktopCommand),
    External(ExternalCommand),
}

impl Command {
    pub fn domain(&self) -> &'static str {
        match self {
            Self::Launcher(_) => "launcher",
            Self::Radial(_) => "radial",
            Self::Query(_) => "query",
            Self::Dialog(_) => "dialog",
            Self::Calendar(_) => "calendar",
            Self::Note(_) => "note",
            Self::Link(_) => "link",
            Self::Todo(_) => "todo",
            Self::MouseGesture(_) => "mouse_gesture",
            Self::MultiManager(_) => "multi_manager",
            Self::FileSearch(_) => "file_search",
            Self::Diff(_) => "diff",
            Self::ClipboardModify(_) => "clipboard_modify",
            Self::Screenshot(_) => "screenshot",
            Self::Pinboard(_) => "pinboard",
            Self::Recording(_) => "recording",
            Self::ScreenDraw(_) => "screen_draw",
            Self::CoordinateTool(_) => "mouse",
            Self::Shell(_) => "shell",
            Self::Clipboard(_) => "clipboard",
            Self::Calculator(_) => "calculator",
            Self::Storage(_) => "storage",
            Self::Timer(_) => "timer",
            Self::System(_) => "system",
            Self::BrowserTab(_) => "browser_tab",
            Self::Media(_) => "media",
            Self::Layout(_) => "layout",
            Self::Macro(_) => "macro",
            Self::Crop(_) => "crop",
            Self::JsonUtility(_) => "json_utility",
            Self::ZipExtractor(_) => "zip_extractor",
            Self::XmlToolkit(_) => "xml_toolkit",
            Self::TableUtility(_) => "table_utility",
            Self::BatchRename(_) => "batch_rename",
            Self::SearchReplace(_) => "search_replace",
            Self::HashGenerator(_) => "hash_generator",
            Self::ColorPick(_) => "color_pick",
            Self::Ocr(_) => "ocr",
            Self::Data(_) => "data",
            Self::HotFolder(_) => "hotfolder",
            Self::PasteSequence(_) => "paste_sequence",
            Self::ExplorerTabs(_) => "explorer_tabs",
            Self::VirtualDesktop(_) => "virtual_desktop",
            Self::External(_) => "external",
        }
    }
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Launcher(v) => v.kind_name(),
            Self::Radial(v) => v.kind_name(),
            Self::Query(v) => v.kind_name(),
            Self::Dialog(v) => v.kind_name(),
            Self::Calendar(v) => v.kind_name(),
            Self::Note(v) => v.kind_name(),
            Self::Link(v) => v.kind_name(),
            Self::Todo(v) => v.kind_name(),
            Self::MouseGesture(v) => v.kind_name(),
            Self::MultiManager(v) => v.kind_name(),
            Self::FileSearch(v) => v.kind_name(),
            Self::Diff(v) => v.kind_name(),
            Self::ClipboardModify(v) => v.kind_name(),
            Self::Screenshot(v) => v.kind_name(),
            Self::Pinboard(v) => v.kind_name(),
            Self::Recording(v) => v.kind_name(),
            Self::ScreenDraw(v) => v.kind_name(),
            Self::CoordinateTool(v) => v.kind_name(),
            Self::Shell(v) => v.kind_name(),
            Self::Clipboard(v) => v.kind_name(),
            Self::Calculator(v) => v.kind_name(),
            Self::Storage(v) => v.kind_name(),
            Self::Timer(v) => v.kind_name(),
            Self::System(v) => v.kind_name(),
            Self::BrowserTab(v) => v.kind_name(),
            Self::Media(v) => v.kind_name(),
            Self::Layout(v) => v.kind_name(),
            Self::Macro(v) => v.kind_name(),
            Self::Crop(v) => v.kind_name(),
            Self::JsonUtility(v) => v.kind_name(),
            Self::ZipExtractor(v) => v.kind_name(),
            Self::XmlToolkit(v) => v.kind_name(),
            Self::TableUtility(v) => v.kind_name(),
            Self::BatchRename(v) => v.kind_name(),
            Self::SearchReplace(v) => v.kind_name(),
            Self::HashGenerator(v) => v.kind_name(),
            Self::ColorPick(v) => v.kind_name(),
            Self::Ocr(v) => v.kind_name(),
            Self::Data(v) => v.kind_name(),
            Self::HotFolder(v) => v.kind_name(),
            Self::PasteSequence(v) => v.kind_name(),
            Self::ExplorerTabs(v) => v.kind_name(),
            Self::VirtualDesktop(v) => v.kind_name(),
            Self::External(v) => v.kind_name(),
        }
    }
}

macro_rules! kinds { ($t:ty, $($pat:pat => $name:literal),+ $(,)?) => { impl $t { pub fn kind_name(&self) -> &'static str { match self { $($pat => $name,)+ } } } }; }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenDrawCommand {
    Start,
    OpenToolbar,
    NewCapture,
    Ghost,
    Done,
    Clear,
    Close,
}

kinds!(ScreenDrawCommand,
    Self::Start => "start", Self::OpenToolbar => "toolbar",
    Self::NewCapture => "new_capture", Self::Ghost => "ghost",
    Self::Done => "done", Self::Clear => "clear", Self::Close => "close"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingCommand {
    Open,
    Stop,
}

kinds!(RecordingCommand, Self::Open => "open", Self::Stop => "stop");

#[derive(Clone, Debug, PartialEq)]
pub enum CoordinateToolCommand {
    Settings,
    Help,
    ToggleHud,
    SetHudEnabled(bool),
    SetSpace(crate::coordinate_tool::CoordinateSpace),
    SetHudDetail(crate::coordinate_tool::HudDetail),
    SetOffset(crate::coordinate_tool::CoordinateOffset),
    Freeze,
    Unfreeze,
    Copy,
    Pick,
    Cancel,
    HudHelp,
    ToggleCrosshair,
    SetCrosshairEnabled(bool),
    SetCrosshairColor(crate::coordinate_tool::CrosshairColor),
    SetCrosshairThickness(i32),
    SetCrosshairLength(i32),
    SetCrosshairGap(i32),
    SetCrosshairOpacity(f32),
    SetGuides(bool),
    SetContrast(bool),
    CrosshairHelp,
    ToggleHalo,
    SetHaloEnabled(bool),
    HaloHelp,
    ToggleZoom,
    SetZoomEnabled(bool),
    ZoomHelp,
    ToggleClick,
    SetClickEnabled(bool),
    ClickHelp,
    EffectsOff,
    Invalid { raw: String, error: String },
}

kinds!(CoordinateToolCommand,
    Self::Settings => "settings", Self::Help => "help",
    Self::ToggleHud => "toggle_hud", Self::SetHudEnabled(_) => "set_hud_enabled",
    Self::SetSpace(_) => "set_space", Self::SetHudDetail(_) => "set_hud_detail",
    Self::SetOffset(_) => "set_offset", Self::Freeze => "freeze", Self::Unfreeze => "unfreeze",
    Self::Copy => "copy", Self::Pick => "pick", Self::Cancel => "cancel",
    Self::HudHelp => "hud_help", Self::ToggleCrosshair => "toggle_crosshair",
    Self::SetCrosshairEnabled(_) => "set_crosshair_enabled", Self::SetCrosshairColor(_) => "set_crosshair_color",
    Self::SetCrosshairThickness(_) => "set_crosshair_thickness", Self::SetCrosshairLength(_) => "set_crosshair_length",
    Self::SetCrosshairGap(_) => "set_crosshair_gap", Self::SetCrosshairOpacity(_) => "set_crosshair_opacity", Self::SetGuides(_) => "set_guides",
    Self::SetContrast(_) => "set_contrast", Self::CrosshairHelp => "crosshair_help",
    Self::ToggleHalo => "toggle_halo", Self::SetHaloEnabled(_) => "set_halo_enabled", Self::HaloHelp => "halo_help",
    Self::ToggleZoom => "toggle_zoom", Self::SetZoomEnabled(_) => "set_zoom_enabled", Self::ZoomHelp => "zoom_help",
    Self::ToggleClick => "toggle_click", Self::SetClickEnabled(_) => "set_click_enabled", Self::ClickHelp => "click_help",
    Self::EffectsOff => "effects_off",
    Self::Invalid { .. } => "invalid"
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VirtualDesktopCommand {
    List,
    Current,
    Switch {
        target: String,
    },
    SwitchNext,
    SwitchPrevious,
    Create,
    CloseCurrent,
    Rename {
        target: String,
        name: String,
    },
    ActivateWindow {
        hwnd: usize,
    },
    MoveWindow {
        hwnd: usize,
        target: String,
        follow: bool,
    },
    MoveActiveWindow {
        target: String,
        follow: bool,
    },
    Launch(VirtualDesktopLaunchPayload),
    BindWorkspace {
        workspace_id: String,
        target: String,
        cached_name: Option<String>,
    },
    UnbindWorkspace {
        workspace_id: String,
    },
    Settings,
    Invalid {
        action: String,
        error: String,
    },
}

kinds!(VirtualDesktopCommand,
    Self::List => "list", Self::Current => "current", Self::Switch { .. } => "switch",
    Self::SwitchNext => "next", Self::SwitchPrevious => "previous", Self::Create => "create",
    Self::CloseCurrent => "close_current", Self::Rename { .. } => "rename",
    Self::ActivateWindow { .. } => "activate_window", Self::MoveWindow { .. } => "move_window",
    Self::MoveActiveWindow { .. } => "move_active_window", Self::Launch(_) => "launch",
    Self::BindWorkspace { .. } => "bind_workspace", Self::UnbindWorkspace { .. } => "unbind_workspace",
    Self::Settings => "settings", Self::Invalid { .. } => "invalid"
);

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopTargetPayload {
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopRenamePayload {
    pub target: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopWindowPayload {
    pub hwnd: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopMoveWindowPayload {
    pub hwnd: usize,
    pub target: String,
    #[serde(default)]
    pub follow: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopMoveActivePayload {
    pub target: String,
    #[serde(default)]
    pub follow: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopLaunchPayload {
    pub target: String,
    pub application: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default)]
    pub follow: bool,
    #[serde(default = "default_virtual_desktop_launch_timeout_ms")]
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualDesktopWorkspacePayload {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_name: Option<String>,
}

fn default_virtual_desktop_launch_timeout_ms() -> u64 {
    10_000
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherCommand {
    Toggle,
    Show { query: Option<String> },
    Hide,
    Focus,
    Restore,
}
kinds!(LauncherCommand, Self::Toggle => "toggle", Self::Show { .. } => "show", Self::Hide => "hide", Self::Focus => "focus", Self::Restore => "restore");

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "command", content = "target", rename_all = "snake_case")]
pub enum RadialCommand {
    ShowDefault,
    Show(String),
    Close,
    Edit,
    Skins,
}

kinds!(RadialCommand,
    Self::ShowDefault => "show_default", Self::Show(_) => "show",
    Self::Close => "close", Self::Edit => "edit", Self::Skins => "skins"
);

impl fmt::Display for RadialCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShowDefault => formatter.write_str("radial"),
            Self::Show(target) => write!(formatter, "radial show {target}"),
            Self::Close => formatter.write_str("radial close"),
            Self::Edit => formatter.write_str("radial edit"),
            Self::Skins => formatter.write_str("radial skins"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryCommand {
    Set {
        query: String,
        argument: Option<String>,
    },
    ExecuteFirst {
        query: String,
    },
}
kinds!(QueryCommand, Self::Set { .. } => "set", Self::ExecuteFirst { .. } => "execute_first");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogCommand {
    Qr { initial_text: Option<String> },
    RegexTester,
    CalculationPad,
    DateTimeStudio,
    DiagramStudio,
    MarkdownStudio,
    PasswordGenerator,
    Help,
    Convert,
    Settings,
    SettingsSearch { query: String },
    DashboardSettings,
    Theme,
    ImageCompare,
    DuplicateFinder,
    FolderSize,
    FileLock { path: Option<std::path::PathBuf> },
    Activity,
    FileOperationsCenter,
    DownloadsTriage,
    NotificationInbox,
}
kinds!(DialogCommand, Self::Qr { .. } => "qr", Self::RegexTester => "regex_tester", Self::CalculationPad => "calculation_pad", Self::DateTimeStudio => "date_time_studio", Self::DiagramStudio => "diagram_studio", Self::MarkdownStudio => "markdown_studio", Self::PasswordGenerator => "password_generator", Self::Help => "help", Self::Convert => "convert", Self::Settings => "settings", Self::SettingsSearch { .. } => "settings_search", Self::DashboardSettings => "dashboard_settings", Self::Theme => "theme", Self::ImageCompare => "image_compare", Self::DuplicateFinder => "duplicate_finder", Self::FolderSize => "folder_size", Self::FileLock { .. } => "file_lock", Self::Activity => "activity", Self::FileOperationsCenter => "file_operations_center", Self::DownloadsTriage => "downloads_triage", Self::NotificationInbox => "notification_inbox");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalendarCommand {
    Open { view: String },
    Jump { reference: String },
    Add { input: String },
    Search { input: String },
    Upcoming,
    Snooze { input: String },
}
kinds!(CalendarCommand, Self::Open { .. } => "open", Self::Jump { .. } => "jump", Self::Add { .. } => "add", Self::Search { .. } => "search", Self::Upcoming => "upcoming", Self::Snooze { .. } => "snooze");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteCommand {
    Dialog,
    GraphDialog {
        args: Option<String>,
    },
    UnusedAssets,
    Open {
        slug: String,
    },
    New {
        slug: String,
        template: Option<String>,
    },
    MalformedNew {
        raw: String,
        args: Option<String>,
        error: String,
    },
    TemplatesDisabled,
    Tags,
    OpenLink {
        link: String,
    },
    WrapLinks {
        slug: String,
    },
    Remove {
        slug: String,
    },
    Reload,
}
kinds!(NoteCommand, Self::Dialog => "dialog", Self::GraphDialog { .. } => "graph_dialog", Self::UnusedAssets => "unused_assets", Self::Open { .. } => "open", Self::New { .. } => "new", Self::MalformedNew { .. } => "malformed_new", Self::TemplatesDisabled => "templates_disabled", Self::Tags => "tags", Self::OpenLink { .. } => "open_link", Self::WrapLinks { .. } => "wrap_links", Self::Remove { .. } => "remove", Self::Reload => "reload");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkCommand {
    Open { id: String },
}
kinds!(LinkCommand, Self::Open { .. } => "open");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TodoCommand {
    Dialog,
    View,
    Add {
        text: String,
        priority: u8,
        tags: Vec<String>,
        refs: Vec<EntityRef>,
        toast_text: String,
    },
    SetPriority {
        index: usize,
        priority: u8,
    },
    SetTags {
        index: usize,
        tags: Vec<String>,
    },
    Remove {
        index: usize,
    },
    Done {
        index: usize,
    },
    Edit {
        index: usize,
    },
    Compatibility {
        kind: TodoCompatibilityKind,
    },
    Clear,
    Export,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TodoCompatibilityKind {
    Add { toast_text: String },
    SetPriority,
    SetTags,
    Remove,
    Done,
    Edit,
}
kinds!(TodoCommand, Self::Dialog => "dialog", Self::View => "view", Self::Add { .. } => "add", Self::SetPriority { .. } => "set_priority", Self::SetTags { .. } => "set_tags", Self::Remove { .. } => "remove", Self::Done { .. } => "done", Self::Edit { .. } => "edit", Self::Compatibility { .. } => "compatibility", Self::Clear => "clear", Self::Export => "export");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MouseGestureCommand {
    Dialog,
    Add,
    Binding,
    Focus { args: Option<GestureFocusArgs> },
    Settings,
    Toggle { args: Option<GestureToggleArgs> },
}
kinds!(MouseGestureCommand, Self::Dialog => "dialog", Self::Add => "add", Self::Binding => "binding", Self::Focus { .. } => "focus", Self::Settings => "settings", Self::Toggle { .. } => "toggle");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MultiManagerCommand {
    Open,
    Settings,
    Save,
    Reload,
    SendAllHome,
    Reconnect,
    SaveBindings,
    RestoreBindings,
    Import,
    RecaptureAll,
    Toggle(String),
    Home(String),
    Target(String),
    Capture(String),
    Disable(String),
    Enable(String),
}
kinds!(MultiManagerCommand, Self::Open => "open", Self::Settings => "settings", Self::Save => "save", Self::Reload => "reload", Self::SendAllHome => "send_all_home", Self::Reconnect => "reconnect", Self::SaveBindings => "save_bindings", Self::RestoreBindings => "restore_bindings", Self::Import => "import", Self::RecaptureAll => "recapture_all", Self::Toggle(_) => "toggle", Self::Home(_) => "home", Self::Target(_) => "target", Self::Capture(_) => "capture", Self::Disable(_) => "disable", Self::Enable(_) => "enable");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileSearchCommand {
    Open,
    Cancel,
    SetMode(FileSearchModePayload),
    Start(FileSearchStartPayload),
    Invalid { raw: String, error: String },
}
kinds!(FileSearchCommand, Self::Open => "open", Self::Cancel => "cancel", Self::SetMode(_) => "set_mode", Self::Start(_) => "start", Self::Invalid { .. } => "invalid");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffCommand {
    Open(DiffOpenPayload),
    Invalid { raw: String, error: String },
}
kinds!(DiffCommand, Self::Open(_) => "open", Self::Invalid { .. } => "invalid");
#[derive(Clone, Debug, PartialEq)]
pub enum ClipboardModifyCommand {
    Open {
        section: ClipboardModifySectionPayload,
    },
    Execute {
        payload: Option<ClipboardModifyActionPayload>,
        raw_argument: Option<String>,
        payload_error: Option<String>,
    },
    Undo {
        raw_argument: Option<String>,
    },
    Error {
        message: String,
    },
}
kinds!(ClipboardModifyCommand, Self::Open { .. } => "open", Self::Execute { .. } => "execute", Self::Undo { .. } => "undo", Self::Error { .. } => "error");
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotMode {
    Window,
    Region,
    Desktop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotDestination {
    Editor,
    Clipboard,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotMarkup {
    Rectangle,
    Pen,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotCompatibility {
    Shared,
    GuiOnly,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotDelay {
    ThreeSeconds,
    FiveSeconds,
    TenSeconds,
}
impl ScreenshotDelay {
    pub const fn duration(self) -> std::time::Duration {
        match self {
            Self::ThreeSeconds => std::time::Duration::from_secs(3),
            Self::FiveSeconds => std::time::Duration::from_secs(5),
            Self::TenSeconds => std::time::Duration::from_secs(10),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenshotCommand {
    Capture {
        mode: ScreenshotMode,
        destination: ScreenshotDestination,
        markup: ScreenshotMarkup,
        compatibility: ScreenshotCompatibility,
    },
    Schedule {
        delay: ScreenshotDelay,
        mode: ScreenshotMode,
        destination: ScreenshotDestination,
        markup: ScreenshotMarkup,
    },
    CancelDelayed,
    InvalidDelayed {
        raw: String,
    },
    UnknownMode {
        raw: String,
    },
}
kinds!(ScreenshotCommand, Self::Capture { .. } => "capture", Self::Schedule { .. } => "schedule", Self::CancelDelayed => "cancel_delayed", Self::InvalidDelayed { .. } => "invalid_delayed", Self::UnknownMode { .. } => "unknown_mode");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinboardCommand {
    Capture,
    List,
    Live,
    Unknown { raw: String },
}
kinds!(PinboardCommand, Self::Capture => "capture", Self::List => "list", Self::Live => "live", Self::Unknown { .. } => "unknown");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellCommand {
    Dialog,
    TaskManager,
    Run { command: String, keep_open: bool },
    Add { name: String, args: String },
    Remove { name: String },
}
kinds!(ShellCommand, Self::Dialog => "dialog", Self::TaskManager => "task_manager", Self::Run { .. } => "run", Self::Add { .. } => "add", Self::Remove { .. } => "remove");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardCommand {
    Dialog,
    Clear,
    Copy { index: usize },
    SetText { text: String },
    CopyGeneratedPassword { length: usize },
}
kinds!(ClipboardCommand, Self::Dialog => "dialog", Self::Clear => "clear", Self::Copy { .. } => "copy", Self::SetText { .. } => "set_text", Self::CopyGeneratedPassword { .. } => "copy_generated_password");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalculatorCommand {
    CopyResult {
        result: String,
        expression: Option<String>,
    },
    CopyHistory {
        index: usize,
    },
}
kinds!(CalculatorCommand, Self::CopyResult { .. } => "copy_result", Self::CopyHistory { .. } => "copy_history");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageCommand {
    BookmarkDialog,
    BookmarkAdd(String),
    BookmarkRemove(String),
    FolderAdd(String),
    FolderRemove(String),
    HistoryClear,
    HistoryLaunch(usize),
    SnippetAdd {
        alias: String,
        text: String,
    },
    SnippetRun(String),
    InvalidSnippetRun,
    SnippetEdit(String),
    SnippetRemove(String),
    SnippetDialog,
    FavoriteAdd {
        label: String,
        command: String,
        args: Option<String>,
    },
    FavoriteRemove(String),
    FavoriteDialog(String),
    TempfileNew(Option<String>),
    TempfileDialog,
    TempfileOpen,
    TempfileOpenFile(String),
    TempfileClear,
    TempfileRemove(String),
    TempfileAlias {
        path: String,
        alias: String,
    },
    InvalidTempfileAlias,
    RecycleClean,
}
kinds!(StorageCommand, Self::BookmarkDialog => "bookmark_dialog", Self::BookmarkAdd(_) => "bookmark_add", Self::BookmarkRemove(_) => "bookmark_remove", Self::FolderAdd(_) => "folder_add", Self::FolderRemove(_) => "folder_remove", Self::HistoryClear => "history_clear", Self::HistoryLaunch(_) => "history_launch", Self::SnippetAdd { .. } => "snippet_add", Self::SnippetRun(_) => "snippet_run", Self::InvalidSnippetRun => "invalid_snippet_run", Self::SnippetEdit(_) => "snippet_edit", Self::SnippetRemove(_) => "snippet_remove", Self::SnippetDialog => "snippet_dialog", Self::FavoriteAdd { .. } => "favorite_add", Self::FavoriteRemove(_) => "favorite_remove", Self::FavoriteDialog(_) => "favorite_dialog", Self::TempfileNew(_) => "tempfile_new", Self::TempfileDialog => "tempfile_dialog", Self::TempfileOpen => "tempfile_open", Self::TempfileOpenFile(_) => "tempfile_open_file", Self::TempfileClear => "tempfile_clear", Self::TempfileRemove(_) => "tempfile_remove", Self::TempfileAlias { .. } => "tempfile_alias", Self::InvalidTempfileAlias => "invalid_tempfile_alias", Self::RecycleClean => "recycle_clean");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimerCommand {
    TimerDialog,
    AlarmDialog,
    Cancel(u64),
    Pause(u64),
    Resume(u64),
    InvalidCancel,
    InvalidPause,
    InvalidResume,
    Start { duration: String, name: String },
    AlarmSet { time: String, name: String },
    StopwatchPause(u64),
    StopwatchResume(u64),
    StopwatchStop(u64),
    StopwatchStart(String),
    StopwatchShow(u64),
}
kinds!(TimerCommand, Self::TimerDialog => "timer_dialog", Self::AlarmDialog => "alarm_dialog", Self::Cancel(_) => "cancel", Self::Pause(_) => "pause", Self::Resume(_) => "resume", Self::InvalidCancel => "invalid_cancel", Self::InvalidPause => "invalid_pause", Self::InvalidResume => "invalid_resume", Self::Start { .. } => "start", Self::AlarmSet { .. } => "alarm_set", Self::StopwatchPause(_) => "stopwatch_pause", Self::StopwatchResume(_) => "stopwatch_resume", Self::StopwatchStop(_) => "stopwatch_stop", Self::StopwatchStart(_) => "stopwatch_start", Self::StopwatchShow(_) => "stopwatch_show");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SystemCommand {
    BrightnessDialog,
    VolumeDialog,
    CpuList(usize),
    InvalidCpuList,
    Shutdown,
    Reboot,
    Lock,
    Logoff,
    Unknown(String),
    ProcessKill(u32),
    ProcessSwitch(u32),
    WindowSwitch(isize),
    WindowClose(isize),
    Brightness(u32),
    Volume(u32),
    ProcessVolume { pid: u32, level: u32 },
    ProcessToggleMute(u32),
    MuteActive,
    ToggleMute,
    PowerPlan(String),
    Keys(String),
}
kinds!(SystemCommand, Self::BrightnessDialog => "brightness_dialog", Self::VolumeDialog => "volume_dialog", Self::CpuList(_) => "cpu_list", Self::InvalidCpuList => "invalid_cpu_list", Self::Shutdown => "shutdown", Self::Reboot => "reboot", Self::Lock => "lock", Self::Logoff => "logoff", Self::Unknown(_) => "unknown", Self::ProcessKill(_) => "process_kill", Self::ProcessSwitch(_) => "process_switch", Self::WindowSwitch(_) => "window_switch", Self::WindowClose(_) => "window_close", Self::Brightness(_) => "brightness", Self::Volume(_) => "volume", Self::ProcessVolume { .. } => "process_volume", Self::ProcessToggleMute(_) => "process_toggle_mute", Self::MuteActive => "mute_active", Self::ToggleMute => "toggle_mute", Self::PowerPlan(_) => "power_plan", Self::Keys(_) => "keys");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserTabCommand {
    Switch(Vec<i32>),
    InvalidSwitch,
    Cache,
    Clear,
}
kinds!(BrowserTabCommand, Self::Switch(_) => "switch", Self::InvalidSwitch => "invalid_switch", Self::Cache => "cache", Self::Clear => "clear");
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Next,
    Previous,
}
kinds!(MediaCommand, Self::Play => "play", Self::Pause => "pause", Self::Next => "next", Self::Previous => "previous");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutCommand {
    Save { name: String, flags: Option<String> },
    Load { name: String, flags: Option<String> },
    Show { name: String, flags: Option<String> },
    Remove { name: String, flags: Option<String> },
    List { flags: Option<String> },
    Edit,
}
kinds!(LayoutCommand, Self::Save { .. } => "save", Self::Load { .. } => "load", Self::Show { .. } => "show", Self::Remove { .. } => "remove", Self::List { .. } => "list", Self::Edit => "edit");
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MacroCommand {
    LegacyDialog,
    MkDialog,
    RunLegacy(String),
    MkRun(u64),
    MkPause,
    MkResume,
    MkStop,
    MkRecord,
    MkRecordStop,
    Invalid { raw: String },
}
kinds!(MacroCommand, Self::LegacyDialog => "legacy_dialog", Self::MkDialog => "mk_dialog", Self::RunLegacy(_) => "run_legacy", Self::MkRun(_) => "mk_run", Self::MkPause => "mk_pause", Self::MkResume => "mk_resume", Self::MkStop => "mk_stop", Self::MkRecord => "mk_record", Self::MkRecordStop => "mk_record_stop", Self::Invalid { .. } => "invalid");
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropCommand {
    Image,
    Screenshot,
}
kinds!(CropCommand, Self::Image => "image", Self::Screenshot => "screenshot");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonUtilityIntent {
    General,
    Format,
    Minify,
}

impl JsonUtilityIntent {
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "Format or Minify",
            Self::Format => "Format",
            Self::Minify => "Minify",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonUtilityCommand {
    Open { intent: JsonUtilityIntent },
}

kinds!(JsonUtilityCommand, Self::Open { .. } => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZipExtractorCommand {
    Open,
}

kinds!(ZipExtractorCommand, Self::Open => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmlToolkitCommand {
    Open,
}

kinds!(XmlToolkitCommand, Self::Open => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableUtilityCommand {
    Open {
        profile: crate::table_utility::TableUtilityProfile,
    },
}

kinds!(TableUtilityCommand, Self::Open { .. } => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchRenameCommand {
    Open,
}

kinds!(BatchRenameCommand, Self::Open => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchReplaceCommand {
    Open,
}

kinds!(SearchReplaceCommand, Self::Open => "open");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotFolderCommand {
    Open,
    Pause,
    Resume,
}

kinds!(HotFolderCommand, Self::Open => "open", Self::Pause => "pause", Self::Resume => "resume");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashGeneratorCommand {
    Open,
}

kinds!(HashGeneratorCommand, Self::Open => "open");

/// User-facing data maintenance commands.
///
/// Recovery is intentionally nested under this domain instead of extending
/// [`StorageCommand`], whose established meaning is launcher catalog data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataCommand {
    Dialog,
    Health,
    Backup,
    OpenFolder,
    Recovery(DataRecoveryCommand),
    Invalid { raw: String, error: String },
}

impl DataCommand {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Dialog => "dialog",
            Self::Health => "health",
            Self::Backup => "backup",
            Self::OpenFolder => "folder",
            Self::Recovery(command) => command.kind_name(),
            Self::Invalid { .. } => "invalid",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataDialogFocus {
    Overview,
    Health,
}

/// Proof that a destructive recovery request came from an explicit UI
/// confirmation step. Raw action parsing cannot produce this token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataRecoveryConfirmation(());

impl DataRecoveryConfirmation {
    /// Minted only by the crate-owned confirmation UI after the user accepts
    /// the destructive recovery prompt.
    pub(crate) fn from_explicit_user_confirmation() -> Self {
        Self(())
    }
}

/// Recovery requests are constructed by the Data & Recovery UI after the user
/// has selected a typed catalog store and explicitly confirmed the operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataRecoveryCommand {
    Restore {
        target: RecoveryTarget,
        snapshot_id: String,
        confirmation: DataRecoveryConfirmation,
    },
    Reset {
        store_id: PersistentStoreId,
        confirmation: DataRecoveryConfirmation,
    },
}

impl DataRecoveryCommand {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Restore { .. } => "restore",
            Self::Reset { .. } => "reset",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalNamespace {
    Favorite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalCommand {
    pub target: String,
    pub args: Option<String>,
    pub namespace: Option<ExternalNamespace>,
}
kinds!(ExternalCommand, Self { .. } => "launch");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPickCommand {
    Pick,
}
kinds!(ColorPickCommand, Self::Pick => "pick");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrCommand {
    Start,
}
kinds!(OcrCommand, Self::Start => "start");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteSequenceCommand {
    Open,
    Run(SequenceId),
    Start,
    Next,
    Cancel,
    InvalidRun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerTabsCommand {
    Open,
    Run(crate::explorer_tabs::FolderListId),
    Cancel,
}
kinds!(ExplorerTabsCommand,
    Self::Open => "open", Self::Run(_) => "run", Self::Cancel => "cancel"
);
kinds!(PasteSequenceCommand,
    Self::Open => "open",
    Self::Run(_) => "run",
    Self::Start => "start",
    Self::Next => "next",
    Self::Cancel => "cancel",
    Self::InvalidRun => "invalid_run"
);
