//! Checked persistence for supported plugin membership edits.
use super::*;
use crate::plugin::BuiltinIdentity;
use std::collections::HashSet;
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatelessPlugin {
    DateArithmetic,
    BaseConvert,
    UnitConvert,
    TextCase,
    Google,
    Wikipedia,
    Youtube,
    Reddit,
    Runescape,
    Weather,
    History,
    Tempfile,
    Timer,
    HashGenerator,
    DiagramStudio,
    JsonUtility,
    XmlToolkit,
    RegexTester,
    TableUtility,
    Csv,
    Help,
    Activity,
    MarkdownStudio,
    Emoji,
    AsciiArt,
    Lorem,
    ConvertPanel,
    Qr,
    Crop,
    FolderSize,
    BatchRename,
    SearchReplace,
    DuplicateFinder,
    ImageCompare,
    Ocr,
    DropCalc,
    SettingsPanel,
    Keys,
    Random,
    Data,
    Brightness,
    Volume,
    ExplorerTabs,
    LegacyMacros,
    Link,
    Mouse,
    ColorPicker,
    Stopwatch,
    Pinboard,
    #[cfg(windows)]
    ZipExtractor,
    #[cfg(windows)]
    FileLock,
    #[cfg(windows)]
    DownloadsTriage,
    #[cfg(windows)]
    FileOperations,
}

impl StatelessPlugin {
    pub fn id(self) -> &'static str {
        match self {
            Self::DateArithmetic => {
                <crate::plugins::date_arithmetic::DateArithmeticPlugin as BuiltinIdentity>::ID
            }
            Self::BaseConvert => {
                <crate::plugins::base_convert::BaseConvertPlugin as BuiltinIdentity>::ID
            }
            Self::UnitConvert => {
                <crate::plugins::unit_convert::UnitConvertPlugin as BuiltinIdentity>::ID
            }
            Self::TextCase => <crate::plugins::text_case::TextCasePlugin as BuiltinIdentity>::ID,
            Self::Google => <crate::plugins_builtin::WebSearchPlugin as BuiltinIdentity>::ID,
            Self::Wikipedia => <crate::plugins::wikipedia::WikipediaPlugin as BuiltinIdentity>::ID,
            Self::Youtube => <crate::plugins::youtube::YoutubePlugin as BuiltinIdentity>::ID,
            Self::Reddit => <crate::plugins::reddit::RedditPlugin as BuiltinIdentity>::ID,
            Self::Runescape => <crate::plugins::runescape::RunescapeSearchPlugin as BuiltinIdentity>::ID,
            Self::Weather => <crate::plugins::weather::WeatherPlugin as BuiltinIdentity>::ID,
            Self::History => <crate::plugins::history::HistoryPlugin as BuiltinIdentity>::ID,
            Self::Tempfile => <crate::plugins::tempfile::TempfilePlugin as BuiltinIdentity>::ID,
            Self::Timer => <crate::plugins::timer::TimerPlugin as BuiltinIdentity>::ID,
            Self::HashGenerator => {
                <crate::plugins::hash_generator::HashGeneratorPlugin as BuiltinIdentity>::ID
            }
            Self::DiagramStudio => {
                <crate::plugins::diagram_studio::DiagramStudioPlugin as BuiltinIdentity>::ID
            }
            Self::JsonUtility => <crate::plugins::json_utility::JsonUtilityPlugin as BuiltinIdentity>::ID,
            Self::XmlToolkit => <crate::plugins::xml_toolkit::XmlToolkitPlugin as BuiltinIdentity>::ID,
            Self::RegexTester => <crate::plugins::regex_tester::RegexTesterPlugin as BuiltinIdentity>::ID,
            Self::TableUtility => <crate::plugins::table_utility::TableUtilityPlugin as BuiltinIdentity>::ID,
            Self::Csv => <crate::plugins::csv::CsvPlugin as BuiltinIdentity>::ID,
            Self::Help => <crate::plugins::help::HelpPlugin as BuiltinIdentity>::ID,
            Self::Activity => <crate::plugins::activity::ActivityPlugin as BuiltinIdentity>::ID,
            Self::MarkdownStudio => <crate::plugins::markdown_studio::MarkdownStudioPlugin as BuiltinIdentity>::ID,
            Self::Emoji => <crate::plugins::emoji::EmojiPlugin as BuiltinIdentity>::ID,
            Self::AsciiArt => <crate::plugins::asciiart::AsciiArtPlugin as BuiltinIdentity>::ID,
            Self::Lorem => <crate::plugins::lorem::LoremPlugin as BuiltinIdentity>::ID,
            Self::ConvertPanel => <crate::plugins::convert_panel::ConvertPanelPlugin as BuiltinIdentity>::ID,
            Self::Qr => <crate::plugins::qr::QrPlugin as BuiltinIdentity>::ID,
            Self::Crop => <crate::plugins::crop::CropPlugin as BuiltinIdentity>::ID,
            Self::FolderSize => <crate::plugins::folder_size::FolderSizePlugin as BuiltinIdentity>::ID,
            Self::BatchRename => <crate::plugins::batch_rename::BatchRenamePlugin as BuiltinIdentity>::ID,
            Self::SearchReplace => <crate::plugins::search_replace::SearchReplacePlugin as BuiltinIdentity>::ID,
            Self::DuplicateFinder => <crate::plugins::duplicate_finder::DuplicateFinderPlugin as BuiltinIdentity>::ID,
            Self::ImageCompare => <crate::plugins::image_compare::ImageComparePlugin as BuiltinIdentity>::ID,
            Self::Ocr => <crate::plugins::ocr::OcrPlugin as BuiltinIdentity>::ID,
            Self::DropCalc => <crate::plugins::dropcalc::DropCalcPlugin as BuiltinIdentity>::ID,
            Self::SettingsPanel => <crate::plugins::settings::SettingsPlugin as BuiltinIdentity>::ID,
            Self::Keys => <crate::plugins::keys::KeysPlugin as BuiltinIdentity>::ID,
            Self::Random => <crate::plugins::random::RandomPlugin as BuiltinIdentity>::ID,
            Self::Data => <crate::plugins::data::DataPlugin as BuiltinIdentity>::ID,
            Self::Brightness => <crate::plugins::brightness::BrightnessPlugin as BuiltinIdentity>::ID,
            Self::Volume => <crate::plugins::volume::VolumePlugin as BuiltinIdentity>::ID,
            Self::ExplorerTabs => <crate::plugins::explorer_tabs::ExplorerTabsPlugin as BuiltinIdentity>::ID,
            Self::LegacyMacros => <crate::plugins::macros::MacrosPlugin as BuiltinIdentity>::ID,
            Self::Link => <crate::plugins::link::LinkPlugin as BuiltinIdentity>::ID,
            Self::Mouse => <crate::plugins::mouse::MousePlugin as BuiltinIdentity>::ID,
            Self::ColorPicker => <crate::plugins::color_picker::ColorPickerPlugin as BuiltinIdentity>::ID,
            Self::Stopwatch => <crate::plugins::stopwatch::StopwatchPlugin as BuiltinIdentity>::ID,
            Self::Pinboard => <crate::plugins::pinboard::PinboardPlugin as BuiltinIdentity>::ID,
            #[cfg(windows)]
            Self::ZipExtractor => <crate::plugins::zip_extractor::ZipExtractorPlugin as BuiltinIdentity>::ID,
            #[cfg(windows)]
            Self::FileLock => <crate::plugins::file_lock::FileLockPlugin as BuiltinIdentity>::ID,
            #[cfg(windows)]
            Self::DownloadsTriage => <crate::plugins::downloads_triage::DownloadsTriagePlugin as BuiltinIdentity>::ID,
            #[cfg(windows)]
            Self::FileOperations => <crate::plugins::file_operations::FileOperationsPlugin as BuiltinIdentity>::ID,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [Self::DateArithmetic, Self::BaseConvert, Self::UnitConvert, Self::TextCase, Self::Google,
         Self::Wikipedia, Self::Youtube, Self::Reddit, Self::Runescape, Self::Weather,
         Self::History, Self::Tempfile, Self::Timer, Self::HashGenerator, Self::DiagramStudio,
         Self::JsonUtility, Self::XmlToolkit, Self::RegexTester, Self::TableUtility, Self::Csv,
         Self::Help, Self::Activity, Self::MarkdownStudio, Self::Emoji, Self::AsciiArt,
         Self::Lorem, Self::ConvertPanel, Self::Qr, Self::Crop, Self::FolderSize,
         Self::BatchRename, Self::SearchReplace, Self::DuplicateFinder,
         Self::ImageCompare, Self::Ocr, Self::DropCalc, Self::SettingsPanel, Self::Keys,
         Self::Random, Self::Data, Self::Brightness, Self::Volume, Self::ExplorerTabs, Self::LegacyMacros,
         Self::Link, Self::Mouse, Self::ColorPicker, Self::Stopwatch, Self::Pinboard,
         #[cfg(windows)] Self::ZipExtractor, #[cfg(windows)] Self::FileLock,
         #[cfg(windows)] Self::DownloadsTriage, #[cfg(windows)] Self::FileOperations]
            .into_iter().find(|plugin| plugin.id() == id)
    }
}

/// A plugin whose membership can be changed through the checked settings writer.
/// Runtime owners must separately apply the committed change to stateful plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginMembershipTarget {
    Stateless(StatelessPlugin),
    HotFolder,
    Snippets,
    Todo,
    ClipboardModify,
    MultiManager,
    MouseGestures,
    Favorites,
    Screenshot,
    Recording,
    ScreenDraw,
    Bookmarks,
    Folders,
    VirtualDesktop,
    Processes,
    Calculator,
    Windows,
    BrowserTabs,
    Network,
    FileSearch,
    Diff,
    Notes,
    OmniSearch,
    Calendar,
    Media,
    SysInfo,
    Recycle,
    System,
    Shell,
    TaskManager,
    Ip,
    Timestamp,
    NotificationInbox,
    Layout,
    PasteSequences,
    MkMacro,
    Missing,
}

