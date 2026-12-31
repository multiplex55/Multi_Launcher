//! Plugin Home command shortcuts use the installed command metadata index.
use super::*;
use multi_launcher::dashboard::widgets::{PluginHomeConfig, PluginHomeMode};
use multi_launcher::launcher::command_help::CommandHelpProvider;
use multi_launcher::plugin::Plugin;
use std::sync::atomic::{AtomicBool, Ordering};

// These searches depend only on the supplied text and immutable tables.
// Other providers may sample live state or publish owner projections.
fn retained_search_supported(name: &str) -> bool {
    matches!(name, "activity" | "media" | "keys" | "timestamp" | "text_case" | "emoji"
        | "asciiart" | "base_convert" | "unit_convert" | "convert_panel"
        | "notes" | "folders" | "bookmarks" | "todo" | "calendar" | "calculator" | "date_arithmetic"
        | "qr" | "random" | "diff" | "image_compare" | "data" | "timer" | "MultiManager" | "hotfolder")
        || dialog_provider(name).is_some()
        || search_providers::WebProvider::from_name(name).is_some()
}

// Random search can generate values. Only the stock, argument-free password
// opener is delegated to this provider.
fn password_opener() -> &'static dyn Plugin {
    static OPENER: std::sync::LazyLock<super::super::password_generator::PasswordOpener> =
        std::sync::LazyLock::new(Default::default);
    &*OPENER
}

// Only immutable stock searches are eligible. Origin also checks the exact
// installed projection, including filters, limit and row position, on click.
fn dialog_provider(name: &str) -> Option<&'static dyn Plugin> {
    use multi_launcher::plugins;
    Some(match name {
        "settings" => &plugins::settings::SettingsPlugin,
        "json_utility" => &plugins::json_utility::JsonUtilityPlugin,
        "xml_toolkit" => &plugins::xml_toolkit::XmlToolkitPlugin,
        "regex_tester" => &plugins::regex_tester::RegexTesterPlugin,
        "markdown_studio" => &plugins::markdown_studio::MarkdownStudioPlugin,
        "diagram_studio" => &plugins::diagram_studio::DiagramStudioPlugin,
        "table_utility" => &plugins::table_utility::TableUtilityPlugin,
        "csv" => &plugins::csv::CsvPlugin,
        "notification_inbox" => &plugins::notification_inbox::NotificationInboxPlugin,
        "hash_generator" => &plugins::hash_generator::HashGeneratorPlugin,
        "help" => &plugins::help::HelpPlugin,
        "batch_rename" => &plugins::batch_rename::BatchRenamePlugin,
        "search_replace" => &plugins::search_replace::SearchReplacePlugin,
        "duplicate_finder" => &plugins::duplicate_finder::DuplicateFinderPlugin,
        "folder_size" => &plugins::folder_size::FolderSizePlugin,
        #[cfg(windows)]
        "file_operations" => &plugins::file_operations::FileOperationsPlugin,
        #[cfg(windows)]
        "file_lock" => &plugins::file_lock::FileLockPlugin,
        #[cfg(windows)]
        "zip_extractor" => &plugins::zip_extractor::ZipExtractorPlugin,
        _ => return None,
    })
}

fn search_rows(
    providers: &search_providers::InstalledLauncherProviders, plugin: &dyn Plugin, seed: &str, limit: usize,
) -> Result<Vec<Action>, String> {
    // QR treats everything following its command as literal input. Do not
    // interpret that input as filters or prepare an auto-filled generator.
    if plugin.name() == "qr" && !seed.trim().eq_ignore_ascii_case("qr") {
        return Ok(Vec::new());
    }
    project_search(plugin.name(), seed, limit, |query| match plugin.name() {
        "calculator" if !query.eq_ignore_ascii_case("calc pad") => Ok(Vec::new()),
        "random" if query.eq_ignore_ascii_case("password") => Ok(password_opener().search(query)),
        "random" => Ok(Vec::new()),
        "calendar" if calendar_open_view(query).is_some() => Ok(search_providers::CalendarBare.search(query)),
        "calendar" => Ok(Vec::new()),
        "diff" if !query.eq_ignore_ascii_case("diff") => Ok(Vec::new()),
        "timer" if !["timer", "alarm"].iter().any(|opener| query.eq_ignore_ascii_case(opener)) => Ok(Vec::new()),
        // Relative dates are supplied by the HomePage publication. The only
        // date row that may be reprojected here is the constant Studio opener.
        "date_arithmetic" if query.eq_ignore_ascii_case("date studio") =>
            Ok(multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin.search(query)),
        "date_arithmetic" => Err("Date results require their published Home page.".into()),
        _ => providers.retained_projection(plugin, query),
    })
}

fn dashboard_search_rows(
    root: &RootWindow, plugin: &dyn Plugin, seed: &str, limit: usize,
) -> Result<Vec<Action>, String> {
    let providers = &root.search_catalog.providers;
    if !matches!(plugin.name(), "notes" | "folders" | "bookmarks" | "todo") {
        return search_rows(providers, plugin, seed, limit);
    }
    project_search(plugin.name(), seed, limit, |query| match plugin.name() {
        "notes" => {
            let mut owner = providers.pinned_notes().ok_or("Notes search is unavailable.")?;
            if !owner.prepare_pinned_relationship(query, &root.todo_owner) {
                return Err("Notes relationship results are unavailable.".into());
            }
            Ok(owner.search(query))
        }
        "folders" => Ok(providers.pinned_folders().ok_or("Folders search is unavailable.")?.search(query)),
        "bookmarks" => Ok(providers.pinned_bookmarks().ok_or("Bookmarks search is unavailable.")?.search(query)),
        "todo" => {
            if !root.todo_membership_enabled() { return Err("Todo search is disabled.".into()); }
            let rows = super::super::todo_view::project_pinned_todos(&root.todo_owner, query);
            if rows.is_empty() { Ok(super::super::todo_view::pinned_todo_navigation(query)) }
            else { Ok(rows.into_iter().map(|(action, _)| action).collect()) }
        }
        _ => providers.retained_projection(plugin, query),
    })
}

fn project_search(
    name: &str, seed: &str, limit: usize, project: impl FnOnce(&str) -> Result<Vec<Action>, String>,
) -> Result<Vec<Action>, String> {
    let (query, filters) = multi_launcher::common::query::split_action_filters(seed);
    if seed.trim().is_empty() { return Ok(Vec::new()); }
    if !retained_search_supported(name) {
        return Err(format!("Plugin '{name}' has no retained search preview."));
    }
    let actions = project(query.trim())?;
    Ok(multi_launcher::common::query::apply_action_filters(actions, &filters)
        .into_iter().take(limit.max(1)).collect())
}

fn installed_plugin<'a>(
    config: &PluginHomeConfig, providers: &'a search_providers::InstalledLauncherProviders,
    help: &[CommandHelpProvider],
    enabled: Option<&HashSet<String>>,
) -> Result<&'a dyn Plugin, String> {
    let selected_name = provider(config, help, enabled)?.name.as_str();
    let mut matches = providers.plugins().filter(|p| p.name() == selected_name);
    let selected = matches.next().ok_or_else(|| format!("Plugin '{selected_name}' not found."))?;
    if matches.next().is_some() {
        return Err("Plugin identity is ambiguous.".into());
    }
    Ok(selected)
}

pub(in crate::gpui_frontend) fn chooser_names(providers: &search_providers::InstalledLauncherProviders, enabled: Option<&HashSet<String>>) -> Vec<String> {
    let mut names: Vec<_> = providers.plugins().filter(|p| enabled.is_none_or(|set| set.contains(p.name())))
        .map(|p| p.name().to_owned()).collect();
    names.sort();
    names.dedup();
    names
}

fn provider<'a>(
    config: &PluginHomeConfig, providers: &'a [CommandHelpProvider], enabled: Option<&HashSet<String>>,
) -> Result<&'a CommandHelpProvider, String> {
    let order = multi_launcher::plugin::builtin_plugin_ids();
    let selected = match config.plugin.as_deref() {
        Some(name) => providers.iter().find(|provider| provider.name == name),
        None => providers.iter().min_by_key(|provider|
            order.iter().position(|id| *id == provider.name).unwrap_or(usize::MAX)),
    }.ok_or_else(|| config.plugin.as_ref().map_or_else(
        || "No plugins available.".to_owned(), |name| format!("Plugin '{name}' not found.")))?;
    if enabled.is_some_and(|enabled| !enabled.contains(&selected.name)) {
        return Err(format!("Plugin '{}' is disabled.", selected.name));
    }
    Ok(selected)
}

fn commands(provider: &CommandHelpProvider, limit: usize) -> &[Action] {
    &provider.commands[..provider.commands.len().min(limit.max(1))]
}

fn command_current(provider: &CommandHelpProvider, limit: usize, index: usize, action: &Action) -> bool {
    commands(provider, limit).get(index) == Some(action)
}

