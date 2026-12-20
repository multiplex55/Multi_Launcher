use crate::actions::Action;
use crate::clipboard_modify::store::{SharedClipboardModifierCatalog, shared_default_catalog};
use crate::common::query::{
    ActionFilterMetadata, QueryFilters, action_matches_filters, split_action_filters,
};
use crate::plugins::activity::ActivityPlugin;
#[cfg(windows)]
use crate::plugins::file_operations::FileOperationsPlugin;
#[cfg(windows)]
use crate::plugins::downloads_triage::DownloadsTriagePlugin;
use crate::plugins::asciiart::AsciiArtPlugin;
use crate::plugins::notification_inbox::NotificationInboxPlugin;
use crate::plugins::base_convert::BaseConvertPlugin;
use crate::plugins::batch_rename::BatchRenamePlugin;
use crate::plugins::bookmarks::BookmarksPlugin;
use crate::plugins::brightness::BrightnessPlugin;
use crate::plugins::browser_tabs::BrowserTabsPlugin;
use crate::plugins::calendar::CalendarPlugin;
use crate::plugins::clipboard::ClipboardPlugin;
use crate::plugins::clipboard_modify::ClipboardModifyPlugin;
use crate::plugins::color_picker::ColorPickerPlugin;
use crate::plugins::convert_panel::ConvertPanelPlugin;
use crate::plugins::crop::CropPlugin;
use crate::plugins::csv::CsvPlugin;
use crate::plugins::data::DataPlugin;
use crate::plugins::date_arithmetic::DateArithmeticPlugin;
use crate::plugins::diagram_studio::DiagramStudioPlugin;
use crate::plugins::diff::DiffPlugin;
use crate::plugins::dropcalc::DropCalcPlugin;
use crate::plugins::duplicate_finder::DuplicateFinderPlugin;
use crate::plugins::emoji::EmojiPlugin;
use crate::plugins::fav::FavPlugin;
use crate::plugins::file_lock::FileLockPlugin;
use crate::plugins::file_search::FileSearchPlugin;
use crate::plugins::folder_size::FolderSizePlugin;
use crate::plugins::folders::FoldersPlugin;
use crate::plugins::hash_generator::HashGeneratorPlugin;
use crate::plugins::help::HelpPlugin;
use crate::plugins::history::HistoryPlugin;
use crate::plugins::hotfolder::HotFolderPlugin;
use crate::plugins::image_compare::ImageComparePlugin;
use crate::plugins::ip::IpPlugin;
use crate::plugins::json_utility::JsonUtilityPlugin;
use crate::plugins::keys::KeysPlugin;
use crate::plugins::layout::LayoutPlugin;
use crate::plugins::link::LinkPlugin;
use crate::plugins::lorem::LoremPlugin;
use crate::plugins::macros::MacrosPlugin;
use crate::plugins::markdown_studio::MarkdownStudioPlugin;
use crate::plugins::media::MediaPlugin;
use crate::plugins::missing::MissingPlugin;
use crate::plugins::mkmacro::MkMacroPlugin;
use crate::plugins::mouse::MousePlugin;
use crate::plugins::mouse_gestures::MouseGesturesPlugin;
use crate::plugins::multi_manager::MultiManagerPlugin;
use crate::plugins::network::NetworkPlugin;
use crate::plugins::note::NotePlugin;
use crate::plugins::ocr::OcrPlugin;
use crate::plugins::omni_search::OmniSearchPlugin;
use crate::plugins::paste_sequence::PasteSequencePlugin;
use crate::plugins::pinboard::PinboardPlugin;
use crate::plugins::processes::ProcessesPlugin;
use crate::plugins::qr::QrPlugin;
use crate::plugins::radial::RadialPlugin;
use crate::plugins::random::RandomPlugin;
use crate::plugins::recording::RecordingPlugin;
use crate::plugins::recycle::RecyclePlugin;
use crate::plugins::reddit::RedditPlugin;
use crate::plugins::regex_tester::RegexTesterPlugin;
use crate::plugins::runescape::RunescapeSearchPlugin;
use crate::plugins::screen_draw::ScreenDrawPlugin;
use crate::plugins::screenshot::ScreenshotPlugin;
use crate::plugins::search_replace::SearchReplacePlugin;
use crate::plugins::settings::SettingsPlugin;
use crate::plugins::shell::ShellPlugin;
use crate::plugins::snippets::SnippetsPlugin;
use crate::plugins::stopwatch::StopwatchPlugin;
use crate::plugins::sysinfo::SysInfoPlugin;
use crate::plugins::system::SystemPlugin;
use crate::plugins::system_data::SystemDataRuntime;
use crate::plugins::table_utility::TableUtilityPlugin;
use crate::plugins::task_manager::TaskManagerPlugin;
use crate::plugins::tempfile::TempfilePlugin;
use crate::plugins::text_case::TextCasePlugin;
use crate::plugins::timer::TimerPlugin;
use crate::plugins::timestamp::TimestampPlugin;
use crate::plugins::todo::TodoPlugin;
use crate::plugins::unit_convert::UnitConvertPlugin;
use crate::plugins::virtual_desktop::VirtualDesktopPlugin;
use crate::plugins::volume::VolumePlugin;
use crate::plugins::weather::WeatherPlugin;
use crate::plugins::wikipedia::WikipediaPlugin;
use crate::plugins::windows::WindowsPlugin;
use crate::plugins::xml_toolkit::XmlToolkitPlugin;
use crate::plugins::youtube::YoutubePlugin;
use crate::plugins::zip_extractor::ZipExtractorPlugin;
use crate::plugins_builtin::{CalculatorPlugin, WebSearchPlugin};
use crate::settings::NetUnit;
use crate::window_catalog::WindowCatalog;
use eframe::egui;
use libloading::Library;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};

/// Shared static identity for built-ins; this never constructs a plugin.
pub(crate) trait BuiltinIdentity {
    const ID: &'static str;
}