impl From<StatelessPlugin> for PluginMembershipTarget {
    fn from(plugin: StatelessPlugin) -> Self { Self::Stateless(plugin) }
}

impl PluginMembershipTarget {
    pub fn id(self) -> &'static str {
        match self {
            Self::Stateless(plugin) => plugin.id(),
            Self::HotFolder => <crate::plugins::hotfolder::HotFolderPlugin as BuiltinIdentity>::ID,
            Self::Snippets => <crate::plugins::snippets::SnippetsPlugin as BuiltinIdentity>::ID,
            Self::Todo => <crate::plugins::todo::TodoPlugin as BuiltinIdentity>::ID,
            Self::ClipboardModify => <crate::plugins::clipboard_modify::ClipboardModifyPlugin as BuiltinIdentity>::ID,
            Self::MouseGestures => <crate::plugins::mouse_gestures::MouseGesturesPlugin as BuiltinIdentity>::ID,
            Self::Favorites => <crate::plugins::fav::FavPlugin as BuiltinIdentity>::ID,
            Self::Screenshot => <crate::plugins::screenshot::ScreenshotPlugin as BuiltinIdentity>::ID,
            Self::Recording => <crate::plugins::recording::RecordingPlugin as BuiltinIdentity>::ID,
            Self::ScreenDraw => <crate::plugins::screen_draw::ScreenDrawPlugin as BuiltinIdentity>::ID,
            Self::Bookmarks => <crate::plugins::bookmarks::BookmarksPlugin as BuiltinIdentity>::ID,
            Self::Folders => <crate::plugins::folders::FoldersPlugin as BuiltinIdentity>::ID,
            Self::VirtualDesktop => <crate::plugins::virtual_desktop::VirtualDesktopPlugin as BuiltinIdentity>::ID,
            Self::Processes => <crate::plugins::processes::ProcessesPlugin as BuiltinIdentity>::ID,
            Self::Calculator => <crate::plugins_builtin::CalculatorPlugin as BuiltinIdentity>::ID,
            Self::Windows => <crate::plugins::windows::WindowsPlugin as BuiltinIdentity>::ID,
            Self::BrowserTabs => <crate::plugins::browser_tabs::BrowserTabsPlugin as BuiltinIdentity>::ID,
            Self::Network => <crate::plugins::network::NetworkPlugin as BuiltinIdentity>::ID,
            Self::FileSearch => <crate::plugins::file_search::FileSearchPlugin as BuiltinIdentity>::ID,
            Self::Diff => <crate::plugins::diff::DiffPlugin as BuiltinIdentity>::ID,
            Self::Notes => <crate::plugins::note::NotePlugin as BuiltinIdentity>::ID,
            Self::OmniSearch => <crate::plugins::omni_search::OmniSearchPlugin as BuiltinIdentity>::ID,
            Self::Calendar => <crate::plugins::calendar::CalendarPlugin as BuiltinIdentity>::ID,
            Self::Media => <crate::plugins::media::MediaPlugin as BuiltinIdentity>::ID,
            Self::SysInfo => <crate::plugins::sysinfo::SysInfoPlugin as BuiltinIdentity>::ID,
            Self::Recycle => <crate::plugins::recycle::RecyclePlugin as BuiltinIdentity>::ID,
            Self::System => <crate::plugins::system::SystemPlugin as BuiltinIdentity>::ID,
            Self::Shell => <crate::plugins::shell::ShellPlugin as BuiltinIdentity>::ID,
            Self::TaskManager => <crate::plugins::task_manager::TaskManagerPlugin as BuiltinIdentity>::ID,
            Self::Ip => <crate::plugins::ip::IpPlugin as BuiltinIdentity>::ID,
            Self::Timestamp => <crate::plugins::timestamp::TimestampPlugin as BuiltinIdentity>::ID,
            Self::NotificationInbox => <crate::plugins::notification_inbox::NotificationInboxPlugin as BuiltinIdentity>::ID,
            Self::Layout => <crate::plugins::layout::LayoutPlugin as BuiltinIdentity>::ID,
            Self::PasteSequences => <crate::plugins::paste_sequence::PasteSequencePlugin as BuiltinIdentity>::ID,
            Self::MkMacro => <crate::plugins::mkmacro::MkMacroPlugin as BuiltinIdentity>::ID,
            Self::Missing => <crate::plugins::missing::MissingPlugin as BuiltinIdentity>::ID,
            Self::MultiManager => <crate::plugins::multi_manager::MultiManagerPlugin as BuiltinIdentity>::ID,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        if id == Self::HotFolder.id() { Some(Self::HotFolder) }
        else if id == Self::Snippets.id() { Some(Self::Snippets) }
        else if id == Self::Todo.id() { Some(Self::Todo) }
        else if id == Self::ClipboardModify.id() { Some(Self::ClipboardModify) }
        else if id == Self::MouseGestures.id() { Some(Self::MouseGestures) }
        else if id == Self::Favorites.id() { Some(Self::Favorites) }
        else if id == Self::Screenshot.id() { Some(Self::Screenshot) }
        else if id == Self::Recording.id() { Some(Self::Recording) }
        else if id == Self::ScreenDraw.id() { Some(Self::ScreenDraw) }
        else if id == Self::Bookmarks.id() { Some(Self::Bookmarks) }
        else if id == Self::Folders.id() { Some(Self::Folders) }
        else if id == Self::VirtualDesktop.id() { Some(Self::VirtualDesktop) }
        else if id == Self::Processes.id() { Some(Self::Processes) }
        else if id == Self::Calculator.id() { Some(Self::Calculator) }
        else if id == Self::Windows.id() { Some(Self::Windows) }
        else if id == Self::BrowserTabs.id() { Some(Self::BrowserTabs) }
        else if id == Self::Network.id() { Some(Self::Network) }
        else if id == Self::FileSearch.id() { Some(Self::FileSearch) }
        else if id == Self::Diff.id() { Some(Self::Diff) }
        else if id == Self::Notes.id() { Some(Self::Notes) }
        else if id == Self::OmniSearch.id() { Some(Self::OmniSearch) }
        else if id == Self::Calendar.id() { Some(Self::Calendar) }
        else if id == Self::Media.id() { Some(Self::Media) }
        else if id == Self::SysInfo.id() { Some(Self::SysInfo) }
        else if id == Self::Recycle.id() { Some(Self::Recycle) }
        else if id == Self::System.id() { Some(Self::System) }
        else if id == Self::Shell.id() { Some(Self::Shell) }
        else if id == Self::TaskManager.id() { Some(Self::TaskManager) }
        else if id == Self::Ip.id() { Some(Self::Ip) }
        else if id == Self::Timestamp.id() { Some(Self::Timestamp) }
        else if id == Self::NotificationInbox.id() { Some(Self::NotificationInbox) }
        else if id == Self::Layout.id() { Some(Self::Layout) }
        else if id == Self::PasteSequences.id() { Some(Self::PasteSequences) }
        else if id == Self::MkMacro.id() { Some(Self::MkMacro) }
        else if id == Self::Missing.id() { Some(Self::Missing) }
        else if id == Self::MultiManager.id() { Some(Self::MultiManager) }
        else { StatelessPlugin::from_id(id).map(Self::Stateless) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMembershipSnapshot {
    pub enabled: Option<HashSet<String>>,
    pub plugin_dirs: Option<Vec<String>>,
    path: std::path::PathBuf,
    raw: Option<String>,
    positional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMembershipRequest {
    pub plugin: PluginMembershipTarget,
    pub enabled: bool,
    /// The user reviewed conversion of implicit all-enabled membership to an explicit set.
    pub reviewed_all_to_explicit: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginMembershipError {
    ReviewRequired,
    PluginDirectoriesConfigured,
    InvalidRequest,
    Conflict,
    Canceled,
    Store(String),
    CommittedUnverified(String),
}
impl std::fmt::Display for PluginMembershipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReviewRequired => {
                f.write_str("Review conversion to an explicit plugin list before saving")
            }
            Self::PluginDirectoriesConfigured => {
                f.write_str("Plugin directories are configured; membership cannot be edited here")
            }
            Self::InvalidRequest => {
                f.write_str("Plugin membership is already in the requested state")
            }
            Self::Conflict => {
                f.write_str("Plugin membership or Settings changed; reload before saving")
            }
            Self::Canceled => f.write_str("Plugin membership save was canceled"),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Plugin membership was written but could not be verified: {error}"
            ),
        }
    }
}
impl std::error::Error for PluginMembershipError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMembershipAcknowledgement {
    pub snapshot: PluginMembershipSnapshot,
}

impl PluginMembershipSnapshot {
    /// Preview the exact new set without reading or writing Settings.
    pub fn propose(
        &self,
        request: PluginMembershipRequest,
    ) -> Result<HashSet<String>, PluginMembershipError> {
        if self
            .plugin_dirs
            .as_ref()
            .is_some_and(|dirs| !dirs.is_empty())
        {
            return Err(PluginMembershipError::PluginDirectoriesConfigured);
        }
        let id = request.plugin.id();
        let mut enabled = match &self.enabled {
            Some(enabled) => enabled.clone(),
            None if request.enabled => return Err(PluginMembershipError::InvalidRequest),
            None if !request.reviewed_all_to_explicit => {
                return Err(PluginMembershipError::ReviewRequired);
            }
            None => crate::plugin::builtin_plugin_ids()
                .iter()
                .map(|id| (*id).to_owned())
                .collect(),
        };
        let changed = if request.enabled {
            enabled.insert(id.to_owned())
        } else {
            enabled.remove(id)
        };
        if !changed {
            return Err(PluginMembershipError::InvalidRequest);
        }
        Ok(enabled)
    }
}

enum Root {
    Object(RawSettingsObject),
    Positional(Vec<Box<serde_json::value::RawValue>>),
}

fn source(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
fn root(bytes: Option<&[u8]>) -> anyhow::Result<Root> {
    match bytes {
        None => Ok(Root::Object(RawSettingsObject::new())),
        Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => {
            Ok(Root::Object(RawSettingsObject::new()))
        }
        Some(bytes)
            if bytes
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace())
                == Some(b'[') =>
        {
            Ok(Root::Positional(serde_json::from_slice(bytes)?))
        }
        Some(bytes) => Ok(Root::Object(super::omni_preferences::unique_object(
            std::str::from_utf8(bytes)?,
        )?)),
    }
}
fn inspect(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    PluginMembershipSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let settings = parse_effective_settings(path, bytes.unwrap_or_default())?;
    let fields = super::omni_preferences::ordered_fields(&settings)?;
    let position = fields
        .iter()
        .position(|(name, _)| name == "enabled_plugins")
        .ok_or_else(|| anyhow::anyhow!("Settings schema has no plugin membership"))?;
    let raw = match root {
        Root::Object(root) => root.get("enabled_plugins"),
        Root::Positional(root) => root.get(position),
    }
    .map(|value| value.get().to_owned());
    Ok((
        PluginMembershipSnapshot {
            enabled: settings.enabled_plugins,
            plugin_dirs: settings.plugin_dirs,
            path: path.to_owned(),
            raw,
            positional: matches!(root, Root::Positional(_)),
        },
        position,
        fields,
    ))
}

impl Settings {
    /// Restore only the exact membership leaf written by a route transaction.
    /// Other Settings changes are retained. A conflicting membership is never overwritten.
    pub fn restore_plugin_membership_checked(
        path: &Path, written: &PluginMembershipSnapshot, prior: &PluginMembershipSnapshot,
    ) -> Result<(), PluginMembershipError> {
        let _guard = transaction_guard();
        let store = |error: &dyn std::fmt::Display| PluginMembershipError::Store(error.to_string());
        let bytes = source(path).map_err(|error| store(&error))?;
        let mut parsed = root(bytes.as_deref()).map_err(|error| store(&error))?;
        let (actual, position, _) = inspect(path, bytes.as_deref(), &parsed).map_err(|error| store(&error))?;
        if actual != *written || prior.path != written.path || prior.plugin_dirs != written.plugin_dirs
            || prior.positional != written.positional {
            return Err(PluginMembershipError::Conflict);
        }
        let raw = prior.raw.as_ref().map(|raw| serde_json::value::RawValue::from_string(raw.clone()))
            .transpose().map_err(|error| store(&error))?;
        match &mut parsed {
            Root::Object(object) => {
                if let Some(raw) = raw { object.insert("enabled_plugins".into(), raw); }
                else { object.remove("enabled_plugins"); }
            }
            Root::Positional(values) => {
                if let Some(raw) = raw {
                    *values.get_mut(position).ok_or(PluginMembershipError::Conflict)? = raw;
                } else if values.len() == position + 1 {
                    values.truncate(position);
                } else {
                    return Err(PluginMembershipError::Conflict);
                }
            }
        }
        let candidate = match &parsed {
            Root::Object(object) => serde_json::to_vec(object),
            Root::Positional(values) => serde_json::to_vec(values),
        }.map_err(|error| store(&error))?;
        let (restored, _, _) = inspect(path, Some(&candidate), &parsed).map_err(|error| store(&error))?;
        if restored != *prior { return Err(PluginMembershipError::Conflict); }
        crate::common::atomic_file::save_atomic_if(path, &candidate, || source(path).ok().as_ref() == Some(&bytes))
            .map_err(|error| store(&error))?;
        if source(path).map_err(|error| store(&error))?.as_ref() != Some(&candidate) {
            return Err(PluginMembershipError::CommittedUnverified("Membership rollback readback differs".into()));
        }
        Ok(())
    }