fn query_outcome(action: &Action) -> Option<CommandOutcome> {
    if !matches!(parse_action(action), Ok(Command::Query(QueryCommand::Set { .. }))) { return None; }
    let installed = parse_installed_search_invocation(action.clone(), ActivationSource::Dashboard).ok()?;
    let InstalledSearchRoute::QuerySet(outcome) = installed.route else { return None; };
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

enum TileAction {
    Query(CommandOutcome),
    Settings,
    SettingsSearch(String),
    DashboardSettings,
    Theme,
    Json(multi_launcher::commands::JsonUtilityIntent),
    Xml,
    Regex,
    Markdown,
    Diagram,
    Table(multi_launcher::table_utility::TableUtilityProfile),
    Inbox,
    HashOrHelp(Box<InstalledSearchInvocation>),
    BatchRename,
    SearchReplace,
    DuplicateFinder,
    FolderSize,
    #[cfg(windows)]
    FileOperations,
    #[cfg(windows)]
    FileLock,
    #[cfg(windows)]
    ZipExtractor,
    Activity,
    ConvertPanel,
    CalculationPad,
    DateStudio,
    Qr,
    Password,
    Calendar,
    Diff(multi_launcher::diff::query::DiffOpenPayload),
    ImageCompare,
    DataHealth,
    Timer(bool),
    MultiManager,
    MultiManagerSettings,
    HotFolder,
    Web(search_providers::WebProvider, multi_launcher::commands::ExternalCommand),
}

impl TileAction {
    fn dialog_label<'a>(&self, action: &'a Action) -> Option<&'a str> {
        match self {
            Self::Settings | Self::DashboardSettings | Self::Theme | Self::SettingsSearch(_) | Self::Inbox
            | Self::Table(_) | Self::SearchReplace | Self::DuplicateFinder | Self::FolderSize
            | Self::Activity | Self::ConvertPanel | Self::Password | Self::ImageCompare
            | Self::DataHealth | Self::Timer(_) | Self::MultiManager | Self::MultiManagerSettings =>
                Some(action.label.as_str()),
            #[cfg(windows)]
            Self::FileOperations | Self::FileLock => Some(action.label.as_str()),
            Self::HashOrHelp(installed) if matches!(installed.route, InstalledSearchRoute::Help) =>
                Some(action.label.as_str()),
            _ => None,
        }
    }
}

fn utility_dialog(name: &str, seed: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> Option<TileAction> {
    let (query, filters) = multi_launcher::common::query::split_action_filters(seed);
    let query = query.trim();
    if action.args.is_some() || !multi_launcher::common::query::action_matches_filters(
        &multi_launcher::common::query::ActionFilterMetadata::from_action(action), &filters)
    { return None; }
    match name {
        "calculator" if query.eq_ignore_ascii_case("calc pad")
            && super::super::calculation_pad::current_provider(seed, action, enabled, caps) => Some(TileAction::CalculationPad),
        "date_arithmetic" if query.eq_ignore_ascii_case("date studio")
            && super::super::date_search::current_studio(name, seed, action, enabled, caps) => Some(TileAction::DateStudio),
        "qr" if seed.trim().eq_ignore_ascii_case("qr")
            && super::super::qr_generator::current_provider_payload(query, action) == Some(None)
            && search_providers::search_routed([&multi_launcher::plugins::qr::QrPlugin as &dyn Plugin], seed, enabled, caps)
                .iter().any(|(provider, row)| provider == name && row == action) => Some(TileAction::Qr),
        "random" if query.eq_ignore_ascii_case("password")
            && matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::PasswordGenerator)))
            && search_providers::search_routed([password_opener()], seed, enabled, caps)
                .iter().any(|(provider, row)| provider == name && row == action) => Some(TileAction::Password),
        _ => None,
    }
}

fn ordinary_utility_dialog(name: &str, seed: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> Option<TileAction> {
    let (query, filters) = multi_launcher::common::query::split_action_filters(seed);
    let query = query.trim();
    if action.args.is_some() || !multi_launcher::common::query::action_matches_filters(
        &multi_launcher::common::query::ActionFilterMetadata::from_action(action), &filters)
    { return None; }
    match (name, parse_action(action).ok()?) {
        ("diff", Command::Diff(multi_launcher::commands::DiffCommand::Open(payload)))
            if query.eq_ignore_ascii_case("diff") && payload.left.is_none() && payload.right.is_none()
                && super::super::diff_view::provider_is_current(seed, action, enabled, caps) => Some(TileAction::Diff(payload)),
        ("image_compare", Command::Dialog(DialogCommand::ImageCompare))
            if query.eq_ignore_ascii_case("imgdiff")
                && super::super::image_compare::current_row(seed, action, enabled, caps) => Some(TileAction::ImageCompare),
        ("data", Command::Data(multi_launcher::commands::DataCommand::Dialog | multi_launcher::commands::DataCommand::Health))
            if ["data", "data health"].iter().any(|opener| query.eq_ignore_ascii_case(opener))
                && super::super::data_health_host::current_row(seed, action, enabled, caps) => Some(TileAction::DataHealth),
        ("timer", Command::Timer(multi_launcher::commands::TimerCommand::TimerDialog))
            if query.eq_ignore_ascii_case("timer")
                && super::super::timer_view::current_provider(seed, action, enabled, caps) => Some(TileAction::Timer(false)),
        ("timer", Command::Timer(multi_launcher::commands::TimerCommand::AlarmDialog))
            if query.eq_ignore_ascii_case("alarm")
                && super::super::timer_view::current_provider(seed, action, enabled, caps) => Some(TileAction::Timer(true)),
        ("MultiManager", Command::MultiManager(multi_launcher::commands::MultiManagerCommand::Open))
            if super::super::multi_manager::current_provider(seed, action, enabled, caps) => Some(TileAction::MultiManager),
        ("MultiManager", Command::MultiManager(multi_launcher::commands::MultiManagerCommand::Settings))
            if super::super::multi_manager::current_provider(seed, action, enabled, caps) => Some(TileAction::MultiManagerSettings),
        ("hotfolder", Command::HotFolder(multi_launcher::commands::HotFolderCommand::Open))
            if query.eq_ignore_ascii_case("hotfolder")
                && super::super::hotfolder::provider_is_current(seed, action, enabled, caps) => Some(TileAction::HotFolder),
        _ => None,
    }
}

fn calendar_open_view(query: &str) -> Option<&'static str> {
    let mut words = query.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("cal") { return None; }
    let view = match words.next() {
        None => "default",
        Some(word) if word.eq_ignore_ascii_case("day") => "day",
        Some(word) if word.eq_ignore_ascii_case("week") => "week",
        Some(word) if word.eq_ignore_ascii_case("month") => "month",
        _ => return None,
    };
    words.next().is_none().then_some(view)
}

// Other Calendar rows may search, mutate data, or depend on the current date.
fn calendar_home_row(name: &str, seed: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    use multi_launcher::commands::CalendarCommand;
    let (query, _) = multi_launcher::common::query::split_action_filters(seed);
    let Some(expected) = calendar_open_view(&query) else { return false; };
    name == "calendar" && action.args.is_none()
        && matches!(parse_action(action), Ok(Command::Calendar(CalendarCommand::Open { view })) if view == expected)
        && super::super::calendar_view::current_provider(seed, action, enabled, caps)
}

// Command Help deliberately omits the Dashboard and Theme dialogs. Plugin
// Home can also route those entries through their dedicated Settings owners.
fn settings_commands(config: &PluginHomeConfig, providers: &search_providers::InstalledLauncherProviders,
    help: &[CommandHelpProvider], enabled: Option<&HashSet<String>>) -> Result<Vec<Action>, String> {
    let plugin = installed_plugin(config, providers, help, enabled)?;
    if plugin.name() != "settings" { return Err("Settings is unavailable.".into()); }
    Ok(plugin.commands().into_iter().take(config.limit.max(1)).collect())
}