macro_rules! builtin_catalog {
    ($( $(#[$attr:meta])* $kind:ident : $ty:ty => $id:expr ),* $(,)?) => {
        $( $(#[$attr])* impl BuiltinIdentity for $ty {
            const ID: &'static str = $id;
        } )*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Builtin { $( $(#[$attr])* $kind, )* }
        static BUILTIN_ORDER: &[Builtin] = &[ $( $(#[$attr])* Builtin::$kind, )* ];
        static BUILTIN_IDS: &[&str] = &[ $( $(#[$attr])* <$ty as BuiltinIdentity>::ID, )* ];
    };
}

builtin_catalog! {
    WebSearchPlugin: WebSearchPlugin => "web_search",
    CalculatorPlugin: CalculatorPlugin => "calculator",
    UnitConvertPlugin: UnitConvertPlugin => "unit_convert",
    BaseConvertPlugin: BaseConvertPlugin => "base_convert",
    DropCalcPlugin: DropCalcPlugin => "dropcalc",
    RunescapeSearchPlugin: RunescapeSearchPlugin => "runescape_search",
    YoutubePlugin: YoutubePlugin => "youtube",
    RedditPlugin: RedditPlugin => "reddit",
    WikipediaPlugin: WikipediaPlugin => "wikipedia",
    ClipboardPlugin: ClipboardPlugin => "clipboard",
    ClipboardModifyPlugin: ClipboardModifyPlugin => "clipboard_modify",
    BookmarksPlugin: BookmarksPlugin => "bookmarks",
    FoldersPlugin: FoldersPlugin => "folders",
    FileSearchPlugin: FileSearchPlugin => "file_search",
    DiffPlugin: DiffPlugin => "diff",
    OmniSearchPlugin: OmniSearchPlugin => "omni_search",
    SystemPlugin: SystemPlugin => "system",
    ProcessesPlugin: ProcessesPlugin => "processes",
    SysInfoPlugin: SysInfoPlugin => "sysinfo",
    NetworkPlugin: NetworkPlugin => "network",
    ShellPlugin: ShellPlugin => "shell",
    HistoryPlugin: HistoryPlugin => "history",
    NotePlugin: NotePlugin => "notes",
    TodoPlugin: TodoPlugin => "todo",
    CalendarPlugin: CalendarPlugin => "calendar",
    SnippetsPlugin: SnippetsPlugin => "snippets",
    PasteSequencePlugin: PasteSequencePlugin => "paste_sequence",
    MacrosPlugin: MacrosPlugin => "macros",
    MkMacroPlugin: MkMacroPlugin => "mkmacro",
    KeysPlugin: KeysPlugin => "keys",
    MouseGesturesPlugin: MouseGesturesPlugin => crate::plugins::mouse_gestures::PLUGIN_NAME,
    MultiManagerPlugin: MultiManagerPlugin => "MultiManager",
    FavPlugin: FavPlugin => "favorites",
    MissingPlugin: MissingPlugin => "missing",
    RecyclePlugin: RecyclePlugin => "recycle",
    TempfilePlugin: TempfilePlugin => "tempfile",
    MediaPlugin: MediaPlugin => "media",
    AsciiArtPlugin: AsciiArtPlugin => "asciiart",
    EmojiPlugin: EmojiPlugin => "emoji",
    TextCasePlugin: TextCasePlugin => "text_case",
    ScreenshotPlugin: ScreenshotPlugin => "screenshot",
    PinboardPlugin: PinboardPlugin => "pinboard",
    ScreenDrawPlugin: ScreenDrawPlugin => "screen_draw",
    RecordingPlugin: RecordingPlugin => "recording",
    CropPlugin: CropPlugin => "crop",
    DataPlugin: DataPlugin => "data",
    TimestampPlugin: TimestampPlugin => "timestamp",
    DateArithmeticPlugin: DateArithmeticPlugin => "date_arithmetic",
    DiagramStudioPlugin: DiagramStudioPlugin => "diagram_studio",
    MarkdownStudioPlugin: MarkdownStudioPlugin => "markdown_studio",
    IpPlugin: IpPlugin => "ip",
    RandomPlugin: RandomPlugin => "random",
    RadialPlugin: RadialPlugin => "radial",
    LoremPlugin: LoremPlugin => "lorem",
    ConvertPanelPlugin: ConvertPanelPlugin => "convert_panel",
    JsonUtilityPlugin: JsonUtilityPlugin => "json_utility",
    XmlToolkitPlugin: XmlToolkitPlugin => "xml_toolkit",
    ZipExtractorPlugin: ZipExtractorPlugin => "zip_extractor",
    ImageComparePlugin: ImageComparePlugin => "image_compare",
    DuplicateFinderPlugin: DuplicateFinderPlugin => "duplicate_finder",
    FolderSizePlugin: FolderSizePlugin => "folder_size",
    ExplorerTabsPlugin: crate::plugins::explorer_tabs::ExplorerTabsPlugin => "explorer_tabs",
    FileLockPlugin: FileLockPlugin => "file_lock",
    ActivityPlugin: ActivityPlugin => "activity",
    #[cfg(windows)]
    FileOperationsPlugin: FileOperationsPlugin => "file_operations",
    #[cfg(windows)]
    DownloadsTriagePlugin: DownloadsTriagePlugin => "downloads_triage",
    NotificationInboxPlugin: NotificationInboxPlugin => "notification_inbox",
    TableUtilityPlugin: TableUtilityPlugin => "table_utility",
    CsvPlugin: CsvPlugin => "csv",
    BatchRenamePlugin: BatchRenamePlugin => "batch_rename",
    SearchReplacePlugin: SearchReplacePlugin => "search_replace",
    HotFolderPlugin: HotFolderPlugin => "hotfolder",
    HashGeneratorPlugin: HashGeneratorPlugin => "hash_generator",
    RegexTesterPlugin: RegexTesterPlugin => "regex_tester",
    QrPlugin: QrPlugin => "qr",
    ColorPickerPlugin: ColorPickerPlugin => "color_picker",
    MousePlugin: MousePlugin => "mouse",
    OcrPlugin: OcrPlugin => "ocr",
    VolumePlugin: VolumePlugin => "volume",
    BrightnessPlugin: BrightnessPlugin => "brightness",
    TaskManagerPlugin: TaskManagerPlugin => "task_manager",
    WindowsPlugin: WindowsPlugin => "windows",
    VirtualDesktopPlugin: VirtualDesktopPlugin => "virtual_desktop",
    BrowserTabsPlugin: BrowserTabsPlugin => "browser_tabs",
    SettingsPlugin: SettingsPlugin => "settings",
    HelpPlugin: HelpPlugin => "help",
    LayoutPlugin: LayoutPlugin => "layout",
    LinkPlugin: LinkPlugin => "link",
    TimerPlugin: TimerPlugin => "timer",
    StopwatchPlugin: StopwatchPlugin => "stopwatch",
    WeatherPlugin: WeatherPlugin => "weather",
}

/// Ordered built-in identifiers, without constructing plugins or starting runtimes.
pub fn builtin_plugin_ids() -> &'static [&'static str] {
    BUILTIN_IDS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuiltinBoundary {
    None,
    SystemData,
    SavedAlarms,
}
fn builtin_boundary(plugin: Builtin) -> BuiltinBoundary {
    match plugin {
        Builtin::SystemPlugin => BuiltinBoundary::SystemData,
        Builtin::StopwatchPlugin => BuiltinBoundary::SavedAlarms,
        _ => BuiltinBoundary::None,
    }
}

pub const CAP_GRID_RESULTS_COMPATIBLE: &str = "grid_results_compatible";
pub const CAP_FORCE_LIST_RESULTS: &str = "force_list_results";

/// Controls whether a plugin receives the original query text or the query
/// after action-filter tokens have been removed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PluginQueryPolicy {
    /// Apply the launcher's `kind:` and `id:` query filters to plugin results.
    #[default]
    ActionFilters,
    /// Preserve the original query as literal plugin input and skip action filters.
    Literal,
}

pub trait Plugin: Send + Sync {
    /// Return actions based on the query string
    fn search(&self, query: &str) -> Vec<Action>;
    /// Name of the plugin
    fn name(&self) -> &str;
    /// Human readable description of the plugin
    fn description(&self) -> &str;
    /// Capabilities offered by the plugin
    fn capabilities(&self) -> &[&str];
    /// Query shortcuts offered by the plugin
    fn commands(&self) -> Vec<Action> {
        Vec::new()
    }

    /// Optional query head prefixes that should route to this plugin.
    ///
    /// Prefix matching is case-insensitive and uses the first token of the
    /// query. Plugins that return an empty slice are considered global and run
    /// for all queries.
    fn query_prefixes(&self) -> &[&str] {
        &[]
    }

    /// Select how query text and action-filter tokens are handled for this plugin.
    fn query_policy(&self) -> PluginQueryPolicy {
        PluginQueryPolicy::ActionFilters
    }

    /// Opt-out of prefix routing and always run this plugin for searches.
    fn always_search(&self) -> bool {
        false
    }

    /// Return default settings for this plugin if any.
    fn default_settings(&self) -> Option<serde_json::Value> {
        None
    }

    /// Update the plugin using the provided settings value.
    fn apply_settings(&mut self, _value: &serde_json::Value) {}

    /// Notify lifecycle-owning plugins when their configured enablement changes.
    fn set_enabled(&mut self, _enabled: bool) {}

    /// Draw the settings UI for this plugin.
    fn settings_ui(&mut self, _ui: &mut egui::Ui, _value: &mut serde_json::Value) {}
}

/// A manager that holds plugins
#[derive(Default)]
pub(crate) struct PluginSearchUpdates {
    generation: AtomicU64,
    tickets: Mutex<RefreshTicketBook>,
    source_generations: Mutex<HashMap<&'static str, u64>>,
    repaint: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct RefreshTicketBook {
    next: u64,
    sources: HashMap<&'static str, RefreshTicketSource>,
}

#[derive(Default)]
struct RefreshTicketSource {
    active: Option<u64>,
    resolved_through: u64,
    published: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RefreshTicket {
    pub(crate) id: u64,
    pub(crate) start: bool,
}

thread_local! {
    static SEARCH_REFRESH_TICKETS: RefCell<Vec<(&'static str, u64)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn record_search_refresh_ticket(source: &'static str, ticket: u64) {
    SEARCH_REFRESH_TICKETS.with(|tickets| tickets.borrow_mut().push((source, ticket)));
}

pub(crate) fn capture_search_refresh_tickets<T>(
    work: impl FnOnce() -> T,
) -> (T, Vec<(&'static str, u64)>) {
    SEARCH_REFRESH_TICKETS.with(|tickets| tickets.borrow_mut().clear());
    let value = work();
    let tickets = SEARCH_REFRESH_TICKETS.with(|tickets| std::mem::take(&mut *tickets.borrow_mut()));
    (value, tickets)
}

impl PluginSearchUpdates {
    pub(crate) fn schedule_or_join(&self, source: &'static str) -> RefreshTicket {
        let mut book = self
            .tickets
            .lock()
            .expect("refresh ticket registry poisoned");
        if let Some(id) = book.sources.get(source).and_then(|state| state.active) {
            return RefreshTicket { id, start: false };
        }
        book.next = book.next.wrapping_add(1).max(1);
        let id = book.next;
        book.sources.entry(source).or_default().active = Some(id);
        RefreshTicket { id, start: true }
    }

    pub(crate) fn active_ticket(&self, source: &str) -> Option<u64> {
        let source = Self::canonical_source(source);
        self.tickets.lock().ok()?.sources.get(source)?.active
    }

    pub(crate) fn published_ticket(&self, source: &str) -> Option<u64> {
        let source = Self::canonical_source(source);
        self.tickets.lock().ok()?.sources.get(source)?.published
    }

    pub(crate) fn ticket_resolved(&self, source: &str, ticket: u64) -> bool {
        let source = Self::canonical_source(source);
        self.tickets
            .lock()
            .ok()
            .and_then(|book| {
                book.sources
                    .get(source)
                    .map(|state| state.resolved_through >= ticket)
            })
            .unwrap_or(false)
    }

    pub(crate) fn publish_ticket(&self, source: &'static str, ticket: u64) {
        let (committed, _) = self.publish_ticket_with_followup(source, ticket, false);
        if !committed {
            return;
        }
        self.notify(source);
    }

    /// Resolve a publication and, when requested, reserve its successor under the same ticket
    /// lock. The caller can make its local worker state match the returned ticket before invoking
    /// `notify`, so repaint callbacks never observe an idle/ticket handoff gap.
    pub(crate) fn publish_ticket_with_followup(
        &self,
        source: &'static str,
        ticket: u64,
        followup: bool,
    ) -> (bool, Option<RefreshTicket>) {
        let Ok(mut book) = self.tickets.lock() else {
            return (false, None);
        };
        {
            let state = book.sources.entry(source).or_default();
            if state.active != Some(ticket) {
                return (false, None);
            }
            state.active = None;
            state.resolved_through = state.resolved_through.max(ticket);
            state.published = Some(ticket);
        }
        let next = followup.then(|| {
            book.next = book.next.wrapping_add(1).max(1);
            let id = book.next;
            book.sources.entry(source).or_default().active = Some(id);
            RefreshTicket { id, start: true }
        });
        (true, next)
    }

    pub(crate) fn cancel_ticket(&self, source: &'static str, ticket: u64) {
        let cancelled = self.tickets.lock().ok().is_some_and(|mut book| {
            let state = book.sources.entry(source).or_default();
            if state.active != Some(ticket) {
                return false;
            }
            state.active = None;
            state.resolved_through = state.resolved_through.max(ticket);
            true
        });
        if cancelled {
            self.notify(source);
        }
    }

    fn canonical_source(source: &str) -> &str {
        match source {
            "processes" | "sysinfo" | "volume" => "system_data",
            "virtual_desktop" => "windows",
            source => source,
        }
    }

    pub(crate) fn notify(&self, source: &'static str) {
        self.generation.fetch_add(1, Ordering::Release);
        if let Ok(mut generations) = self.source_generations.lock() {
            *generations.entry(source).or_default() += 1;
        }
        let callback = self
            .repaint
            .lock()
            .ok()
            .and_then(|callback| callback.as_ref().map(Arc::clone));
        if let Some(callback) = callback {
            callback();
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn source_generation(&self, source: &str) -> u64 {
        let source = Self::canonical_source(source);
        self.source_generations
            .lock()
            .ok()
            .and_then(|generations| generations.get(source).copied())
            .unwrap_or(0)
    }

    pub(crate) fn set_repaint_callback(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.repaint.lock() {
            *slot = Some(callback);
        }
    }
}

pub struct PluginInternalServices {
    explorer_tabs_root: crate::plugins::explorer_tabs::ExplorerTabsRoot,
    pub clipboard_modifier_catalog: SharedClipboardModifierCatalog,
    pub mkmacro_store: Arc<crate::mkmacro::MkMacroStore>,
    pub window_catalog: Arc<WindowCatalog>,
    pub workspace_catalog: Arc<crate::multi_manager::workspace_catalog::WorkspaceCatalog>,
    search_updates: Arc<PluginSearchUpdates>,
    system_data_runtime: Option<SystemDataRuntime>,
}

pub struct PluginManager {
    plugins: Vec<Arc<PluginSlot>>,
    services: PluginInternalServices,
    missing_scan_inputs: crate::plugins::missing::MissingScanInputs,
    runtime_enablement: Option<Option<HashSet<String>>>,
    next_plugin_epoch: u64,
    settings_catalog_revision: u64,
    deferred_dynamic_reloads: Vec<(PathBuf, Weak<PluginSlot>)>,
    #[cfg(test)]
    inert_for_test: bool,
}

/// Immutable provider ownership captured for a bounded radial resolution
/// worker. Plugin calls run without holding the GUI's mutable application
/// state, while the shared refresh-ticket registry still reports provider
/// publication progress.
#[derive(Clone)]
pub(crate) struct PluginSearchSnapshot {
    plugins: Vec<Arc<PluginSlot>>,
    updates: Arc<PluginSearchUpdates>,
    enabled_plugins: Option<HashSet<String>>,
    enabled_caps: Option<std::collections::HashMap<String, Vec<String>>>,
}

#[derive(Clone)]
pub struct PluginSearchSnapshotResult {
    pub actions: Vec<Action>,
    pub pending: bool,
    pub start_revision: u64,
    pub provider_revision: u64,
    pub catalog_versions_at_start: crate::radial::dynamic::MutableResultCatalogVersions,
    pub catalog_versions: crate::radial::dynamic::MutableResultCatalogVersions,
}

struct PluginSlot {
    name: String,
    catalog_origin: PluginCatalogOrigin,
    catalog_has_settings: bool,
    catalog_capabilities: Vec<String>,
    plugin: RwLock<Box<dyn Plugin>>,
    /// Serializes the latest requested enablement with applying it to the
    /// provider. Lifecycle requests never wait on the provider lock while a
    /// search is running; the search owner applies the latest value afterward.
    enablement: Mutex<PluginEnablement>,
    _library: Option<Arc<libloading::Library>>,
    library_path: Option<PathBuf>,
    epoch: u64,
}

/// Registration class used to keep a dynamic plugin with a builtin name from
/// inheriting that builtin's catalog entries.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum PluginCatalogOrigin {
    Builtin,
    DynamicLibrary,
    Registered,
}

/// Immutable plugin facts used to build the Settings search catalog. This
/// deliberately excludes provider handles, paths, and configuration values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PluginCatalogEntry {
    pub(crate) name: String,
    pub(crate) origin: PluginCatalogOrigin,
    pub(crate) epoch: u64,
    pub(crate) has_settings: bool,
    pub(crate) enabled: bool,
    pub(crate) capabilities: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PluginCatalogSnapshot {
    pub(crate) revision: u64,
    pub(crate) plugins: Vec<PluginCatalogEntry>,
}

#[derive(Default)]
struct PluginEnablement {
    revision: u64,
    applied_revision: u64,
    enabled: bool,
}

#[derive(Clone)]
pub(crate) struct OwnedPluginHandle {
    pub(crate) epoch: u64,
    slot: Arc<PluginSlot>,
}

impl OwnedPluginHandle {
    #[cfg(test)]
    pub(crate) fn for_test(plugin: Box<dyn Plugin>) -> Self {
        Self::for_test_epoch(plugin, 1)
    }

    #[cfg(test)]
    pub(crate) fn for_test_epoch(plugin: Box<dyn Plugin>, epoch: u64) -> Self {
        let slot = Arc::new(PluginSlot {
            name: plugin.name().to_string(),
            catalog_origin: PluginCatalogOrigin::Registered,
            catalog_has_settings: false,
            catalog_capabilities: Vec::new(),
            plugin: RwLock::new(plugin),
            enablement: Mutex::new(PluginEnablement::default()),
            _library: None,
            library_path: None,
            epoch,
        });
        Self { epoch, slot }
    }

    pub(crate) fn read(&self) -> std::sync::LockResult<RwLockReadGuard<'_, Box<dyn Plugin>>> {
        self.slot.plugin.read()
    }
}

impl PluginSlot {
    fn request_enabled(&self, enabled: bool) {
        {
            let mut requested = self
                .enablement
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            requested.revision = requested.revision.wrapping_add(1).max(1);
            requested.enabled = enabled;
        }

        // Provider callbacks are arbitrary plugin code. Keep the intent lock
        // out of them, and never wait for a search-held provider lock here.
        if let Ok(plugin) = self.plugin.try_write() {
            self.apply_latest_enablement(plugin);
        }
    }

    fn apply_pending_enabled(&self) {
        if let Ok(plugin) = self.plugin.try_write() {
            self.apply_latest_enablement(plugin);
        }
    }

    fn apply_latest_enablement(&self, mut plugin: RwLockWriteGuard<'_, Box<dyn Plugin>>) {
        loop {
            let (revision, enabled, applied_revision) = {
                let requested = self
                    .enablement
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (
                    requested.revision,
                    requested.enabled,
                    requested.applied_revision,
                )
            };
            if revision == applied_revision {
                // Drop the provider lock while holding the intent lock. A
                // newer request then either happened before this check and is
                // applied by the loop, or starts after the provider unlock and
                // can acquire it itself.
                let requested = self
                    .enablement
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if requested.revision == requested.applied_revision {
                    drop(plugin);
                    return;
                }
                drop(requested);
                continue;
            }

            plugin.set_enabled(enabled);
            let mut requested = self
                .enablement
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if requested.revision == revision {
                requested.applied_revision = revision;
            }
            if requested.revision == requested.applied_revision {
                drop(plugin);
                return;
            }
        }
    }
}

impl PluginSearchSnapshot {
    pub(crate) fn search(&self, query: &str) -> PluginSearchSnapshotResult {
        let start_revision = self.updates.generation.load(Ordering::SeqCst);
        let catalog_versions_at_start =
            crate::radial::dynamic::MutableResultCatalogVersions::current();
        let (filtered_query, filters) = split_action_filters(query);
        let g_prefix_filter = query
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("g ")
            .then(|| HashSet::from(["web_search".to_string()]));
        let enabled_plugins = g_prefix_filter.as_ref().or(self.enabled_plugins.as_ref());

        // Do not hold read guards for every provider while calling a provider.
        // A hung plugin must not pin unrelated plugin/settings writes behind it.
        let mut results = Vec::new();
        let mut tickets = Vec::new();
        for slot in &self.plugins {
            let search_result = slot.plugin.read().ok().and_then(|plugin| {
                let query_plan = plugin_query_plan(&**plugin, query, &filtered_query);
                plugin_matches_search(
                    &**plugin,
                    query_plan.query_head,
                    enabled_plugins,
                    self.enabled_caps.as_ref(),
                )
                .then(|| {
                    (
                        query_plan.apply_action_filters,
                        capture_search_refresh_tickets(|| plugin.search(query_plan.query)),
                    )
                })
            });
            // Do this only after the provider guard leaves scope. If settings
            // or reload changed lifecycle state while the provider ran, this
            // same bounded worker applies the latest requested state instead
            // of requiring another search or blocking the GUI writer.
            slot.apply_pending_enabled();
            if let Some((apply_filters, (mut found, mut found_tickets))) = search_result {
                found = filter_plugin_search_results(found, &filters, apply_filters);
                results.append(&mut found);
                tickets.append(&mut found_tickets);
            }
        }
        let pending = tickets
            .iter()
            .any(|(source, ticket)| !self.updates.ticket_resolved(source, *ticket));
        let catalog_versions = crate::radial::dynamic::MutableResultCatalogVersions::current();
        let actions = results;
        PluginSearchSnapshotResult {
            actions,
            pending,
            start_revision,
            provider_revision: self.updates.generation.load(Ordering::SeqCst),
            catalog_versions_at_start,
            catalog_versions,
        }
    }
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginManager {
    pub fn new() -> Self {
        let store = Arc::new(
            crate::mkmacro::MkMacroStore::open(".")
                .expect("open mkmacro store")
                .0,
        );
        crate::mkmacro::runtime::set_shared_store(Arc::clone(&store));
        Self::from_macro_store(store)
    }

    /// Build an empty manager for the isolated headless dashboard fixture.
    /// This avoids loading plugin files or installing the process-global macro runtime.
    #[cfg(feature = "perf-harness")]
    pub(crate) fn new_for_dashboard_fixture(directory: impl AsRef<std::path::Path>) -> Self {
        let store = Arc::new(crate::mkmacro::MkMacroStore::empty_for_test(directory));
        Self::from_macro_store(store)
    }

    /// Construct the empty manager used by isolated headless tests without
    /// installing process-global macro runtimes or native hotkey pollers.
    #[cfg(test)]
    pub(crate) fn new_inert_for_test() -> Self {
        let store = Arc::new(
            crate::mkmacro::MkMacroStore::open(".")
                .expect("open isolated test mkmacro store")
                .0,
        );
        Self::from_inert_test_store(store)
    }

    #[cfg(test)]
    pub(crate) fn new_inert_for_test_at(directory: impl AsRef<std::path::Path>) -> Self {
        let store = Arc::new(crate::mkmacro::MkMacroStore::empty_for_test(directory));
        Self::from_inert_test_store(store)
    }

    #[cfg(test)]
    fn from_inert_test_store(store: Arc<crate::mkmacro::MkMacroStore>) -> Self {
        let search_updates = Arc::new(PluginSearchUpdates::default());
        let window_catalog = WindowCatalog::from_snapshot(Vec::new());
        let mut manager =
            Self::from_macro_store_with_catalog(store, search_updates, window_catalog);
        manager.inert_for_test = true;
        manager
    }

    #[cfg(test)]
    pub(crate) fn is_inert_for_test(&self) -> bool {
        self.inert_for_test
    }

    #[cfg(test)]
    pub(crate) fn window_catalog_has_worker_for_test(&self) -> bool {
        self.services.window_catalog.has_worker_for_test()
    }

    pub(crate) fn shutdown_window_catalog_for_frontend_restart(&self) -> Result<(), String> {
        self.services.window_catalog.shutdown_checked()
    }

    /// Register a real built-in provider in an inert test manager while
    /// preserving the Builtin catalog origin and its normal settings path.
    #[cfg(test)]
    pub(crate) fn register_builtin_for_settings_test<P: Plugin + 'static>(&mut self, plugin: P) {
        self.register_with_settings(plugin, &std::collections::HashMap::new());
    }

    #[cfg(test)]
    pub(crate) fn register_explorer_tabs_for_test(&mut self) {
        self.register_builtin_for_settings_test(
            crate::plugins::explorer_tabs::ExplorerTabsPlugin::new(Arc::clone(
                &self.services.explorer_tabs_root
            ))
        );
    }

    fn from_macro_store(store: Arc<crate::mkmacro::MkMacroStore>) -> Self {
        let search_updates = Arc::new(PluginSearchUpdates::default());
        let window_catalog = WindowCatalog::production(Arc::clone(&search_updates));
        Self::from_macro_store_with_catalog(store, search_updates, window_catalog)
    }

    fn from_macro_store_with_catalog(
        store: Arc<crate::mkmacro::MkMacroStore>,
        search_updates: Arc<PluginSearchUpdates>,
        window_catalog: Arc<WindowCatalog>,
    ) -> Self {
        Self {
            plugins: Vec::new(),
            runtime_enablement: None,
            missing_scan_inputs: crate::plugins::missing::MissingScanInputs::default(),
            services: PluginInternalServices {
                explorer_tabs_root: Arc::new(RwLock::new(None)),
                clipboard_modifier_catalog: shared_default_catalog(),
                mkmacro_store: store,
                search_updates,
                window_catalog,
                workspace_catalog: Arc::new(
                    crate::multi_manager::workspace_catalog::WorkspaceCatalog::default(),
                ),
                system_data_runtime: None,
            },
            next_plugin_epoch: 0,
            settings_catalog_revision: 0,
            deferred_dynamic_reloads: Vec::new(),
            #[cfg(test)]
            inert_for_test: false,
        }
    }

    /// Creates the manager while reserving chords owned by the launcher.
    pub fn new_with_reserved_hotkeys(reserved: &[(&str, &str)]) -> Self {
        let store = Arc::new(
            crate::mkmacro::MkMacroStore::open(".")
                .expect("open mkmacro store")
                .0,
        );
        crate::mkmacro::runtime::set_shared_store_with_reserved(Arc::clone(&store), reserved);
        Self::from_macro_store(store)
    }

    pub fn internal_services(&self) -> &PluginInternalServices {
        &self.services
    }

    /// Keep explicit missing-target scans aligned with the saved custom
    /// action prefix. Indexed search rows are intentionally excluded.
    pub fn set_missing_custom_actions(&self, actions: Arc<Vec<Action>>) {
        self.missing_scan_inputs.replace_custom_actions(actions);
    }

    #[cfg(test)]
    pub(crate) fn set_window_catalog_for_test(&mut self, catalog: Arc<WindowCatalog>) {
        self.services.window_catalog = catalog;
    }

    #[cfg(test)]
    pub(crate) fn notify_search_update_for_test(&self, source: &'static str) {
        self.services.search_updates.notify(source);
    }

    pub fn search_generation(&self) -> u64 {
        self.services.search_updates.generation()
    }

    pub fn search_generation_for(&self, source: &str) -> u64 {
        self.services.search_updates.source_generation(source)
    }

    pub(crate) fn search_snapshot(
        &self,
        enabled_plugins: Option<&HashSet<String>>,
        enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> PluginSearchSnapshot {
        PluginSearchSnapshot {
            plugins: self.plugins.clone(),
            updates: Arc::clone(&self.services.search_updates),
            enabled_plugins: enabled_plugins.cloned(),
            enabled_caps: enabled_caps.cloned(),
        }
    }

    pub(crate) fn active_search_ticket_for(&self, source: &str) -> Option<u64> {
        self.services.search_updates.active_ticket(source)
    }

    pub(crate) fn search_ticket_resolved(&self, source: &str, ticket: u64) -> bool {
        self.services.search_updates.ticket_resolved(source, ticket)
    }

    pub(crate) fn search_plugin_with_ticket(
        &self,
        name: &str,
        query: &str,
    ) -> Result<(Vec<Action>, Option<u64>), &'static str> {
        let slot = self
            .plugins
            .iter()
            .find(|slot| slot.name == name)
            .ok_or("plugin unavailable")?;
        let plugin = slot.plugin.try_read().map_err(|_| "plugin busy")?;
        let (actions, tickets) = capture_search_refresh_tickets(|| plugin.search(query));
        Ok((
            actions,
            tickets.into_iter().find_map(|(source, ticket)| {
                (PluginSearchUpdates::canonical_source(name) == source).then_some(ticket)
            }),
        ))
    }

    pub(crate) fn search_filtered_with_tickets(
        &self,
        query: &str,
        enabled_plugins: Option<&HashSet<String>>,
        enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> (Vec<Action>, Vec<(&'static str, u64)>) {
        capture_search_refresh_tickets(|| {
            self.search_filtered(query, enabled_plugins, enabled_caps)
        })
    }

    pub fn set_search_repaint_callback(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        self.services.search_updates.set_repaint_callback(callback);
    }

    pub fn clipboard_modifier_catalog(&self) -> SharedClipboardModifierCatalog {
        Arc::clone(&self.services.clipboard_modifier_catalog)
    }

    pub fn replace_clipboard_modifier_catalog_snapshot(
        &self,
        catalog: crate::clipboard_modify::model::ClipboardModifierCatalog,
    ) {
        *self.services.clipboard_modifier_catalog.write().unwrap() = Arc::new(catalog);
    }

    pub(crate) fn set_explorer_tabs_root(&self, root: crate::platform::app_data::AppDataRoot) {
        if let Ok(mut value) = self.services.explorer_tabs_root.write() {
            *value = Some(root);
        }
    }

    pub fn with_clipboard_modifier_catalog(catalog: SharedClipboardModifierCatalog) -> Self {
        let store = Arc::new(
            crate::mkmacro::MkMacroStore::open(".")
                .expect("open mkmacro store")
                .0,
        );
        crate::mkmacro::runtime::set_shared_store(Arc::clone(&store));
        let search_updates = Arc::new(PluginSearchUpdates::default());
        let window_catalog = WindowCatalog::production(Arc::clone(&search_updates));
        Self {
            plugins: Vec::new(),
            runtime_enablement: None,
            missing_scan_inputs: crate::plugins::missing::MissingScanInputs::default(),
            services: PluginInternalServices {
                explorer_tabs_root: Arc::new(RwLock::new(None)),
                clipboard_modifier_catalog: catalog,
                mkmacro_store: store,
                search_updates,
                window_catalog,
                workspace_catalog: Arc::new(
                    crate::multi_manager::workspace_catalog::WorkspaceCatalog::default(),
                ),
                system_data_runtime: None,
            },
            next_plugin_epoch: 0,
            settings_catalog_revision: 0,
            deferred_dynamic_reloads: Vec::new(),
            #[cfg(test)]
            inert_for_test: false,
        }
    }

    /// Remove all registered plugins, deferring reload of a dynamic library while an owned plugin
    /// handle still pins its originating slot.
    pub fn clear_plugins(&mut self) {
        // Stop lifecycle-owned runtimes before slots can be pinned by an in-flight
        // search or deferred dynamic-library handle.
        for slot in &self.plugins {
            slot.request_enabled(false);
        }
        for slot in &self.plugins {
            if Arc::strong_count(slot) > 1
                && let Some(path) = slot.library_path.clone()
                && !self
                    .deferred_dynamic_reloads
                    .iter()
                    .any(|(existing, weak)| existing == &path && weak.strong_count() > 0)
            {
                self.deferred_dynamic_reloads
                    .push((path, Arc::downgrade(slot)));
            }
        }
        self.plugins.clear();
        self.bump_settings_catalog_revision();
    }

    /// Rebuild the plugin list, deferring dynamic paths whose prior plugin slot is still pinned.
    ///
    /// `actions` is the shared list of launcher actions. An [`Arc`] is used so
    /// plugins such as [`OmniSearchPlugin`](crate::plugins::omni_search::OmniSearchPlugin)
    /// can cheaply clone the pointer for read-only access without duplicating
    /// the underlying `Vec`. This keeps the action data consistent across the
    /// application while allowing plugins to inspect it from their own threads.
    pub fn reload_from_dirs(
        &mut self,
        dirs: &[String],
        clipboard_limit: usize,
        net_unit: NetUnit,
        reset_alarm: bool,
        plugin_settings: &std::collections::HashMap<String, Value>,
        actions: Arc<Vec<Action>>,
    ) {
        self.clear_plugins();
        // Drop previously loaded dynamic libraries to avoid accumulating
        // duplicate handles when reloading plugins.
        let mut system_data: Option<crate::plugins::system_data::SystemDataCache> = None;
        for &builtin in BUILTIN_ORDER {
            match builtin {
                Builtin::WebSearchPlugin => {
                    self.register_with_settings(WebSearchPlugin, plugin_settings)
                }
                Builtin::CalculatorPlugin => {
                    self.register_with_settings(CalculatorPlugin::default(), plugin_settings)
                }
                Builtin::UnitConvertPlugin => {
                    self.register_with_settings(UnitConvertPlugin, plugin_settings)
                }
                Builtin::BaseConvertPlugin => {
                    self.register_with_settings(BaseConvertPlugin, plugin_settings)
                }
                Builtin::DropCalcPlugin => self.register_with_settings(DropCalcPlugin, plugin_settings),
                Builtin::RunescapeSearchPlugin => {
                    self.register_with_settings(RunescapeSearchPlugin, plugin_settings)
                }
                Builtin::YoutubePlugin => self.register_with_settings(YoutubePlugin, plugin_settings),
                Builtin::RedditPlugin => self.register_with_settings(RedditPlugin, plugin_settings),
                Builtin::WikipediaPlugin => {
                    self.register_with_settings(WikipediaPlugin, plugin_settings)
                }
                Builtin::ClipboardPlugin => {
                    self.register_with_settings(ClipboardPlugin::new(clipboard_limit), plugin_settings)
                }
                Builtin::ClipboardModifyPlugin => self.register_with_settings(
                    ClipboardModifyPlugin::new(Arc::clone(&self.services.clipboard_modifier_catalog)),
                    plugin_settings,
                ),
                Builtin::BookmarksPlugin => {
                    self.register_with_settings(BookmarksPlugin::default(), plugin_settings)
                }
                Builtin::FoldersPlugin => {
                    self.register_with_settings(FoldersPlugin::default(), plugin_settings)
                }
                Builtin::FileSearchPlugin => {
                    self.register_with_settings(FileSearchPlugin::default(), plugin_settings)
                }
                Builtin::DiffPlugin => {
                    self.register_with_settings(DiffPlugin::default(), plugin_settings)
                }
                Builtin::OmniSearchPlugin => {
                    self.register_with_settings(OmniSearchPlugin::new(actions.clone()), plugin_settings)
                }
                Builtin::SystemPlugin => self.register_with_settings(SystemPlugin, plugin_settings),
                Builtin::ProcessesPlugin => self.register_with_settings(
                    ProcessesPlugin::new(
                        system_data
                            .as_ref()
                            .expect("system data runtime initialized")
                            .clone(),
                    ),
                    plugin_settings,
                ),
                Builtin::SysInfoPlugin => self.register_with_settings(
                    SysInfoPlugin::new(
                        system_data
                            .as_ref()
                            .expect("system data runtime initialized")
                            .clone(),
                    ),
                    plugin_settings,
                ),
                Builtin::NetworkPlugin => {
                    self.register_with_settings(NetworkPlugin::new(net_unit), plugin_settings)
                }
                Builtin::ShellPlugin => self.register_with_settings(ShellPlugin, plugin_settings),
                Builtin::HistoryPlugin => self.register_with_settings(HistoryPlugin, plugin_settings),
                Builtin::NotePlugin => {
                    self.register_with_settings(NotePlugin::default(), plugin_settings)
                }
                Builtin::TodoPlugin => {
                    self.register_with_settings(TodoPlugin::default(), plugin_settings)
                }
                Builtin::CalendarPlugin => self.register_with_settings(CalendarPlugin, plugin_settings),
                Builtin::SnippetsPlugin => {
                    self.register_with_settings(SnippetsPlugin::default(), plugin_settings)
                }
                Builtin::PasteSequencePlugin => {
                    self.register_with_settings(PasteSequencePlugin::default(), plugin_settings)
                }
                Builtin::MacrosPlugin => {
                    self.register_with_settings(MacrosPlugin::default(), plugin_settings)
                }
                Builtin::MkMacroPlugin => self.register_with_settings(
                    MkMacroPlugin::new(Arc::clone(&self.services.mkmacro_store)),
                    plugin_settings,
                ),
                Builtin::KeysPlugin => self.register_with_settings(KeysPlugin, plugin_settings),
                Builtin::MouseGesturesPlugin => {
                    self.register_with_settings(MouseGesturesPlugin::default(), plugin_settings)
                }
                Builtin::MultiManagerPlugin => {
                    self.register_with_settings(MultiManagerPlugin, plugin_settings)
                }
                Builtin::FavPlugin => {
                    self.register_with_settings(FavPlugin::default(), plugin_settings)
                }
                Builtin::MissingPlugin => self.register_with_settings(
                    MissingPlugin::new(
                        Arc::clone(&self.services.search_updates),
                        self.missing_scan_inputs.clone(),
                        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                    ),
                    plugin_settings,
                ),
                Builtin::RecyclePlugin => self.register_with_settings(RecyclePlugin, plugin_settings),
                Builtin::TempfilePlugin => self.register_with_settings(TempfilePlugin, plugin_settings),
                Builtin::MediaPlugin => self.register_with_settings(MediaPlugin, plugin_settings),
                Builtin::AsciiArtPlugin => {
                    self.register_with_settings(AsciiArtPlugin::default(), plugin_settings)
                }
                Builtin::EmojiPlugin => {
                    self.register_with_settings(EmojiPlugin::default(), plugin_settings)
                }
                Builtin::TextCasePlugin => self.register_with_settings(TextCasePlugin, plugin_settings),
                Builtin::ScreenshotPlugin => {
                    self.register_with_settings(ScreenshotPlugin, plugin_settings)
                }
                Builtin::PinboardPlugin => self.register_with_settings(PinboardPlugin, plugin_settings),
                Builtin::ScreenDrawPlugin => {
                    self.register_with_settings(ScreenDrawPlugin, plugin_settings)
                }
                Builtin::RecordingPlugin => {
                    self.register_with_settings(RecordingPlugin, plugin_settings)
                }
                Builtin::CropPlugin => self.register_with_settings(CropPlugin, plugin_settings),
                Builtin::DataPlugin => self.register_with_settings(DataPlugin, plugin_settings),
                Builtin::TimestampPlugin => {
                    self.register_with_settings(TimestampPlugin, plugin_settings)
                }
                Builtin::DateArithmeticPlugin => {
                    self.register_with_settings(DateArithmeticPlugin, plugin_settings)
                }
                Builtin::DiagramStudioPlugin => {
                    self.register_with_settings(DiagramStudioPlugin, plugin_settings)
                }
                Builtin::MarkdownStudioPlugin => {
                    self.register_with_settings(MarkdownStudioPlugin, plugin_settings)
                }
                Builtin::IpPlugin => self.register_with_settings(
                    IpPlugin::with_updates(Arc::clone(&self.services.search_updates)),
                    plugin_settings,
                ),
                Builtin::RandomPlugin => {
                    self.register_with_settings(RandomPlugin::default(), plugin_settings)
                }
                Builtin::RadialPlugin => self.register_with_settings(RadialPlugin, plugin_settings),
                Builtin::LoremPlugin => self.register_with_settings(LoremPlugin, plugin_settings),
                Builtin::ConvertPanelPlugin => {
                    self.register_with_settings(ConvertPanelPlugin, plugin_settings)
                }
                Builtin::JsonUtilityPlugin => {
                    self.register_with_settings(JsonUtilityPlugin, plugin_settings)
                }
                Builtin::XmlToolkitPlugin => {
                    self.register_with_settings(XmlToolkitPlugin, plugin_settings)
                }
                Builtin::ZipExtractorPlugin => {
                    self.register_with_settings(ZipExtractorPlugin, plugin_settings)
                }
                Builtin::ImageComparePlugin => {
                    self.register_with_settings(ImageComparePlugin, plugin_settings)
                }
                Builtin::DuplicateFinderPlugin => {
                    self.register_with_settings(DuplicateFinderPlugin, plugin_settings)
                }
                Builtin::FolderSizePlugin => {
                    self.register_with_settings(FolderSizePlugin, plugin_settings)
                }
                Builtin::ExplorerTabsPlugin => self.register_with_settings(
                    crate::plugins::explorer_tabs::ExplorerTabsPlugin::new(Arc::clone(
                        &self.services.explorer_tabs_root,
                    )),
                    plugin_settings,
                ),
                Builtin::FileLockPlugin => self.register_with_settings(FileLockPlugin, plugin_settings),
                Builtin::ActivityPlugin => self.register_with_settings(ActivityPlugin, plugin_settings),
                #[cfg(windows)]
                Builtin::FileOperationsPlugin => {
                    self.register_with_settings(FileOperationsPlugin, plugin_settings)
                }
                #[cfg(windows)]
                Builtin::DownloadsTriagePlugin => {
                    self.register_with_settings(DownloadsTriagePlugin, plugin_settings)
                }
                Builtin::NotificationInboxPlugin => {
                    self.register_with_settings(NotificationInboxPlugin, plugin_settings)
                }
                Builtin::TableUtilityPlugin => {
                    self.register_with_settings(TableUtilityPlugin, plugin_settings)
                }
                Builtin::CsvPlugin => self.register_with_settings(CsvPlugin, plugin_settings),
                Builtin::BatchRenamePlugin => {
                    self.register_with_settings(BatchRenamePlugin, plugin_settings)
                }
                Builtin::SearchReplacePlugin => {
                    self.register_with_settings(SearchReplacePlugin, plugin_settings)
                }
                Builtin::HotFolderPlugin => {
                    self.register_with_settings(HotFolderPlugin, plugin_settings)
                }
                Builtin::HashGeneratorPlugin => {
                    self.register_with_settings(HashGeneratorPlugin, plugin_settings)
                }
                Builtin::RegexTesterPlugin => {
                    self.register_with_settings(RegexTesterPlugin, plugin_settings)
                }
                Builtin::QrPlugin => self.register_with_settings(QrPlugin, plugin_settings),
                Builtin::ColorPickerPlugin => {
                    self.register_with_settings(ColorPickerPlugin::default(), plugin_settings)
                }
                Builtin::MousePlugin => self.register_with_settings(MousePlugin, plugin_settings),
                Builtin::OcrPlugin => self.register_with_settings(OcrPlugin, plugin_settings),
                Builtin::VolumePlugin => self.register_with_settings(
                    VolumePlugin::new(system_data.take().expect("system data runtime initialized")),
                    plugin_settings,
                ),
                Builtin::BrightnessPlugin => {
                    self.register_with_settings(BrightnessPlugin, plugin_settings)
                }
                Builtin::TaskManagerPlugin => {
                    self.register_with_settings(TaskManagerPlugin, plugin_settings)
                }
                Builtin::WindowsPlugin => self.register_with_settings(
                    WindowsPlugin::new(Arc::clone(&self.services.window_catalog)),
                    plugin_settings,
                ),
                Builtin::VirtualDesktopPlugin => self.register_with_settings(
                    VirtualDesktopPlugin::new(
                        Arc::clone(&self.services.workspace_catalog),
                        Arc::clone(&self.services.window_catalog),
                        actions.clone(),
                    ),
                    plugin_settings,
                ),
                Builtin::BrowserTabsPlugin => self.register_with_settings(
                    BrowserTabsPlugin::with_updates(Arc::clone(&self.services.search_updates)),
                    plugin_settings,
                ),
                Builtin::SettingsPlugin => self.register_with_settings(SettingsPlugin, plugin_settings),
                Builtin::HelpPlugin => self.register_with_settings(HelpPlugin, plugin_settings),
                Builtin::LayoutPlugin => self.register_with_settings(LayoutPlugin, plugin_settings),
                Builtin::LinkPlugin => self.register_with_settings(LinkPlugin, plugin_settings),
                Builtin::TimerPlugin => self.register_with_settings(TimerPlugin, plugin_settings),
                Builtin::StopwatchPlugin => {
                    self.register_with_settings(StopwatchPlugin::default(), plugin_settings)
                }
                Builtin::WeatherPlugin => self.register_with_settings(WeatherPlugin, plugin_settings),
            }
            match builtin_boundary(builtin) {
                BuiltinBoundary::SystemData => {
                    if self.services.system_data_runtime.is_none() {
                        self.services.system_data_runtime = Some(SystemDataRuntime::start(Arc::clone(
                            &self.services.search_updates,
                        )));
                    }
                    system_data = Some(
                        self.services
                            .system_data_runtime
                            .as_ref()
                            .expect("system data runtime initialized")
                            .cache(),
                    );
                }
                BuiltinBoundary::SavedAlarms => {
                    if reset_alarm {
                        crate::plugins::timer::reset_alarms_loaded();
                    }
                    crate::plugins::timer::load_saved_alarms();
                }
                BuiltinBoundary::None => {}
            }
        }
        for dir in dirs {
            tracing::debug!("loading plugins from {dir}");
            let _ = self.load_dir(dir, plugin_settings);
        }
        if let Some(enabled_plugins) = self.runtime_enablement.clone() {
            self.apply_runtime_enablement(enabled_plugins.as_ref());
        }
        tracing::debug!(loaded=?self.plugin_names());
    }

    pub fn register(&mut self, plugin: Box<dyn Plugin>) {
        tracing::debug!("registered plugin {}", plugin.name());
        let has_settings = plugin.default_settings().is_some();
        let capabilities = plugin
            .capabilities()
            .iter()
            .map(|capability| (*capability).to_owned())
            .collect();
        self.register_slot(
            plugin,
            None,
            None,
            PluginCatalogOrigin::Registered,
            has_settings,
            capabilities,
        );
    }

    fn register_slot(
        &mut self,
        plugin: Box<dyn Plugin>,
        library: Option<Arc<libloading::Library>>,
        library_path: Option<PathBuf>,
        catalog_origin: PluginCatalogOrigin,
        catalog_has_settings: bool,
        catalog_capabilities: Vec<String>,
    ) {
        self.next_plugin_epoch = self.next_plugin_epoch.wrapping_add(1).max(1);
        let name = plugin.name().to_string();
        self.plugins.push(Arc::new(PluginSlot {
            name,
            catalog_origin,
            catalog_has_settings,
            catalog_capabilities,
            plugin: RwLock::new(plugin),
            enablement: Mutex::new(PluginEnablement::default()),
            _library: library,
            library_path,
            epoch: self.next_plugin_epoch,
        }));
        self.bump_settings_catalog_revision();
    }

    fn register_with_settings<P: Plugin + 'static>(
        &mut self,
        mut plugin: P,
        settings: &std::collections::HashMap<String, Value>,
    ) {
        let name = plugin.name().to_owned();
        let has_settings = plugin.default_settings().is_some() || settings.contains_key(&name);
        if let Some(val) = settings.get(&name) {
            plugin.apply_settings(val);
        }
        let capabilities = plugin
            .capabilities()
            .iter()
            .map(|capability| (*capability).to_owned())
            .collect();
        tracing::debug!("registered plugin {name}");
        self.register_slot(
            Box::new(plugin),
            None,
            None,
            PluginCatalogOrigin::Builtin,
            has_settings,
            capabilities,
        );
    }

    /// Return a list of registered plugin names.
    pub fn plugin_names(&self) -> Vec<String> {
        self.plugins.iter().map(|slot| slot.name.clone()).collect()
    }

    pub fn deferred_plugin_reload_paths(&self) -> Vec<PathBuf> {
        self.deferred_dynamic_reloads
            .iter()
            .filter(|(_, slot)| slot.strong_count() > 0)
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Return names, descriptions and capabilities for all plugins.
    pub fn plugin_infos(&self) -> Vec<(String, String, Vec<String>)> {
        self.iter()
            .map(|p| {
                (
                    p.name().to_string(),
                    p.description().to_string(),
                    p.capabilities().iter().map(|c| c.to_string()).collect(),
                )
            })
            .collect()
    }

    /// Keep opt-in plugin runtimes aligned with launcher enablement. Managers used
    /// only for headless search do not call this and therefore never start them.
    pub fn sync_enabled_plugins(&mut self, enabled_plugins: Option<&HashSet<String>>) {
        let requested = Some(enabled_plugins.cloned());
        if self.runtime_enablement != requested {
            self.runtime_enablement = requested;
            self.bump_settings_catalog_revision();
        }
        self.apply_runtime_enablement(enabled_plugins);
    }

    /// Cheap invalidation token for an app-owned cached Settings catalog.
    /// Callers should request a snapshot only after this value changes.
    pub(crate) fn settings_catalog_revision(&self) -> u64 {
        self.settings_catalog_revision
    }

    /// Return immutable plugin metadata only when the caller's cached revision
    /// is stale. This never acquires a provider lock or copies private settings.
    pub(crate) fn settings_catalog_snapshot_if_changed(
        &self,
        known_revision: Option<u64>,
    ) -> Option<PluginCatalogSnapshot> {
        if known_revision == Some(self.settings_catalog_revision) {
            return None;
        }

        let enabled_plugins = self.runtime_enablement.as_ref().and_then(Option::as_ref);
        let mut plugins = self
            .plugins
            .iter()
            .map(|slot| PluginCatalogEntry {
                name: slot.name.clone(),
                origin: slot.catalog_origin,
                epoch: slot.epoch,
                has_settings: slot.catalog_has_settings,
                enabled: enabled_plugins.is_none_or(|enabled| enabled.contains(slot.name.as_str())),
                capabilities: slot.catalog_capabilities.clone(),
            })
            .collect::<Vec<_>>();
        plugins.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.origin.cmp(&right.origin))
                .then_with(|| left.epoch.cmp(&right.epoch))
        });
        Some(PluginCatalogSnapshot {
            revision: self.settings_catalog_revision,
            plugins,
        })
    }

    fn bump_settings_catalog_revision(&mut self) {
        self.settings_catalog_revision = self.settings_catalog_revision.wrapping_add(1).max(1);
    }

    fn apply_runtime_enablement(&mut self, enabled_plugins: Option<&HashSet<String>>) {
        for slot in &self.plugins {
            let enabled = enabled_plugins
                .map(|enabled| enabled.contains(slot.name.as_str()))
                .unwrap_or(true);
            slot.request_enabled(enabled);
        }
    }

    /// Collect command shortcuts from plugins filtered by `enabled_plugins`.
    pub fn commands_filtered(&self, enabled_plugins: Option<&HashSet<String>>) -> Vec<Action> {
        let mut out = Vec::new();
        for p in self.iter() {
            if let Some(set) = enabled_plugins
                && !set.contains(p.name())
            {
                continue;
            }
            out.extend(p.commands());
        }
        out
    }

    /// Collect command shortcuts from all plugins.
    pub fn commands(&self) -> Vec<Action> {
        self.commands_filtered(None)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = RwLockWriteGuard<'_, Box<dyn Plugin>>> {
        self.plugins
            .iter()
            .filter_map(|slot| slot.plugin.write().ok())
    }

    pub fn iter(&self) -> impl Iterator<Item = RwLockReadGuard<'_, Box<dyn Plugin>>> {
        self.plugins
            .iter()
            .filter_map(|slot| slot.plugin.read().ok())
    }

    pub(crate) fn owned_plugin(&self, name: &str) -> Option<OwnedPluginHandle> {
        self.plugins.iter().find_map(|slot| {
            let matches = slot.name == name;
            matches.then(|| OwnedPluginHandle {
                epoch: slot.epoch,
                slot: Arc::clone(slot),
            })
        })
    }

    pub(crate) fn try_write_plugin(
        &self,
        name: &str,
    ) -> Result<RwLockWriteGuard<'_, Box<dyn Plugin>>, &'static str> {
        let slot = self
            .plugins
            .iter()
            .find(|slot| slot.name == name)
            .ok_or("plugin unavailable")?;
        slot.plugin.try_write().map_err(|_| "plugin busy")
    }

    pub fn load_dir(
        &mut self,
        path: &str,
        plugin_settings: &std::collections::HashMap<String, Value>,
    ) -> anyhow::Result<()> {
        use std::ffi::OsStr;

        let ext = "dll";

        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if !file_type.is_file() {
                continue;
            }
            if entry.path().extension() != Some(OsStr::new(ext)) {
                continue;
            }
            let library_path = entry.path();
            self.deferred_dynamic_reloads
                .retain(|(_, slot)| slot.strong_count() > 0);
            if self
                .deferred_dynamic_reloads
                .iter()
                .any(|(deferred, _)| deferred == &library_path)
            {
                tracing::warn!(
                    path = %library_path.display(),
                    "plugin reload deferred while its previous instance is still active"
                );
                continue;
            }

            unsafe {
                let lib = Arc::new(Library::new(&library_path)?);
                let constructor: libloading::Symbol<unsafe extern "C" fn() -> Box<dyn Plugin>> =
                    lib.get(b"create_plugin")?;
                let mut plugin = constructor();
                let name = plugin.name().to_string();
                let has_settings =
                    plugin.default_settings().is_some() || plugin_settings.contains_key(&name);
                if let Some(val) = plugin_settings.get(&name) {
                    plugin.apply_settings(val);
                }
                let capabilities = plugin
                    .capabilities()
                    .iter()
                    .map(|capability| (*capability).to_owned())
                    .collect();
                self.register_slot(
                    plugin,
                    Some(lib),
                    Some(library_path),
                    PluginCatalogOrigin::DynamicLibrary,
                    has_settings,
                    capabilities,
                );
                tracing::debug!("loaded plugin {name}");
            }
        }
        Ok(())
    }

    /// Search with plugin and capability filters.
    pub fn search_filtered(
        &self,
        query: &str,
        enabled_plugins: Option<&HashSet<String>>,
        enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> Vec<Action> {
        let guards = self.iter().collect::<Vec<_>>();
        search_filtered_plugins(
            guards.iter().map(|plugin| &***plugin),
            query,
            enabled_plugins,
            enabled_caps,
        )
    }

    /// Whether this query explicitly targets an enabled, searchable plugin.
    ///
    /// This mirrors the same query planning and enabled/capability filtering
    /// used by launcher search without invoking any provider.
    pub(crate) fn has_enabled_query_prefix(
        &self,
        query: &str,
        enabled_plugins: Option<&HashSet<String>>,
        enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> bool {
        let (filtered_query, _) = split_action_filters(query);
        self.iter().any(|guard| {
            let plugin = &**guard;
            let query_plan = plugin_query_plan(plugin, query, &filtered_query);
            query_plan.query_head.is_some_and(|head| {
                plugin
                    .query_prefixes()
                    .iter()
                    .any(|prefix| prefix.eq_ignore_ascii_case(head))
                    && plugin_matches_search(plugin, Some(head), enabled_plugins, enabled_caps)
            })
        })
    }
}

pub fn search_filtered_plugins<'a>(
    plugins: impl IntoIterator<Item = &'a dyn Plugin>,
    query: &str,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Vec<Action> {
    search_filtered_plugins_mapped(
        plugins,
        query,
        enabled_plugins,
        enabled_caps,
        |_, action| action,
    )
}

/// Run the same provider routing as `search_filtered_plugins`, retaining the
/// identity of the provider that produced each complete action.
pub fn search_filtered_plugins_with_origin<'a>(
    plugins: impl IntoIterator<Item = &'a dyn Plugin>,
    query: &str,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Vec<(String, Action)> {
    search_filtered_plugins_mapped(
        plugins,
        query,
        enabled_plugins,
        enabled_caps,
        |name, action| (name.to_owned(), action),
    )
}

/// Query routing without invoking a provider. Consumers that need a terminal
/// result must account for every admitted provider before ranking any rows.
pub fn plugin_admitted_for_search(
    plugin: &dyn Plugin,
    query: &str,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> bool {
    let (filtered, _) = split_action_filters(query);
    let plan = plugin_query_plan(plugin, query, &filtered);
    plugin_matches_search(plugin, plan.query_head, enabled_plugins, enabled_caps)
}

fn search_filtered_plugins_mapped<'a, R>(
    plugins: impl IntoIterator<Item = &'a dyn Plugin>,
    query: &str,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    mut map: impl FnMut(&str, Action) -> R,
) -> Vec<R> {
    let result = project_filtered_plugins_with_origin(
        plugins, query, enabled_plugins, enabled_caps,
        |plugin, query| {
            let timer = crate::performance::Timer::start_if(crate::performance::enabled());
            let found = plugin.search(query);
            timer.finish_plugin(plugin.name());
            Ok::<_, std::convert::Infallible>(found)
        },
    );
    match result {
        Ok(rows) => rows.into_iter().map(|(name, action)| map(&name, action)).collect(),
        Err(never) => match never {},
    }
}

/// Route an alternate projection through the same query policy and action
/// filters as foreground search. A failed projection discards all partial rows.
pub fn project_filtered_plugins_with_origin<'a, E>(
    plugins: impl IntoIterator<Item = &'a dyn Plugin>,
    query: &str,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    mut project: impl FnMut(&dyn Plugin, &str) -> Result<Vec<Action>, E>,
) -> Result<Vec<(String, Action)>, E> {
    let (filtered_query, filters) = split_action_filters(query);
    let mut results = Vec::new();
    for plugin in plugins {
        let query_plan = plugin_query_plan(plugin, query, &filtered_query);
        if !plugin_matches_search(plugin, query_plan.query_head, enabled_plugins, enabled_caps) {
            continue;
        }
        let name = plugin.name();
        let found = project(plugin, query_plan.query)?;
        results.extend(
            filter_plugin_search_results(found, &filters, query_plan.apply_action_filters)
                .into_iter()
                .map(|action| (name.to_owned(), action)),
        );
    }
    Ok(results)
}

struct PluginQueryPlan<'a> {
    query: &'a str,
    query_head: Option<&'a str>,
    apply_action_filters: bool,
}

fn plugin_query_plan<'a>(
    plugin: &dyn Plugin,
    original_query: &'a str,
    filtered_query: &'a str,
) -> PluginQueryPlan<'a> {
    let literal_query = plugin.query_policy() == PluginQueryPolicy::Literal
        && query_head(original_query).is_some_and(|head| {
            plugin
                .query_prefixes()
                .iter()
                .any(|prefix| prefix.eq_ignore_ascii_case(head))
        });
    let query = if literal_query {
        original_query
    } else {
        filtered_query
    };

    PluginQueryPlan {
        query,
        query_head: query_head(query),
        apply_action_filters: !literal_query,
    }
}

fn query_head(query: &str) -> Option<&str> {
    query.split_whitespace().next()
}

fn filter_plugin_search_results(
    mut results: Vec<Action>,
    filters: &QueryFilters,
    apply_filters: bool,
) -> Vec<Action> {
    if apply_filters
        && (!filters.include_kinds.is_empty()
            || !filters.exclude_kinds.is_empty()
            || !filters.include_ids.is_empty()
            || !filters.exclude_ids.is_empty())
    {
        results.retain(|result| {
            action_matches_filters(&ActionFilterMetadata::from_action(result), filters)
        });
    }
    results
}

fn plugin_matches_search(
    plugin: &dyn Plugin,
    query_head: Option<&str>,
    enabled_plugins: Option<&HashSet<String>>,
    enabled_caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> bool {
    let name = plugin.name();
    if enabled_plugins.is_some_and(|list| !list.contains(name)) {
        return false;
    }
    if !crate::settings::provider_search_capability_enabled(enabled_caps, name) {
        return false;
    }
    if plugin.always_search() {
        return true;
    }
    let prefixes = plugin.query_prefixes();
    prefixes.is_empty()
        || query_head.is_some_and(|head| {
            prefixes
                .iter()
                .any(|prefix| prefix.eq_ignore_ascii_case(head))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn passive_builtin_catalog_preserves_order_uniqueness_and_lifecycle_boundaries() {
        let expected = vec![
            "web_search",
            "calculator",
            "unit_convert",
            "base_convert",
            "dropcalc",
            "runescape_search",
            "youtube",
            "reddit",
            "wikipedia",
            "clipboard",
            "clipboard_modify",
            "bookmarks",
            "folders",
            "file_search",
            "diff",
            "omni_search",
            "system",
            "processes",
            "sysinfo",
            "network",
            "shell",
            "history",
            "notes",
            "todo",
            "calendar",
            "snippets",
            "paste_sequence",
            "macros",
            "mkmacro",
            "keys",
            "mouse_gestures",
            "MultiManager",
            "favorites",
            "missing",
            "recycle",
            "tempfile",
            "media",
            "asciiart",
            "emoji",
            "text_case",
            "screenshot",
            "pinboard",
            "screen_draw",
            "recording",
            "crop",
            "data",
            "timestamp",
            "date_arithmetic",
            "diagram_studio",
            "markdown_studio",
            "ip",
            "random",
            "radial",
            "lorem",
            "convert_panel",
            "json_utility",
            "xml_toolkit",
            "zip_extractor",
            "image_compare",
            "duplicate_finder",
            "folder_size",
            "explorer_tabs",
            "file_lock",
            "activity",
            #[cfg(windows)]
            "file_operations",
            #[cfg(windows)]
            "downloads_triage",
            "notification_inbox",
            "table_utility",
            "csv",
            "batch_rename",
            "search_replace",
            "hotfolder",
            "hash_generator",
            "regex_tester",
            "qr",
            "color_picker",
            "mouse",
            "ocr",
            "volume",
            "brightness",
            "task_manager",
            "windows",
            "virtual_desktop",
            "browser_tabs",
            "settings",
            "help",
            "layout",
            "link",
            "timer",
            "stopwatch",
            "weather",
        ];
        let ids = builtin_plugin_ids();
        assert_eq!(ids, expected.as_slice());
        assert_eq!(ids.len(), if cfg!(windows) { 91 } else { 89 });
        assert_eq!(ids.iter().copied().collect::<HashSet<_>>().len(), ids.len());
        let mut sequence = Vec::new();
        for (&builtin, &id) in BUILTIN_ORDER.iter().zip(ids) {
            sequence.push(id);
            match builtin_boundary(builtin) {
                BuiltinBoundary::SystemData => sequence.push("<system-data>"),
                BuiltinBoundary::SavedAlarms => sequence.push("<saved-alarms>"),
                BuiltinBoundary::None => {}
            }
        }
        let system = sequence.iter().position(|id| *id == "system").unwrap();
        assert_eq!(&sequence[system..system + 3], &["system", "<system-data>", "processes"]);
        let stopwatch = sequence.iter().position(|id| *id == "stopwatch").unwrap();
        assert_eq!(&sequence[stopwatch..stopwatch + 3], &["stopwatch", "<saved-alarms>", "weather"]);
    }


    struct TerminalEscapeEchoPlugin {
        policy: PluginQueryPolicy,
        prefixes: &'static [&'static str],
    }

    impl Plugin for TerminalEscapeEchoPlugin {
        fn search(&self, query: &str) -> Vec<Action> {
            vec![Action {
                label: "Echo".into(),
                desc: "Echo".into(),
                action: "echo:terminal".into(),
                args: Some(query.to_owned()),
            }]
        }

        fn name(&self) -> &str {
            "terminal_escape_echo"
        }

        fn description(&self) -> &str {
            "Pure query echo"
        }

        fn capabilities(&self) -> &[&str] {
            &["search"]
        }

        fn query_policy(&self) -> PluginQueryPolicy {
            self.policy
        }

        fn query_prefixes(&self) -> &[&str] {
            self.prefixes
        }
    }

    #[test]
    fn action_filters_terminal_escape_matches_synchronous_and_snapshot_input() {
        let directory = tempfile::tempdir().unwrap();
        let mut manager = PluginManager::new_inert_for_test_at(directory.path());
        manager.register(Box::new(TerminalEscapeEchoPlugin {
            policy: PluginQueryPolicy::ActionFilters,
            prefixes: &[],
        }));

        for count in 1..=4 {
            let escapes = "\\".repeat(count);
            let input = format!(
                "  before\t kind:EcHo !kind:other id:ECHO:TERMINAL !id:other:terminal \"秘密 text\" tail{escapes}"
            );
            let expected = format!("before \"秘密 text\" tail{escapes}");
            let actions = manager.search_filtered(&input, None, None);
            let snapshot = manager.search_snapshot(None, None).search(&input);

            assert_eq!(actions.len(), 1);
            assert_eq!(snapshot.actions, actions);
            assert_eq!(actions[0].action, "echo:terminal");
            assert_eq!(actions[0].args.as_deref(), Some(expected.as_str()));
        }

        drop(manager);
        directory.close().expect("remove owned inert manager root");
    }

    #[test]
    fn matching_prefix_literal_terminal_escape_preserves_original_input() {
        let directory = tempfile::tempdir().unwrap();
        let mut manager = PluginManager::new_inert_for_test_at(directory.path());
        manager.register(Box::new(TerminalEscapeEchoPlugin {
            policy: PluginQueryPolicy::Literal,
            prefixes: &["literal"],
        }));
        let input = "  LiTeRaL\t kind:missing !id:echo:terminal \"秘密 text\" tail\\";
        let actions = manager.search_filtered(input, None, None);
        let snapshot = manager.search_snapshot(None, None).search(input);

        assert_eq!(actions.len(), 1);
        assert_eq!(snapshot.actions, actions);
        assert_eq!(actions[0].args.as_deref(), Some(input));

        drop(manager);
        directory.close().expect("remove owned inert manager root");
    }

    struct UnlabelledProviderPlugin;

    impl Plugin for UnlabelledProviderPlugin {
        fn search(&self, query: &str) -> Vec<Action> {
            if query.eq_ignore_ascii_case("unlabelled") {
                vec![Action {
                    label: "Provider result".into(),
                    desc: "Opaque provider output".into(),
                    action: "provider:opaque-result".into(),
                    args: None,
                }]
            } else {
                Vec::new()
            }
        }

        fn name(&self) -> &str {
            "unlabelled_provider"
        }

        fn description(&self) -> &str {
            "Test action provider"
        }

        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
    }

    #[test]
    fn provider_actions_match_on_synchronous_and_snapshot_paths() {
        let mut manager = PluginManager::new();
        manager.register(Box::new(UnlabelledProviderPlugin));

        let actions = manager.search_filtered("unlabelled", None, None);
        let snapshot = manager.search_snapshot(None, None).search("unlabelled");

        assert_eq!(actions.len(), 1);
        assert_eq!(snapshot.actions, actions);
    }

    #[test]
    fn settings_search_catalog_metadata_and_matching_do_not_wait_for_or_call_providers() {
        let mut manager = PluginManager::new_inert_for_test();
        let settings_ui_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        manager.register(Box::new(CatalogMetadataPlugin {
            settings_ui_calls: Arc::clone(&settings_ui_calls),
        }));
        let snapshot = manager
            .settings_catalog_snapshot_if_changed(None)
            .expect("first catalog read returns a snapshot");
        assert_eq!(snapshot.plugins.len(), 1);
        assert!(snapshot.plugins[0].has_settings);
        assert_eq!(snapshot.plugins[0].origin, PluginCatalogOrigin::Registered);
        assert!(
            manager
                .settings_catalog_snapshot_if_changed(Some(snapshot.revision))
                .is_none()
        );

        let catalog =
            crate::settings_editor::catalog::SettingsCatalog::from_plugin_snapshot(&snapshot);
        let revision = manager.settings_catalog_revision();
        let provider_guard = manager.plugins[0].plugin.write().unwrap();
        let (matched_tx, matched_rx) = std::sync::mpsc::channel();
        let matching = std::thread::spawn(move || {
            let matched_ids = catalog
                .search("catalog metadata test")
                .into_iter()
                .map(|entry| entry.id.as_str().to_owned())
                .collect::<Vec<_>>();
            let secret_ids = catalog
                .search("never-index-this-value")
                .into_iter()
                .map(|entry| entry.id.as_str().to_owned())
                .collect::<Vec<_>>();
            matched_tx.send((matched_ids, secret_ids)).unwrap();
        });
        let (matched_ids, secret_ids) = matched_rx
            .recv_timeout(std::time::Duration::from_millis(250))
            .expect("catalog matching completes while provider write lock is held");
        drop(provider_guard);
        matching.join().unwrap();

        assert!(matched_ids.iter().any(|id| id.ends_with("settings")));
        assert!(secret_ids.is_empty());
        assert_eq!(
            settings_ui_calls.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        assert_eq!(manager.settings_catalog_revision(), revision);
    }

    #[test]
    fn settings_search_catalog_revision_tracks_registration_enablement_and_epoch_replacement() {
        let mut manager = PluginManager::new_inert_for_test();
        manager.register(Box::new(NamedPlugin("catalog_revision")));
        let first = manager.settings_catalog_snapshot_if_changed(None).unwrap();
        assert!(
            manager
                .settings_catalog_snapshot_if_changed(Some(first.revision))
                .is_none()
        );

        manager.sync_enabled_plugins(Some(&HashSet::new()));
        let disabled = manager
            .settings_catalog_snapshot_if_changed(Some(first.revision))
            .expect("enablement changes invalidate the catalog");
        assert!(disabled.revision > first.revision);
        assert!(!disabled.plugins[0].enabled);

        manager.clear_plugins();
        manager.register(Box::new(NamedPlugin("catalog_revision")));
        let replacement = manager
            .settings_catalog_snapshot_if_changed(Some(disabled.revision))
            .expect("registration replacement invalidates the catalog");
        assert!(replacement.revision > disabled.revision);
        assert!(replacement.plugins[0].epoch > first.plugins[0].epoch);
    }

    #[test]
    fn query_prefix_respects_enabled_plugins_and_search_capability() {
        let mut manager = PluginManager::new_inert_for_test();
        manager.register(Box::new(
            crate::plugins::file_search::FileSearchPlugin::default(),
        ));
        manager.register(Box::new(RegexTesterPlugin));
        manager.register(Box::new(crate::plugins::mouse::MousePlugin));

        let enabled = HashSet::from([
            "file_search".to_owned(),
            "regex_tester".to_owned(),
            "mouse".to_owned(),
        ]);
        let search_caps = enabled
            .iter()
            .map(|name| (name.clone(), vec!["search".to_owned()]))
            .collect::<HashMap<_, _>>();
        for (prefix, query) in [
            ("fs", " \tFS   file main"),
            ("regex", " \tReGeX   test"),
            ("mouse", " \tMoUsE   coords"),
        ] {
            assert!(
                manager.has_enabled_query_prefix(query, Some(&enabled), Some(&search_caps)),
                "enabled {prefix} query with case and whitespace variation should override scope"
            );
        }
        assert!(!manager.has_enabled_query_prefix(
            "mouse coords",
            Some(&HashSet::new()),
            Some(&search_caps),
        ));
        assert!(!manager.has_enabled_query_prefix(
            "FS file",
            Some(&enabled),
            Some(&HashMap::from([("file_search".to_owned(), Vec::new())])),
        ));
        for partial in ["f", "reg", "mous"] {
            assert!(
                !manager.has_enabled_query_prefix(partial, Some(&enabled), Some(&search_caps)),
                "partial prefix {partial:?} must stay an ordinary scoped query"
            );
        }
    }

    #[test]
    fn hash_generator_search_uses_committed_enablement_and_capability_filters() {
        let plugin = HashGeneratorPlugin;
        let provider = [&plugin as &dyn Plugin];
        let default = search_filtered_plugins(provider, "hash", None, None);
        assert_eq!(default.len(), 1);
        assert_eq!(default[0].action, "hash:open");

        assert!(search_filtered_plugins(provider, "hash", Some(&HashSet::new()), None).is_empty());

        let enabled = HashSet::from(["hash_generator".to_owned()]);
        let disabled_search =
            HashMap::from([("hash_generator".to_owned(), vec!["clipboard".to_owned()])]);
        assert!(search_filtered_plugins(provider, "hash", Some(&enabled), Some(&disabled_search))
            .is_empty());

        let search_enabled =
            HashMap::from([("hash_generator".to_owned(), vec!["search".to_owned()])]);
        let filtered =
            search_filtered_plugins(provider, "hash", Some(&enabled), Some(&search_enabled));
        assert_eq!(filtered, default);
    }

    #[test]
    fn regex_tester_builtin_registration_and_filtered_routing() {
        let mut manager = PluginManager::new();
        manager.reload_from_dirs(
            &[],
            10,
            NetUnit::Auto,
            false,
            &HashMap::new(),
            Arc::new(Vec::new()),
        );
        assert!(
            manager
                .plugin_names()
                .iter()
                .any(|name| name == "regex_tester")
        );
        let enabled = HashSet::from(["regex_tester".to_owned()]);
        let search_caps = HashMap::from([("regex_tester".to_owned(), vec!["search".to_owned()])]);
        let actions = manager.search_filtered(" REGEX ", Some(&enabled), Some(&search_caps));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "regex:open");
        for query in ["regexfoo", "regex extra", "json"] {
            assert!(
                manager
                    .search_filtered(query, Some(&enabled), Some(&search_caps))
                    .is_empty()
            );
        }
        assert!(
            manager
                .search_filtered("regex", Some(&HashSet::new()), None)
                .is_empty()
        );
        let no_search_caps = HashMap::from([("regex_tester".to_owned(), Vec::new())]);
        assert!(
            manager
                .search_filtered("regex", Some(&enabled), Some(&no_search_caps))
                .is_empty()
        );
    }

    #[test]
    fn zip_extractor_builtin_registration_and_filtered_routing() {
        let mut workspace = crate::performance::workloads::IsolatedWorkspace::new();
        let profile = workspace.root().join("zip-extractor-plugin");
        std::fs::create_dir_all(&profile).expect("create task-owned ZIP plugin profile");
        workspace
            .scope_to_profile(&profile)
            .expect("scope real built-in reload to isolated ZIP profile");
        let mut manager = PluginManager::new_inert_for_test_at(&profile);
        manager.reload_from_dirs(
            &[],
            10,
            NetUnit::Auto,
            false,
            &HashMap::new(),
            Arc::new(Vec::new()),
        );
        assert!(
            manager
                .plugin_names()
                .iter()
                .any(|name| name == "zip_extractor")
        );
        let enabled = HashSet::from(["zip_extractor".to_owned()]);
        let search_caps = HashMap::from([("zip_extractor".to_owned(), vec!["search".to_owned()])]);
        let actions = manager.search_filtered(" ZIP ", Some(&enabled), Some(&search_caps));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "zip:open");
        assert!(actions[0].args.is_none());
        for query in ["zip archive.zip", "zip:open", "zipper"] {
            assert!(
                manager
                    .search_filtered(query, Some(&enabled), Some(&search_caps))
                    .is_empty(),
                "{query:?} must not become an action payload"
            );
        }
        drop(manager);
        workspace
            .finish()
            .expect("restore current directory and remove ZIP plugin profile");
    }

    #[test]
    fn mouse_builtin_registration_and_filtered_routing() {
        let mut manager = PluginManager::new();
        manager.reload_from_dirs(
            &[],
            10,
            NetUnit::Auto,
            false,
            &HashMap::new(),
            Arc::new(Vec::new()),
        );
        assert!(manager.plugin_names().iter().any(|name| name == "mouse"));

        let enabled = HashSet::from(["mouse".to_owned()]);
        let search_caps = HashMap::from([("mouse".to_owned(), vec!["search".to_owned()])]);
        let actions = manager.search_filtered(
            "MOUSE coords space CLIENT",
            Some(&enabled),
            Some(&search_caps),
        );
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "mouse:coords:space:client");
        for query in [
            "mousex coords toggle",
            "mouse coords crosshair opacity 1.1",
            "coord pick",
            "crosshair opacity 1.1",
        ] {
            assert!(
                manager
                    .search_filtered(query, Some(&enabled), Some(&search_caps))
                    .is_empty(),
                "{query}"
            );
        }
        let inventory = manager.search_filtered("mouse", Some(&enabled), Some(&search_caps));
        assert_eq!(inventory.len(), 25);
        assert_eq!(inventory, MousePlugin.commands());
        assert_eq!(inventory[0].action, "mouse:settings");
    }

    #[test]
    fn literal_qr_query_preserves_payload_in_sync_and_snapshot_search() {
        let mut manager = PluginManager::new();
        manager.register(Box::new(QrPlugin));
        let payload =
            "hello  \"world\" C:\\qr\n日本語 kind:private id:private !kind:other !id:other";
        let query = format!("  QR {payload}");

        let synchronous = manager.search_filtered(&query, None, None);
        let snapshot = manager.search_snapshot(None, None).search(&query);

        assert_eq!(synchronous.len(), 1);
        assert_eq!(synchronous[0].action, "qr:open");
        assert_eq!(synchronous[0].args.as_deref(), Some(payload));
        assert_eq!(snapshot.actions, synchronous);
        assert!(!snapshot.pending);
        assert_eq!(snapshot.start_revision, snapshot.provider_revision);
    }

    #[test]
    fn date_arithmetic_search_obeys_plugin_capability_and_prefix_filters() {
        let plugin = DateArithmeticPlugin;
        let enabled_plugins = HashSet::from(["date_arithmetic".to_owned()]);
        let disabled_plugins = HashSet::new();
        let enabled_search =
            HashMap::from([("date_arithmetic".to_owned(), vec!["search".to_owned()])]);
        let disabled_search = HashMap::from([("date_arithmetic".to_owned(), Vec::new())]);

        assert!(!plugin_matches_search(
            &plugin,
            Some("date"),
            Some(&disabled_plugins),
            None,
        ));
        assert!(!plugin_matches_search(
            &plugin,
            Some("date"),
            Some(&enabled_plugins),
            Some(&disabled_search),
        ));
        assert!(!plugin_matches_search(
            &plugin,
            Some("ts"),
            Some(&enabled_plugins),
            Some(&enabled_search),
        ));
        assert!(plugin_matches_search(
            &plugin,
            Some("date"),
            Some(&enabled_plugins),
            Some(&enabled_search),
        ));

        let routed = search_filtered_plugins(
            [&plugin as &dyn Plugin],
            "DATE 2026-10-05",
            Some(&enabled_plugins),
            Some(&enabled_search),
        );
        assert_eq!(routed.len(), 1);
        assert!(
            search_filtered_plugins(
                [&plugin as &dyn Plugin],
                "datefoo 2026-10-05",
                Some(&enabled_plugins),
                Some(&enabled_search),
            )
            .is_empty()
        );
    }

    struct BlockingPlugin {
        started: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    struct BlockingLifecyclePlugin {
        started: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        events: Arc<Mutex<Vec<bool>>>,
    }

    struct BlockingEnablementPlugin {
        false_started: std::sync::mpsc::Sender<()>,
        release_false: Mutex<std::sync::mpsc::Receiver<()>>,
        events: Arc<Mutex<Vec<bool>>>,
    }

    struct NamedPlugin(&'static str);

    struct CatalogMetadataPlugin {
        settings_ui_calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Plugin for CatalogMetadataPlugin {
        fn search(&self, _query: &str) -> Vec<Action> {
            Vec::new()
        }

        fn name(&self) -> &str {
            "catalog_metadata_test"
        }

        fn description(&self) -> &str {
            "catalog metadata test provider"
        }

        fn capabilities(&self) -> &[&str] {
            &["search"]
        }

        fn default_settings(&self) -> Option<Value> {
            Some(serde_json::json!({ "private_token": "never-index-this-value" }))
        }

        fn settings_ui(&mut self, _ui: &mut egui::Ui, _value: &mut Value) {
            self.settings_ui_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    struct LifecyclePlugin(Arc<Mutex<Vec<bool>>>);

    impl Plugin for LifecyclePlugin {
        fn search(&self, _: &str) -> Vec<Action> {
            Vec::new()
        }
        fn name(&self) -> &str {
            "lifecycle"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn capabilities(&self) -> &[&str] {
            &[]
        }
        fn set_enabled(&mut self, enabled: bool) {
            self.0.lock().unwrap().push(enabled);
        }
    }

    impl Plugin for BlockingEnablementPlugin {
        fn search(&self, _: &str) -> Vec<Action> {
            Vec::new()
        }
        fn name(&self) -> &str {
            "blocking_enablement"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn capabilities(&self) -> &[&str] {
            &[]
        }
        fn set_enabled(&mut self, enabled: bool) {
            self.events.lock().unwrap().push(enabled);
            if !enabled {
                self.false_started.send(()).unwrap();
                self.release_false.lock().unwrap().recv().unwrap();
            }
        }
    }

    impl Plugin for NamedPlugin {
        fn search(&self, _query: &str) -> Vec<Action> {
            Vec::new()
        }
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            self.0
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
    }

    struct CompletingTicketPlugin {
        updates: Arc<PluginSearchUpdates>,
    }

    impl Plugin for CompletingTicketPlugin {
        fn search(&self, _query: &str) -> Vec<Action> {
            let ticket = self.updates.schedule_or_join("completing");
            record_search_refresh_ticket("completing", ticket.id);
            self.updates.publish_ticket("completing", ticket.id);
            Vec::new()
        }
        fn name(&self) -> &str {
            "completing"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
    }

    impl Plugin for BlockingPlugin {
        fn search(&self, _query: &str) -> Vec<Action> {
            self.started.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Vec::new()
        }
        fn name(&self) -> &str {
            "blocking"
        }
        fn description(&self) -> &str {
            "blocking"
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
    }

    impl Plugin for BlockingLifecyclePlugin {
        fn search(&self, _query: &str) -> Vec<Action> {
            self.started.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Vec::new()
        }
        fn name(&self) -> &str {
            "blocking_lifecycle"
        }
        fn description(&self) -> &str {
            "blocking lifecycle test"
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
        fn set_enabled(&mut self, enabled: bool) {
            self.events.lock().unwrap().push(enabled);
        }
    }

    #[test]
    fn deferred_snapshot_releases_unrelated_plugin_guards_while_one_provider_blocks() {
        let mut manager = PluginManager::new();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        manager.register(Box::new(BlockingPlugin {
            started: started_tx,
            release: Mutex::new(release_rx),
        }));
        manager.register(Box::new(NamedPlugin("later")));
        let snapshot = manager.search_snapshot(None, None);
        let worker = std::thread::spawn(move || snapshot.search("needle"));

        started_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("blocking provider started");
        let unrelated_write_succeeds = manager.try_write_plugin("later").is_ok();
        release_tx.send(()).unwrap();
        worker.join().unwrap();

        assert!(unrelated_write_succeeds);
    }

    #[test]
    fn clearing_plugins_does_not_wait_for_provider_and_applies_disable_afterward() {
        let mut manager = PluginManager::new();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        manager.register(Box::new(BlockingLifecyclePlugin {
            started: started_tx,
            release: Mutex::new(release_rx),
            events: Arc::clone(&events),
        }));
        manager.sync_enabled_plugins(None);
        let snapshot = manager.search_snapshot(None, None);
        let search = std::thread::spawn(move || snapshot.search("needle"));
        started_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("blocking provider started");

        let (cleared_tx, cleared_rx) = std::sync::mpsc::channel();
        let clearer = std::thread::spawn(move || {
            manager.clear_plugins();
            cleared_tx.send(()).unwrap();
        });
        let cleared_before_release = cleared_rx
            .recv_timeout(std::time::Duration::from_millis(250))
            .is_ok();
        release_tx.send(()).unwrap();
        search.join().unwrap();
        clearer.join().unwrap();

        assert!(
            cleared_before_release,
            "clear must not wait on provider code"
        );
        assert_eq!(*events.lock().unwrap(), [true, false]);
    }

    #[test]
    fn newer_enablement_cannot_be_overwritten_by_an_in_flight_queued_disable() {
        let mut manager = PluginManager::new();
        let (false_started_tx, false_started_rx) = std::sync::mpsc::channel();
        let (release_false_tx, release_false_rx) = std::sync::mpsc::channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        manager.register(Box::new(BlockingEnablementPlugin {
            false_started: false_started_tx,
            release_false: Mutex::new(release_false_rx),
            events: Arc::clone(&events),
        }));
        manager.sync_enabled_plugins(None);
        let slot = Arc::clone(&manager.plugins[0]);

        // Queue a disable while the provider is read-locked, then let the
        // worker begin applying it. A newer enable request overlaps the
        // provider's disable hook and must run afterward as the final value.
        let read_guard = slot.plugin.read().unwrap();
        slot.request_enabled(false);
        drop(read_guard);

        let apply_slot = Arc::clone(&slot);
        let applying = std::thread::spawn(move || apply_slot.apply_pending_enabled());
        false_started_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("queued disable entered its lifecycle callback");

        let newer_slot = Arc::clone(&slot);
        let (request_started_tx, request_started_rx) = std::sync::mpsc::channel();
        let (request_done_tx, request_done_rx) = std::sync::mpsc::channel();
        let newer = std::thread::spawn(move || {
            request_started_tx.send(()).unwrap();
            newer_slot.request_enabled(true);
            request_done_tx.send(()).unwrap();
        });
        request_started_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("new enable request started");
        request_done_rx
            .recv_timeout(std::time::Duration::from_millis(250))
            .expect("newer enablement must publish without waiting for plugin code");

        release_false_tx.send(()).unwrap();
        applying.join().unwrap();
        newer.join().unwrap();

        assert_eq!(*events.lock().unwrap(), [true, false, true]);
    }

    #[test]
    fn built_in_search_updates_increment_generation_and_repaint() {
        let manager = PluginManager::new();
        let (repaint_tx, repaint_rx) = std::sync::mpsc::channel();
        manager.set_search_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let before = manager.search_generation();
        let source_before = manager.search_generation_for("test");
        manager.services.search_updates.notify("test");
        repaint_rx.recv().unwrap();
        assert_eq!(manager.search_generation(), before + 1);
        assert_eq!(manager.search_generation_for("test"), source_before + 1);
        assert_eq!(manager.search_generation_for("unrelated"), 0);
    }

    #[test]
    fn auxiliary_managers_do_not_start_lifecycle_plugins_without_owner_enablement() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut manager = PluginManager::new();
        manager.register(Box::new(LifecyclePlugin(Arc::clone(&events))));
        assert!(events.lock().unwrap().is_empty());

        manager.sync_enabled_plugins(None);
        manager.sync_enabled_plugins(Some(&HashSet::new()));
        manager.clear_plugins();
        assert_eq!(*events.lock().unwrap(), [true, false, false]);
    }

    #[test]
    fn refresh_tickets_distinguish_joined_fresh_and_unrelated_publications() {
        let updates = PluginSearchUpdates::default();
        let ticket = updates.schedule_or_join("windows");
        assert!(ticket.start);
        assert_eq!(updates.active_ticket("windows"), Some(ticket.id));
        assert_eq!(updates.published_ticket("windows"), None);
        updates.notify("browser_tabs");
        assert_eq!(updates.active_ticket("windows"), Some(ticket.id));
        assert_eq!(updates.published_ticket("windows"), None);
        updates.publish_ticket("windows", ticket.id);
        assert_eq!(updates.active_ticket("windows"), None);
        assert_eq!(updates.published_ticket("windows"), Some(ticket.id));
    }

    #[test]
    fn superseded_ticket_cannot_publish_or_notify() {
        let updates = PluginSearchUpdates::default();
        let stale = updates.schedule_or_join("windows");
        updates.cancel_ticket("windows", stale.id);
        let current = updates.schedule_or_join("windows");
        updates.publish_ticket("windows", stale.id);
        assert_eq!(updates.generation(), 1);
        assert_eq!(updates.active_ticket("windows"), Some(current.id));
        assert_eq!(updates.published_ticket("windows"), None);
        updates.publish_ticket("windows", current.id);
        assert_eq!(updates.generation(), 2);
        assert_eq!(updates.published_ticket("windows"), Some(current.id));
    }

    #[test]
    fn completed_before_search_returns_still_returns_exact_resolved_ticket() {
        let updates = Arc::new(PluginSearchUpdates::default());
        let mut manager = PluginManager::new();
        manager.services.search_updates = Arc::clone(&updates);
        manager.register(Box::new(CompletingTicketPlugin {
            updates: Arc::clone(&updates),
        }));
        let (_, ticket) = manager
            .search_plugin_with_ticket("completing", "query")
            .unwrap();
        let ticket = ticket.expect("search transaction ticket");
        assert!(manager.search_ticket_resolved("completing", ticket));
        assert_eq!(updates.published_ticket("completing"), Some(ticket));
    }

    #[test]
    fn cancellation_resolves_joined_waiters_and_allows_next_ticket() {
        let updates = PluginSearchUpdates::default();
        let first = updates.schedule_or_join("windows");
        let joined = updates.schedule_or_join("windows");
        assert_eq!(joined.id, first.id);
        assert!(!joined.start);
        updates.cancel_ticket("windows", first.id);
        assert!(updates.ticket_resolved("windows", joined.id));
        let next = updates.schedule_or_join("windows");
        assert!(next.start);
        assert_ne!(next.id, first.id);
    }

    #[test]
    fn plugin_instance_epoch_advances_across_reload() {
        let mut manager = PluginManager::new();
        manager.register(Box::new(NamedPlugin("epoch")));
        let first = manager.owned_plugin("epoch").unwrap().epoch;
        manager.clear_plugins();
        manager.register(Box::new(NamedPlugin("epoch")));
        assert!(manager.owned_plugin("epoch").unwrap().epoch > first);
    }

    #[cfg(windows)]
    #[test]
    fn owned_handle_pins_only_its_originating_library() {
        let first_library = Arc::new(unsafe { Library::new("kernel32.dll").unwrap() });
        let unrelated_library = Arc::new(unsafe { Library::new("kernel32.dll").unwrap() });
        let mut manager = PluginManager::new();
        manager.register_slot(
            Box::new(NamedPlugin("first")),
            Some(Arc::clone(&first_library)),
            Some(PathBuf::from("first.dll")),
            PluginCatalogOrigin::DynamicLibrary,
            false,
            Vec::new(),
        );
        manager.register_slot(
            Box::new(NamedPlugin("unrelated")),
            Some(Arc::clone(&unrelated_library)),
            Some(PathBuf::from("unrelated.dll")),
            PluginCatalogOrigin::DynamicLibrary,
            false,
            Vec::new(),
        );
        let first_handle = manager.owned_plugin("first").unwrap();
        manager.clear_plugins();
        assert_eq!(
            manager.deferred_plugin_reload_paths(),
            vec![PathBuf::from("first.dll")]
        );
        assert_eq!(Arc::strong_count(&first_library), 2);
        assert_eq!(Arc::strong_count(&unrelated_library), 1);
        drop(first_handle);
        assert_eq!(Arc::strong_count(&first_library), 1);
        assert!(manager.deferred_plugin_reload_paths().is_empty());
    }
    #[test]
    fn shared_catalog_handle_preserved_across_reload() {
        let mut manager = PluginManager::new();
        let handle = Arc::clone(&manager.internal_services().clipboard_modifier_catalog);
        manager.reload_from_dirs(
            &[],
            10,
            NetUnit::Auto,
            false,
            &HashMap::new(),
            Arc::new(Vec::new()),
        );
        assert!(Arc::ptr_eq(
            &handle,
            &manager.internal_services().clipboard_modifier_catalog
        ));

        let json_actions = manager.search_filtered("json pretty", None, None);
        assert!(json_actions.iter().any(|action| {
            action.action == "json_utility:format" && action.label == "Format JSON"
        }));
        let unrelated_actions = manager.search_filtered("jsonfoo", None, None);
        assert!(
            !unrelated_actions
                .iter()
                .any(|action| action.action.starts_with("json_utility:"))
        );
    }

    #[test]
    fn table_command_search_respects_enabled_plugin_and_search_capability() {
        let mut manager = PluginManager::new();
        manager.register(Box::new(TableUtilityPlugin));

        let enabled = HashSet::from(["table_utility".to_owned()]);
        let searchable = HashMap::from([("table_utility".to_owned(), vec!["search".to_owned()])]);
        let actions = manager.search_filtered("table", Some(&enabled), Some(&searchable));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "table:open");

        assert!(
            manager
                .search_filtered("table", Some(&HashSet::new()), Some(&searchable))
                .is_empty()
        );
        let no_search = HashMap::from([("table_utility".to_owned(), Vec::new())]);
        assert!(
            manager
                .search_filtered("table", Some(&enabled), Some(&no_search))
                .is_empty()
        );
    }

    #[test]
    fn blocked_search_settings_frame_reports_busy_without_waiting() {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mut manager = PluginManager::new();
        manager.register(Box::new(BlockingPlugin {
            started: started_tx,
            release: Mutex::new(release_rx),
        }));
        let handle = manager.owned_plugin("blocking").unwrap();
        let worker = std::thread::spawn(move || {
            let plugin = handle.read().unwrap();
            plugin.search("query");
        });
        started_rx.recv().unwrap();
        let mut rendered_busy = false;
        let context = egui::Context::default();
        context
            .run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if matches!(manager.try_write_plugin("blocking"), Err("plugin busy")) {
                        ui.label("blocking settings are temporarily busy; retry next frame.");
                        rendered_busy = true;
                    }
                });
            })
            .drop_without_applying_deltas();
        assert!(rendered_busy);
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(manager.try_write_plugin("blocking").is_ok());
    }
}