    pub fn plugin_membership_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<PluginMembershipSnapshot, PluginMembershipError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes =
            source(path).map_err(|error| PluginMembershipError::Store(error.to_string()))?;
        let parsed = root(bytes.as_deref())
            .map_err(|error| PluginMembershipError::Store(error.to_string()))?;
        inspect(path, bytes.as_deref(), &parsed)
            .map(|(snapshot, _, _)| snapshot)
            .map_err(|error| PluginMembershipError::Store(error.to_string()))
    }

    pub fn save_plugin_membership_checked(
        path: impl AsRef<Path>,
        baseline: &PluginMembershipSnapshot,
        request: PluginMembershipRequest,
        current: impl Fn() -> bool,
    ) -> Result<PluginMembershipAcknowledgement, PluginMembershipError> {
        save_inner(path.as_ref(), baseline, request, None, current, source)
    }

    pub fn save_plugin_membership_cancellable(
        path: &Path,
        baseline: &PluginMembershipSnapshot,
        request: PluginMembershipRequest,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<PluginMembershipAcknowledgement, PluginMembershipError> {
        if !token.mark_waiting_for_settings() {
            return Err(PluginMembershipError::Canceled);
        }
        save_inner(path, baseline, request, Some(token), current, source)
    }
}

fn save_inner(
    path: &Path,
    baseline: &PluginMembershipSnapshot,
    request: PluginMembershipRequest,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
    readback: impl FnOnce(&Path) -> std::io::Result<Option<Vec<u8>>>,
) -> Result<PluginMembershipAcknowledgement, PluginMembershipError> {
    let _guard = transaction_guard();
    if token.is_some_and(SettingsBooleanSaveToken::is_canceled) || !current() {
        return Err(PluginMembershipError::Canceled);
    }
    let bytes = source(path).map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    let mut parsed =
        root(bytes.as_deref()).map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    let (actual, position, mut fields) = inspect(path, bytes.as_deref(), &parsed)
        .map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    if actual != *baseline {
        return Err(PluginMembershipError::Conflict);
    }
    let desired = actual.propose(request)?;
    let mut sorted: Vec<_> = desired.iter().cloned().collect();
    sorted.sort();
    let raw = serde_json::value::to_raw_value(&sorted)
        .map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    match &mut parsed {
        Root::Object(root) => {
            root.insert("enabled_plugins".into(), raw);
        }
        Root::Positional(root) => {
            while root.len() <= position {
                let (_, value) = &mut fields[root.len()];
                root.push(value.clone());
            }
            root[position] = raw;
        }
    }
    let candidate = match &parsed {
        Root::Object(root) => serde_json::to_vec(root),
        Root::Positional(root) => serde_json::to_vec(root),
    }
    .map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    let (expected, _, _) = inspect(path, Some(&candidate), &parsed)
        .map_err(|error| PluginMembershipError::Store(error.to_string()))?;
    if expected.enabled.as_ref() != Some(&desired) {
        return Err(PluginMembershipError::Store(
            "Plugin membership candidate did not round trip".into(),
        ));
    }
    let claimed = std::cell::Cell::new(false);
    let changed = std::cell::Cell::new(false);
    let authority_lost = std::cell::Cell::new(false);
    let final_check = || {
        if source(path).ok().as_ref() != Some(&bytes) {
            changed.set(true);
            return false;
        }
        if !current() || token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            authority_lost.set(true);
            return false;
        }
        if !claimed.get() && token.is_some_and(|token| !token.begin_irrevocable_commit()) {
            authority_lost.set(true);
            return false;
        }
        claimed.set(true);
        if !current() || token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            authority_lost.set(true);
            return false;
        }
        if source(path).ok().as_ref() != Some(&bytes) {
            changed.set(true);
            return false;
        }
        true
    };
    let result: anyhow::Result<()> = if bytes.is_some() {
        crate::common::atomic_file::save_atomic_if(path, &candidate, final_check)
    } else {
        (|| {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mut staged = tempfile::NamedTempFile::new_in(parent)?;
            staged.write_all(&candidate)?;
            staged.flush()?;
            staged.as_file().sync_all()?;
            anyhow::ensure!(final_check(), "Plugin membership save superseded");
            staged
                .persist_noclobber(path)
                .map_err(|error| error.error)?;
            Ok(())
        })()
    };
    if let Err(error) = result {
        if authority_lost.get() {
            return Err(PluginMembershipError::Canceled);
        }
        if changed.get() || source(path).ok().as_ref() != Some(&bytes) {
            return Err(PluginMembershipError::Conflict);
        }
        if !current() || token.is_some_and(SettingsBooleanSaveToken::is_canceled) {
            return Err(PluginMembershipError::Canceled);
        }
        return Err(PluginMembershipError::Store(error.to_string()));
    }
    let committed = readback(path)
        .map_err(|error| PluginMembershipError::CommittedUnverified(error.to_string()))?
        .ok_or_else(|| PluginMembershipError::CommittedUnverified("Settings disappeared".into()))?;
    if committed != candidate {
        return Err(PluginMembershipError::CommittedUnverified(
            "Settings changed after installation".into(),
        ));
    }
    let reread_root = root(Some(&committed))
        .map_err(|error| PluginMembershipError::CommittedUnverified(error.to_string()))?;
    let (readback, _, _) = inspect(path, Some(&committed), &reread_root)
        .map_err(|error| PluginMembershipError::CommittedUnverified(error.to_string()))?;
    if readback != expected {
        return Err(PluginMembershipError::CommittedUnverified(
            "membership receipt differs".into(),
        ));
    }
    Ok(PluginMembershipAcknowledgement { snapshot: readback })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stateful_membership_preserves_settings_and_requires_review() {
        for (plugin, id) in [
            (PluginMembershipTarget::Snippets, "snippets"),
            (PluginMembershipTarget::Todo, "todo"),
            (PluginMembershipTarget::ClipboardModify, "clipboard_modify"),
            (PluginMembershipTarget::MultiManager, "MultiManager"),
            (PluginMembershipTarget::MouseGestures, "mouse_gestures"),
            (PluginMembershipTarget::VirtualDesktop, "virtual_desktop"),
            (PluginMembershipTarget::Processes, "processes"),
            (PluginMembershipTarget::Calculator, "calculator"),
            (PluginMembershipTarget::Windows, "windows"),
            (PluginMembershipTarget::BrowserTabs, "browser_tabs"),
            (PluginMembershipTarget::Network, "network"),
            (PluginMembershipTarget::FileSearch, "file_search"),
            (PluginMembershipTarget::Diff, "diff"),
            (PluginMembershipTarget::Notes, "notes"),
            (PluginMembershipTarget::OmniSearch, "omni_search"),
            (PluginMembershipTarget::Calendar, "calendar"),
            (PluginMembershipTarget::Media, "media"),
            (PluginMembershipTarget::SysInfo, "sysinfo"),
            (PluginMembershipTarget::Recycle, "recycle"),
            (PluginMembershipTarget::System, "system"),
            (PluginMembershipTarget::Shell, "shell"),
            (PluginMembershipTarget::TaskManager, "task_manager"),
            (PluginMembershipTarget::Ip, "ip"),
            (PluginMembershipTarget::Timestamp, "timestamp"),
            (PluginMembershipTarget::NotificationInbox, "notification_inbox"),
            (PluginMembershipTarget::Layout, "layout"),
            (PluginMembershipTarget::PasteSequences, "paste_sequence"),
            (PluginMembershipTarget::MkMacro, "mkmacro"),
        ] {
            assert_eq!(PluginMembershipTarget::from_id(id), Some(plugin));
            assert!(PluginMembershipTarget::from_id(&id.to_uppercase()).is_none());
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            std::fs::write(&path, br#"{"plugin_settings":{"opaque":{"wide":123456789012345678901}}}"#).unwrap();
            let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
            let mut request = PluginMembershipRequest { plugin, enabled: false, reviewed_all_to_explicit: false };
            assert_eq!(baseline.propose(request), Err(PluginMembershipError::ReviewRequired));
            request.reviewed_all_to_explicit = true;
            let ack = Settings::save_plugin_membership_checked(&path, &baseline, request, || true).unwrap();
            assert!(!ack.snapshot.enabled.as_ref().unwrap().contains(id));
            assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
            let enabled = Settings::save_plugin_membership_checked(&path, &ack.snapshot, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
            assert!(enabled.snapshot.enabled.unwrap().contains(id));
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        }
    }

    #[test]
    fn paste_membership_rollback_restores_implicit_leaf_and_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"opaque":123456789012345678901}"#).unwrap();
        let prior = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest {
            plugin: PluginMembershipTarget::PasteSequences, enabled: false, reviewed_all_to_explicit: true,
        };
        let written = Settings::save_plugin_membership_checked(&path, &prior, request, || true).unwrap().snapshot;
        let raw = std::fs::read_to_string(&path).unwrap().replace("123456789012345678901", "123456789012345678902");
        std::fs::write(&path, raw).unwrap();
        Settings::restore_plugin_membership_checked(&path, &written, &prior).unwrap();
        assert_eq!(Settings::plugin_membership_snapshot(&path).unwrap(), prior);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678902"));
        assert_eq!(Settings::restore_plugin_membership_checked(&path, &written, &prior), Err(PluginMembershipError::Conflict));
        assert!(PluginMembershipTarget::from_id("Paste_Sequence").is_none());
        assert!(PluginMembershipTarget::from_id("paste_sequences").is_none());
    }

    #[test]
    fn mkmacro_membership_cancel_conflict_and_reenable_preserve_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["mkmacro","paste_sequence","MultiManager","custom"],"opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let prior = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest {
            plugin: PluginMembershipTarget::MkMacro, enabled: false, reviewed_all_to_explicit: false,
        };
        assert!(PluginMembershipTarget::from_id("MkMacro").is_none());
        let token = SettingsBooleanSaveToken::new(99);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &prior, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let disabled = Settings::save_plugin_membership_checked(&path, &prior, request, || true).unwrap().snapshot;
        assert_eq!(Settings::save_plugin_membership_checked(&path, &prior, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, prior.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
    }

    #[test]
    fn todo_membership_preserves_unknown_legacy_ids_and_raw_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"enabled_plugins":["todo","Todo","todos","custom"],"plugin_settings":{"todo":{"opaque":123456789012345678901}},"enabled_capabilities":{"todo":["search"]}}"#).unwrap();
        assert!(PluginMembershipTarget::from_id("Todo").is_none());
        assert!(PluginMembershipTarget::from_id("todos").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::Todo, enabled: false, reviewed_all_to_explicit: false };
        let disabled = Settings::save_plugin_membership_checked(&path, &baseline, request, || true).unwrap();
        assert_eq!(disabled.snapshot.enabled, Some(HashSet::from(["Todo".into(), "todos".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let restored = Settings::save_plugin_membership_checked(&path, &disabled.snapshot, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert!(restored.snapshot.enabled.unwrap().contains("todo"));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("123456789012345678901"));
        assert_eq!(Settings::read_current(&path).unwrap().enabled_capabilities.unwrap().get("todo"), Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn process_membership_preserves_exact_ids_and_distinguishes_cancel_from_uncertain_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["processes","Processes","process","custom","sysinfo"],"enabled_capabilities":{"processes":["search"],"sysinfo":[]},"opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("processes"), Some(PluginMembershipTarget::Processes));
        assert!(PluginMembershipTarget::from_id("Processes").is_none());
        assert!(PluginMembershipTarget::from_id("process").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::Processes, enabled: false, reviewed_all_to_explicit: false };
        let token = SettingsBooleanSaveToken::new(17);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let result = save_inner(&path, &baseline, request, None, || true, |_| Err(std::io::Error::other("readback unavailable")));
        assert!(matches!(result, Err(PluginMembershipError::CommittedUnverified(_))));
        let disabled = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(disabled.enabled, Some(HashSet::from(["Processes".into(), "process".into(), "custom".into(), "sysinfo".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        let caps = settings.enabled_capabilities.unwrap();
        assert_eq!(caps.get("processes"), Some(&vec!["search".to_owned()]));
        assert_eq!(caps.get("sysinfo"), Some(&Vec::new()));
    }

    #[test]
    fn calculator_membership_preserves_dropcalc_settings_and_distinguishes_uncertain_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["calculator","Calculator","dropcalc","custom"],"plugin_settings":{"calculator":{"save_on_enter":false,"opaque":123456789012345678901}},"enabled_capabilities":{"calculator":["search"],"dropcalc":["search"]}}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("calculator"), Some(PluginMembershipTarget::Calculator));
        assert!(PluginMembershipTarget::from_id("Calculator").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::Calculator, enabled: false, reviewed_all_to_explicit: false };
        let token = SettingsBooleanSaveToken::new(18);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let result = save_inner(&path, &baseline, request, None, || true, |_| Err(std::io::Error::other("readback unavailable")));
        assert!(matches!(result, Err(PluginMembershipError::CommittedUnverified(_))));
        let disabled = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(disabled.enabled, Some(HashSet::from(["Calculator".into(), "dropcalc".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        let caps = settings.enabled_capabilities.unwrap();
        assert_eq!(caps.get("calculator"), Some(&vec!["search".to_owned()]));
        assert_eq!(caps.get("dropcalc"), Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn windows_membership_preserves_virtual_desktop_and_recorder_with_exact_checked_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["windows","Windows","window","virtual_desktop","recording","custom"],"enabled_capabilities":{"windows":["search"],"virtual_desktop":["search"]},"opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("windows"), Some(PluginMembershipTarget::Windows));
        assert!(PluginMembershipTarget::from_id("Windows").is_none());
        assert!(PluginMembershipTarget::from_id("window").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::Windows, enabled: false, reviewed_all_to_explicit: false };
        let token = SettingsBooleanSaveToken::new(19);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let result = save_inner(&path, &baseline, request, None, || true, |_| Err(std::io::Error::other("readback unavailable")));
        assert!(matches!(result, Err(PluginMembershipError::CommittedUnverified(_))));
        let disabled = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(disabled.enabled, Some(HashSet::from(["Windows".into(), "window".into(), "virtual_desktop".into(), "recording".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        let caps = settings.enabled_capabilities.unwrap();
        assert_eq!(caps.get("windows"), Some(&vec!["search".to_owned()]));
        assert_eq!(caps.get("virtual_desktop"), Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn browser_tabs_membership_preserves_settings_and_distinguishes_cancel_and_uncertain_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["browser_tabs","Browser_Tabs","windows","custom"],"plugin_settings":{"browser_tabs":{"recalc_each_query":true,"opaque":123456789012345678901}},"enabled_capabilities":{"browser_tabs":["search"],"windows":["search"]}}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("browser_tabs"), Some(PluginMembershipTarget::BrowserTabs));
        assert!(PluginMembershipTarget::from_id("Browser_Tabs").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::BrowserTabs, enabled: false, reviewed_all_to_explicit: false };
        let token = SettingsBooleanSaveToken::new(20);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let result = save_inner(&path, &baseline, request, None, || true, |_| Err(std::io::Error::other("readback unavailable")));
        assert!(matches!(result, Err(PluginMembershipError::CommittedUnverified(_))));
        let disabled = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(disabled.enabled, Some(HashSet::from(["Browser_Tabs".into(), "windows".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.plugin_settings.get("browser_tabs").and_then(|value| value.get("recalc_each_query")).and_then(serde_json::Value::as_bool), Some(true));
        let caps = settings.enabled_capabilities.unwrap();
        assert_eq!(caps.get("browser_tabs"), Some(&vec!["search".to_owned()]));
        assert_eq!(caps.get("windows"), Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn file_search_membership_preserves_settings_and_rejects_stale_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["file_search","File_Search","tempfile","custom"],"plugin_settings":{"file_search":{"opaque":123456789012345678901}},"enabled_capabilities":{"file_search":["search"]}}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("file_search"), Some(PluginMembershipTarget::FileSearch));
        assert!(PluginMembershipTarget::from_id("File_Search").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest {
            plugin: PluginMembershipTarget::FileSearch,
            enabled: false,
            reviewed_all_to_explicit: false,
        };
        let token = SettingsBooleanSaveToken::new(22);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let disabled = Settings::save_plugin_membership_checked(&path, &baseline, request, || true).unwrap().snapshot;
        assert_eq!(disabled.enabled, Some(HashSet::from(["File_Search".into(), "tempfile".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let restored = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(restored.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.enabled_capabilities.unwrap().get("file_search"), Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn network_membership_preserves_shared_net_unit_and_unrelated_provider_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["network","Network","sysinfo","virtual_desktop","custom"],"net_unit":"mb","plugin_settings":{"network":{"refresh_rate":2.5,"opaque":123456789012345678901},"virtual_desktop":{"witness":true}},"enabled_capabilities":{"network":["search"],"sysinfo":[]}}"#;
        std::fs::write(&path, original).unwrap();
        assert_eq!(PluginMembershipTarget::from_id("network"), Some(PluginMembershipTarget::Network));
        assert!(PluginMembershipTarget::from_id("Network").is_none());
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin: PluginMembershipTarget::Network, enabled: false, reviewed_all_to_explicit: false };
        let token = SettingsBooleanSaveToken::new(21);
        assert!(token.request_cancel());
        assert_eq!(Settings::save_plugin_membership_cancellable(&path, &baseline, request, &token, || true), Err(PluginMembershipError::Canceled));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let result = save_inner(&path, &baseline, request, None, || true, |_| Err(std::io::Error::other("readback unavailable")));
        assert!(matches!(result, Err(PluginMembershipError::CommittedUnverified(_))));
        let disabled = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(disabled.enabled, Some(HashSet::from(["Network".into(), "sysinfo".into(), "virtual_desktop".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert_eq!(enabled.snapshot.enabled, baseline.enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.net_unit, crate::settings::NetUnit::Mb);
        assert_eq!(settings.plugin_settings.get("network").and_then(|value| value.get("refresh_rate")).and_then(serde_json::Value::as_f64), Some(2.5));
        assert_eq!(settings.plugin_settings.get("virtual_desktop").and_then(|value| value.get("witness")).and_then(serde_json::Value::as_bool), Some(true));
        let caps = settings.enabled_capabilities.unwrap();
        assert_eq!(caps.get("network"), Some(&vec!["search".to_owned()]));
        assert_eq!(caps.get("sysinfo"), Some(&Vec::new()));
    }

    #[test]
    fn favorites_membership_preserves_siblings_and_rejects_stale_edits() {
        let plugin = PluginMembershipTarget::Favorites;
        assert_eq!(plugin.id(), "favorites");
        assert_eq!(PluginMembershipTarget::from_id("favorites"), Some(plugin));
        assert!(PluginMembershipTarget::from_id("Favorites").is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{"enabled_plugins":["favorites","bookmarks","custom"],"enabled_capabilities":{"favorites":["search"]},"opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let request = PluginMembershipRequest { plugin, enabled: false, reviewed_all_to_explicit: false };
        let disabled = Settings::save_plugin_membership_checked(&path, &baseline, request, || true).unwrap();
        assert_eq!(disabled.snapshot.enabled, Some(HashSet::from(["bookmarks".into(), "custom".into()])));
        assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true),
            Err(PluginMembershipError::Conflict));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled.snapshot,
            PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
        assert!(enabled.snapshot.enabled.unwrap().contains("favorites"));
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        assert_eq!(Settings::read_current(&path).unwrap().enabled_capabilities.unwrap().get("favorites"),
            Some(&vec!["search".to_owned()]));
    }

    #[test]
    fn capture_membership_preserves_siblings_and_requires_review_for_implicit_all() {
        let targets = [
            (PluginMembershipTarget::Screenshot, "screenshot"),
            (PluginMembershipTarget::Recording, "recording"),
            (PluginMembershipTarget::ScreenDraw, "screen_draw"),
        ];
        for (plugin, id) in targets {
            assert_eq!(plugin.id(), id);
            assert_eq!(PluginMembershipTarget::from_id(id), Some(plugin));
            assert!(PluginMembershipTarget::from_id(&id.to_uppercase()).is_none());
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let original = r#"{"enabled_plugins":["screenshot","recording","screen_draw","custom"],"enabled_capabilities":{"screenshot":["search"],"recording":["search"],"screen_draw":["search"]},"plugin_settings":{"screenshot":{"delay":3},"recording":{"format":"gif"}},"opaque":123456789012345678901}"#;
            std::fs::write(&path, original).unwrap();
            let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
            let request = PluginMembershipRequest {
                plugin,
                enabled: false,
                reviewed_all_to_explicit: false,
            };
            let disabled = Settings::save_plugin_membership_checked(&path, &baseline, request, || true)
                .unwrap().snapshot;
            let expected = ["screenshot", "recording", "screen_draw", "custom"]
                .into_iter().filter(|member| *member != id).map(str::to_owned).collect();
            assert_eq!(disabled.enabled, Some(expected));
            assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true),
                Err(PluginMembershipError::Conflict));
            let restored = Settings::save_plugin_membership_checked(&path, &disabled,
                PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
            assert_eq!(restored.snapshot.enabled, baseline.enabled);
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("123456789012345678901"));
            let before: serde_json::Value = serde_json::from_str(
                &original.replace("123456789012345678901", "0"),
            ).unwrap();
            let after: serde_json::Value = serde_json::from_str(
                &saved.replace("123456789012345678901", "0"),
            ).unwrap();
            assert_eq!(after["enabled_capabilities"], before["enabled_capabilities"]);
            assert_eq!(after["plugin_settings"], before["plugin_settings"]);

            std::fs::write(&path, "{}").unwrap();
            let implicit = Settings::plugin_membership_snapshot(&path).unwrap();
            assert_eq!(implicit.propose(request), Err(PluginMembershipError::ReviewRequired));
            let members = implicit.propose(PluginMembershipRequest {
                reviewed_all_to_explicit: true, ..request
            }).unwrap();
            assert!(!members.contains(id));
            for (_, sibling) in targets {
                if sibling != id { assert!(members.contains(sibling)); }
            }
            assert_eq!(members.len(), crate::plugin::builtin_plugin_ids().len() - 1);
            std::fs::write(&path, r#"{"plugin_dirs":["plugins"]}"#).unwrap();
            let external = Settings::plugin_membership_snapshot(&path).unwrap();
            assert_eq!(external.propose(request), Err(PluginMembershipError::PluginDirectoriesConfigured));
        }
    }

    #[test]
    fn bookmark_folder_membership_preserves_unknown_ids_and_detects_conflicts() {
        for (plugin, id) in [(PluginMembershipTarget::Bookmarks, "bookmarks"), (PluginMembershipTarget::Folders, "folders")] {
            assert_eq!(PluginMembershipTarget::from_id(id), Some(plugin));
            assert!(PluginMembershipTarget::from_id(&id.to_uppercase()).is_none());
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let original = format!(r#"{{"enabled_plugins":["{id}","{id}-legacy","custom"],"enabled_capabilities":{{"{id}":["search"]}},"opaque":123456789012345678901}}"#);
            std::fs::write(&path, &original).unwrap();
            let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
            let request = PluginMembershipRequest { plugin, enabled: false, reviewed_all_to_explicit: false };
            let disabled = Settings::save_plugin_membership_checked(&path, &baseline, request, || true).unwrap();
            assert_eq!(disabled.snapshot.enabled, Some(HashSet::from([format!("{id}-legacy"), "custom".into()])));
            assert_eq!(Settings::save_plugin_membership_checked(&path, &baseline, request, || true), Err(PluginMembershipError::Conflict));
            let enabled = Settings::save_plugin_membership_checked(&path, &disabled.snapshot, PluginMembershipRequest { enabled: true, ..request }, || true).unwrap();
            assert!(enabled.snapshot.enabled.unwrap().contains(id));
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
            assert_eq!(Settings::read_current(&path).unwrap().enabled_capabilities.unwrap().get(id), Some(&vec!["search".to_owned()]));

            std::fs::write(&path, "{}").unwrap();
            let implicit = Settings::plugin_membership_snapshot(&path).unwrap();
            assert_eq!(implicit.propose(request), Err(PluginMembershipError::ReviewRequired));
            let explicit = Settings::save_plugin_membership_checked(&path, &implicit, PluginMembershipRequest { reviewed_all_to_explicit: true, ..request }, || true).unwrap();
            let members = explicit.snapshot.enabled.unwrap();
            assert!(!members.contains(id));
            assert!(members.contains(if id == "bookmarks" { "folders" } else { "bookmarks" }));
        }
    }

    fn disable(plugin: StatelessPlugin, reviewed: bool) -> PluginMembershipRequest {
        PluginMembershipRequest {
            plugin: plugin.into(),
            enabled: false,
            reviewed_all_to_explicit: reviewed,
        }
    }

    #[test]
    fn supported_history_tempfile_timer_hash_membership_preserves_capabilities() {
        for (plugin, id) in [(StatelessPlugin::History, "history"), (StatelessPlugin::Tempfile, "tempfile"), (StatelessPlugin::Timer, "timer"), (StatelessPlugin::HashGenerator, "hash_generator"), (StatelessPlugin::DiagramStudio, "diagram_studio")] {
            assert_eq!(plugin.id(), id);
            assert_eq!(StatelessPlugin::from_id(id), Some(plugin));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let original = format!(r#"{{"enabled_plugins":["{id}","custom"],"enabled_capabilities":{{"{id}":["search"],"other":[]}},"opaque":{{"wide":123456789012345678901}}}}"#);
            std::fs::write(&path, &original).unwrap();
            let before = Settings::plugin_membership_snapshot(&path).unwrap();
            let disabled = Settings::save_plugin_membership_checked(&path, &before, disable(plugin, false), || true).unwrap();
            assert_eq!(disabled.snapshot.enabled, Some(HashSet::from(["custom".into()])));
            let enabled = Settings::save_plugin_membership_checked(&path, &disabled.snapshot, PluginMembershipRequest { plugin: plugin.into(), enabled: true, reviewed_all_to_explicit: false }, || true).unwrap();
            assert!(enabled.snapshot.enabled.unwrap().contains(id));
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("123456789012345678901"));
            let settings = Settings::read_current(&path).unwrap();
            assert_eq!(settings.enabled_capabilities.unwrap().get(id), Some(&vec!["search".to_owned()]));
        }
    }

    #[test]
    fn stateless_utility_membership_preserves_siblings_and_rejects_stale_edits() {
        use StatelessPlugin::*;
        let utilities = [(JsonUtility, "json_utility"), (XmlToolkit, "xml_toolkit"),
            (RegexTester, "regex_tester"), (TableUtility, "table_utility"), (Csv, "csv"),
            (Help, "help"), (Activity, "activity"), (MarkdownStudio, "markdown_studio"),
            (Emoji, "emoji"), (AsciiArt, "asciiart"), (Lorem, "lorem"),
            (ConvertPanel, "convert_panel"), (Qr, "qr"), (Crop, "crop"),
            (FolderSize, "folder_size"), (BatchRename, "batch_rename"),
            (SearchReplace, "search_replace"), (DuplicateFinder, "duplicate_finder"),
            (ImageCompare, "image_compare"), (Ocr, "ocr"), (DropCalc, "dropcalc"),
            (SettingsPanel, "settings"), (Keys, "keys"), (Random, "random"), (Data, "data"),
            (Brightness, "brightness"), (Volume, "volume"), (ExplorerTabs, "explorer_tabs"),
            (LegacyMacros, "macros"),
            (Link, "link"), (Mouse, "mouse"), (ColorPicker, "color_picker"),
            (Stopwatch, "stopwatch"), (Pinboard, "pinboard"),
            #[cfg(windows)] (ZipExtractor, "zip_extractor"),
            #[cfg(windows)] (FileLock, "file_lock"),
            #[cfg(windows)] (DownloadsTriage, "downloads_triage"),
            #[cfg(windows)] (FileOperations, "file_operations")];
        for (plugin, id) in utilities {
            assert_eq!(plugin.id(), id);
            assert_eq!(StatelessPlugin::from_id(id), Some(plugin));
            assert_eq!(PluginMembershipTarget::from_id(id), Some(plugin.into()));
            assert_eq!(StatelessPlugin::from_id(&id.to_uppercase()), None);
            for implicit in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("settings.json");
                let mut source = serde_json::json!({
                    "enabled_capabilities": {"csv": [], "table_utility": ["search"],
                        "help": [], "activity": ["opaque"], "markdown_studio": [],
                        "emoji": [], "asciiart": ["search"], "lorem": [], "convert_panel": [], "qr": [],
                        "crop": [], "folder_size": ["search"], "batch_rename": [],
                        "search_replace": [], "duplicate_finder": [], "zip_extractor": [], "file_lock": [],
                        "image_compare": [], "ocr": ["search"], "dropcalc": [],
                        "settings": [], "keys": ["search"], "random": [], "data": [],
                        "brightness": ["search"], "volume": [], "explorer_tabs": [], "macros": ["search"],
                        "link": [], "mouse": ["search"], "color_picker": [], "stopwatch": ["search"], "pinboard": [],
                        "downloads_triage": [], "file_operations": []},
                    "plugin_settings": {"json_utility": {"keep": true}, "markdown_studio": {"opaque": 42}},
                });
                if !implicit {
                    let mut members = vec!["custom"];
                    members.extend(utilities.iter().map(|(_, id)| *id));
                    source["enabled_plugins"] = serde_json::json!(members);
                }
                std::fs::write(&path, source.to_string()).unwrap();
                let before = Settings::plugin_membership_snapshot(&path).unwrap();
                if implicit {
                    assert_eq!(before.propose(disable(plugin, false)), Err(PluginMembershipError::ReviewRequired));
                }
                let request = disable(plugin, implicit);
                let saved = Settings::save_plugin_membership_checked(&path, &before, request, || true).unwrap();
                let members = saved.snapshot.enabled.as_ref().unwrap();
                for (_, sibling) in utilities {
                    assert_eq!(members.contains(sibling), sibling != id);
                }
                assert_eq!(members.contains("custom"), !implicit);
                assert_eq!(Settings::save_plugin_membership_checked(&path, &before, request, || true), Err(PluginMembershipError::Conflict));
                let restored = Settings::save_plugin_membership_checked(&path, &saved.snapshot, PluginMembershipRequest {
                    plugin: plugin.into(), enabled: true, reviewed_all_to_explicit: false,
                }, || true).unwrap();
                assert!(restored.snapshot.enabled.unwrap().contains(id));
                let persisted: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                for key in ["enabled_capabilities", "plugin_settings"] {
                    assert_eq!(persisted[key], source[key]);
                }
            }
        }
    }

    #[test]
    fn settings_and_data_membership_can_be_restored_without_enabling_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let source = serde_json::json!({
            "enabled_plugins": ["settings", "data", "keys", "random", "custom"],
            "enabled_capabilities": {"data": ["search"], "settings": ["search"]},
            "plugin_settings": {"data": {"opaque": 42}}
        });
        std::fs::write(&path, source.to_string()).unwrap();
        let mut snapshot = Settings::plugin_membership_snapshot(&path).unwrap();
        for (plugin, enabled) in [
            (StatelessPlugin::SettingsPanel, false),
            (StatelessPlugin::Data, false),
            (StatelessPlugin::Data, true),
            (StatelessPlugin::SettingsPanel, true),
        ] {
            snapshot = Settings::save_plugin_membership_checked(
                &path, &snapshot, PluginMembershipRequest {
                    plugin: plugin.into(), enabled, reviewed_all_to_explicit: false,
                }, || true,
            ).unwrap().snapshot;
            let members = snapshot.enabled.as_ref().unwrap();
            assert_eq!(members.contains(plugin.id()), enabled);
            assert!(members.contains("keys") && members.contains("random") && members.contains("custom"));
            if plugin == StatelessPlugin::Data {
                assert!(!members.contains("settings"));
            }
        }
        let persisted: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(persisted["enabled_capabilities"], source["enabled_capabilities"]);
        assert_eq!(persisted["plugin_settings"], source["plugin_settings"]);
    }

    #[test]
    fn diagram_studio_membership_preserves_sibling_settings_and_requires_implicit_review() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"enabled_capabilities":{"diagram_studio":["search"],"markdown_studio":[]},"plugin_settings":{"diagram_studio":{"theme":"dark"},"other":{"keep":true}},"opaque":123456789012345678901}"#).unwrap();
        let plugin = StatelessPlugin::from_id("diagram_studio").unwrap();
        assert_eq!(plugin, StatelessPlugin::DiagramStudio);
        assert!(StatelessPlugin::from_id("Diagram_Studio").is_none());
        let before = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(before.propose(disable(plugin, false)), Err(PluginMembershipError::ReviewRequired));
        let disabled = Settings::save_plugin_membership_checked(&path, &before, disable(plugin, true), || true).unwrap();
        let members = disabled.snapshot.enabled.as_ref().unwrap();
        assert!(!members.contains("diagram_studio") && members.contains("markdown_studio"));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled.snapshot, PluginMembershipRequest {
            plugin: plugin.into(), enabled: true, reviewed_all_to_explicit: false,
        }, || true).unwrap();
        assert!(enabled.snapshot.enabled.unwrap().contains("diagram_studio"));
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(settings.plugin_settings["diagram_studio"]["theme"], "dark");
        assert_eq!(settings.plugin_settings["other"]["keep"], true);
        assert_eq!(settings.enabled_capabilities.as_ref().unwrap()["diagram_studio"], ["search"]);
        assert!(settings.enabled_capabilities.as_ref().unwrap()["markdown_studio"].is_empty());
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
    }

    #[test]
    fn text_case_membership_conversion_and_reenable_preserve_search_capabilities() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"enabled_capabilities":{"text_case":["search"],"emoji":[]}}"#).unwrap();
        let plugin = StatelessPlugin::from_id("text_case").unwrap();
        assert_eq!(plugin, StatelessPlugin::TextCase);
        let before = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(before.propose(disable(plugin, false)), Err(PluginMembershipError::ReviewRequired));
        let disabled = Settings::save_plugin_membership_checked(&path, &before, disable(plugin, true), || true).unwrap();
        let members = disabled.snapshot.enabled.as_ref().unwrap();
        assert!(!members.contains("text_case") && members.contains("emoji"));
        let enabled = Settings::save_plugin_membership_checked(&path, &disabled.snapshot, PluginMembershipRequest {
            plugin: plugin.into(), enabled: true, reviewed_all_to_explicit: false,
        }, || true).unwrap();
        let members = enabled.snapshot.enabled.unwrap();
        assert!(members.contains("text_case") && members.contains("emoji"));
        let capabilities = Settings::read_current(&path).unwrap().enabled_capabilities.unwrap();
        assert_eq!(capabilities["text_case"], ["search"]);
        assert!(capabilities["emoji"].is_empty());
    }

    #[test]
    fn reviewed_implicit_conversion_uses_full_catalog_and_rejects_noops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(
            baseline.propose(disable(StatelessPlugin::DateArithmetic, false)),
            Err(PluginMembershipError::ReviewRequired)
        );
        let proposed = baseline
            .propose(disable(StatelessPlugin::DateArithmetic, true))
            .unwrap();
        assert_eq!(
            proposed.len(),
            crate::plugin::builtin_plugin_ids().len() - 1
        );
        assert!(!proposed.contains(StatelessPlugin::DateArithmetic.id()));
        assert!(proposed.contains(StatelessPlugin::UnitConvert.id()));
        assert_eq!(
            baseline.propose(PluginMembershipRequest {
                plugin: StatelessPlugin::UnitConvert.into(),
                enabled: true,
                reviewed_all_to_explicit: true
            }),
            Err(PluginMembershipError::InvalidRequest)
        );
        assert!(!path.exists());
    }

    #[test]
    fn explicit_membership_preserves_unknown_siblings_and_refuses_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"enabled_plugins":["date_arithmetic","custom_plugin"],"opaque":{"a":1,"a":2},"plugin_settings":{"x":{"n":999999999999999999999999}}}"#;
        std::fs::write(&path, original).unwrap();
        let before = Settings::plugin_membership_snapshot(&path).unwrap();
        let ack = Settings::save_plugin_membership_checked(
            &path,
            &before,
            disable(StatelessPlugin::DateArithmetic, false),
            || true,
        )
        .unwrap();
        assert_eq!(
            ack.snapshot.enabled,
            Some(HashSet::from(["custom_plugin".into()]))
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{"a":1,"a":2}"#));
        assert!(saved.contains("999999999999999999999999"));
        assert_eq!(
            Settings::save_plugin_membership_checked(
                &path,
                &before,
                disable(StatelessPlugin::DateArithmetic, false),
                || true
            ),
            Err(PluginMembershipError::Conflict)
        );
        std::fs::write(
            &path,
            br#"{"plugin_dirs":["plugins"],"enabled_plugins":[]}"#,
        )
        .unwrap();
        let blocked = Settings::plugin_membership_snapshot(&path).unwrap();
        assert_eq!(
            blocked.propose(PluginMembershipRequest {
                plugin: StatelessPlugin::BaseConvert.into(),
                enabled: true,
                reviewed_all_to_explicit: false
            }),
            Err(PluginMembershipError::PluginDirectoriesConfigured)
        );
    }

    #[test]
    fn membership_no_clobber_cancel_and_readback_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let token = SettingsBooleanSaveToken::new(7);
        assert!(token.request_cancel());
        assert_eq!(
            Settings::save_plugin_membership_cancellable(
                &path,
                &baseline,
                disable(StatelessPlugin::BaseConvert, true),
                &token,
                || true
            ),
            Err(PluginMembershipError::Canceled)
        );
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = Settings::save_plugin_membership_checked(
            &path,
            &baseline,
            disable(StatelessPlugin::BaseConvert, true),
            || {
                if calls.fetch_add(1, Ordering::SeqCst) == 2 {
                    std::fs::write(&path, b"{}").unwrap();
                }
                true
            },
        );
        assert_eq!(result, Err(PluginMembershipError::Conflict));
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        let current = Settings::plugin_membership_snapshot(&path).unwrap();
        let result = save_inner(
            &path,
            &current,
            disable(StatelessPlugin::UnitConvert, true),
            None,
            || true,
            |_| Err(std::io::Error::other("readback failed")),
        );
        assert!(matches!(
            result,
            Err(PluginMembershipError::CommittedUnverified(_))
        ));
        assert!(
            !Settings::plugin_membership_snapshot(&path)
                .unwrap()
                .enabled
                .unwrap()
                .contains(StatelessPlugin::UnitConvert.id())
        );
        std::fs::write(&path, b"{broken").unwrap();
        assert!(Settings::plugin_membership_snapshot(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    }

    #[test]
    fn positional_settings_keep_all_unowned_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fields = super::super::omni_preferences::ordered_fields(&Settings::default()).unwrap();
        let position = fields
            .iter()
            .position(|(name, _)| name == "enabled_plugins")
            .unwrap();
        let raw: Vec<_> = fields.into_iter().map(|(_, raw)| raw).collect();
        std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        Settings::save_plugin_membership_checked(
            &path,
            &baseline,
            disable(StatelessPlugin::DateArithmetic, true),
            || true,
        )
        .unwrap();
        let saved: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.len(), raw.len());
        for index in 0..raw.len() {
            if index != position {
                assert_eq!(saved[index].get(), raw[index].get());
            }
        }
    }

    #[test]
    fn membership_last_source_check_preserves_late_and_unrelated_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"enabled_plugins":["date_arithmetic"],"opaque_note":"old"}"#,
        )
        .unwrap();
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        std::fs::write(
            &path,
            br#"{"enabled_plugins":["date_arithmetic"],"opaque_note":"new"}"#,
        )
        .unwrap();
        Settings::save_plugin_membership_checked(
            &path,
            &baseline,
            disable(StatelessPlugin::DateArithmetic, false),
            || true,
        )
        .unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["opaque_note"], "new");
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let competitor = br#"{"enabled_plugins":[],"opaque_note":"competitor"}"#;
        let result = Settings::save_plugin_membership_checked(
            &path,
            &baseline,
            PluginMembershipRequest {
                plugin: StatelessPlugin::BaseConvert.into(),
                enabled: true,
                reviewed_all_to_explicit: false,
            },
            || {
                if calls.fetch_add(1, Ordering::SeqCst) == 2 {
                    std::fs::write(&path, competitor).unwrap();
                }
                true
            },
        );
        assert_eq!(result, Err(PluginMembershipError::Conflict));
        assert_eq!(std::fs::read(&path).unwrap(), competitor);
        let other = dir.path().join("other.json");
        std::fs::write(&other, competitor).unwrap();
        assert_eq!(
            Settings::save_plugin_membership_checked(
                &other,
                &baseline,
                PluginMembershipRequest {
                    plugin: StatelessPlugin::BaseConvert.into(),
                    enabled: true,
                    reviewed_all_to_explicit: false
                },
                || true
            ),
            Err(PluginMembershipError::Conflict)
        );
    }
}