fn search_dialog(name: &str, seed: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> Option<TileAction> {
    use multi_launcher::commands::{JsonUtilityCommand, TableUtilityCommand, XmlToolkitCommand};
    let plugin = dialog_provider(name)?;
    if name != "settings" && action.args.is_some() { return None; }
    if !search_providers::search_routed([plugin], seed, enabled, caps).into_iter()
        .any(|(provider, row)| provider == name && row == *action)
    { return None; }
    match (name, parse_action(action).ok()?) {
        ("settings", Command::Dialog(DialogCommand::Settings)) => Some(TileAction::Settings),
        ("settings", Command::Dialog(DialogCommand::SettingsSearch { query })) => Some(TileAction::SettingsSearch(query)),
        ("settings", Command::Dialog(DialogCommand::DashboardSettings)) => Some(TileAction::DashboardSettings),
        ("settings", Command::Dialog(DialogCommand::Theme)) => Some(TileAction::Theme),
        ("json_utility", Command::JsonUtility(JsonUtilityCommand::Open { intent })) => Some(TileAction::Json(intent)),
        ("xml_toolkit", Command::XmlToolkit(XmlToolkitCommand::Open)) => Some(TileAction::Xml),
        ("regex_tester", Command::Dialog(DialogCommand::RegexTester)) => Some(TileAction::Regex),
        ("markdown_studio", Command::Dialog(DialogCommand::MarkdownStudio)) => Some(TileAction::Markdown),
        ("diagram_studio", Command::Dialog(DialogCommand::DiagramStudio)) => Some(TileAction::Diagram),
        ("table_utility" | "csv", Command::TableUtility(TableUtilityCommand::Open { profile })) => Some(TileAction::Table(profile)),
        ("notification_inbox", Command::Dialog(DialogCommand::NotificationInbox)) => Some(TileAction::Inbox),
        ("hash_generator", Command::HashGenerator(HashGeneratorCommand::Open))
        | ("help", Command::Dialog(DialogCommand::Help)) => {
            let installed = parse_installed_search_invocation(action.clone(), ActivationSource::Dashboard).ok()?;
            matches!((&installed.route, name), (InstalledSearchRoute::HashOpen, "hash_generator")
                | (InstalledSearchRoute::Help, "help")).then(|| TileAction::HashOrHelp(Box::new(installed)))
        }
        ("batch_rename", Command::BatchRename(multi_launcher::commands::BatchRenameCommand::Open)) => Some(TileAction::BatchRename),
        ("search_replace", Command::SearchReplace(multi_launcher::commands::SearchReplaceCommand::Open)) => Some(TileAction::SearchReplace),
        ("duplicate_finder", Command::Dialog(DialogCommand::DuplicateFinder)) => Some(TileAction::DuplicateFinder),
        ("folder_size", Command::Dialog(DialogCommand::FolderSize)) => Some(TileAction::FolderSize),
        #[cfg(windows)]
        ("file_operations", Command::Dialog(DialogCommand::FileOperationsCenter)) => Some(TileAction::FileOperations),
        #[cfg(windows)]
        ("file_lock", Command::Dialog(DialogCommand::FileLock { path: None })) => Some(TileAction::FileLock),
        #[cfg(windows)]
        ("zip_extractor", Command::ZipExtractor(multi_launcher::commands::ZipExtractorCommand::Open)) => Some(TileAction::ZipExtractor),
        _ => None,
    }
}

fn tile_action(
    mode: PluginHomeMode, name: &str, seed: Option<&str>, action: &Action,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<TileAction> {
    if mode == PluginHomeMode::Search && let Some(provider) = search_providers::WebProvider::from_name(name) {
        let seed = seed?;
        let (query, filters) = multi_launcher::common::query::split_action_filters(seed);
        if enabled.is_some_and(|set| !set.contains(name))
            || !multi_launcher::settings::provider_search_capability_enabled(caps, name)
            || !multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(action), &filters)
            || !provider.is_current(query.trim(), action, enabled, caps)
        { return None; }
        let (kind, command) = external_launch::provider_association_by_name(name, action)?;
        if kind != external_launch::AssociationKind::Web(provider) { return None; }
        return Some(TileAction::Web(provider, command));
    }
    if mode == PluginHomeMode::Search && matches!(name, "diff" | "image_compare" | "data" | "timer" | "MultiManager" | "hotfolder") {
        return ordinary_utility_dialog(name, seed?, action, enabled, caps);
    }
    if mode == PluginHomeMode::Search && name == "calendar" {
        return calendar_home_row(name, seed?, action, enabled, caps).then_some(TileAction::Calendar);
    }
    if mode == PluginHomeMode::Search && matches!(name, "calculator" | "date_arithmetic" | "qr" | "random") {
        return utility_dialog(name, seed?, action, enabled, caps);
    }
    if mode == PluginHomeMode::Search && dialog_provider(name).is_some() {
        return search_dialog(name, seed?, action, enabled, caps);
    }
    if let Some(outcome) = query_outcome(action) {
        return Some(TileAction::Query(outcome));
    }
    if mode == PluginHomeMode::Commands && name == "settings" && action.args.is_none()
        && enabled.is_none_or(|plugins| plugins.contains(name))
        && multi_launcher::settings::provider_search_capability_enabled(caps, name)
        && multi_launcher::plugins::settings::SettingsPlugin.commands().contains(action)
    {
        return match parse_action(action).ok()? {
            Command::Dialog(DialogCommand::Settings) => Some(TileAction::Settings),
            Command::Dialog(DialogCommand::DashboardSettings) => Some(TileAction::DashboardSettings),
            Command::Dialog(DialogCommand::Theme) => Some(TileAction::Theme),
            _ => None,
        };
    }
    if mode != PluginHomeMode::Search || action.args.is_some() { return None; }
    let query = seed?;
    match name {
        "activity" if activity::provider_is_current(query, action, enabled, caps) => Some(TileAction::Activity),
        "convert_panel" if convert_panel::current_row(query, action, enabled, caps) => Some(TileAction::ConvertPanel),
        _ => None,
    }
}

#[derive(Clone)]
struct Origin {
    slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    provider: String, index: usize, action: Action, mode: PluginHomeMode,
    seed: Option<String>, claimed: Arc<AtomicBool>,
    configured_plugin: Option<String>, limit: usize,
}

impl Origin {
    fn matches_search_row(&self, provider: &str, rows: &[Action]) -> bool {
        self.mode == PluginHomeMode::Search && provider == self.provider
            && rows.get(self.index) == Some(&self.action)
    }

    fn claim(&self) -> bool {
        !self.claimed.swap(true, Ordering::AcqRel)
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        if !root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx) {
            return false;
        }
        self.row_current(root)
    }

    fn row_current(&self, root: &RootWindow) -> bool {
        let enabled = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
        root.dashboard_source.claim(|snapshot| {
            snapshot.generation == self.generation && snapshot.slots.iter().any(|slot| {
                let Widget::PluginHome { config, valid: true } = &slot.widget else { return false; };
                if slot.identity != self.slot || config.mode != self.mode || config.query_seed != self.seed
                    || config.plugin != self.configured_plugin || config.limit != self.limit { return false; }
                match self.mode {
                    PluginHomeMode::Commands => provider(config, &root.search_catalog.command_help_providers, enabled.as_deref()).is_ok_and(|provider|
                        provider.name == self.provider && if self.provider == "settings" {
                            !root.plugin_membership_uncertain && !root.pending_search_save.pending_for("settings")
                                && settings_commands(config, &root.search_catalog.providers, &root.search_catalog.command_help_providers,
                                    enabled.as_deref()).is_ok_and(|rows| rows.get(self.index) == Some(&self.action))
                        } else { command_current(provider, config.limit, self.index, &self.action) }),
                    PluginHomeMode::Search => installed_plugin(config, &root.search_catalog.providers, &root.search_catalog.command_help_providers, enabled.as_deref()).is_ok_and(|plugin|
                        !root.plugin_membership_uncertain && !root.pending_search_save.pending_for(plugin.name())
                        && plugin.name() == self.provider
                        && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), plugin.name())
                        && dashboard_search_rows(root, plugin, config.query_seed.as_deref().unwrap_or_default(), config.limit)
                            .is_ok_and(|rows| self.matches_search_row(plugin.name(), &rows))),
                }
            })
        })
    }
}

// A web result is an external effect. Keep its exact Home slot, query and
// provider receipt alive through the shell handoff.
#[derive(Clone)]
pub(in crate::gpui_frontend) struct WebHomeOrigin {
    origin: Origin,
    provider: search_providers::WebProvider,
    source: Arc<super::Source>,
    settings_path: String,
}

pub(super) fn web_home_row(
    provider: search_providers::WebProvider, seed: &str, limit: usize, index: usize, action: &Action,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let name = provider.plugin().name();
    if !multi_launcher::settings::provider_search_capability_enabled(caps, name)
        || enabled.is_some_and(|set| !set.contains(name))
    { return false; }
    let (query, _) = multi_launcher::common::query::split_action_filters(seed);
    provider.is_current(query.trim(), action, enabled, caps)
        && project_search(name, seed, limit, |query| Ok(provider.plugin().search(query)))
            .is_ok_and(|rows| rows.get(index) == Some(action))
}

#[derive(Clone, Copy)]
pub(super) struct WebProjection<'a> {
    pub provider: search_providers::WebProvider,
    pub seed: &'a str,
    pub limit: usize,
    pub index: usize,
    pub action: &'a Action,
}

impl WebProjection<'_> {
    fn policy_current(&self, settings: &multi_launcher::settings::Settings, layout_path: &std::path::Path) -> bool {
        self.limit > 0 && settings.dashboard.enabled && settings.dashboard.show_when_query_empty
            && DashboardConfig::path_for(settings.dashboard.config_path.as_deref().unwrap_or("dashboard.json")).as_path() == layout_path
            && web_home_row(self.provider, self.seed, self.limit, self.index, self.action,
                settings.enabled_plugins.as_ref(), settings.enabled_capabilities.as_ref())
    }
}

pub(super) fn durable_web_claim(
    source: &super::Source, layout_path: &std::path::Path, settings_path: &std::path::Path,
    projection: WebProjection<'_>, command: &multi_launcher::commands::ExternalCommand,
    matches_slots: impl Fn(&[Slot]) -> bool, current: impl FnOnce(&super::Snapshot) -> bool,
    claim: impl FnOnce() -> bool,
) -> bool {
    if !matches!(external_launch::provider_association_by_name(projection.provider.plugin().name(), projection.action),
        Some((external_launch::AssociationKind::Web(provider), ref expected)) if provider == projection.provider && expected == command)
    { return false; }
    multi_launcher::settings::Settings::with_current(settings_path, |settings, read| {
        if !projection.policy_current(settings, layout_path) { return Ok(false); }
        let Ok(layout) = DashboardLayout::reload(layout_path, &WidgetRegistry::with_defaults()) else { return Ok(false); };
        if !matches_slots(&super::project(&layout)) { return Ok(false); }
        let Ok(latest) = read() else { return Ok(false); };
        if !projection.policy_current(&latest, layout_path) { return Ok(false); }
        // Publication and preference changes share this lock with the effect claim.
        Ok(source.claim(|snapshot| {
            let policy = source.policy();
            policy.shows_dashboard() && policy.path.as_ref().as_path() == layout_path
                && current(snapshot) && matches_slots(&snapshot.slots) && claim()
        }))
    }).unwrap_or(false)
}

fn web_home_slots_match(origin: &Origin, provider: search_providers::WebProvider, slots: &[Slot]) -> bool {
    origin.mode == PluginHomeMode::Search && origin.provider == provider.plugin().name()
        && origin.seed.as_deref().is_some_and(|seed|
            web_home_row(provider, seed, origin.limit, origin.index, &origin.action, None, None))
        && slots.iter().any(|slot| {
            let Widget::PluginHome { config, valid: true } = &slot.widget else { return false; };
            slot.identity == origin.slot && config.mode == origin.mode
                && config.plugin == origin.configured_plugin && config.query_seed == origin.seed
                && config.limit == origin.limit
        })
}

impl WebHomeOrigin {
    fn new(root: &RootWindow, origin: Origin, provider: search_providers::WebProvider) -> Self {
        Self { origin, provider, source: root.dashboard_source.clone(), settings_path: root.settings_path.clone() }
    }

    pub(in crate::gpui_frontend) fn revision(&self) -> u64 { self.origin.revision }
    pub(in crate::gpui_frontend) fn action(&self) -> &Action { &self.origin.action }

    fn matches_slots(&self, slots: &[Slot]) -> bool {
        web_home_slots_match(&self.origin, self.provider, slots)
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.origin.claimed.load(Ordering::Acquire)
            && self.source.claim(|snapshot| snapshot.generation == self.origin.generation && self.matches_slots(&snapshot.slots))
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.source) && self.layout_current()
            && self.origin.current(root, window, cx)
    }

    // A successful shell handoff can deactivate the launcher. This witness
    // only permits presentation of the result after the effect has entered.
    pub(in crate::gpui_frontend) fn handoff_current(&self, root: &RootWindow, _window: &Window) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.source) && self.layout_current() && self.origin.row_current(root)
    }

    fn durable_claim_at(
        &self, layout_path: &std::path::Path, settings_path: &std::path::Path,
        command: &multi_launcher::commands::ExternalCommand, claim: impl FnOnce() -> bool,
    ) -> bool {
        let Some(seed) = self.origin.seed.as_deref() else { return false; };
        let projection = WebProjection { provider: self.provider, seed, limit: self.origin.limit.max(1),
            index: self.origin.index, action: &self.origin.action };
        durable_web_claim(&self.source, layout_path, settings_path, projection, command,
            |slots| self.matches_slots(slots),
            |snapshot| self.origin.claimed.load(Ordering::Acquire) && snapshot.generation == self.origin.generation,
            claim)
    }

    pub(in crate::gpui_frontend) fn durable_claim(
        &self, command: &multi_launcher::commands::ExternalCommand, guard: &external_launch::OmniGuard,
    ) -> bool {
        self.durable_claim_at(&self.source.path(), std::path::Path::new(&self.settings_path), command,
            || guard.effect_current())
    }

    pub(in crate::gpui_frontend) fn provider(&self) -> search_providers::WebProvider { self.provider }
    pub(in crate::gpui_frontend) fn query(&self) -> Option<&str> { self.origin.seed.as_deref() }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct WebQueryOrigin {
    result: super::PinnedResultOrigin,
    source: Arc<super::Source>,
    settings_path: String,
    provider: search_providers::WebProvider,
}

impl WebQueryOrigin {
    pub(super) fn new(root: &RootWindow, result: super::PinnedResultOrigin) -> Option<Self> {
        let provider = result.web_query_projection()?.provider;
        Some(Self { result, source: root.dashboard_source.clone(), settings_path: root.settings_path.clone(), provider })
    }

    pub(in crate::gpui_frontend) fn revision(&self) -> u64 { self.result.revision() }
    pub(in crate::gpui_frontend) fn action(&self) -> &Action { self.result.action() }
    pub(in crate::gpui_frontend) fn provider(&self) -> search_providers::WebProvider { self.provider }
    pub(in crate::gpui_frontend) fn query(&self) -> Option<&str> { Some(self.result.web_query_projection()?.seed) }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.result.web_query_projection().is_some() && self.result.layout_current()
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.source) && self.layout_current() && self.result.current(root, window, cx)
    }

    pub(in crate::gpui_frontend) fn handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        self.result.web_query_projection().is_some() && self.result.handoff_current(root, window)
    }

    pub(in crate::gpui_frontend) fn durable_claim(
        &self, command: &multi_launcher::commands::ExternalCommand, guard: &external_launch::OmniGuard,
    ) -> bool {
        let Some(projection) = self.result.web_query_projection() else { return false; };
        durable_web_claim(&self.source, &self.source.path(), std::path::Path::new(&self.settings_path), projection, command,
            |slots| self.result.web_query_matches_slots(slots),
            |snapshot| self.result.web_query_snapshot_current(snapshot),
            || guard.effect_current())
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct CalendarHomeOrigin {
    origin: Origin,
    source: Arc<super::Source>,
    membership: Arc<std::sync::atomic::AtomicU64>,
    membership_revision: u64,
    settings: Arc<std::sync::atomic::AtomicU64>,
    settings_revision: u64,
}

impl CalendarHomeOrigin {
    fn new(root: &RootWindow, origin: Origin) -> Self {
        Self {
            origin,
            source: root.dashboard_source.clone(),
            membership: root.calendar_membership_epoch.clone(),
            membership_revision: root.calendar_membership_epoch.load(Ordering::Acquire),
            settings: root.favorite_effect_settings_epoch.clone(),
            settings_revision: root.favorite_effect_settings_epoch.load(Ordering::Acquire),
        }
    }

    fn policy_current(&self) -> bool {
        self.membership.load(Ordering::Acquire) == self.membership_revision
            && self.settings.load(Ordering::Acquire) == self.settings_revision
    }

    pub(in crate::gpui_frontend) fn action(&self) -> &Action { &self.origin.action }

    // Safe on the Calendar worker. The layout and both policy epochs must
    // still describe the opener admitted on the Dashboard.
    pub(in crate::gpui_frontend) fn source_current(&self, snapshot: &Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>) -> bool {
        snapshot.actionable && self.origin.claimed.load(Ordering::Acquire) && self.policy_current()
            && self.origin.mode == PluginHomeMode::Search && self.origin.index == 0
            && self.origin.seed.as_deref().is_some_and(|seed|
                calendar_home_row(&self.origin.provider, seed, &self.origin.action, None, None))
            && self.source.claim(|layout| layout.generation == self.origin.generation
                && layout.slots.iter().any(|slot| {
                    let Widget::PluginHome { config, valid: true } = &slot.widget else { return false; };
                    slot.identity == self.origin.slot && config.mode == PluginHomeMode::Search
                        && config.query_seed == self.origin.seed
                        && config.plugin.as_deref().is_none_or(|name| name == "calendar")
                }))
    }

    pub(in crate::gpui_frontend) fn current_without_host(&self, root: &RootWindow, cx: &App) -> bool {
        self.policy_current() && Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.dashboard_body_owned(cx) && root.dashboard_epoch == self.origin.epoch
            && root.calendar_membership_enabled()
            && self.origin.row_current(root)
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.current_without_host(root, cx) && self.origin.current(root, window, cx)
    }
}

impl RootWindow {
    pub(super) fn dashboard_plugin_home_tile(&self, slot: &Slot, config: &PluginHomeConfig, valid: bool,
        generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        if !valid { return tile.child(Label::new("Invalid Plugin Home settings.")).into_any_element(); }
        let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        let (name, rows) = match config.mode {
            PluginHomeMode::Commands => match provider(config, &self.search_catalog.command_help_providers, enabled.as_deref()) {
                Ok(selected) if selected.name == "settings" => match settings_commands(config, &self.search_catalog.providers,
                    &self.search_catalog.command_help_providers, enabled.as_deref()) {
                    Ok(rows) => (selected.name.clone(), rows),
                    Err(error) => return tile.child(Label::new(error)).into_any_element(),
                },
                Ok(selected) => (selected.name.clone(), commands(selected, config.limit).to_vec()),
                Err(error) => return tile.child(Label::new(error)).into_any_element(),
            },
            PluginHomeMode::Search => {
                let seed = config.query_seed.as_deref().unwrap_or_default();
                if seed.trim().is_empty() {
                    return tile.child(Label::new("Set a query to preview search results.")).into_any_element();
                }
                let plugin = match installed_plugin(config, &self.search_catalog.providers, &self.search_catalog.command_help_providers, enabled.as_deref()) {
                    Ok(plugin) => plugin, Err(error) => return tile.child(Label::new(error)).into_any_element(),
                };
                if !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), plugin.name()) {
                    return tile.child(Label::new("Plugin search is disabled.")).into_any_element();
                }
                if plugin.name() == "date_arithmetic" {
                    (plugin.name().to_owned(), Vec::new())
                } else {
                    match dashboard_search_rows(self, plugin, seed, config.limit) {
                        Ok(rows) => (plugin.name().to_owned(), rows),
                        Err(error) => return tile.child(Label::new(error)).into_any_element(),
                    }
                }
            }
        };
        let home_page = (config.mode == PluginHomeMode::Search).then(||
            super::pinned_query_results::HomePage::new(self, &slot.identity, config, &name, generation, epoch, revision)
        ).flatten();
        // Relative date results belong to this publication. Never fall back
        // to a separate evaluation if the publication failed.
        let rows = if name == "date_arithmetic" && config.mode == PluginHomeMode::Search {
            let Some(rows) = home_page.as_ref().and_then(|page| page.date_rows()) else {
                return tile.child(Label::new("Date results are unavailable.")).into_any_element();
            };
            rows
        } else { rows };
        if rows.is_empty() { return tile.child(Label::new("No actions available for this plugin.")).into_any_element(); }
        for (index, action) in rows.iter().enumerate() {
            let checked = home_page.as_ref().and_then(|page| page.origin(index, action))
                .filter(|origin| origin.folder_command().is_some() || origin.bookmark_command().is_some()
                    || origin.note_source().is_some() || origin.static_copy_text().is_some()
                    || origin.todo_source().is_some() || origin.todo_navigation().is_some());
            let supported = ((config.mode != PluginHomeMode::Search && name != "settings")
                || (!self.plugin_membership_uncertain && !self.pending_search_save.pending_for(&name)))
                && (checked.is_some() || tile_action(config.mode, &name, config.query_seed.as_deref(), action,
                    enabled.as_deref(), self.enabled_capabilities.as_ref()).is_some());
            let origin = Origin { slot: slot.identity.clone(), generation, epoch, revision,
                provider: name.clone(), index, action: action.clone(), mode: config.mode,
                seed: config.query_seed.clone(), claimed: Arc::new(AtomicBool::new(false)),
                configured_plugin: config.plugin.clone(), limit: config.limit };
            let painted_query = self.query.read(cx).value();
            let inbox_receipt = self.notification_inbox_retirements.open_receipt();
            tile = tile.child(Button::new(SharedString::from(format!("plugin-home-command-{index}")))
                .small().label(action.label.clone()).tab_stop(true).disabled(!supported)
                .on_click(cx.listener(move |root, _, window, cx| {
                    let published_date_copy = origin.provider == "date_arithmetic"
                        && checked.as_ref().is_some_and(|source| source.static_copy_text().is_some());
                    if window.has_active_dialog(cx) || window.has_active_prompt()
                        || root.root_menu_or_dialog_open(&window.context_stack())
                        || (!published_date_copy && !origin.current(root, window, cx)) { return; }
                    if let Some(checked) = checked.as_ref() {
                        if !checked.current(root, window, cx) || !origin.claim() { return; }
                        if let Some(text) = checked.static_copy_text().map(str::to_owned) {
                            let source = checked.clone();
                            let query = origin.seed.clone().unwrap_or_default();
                            root.start_dashboard_query_copy(checked.action().clone(), text, query, checked.clone(),
                                Arc::new(move || source.layout_current()), window, cx);
                        } else if let Some(command) = checked.folder_command().cloned() {
                            root.start_dashboard_pinned_folder(command, checked.clone(), window, cx);
                        } else if let Some(command) = checked.bookmark_command().cloned() {
                            root.start_dashboard_pinned_bookmark(command, checked.clone(), window, cx);
                        } else if let Some(entry) = checked.todo_source().cloned() {
                            root.open_pinned_todo(checked.clone(), entry, window, cx);
                        } else if let Some(command) = checked.todo_navigation() {
                            let Some(permit) = root.restart_admission.admit() else { return; };
                            let opened = match command {
                                multi_launcher::commands::TodoCommand::Dialog => root.open_todo_list_view_checked(window, cx),
                                multi_launcher::commands::TodoCommand::View => root.open_todo_view_checked(window, cx),
                                _ => false,
                            };
                            if opened && let Some(query) = checked.home_todo_query() {
                                let _ = root.apply_query_set_outcome(CommandOutcome::query(query), permit, window, cx);
                            }
                        } else if let Some((version, note)) = checked.note_source() {
                            root.open_checked_note(note.as_ref().clone(), version,
                                super::super::note_editor::OpenOrigin::PinnedDashboard { source: checked.clone() }, window, cx);
                        }
                        return;
                    }
                    let enabled = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                    let Some(route) = tile_action(origin.mode, &origin.provider, origin.seed.as_deref(),
                        &origin.action, enabled.as_deref(), root.enabled_capabilities.as_ref()) else { return; };
                    let Some(permit) = root.restart_admission.admit() else { return; };
                    if !origin.claim() { return; }
                    if matches!(&route, TileAction::Inbox)
                        && root.notification_inbox_retirements.open_receipt() != inbox_receipt
                    { return; }
                    if let Some(label) = route.dialog_label(&origin.action) {
                        if !root.publish_dashboard_dialog_label(painted_query.as_str(), label, origin.revision, window, cx)
                            || !origin.row_current(root)
                        { return; }
                    }
                    // Retire pending Search completions only after validating the painted command.
                    let epoch = root.claim_search_command_epoch();
                    match route {
                        TileAction::Settings => {
                            root.open_settings_from_result(epoch, window, cx);
                        }
                        TileAction::DashboardSettings => {
                            root.open_dashboard_editor(window, cx);
                        }
                        TileAction::SettingsSearch(term) => {
                            let was_open = root.settings_editor.open;
                            if root.open_settings_editor(window, cx, SettingsOpenOrigin::Search, None) {
                                root.settings_panel_scroll.set_offset(point(px(0.0), px(0.0)));
                                if let Some(navigation) = root.settings_navigation.clone() {
                                    navigation.update(cx, |navigation, cx| navigation.set_query(term.clone(), window, cx));
                                }
                                if !was_open {
                                    root.schedule_remembered_settings_popout(Some(epoch), Some(term), window, cx);
                                }
                            } else {
                                root.request_settings_popup_entry(settings_host::PopupEntry::Search(term), Some(epoch), window, cx);
                            }
                        }
                        TileAction::Json(intent) => root.open_json_utility(intent, window.focused(cx), window, cx),
                        TileAction::Xml => root.open_xml_toolkit(window, cx),
                        TileAction::Regex => root.open_regex_tester(window, cx),
                        TileAction::Markdown => root.open_markdown_studio(window, cx),
                        TileAction::Diagram => root.open_diagram_studio(window, cx),
                        TileAction::Inbox => {
                            if let Err(error) = root.open_notification_inbox(inbox_receipt, window, cx) {
                                root.launcher_search_error = Some(error);
                                cx.notify();
                            }
                        }
                        TileAction::HashOrHelp(installed) => {
                            if let Err(error) = root.dispatch_search_utility(*installed, permit, window, cx) {
                                root.launcher_search_error = Some(error);
                            }
                            cx.notify();
                        }
                        TileAction::BatchRename => root.open_batch_rename_view(window, cx),
                        TileAction::SearchReplace => root.open_search_replace_view(window, cx),
                        TileAction::DuplicateFinder => root.open_duplicate_finder(window, cx),
                        TileAction::FolderSize => root.open_folder_size(window, cx),
                        #[cfg(windows)]
                        TileAction::FileOperations => root.open_file_operations_center_view(None, window, cx),
                        #[cfg(windows)]
                        TileAction::FileLock => root.open_file_lock(window, cx),
                        #[cfg(windows)]
                        TileAction::ZipExtractor => root.open_zip_extractor(window, cx),
                        TileAction::Table(profile) => {
                            if let Err(error) = root.open_table_utility(profile, window, cx) {
                                root.launcher_search_error = Some(error);
                                cx.notify();
                            }
                        }
                        TileAction::Theme => {
                            let was_open = root.settings_editor.open;
                            if root.open_settings_editor(window, cx, SettingsOpenOrigin::Search, None) {
                                if !was_open {
                                    root.standalone_theme = root.settings_theme.as_ref().map(|view| view.entity_id());
                                }
                                root.open_settings_theme_section(window, cx);
                                if !was_open {
                                    root.schedule_remembered_settings_popout(Some(epoch), None, window, cx);
                                }
                            } else {
                                root.request_settings_popup_entry(settings_host::PopupEntry::Theme, Some(epoch), window, cx);
                            }
                        }
                        TileAction::Activity => root.open_activity(window.focused(cx), window, cx),
                        TileAction::ConvertPanel => root.open_convert_panel(window, cx),
                        TileAction::CalculationPad => root.open_calculation_pad(window, cx),
                        TileAction::DateStudio => root.open_date_studio(window, cx),
                        TileAction::Qr => root.open_qr_generator(None, window, cx),
                        TileAction::Password => root.open_password_generator(window, cx),
                        TileAction::Calendar => root.open_plugin_home_calendar(CalendarHomeOrigin::new(root, origin.clone()), window, cx),
                        TileAction::Diff(payload) => root.open_diff_view(payload, window, cx),
                        TileAction::ImageCompare => root.open_image_compare(window, cx),
                        TileAction::DataHealth => root.open_data_health(window, cx),
                        TileAction::Timer(alarm) => root.open_timer(alarm, window, cx),
                        TileAction::MultiManager => root.open_multi_manager(window, cx),
                        TileAction::MultiManagerSettings => root.open_multi_manager_paths(window, cx),
                        TileAction::HotFolder => root.open_hotfolder_view(window, cx),
                        TileAction::Web(provider, command) => root.start_dashboard_web(
                            command, WebHomeOrigin::new(root, origin.clone(), provider), window, cx),
                        TileAction::Query(outcome) => {
                            if let Err(error) = root.apply_query_set_outcome(outcome, permit, window, cx) {
                                root.launcher_search_error = Some(error);
                                cx.notify();
                            }
                        }
                    }
                })));
            if !supported {
                tile = tile.child(Label::new("This command is unavailable in Plugin Home.")
                    .id(SharedString::from(format!("plugin-home-unavailable-{index}"))));
            }
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn web_home_requires_exact_provider_seed_row_and_enabled_search() {
        for (name, seed) in [
            ("web_search", "g 東京 café"), ("reddit", "red 東京 café"),
            ("runescape_search", "osrs 東京 café"), ("weather", "weather 東京 café"),
            ("wikipedia", "wiki 東京 café"), ("youtube", "yt 東京 café"),
        ] {
            let provider = search_providers::WebProvider::from_name(name).unwrap();
            let action = provider.plugin().search(seed).remove(0);
            assert!(web_home_row(provider, seed, 5, 0, &action, None, None));
            assert!(!web_home_row(provider, seed, 5, 1, &action, None, None));
            assert!(!web_home_row(provider, "other", 5, 0, &action, None, None));
            assert!(!web_home_row(provider, seed, 5, 0, &action, Some(&HashSet::new()), None));
            let disabled = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(!web_home_row(provider, seed, 5, 0, &action, None, Some(&disabled)));
            assert!(matches!(tile_action(PluginHomeMode::Search, name, Some(seed), &action, None, None),
                Some(TileAction::Web(actual, ref command)) if actual == provider && command.target == action.action));
            assert!(tile_action(PluginHomeMode::Commands, name, Some(seed), &action, None, None).is_none());
            let mut forged = action.clone();
            forged.action.push_str("&changed=1");
            assert!(tile_action(PluginHomeMode::Search, name, Some(seed), &forged, None, None).is_none());
            forged = action.clone();
            forged.args = Some("unexpected".into());
            assert!(tile_action(PluginHomeMode::Search, name, Some(seed), &forged, None, None).is_none());
            let other = if name == "reddit" { "youtube" } else { "reddit" };
            assert!(tile_action(PluginHomeMode::Search, other, Some(seed), &action, None, None).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn web_home_rejects_changed_slot_configuration_and_position() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, serde_json::to_vec(&serde_json::json!({"slots": [
            {"id":"one","widget":"plugin_home","row":0,"col":0,
             "settings":{"plugin":"web_search","mode":"search","query_seed":"g 東京 café","limit":2}},
            {"id":"two","widget":"plugin_home","row":0,"col":1,
             "settings":{"plugin":"web_search","mode":"search","query_seed":"g 東京 café","limit":2}}
        ]})).unwrap()).unwrap();
        let layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let slots = super::super::project(&layout);
        let provider = search_providers::WebProvider::from_name("web_search").unwrap();
        let seed = "g 東京 café";
        let origin = Origin {
            slot: slots[0].identity.clone(), generation: 1, epoch: 2, revision: 3,
            provider: "web_search".into(), index: 0, action: provider.plugin().search(seed).remove(0),
            mode: PluginHomeMode::Search, seed: Some(seed.into()), claimed: Arc::new(AtomicBool::new(true)),
            configured_plugin: Some("web_search".into()), limit: 2,
        };
        assert!(web_home_slots_match(&origin, provider, &slots));
        assert!(!web_home_slots_match(&origin, provider, &slots[1..]));
        for change in 0..4 {
            let mut changed = slots.clone();
            let Widget::PluginHome { config, .. } = &mut changed[0].widget else { panic!("missing Home"); };
            match change {
                0 => config.query_seed = Some("g different".into()),
                1 => config.plugin = Some("reddit".into()),
                2 => config.limit = 1,
                _ => config.mode = PluginHomeMode::Commands,
            }
            assert!(!web_home_slots_match(&origin, provider, &changed));
        }
        let mut stale = origin.clone();
        stale.index = 1;
        assert!(!web_home_slots_match(&stale, provider, &slots));
    }

    #[::core::prelude::v1::test]
    fn web_home_durable_claim_checks_settings_layout_and_locks_publication() {
        use multi_launcher::settings::{DashboardSettings, Settings};
        use std::cell::Cell;
        let dir = tempfile::tempdir().unwrap();
        let layout_path = dir.path().join("dashboard.json");
        let settings_path = dir.path().join("settings.json");
        let seed = "g 東京 café";
        let layout = serde_json::json!({"slots": [
            {"id":"one","widget":"plugin_home","row":0,"col":0,
             "settings":{"plugin":"web_search","mode":"search","query_seed":seed,"limit":2}}
        ]});
        let write_layout = |value: &serde_json::Value| std::fs::write(&layout_path, serde_json::to_vec(value).unwrap()).unwrap();
        let write_settings = |value: &Settings| std::fs::write(&settings_path, serde_json::to_vec(value).unwrap()).unwrap();
        write_layout(&layout);
        let mut settings = Settings::default();
        settings.dashboard = DashboardSettings {
            enabled: true, show_when_query_empty: true, default_location: None,
            config_path: Some(layout_path.to_string_lossy().into_owned()),
        };
        write_settings(&settings);
        let source = Arc::new(super::super::Source::start(
            settings.dashboard.clone(), true, dir.path().join("clipboard.json"), Arc::new(Default::default()),
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = source.snapshot() { break snapshot; }
            assert!(std::time::Instant::now() < deadline, "Dashboard publication timed out");
            std::thread::yield_now();
        };
        let provider = search_providers::WebProvider::from_name("web_search").unwrap();
        let action = provider.plugin().search(seed).remove(0);
        let (_, command) = external_launch::provider_association_by_name("web_search", &action).unwrap();
        let origin = WebHomeOrigin {
            origin: Origin {
                slot: snapshot.slots[0].identity.clone(), generation: snapshot.generation, epoch: 0, revision: 0,
                provider: "web_search".into(), index: 0, action, mode: PluginHomeMode::Search,
                seed: Some(seed.into()), claimed: Arc::new(AtomicBool::new(true)),
                configured_plugin: Some("web_search".into()), limit: 2,
            },
            provider, source: source.clone(), settings_path: settings_path.to_string_lossy().into_owned(),
        };
        let calls = Cell::new(0);
        let attempt = |origin: &WebHomeOrigin| origin.durable_claim_at(&layout_path, &settings_path, &command, || {
            assert!(source.state.try_lock().is_err(), "publication must remain locked through admission");
            calls.set(calls.get() + 1);
            true
        });
        assert!(attempt(&origin));
        assert_eq!(calls.get(), 1);
        for change in 0..5 {
            let mut changed = settings.clone();
            match change {
                0 => changed.dashboard.enabled = false,
                1 => changed.dashboard.show_when_query_empty = false,
                2 => changed.dashboard.config_path = Some(dir.path().join("other.json").to_string_lossy().into_owned()),
                3 => changed.enabled_plugins = Some(HashSet::new()),
                _ => changed.enabled_capabilities = Some(HashMap::from([("web_search".into(), Vec::new())])),
            }
            write_settings(&changed);
            assert!(!attempt(&origin));
            assert_eq!(calls.get(), 1);
        }
        write_settings(&settings);
        let mut stale = origin.clone();
        stale.origin.generation = stale.origin.generation.wrapping_add(1);
        assert!(!attempt(&stale));
        let mut changed = layout.clone();
        changed["slots"][0]["settings"]["query_seed"] = "g other".into();
        write_layout(&changed);
        assert!(!attempt(&origin));
        assert_eq!(calls.get(), 1);
        source.shutdown();
    }

    #[::core::prelude::v1::test]
    fn settings_entries_publish_the_label_and_keep_the_navigation_term_separate() {
        let rows = multi_launcher::plugins::settings::SettingsPlugin.commands();
        for (row, expected) in rows.iter().zip(["settings", "Dashboard Settings", "Theme settings"]) {
            let route = tile_action(PluginHomeMode::Commands, "settings", None, row, None, None).unwrap();
            assert_eq!(route.dialog_label(row), Some(expected));
        }
        let seed = "settings shell";
        let row = multi_launcher::plugins::settings::SettingsPlugin.search(seed).remove(0);
        let route = search_dialog("settings", seed, &row, None, None).unwrap();
        assert_eq!(route.dialog_label(&row), Some("Search Settings"));
        assert!(matches!(route, TileAction::SettingsSearch(term) if term == "shell"));
        for (name, seed) in [("json_utility", "json format"), ("xml_toolkit", "xml"),
            ("markdown_studio", "markdown studio")] {
            let row = dialog_provider(name).unwrap().search(seed).remove(0);
            assert!(search_dialog(name, seed, &row, None, None).unwrap().dialog_label(&row).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn settings_home_commands_use_installed_rows_beyond_filtered_help() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let stock = multi_launcher::plugins::settings::SettingsPlugin.commands();
        let mut help = entry("settings", &[]);
        help.commands.push(stock[0].clone());
        let help = [help];
        let mut config = PluginHomeConfig { plugin: Some("settings".into()), limit: 3, ..Default::default() };
        assert_eq!(settings_commands(&config, &providers, &help, None).unwrap(), stock);
        config.limit = 2;
        assert_eq!(settings_commands(&config, &providers, &help, None).unwrap(), stock[..2]);
        assert!(settings_commands(&config, &providers, &help, Some(&HashSet::new())).is_err());
    }

    #[::core::prelude::v1::test]
    fn home_search_dialogs_bind_installed_filtered_rows_and_typed_payloads() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (name, seed) in [
            ("settings", "settings"), ("settings", "dashboard"), ("settings", "theme"),
            ("settings", "settings theme colors"), ("json_utility", "json minify"),
            ("xml_toolkit", "xml"), ("regex_tester", "regex"),
            ("markdown_studio", "markdown studio"), ("diagram_studio", "diagram studio"),
            ("table_utility", "table"), ("csv", "csv"),
            ("notification_inbox", "inbox"), ("hash_generator", "hash"), ("help", "help"),
            ("batch_rename", "rename"), ("search_replace", "replace"),
            ("duplicate_finder", "dff"), ("folder_size", "foldersize"),
            #[cfg(windows)]
            ("file_operations", "fileops"),
            #[cfg(windows)]
            ("file_lock", "filelock"),
            #[cfg(windows)]
            ("zip_extractor", "zip"),
        ] {
            let plugin = providers.plugins().find(|plugin| plugin.name() == name).unwrap();
            let mut row = search_rows(&providers, plugin, seed, 1).unwrap().remove(0);
            let route = |query: &str, action: &Action| tile_action(PluginHomeMode::Search, name, Some(query), action, None, None);
            let selected = route(seed, &row);
            assert!(selected.is_some(), "{seed}");
            let publishes_label = matches!(name, "settings" | "table_utility" | "csv" | "notification_inbox"
                | "help" | "search_replace" | "duplicate_finder" | "folder_size" | "file_operations" | "file_lock");
            assert_eq!(selected.as_ref().unwrap().dialog_label(&row),
                publishes_label.then_some(row.label.as_str()), "{seed}");
            if seed == "settings theme colors" {
                assert!(matches!(selected, Some(TileAction::SettingsSearch(term)) if term == "theme colors"));
            } else if seed == "json minify" {
                assert!(matches!(selected, Some(TileAction::Json(multi_launcher::commands::JsonUtilityIntent::Minify))));
            } else if seed == "inbox" {
                assert_eq!(selected.unwrap().dialog_label(&row), Some("Open Notification Inbox"));
            } else if matches!(seed, "hash" | "help") {
                let Some(TileAction::HashOrHelp(installed)) = selected else { panic!("wrong utility route"); };
                assert!(matches!(installed.invocation.source, ActivationSource::Dashboard));
                assert!(matches!((seed, installed.route), ("hash", InstalledSearchRoute::HashOpen)
                    | ("help", InstalledSearchRoute::Help)));
            }
            let filtered = format!("{seed} !id:{}", row.action);
            assert!(search_rows(&providers, plugin, &filtered, 1).unwrap().is_empty());
            assert!(route(&filtered, &row).is_none());
            assert!(route("different", &row).is_none());
            assert!(search_dialog("activity", seed, &row, None, None).is_none());
            assert!(search_dialog(name, seed, &row, Some(&HashSet::new()), None).is_none());
            let disabled = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(search_dialog(name, seed, &row, None, Some(&disabled)).is_none());
            row.args = Some("forged".into());
            assert!(route(seed, &row).is_none());
            row.action = "query:settings".into();
            assert!(route(seed, &row).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn settings_commands_bind_exact_stock_metadata_and_live_permissions() {
        let rows = multi_launcher::plugins::settings::SettingsPlugin.commands();
        let route = |name: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>|
            tile_action(PluginHomeMode::Commands, name, None, row, enabled, caps);
        assert!(matches!(route("settings", &rows[0], None, None), Some(TileAction::Settings)));
        assert!(matches!(route("settings", &rows[1], None, None), Some(TileAction::DashboardSettings)));
        assert!(matches!(route("settings", &rows[2], None, None), Some(TileAction::Theme)));
        let disabled = HashMap::from([("settings".to_owned(), Vec::new())]);
        for mut row in rows {
            assert!(route("other", &row, None, None).is_none());
            assert!(route("settings", &row, Some(&HashSet::new()), None).is_none());
            assert!(route("settings", &row, None, Some(&disabled)).is_none());
            assert!(tile_action(PluginHomeMode::Search, "settings", Some("settings"), &row, None, None).is_none());
            row.args = Some(String::new());
            assert!(route("settings", &row, None, None).is_none());
            row.args = None;
            row.desc.push('!');
            assert!(route("settings", &row, None, None).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn todo_home_search_keeps_filters_and_limit_on_checked_rows() {
        let rows = project_search("todo", "todo edit Review kind:todo", 1, |query| {
            assert_eq!(query, "todo edit Review");
            Ok(["todo:edit:review", "other:review", "todo:edit:second"].into_iter().map(|id| Action {
                label: id.into(), desc: if id.starts_with("todo:") { "Todo" } else { "Other" }.into(),
                action: id.into(), args: None,
            }).collect())
        }).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "todo:edit:review");
    }

    #[::core::prelude::v1::test]
    fn utility_home_openers_require_exact_static_rows_and_live_permissions() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (name, seed) in [("calculator", "calc pad"), ("date_arithmetic", "date studio"),
            ("qr", "qr"), ("random", "password")] {
            let plugin = providers.plugins().find(|plugin| plugin.name() == name).unwrap();
            let rows = search_rows(&providers, plugin, seed, 1).unwrap();
            let row = rows.first().unwrap();
            let route = |mode, provider, query, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>|
                tile_action(mode, provider, Some(query), action, enabled, caps);
            let selected = route(PluginHomeMode::Search, name, seed, row, None, None);
            assert!(matches!((name, selected), ("calculator", Some(TileAction::CalculationPad))
                | ("date_arithmetic", Some(TileAction::DateStudio)) | ("qr", Some(TileAction::Qr))
                | ("random", Some(TileAction::Password))), "{name}");
            assert_eq!(utility_dialog(name, seed, row, None, None).unwrap().dialog_label(row),
                (name == "random").then_some(row.label.as_str()));
            assert!(route(PluginHomeMode::Commands, name, seed, row, None, None).is_none());
            assert!(route(PluginHomeMode::Search, "other", seed, row, None, None).is_none());
            assert!(route(PluginHomeMode::Search, name, "other", row, None, None).is_none());
            assert!(route(PluginHomeMode::Search, name, seed, row, Some(&HashSet::new()), None).is_none());
            let caps = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(route(PluginHomeMode::Search, name, seed, row, None, Some(&caps)).is_none());
            let filtered = format!("{seed} !id:{}", row.action);
            assert!(route(PluginHomeMode::Search, name, &filtered, row, None, None).is_none());
            let mut forged = row.clone();
            forged.label.push('!');
            assert!(route(PluginHomeMode::Search, name, seed, &forged, None, None).is_none());
            forged = row.clone();
            forged.args = Some("input".into());
            assert!(route(PluginHomeMode::Search, name, seed, &forged, None, None).is_none());
        }
        for (name, query) in [("calculator", "= 1 + 2"), ("qr", "qr supplied text"),
            ("qr", "qr !id:qr:open"), ("random", "rand dice")] {
            let plugin = providers.plugins().find(|plugin| plugin.name() == name).unwrap();
            assert!(search_rows(&providers, plugin, query, 1).unwrap().is_empty(), "{query}");
        }
        let date = providers.plugins().find(|plugin| plugin.name() == "date_arithmetic").unwrap();
        assert!(search_rows(&providers, date, "date now + 1 day", 1).is_err());
        let studio = search_rows(&providers, date, "date studio", 1).unwrap().remove(0);
        assert!(utility_dialog("date_arithmetic", "date now + 1 day", &studio, None, None).is_none());
        let password_copy = multi_launcher::plugins::random::password_copy_action(12).unwrap();
        assert!(utility_dialog("random", "password", &password_copy, None, None).is_none());
    }

    #[::core::prelude::v1::test]
    fn calendar_home_accepts_only_exact_installed_view_openers() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let plugin = providers.plugins().find(|plugin| plugin.name() == "calendar").unwrap();
        let enabled = HashSet::from(["calendar".to_owned()]);
        let disabled = HashMap::from([("calendar".to_owned(), Vec::new())]);
        for (seed, view) in [("cal", "default"), ("CaL day", "day"), ("cal week", "week"), ("cal month", "month")] {
            assert_eq!(calendar_open_view(seed), Some(view));
            let rows = search_rows(&providers, plugin, seed, 1).unwrap();
            let row = &rows[0];
            assert!(matches!(tile_action(PluginHomeMode::Search, "calendar", Some(seed), row, Some(&enabled), None), Some(TileAction::Calendar)));
            assert!(!calendar_home_row("todo", seed, row, None, None));
            assert!(!calendar_home_row("calendar", seed, row, Some(&HashSet::new()), None));
            assert!(!calendar_home_row("calendar", seed, row, Some(&enabled), Some(&disabled)));
            assert!(!calendar_home_row("calendar", &format!("{seed} !id:{}", row.action), row, None, None));
            let mut forged = row.clone();
            forged.label.push('!');
            assert!(!calendar_home_row("calendar", seed, &forged, None, None));
            forged = row.clone();
            forged.args = Some("payload".into());
            assert!(!calendar_home_row("calendar", seed, &forged, None, None));
            assert!(!matches!(tile_action(PluginHomeMode::Commands, "calendar", Some(seed), row, None, None), Some(TileAction::Calendar)));
        }
        for seed in ["cal upcoming", "cal find fixture", "cal add tomorrow meeting", "cal snooze 5m", "cal today", "cal week extra"] {
            assert!(calendar_open_view(seed).is_none());
            assert!(search_rows(&providers, plugin, seed, 1).unwrap().is_empty());
        }
    }

    #[::core::prelude::v1::test]
    fn ordinary_utility_home_opens_only_exact_stock_dialogs() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (name, seed, id) in [
            ("diff", "diff", ""), ("image_compare", "imgdiff", "imgdiff:open"),
            ("data", "data", "data:dialog"), ("data", "data health", "data:health"),
            ("timer", "timer", "timer:dialog:timer"), ("timer", "alarm", "timer:dialog:alarm"),
            ("MultiManager", "mm", "mm:open"), ("MultiManager", "mm settings", "mm:settings"),
            ("hotfolder", "hotfolder", "hotfolder:open"),
        ] {
            let plugin = providers.plugins().find(|plugin| plugin.name() == name).unwrap();
            let rows = search_rows(&providers, plugin, seed, 20).unwrap();
            let row = rows.iter().find(|row| id.is_empty() || row.action == id).unwrap();
            let route = |query: &str, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>|
                tile_action(PluginHomeMode::Search, name, Some(query), action, enabled, caps);
            assert!(route(seed, row, None, None).is_some(), "{name}: {seed}");
            assert!(route("other", row, None, None).is_none(), "{name}");
            assert!(route(seed, row, Some(&HashSet::new()), None).is_none(), "{name}");
            let caps = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(route(seed, row, None, Some(&caps)).is_none(), "{name}");
            assert!(route(&format!("{seed} !id:{}", row.action), row, None, None).is_none(), "{name}");
            let mut forged = row.clone();
            forged.desc.push('!');
            assert!(route(seed, &forged, None, None).is_none(), "{name}");
            forged = row.clone();
            forged.args = Some("payload".into());
            assert!(route(seed, &forged, None, None).is_none(), "{name}");
            for other in rows.iter().filter(|candidate| matches!(candidate.action.as_str(),
                "data:backup" | "data:folder" | "mm:save" | "mm:reload" | "mm:send-all-home" | "mm:recapture-all"))
            {
                assert!(route(seed, other, None, None).is_none(), "{}", other.action);
            }
        }
        for (name, seed) in [("diff", "diff left.txt right.txt"), ("timer", "timer add 5m"),
            ("timer", "alarm 10:00"), ("hotfolder", "hotfolder resume")]
        {
            let plugin = providers.plugins().find(|plugin| plugin.name() == name).unwrap();
            assert!(search_rows(&providers, plugin, seed, 5).unwrap().is_empty(), "{seed}");
        }
        let data = providers.plugins().find(|plugin| plugin.name() == "data").unwrap();
        let rows = search_rows(&providers, data, "data", 20).unwrap();
        for row in rows.iter().filter(|row| matches!(row.action.as_str(), "data:backup" | "data:folder")) {
            assert!(ordinary_utility_dialog("data", "data", row, None, None).is_none());
        }
    }

    fn entry(name: &str, labels: &[&str]) -> CommandHelpProvider {
        CommandHelpProvider { name: name.into(), description: String::new(), capabilities: Vec::new(),
            commands: labels.iter().map(|label| Action { label: (*label).into(), desc: name.into(),
                action: format!("query:{label}"), args: None }).collect() }
    }

    #[::core::prelude::v1::test]
    fn selection_is_exact_and_limits_preserve_provider_command_order() {
        let providers = [entry("z", &["z"]), entry("a", &["second", "first", "third"])];
        let mut config = PluginHomeConfig { plugin: Some("a".into()), limit: 2, ..Default::default() };
        let selected = provider(&config, &providers, None).unwrap();
        assert_eq!(commands(selected, config.limit).iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(commands(selected, 0).len(), 1);
        config.plugin = Some("A".into());
        assert!(provider(&config, &providers, None).is_err());
        config.plugin = Some("a".into());
        assert!(provider(&config, &providers, Some(&HashSet::new())).is_err());
        config.plugin = None;
        assert!(provider(&config, &[], None).is_err());
        assert!(provider(&config, &providers, None).is_ok());
    }

    #[::core::prelude::v1::test]
    fn stock_wire_defaults_and_query_set_are_preserved() {
        let config: PluginHomeConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config.mode, PluginHomeMode::Commands);
        assert_eq!(config.limit, 5);
        let action = Action { label: "Different label".into(), desc: "System".into(),
            action: "query:sys ".into(), args: None };
        let outcome = query_outcome(&action).unwrap();
        assert_eq!(query_set_outcome_text(&outcome), Some("sys "));
        let search: PluginHomeConfig = serde_json::from_str(r#"{"mode":"search","query_seed":" x "}"#).unwrap();
        assert_eq!(search.mode, PluginHomeMode::Search);
        assert_eq!(search.query_seed.as_deref(), Some(" x "));
    }

    #[::core::prelude::v1::test]
    fn query_payload_and_arguments_are_preserved_and_nonquery_is_disabled() {
        let mut action = Action { label: "Unrelated label".into(), desc: "Notes".into(),
            action: "query:note links  ".into(), args: Some(r#"{"query":"  exact  "}"#.into()) };
        assert_eq!(query_outcome(&action).as_ref().and_then(query_set_outcome_text), Some("note links   exact  "));
        action.action = "queryexec:sys".into();
        assert!(query_outcome(&action).is_none());
        action.action = "hotfolder:open".into();
        assert!(query_outcome(&action).is_none());
    }

    #[::core::prelude::v1::test]
    fn duplicate_and_replaced_commands_require_the_exact_painted_position() {
        let mut selected = entry("a", &["same", "same", "other"]);
        let action = selected.commands[1].clone();
        assert!(command_current(&selected, 2, 1, &action));
        assert!(!command_current(&selected, 1, 1, &action));
        selected.commands.swap(1, 2);
        assert!(!command_current(&selected, 2, 1, &action));
    }

    #[::core::prelude::v1::test]
    fn search_seed_filters_before_limit_and_never_calls_unretained_owners() {
        let rows = entry("media", &["first", "second", "third"]).commands;
        let expected = rows.clone();
        let projected = project_search("media", "  media  ", 0, |query| {
            assert_eq!(query, "media");
            Ok(rows)
        }).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0], expected[0]);
        let filtered = project_search("media", "media kind:todo !id:todo:item:1", 1, |query| {
            assert_eq!(query, "media");
            Ok(["todo:item:1", "other:item", "todo:item:2"].into_iter().map(|id| Action {
                label: id.into(), desc: if id.starts_with("todo:") { "Todo" } else { "Other" }.into(),
                action: id.into(), args: None,
            }).collect())
        }).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].action, "todo:item:2");
        assert!(project_search("clipboard", "cb list", 5, |_| panic!("live owner")).is_err());
        assert!(project_search("media", "  ", 5, |_| panic!("empty seed")).unwrap().is_empty());
        assert!(project_search("media", "media", 5, |_| Err("cold".into())).is_err());
        assert!(project_search("media", "media", 5, |_| Ok(Vec::new())).unwrap().is_empty());
    }

    #[::core::prelude::v1::test]
    fn search_action_claim_is_shared_across_cloned_receipts() {
        let origin = Origin { slot: SlotIdentity::Position { widget: "plugin_home".into(), row: 0, col: 0, occurrence: 0 }, generation: 1, epoch: 2, revision: 3,
            provider: "media".into(), index: 0, action: entry("media", &["one"]).commands.remove(0),
            mode: PluginHomeMode::Search, seed: Some("media".into()), claimed: Arc::new(AtomicBool::new(false)),
            configured_plugin: Some("media".into()), limit: 5 };
        let second = origin.clone();
        assert!(origin.claim());
        assert!(!second.claim());
    }

    #[::core::prelude::v1::test]
    fn plugin_home_openers_require_the_exact_installed_search_row_and_live_provider() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let help = [entry("activity", &[]), entry("convert_panel", &[])];
        for (name, seed) in [("activity", "Activity"), ("convert_panel", "conv"), ("convert_panel", "convert")] {
            let config = PluginHomeConfig { mode: PluginHomeMode::Search, plugin: Some(name.into()),
                query_seed: Some(seed.into()), ..Default::default() };
            let plugin = installed_plugin(&config, &providers, &help, None).unwrap();
            let rows = search_rows(&providers, plugin, seed, config.limit).unwrap();
            let action = rows.first().unwrap();
            let route = |mode, provider, query, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>|
                tile_action(mode, provider, Some(query), row, enabled, caps);
            assert!(matches!((name, route(config.mode, name, seed, action, None, None)),
                ("activity", Some(TileAction::Activity)) | ("convert_panel", Some(TileAction::ConvertPanel))));
            assert!(route(PluginHomeMode::Commands, name, seed, action, None, None).is_none());
            assert!(route(config.mode, "media", seed, action, None, None).is_none());
            assert!(route(config.mode, name, "other", action, None, None).is_none());
            assert!(route(config.mode, name, seed, action, Some(&HashSet::new()), None).is_none());
            let disabled = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(route(config.mode, name, seed, action, None, Some(&disabled)).is_none());
            let mut replaced = action.clone();
            replaced.label.push('!');
            assert!(route(config.mode, name, seed, &replaced, None, None).is_none());
            let mut forged = action.clone();
            forged.args = Some("{}".into());
            assert!(route(config.mode, name, seed, &forged, None, None).is_none());
            let origin = Origin {
                slot: SlotIdentity::Position { widget: "plugin_home".into(), row: 0, col: 0, occurrence: 0 },
                generation: 1, epoch: 2, revision: 3, provider: name.into(), index: 0, action: action.clone(),
                mode: config.mode, seed: config.query_seed, claimed: Arc::new(AtomicBool::new(false)),
                configured_plugin: config.plugin, limit: config.limit,
            };
            assert!(origin.matches_search_row(name, &rows));
            assert!(!origin.matches_search_row("media", &rows));
            assert!(!origin.matches_search_row(name, &[replaced, action.clone()]));
            let duplicate = origin.clone();
            assert!(origin.claim());
            assert!(!duplicate.claim());
        }
    }

    #[::core::prelude::v1::test]
    fn installed_first_and_commands_share_selection_and_keys_preview_is_typed() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let help = [entry("media", &["media"]), entry("keys", &["keys"])];
        let config = PluginHomeConfig { mode: PluginHomeMode::Search, ..Default::default() };
        let selected = provider(&config, &help, None).unwrap();
        let installed = installed_plugin(&config, &providers, &help, None).unwrap();
        assert_eq!(selected.name, "keys");
        assert_eq!(installed.name(), selected.name);
        let rows = search_rows(&providers, installed, "keys", 5).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "query:keys ");
        assert_eq!(query_outcome(&rows[0]).as_ref().and_then(query_set_outcome_text), Some("keys "));
        let effects = search_rows(&providers, installed, "keys ctrl+a", 5).unwrap();
        assert_eq!(effects[0].action, "keys:ctrl+a");
        assert!(query_outcome(&effects[0]).is_none());
        let enabled = HashSet::from(["media".to_owned()]);
        let names = chooser_names(&providers, Some(&enabled));
        assert_eq!(names, ["media"]);
        assert!(installed_plugin(&config, &providers, &help, Some(&enabled)).is_err());
        assert!(installed_plugin(&PluginHomeConfig { plugin: Some("keys".into()), ..config },
            &providers, &help, Some(&enabled)).is_err());
    }
}
