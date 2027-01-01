//! Each card owns its request and immutable results. Search keeps its own projection.
use super::*;
use multi_launcher::commands::{CalendarCommand, ExternalCommand};
use multi_launcher::common::persistence::LoadState;
use multi_launcher::dashboard::widgets::{
    ClickBehavior, jump_action_identity, opaque_dashboard_action_identity,
};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::bookmarks::{self, BookmarkEntry};
use multi_launcher::plugins::folders::{self, FolderEntry};
use multi_launcher::plugins::omni_search::OmniSource;
use std::time::Instant;
use super::super::search_providers;
use super::super::calculator_search::DashboardScalar;

/// A result card's full typed settings are part of its publication authority.
/// Query List runs checked provider rows and never offers Fill.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Spec {
    Pinned(PinnedQueryResultsConfig),
    QueryList(QueryListConfig),
    Home { plugin: Option<String>, provider: &'static str, query: String, limit: usize },
}

impl Spec {
    pub(super) fn from_widget(widget: &Widget) -> Option<Self> {
        match widget {
            Widget::PinnedResults(config) => Some(Self::Pinned(config.clone())),
            Widget::QueryList(config) => Some(Self::QueryList(config.clone())),
            _ => None,
        }
    }

    fn matches(&self, widget: &Widget) -> bool {
        match (self, widget) {
            (Self::Pinned(config), Widget::PinnedResults(live)) => live == config,
            (Self::QueryList(config), Widget::QueryList(live)) => live == config,
            (Self::Home { plugin, query, limit, .. }, Widget::PluginHome { config, valid: true }) =>
                config.mode == multi_launcher::dashboard::widgets::PluginHomeMode::Search
                    && &config.plugin == plugin && config.query_seed.as_ref() == Some(query) && config.limit == *limit,
            _ => false,
        }
    }

    fn engine(&self) -> Option<&str> {
        match self {
            Self::Pinned(config) => Some(config.engine.trim()),
            Self::QueryList(config) => {
                query_list::route(&config.query).map(query_list::Route::engine)
            }
            Self::Home { provider, .. } => Some(*provider),
        }
    }

    fn query(&self) -> &str {
        match self {
            Self::Pinned(config) => &config.query,
            Self::QueryList(config) => &config.query,
            Self::Home { query, .. } => query,
        }
    }

    fn click(&self) -> ClickBehavior {
        match self {
            Self::Pinned(config) => config.click_behavior,
            Self::QueryList(_) | Self::Home { .. } => ClickBehavior::RunAction,
        }
    }

    fn visible_rows(&self, count: usize) -> usize {
        match self {
            Self::Pinned(_) => count,
            Self::QueryList(config) => count.min(config.count),
            Self::Home { limit, .. } => count.min((*limit).max(1)),
        }
    }

    fn interval(&self) -> Duration {
        match self {
            Self::Pinned(config) => config.interval(),
            Self::QueryList(config) => config.interval(),
            Self::Home { .. } => Duration::ZERO,
        }
    }

    fn refresh_wait(&self, elapsed: Duration, requested: bool) -> Option<Duration> {
        match self {
            Self::Pinned(config) => config.refresh_wait(elapsed, requested),
            Self::QueryList(config) => config.refresh_wait(elapsed, requested),
            Self::Home { .. } => None,
        }
    }

    fn refresh_tooltip(&self) -> String {
        match self {
            Self::Pinned(config) => config.refresh_tooltip(),
            Self::QueryList(config) => config.refresh_tooltip(),
            Self::Home { .. } => String::new(),
        }
    }

    fn query_results<T>(
        &self,
        enabled: bool,
        search: impl FnOnce(&str, &str) -> Result<(Vec<Action>, T), &'static str>,
    ) -> Result<(Vec<Action>, T), String> {
        match self {
            Self::Pinned(config) => config.query_results(enabled, search),
            Self::QueryList(config) => query_list::read(config, enabled, search),
            Self::Home { provider, query, .. } => {
                if !enabled { return Err("Plugin search is disabled.".into()); }
                let (query, filters) = multi_launcher::common::query::split_action_filters(query);
                let (rows, receipt) = search(provider, query.trim()).map_err(str::to_owned)?;
                Ok((multi_launcher::common::query::apply_action_filters(rows, &filters), receipt))
            }
        }
    }
}

/// References to the installed Omni owner and its saved prefix. An indexed
/// application can match the same query but cannot acquire document authority.
#[derive(Clone)]
struct Apps {
    owner: Arc<omni_search::Provider>,
    generation: u64,
    authority: Arc<AtomicBool>,
    visible: Arc<Vec<Action>>,
    saved_count: usize,
    canonical: Arc<[Action]>,
}

impl Apps {
    fn document(&self, action: &Action, source: &OmniSource) -> Option<ExternalCommand> {
        let OmniSource::App {
            generation,
            ordinal,
        } = source
        else {
            return None;
        };
        if *generation != self.generation || !self.authority.load(Ordering::Acquire) {
            return None;
        }
        checked_document(
            action,
            *ordinal,
            self.visible.get(..self.saved_count)?,
            &self.canonical,
        )
    }
}

/// Stateless providers whose results can be published independently of Search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum StaticEngine {
    TextCase,
    UnitConvert,
    BaseConvert,
    Timestamp,
    Emoji,
    AsciiArt,
    DateArithmetic,
}

impl StaticEngine {
    pub(in crate::gpui_frontend) const ALL: [Self; 7] = [Self::TextCase, Self::UnitConvert,
        Self::BaseConvert, Self::Timestamp, Self::Emoji, Self::AsciiArt, Self::DateArithmetic];

    pub(in crate::gpui_frontend) fn name(self) -> &'static str {
        match self {
            Self::TextCase => "text_case",
            Self::UnitConvert => "unit_convert",
            Self::BaseConvert => "base_convert",
            Self::Timestamp => "timestamp",
            Self::Emoji => "emoji",
            Self::AsciiArt => "asciiart",
            Self::DateArithmetic => "date_arithmetic",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|engine| engine.name() == name)
    }

    fn search(self, query: &str) -> Vec<Action> {
        match self {
            Self::TextCase => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::text_case::TextCasePlugin, query,
            ),
            Self::UnitConvert => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::unit_convert::UnitConvertPlugin, query,
            ),
            Self::BaseConvert => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::base_convert::BaseConvertPlugin, query,
            ),
            Self::Timestamp => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::timestamp::TimestampPlugin, query,
            ),
            Self::Emoji => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::emoji::EmojiPlugin::default(), query,
            ),
            Self::DateArithmetic => multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin.search(query),
            Self::AsciiArt => multi_launcher::plugin::Plugin::search(
                &multi_launcher::plugins::asciiart::AsciiArtPlugin::default(), query,
            ),
        }
    }
}

#[derive(Clone)]
enum Engine {
    Calculator { settings: Option<serde_json::Value>, epoch: Arc<AtomicU64>, revision: u64 },
    Static(StaticEngine),
    QueryWeb(search_providers::WebProvider),
    QueryStatic { primary: &'static str, engines: Vec<StaticEngine>, panel: bool, settings: Arc<AtomicU64>, revision: u64 },
    Calendar(Arc<AtomicU64>, u64),
    History {
        canonical: Arc<[Action]>,
        revision: u64,
        folders: Arc<[Action]>,
    },
    Omni(Arc<omni_search::Provider>),
    QueryOmni(Apps),
    Folders(Arc<multi_launcher::plugins::folders::FoldersPlugin>),
    Bookmarks(Arc<bookmarks::BookmarksPlugin>),
    Todos(search_providers::TodoOwnerSlot, Arc<AtomicU64>, u64),
    Notes {
        owner: Arc<search_providers::QuickNotesBare>,
        todos: search_providers::TodoOwnerSlot,
        query: String,
    },
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamp {
    Calculator(u64, bool),
    Static,
    QueryStatic(u8, u64),
    Calendar(u64),
    History(u64),
    Disabled,
    Unavailable,
    Folders(u64),
    Bookmarks(u64),
    Todos(Option<u64>),
    Notes(u64, bool, bool, bool, Option<u64>),
    QueryOmni {
        catalog: (u64, u64),
        generation: u64,
        actions: u64,
        calendar: Option<u64>,
    },
    Omni {
        catalog: (u64, u64),
        actions: u64,
        folders: Option<u64>,
        bookmarks: Option<u64>,
        notes: Option<u64>,
        todos: Option<u64>,
        calendar: Option<u64>,
    },
}

#[derive(Clone)]
struct Provider {
    enabled: bool,
    engine: Engine,
    watch: Arc<omni_search::AssociationWatch>,
    actions: Arc<AtomicU64>,
}

fn association_membership_current(id: &str, click: ClickBehavior, uncertain: bool) -> bool {
    !uncertain || click != ClickBehavior::RunAction || !matches!(id, "bookmarks" | "folders")
}

fn query_static_engines(primary: &str, mut available: impl FnMut(StaticEngine) -> bool) -> Vec<StaticEngine> {
    multi_launcher::plugin::builtin_plugin_ids().iter().filter_map(|id| {
        let engine = StaticEngine::from_name(id)?;
        let relevant = match primary {
            "text_case" => engine == StaticEngine::TextCase,
            "unit_convert" => matches!(engine, StaticEngine::UnitConvert | StaticEngine::BaseConvert),
            "timestamp" => engine == StaticEngine::Timestamp,
            "emoji" => engine == StaticEngine::Emoji,
            "asciiart" => engine == StaticEngine::AsciiArt,
            "date_arithmetic" => engine == StaticEngine::DateArithmetic,
            _ => false,
        };
        (relevant && available(engine)).then_some(engine)
    }).collect()
}

fn query_static_stamp(engines: &[StaticEngine]) -> u8 {
    engines.iter().fold(0, |mask, engine| mask | (1 << (*engine as u8)))
}

impl Provider {
    fn installed(root: &RootWindow, cfg: &Spec) -> Self {
        let providers = &root.search_catalog.providers;
        let id = cfg.engine().unwrap_or_default();
        let query_omni = matches!(cfg, Spec::QueryList(_)) && id == "omni_search";
        let query_web = match cfg {
            Spec::QueryList(config) => match query_list::route(&config.query) {
                Some(query_list::Route::Web(provider)) => Some(provider), _ => None,
            },
            _ => None,
        };
        let membership = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        // Date cards retain their issued reference time, so all three surfaces
        // need the settings revision through asynchronous copy delivery.
        let query_static = (id == "date_arithmetic" || (matches!(cfg, Spec::QueryList(_))
            && matches!(id, "text_case" | "unit_convert" | "timestamp" | "emoji" | "asciiart")))
            .then(|| query_static_engines(id, |engine| {
                let name = engine.name();
                !root.plugin_membership_uncertain
                    && !root.pending_search_save.pending_for(name)
                    && membership.as_deref().is_none_or(|set| set.contains(name))
                    && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), name)
                    && providers.plugins().filter(|plugin| plugin.name() == name).count() == 1
            }));
        let query_panel = query_static.is_some() && id == "unit_convert" && !root.plugin_membership_uncertain
            && !root.pending_search_save.pending_for("convert_panel")
            && membership.as_deref().is_none_or(|set| set.contains("convert_panel"))
            && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "convert_panel")
            && providers.plugins().filter(|plugin| plugin.name() == "convert_panel").count() == 1;
        let enabled = query_static.as_ref().map_or_else(|| membership.as_deref()
        .is_none_or(|set| set.contains(id))
            && association_membership_current(id, cfg.click(), root.plugin_membership_uncertain)
            && (!query_omni
                || (!root.plugin_membership_uncertain
                    && root
                        .enabled_plugins
                        .as_ref()
                        .is_none_or(|set| set.contains(id))))
            && multi_launcher::settings::provider_search_capability_enabled(
                root.enabled_capabilities.as_ref(), id), |engines| !engines.is_empty() || query_panel);
        let engine = match id {
            "calculator" if enabled && matches!(cfg, Spec::Pinned(_) | Spec::QueryList(_))
                && !root.plugin_membership_uncertain && !root.pending_search_save.pending_for(id)
                && providers.plugins().filter(|plugin| plugin.name() == id).count() == 1 =>
                Engine::Calculator {
                    settings: root.search_catalog.calculator_settings.clone(),
                    epoch: root.favorite_effect_settings_epoch.clone(),
                    revision: root.favorite_effect_settings_epoch.load(Ordering::Acquire),
                },
            _ if query_web.is_some() => query_web
                .filter(|provider| enabled && !root.plugin_membership_uncertain
                    && !root.pending_search_save.pending_for(id)
                    && providers.plugins().filter(|plugin| plugin.name() == provider.plugin().name()).count() == 1)
                .map(Engine::QueryWeb)
                .unwrap_or(Engine::Unavailable),
            "text_case" | "unit_convert" | "timestamp" | "emoji" | "asciiart" | "date_arithmetic" if query_static.is_some() => Engine::QueryStatic {
                primary: StaticEngine::from_name(id).map(StaticEngine::name).unwrap_or_default(),
                engines: query_static.unwrap_or_default(),
                panel: query_panel,
                settings: root.favorite_effect_settings_epoch.clone(),
                revision: root.favorite_effect_settings_epoch.load(Ordering::Acquire),
            },
            "calendar" if enabled && root.calendar_membership_enabled() => Engine::Calendar(
                root.calendar_membership_epoch.clone(), root.calendar_membership_epoch.load(Ordering::Acquire)),
            "history" => Engine::History {
                canonical: root.search_catalog.canonical_saved.clone(),
                revision: root.search_catalog.canonical_revision,
                folders: root.search_catalog.verified_folders.clone().into(),
            },
            "omni_search" if query_omni => root
                .omni_search
                .app_lease()
                .map(|(generation, authority)| {
                    Engine::QueryOmni(Apps {
                        owner: providers.omni.clone(),
                        generation,
                        authority,
                        visible: root.search_catalog.actions.clone(),
                        saved_count: root.search_catalog.saved_count,
                        canonical: root.search_catalog.canonical_saved.clone(),
                    })
                })
                .unwrap_or(Engine::Unavailable),
            "omni_search" => Engine::Omni(providers.omni.clone()),
            "bookmarks" => providers.pinned_bookmarks().map(Engine::Bookmarks).unwrap_or(Engine::Unavailable),
            "todo" if enabled && root.todo_membership_enabled() => Engine::Todos(root.todo_owner.clone(), root.todo_membership_epoch.clone(), root.todo_membership_epoch.load(Ordering::Acquire)),
            "notes" => providers.pinned_notes()
                .map(|notes| Engine::Notes {
                    owner: Arc::new(notes),
                    todos: root.todo_owner.clone(),
                    query: multi_launcher::common::query::split_action_filters(cfg.query()).0.trim().to_owned(),
                })
                .unwrap_or(Engine::Unavailable),
            "folders" => providers
                .pinned_folders()
                .map(Engine::Folders)
                .unwrap_or(Engine::Unavailable),
            _ => StaticEngine::from_name(id)
                .filter(|_| enabled)
                .map(Engine::Static)
                .unwrap_or(Engine::Unavailable),
        };
        Self {
            enabled,
            engine,
            watch: providers.association_watch.clone(),
            actions: root.search_catalog.canonical_epoch.clone(),
        }
    }

    fn stamp(&self) -> Stamp {
        if !self.enabled {
            return Stamp::Disabled;
        }
        let folders = || self.watch.folders_revision.load(Ordering::Acquire);
        match &self.engine {
            Engine::Calculator { settings, epoch, revision } if epoch.load(Ordering::Acquire) == *revision =>
                Stamp::Calculator(*revision, settings.as_ref().and_then(|value| value.get("save_on_enter"))
                    .and_then(serde_json::Value::as_bool).unwrap_or(false)),
            Engine::Calculator { .. } => Stamp::Unavailable,
            Engine::Static(_) => Stamp::Static,
            Engine::QueryWeb(_) => Stamp::Static,
            Engine::QueryStatic { engines, panel, settings, revision, .. } if settings.load(Ordering::Acquire) == *revision =>
                Stamp::QueryStatic(query_static_stamp(engines) | if *panel { 128 } else { 0 }, *revision),
            Engine::QueryStatic { .. } => Stamp::Unavailable,
            Engine::Calendar(epoch, revision) if epoch.load(Ordering::Acquire) == *revision =>
                Stamp::Calendar(multi_launcher::plugins::calendar::calendar_version()),
            Engine::Calendar(..) => Stamp::Unavailable,
            Engine::History { revision, .. } => Stamp::History(*revision),
            Engine::Unavailable => Stamp::Unavailable,
            Engine::Folders(_) => Stamp::Folders(folders()),
            Engine::Bookmarks(_) => Stamp::Bookmarks(self.watch.bookmarks_revision.load(Ordering::Acquire)),
            Engine::Todos(slot, epoch, revision) if epoch.load(Ordering::Acquire) == *revision => Stamp::Todos(super::super::todo_view::pinned_todo_snapshot(slot).map(|(_, snapshot)| snapshot.generation)),
            Engine::Todos(..) => Stamp::Unavailable,
            Engine::Notes { owner, todos, query } => {
                let (version, backlinks, aliases, templates, todo_generation) = owner.pinned_stamp(query, todos);
                Stamp::Notes(version, backlinks, aliases, templates, todo_generation)
            },
            Engine::QueryOmni(apps) => {
                let settings = apps.owner.settings();
                let calendar = settings.include_calendar
                    .then(|| apps.owner.query_list_calendar())
                    .flatten()
                    .map(|(_, snapshot)| snapshot.revision);
                if !apps.authority.load(Ordering::Acquire) || (!settings.include_apps && calendar.is_none()) {
                    return Stamp::Unavailable;
                }
                Stamp::QueryOmni {
                    catalog: apps.owner.catalog_stamp(),
                    generation: apps.generation,
                    actions: self.actions.load(Ordering::Acquire),
                    calendar,
                }
            }
            Engine::Omni(provider) => {
                let settings = provider.settings();
                Stamp::Omni {
                    catalog: provider.catalog_stamp(),
                    actions: self.actions.load(Ordering::Acquire),
                    folders: settings.include_folders.then(folders),
                    bookmarks: settings
                        .include_bookmarks
                        .then(|| self.watch.bookmarks_revision.load(Ordering::Acquire)),
                    notes: settings
                        .include_notes
                        .then(multi_launcher::plugins::note::note_version),
                    todos: settings
                        .include_todos
                        .then(multi_launcher::plugins::todo::todo_version),
                    calendar: settings
                        .include_calendar
                        .then(multi_launcher::plugins::calendar::calendar_version),
                }
            }
        }
    }

    fn waiting_for_apps(&self) -> bool {
        self.enabled
            && match &self.engine {
                Engine::Omni(owner) => owner.settings().include_apps && !owner.catalog_ready(),
                Engine::QueryOmni(apps) => {
                    apps.authority.load(Ordering::Acquire)
                        && apps.owner.settings().include_apps
                        && !apps.owner.catalog_ready()
                }
                _ => false,
            }
    }

    fn query(&self, config: &Spec) -> Result<Vec<Arc<Row>>, String> {
        self.query_with_folder_store(config, folders::FOLDERS_FILE)
    }

    fn query_with_folder_store(&self, config: &Spec, store: &str) -> Result<Vec<Arc<Row>>, String> {
        self.query_with_stores(config, store, bookmarks::BOOKMARKS_FILE)
    }

    fn query_with_stores(&self, config: &Spec, store: &str, bookmark_store: &str) -> Result<Vec<Arc<Row>>, String> {
        self.project(config, store, bookmark_store, &mut None)
    }

    fn project(&self, config: &Spec, store: &str, bookmark_store: &str,
        scalar: &mut Option<DashboardScalar>) -> Result<Vec<Arc<Row>>, String> {
        // Keep the raw records from the very same provider read. An alias can
        // conceal a changed label even before the catalog watcher catches up.
        let mut folders = None;
        let mut bookmarks = None;
        let mut notes = Vec::new();
        let mut todos = Vec::new();
        let mut history = Vec::new();
        let mut static_rows = Vec::new();
        let mut panel_row = None;
        let (actions, projection) =
            config.query_results(self.enabled, |id, query| match &self.engine {
                Engine::Calculator { settings, epoch, revision } if id == "calculator"
                    && matches!(config, Spec::Pinned(_) | Spec::QueryList(_))
                    && epoch.load(Ordering::Acquire) == *revision => {
                    // The card filters after projection. Stock history still records
                    // a successful evaluation when the filter hides its row.
                    *scalar = DashboardScalar::project(query, settings.as_ref());
                    Ok((scalar.iter().map(|value| value.action.clone()).collect(), None))
                }
                Engine::Static(engine) if engine.name() == id => Ok((engine.search(query), None)),
                Engine::QueryWeb(provider) if matches!(config, Spec::QueryList(_)) && provider.plugin().name() == id =>
                    Ok((provider.plugin().search(query), None)),
                Engine::QueryStatic { primary, engines, panel, settings, revision }
                    if *primary == id && settings.load(Ordering::Acquire) == *revision => {
                    let mut actions = Vec::new();
                    for engine in engines {
                        for action in engine.search(query) {
                            static_rows.push((*engine, action.clone()));
                            actions.push(action);
                        }
                    }
                    if *panel {
                        for action in multi_launcher::plugin::Plugin::search(
                            &multi_launcher::plugins::convert_panel::ConvertPanelPlugin, query,
                        ) {
                            panel_row = Some(action.clone());
                            actions.push(action);
                        }
                    }
                    Ok((actions, None))
                }
                Engine::Calendar(epoch, revision) if id == "calendar" && epoch.load(Ordering::Acquire) == *revision => {
                    Ok((multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::calendar::CalendarPlugin, query), None))
                }
                Engine::History { canonical, revision, folders } if id == "history" => {
                    if let Some(action) = multi_launcher::plugins::history::clear_action(query) {
                        return Ok((vec![action], None));
                    }
                    let snapshot = multi_launcher::history::with_history(|rows| Arc::new(rows.clone()))
                        .ok_or("History snapshot unavailable")?;
                    let rows = multi_launcher::plugins::history::project_history_rows(query, &snapshot);
                    let actions = rows.iter().map(|row| row.action.clone()).collect();
                    for row in rows {
                        let receipt = super::super::history_search::Receipt::from_snapshot(
                            snapshot.clone(), row.index, canonical.clone(), *revision, folders,
                        );
                        history.push((row.action, snapshot.clone(), receipt));
                    }
                    Ok((actions, None))
                }
                Engine::QueryOmni(apps)
                    if matches!(config, Spec::QueryList(_))
                        && apps.owner.name() == id
                        && apps.authority.load(Ordering::Acquire) =>
                {
                    let (actions, projection) = apps
                        .owner
                        .project_query_list(query)
                        .ok_or("Query List providers unavailable")?;
                    Ok((actions, Some(projection)))
                }
                Engine::Omni(owner) if matches!(config, Spec::Pinned(_)) && owner.name() == id => {
                    let (actions, projection) = owner.project_isolated(query);
                    Ok((actions, Some(projection)))
                }
                Engine::Bookmarks(owner) if owner.name() == id => {
                    let rows = if config.click() == ClickBehavior::RunAction {
                        let (rows, page) = owner.search_with_bookmark_page(query);
                        bookmarks = page.filter(|page| persisted_bookmarks_match(bookmark_store, page));
                        rows
                    } else {
                        owner.search(query)
                    };
                    Ok((rows, None))
                }
                Engine::Todos(slot, epoch, revision) if id == "todo" => {
                    if epoch.load(Ordering::Acquire) != *revision { return Err("Todo membership changed."); }
                    let mut rows = super::super::todo_view::project_pinned_todos(slot, query);
                    for (_, entry) in &mut rows { entry.bind_membership(epoch, *revision); }
                    if rows.is_empty() {
                        return Ok((super::super::todo_view::pinned_todo_navigation(query), None));
                    }
                    if config.click() == ClickBehavior::RunAction {
                        todos.extend(rows.iter().cloned());
                    }
                    Ok((rows.into_iter().map(|(action, _)| action).collect(), None))
                }
                Engine::Notes { owner, todos, .. } if id == "notes" => {
                    let mut owner = owner.fork_pinned();
                    if !owner.prepare_pinned_relationship(query, todos) {
                        return Err("Notes relationship results are unavailable.");
                    }
                    let rows = owner.search(query);
                    if config.click() == ClickBehavior::RunAction {
                        for action in &rows {
                            if let Some(source) = owner.pinned_source(query, action) {
                                notes.push((action.clone(), source));
                            }
                        }
                    }
                    Ok((rows, None))
                }
                Engine::Folders(owner) if owner.name() == id => {
                    let rows = if config.click() == ClickBehavior::RunAction {
                        let (rows, page) = owner.search_with_folder_page(query);
                        // Missing/empty stores expose Search defaults, and a failed
                        // reload can leave old rows visible. Only persisted matches
                        // may advertise Run. Keep the original provider snapshot.
                        folders = page.filter(|page| persisted_page_matches(store, page));
                        rows
                    } else {
                        owner.search(query)
                    };
                    Ok((rows, None))
                }
                _ => Err("plugin unavailable"),
            })?;
        let mut occurrences = HashMap::new();
        Ok(actions
            .into_iter()
            .enumerate()
            .filter_map(|(index, action)| {
                let source = projection
                    .as_ref()
                    .and_then(|view| view.source_for(&action))
                    .map(RowSource::Omni)
                    .or_else(|| direct_folder_source(folders.as_ref()?, &action))
                    .or_else(|| direct_bookmark_source(bookmarks.as_ref()?, &action));
                let source = source.or_else(|| {
                    let (Engine::QueryWeb(provider), Spec::QueryList(list)) = (&self.engine, config) else { return None; };
                    query_web_source(*provider, list, index, &action)
                });
                let source = source.or_else(|| {
                    scalar.as_ref().filter(|value| value.action == action).cloned().map(RowSource::Calculator)
                });
                let source = source.or_else(|| {
                    let Engine::Static(engine) = self.engine else { return None; };
                    static_engine_copy(engine, &action).map(RowSource::StaticCopy)
                });
                let source = source.or_else(|| (panel_row.as_ref() == Some(&action)
                    && action.action == "convert:panel" && action.args.is_none()).then_some(RowSource::QueryConvertPanel));
                let source = source.or_else(|| {
                    let mut matches = static_rows.iter().filter(|(_, row)| row == &action);
                    let (engine, _) = matches.next()?;
                    if matches.next().is_some() { return None; }
                    static_engine_copy(*engine, &action).map(|text| RowSource::QueryStaticCopy(*engine, text))
                });
                let source = source.or_else(|| {
                    let (_, snapshot, receipt) = history.iter().find(|(row, _, _)| row == &action)?;
                    Some(RowSource::History { snapshot: snapshot.clone(), receipt: receipt.clone().map(Arc::new) })
                });
                let source = source.or_else(|| {
                    (matches!(&self.engine, Engine::Calendar(epoch, revision) if epoch.load(Ordering::Acquire) == *revision) && action.action == "calendar:open" && action.args.is_none())
                        .then_some(RowSource::CalendarOpen)
                });
                let source = source.or_else(|| {
                    let (_, (version, note)) = notes.iter().find(|(row, _)| row == &action)?;
                    Some(RowSource::Note { version: *version, note: note.clone() })
                });
                let source = source.or_else(|| {
                    let mut matches = todos.iter().filter(|(row, _)| row == &action);
                    let (_, entry) = matches.next()?;
                    if matches.next().is_some() { return None; }
                    Some(RowSource::Todo(entry.clone()))
                });
                let source = source.or_else(|| {
                    if config.click() != ClickBehavior::RunAction || !matches!(self.engine, Engine::Todos(..)) {
                        return None;
                    }
                    let navigation = super::super::todo_view::pinned_todo_navigation(config.query());
                    (navigation.contains(&action) && matches!(
                        multi_launcher::commands::parse_action(&action),
                        Ok(multi_launcher::commands::Command::Todo(
                            multi_launcher::commands::TodoCommand::Dialog | multi_launcher::commands::TodoCommand::View
                        ))
                    )).then_some(RowSource::TodoNavigation)
                });
                let source = if let Engine::QueryOmni(apps) = &self.engine {
                    match source.as_ref()? {
                        RowSource::Omni(OmniSource::Calendar) => {
                            let issued = QueryCalendar(projection.as_ref()?.clone());
                            issued.command(&action, apps)?;
                            Some(RowSource::QueryCalendar(issued))
                        }
                        RowSource::Omni(issued) => {
                            apps.document(&action, issued)?;
                            source
                        }
                        _ => return None,
                    }
                } else {
                    source
                };
                let occurrence = occurrences
                    .entry((
                        action.action.clone(),
                        action.args.clone(),
                        action.label.clone(),
                    ))
                    .or_insert(0);
                let key = result_key(&action, config.query(), *occurrence);
                *occurrence += 1;
                Some(Arc::new(Row {
                    action,
                    source,
                    key,
                }))
            })
            .collect())
    }
}

struct QueryCalendar(Arc<omni_search::Projection>);

impl QueryCalendar {
    fn command(&self, action: &Action, apps: &Apps) -> Option<CalendarCommand> {
        let (owner, snapshot, _, _) = self.0.calendar_for(action)?;
        let (live_owner, live_snapshot) = apps.owner.query_list_calendar()?;
        if !apps.authority.load(Ordering::Acquire)
            || !apps.owner.settings().include_calendar
            || !Arc::ptr_eq(&owner, &live_owner)
            || !Arc::ptr_eq(&snapshot, &live_snapshot)
        {
            return None;
        }
        match multi_launcher::commands::parse_action(action).ok()? {
            Command::Calendar(command @ CalendarCommand::Search { .. }) => Some(command),
            _ => None,
        }
    }
}

// A fresh projection of the same snapshot may keep its Jump hint. Activation
// still requires the exact row and publication that supplied the control.
impl PartialEq for QueryCalendar {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_other_sources(&other.0)
    }
}
impl Eq for QueryCalendar {}
impl std::fmt::Debug for QueryCalendar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QueryCalendar")
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RowSource {
    Calculator(DashboardScalar),
    StaticCopy(String),
    QueryWeb { provider: search_providers::WebProvider, command: ExternalCommand },
    QueryStaticCopy(StaticEngine, String),
    QueryConvertPanel,
    CalendarOpen,
    QueryCalendar(QueryCalendar),
    History {
        snapshot: Arc<std::collections::VecDeque<multi_launcher::history::HistoryEntry>>,
        receipt: Option<Arc<super::super::history_search::Receipt>>,
    },
    Omni(OmniSource),
    Todo(super::super::todo_view::TodoSearchEntry),
    TodoNavigation,
    Note {
        version: u64,
        note: Arc<multi_launcher::plugins::note::Note>,
    },
    Bookmark {
        page: Arc<[BookmarkEntry]>,
        command: ExternalCommand,
    },
    Folder {
        page: Arc<[FolderEntry]>,
        command: ExternalCommand,
    },
}

fn query_web_source(
    provider: search_providers::WebProvider, config: &QueryListConfig, index: usize, action: &Action,
) -> Option<RowSource> {
    if index >= config.count
        || query_list::route(&config.query) != Some(query_list::Route::Web(provider))
        || !super::plugin_home::web_home_row(provider, &config.query, config.count, index, action, None, None)
    { return None; }
    let (external_launch::AssociationKind::Web(actual), command) =
        external_launch::provider_association_by_name(provider.plugin().name(), action)?
    else { return None; };
    (actual == provider).then_some(RowSource::QueryWeb { provider, command })
}

fn persisted_bookmarks_match(store: &str, page: &[BookmarkEntry]) -> bool {
    matches!(bookmarks::load_bookmarks_typed(store), Ok(LoadState::Loaded(rows)) if rows == page)
}

// These providers emit literal clipboard payloads. Preserve their text even
// when it resembles a clipboard command, and reject errors and other providers.
fn static_engine_copy(engine: StaticEngine, action: &Action) -> Option<String> {
    if action.args.is_some() { return None; }
    let valid = match engine {
        StaticEngine::TextCase | StaticEngine::Emoji | StaticEngine::AsciiArt =>
            text_emoji_search::classify(engine.name(), action).is_some(),
        StaticEngine::UnitConvert => matches!(action.desc.as_str(), "Unit convert" | "Approximate unit conversion"),
        StaticEngine::BaseConvert => action.desc == "Base Convert",
        StaticEngine::DateArithmetic => matches!(date_search::classify(engine.name(), action),
            Some(date_search::DateRoute::Copy(_))),
        StaticEngine::Timestamp => matches!(action.desc.as_str(), "Timestamp" | "Midnight TS")
            && action.action.strip_prefix("clipboard:") == Some(action.label.as_str()),
    };
    if !valid { return None; }
    let text = action.action.strip_prefix("clipboard:")?;
    (!text.is_empty() && !text.contains('\0')).then(|| text.to_owned())
}

fn static_copy_allowed(config: &Spec) -> bool {
    matches!(config, Spec::QueryList(_) | Spec::Pinned(_) | Spec::Home { .. })
        && config.click() == ClickBehavior::RunAction
}

fn direct_bookmark_source(page: &Arc<[BookmarkEntry]>, action: &Action) -> Option<RowSource> {
    let (external_launch::AssociationKind::Bookmark, command) =
        external_launch::provider_association_by_name("bookmarks", action)?
    else {
        return None;
    };
    let mut matches = page.iter().filter(|entry| entry.url == action.action
        && entry.alias.as_deref().unwrap_or(&entry.url) == action.label
        && action.desc == "Bookmark");
    matches.next()?;
    if matches.next().is_some() || page.iter().filter(|entry| entry.url == action.action).count() != 1 {
        return None;
    }
    Some(RowSource::Bookmark { page: page.clone(), command })
}

fn persisted_page_matches(store: &str, page: &[FolderEntry]) -> bool {
    matches!(folders::load_folders_typed(store), Ok(LoadState::Loaded(rows)) if rows == page)
}

fn direct_folder_source(page: &Arc<[FolderEntry]>, action: &Action) -> Option<RowSource> {
    let (external_launch::AssociationKind::Folder, command) =
        external_launch::provider_association_by_name("folders", action)?
    else {
        return None;
    };
    let mut matches = page.iter().filter(|entry| entry.path == action.action);
    let entry = matches.next()?;
    if matches.next().is_some()
        || entry.alias.as_ref().unwrap_or(&entry.label) != &action.label
        || entry.path != action.desc
    {
        return None;
    }
    Some(RowSource::Folder {
        page: page.clone(),
        command,
    })
}

fn result_key(action: &Action, query: &str, occurrence: usize) -> String {
    opaque_dashboard_action_identity(&jump_action_identity(
        action,
        Some(query),
        Some(&action.label),
        None,
        occurrence,
    ))
}

#[derive(PartialEq, Eq)]
struct Row {
    action: Action,
    source: Option<RowSource>,
    key: String,
}

struct Publication {
    config: Arc<Spec>,
    provider: Provider,
    stamp: Stamp,
    rows: Result<Vec<Arc<Row>>, String>,
}

fn static_row_matches(provider: &Provider, config: &Spec, index: usize, row: &Row) -> bool {
    provider.query(config).ok().and_then(|rows| rows.get(index).cloned())
        .is_some_and(|fresh| fresh.as_ref() == row)
}

impl Publication {
    fn visible(&self) -> &[Arc<Row>] {
        let Some(rows) = self.rows.as_ref().ok() else {
            return &[];
        };
        &rows[..self.config.visible_rows(rows.len())]
    }

    // A periodic refresh can replace the publication without changing a
    // single control. Never transfer a live hint to changed source data.
    fn same_jump_page(&self, next: &Self) -> bool {
        Arc::ptr_eq(&self.config, &next.config)
            && self.stamp == next.stamp
            && self.visible() == next.visible()
    }
}

// A fresh Arc identifies one demand, even across removal and reuse of the same slot ID.
struct Ticket {
    stamp: Stamp,
    generation: u64,
}

struct Card {
    generation: u64,
    config: Arc<Spec>,
    last: Instant,
    requested: bool,
    pending: Option<Arc<Ticket>>,
    retry: Option<Stamp>,
    publication: Option<Arc<Publication>>,
    authority: Arc<AtomicBool>,
}

impl Card {
    fn new(generation: u64, config: &Spec) -> Self {
        let now = Instant::now();
        Self {
            generation,
            config: Arc::new(config.clone()),
            last: now.checked_sub(config.interval()).unwrap_or(now),
            requested: false,
            pending: None,
            retry: None,
            publication: None,
            authority: Arc::new(AtomicBool::new(true)),
        }
    }

    fn retire(&mut self) {
        self.authority.store(false, Ordering::Release);
        self.authority = Arc::new(AtomicBool::new(true));
        if let Some(ticket) = self.pending.take() {
            self.retry = Some(ticket.stamp);
        }
    }

    fn apply_layout(&mut self, generation: u64, config: &Spec, stamp: Stamp) {
        if self.config.as_ref() != config {
            // A reused slot receives stock on_config_updated, even for Manual.
            // A newly mounted slot instead starts with Card::new and no demand.
            *self = Self::new(generation, config);
            self.requested = true;
        } else if self.generation != generation {
            self.retire();
            self.generation = generation;
        }
        if self.retry.is_some_and(|retry| retry != stamp) {
            self.retry = None;
        }
    }

    fn due(&self, stamp: Stamp) -> bool {
        let auto = self.config.refresh_wait(Duration::ZERO, false).is_some();
        let changed = auto && self.publication.as_ref().is_some_and(|p| p.stamp != stamp);
        self.pending.is_none()
            && self.config.refresh_wait(
                self.last.elapsed(),
                self.requested || self.retry == Some(stamp) || changed,
            ) == Some(Duration::ZERO)
    }

    fn publish(&mut self, ticket: &Arc<Ticket>, result: Publication, installed: Stamp) -> bool {
        if self.generation != ticket.generation
            || !self
                .pending
                .as_ref()
                .is_some_and(|live| Arc::ptr_eq(live, ticket))
        {
            return false;
        }
        self.pending = None;
        // Membership and capability live on the root; the worker's enabled
        // bit is frozen. Only an equivalent interrupted request can retry.
        if !Arc::ptr_eq(&self.config, &result.config)
            || installed != ticket.stamp
            || result.stamp != ticket.stamp
            || result.provider.stamp() != installed
        {
            return false;
        }
        self.retire();
        self.publication = Some(Arc::new(result));
        self.last = Instant::now();
        true
    }

    fn publish_refresh(&mut self, ticket: &Arc<Ticket>, result: Publication, installed: Stamp,
        scalar: Option<DashboardScalar>, append: impl FnOnce(DashboardScalar)) -> bool {
        let record = result.rows.is_ok() && matches!(installed, Stamp::Calculator(_, false));
        if !self.publish(ticket, result, installed) { return false; }
        if record && let Some(value) = scalar.filter(|value| !value.save_on_enter) {
            append(value);
        }
        true
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.authority.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct UiState {
    cards: HashMap<SlotIdentity, Card>,
}

impl UiState {
    pub(super) fn retain(&mut self, live: &HashSet<SlotIdentity>) {
        self.cards.retain(|id, _| live.contains(id));
    }
    pub(super) fn cancel_pending(&mut self) {
        for card in self.cards.values_mut() {
            card.retire();
        }
    }
    pub(super) fn heartbeat(&self, active: bool, now: Instant) -> Duration {
        let ordinary = Duration::from_secs(1);
        if !active {
            return ordinary;
        }
        self.cards
            .values()
            .filter_map(|card| {
                let Spec::QueryList(list) = card.config.as_ref() else {
                    return None;
                };
                if card.pending.is_some() {
                    return None;
                }
                let elapsed = now.saturating_duration_since(card.last);
                let wait = list.refresh_wait(elapsed, card.requested || card.retry.is_some())?;
                // A due refresh is issued by the next foreground render. While
                // blocked by a prompt or another operation, never spin on zero.
                if wait.is_zero() {
                    list.refresh_wait(Duration::ZERO, false)
                } else {
                    Some(wait.max(Duration::from_millis(16)))
                }
            })
            .fold(ordinary, Duration::min)
    }

    pub(super) fn needs_tick(&self) -> bool {
        self.cards.values().any(|card| {
            card.pending.is_none()
                && card
                    .config
                    .refresh_wait(Duration::ZERO, card.requested || card.retry.is_some())
                    .is_some()
        })
    }
}

#[derive(Clone)]
pub(super) struct Scope {
    source: Arc<Source>,
    slot: SlotIdentity,
    config: Arc<Spec>,
    generation: u64,
    epoch: u64,
    revision: u64,
}

impl Scope {
    fn mounted(&self, card: &Card) -> bool {
        self.generation == card.generation && Arc::ptr_eq(&self.config, &card.config)
    }

    fn contains(&self, slots: &[Slot]) -> bool {
        slots
            .iter()
            .any(|slot| slot.identity == self.slot && self.config.matches(&slot.widget))
    }
    fn live(&self) -> bool {
        self.source
            .claim(|s| s.generation == self.generation && self.contains(&s.slots))
    }
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.source)
            && root.dashboard_action_current(
                self.generation,
                &self.slot,
                self.epoch,
                self.revision,
                window,
                cx,
            )
            && self.live()
    }
}

#[derive(Clone)]
pub(super) enum Target {
    Refresh(Scope),
    Row(Origin),
}

impl Target {
    pub(super) fn is_query_list(&self) -> bool {
        let scope = match self {
            Self::Row(origin) => &origin.scope,
            Self::Refresh(scope) => scope,
        };
        matches!(scope.config.as_ref(), Spec::QueryList(_))
    }

    pub(super) fn metadata(&self) -> (String, String, usize) {
        use super::pinned_commands::stock_target_name;
        match self {
            Self::Refresh(scope) => (
                stock_target_name(&scope.slot, "header", "refresh"),
                "Refresh".into(),
                0,
            ),
            Self::Row(origin) => (
                stock_target_name(&origin.scope.slot, "body", &origin.row.key),
                match origin.scope.config.as_ref() {
                    Spec::Pinned(_) => "Pinned result".to_owned(),
                    Spec::QueryList(_) | Spec::Home { .. } => origin.action().label.clone(),
                },
                origin.index,
            ),
        }
    }

    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        if root.external_launch.operation_pending() || window.has_active_prompt() {
            return false;
        }
        match self {
            Self::Refresh(scope) => {
                scope.current(root, window, cx)
                    && root
                        .dashboard_ui
                        .pinned_results
                        .cards
                        .get(&scope.slot)
                        .is_some_and(|card| scope.mounted(card))
            }
            Self::Row(origin) => origin.current(root, window, cx),
        }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    scope: Scope,
    publication: Arc<Publication>,
    authority: Arc<AtomicBool>,
    index: usize,
    row: Arc<Row>,
}

/// A checked Plugin Home projection uses the same row receipts as result cards.
pub(super) struct HomePage {
    scope: Scope,
    publication: Arc<Publication>,
    authority: Arc<AtomicBool>,
}

impl HomePage {
    pub(super) fn new(root: &RootWindow, slot: &SlotIdentity, config: &multi_launcher::dashboard::widgets::PluginHomeConfig,
        provider: &str, generation: u64, epoch: u64, revision: u64) -> Option<Self>
    {
        let provider = match provider {
            "notes" => "notes", "folders" => "folders", "bookmarks" => "bookmarks", "todo" => "todo",
            "text_case" => "text_case", "unit_convert" => "unit_convert",
            "base_convert" => "base_convert", "timestamp" => "timestamp", "emoji" => "emoji",
            "asciiart" => "asciiart", "date_arithmetic" => "date_arithmetic", _ => return None,
        };
        let spec = Arc::new(Spec::Home { plugin: config.plugin.clone(), provider,
            query: config.query_seed.clone()?, limit: config.limit });
        let owner = Provider::installed(root, &spec);
        let stamp = owner.stamp();
        if matches!(stamp, Stamp::Disabled | Stamp::Unavailable) { return None; }
        let rows = owner.query(&spec);
        let publication = Arc::new(Publication { config: spec.clone(), provider: owner, stamp, rows });
        Some(Self {
            scope: Scope { source: root.dashboard_source.clone(), slot: slot.clone(), config: spec,
                generation, epoch, revision },
            publication, authority: Arc::new(AtomicBool::new(true)),
        })
    }

    pub(super) fn date_rows(&self) -> Option<Vec<Action>> {
        if self.scope.config.engine() != Some("date_arithmetic") { return None; }
        self.publication.rows.as_ref().ok()?;
        Some(self.publication.visible().iter().map(|row| row.action.clone()).collect())
    }

    pub(super) fn origin(&self, index: usize, action: &Action) -> Option<Origin> {
        let row = self.publication.visible().get(index)?;
        if row.action != *action || row.source.is_none() { return None; }
        Some(Origin { scope: self.scope.clone(), publication: self.publication.clone(),
            authority: self.authority.clone(), index, row: row.clone() })
    }
}

fn home_todo_query(config: &Spec, action: &Action) -> Option<String> {
    (matches!(config, Spec::Home { provider: "todo", .. })).then(|| action.label.clone())
}

fn dashboard_static_copy_label<'a>(config: &Spec, engine: StaticEngine, action: &'a Action) -> Option<&'a str> {
    let matches_provider = match config {
        Spec::Home { provider, .. } => *provider == engine.name(),
        Spec::QueryList(config) => query_list::route(&config.query).is_some_and(|route|
            !query_static_engines(route.engine(), |candidate| candidate == engine).is_empty()),
        _ => false,
    };
    if !matches_provider { return None; }
    static_engine_copy(engine, action)?;
    Some(action.label.as_str())
}

impl Origin {
    pub(super) fn home_todo_query(&self) -> Option<String> {
        home_todo_query(&self.scope.config, self.action())
    }

    pub(in crate::gpui_frontend) fn dashboard_static_copy_query(&self) -> Option<&str> {
        if self.calculator_scalar().is_some() { return Some(&self.action().label); }
        self.static_copy_text()?;
        let engine = match (&self.publication.provider.engine, self.row.source.as_ref()?) {
            (Engine::Static(engine), RowSource::StaticCopy(_)) => *engine,
            (Engine::QueryStatic { .. }, RowSource::QueryStaticCopy(engine, _)) => *engine,
            _ => return None,
        };
        dashboard_static_copy_label(&self.scope.config, engine, self.action())
    }
    pub(in crate::gpui_frontend) fn revision(&self) -> u64 {
        self.scope.revision
    }
    pub(in crate::gpui_frontend) fn action(&self) -> &Action {
        &self.row.action
    }
    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.authority.load(Ordering::Acquire)
            && Arc::ptr_eq(&self.publication.config, &self.scope.config)
            && self.publication.provider.stamp() == self.publication.stamp
            && self.scope.live()
            && self.static_projection_current()
    }

    // Local timezone settings can change while a timestamp card remains open.
    // Compare the exact published row against a fresh projection before copying.
    fn static_projection_current(&self) -> bool {
        if !matches!(self.publication.provider.engine, Engine::Static(_) | Engine::QueryStatic { .. }) { return true; }
        // Relative dates belong to the displayed publication. Evaluating "now"
        // again would change the result between render and activation.
        if self.scope.config.engine() == Some("date_arithmetic") {
            return self.published_row() && self.publication.provider.stamp() == self.publication.stamp;
        }
        static_row_matches(&self.publication.provider, &self.scope.config, self.index, &self.row)
    }

    pub(in crate::gpui_frontend) fn history_snapshot_current(&self) -> bool {
        match &self.row.source {
            Some(RowSource::History { snapshot, .. }) => multi_launcher::history::with_history(|rows| rows == snapshot.as_ref()).unwrap_or(false),
            _ => true,
        }
    }

    pub(in crate::gpui_frontend) fn calendar_source_current(&self) -> bool {
        matches!(self.row.source, Some(RowSource::CalendarOpen))
            && self.scope.config.engine() == Some("calendar")
            && self.scope.config.click() == ClickBehavior::RunAction
            && self.layout_current()
    }
    pub(in crate::gpui_frontend) fn calendar_detached_current(&self, root: &RootWindow) -> bool {
        self.calendar_source_current()
            && Arc::ptr_eq(&root.dashboard_source, &self.scope.source)
            && root.dashboard_epoch == self.scope.epoch
            && self.scope.live()
            && root.dashboard_ui.pinned_results.cards.get(&self.scope.slot)
                .and_then(|card| card.publication.as_ref())
                .is_some_and(|live| Arc::ptr_eq(live, &self.publication))
            && self.offered(true, Provider::installed(root, &self.scope.config).stamp(), || self.document(root).is_some())
    }

    pub(in crate::gpui_frontend) fn history_receipt(&self) -> Option<Arc<super::super::history_search::Receipt>> {
        let RowSource::History { receipt: Some(receipt), .. } = self.row.source.as_ref()? else { return None; };
        (self.published_row() && self.scope.config.engine() == Some("history")
            && self.scope.config.click() == ClickBehavior::RunAction
            && self.history_snapshot_current()).then(|| receipt.clone())
    }
    pub(in crate::gpui_frontend) fn current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.scope.current(root, window, cx)
            && self.static_projection_current()
            && (if let Spec::Home { provider, .. } = self.scope.config.as_ref() {
                !root.plugin_membership_uncertain && !root.pending_search_save.pending_for(provider)
            } else { root
                .dashboard_ui
                .pinned_results
                .cards
                .get(&self.scope.slot)
                .and_then(|card| card.publication.as_ref())
                .is_some_and(|live| Arc::ptr_eq(live, &self.publication)) })
            && self.offered(
                true,
                Provider::installed(root, &self.scope.config).stamp(),
                || self.document(root).is_some(),
            )
    }

    fn offered(
        &self,
        enabled: bool,
        installed: Stamp,
        live_document: impl FnOnce() -> bool,
    ) -> bool {
        enabled
            && self.authority.load(Ordering::Acquire)
            && self.publication.stamp == installed
            && self.history_snapshot_current()
            && self.published_row()
            && (self.scope.config.click() == ClickBehavior::FillQuery
                || self.folder_command().is_some()
                || self.bookmark_command().is_some()
                || self.web_query_projection().is_some()
                || self.note_source().is_some()
                || self.todo_source().is_some()
                || self.todo_navigation().is_some()
                || self.calendar_source_current()
                || self.query_calendar().is_some()
                || self.history_receipt().is_some()
                || self.static_copy_text().is_some()
                || self.query_convert_panel()
                || self.date_studio()
                || (matches!(
                    self.row.source,
                    Some(RowSource::Omni(OmniSource::App { .. }))
                ) && live_document()))
    }

    fn published_row(&self) -> bool {
        Arc::ptr_eq(&self.publication.config, &self.scope.config)
            && self
                .publication
                .visible()
                .get(self.index)
                .is_some_and(|row| Arc::ptr_eq(row, &self.row))
    }

    pub(super) fn web_query_projection(&self) -> Option<super::plugin_home::WebProjection<'_>> {
        let (Spec::QueryList(config), Engine::QueryWeb(installed),
            Some(RowSource::QueryWeb { provider, .. })) =
            (self.scope.config.as_ref(), &self.publication.provider.engine, self.row.source.as_ref())
        else { return None; };
        if installed != provider || !self.published_row()
            || query_web_source(*provider, config, self.index, self.action())
                .as_ref() != self.row.source.as_ref()
        { return None; }
        Some(super::plugin_home::WebProjection {
            provider: *provider, seed: &config.query, limit: config.count, index: self.index, action: self.action(),
        })
    }

    pub(super) fn web_query_command(&self) -> Option<&ExternalCommand> {
        self.web_query_projection()?;
        let RowSource::QueryWeb { command, .. } = self.row.source.as_ref()? else { return None; };
        Some(command)
    }

    pub(super) fn web_query_matches_slots(&self, slots: &[Slot]) -> bool {
        self.web_query_projection().is_some() && self.scope.contains(slots)
    }

    pub(super) fn web_query_snapshot_current(&self, snapshot: &super::Snapshot) -> bool {
        self.authority.load(Ordering::Acquire) && snapshot.generation == self.scope.generation
            && self.web_query_matches_slots(&snapshot.slots)
    }

    pub(in crate::gpui_frontend) fn calculator_scalar(&self) -> Option<&DashboardScalar> {
        let RowSource::Calculator(scalar) = self.row.source.as_ref()? else { return None; };
        let Stamp::Calculator(_, save_on_enter) = self.publication.stamp else { return None; };
        (self.authority.load(Ordering::Acquire)
            && self.published_row() && self.index == 0
            && self.publication.provider.stamp() == self.publication.stamp
            && matches!(self.scope.config.as_ref(), Spec::Pinned(_) | Spec::QueryList(_))
            && self.scope.config.engine() == Some("calculator")
            && self.scope.config.click() == ClickBehavior::RunAction
            && scalar.save_on_enter == save_on_enter && &scalar.action == self.action()
            && super::super::calculator_search::scalar_expression(self.scope.config.query()).as_deref()
                == Some(scalar.expression.as_str()))
            .then_some(scalar)
    }

    pub(in crate::gpui_frontend) fn calculator_query_matches(&self, query: &str) -> bool {
        self.scope.config.query() == query && self.calculator_scalar().is_some()
    }

    pub(in crate::gpui_frontend) fn static_copy_text(&self) -> Option<&str> {
        if let Some(scalar) = self.calculator_scalar() { return Some(&scalar.result); }
        let (engine, text) = match (self.row.source.as_ref()?, &self.publication.provider.engine) {
            (RowSource::StaticCopy(text), Engine::Static(engine)) => (*engine, text),
            (RowSource::QueryStaticCopy(engine, text), Engine::QueryStatic { engines, .. })
                if engines.contains(engine) => (*engine, text),
            _ => return None,
        };
        (self.published_row()
            && static_copy_allowed(&self.scope.config)
            && static_engine_copy(engine, self.action()).as_ref() == Some(text))
            .then_some(text.as_str())
    }

    fn date_studio(&self) -> bool {
        self.published_row() && self.scope.config.engine() == Some("date_arithmetic")
            && matches!(self.publication.provider.engine, Engine::Static(StaticEngine::DateArithmetic)
                | Engine::QueryStatic { primary: "date_arithmetic", .. })
            && self.action().action == "date:studio" && self.action().args.is_none()
            && date_search::current_studio("date_arithmetic", self.scope.config.query(), self.action(), None, None)
    }

    fn query_convert_panel(&self) -> bool {
        matches!(self.scope.config.as_ref(), Spec::QueryList(_)) && self.published_row()
            && matches!(self.row.source, Some(RowSource::QueryConvertPanel))
            && matches!(self.publication.provider.engine, Engine::QueryStatic { panel: true, .. })
            && self.action().action == "convert:panel" && self.action().args.is_none()
    }

    fn query_calendar(&self) -> Option<(&QueryCalendar, CalendarCommand)> {
        let RowSource::QueryCalendar(receipt) = self.row.source.as_ref()? else { return None; };
        let Engine::QueryOmni(apps) = &self.publication.provider.engine else { return None; };
        if !matches!(self.scope.config.as_ref(), Spec::QueryList(_))
            || self.scope.config.engine() != Some("omni_search")
            || !matches!(self.publication.stamp, Stamp::QueryOmni { generation, calendar: Some(_), .. }
                if generation == apps.generation)
            || !self.published_row()
        {
            return None;
        }
        Some((receipt, receipt.command(self.action(), apps)?))
    }

    pub(in crate::gpui_frontend) fn calendar_query(
        &self,
        root: &RootWindow,
    ) -> Option<(Arc<omni_search::Projection>, CalendarCommand)> {
        let (receipt, command) = self.query_calendar()?;
        let Engine::QueryOmni(apps) = &self.publication.provider.engine else { return None; };
        let authority = root.omni_search.authority(apps.generation)?;
        (root.omni_search_enabled()
            && Arc::ptr_eq(&apps.owner, &root.search_catalog.providers.omni)
            && Arc::ptr_eq(&authority, &apps.authority))
            .then(|| (receipt.0.clone(), command))
    }

    fn document_receipt(&self) -> Option<(u64, usize)> {
        let RowSource::Omni(
            source @ OmniSource::App {
                generation,
                ordinal,
            },
        ) = self.row.source.as_ref()?
        else {
            return None;
        };
        if !self.published_row() || self.scope.config.click() != ClickBehavior::RunAction {
            return None;
        }
        match (
            self.scope.config.as_ref(),
            &self.publication.provider.engine,
            self.publication.stamp,
        ) {
            (Spec::Pinned(_), Engine::Omni(_), Stamp::Omni { .. }) => {}
            (
                Spec::QueryList(_),
                Engine::QueryOmni(apps),
                Stamp::QueryOmni {
                    generation: issued, ..
                },
            ) if issued == *generation && self.scope.config.engine() == Some("omni_search") => {
                apps.document(self.action(), source)?;
            }
            _ => return None,
        }
        Some((*generation, *ordinal))
    }

    fn document(&self, root: &RootWindow) -> Option<multi_launcher::commands::ExternalCommand> {
        if !root.omni_search_enabled() { return None; }
        let (generation, ordinal) = self.document_receipt()?;
        root.omni_search.authority(generation)?;
        checked_document(
            self.action(),
            ordinal,
            root.search_catalog.saved_actions(),
            &root.search_catalog.canonical_saved,
        )
    }

    pub(in crate::gpui_frontend) fn bookmark_command(&self) -> Option<&ExternalCommand> {
        let RowSource::Bookmark { command, .. } = self.row.source.as_ref()? else {
            return None;
        };
        (self.published_row()
            && self.scope.config.engine() == Some("bookmarks")
            && self.scope.config.click() == ClickBehavior::RunAction
            && matches!(self.publication.provider.engine, Engine::Bookmarks(_))
            && matches!(self.publication.stamp, Stamp::Bookmarks(_)))
        .then_some(command)
    }

    pub(super) fn todo_source(&self) -> Option<&super::super::todo_view::TodoSearchEntry> {
        let RowSource::Todo(entry) = self.row.source.as_ref()? else { return None; };
        (self.published_row()
            && self.scope.config.engine() == Some("todo")
            && self.scope.config.click() == ClickBehavior::RunAction
            && matches!(self.publication.provider.engine, Engine::Todos(..))
            && matches!(self.publication.stamp, Stamp::Todos(Some(_))))
            .then_some(entry)
    }

    pub(super) fn todo_navigation(&self) -> Option<multi_launcher::commands::TodoCommand> {
        if !matches!(self.row.source, Some(RowSource::TodoNavigation))
            || !self.published_row()
            || self.scope.config.engine() != Some("todo")
            || self.scope.config.click() != ClickBehavior::RunAction
            || !matches!(self.publication.provider.engine, Engine::Todos(..))
        { return None; }
        match multi_launcher::commands::parse_action(self.action()).ok()? {
            multi_launcher::commands::Command::Todo(command @ (multi_launcher::commands::TodoCommand::Dialog | multi_launcher::commands::TodoCommand::View)) => Some(command),
            _ => None,
        }
    }

    pub(in crate::gpui_frontend) fn note_source(&self) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        let RowSource::Note { version, note } = self.row.source.as_ref()? else {
            return None;
        };
        (self.published_row()
            && self.scope.config.engine() == Some("notes")
            && self.scope.config.click() == ClickBehavior::RunAction
            && matches!(self.publication.provider.engine, Engine::Notes { .. })
            && matches!(self.publication.stamp, Stamp::Notes(current, ..) if current == *version)
            && multi_launcher::plugins::note::note_version() == *version)
        .then(|| (*version, note.clone()))
    }

    pub(in crate::gpui_frontend) fn bookmark_handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        self.bookmark_command().is_some() && self.handoff_current(root, window)
    }

    pub(in crate::gpui_frontend) fn durable_bookmark(&self) -> bool {
        self.durable_bookmark_at(bookmarks::BOOKMARKS_FILE)
    }

    fn durable_bookmark_at(&self, store: &str) -> bool {
        let Some(RowSource::Bookmark { page, .. }) = &self.row.source else {
            return false;
        };
        self.bookmark_command().is_some()
            && self.layout_current()
            && DashboardLayout::reload(&self.scope.source.path(), &WidgetRegistry::with_defaults())
                .is_ok_and(|layout| self.scope.contains(&super::project(&layout)))
            && persisted_bookmarks_match(store, page)
            && self.layout_current()
    }

    pub(in crate::gpui_frontend) fn folder_command(&self) -> Option<&ExternalCommand> {
        let RowSource::Folder { command, .. } = self.row.source.as_ref()? else {
            return None;
        };
        (self.published_row()
            && self.scope.config.engine() == Some("folders")
            && self.scope.config.click() == ClickBehavior::RunAction
            && matches!(self.publication.provider.engine, Engine::Folders(_))
            && matches!(self.publication.stamp, Stamp::Folders(_)))
        .then_some(command)
    }

    // A viewer or Explorer can deactivate the launcher and retire the card's
    // pre-effect lease. Only an entered, successful association may use this
    // page witness to present its result. It never authorizes an effect.
    pub(super) fn document_handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        self.document(root).is_some() && self.handoff_current(root, window)
    }

    pub(in crate::gpui_frontend) fn folder_handoff_current(
        &self,
        root: &RootWindow,
        window: &Window,
    ) -> bool {
        self.folder_command().is_some() && self.handoff_current(root, window)
    }

    pub(super) fn handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.scope.source)
            && Provider::installed(root, &self.scope.config).stamp() == self.publication.stamp
            && (if let Spec::Home { provider, .. } = self.scope.config.as_ref() {
                !root.plugin_membership_uncertain && !root.pending_search_save.pending_for(provider)
                    && (root.dashboard_epoch == self.scope.epoch
                        || (!window.is_window_active() && root.dashboard_epoch == self.scope.epoch.wrapping_add(1)))
                    && self.layout_current()
            } else { root
                .dashboard_ui
                .pinned_results
                .cards
                .get(&self.scope.slot)
                .is_some_and(|card| {
                    self.handoff_page(card, root.dashboard_epoch, window.is_window_active())
                }) })
    }

    fn handoff_page(&self, card: &Card, epoch: u64, active: bool) -> bool {
        let current = self.authority.load(Ordering::Acquire);
        let same_session = if current {
            epoch == self.scope.epoch
        } else {
            !active && epoch == self.scope.epoch.wrapping_add(1)
        };
        same_session
            && self.published_row()
            && card.generation == self.scope.generation
            && card.config == self.scope.config
            && card
                .publication
                .as_ref()
                .is_some_and(|page| Arc::ptr_eq(page, &self.publication))
            && self.publication.provider.stamp() == self.publication.stamp
            && self.scope.live()
    }

    pub(in crate::gpui_frontend) fn durable_folder(&self) -> bool {
        self.durable_folder_at(folders::FOLDERS_FILE)
    }

    fn durable_folder_at(&self, store: &str) -> bool {
        let Some(RowSource::Folder { page, .. }) = &self.row.source else {
            return false;
        };
        self.folder_command().is_some()
            && self.layout_current()
            && DashboardLayout::reload(&self.scope.source.path(), &WidgetRegistry::with_defaults())
                .is_ok_and(|layout| self.scope.contains(&super::project(&layout)))
            && persisted_page_matches(store, page)
            && self.layout_current()
    }

    pub(super) fn durable_document(
        &self,
        expected: &[Action],
        command: &multi_launcher::commands::ExternalCommand,
    ) -> anyhow::Result<()> {
        self.durable_document_at(
            expected,
            command,
            crate::gpui_frontend::add_action::ACTIONS_FILE,
        )
    }

    fn durable_document_at(
        &self,
        expected: &[Action],
        command: &ExternalCommand,
        store: &str,
    ) -> anyhow::Result<()> {
        let layout =
            DashboardLayout::reload(&self.scope.source.path(), &WidgetRegistry::with_defaults())?;
        let saved = multi_launcher::actions::load_actions(store)?;
        anyhow::ensure!(
            self.document_receipt().is_some()
                && self.scope.contains(&super::project(&layout))
                && saved.as_slice() == expected
                && saved.contains(self.action())
                && external_launch::saved_document(self.action()).as_ref() == Some(command)
                && self.layout_current(),
            "Dashboard result changed."
        );
        Ok(())
    }
}

fn checked_document(
    action: &Action,
    ordinal: usize,
    visible_saved: &[Action],
    canonical: &[Action],
) -> Option<multi_launcher::commands::ExternalCommand> {
    if visible_saved.get(ordinal) != Some(action) || !canonical.contains(action) {
        return None;
    }
    external_launch::saved_document(action)
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn has_dashboard_pinned_results(&self) -> bool {
        self.dashboard_ui
            .pinned_results
            .cards
            .values()
            .any(|card| matches!(card.config.as_ref(), Spec::Pinned(_)))
    }

    fn issue_pinned_request(
        &mut self,
        scope: &Scope,
        provider: Provider,
        stamp: Stamp,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.dashboard_ui.pinned_results.cards.get_mut(&scope.slot) else {
            return;
        };
        if !card.due(stamp) {
            return;
        }
        // A manual click during the initial catalog build remains a request for this slot.
        if !scope.config.query().trim().is_empty()
            && provider.waiting_for_apps()
            && self.omni_search.current_authority().is_some()
        {
            return;
        }
        let ticket = Arc::new(Ticket {
            stamp,
            generation: scope.generation,
        });
        card.pending = Some(ticket.clone());
        card.retry = None;
        card.requested = false;
        let config = scope.config.clone();
        let work = cx.background_executor().spawn(async move {
            let mut scalar = None;
            let rows = provider.project(&config, folders::FOLDERS_FILE, bookmarks::BOOKMARKS_FILE, &mut scalar);
            (Publication {
                config,
                provider,
                stamp,
                rows,
            }, scalar)
        });
        let scope = scope.clone();
        cx.spawn(async move |root, cx| {
            let (publication, scalar) = work.await;
            let _ = root.update(cx, |root, cx| {
                let live = !root.restart_admission.is_fenced()
                    && Arc::ptr_eq(&root.dashboard_source, &scope.source)
                    && root.dashboard_epoch == scope.epoch
                    && root
                        .root_visibility
                        .request_revision
                        .load(Ordering::Acquire)
                        == scope.revision
                    && root.root_visibility.visible.load(Ordering::Acquire)
                    && root.dashboard_body_owned(cx)
                    && scope.live();
                let installed = Provider::installed(root, &scope.config).stamp();
                let Some(card) = root.dashboard_ui.pinned_results.cards.get_mut(&scope.slot) else {
                    return;
                };
                if !card
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
                {
                    return;
                }
                if !live {
                    card.retire();
                } else {
                    let prior = card.publication.clone();
                    let mut history = None;
                    if card.publish_refresh(&ticket, publication, installed, scalar, |value| history = Some(value))
                        && matches!(scope.config.as_ref(), Spec::QueryList(_))
                        && let Some(prior) = prior
                        && !prior.visible().is_empty()
                        && let Some(next) = card.publication.as_ref()
                        && !prior.same_jump_page(next)
                    {
                        root.dashboard_ui.pinned_commands.retire_query_list_rows(
                            &scope.slot,
                            prior.visible().iter().map(|row| row.key.as_str()),
                        );
                    }
                    if let Some(value) = history {
                        root.record_dashboard_calculation(value, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dashboard_query_results_tile(
        &mut self,
        slot: &Slot,
        config: &Spec,
        generation: u64,
        epoch: u64,
        revision: u64,
        jump: Option<DashboardJumpDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let provider = Provider::installed(self, config);
        let stamp = provider.stamp();
        let card = self
            .dashboard_ui
            .pinned_results
            .cards
            .entry(slot.identity.clone())
            .or_insert_with(|| Card::new(generation, config));
        card.apply_layout(generation, config, stamp);
        let scope = Scope {
            source: self.dashboard_source.clone(),
            slot: slot.identity.clone(),
            config: card.config.clone(),
            generation,
            epoch,
            revision,
        };
        let enabled = !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !self.external_launch.operation_pending()
            && !self.restart_admission.is_fenced();
        if self.dashboard_source.reduce_work_when_unfocused()
            && (!self.root_visibility.visible.load(Ordering::Acquire) || !window.is_window_active())
        {
            card.last = Instant::now();
        } else if enabled {
            self.issue_pinned_request(&scope, provider, stamp, cx);
        }
        let card = &self.dashboard_ui.pinned_results.cards[&slot.identity];
        let publication = card.publication.clone();
        let authority = card.authority.clone();
        let refresh_scope = scope.clone();
        let refresh = Button::new("pinned-results-refresh")
            .small()
            .label("Refresh")
            .tooltip(config.refresh_tooltip())
            .disabled(!enabled)
            .tab_stop(enabled)
            .on_click(cx.listener(move |root, _, window, cx| {
                if enabled
                    && !window.has_active_dialog(cx)
                    && !window.has_active_prompt()
                    && !root.external_launch.operation_pending()
                    && refresh_scope.current(root, window, cx)
                    && let Some(card) = root
                        .dashboard_ui
                        .pinned_results
                        .cards
                        .get_mut(&refresh_scope.slot)
                    && refresh_scope.mounted(card)
                {
                    card.requested = true;
                    cx.notify();
                }
            }));
        let refresh = if let Some(draft) = jump.clone().filter(|_| enabled) {
            self.dashboard_ui.pinned_commands.wrap_result(
                refresh,
                Target::Refresh(scope.clone()),
                draft,
                cx,
            ).0
        } else {
            refresh.into_any_element()
        };
        let mut body = div()
            .id("pinned-results")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .gap_y(px(appearance::current(cx).metrics.item_spacing_y));
        if let Spec::QueryList(list) = config {
            let caption =
                query_list::caption(list, stamp != Stamp::Disabled, stamp != Stamp::Unavailable);
            if stamp == Stamp::Disabled
                || stamp == Stamp::Unavailable
                || list.query.trim().is_empty()
                || publication
                    .as_ref()
                    .is_none_or(|page| page.rows.as_ref().map_or(true, Vec::is_empty))
            {
                return (
                    refresh,
                    body.child(Label::new(caption).id("query-list-caption"))
                        .into_any_element(),
                );
            }
        }
        if let Some(Err(error)) = publication.as_ref().map(|p| &p.rows) {
            body = body.child(
                Label::new(error.clone())
                    .id("pinned-results-error")
                    .text_color(gpui::rgb(0xe7b451)),
            );
        }
        let Some((publication, rows)) = publication.as_ref().and_then(|p| {
            p.rows
                .as_ref()
                .ok()
                .filter(|rows| !rows.is_empty())
                .map(|rows| (p, rows))
        }) else {
            return (
                refresh,
                body.child(
                    Label::new("No pinned results. Adjust the query in settings.")
                        .id("pinned-results-empty"),
                )
                .into_any_element(),
            );
        };
        for (index, row) in rows
            .iter()
            .take(config.visible_rows(rows.len()))
            .enumerate()
        {
            let origin = Origin {
                scope: scope.clone(),
                publication: publication.clone(),
                authority: authority.clone(),
                index,
                row: row.clone(),
            };
            let supported = origin.offered(enabled, stamp, || origin.document(self).is_some());
            let click = origin.clone();
            let button = match config {
                Spec::Pinned(_) => Button::new(("pinned-result", index)),
                Spec::QueryList(_) | Spec::Home { .. } => {
                    Button::new(SharedString::from(format!("query-list-result-{}", row.key)))
                }
            }
            .small()
            .h(px(28.))
            .when(matches!(config, Spec::Pinned(_)), |button| button.w_full())
            .label(row.action.label.clone())
            .accessibility_label(row.action.label.clone())
            .disabled(!supported)
            .tab_stop(supported)
            .on_click(cx.listener(move |root, _, window, cx| {
                if supported {
                    root.activate_pinned_result(click.clone(), window, cx);
                }
            }));
            let (button, badge) = if let Some(draft) = jump.clone().filter(|_| supported) {
                self.dashboard_ui.pinned_commands.wrap_result(
                    button,
                    Target::Row(origin),
                    draft,
                    cx,
                )
            } else {
                (button.into_any_element(), None)
            };
            body = if let Spec::QueryList(list) = config {
                body.child(query_list::result_row(list, index, &row.action, button, badge))
            } else {
                body.child(button)
            };
        }
        (refresh, body.into_any_element())
    }

    pub(super) fn open_pinned_todo(
        &mut self,
        origin: Origin,
        entry: super::super::todo_view::TodoSearchEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !origin.current(self, window, cx) || !entry.is_current(self) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let (owner, snapshot, id) = entry.pinned_parts();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_owner.edit_basis(&worker_snapshot, &id)
        });
        let host = window.window_handle();
        cx.spawn(async move |root, cx| {
            let basis = worker.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !origin.current(root, window, cx) || !entry.is_current(root) { return; }
                let Some(basis) = basis else { return; };
                let query_override = origin.home_todo_query();
                root.present_dashboard_todo_with_query(owner, snapshot, basis, permit,
                    move |root, require_epoch, _| {
                        entry.is_current(root)
                            && Arc::ptr_eq(&root.dashboard_source, &origin.scope.source)
                            && origin.scope.live()
                            && Provider::installed(root, &origin.scope.config).stamp() == origin.publication.stamp
                            && (!require_epoch || root.dashboard_epoch == origin.scope.epoch)
                            && if matches!(origin.scope.config.as_ref(), Spec::Home { .. }) {
                                !root.plugin_membership_uncertain
                                    && !root.pending_search_save.pending_for("todo")
                                    && (root.dashboard_epoch == origin.scope.epoch
                                        || (!require_epoch && root.dashboard_epoch == origin.scope.epoch.wrapping_add(1)))
                                    && origin.layout_current()
                            } else {
                                root.dashboard_ui.pinned_results.cards.get(&origin.scope.slot)
                                    .is_some_and(|card| origin.handoff_page(card, root.dashboard_epoch, require_epoch))
                            }
                    }, query_override, window, cx);
            });
        }).detach();
    }

    fn activate_pinned_result(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !origin.current(self, window, cx)
        {
            return;
        }
        match origin.scope.config.click() {
            ClickBehavior::RunAction => {
                if origin.date_studio() {
                    if !self.floating_workspace_host_is_current() || !window.is_window_active()
                        || window.has_active_prompt() || window.has_active_dialog(cx)
                        || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
                    let Some(_permit) = self.restart_admission.admit() else { return; };
                    self.claim_search_command_epoch();
                    self.open_date_studio(window, cx);
                } else if origin.query_convert_panel() {
                    if !self.floating_workspace_host_is_current() || !window.is_window_active()
                        || window.has_active_prompt() || window.has_active_dialog(cx)
                        || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
                    let Some(permit) = self.restart_admission.admit() else { return; };
                    let label = origin.action().label.clone();
                    self.open_convert_panel(window, cx);
                    let _ = self.apply_query_set_outcome(CommandOutcome::query(label), permit, window, cx);
                } else if let Some(text) = origin.static_copy_text().map(str::to_owned) {
                    let authority = origin.clone();
                    let query = origin.scope.config.query().to_owned();
                    self.start_dashboard_query_copy(origin.action().clone(), text, query, origin.clone(), Arc::new(move ||
                        authority.layout_current()), window, cx);
                } else if let Some(command) = origin.folder_command().cloned() {
                    self.start_dashboard_pinned_folder(command, origin, window, cx);
                } else if let Some(command) = origin.bookmark_command().cloned() {
                    self.start_dashboard_pinned_bookmark(command, origin, window, cx);
                } else if let Some(command) = origin.web_query_command().cloned() {
                    if let Some(web) = super::plugin_home::WebQueryOrigin::new(self, origin) {
                        self.start_dashboard_web_query(command, web, window, cx);
                    }
                } else if let Some(entry) = origin.todo_source().cloned() {
                    self.open_pinned_todo(origin, entry, window, cx);
                } else if let Some(command) = origin.todo_navigation() {
                    match command {
                        multi_launcher::commands::TodoCommand::Dialog => self.open_todo_list_view(window, cx),
                        multi_launcher::commands::TodoCommand::View => self.open_todo_view(window, cx),
                        _ => {}
                    }
                } else if let Some((version, note)) = origin.note_source() {
                    self.open_checked_note(
                        note.as_ref().clone(),
                        version,
                        super::super::note_editor::OpenOrigin::PinnedDashboard { source: origin },
                        window,
                        cx,
                    );
                } else if origin.calendar_source_current() {
                    self.open_pinned_calendar(origin, window, cx);
                } else if matches!(origin.row.source, Some(RowSource::QueryCalendar(_))) {
                    self.start_dashboard_calendar_query(origin, window, cx);
                } else if let Some(receipt) = origin.history_receipt() {
                    self.start_pinned_history_replay(receipt, origin, window, cx);
                } else if let Some(command) = origin.document(self) {
                    self.start_dashboard_document(
                        command,
                        DocumentOrigin::result(origin, self),
                        window,
                        cx,
                    );
                }
            }
            ClickBehavior::FillQuery => {
                let Some(permit) = self.restart_admission.admit() else {
                    return;
                };
                let outcome = fill_query(origin.action());
                if let Err(error) = self.apply_query_set_outcome(outcome, permit, window, cx) {
                    self.launcher_search_error = Some(error);
                    cx.notify();
                }
            }
        }
    }
}

fn fill_query(action: &Action) -> CommandOutcome {
    handle_query(
        &QueryCommand::Set {
            query: action.label.clone(),
            argument: None,
        },
        ActivationSource::Dashboard,
    )
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn home_todo_search_uses_exact_clicked_label_only_for_home() {
        let action = Action { label: "[ ] Parity Draft".into(), desc: "Todo".into(),
            action: "todo:edit:0".into(), args: None };
        let home = Spec::Home { plugin: Some("todo".into()), provider: "todo", query: "todo edit".into(), limit: 5 };
        assert_eq!(super::home_todo_query(&home, &action).as_deref(), Some("[ ] Parity Draft"));
        let other = Spec::QueryList(super::QueryListConfig::default());
        assert!(super::home_todo_query(&other, &action).is_none());
        let navigation = multi_launcher::plugins::todo::todo_view_action();
        assert_eq!(super::home_todo_query(&home, &navigation).as_deref(), Some("todo: view list"));
    }
    #[::core::prelude::v1::test]
    fn pinned_static_engines_publish_only_their_own_enabled_results() {
        use multi_launcher::dashboard::widgets::PinnedQueryResultsConfig;
        for (engine, query) in [
            (super::StaticEngine::TextCase, "case hello world"),
            (super::StaticEngine::UnitConvert, "conv 1 m to cm"),
            (super::StaticEngine::BaseConvert, "conv 1010 bin to hex"),
            (super::StaticEngine::Timestamp, "ts 1700000000"),
            (super::StaticEngine::DateArithmetic, "date 2026-10-05 + 30 days"),
            (super::StaticEngine::Emoji, "emoji thumbs"),
            (super::StaticEngine::AsciiArt, "ascii Parity"),
        ] {
            let config = PinnedQueryResultsConfig {
                engine: engine.name().into(),
                query: query.into(),
                ..Default::default()
            };
            let spec = Spec::Pinned(config.clone());
            let mut owner = provider();
            owner.engine = Engine::Static(engine);
            let rows = owner.query(&spec).unwrap();
            let mut expected = engine.search(query);
            expected.truncate(config.limit.max(1));
            assert!(!expected.is_empty());
            assert_eq!(rows.iter().map(|row| row.action.clone()).collect::<Vec<_>>(), expected);
            assert!(rows.iter().all(|row| matches!(row.source.as_ref(), Some(super::RowSource::StaticCopy(_)))));
            assert!(super::static_row_matches(&owner, &spec, 0, &rows[0]));
            for other in super::StaticEngine::ALL {
                if other != engine {
                    assert!(super::static_engine_copy(other, &rows[0].action).is_none(),
                        "{} must reject {}", other.name(), engine.name());
                }
            }

            let other = if engine == super::StaticEngine::TextCase { super::StaticEngine::UnitConvert }
                else { super::StaticEngine::TextCase };
            let wrong = Spec::Pinned(PinnedQueryResultsConfig { engine: other.name().into(), ..config });
            assert!(owner.query(&wrong).is_err());
            owner.enabled = false;
            assert!(owner.query(&spec).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn date_publications_retire_on_settings_change_across_all_cards() {
        let query = "date now".to_owned();
        for config in [
            Spec::Pinned(Config { engine: "date_arithmetic".into(), query: query.clone(), ..Default::default() }),
            Spec::QueryList(super::QueryListConfig { query: query.clone(), ..Default::default() }),
            Spec::Home { plugin: Some("date_arithmetic".into()), provider: "date_arithmetic", query: query.clone(), limit: 1 },
        ] {
            let settings = Arc::new(AtomicU64::new(12));
            let mut owner = provider();
            owner.engine = Engine::QueryStatic { primary: "date_arithmetic",
                engines: vec![super::StaticEngine::DateArithmetic], panel: false, settings: settings.clone(), revision: 12 };
            let issued = owner.stamp();
            let row = owner.query(&config).unwrap().remove(0);
            let Some(super::RowSource::QueryStaticCopy(super::StaticEngine::DateArithmetic, text)) = &row.source
                else { panic!("expected an issued date result") };
            assert_eq!(row.action.action, format!("clipboard:{text}"));
            settings.fetch_add(1, Ordering::AcqRel);
            assert_ne!(owner.stamp(), issued);
            assert_eq!(owner.stamp(), Stamp::Unavailable);
            assert!(owner.query(&config).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn date_diagnostics_and_studio_never_become_clipboard_actions() {
        let engine = super::StaticEngine::DateArithmetic;
        for query in ["date studio", "date 2026-02-30"] {
            let row = engine.search(query).remove(0);
            assert_eq!(super::static_engine_copy(engine, &row), None);
        }
        let mut row = engine.search("date now").remove(0);
        assert_eq!(super::static_engine_copy(engine, &row).as_deref(), row.action.strip_prefix("clipboard:"));
        row.args = Some("unexpected".into());
        assert_eq!(super::static_engine_copy(engine, &row), None);
        assert_eq!(super::query_static_stamp(&super::StaticEngine::ALL), 127);
    }

    #[::core::prelude::v1::test]
    fn timestamp_reprojection_rejects_a_changed_result() {
        use multi_launcher::dashboard::widgets::PinnedQueryResultsConfig;
        let mut owner = provider();
        owner.engine = Engine::Static(super::StaticEngine::Timestamp);
        let config = PinnedQueryResultsConfig { engine: "timestamp".into(), query: "ts 1700000000".into(), ..Default::default() };
        let original = Spec::Pinned(config.clone());
        let rows = owner.query(&original).unwrap();
        let changed = Spec::Pinned(PinnedQueryResultsConfig { query: "ts 1700000001".into(), ..config });
        assert!(super::static_row_matches(&owner, &original, 0, &rows[0]));
        assert!(!super::static_row_matches(&owner, &changed, 0, &rows[0]));
    }

    #[::core::prelude::v1::test]
    fn query_list_static_search_matches_stock_order_filters_and_independent_membership() {
        use super::{StaticEngine, QueryListConfig};
        use multi_launcher::plugin::{Plugin, search_filtered_plugins_with_origin};
        use multi_launcher::plugins::{asciiart::AsciiArtPlugin, base_convert::BaseConvertPlugin, convert_panel::ConvertPanelPlugin,
            emoji::EmojiPlugin, text_case::TextCasePlugin, timestamp::TimestampPlugin, unit_convert::UnitConvertPlugin};
        use std::collections::{HashMap, HashSet};
        let unit = UnitConvertPlugin;
        let base = BaseConvertPlugin;
        let panel_plugin = ConvertPanelPlugin;
        let case = TextCasePlugin;
        let timestamp = TimestampPlugin;
        let emoji = EmojiPlugin::default();
        let ascii = AsciiArtPlugin::default();
        let stock: [&dyn Plugin; 8] = [&multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin, &unit, &base, &case, &timestamp, &ascii, &emoji, &panel_plugin];
        let cases = ["conv 1010 bin to hex", "conv 1 m to cm", "case hello world", "conv 1010 bin to hex kind:base_convert",
            "ts 1700000000", "tsm 12345", "date 2026-10-05 + 30 days", "date studio", "emoji thumbs", "ascii Parity", "emoji thumbs kind:emoji"];
        for query in cases {
            for enabled in [None, Some(HashSet::from(["base_convert".to_owned()])), Some(HashSet::from(["unit_convert".to_owned()])), Some(HashSet::from(["convert_panel".to_owned()]))] {
                let caps = HashMap::from([("unit_convert".to_owned(), vec![])]);
                for capabilities in [None, Some(&caps)] {
                    let spec = Spec::QueryList(QueryListConfig { query: query.into(), count: 1, ..Default::default() });
                    let primary = spec.engine().unwrap();
                    let engines = super::query_static_engines(primary, |engine| {
                        enabled.as_ref().is_none_or(|set| set.contains(engine.name()))
                            && multi_launcher::settings::provider_search_capability_enabled(capabilities, engine.name())
                    });
                    let panel = primary == "unit_convert" && enabled.as_ref().is_none_or(|set| set.contains("convert_panel"))
                        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "convert_panel");
                    let expected = search_filtered_plugins_with_origin(stock, query, enabled.as_ref(), capabilities);
                    let epoch = Arc::new(AtomicU64::new(4));
                    let mut owner = provider();
                    owner.enabled = !engines.is_empty() || panel;
                    owner.engine = Engine::QueryStatic { primary: StaticEngine::from_name(primary).unwrap().name(),
                        engines, panel, settings: epoch.clone(), revision: 4 };
                    if !owner.enabled { assert!(expected.is_empty()); continue; }
                    let rows = owner.query(&spec).unwrap();
                    assert_eq!(rows.iter().map(|r| r.action.clone()).collect::<Vec<_>>(),
                        expected.iter().map(|(_, action)| action.clone()).collect::<Vec<_>>(), "{query}");
                    for (row, (name, _)) in rows.iter().zip(&expected) {
                        if let Some(super::RowSource::QueryStaticCopy(engine, _)) = &row.source {
                            assert_eq!(engine.name(), name);
                        }
                        if matches!(row.source, Some(super::RowSource::QueryConvertPanel)) { assert_eq!(name, "convert_panel"); }
                    }
                    assert_eq!(spec.visible_rows(rows.len()), rows.len().min(1));
                    if let Some(row) = rows.first() {
                        assert!(super::static_row_matches(&owner, &spec, 0, row));
                        epoch.fetch_add(1, Ordering::AcqRel);
                        assert_eq!(owner.stamp(), Stamp::Unavailable);
                        assert!(!super::static_row_matches(&owner, &spec, 0, row));
                    }
                }
            }
        }
        assert_eq!(super::query_static_engines("unit_convert", |_| true), [StaticEngine::UnitConvert, StaticEngine::BaseConvert]);
    }

    #[::core::prelude::v1::test]
    fn home_static_copy_uses_label_only_for_matching_provider_and_home() {
        let home = Spec::Home { plugin: Some("base_convert".into()), provider: "base_convert",
            query: "conv 1010 bin to hex".into(), limit: 5 };
        let action = super::StaticEngine::BaseConvert.search("conv 1010 bin to hex").remove(0);
        assert_eq!(super::dashboard_static_copy_label(&home, super::StaticEngine::BaseConvert, &action), Some("1010 bin = a hex"));
        assert!(super::dashboard_static_copy_label(&home, super::StaticEngine::Timestamp, &action).is_none());
        let list = Spec::QueryList(super::QueryListConfig { query: "conv 1010 bin to hex".into(), ..Default::default() });
        assert_eq!(super::dashboard_static_copy_label(&list, super::StaticEngine::BaseConvert, &action), Some("1010 bin = a hex"));
        let other = Spec::Pinned(multi_launcher::dashboard::widgets::PinnedQueryResultsConfig::default());
        assert!(super::dashboard_static_copy_label(&other, super::StaticEngine::BaseConvert, &action).is_none());
        let forged = Action { args: Some("changed".into()), ..action };
        assert!(super::dashboard_static_copy_label(&home, super::StaticEngine::BaseConvert, &forged).is_none());
    }

    #[test]
    fn pinned_static_copy_respects_click_mode() {
        use multi_launcher::dashboard::widgets::{ClickBehavior, PinnedQueryResultsConfig};
        let mut config = PinnedQueryResultsConfig { engine: "text_case".into(),
            query: "case Hello".into(), ..Default::default() };
        assert!(super::static_copy_allowed(&super::Spec::Pinned(config.clone())));
        config.click_behavior = ClickBehavior::FillQuery;
        assert!(!super::static_copy_allowed(&super::Spec::Pinned(config)));
        let action = super::Action { label: "Hello".into(), desc: "Case".into(),
            action: "clipboard:Hello".into(), args: None };
        let action = super::Action { desc: "Text Case-Title".into(), ..action };
        assert_eq!(super::static_engine_copy(super::StaticEngine::TextCase, &action).as_deref(), Some("Hello"));
        assert!(super::static_engine_copy(super::StaticEngine::TextCase, &super::Action { args: Some("changed".into()), ..action }).is_none());
    }
    #[test]
    fn plugin_home_scope_rejects_changed_configuration() {
        use multi_launcher::dashboard::widgets::{PluginHomeConfig, PluginHomeMode};
        let config = PluginHomeConfig { plugin: Some("notes".into()), mode: PluginHomeMode::Search,
            query_seed: Some("note list".into()), limit: 3 };
        let spec = super::Spec::Home { plugin: config.plugin.clone(), provider: "notes",
            query: "note list".into(), limit: 3 };
        let widget = |config| super::Widget::PluginHome { config, valid: true };
        assert!(spec.matches(&widget(config.clone())));
        let mut changed = config.clone();
        changed.limit = 2;
        assert!(!spec.matches(&widget(changed)));
        let mut changed = config.clone();
        changed.query_seed = Some("note search test".into());
        assert!(!spec.matches(&widget(changed)));
        let mut changed = config;
        changed.plugin = Some("folders".into());
        assert!(!spec.matches(&widget(changed)));
    }
    #[test]
    fn static_copy_accepts_only_exact_plain_clipboard_actions() {
        let mut action = super::Action { label: "Hello".into(), desc: "Timestamp".into(),
            action: "clipboard:Hello".into(), args: None };
        let copy = |action: &super::Action| super::static_engine_copy(super::StaticEngine::Timestamp, action);
        assert_eq!(copy(&action).as_deref(), Some("Hello"));
        action.args = Some("{}".into());
        assert!(copy(&action).is_none());
        action.args = None;
        action.action = "query:Hello".into();
        assert!(copy(&action).is_none());
        action.action = "clipboard:bad\0text".into();
        assert!(copy(&action).is_none());
    }
    use super::{
        Card, Engine, Provider, Publication, Spec, Stamp, Ticket, checked_document, fill_query,
        omni_search, query_set_outcome_text,
    };
    use multi_launcher::actions::Action;
    use multi_launcher::dashboard::widgets::{
        ClickBehavior, PinnedQueryResultsConfig as Config, RefreshMode,
    };
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::omni_search::{OmniAppCatalog, OmniSource};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    };
    use std::time::Duration;

    fn action(label: &str, kind: &str) -> Action {
        Action {
            label: label.into(),
            desc: kind.into(),
            action: format!(r"C:\Fixtures\{label}.txt"),
            args: None,
        }
    }

    fn provider() -> Provider {
        Provider {
            enabled: true,
            engine: Engine::Unavailable,
            watch: Arc::new(omni_search::AssociationWatch::default()),
            actions: Arc::new(AtomicU64::new(1)),
        }
    }

    fn calculator_provider(save_on_enter: bool, epoch: &Arc<AtomicU64>) -> Provider {
        Provider {
            engine: Engine::Calculator {
                settings: Some(serde_json::json!({ "save_on_enter": save_on_enter })),
                epoch: epoch.clone(),
                revision: epoch.load(Ordering::Acquire),
            },
            ..provider()
        }
    }

    #[test]
    fn calculator_refresh_records_once_only_after_acceptance_even_when_filtered() {
        use std::cell::Cell;
        for save in [false, true] {
            for spec in [
                Spec::Pinned(Config { engine: "calculator".into(), query: "=2+3 kind:folder".into(), ..Default::default() }),
                Spec::QueryList(super::QueryListConfig { query: "=2+3 kind:folder".into(), ..Default::default() }),
            ] {
                let epoch = Arc::new(AtomicU64::new(7));
                let owner = calculator_provider(save, &epoch);
                let stamp = owner.stamp();
                assert_ne!(stamp, calculator_provider(!save, &epoch).stamp());
                let mut card = Card::new(1, &spec);
                let ticket = Arc::new(Ticket { stamp, generation: 1 });
                card.pending = Some(ticket.clone());
                let config = card.config.clone();
                let refresh = |card: &mut Card, ticket: &Arc<Ticket>, append: &dyn Fn(super::DashboardScalar)| {
                    let mut scalar = None;
                    let rows = owner.project(&config, "", "", &mut scalar).unwrap();
                    assert!(rows.is_empty());
                    assert_eq!(scalar.as_ref().unwrap().result, "5");
                    let result = Publication { config: config.clone(), provider: owner.clone(), stamp, rows: Ok(rows) };
                    card.publish_refresh(ticket, result, owner.stamp(), scalar, append)
                };
                let records = Cell::new(0);
                let count = |_| records.set(records.get() + 1);
                let stale = Arc::new(Ticket { stamp, generation: 1 });
                assert!(!refresh(&mut card, &stale, &count));
                assert_eq!(records.get(), 0);
                assert!(refresh(&mut card, &ticket, &count));
                assert!(!refresh(&mut card, &ticket, &count));
                assert_eq!(records.get(), if save { 0 } else { 1 });
            }
        }
    }

    #[test]
    fn calculator_rows_bind_run_copy_and_fill_to_exact_settings_and_query() {
        use super::{Origin, Scope, SlotIdentity, Source};
        use crate::gpui_frontend::wake::HashWakeSignal;
        let dir = tempfile::tempdir().unwrap();
        let mut dashboard = multi_launcher::settings::DashboardSettings::default();
        dashboard.enabled = false;
        dashboard.config_path = Some(dir.path().join("dashboard.json").to_string_lossy().into_owned());
        let source = Arc::new(Source::start(dashboard, true, dir.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default())));
        let query = "= 7 + 5 !kind:folder";
        for spec in [
            Spec::Pinned(Config { engine: "calculator".into(), query: query.into(),
                click_behavior: ClickBehavior::FillQuery, ..Default::default() }),
            Spec::Pinned(Config { engine: "calculator".into(), query: query.into(),
                click_behavior: ClickBehavior::RunAction, ..Default::default() }),
            Spec::QueryList(super::QueryListConfig { query: query.into(), count: 1, ..Default::default() }),
        ] {
            let epoch = Arc::new(AtomicU64::new(3));
            let provider = calculator_provider(true, &epoch);
            let stamp = provider.stamp();
            let config = Arc::new(spec);
            let rows = provider.query(&config).unwrap();
            let row = rows[0].clone();
            let origin = Origin {
                scope: Scope {
                    source: source.clone(),
                    slot: SlotIdentity::Id { id: "calc".into(), widget: "query_list".into(), occurrence: 0 },
                    config: config.clone(), generation: 1, epoch: 1, revision: 1,
                },
                authority: Arc::new(super::AtomicBool::new(true)),
                index: 0, row,
                publication: Arc::new(Publication { config: config.clone(), provider: provider.clone(), stamp, rows: Ok(rows) }),
            };
            assert!(origin.offered(true, stamp, || false));
            assert_eq!(origin.action().label, "7 + 5 = 12");
            if config.click() == ClickBehavior::FillQuery {
                assert_eq!(query_set_outcome_text(&fill_query(origin.action())), Some("7 + 5 = 12"));
                assert!(origin.static_copy_text().is_none());
                assert!(origin.calculator_scalar().is_none());
            } else {
                assert_eq!(origin.static_copy_text(), Some("12"));
                assert_eq!(origin.dashboard_static_copy_query(), Some("7 + 5 = 12"));
                assert!(origin.calculator_query_matches(query));
                assert!(!origin.calculator_query_matches("= 7 + 5"));
                let mut stale = origin.clone();
                stale.index = 1;
                assert!(stale.calculator_scalar().is_none());
            }
            epoch.fetch_add(1, Ordering::AcqRel);
            assert_eq!(provider.stamp(), Stamp::Unavailable);
            assert!(!origin.offered(true, provider.stamp(), || false));
            assert!(origin.static_copy_text().is_none());
            assert!(provider.query(&config).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn query_list_web_results_match_stock_and_cannot_claim_saved_shortcuts() {
        use multi_launcher::plugin::search_filtered_plugins_with_origin;
        use super::search_providers::WebProvider;
        let providers = [
            WebProvider::from_name("web_search").unwrap(), WebProvider::from_name("reddit").unwrap(),
            WebProvider::from_name("runescape_search").unwrap(), WebProvider::from_name("weather").unwrap(),
            WebProvider::from_name("wikipedia").unwrap(), WebProvider::from_name("youtube").unwrap(),
        ];
        for query in ["g 東京 café", "red café", "rs café", "osrs café", "weather 東京", "wiki café", "yt café"] {
            let Some(super::query_list::Route::Web(web)) = super::query_list::route(query) else { panic!("missing web"); };
            let config = super::QueryListConfig { query: query.into(), count: 1, ..Default::default() };
            let spec = super::Spec::QueryList(config.clone());
            let mut owner = provider();
            owner.engine = Engine::QueryWeb(web);
            let expected = search_filtered_plugins_with_origin(providers.iter().map(|provider| provider.plugin()), query, None, None);
            let rows = owner.query(&spec).unwrap();
            assert_eq!(rows.iter().map(|row| (web.plugin().name().to_owned(), row.action.clone())).collect::<Vec<_>>(), expected);
            assert!(matches!(rows[0].source, Some(super::RowSource::QueryWeb { provider, .. }) if provider == web));
            assert!(super::query_web_source(web, &config, 0, &rows[0].action).is_some());
            assert!(super::query_web_source(web, &super::QueryListConfig { count: 0, ..config.clone() }, 0, &rows[0].action).is_none());
            assert!(super::query_web_source(web, &config, 1, &rows[0].action).is_none());
            let mut forged = rows[0].action.clone();
            forged.args = Some("unexpected".into());
            assert!(super::query_web_source(web, &config, 0, &forged).is_none());
            let saved = super::QueryListConfig { query: "o list".into(), ..config.clone() };
            assert!(super::external_launch::saved_url(&rows[0].action).is_some());
            assert!(super::query_web_source(web, &saved, 0, &rows[0].action).is_none());
            let excluded = super::QueryListConfig { query: format!("{query} kind:clipboard"), ..config };
            assert!(super::query_web_source(web, &excluded, 0, &rows[0].action).is_none());
            assert!(owner.query(&super::Spec::Pinned(Config::default())).is_err());
        }
    }

    #[test]
    fn calendar_membership_epoch_retires_old_publication_after_reenable() {
        let epoch = Arc::new(AtomicU64::new(0));
        let mut old = provider();
        old.engine = Engine::Calendar(epoch.clone(), 0);
        assert!(matches!(old.stamp(), Stamp::Calendar(_)));
        epoch.fetch_add(1, Ordering::AcqRel);
        assert_eq!(old.stamp(), Stamp::Unavailable);
        let mut fresh = provider();
        fresh.engine = Engine::Calendar(epoch, 1);
        assert!(matches!(fresh.stamp(), Stamp::Calendar(_)));
        assert_eq!(old.stamp(), Stamp::Unavailable);
    }

    #[test]
    fn calendar_rows_preserve_stock_intents_and_only_open_is_executable() {
        let mut provider = provider();
        provider.engine = Engine::Calendar(Arc::new(AtomicU64::new(0)), 0);
        let mut config = multi_launcher::dashboard::widgets::PinnedQueryResultsConfig {
            engine: "calendar".into(),
            query: "cal".into(),
            ..Default::default()
        };
        let rows = provider.query(&Spec::Pinned(config.clone())).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action.action, "calendar:open");
        assert!(matches!(rows[0].source, Some(super::RowSource::CalendarOpen)));
        config.query = "cal add tomorrow all-day Test".into();
        let rows = provider.query(&Spec::Pinned(config.clone())).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].action.action.starts_with("calendar:add:"));
        assert!(rows[0].source.is_none());
        provider.enabled = false;
        assert_eq!(provider.stamp(), Stamp::Disabled);
        assert!(provider.query(&Spec::Pinned(config)).is_err());
    }

    #[test]
    fn query_list_todo_edit_uses_the_checked_snapshot_and_retires_on_membership_change() {
        use super::{QueryListConfig, RowSource};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::todo::{CheckedTodoOwner, TODO_FILE};

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(TODO_FILE), r#"[
            {"id":"review","text":"Review package","done":false},
            {"id":"other","text":"Other work","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot = Arc::new(Mutex::new(Some(Ok(owner.clone()))));
        let membership = Arc::new(AtomicU64::new(3));
        let provider = Provider {
            engine: Engine::Todos(slot, membership.clone(), 3),
            ..provider()
        };
        let spec = |query: &str| Spec::QueryList(QueryListConfig {
            query: query.into(), count: 1, ..Default::default()
        });
        let rows = provider.query(&spec("Todo edit Review kind:todo")).unwrap();
        assert_eq!(rows.len(), 1);
        let Some(RowSource::Todo(entry)) = &rows[0].source else { panic!("missing checked Todo") };
        let (actual_owner, snapshot, id) = entry.pinned_parts();
        assert!(Arc::ptr_eq(&owner, &actual_owner));
        assert!(Arc::ptr_eq(&owner.snapshot(), &snapshot));
        assert_eq!(id, "review");
        let home = |query: &str| Spec::Home { plugin: Some("todo".into()), provider: "todo", query: query.into(), limit: 1 };
        let home_rows = provider.query(&home("Todo edit Review kind:todo")).unwrap();
        assert_eq!(home_rows.len(), 1);
        let Some(RowSource::Todo(home_entry)) = &home_rows[0].source else { panic!("missing checked Home Todo") };
        assert_eq!(home_entry, entry);
        let navigation = provider.query(&home("todo view")).unwrap();
        assert_eq!(navigation.len(), 1);
        assert!(matches!(navigation[0].source, Some(RowSource::TodoNavigation)));
        assert!(provider.query(&spec("todo rm 0")).is_err());
        membership.fetch_add(1, Ordering::AcqRel);
        assert_eq!(provider.stamp(), Stamp::Unavailable);
        assert!(provider.query(&spec("todo edit Review")).is_err());
        assert!(provider.query(&home("todo edit Review")).is_err());
        owner.shutdown();
    }

    #[test]
    fn query_list_calendar_search_requires_exact_visible_row_and_live_isolated_snapshot() {
        use super::{Apps, CalendarCommand, Origin, QueryListConfig, Scope, SlotIdentity, Source};
        use crate::gpui_frontend::wake::HashWakeSignal;
        use multi_launcher::commands::{QueryPolicy, ResultsPolicy};
        use multi_launcher::plugins::calendar::CheckedCalendarOwner;
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let calendar = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let omni = Arc::new(omni_search::Provider::new(
            None, None, Arc::new(Mutex::new(None)), Arc::new(Default::default()),
        ));
        let mut settings = omni.settings();
        settings.include_apps = false;
        assert!(omni.apply_categories(settings.clone()));
        let apps = Apps {
            owner: omni.clone(),
            generation: 7,
            authority: Arc::new(super::AtomicBool::new(true)),
            visible: Arc::new(Vec::new()),
            saved_count: 0,
            canonical: Arc::from([]),
        };
        let provider = Provider { engine: Engine::QueryOmni(apps.clone()), ..provider() };
        assert_eq!(provider.stamp(), Stamp::Unavailable);
        let slot = Arc::new(Mutex::new(Some(Ok(calendar.clone()))));
        omni.attach_calendar(slot.clone());
        assert!(!provider.waiting_for_apps());
        omni.search("o launcher");
        let search = omni.projection("o launcher").unwrap();
        let spec = |query: &str| Spec::QueryList(QueryListConfig {
            query: query.into(), count: 1, ..Default::default()
        });
        assert!(provider.query(&spec("o list")).unwrap().is_empty(), "no Open or Upcoming");
        assert!(provider.query(&spec("o list MuxUnknown kind:muxdoc")).unwrap().is_empty());
        let config = Arc::new(spec("o list MuxUnknown"));
        let rows = provider.query(&config).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action.action, "calendar:search:MuxUnknown");
        assert!(Arc::ptr_eq(&search, &omni.projection("o launcher").unwrap()));
        let mut dashboard = multi_launcher::settings::DashboardSettings::default();
        dashboard.enabled = false;
        dashboard.config_path = Some(dir.path().join("dashboard.json").to_string_lossy().into_owned());
        let source = Arc::new(Source::start(dashboard, true, dir.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default())));
        let stamp = provider.stamp();
        let mut origin = Origin {
            scope: Scope {
                source: source.clone(),
                slot: SlotIdentity::Id { id: "list".into(), widget: "query_list".into(), occurrence: 0 },
                config: config.clone(), generation: 1, epoch: 1, revision: 1,
            },
            authority: Arc::new(super::AtomicBool::new(true)),
            index: 0,
            row: rows[0].clone(),
            publication: Arc::new(Publication {
                config: config.clone(), provider: provider.clone(), stamp, rows: Ok(rows),
            }),
        };
        assert!(origin.offered(true, stamp, || false));
        assert!(!origin.offered(true, Stamp::Disabled, || false));
        let Some((_, CalendarCommand::Search { input })) = origin.query_calendar() else {
            panic!("fresh calendar search receipt");
        };
        let outcome = multi_launcher::commands::handlers::calendar_search_outcome(&[], &input, true);
        assert_eq!(outcome.query, QueryPolicy::Set("cal find MuxUnknown".into()));
        assert!(matches!(outcome.results, ResultsPolicy::Replace(rows) if rows.is_empty()));
        let original = origin.row.clone();
        origin.row = provider.query(&config).unwrap()[0].clone();
        assert!(!origin.offered(true, stamp, || false), "equivalent row from a new publication");
        origin.row = original;
        origin.index = 1;
        assert!(origin.query_calendar().is_none());
        origin.index = 0;
        *slot.lock().unwrap() = None;
        assert!(origin.query_calendar().is_none());
        *slot.lock().unwrap() = Some(Ok(calendar.clone()));
        std::fs::create_dir_all(dir.path().join("calendar")).unwrap();
        std::fs::write(dir.path().join("calendar/events.json"), b"[]").unwrap();
        calendar.refresh().unwrap();
        assert_ne!(provider.stamp(), stamp);
        assert!(origin.query_calendar().is_none());
        settings.include_calendar = false;
        assert!(omni.apply_categories(settings));
        assert_eq!(provider.stamp(), Stamp::Unavailable);
        assert!(provider.query(&config).is_err());
        source.shutdown();
        calendar.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn query_list_apps_filter_before_count_and_require_the_live_saved_prefix() {
        use super::{Apps, QueryListConfig};
        let omni = Arc::new(omni_search::Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(Default::default()),
        ));
        let first = Action {
            args: Some("  ".into()),
            ..action("Alpha Café", "muxdoc")
        };
        let second = action("Beta", "muxdoc");
        let visible_arguments = Action { args: Some("--no".into()), ..action("arguments", "muxdoc") };
        let visible = Arc::new(vec![
            Action {
                action: r"C:\Fixtures\program.exe".into(),
                ..action("program", "muxdoc")
            },
            Action {
                action: "https://example.invalid".into(),
                ..action("URL", "muxdoc")
            },
            visible_arguments.clone(),
            action("excluded", "other"),
            first.clone(),
            second.clone(),
            action("indexed", "muxdoc"),
        ]);
        let apps = Apps {
            owner: omni.clone(),
            generation: 31,
            authority: Arc::new(super::AtomicBool::new(true)),
            visible: visible.clone(),
            saved_count: 6,
            canonical: Arc::from(&visible[..6]),
        };
        let provider = Provider {
            engine: Engine::QueryOmni(apps.clone()),
            ..provider()
        };
        let config = Spec::QueryList(QueryListConfig {
            query: "O LIST kind:muxdoc".into(),
            count: 1,
            refresh_mode: RefreshMode::Manual,
            ..Default::default()
        });
        let mut card = Card::new(1, &config);
        assert!(!card.due(provider.stamp()));
        card.requested = true;
        assert!(provider.waiting_for_apps());
        omni.install(Some(Arc::new(
            OmniAppCatalog::build(visible, 31, || true).unwrap(),
        )));
        assert!(!provider.waiting_for_apps());
        let stamp = provider.stamp();
        assert!(card.due(stamp));
        omni.search("o list Beta");
        let search = omni.projection("o list Beta").unwrap();
        let rows = provider.query(&config).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].action, visible_arguments);
        assert_eq!(rows[1].action, first);
        assert_eq!(rows[2].action, second);
        assert_eq!(config.visible_rows(rows.len()), 1);
        assert_eq!(
            rows[1].source,
            Some(super::RowSource::Omni(OmniSource::App {
                generation: 31,
                ordinal: 4
            }))
        );
        assert_eq!(rows[0].source, Some(super::RowSource::Omni(OmniSource::App { generation: 31, ordinal: 2 })));
        assert_eq!(apps.document(&visible_arguments, &OmniSource::App { generation: 31, ordinal: 2 }).unwrap().args.as_deref(), Some("--no"));
        assert!(apps.document(&action("indexed", "muxdoc"), &OmniSource::App { generation: 31, ordinal: 6 }).is_none());
        assert!(Arc::ptr_eq(
            &search,
            &omni.projection("o list Beta").unwrap()
        ));
        assert!(apps.document(&first, &OmniSource::Folder).is_none());
        assert!(
            apps.document(
                &first,
                &OmniSource::App {
                    generation: 30,
                    ordinal: 4
                }
            )
            .is_none()
        );
        assert!(provider.query(&Spec::Pinned(Config::default())).is_err());
        let mut settings = omni.settings();
        settings.include_apps = false;
        assert!(omni.apply_categories(settings.clone()));
        assert_eq!(provider.stamp(), Stamp::Unavailable);
        assert!(provider.query(&config).is_err());
        settings.include_apps = true;
        assert!(omni.apply_categories(settings));
        assert_ne!(provider.stamp(), stamp);
        apps.authority.store(false, Ordering::Release);
        assert_eq!(provider.stamp(), Stamp::Unavailable);
        assert!(provider.query(&config).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn os_deactivation_preserves_only_the_issued_document_page_and_never_reauthorizes_run() {
        check_document_receipts(true);
    }

    #[cfg(windows)]
    #[test]
    fn query_list_document_rechecks_exact_visible_publication_and_persisted_inputs() {
        check_document_receipts(false);
    }

    #[cfg(windows)]
    fn check_document_receipts(handoff: bool) {
        use super::{Apps, Origin, Scope, Source};
        use crate::gpui_frontend::wake::HashWakeSignal;
        let directory = tempfile::tempdir().unwrap();
        let layout = directory.path().join("dashboard.json");
        let store = directory.path().join("actions.json");
        let store = store.to_str().unwrap();
        let write_layout = |query: &str| {
            let data = serde_json::json!({
                "slots": [
                    {"id":"list","widget":"query_list","row":0,"col":0,"settings":{"query":query,"count":1}},
                    {"id":"pin","widget":"pinned_query_results","row":0,"col":1,"settings":{"query":query,"limit":1}}
                ]
            });
            std::fs::write(&layout, data.to_string()).unwrap()
        };
        write_layout("o list");
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(layout.to_str().unwrap().into());
        let source = Arc::new(Source::start(
            settings,
            true,
            directory.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default()),
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = source.snapshot() {
                break snapshot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Dashboard worker did not publish"
            );
            std::thread::yield_now();
        };
        let slot = &snapshot.slots[0];
        let spec = Spec::from_widget(&slot.widget).unwrap();
        let mut card = Card::new(snapshot.generation, &spec);
        let visible = Arc::new(vec![action("Alpha", "muxdoc"), action("Beta", "muxdoc")]);
        let canonical = visible.as_slice();
        let write_actions =
            || std::fs::write(store, serde_json::to_vec(canonical).unwrap()).unwrap();
        write_actions();
        let owner = Arc::new(omni_search::Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(Default::default()),
        ));
        owner.install(Some(Arc::new(
            OmniAppCatalog::build(visible.clone(), 31, || true).unwrap(),
        )));
        let provider = Provider {
            engine: Engine::QueryOmni(Apps {
                owner: owner.clone(),
                generation: 31,
                authority: Arc::new(super::AtomicBool::new(true)),
                visible: visible.clone(),
                saved_count: canonical.len(),
                canonical: Arc::from(canonical),
            }),
            ..provider()
        };
        let rows = provider.query(&spec).unwrap();
        let row = rows[0].clone();
        let hidden = rows[1].clone();
        let origin = Origin {
            scope: Scope {
                source,
                slot: slot.identity.clone(),
                config: card.config.clone(),
                generation: snapshot.generation,
                epoch: 1,
                revision: 1,
            },
            publication: Arc::new(Publication {
                config: card.config.clone(),
                provider: provider.clone(),
                stamp: provider.stamp(),
                rows: Ok(rows),
            }),
            authority: card.authority.clone(),
            index: 0,
            row,
        };
        assert_eq!(origin.document_receipt(), Some((31, 0)));
        assert!(origin.folder_command().is_none());
        let stamp = origin.publication.stamp;
        assert!(origin.offered(true, stamp, || origin.document_receipt().is_some()));
        assert!(!origin.offered(false, stamp, || true));
        assert!(!origin.offered(true, Stamp::Disabled, || true));
        assert!(!origin.offered(true, stamp, || false));
        let mut replaced = origin.clone();
        replaced.row = hidden;
        assert_eq!(replaced.document_receipt(), None);
        replaced.index = 1;
        assert_eq!(
            replaced.document_receipt(),
            None,
            "Count excludes this valid app row"
        );
        assert!(!replaced.offered(true, stamp, || true));
        let command = super::external_launch::saved_document(origin.action()).unwrap();
        let check = || {
            origin
                .durable_document_at(canonical, &command, store)
                .is_ok()
        };
        assert!(check());
        if !handoff {
            std::fs::write(store, serde_json::to_vec(&canonical[..1]).unwrap()).unwrap();
            assert!(!check());
            write_actions();
            assert!(check());
            write_layout("f list");
            assert!(!check());
            return;
        }

        let pin = &snapshot.slots[1];
        let pin_spec = Spec::from_widget(&pin.widget).unwrap();
        let mut pin_card = Card::new(snapshot.generation, &pin_spec);
        let full_omni = Provider {
            engine: Engine::Omni(owner),
            ..provider.clone()
        };
        let pin_rows = full_omni.query(&pin_spec).unwrap();
        let pinned = Origin {
            scope: Scope {
                slot: pin.identity.clone(),
                config: pin_card.config.clone(),
                ..origin.scope.clone()
            },
            row: pin_rows[0].clone(),
            publication: Arc::new(Publication {
                config: pin_card.config.clone(),
                stamp: full_omni.stamp(),
                provider: full_omni,
                rows: Ok(pin_rows),
            }),
            authority: pin_card.authority.clone(),
            index: 0,
        };
        assert_eq!(pinned.document_receipt(), Some((31, 0)));
        assert!(
            pinned
                .durable_document_at(canonical, &command, store)
                .is_ok()
        );
        for (issued, mounted) in [(&origin, &mut card), (&pinned, &mut pin_card)] {
            mounted.publication = Some(issued.publication.clone());
            assert!(issued.handoff_page(mounted, 1, true));
            mounted.retire();
            assert!(!issued.layout_current());
            assert!(
                issued
                    .durable_document_at(canonical, &command, store)
                    .is_err()
            );
            assert!(issued.handoff_page(mounted, 2, false));
            assert!(!issued.handoff_page(mounted, 2, true));
            assert!(!issued.handoff_page(mounted, 3, false));
            mounted.publication = None;
            assert!(!issued.handoff_page(mounted, 2, false));
            mounted.publication = Some(issued.publication.clone());
        }
        assert!(!origin.handoff_page(&pin_card, 2, false));
        assert!(!replaced.handoff_page(&card, 2, false));
        provider.actions.fetch_add(1, Ordering::AcqRel);
        assert!(!origin.handoff_page(&card, 2, false));
        assert!(!pinned.handoff_page(&pin_card, 2, false));
    }

    #[test]
    fn independent_cards_use_installed_omni_without_stealing_search_projection() {
        let omni = Arc::new(omni_search::Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(Default::default()),
        ));
        let first = action("MuxPinnedWitness First", "different");
        let second = action("MuxPinnedWitness Document", "muxfixture");
        let rows = Arc::new(vec![first.clone(), second.clone()]);
        omni.install(Some(Arc::new(
            OmniAppCatalog::build(rows, 31, || true).unwrap(),
        )));
        omni.search("o list First");
        let search = omni.projection("o list First").unwrap();
        let provider = Provider {
            engine: Engine::Omni(omni.clone()),
            ..provider()
        };
        let stamp = provider.stamp();
        let config = Config {
            query: " o list MuxPinnedWitness kind:muxfixture ".into(),
            limit: 1,
            ..Config::default()
        };
        let filtered = provider.query(&Spec::Pinned(config.clone())).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].action, second);
        assert_eq!(
            filtered[0].source,
            Some(super::RowSource::Omni(OmniSource::App {
                generation: 31,
                ordinal: 1
            }))
        );
        let other = provider.query(&Spec::Pinned(Config::default())).unwrap();
        assert!(other.iter().any(|row| row.action == first));
        assert_eq!(filtered[0].action, second);
        assert!(Arc::ptr_eq(
            &search,
            &omni.projection("o list First").unwrap()
        ));
        assert!(omni.projection("o list MuxPinnedWitness").is_none());
        omni.install(None);
        assert_ne!(provider.stamp(), stamp);
    }

    #[test]
    fn manual_demand_consumes_only_its_ticket_once_and_rejects_retired_layout() {
        let config = Config {
            manual_refresh_only: true,
            ..Config::default()
        };
        let mut card = Card::new(7, &Spec::Pinned(config.clone()));
        let stamp = Stamp::Unavailable;
        assert!(!card.due(stamp));
        card.requested = true;
        assert!(card.due(stamp));
        let own = Arc::new(Ticket {
            generation: 7,
            stamp,
        });
        let other = Arc::new(Ticket {
            generation: 7,
            stamp,
        });
        card.pending = Some(own.clone());
        card.requested = false;
        let issued = card.config.clone();
        let result = || Publication {
            config: issued.clone(),
            provider: provider(),
            stamp,
            rows: Ok(Vec::new()),
        };
        assert!(!card.publish(&other, result(), stamp));
        assert!(card.publish(&own, result(), stamp));
        assert!(!card.publish(&own, result(), stamp));
        assert!(!card.due(Stamp::Folders(1)));
        let old = card.authority.clone();
        card.pending = Some(other.clone());
        card.retire();
        assert!(!old.load(Ordering::Acquire));
        assert!(!card.publish(&other, result(), stamp));
        assert!(card.due(stamp));
        let mut throttled = config;
        throttled.refresh_mode = RefreshMode::Throttled;
        assert_eq!(
            throttled.refresh_wait(Duration::from_secs(1), true),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            throttled.refresh_wait(Duration::from_secs(5), true),
            Some(Duration::ZERO)
        );
        assert_eq!(
            throttled.refresh_wait(Duration::from_secs(5), false),
            Some(Duration::from_secs(40))
        );
    }

    #[test]
    fn manual_reuse_and_live_membership_gate_do_not_cross_demands() {
        let config = Config {
            refresh_mode: RefreshMode::Manual,
            ..Config::default()
        };
        let mut card = Card::new(1, &Spec::Pinned(config.clone()));
        let stamp = Stamp::Unavailable;
        card.apply_layout(2, &Spec::Pinned(config.clone()), stamp);
        assert!(!card.due(stamp));
        let changed = Config {
            query: "o list changed".into(),
            ..config
        };
        card.apply_layout(3, &Spec::Pinned(changed.clone()), stamp);
        assert!(card.due(stamp));
        assert!(!Card::new(3, &Spec::Pinned(changed.clone())).due(stamp));

        let ticket = Arc::new(Ticket {
            generation: 3,
            stamp,
        });
        card.pending = Some(ticket.clone());
        card.requested = false;
        let old = Publication {
            config: card.config.clone(),
            provider: provider(),
            stamp,
            rows: Ok(Vec::new()),
        };
        assert!(!card.publish(&ticket, old, Stamp::Disabled));
        assert!(card.pending.is_none() && card.publication.is_none());
        assert!(!card.due(stamp) && !card.due(Stamp::Disabled));

        card.pending = Some(ticket);
        card.retire();
        assert!(card.due(stamp));
        card.apply_layout(4, &Spec::Pinned(changed.clone()), Stamp::Disabled);
        assert!(!card.due(Stamp::Disabled) && !card.due(stamp));
    }

    #[test]
    fn query_list_heartbeat_only_shortens_for_an_eligible_clock() {
        use super::{Instant, QueryListConfig, SlotIdentity, UiState};
        let mut state = UiState::default();
        let slot = SlotIdentity::Id {
            id: "test".into(),
            widget: "query_list".into(),
            occurrence: 0,
        };
        let now = Instant::now();
        let ordinary = Duration::from_secs(1);
        assert_eq!(state.heartbeat(true, now), ordinary);
        let spec = Spec::QueryList(QueryListConfig {
            refresh_ms: 1,
            query: "f list".into(),
            ..Default::default()
        });
        let mut card = Card::new(1, &spec);
        card.last = now;
        state.cards.insert(slot.clone(), card);
        assert_eq!(state.heartbeat(false, now), ordinary);
        assert_eq!(state.heartbeat(true, now), Duration::from_millis(250));
        assert_eq!(
            state.heartbeat(true, now + Duration::from_millis(150)),
            Duration::from_millis(100)
        );
        assert!(state.heartbeat(true, now + ordinary) >= Duration::from_millis(250));
        state.cards.get_mut(&slot).unwrap().pending = Some(Arc::new(Ticket {
            stamp: Stamp::Unavailable,
            generation: 1,
        }));
        assert_eq!(state.heartbeat(true, now), ordinary);
        let manual = Spec::QueryList(QueryListConfig {
            refresh_mode: RefreshMode::Manual,
            ..Default::default()
        });
        state.cards.insert(slot.clone(), Card::new(1, &manual));
        assert_eq!(state.heartbeat(true, now), ordinary);
        state
            .cards
            .insert(slot, Card::new(1, &Spec::Pinned(Config::default())));
        assert_eq!(state.heartbeat(true, now), ordinary);
    }

    #[test]
    fn query_list_cards_keep_demand_publications_and_retirement_independent() {
        use super::QueryListConfig;
        let spec = Spec::QueryList(QueryListConfig {
            query: "f list alpha".into(),
            refresh_mode: RefreshMode::Manual,
            count: 0,
            ..Default::default()
        });
        assert_eq!(spec.visible_rows(2), 0);
        assert_eq!(spec.click(), ClickBehavior::RunAction);
        let stamp = Stamp::Unavailable;
        let mut first = Card::new(2, &spec);
        let mut other = Card::new(2, &spec);
        assert!(!first.due(stamp));
        first.requested = true;
        assert!(first.due(stamp) && !other.due(stamp));
        let request = || {
            Arc::new(Ticket {
                stamp,
                generation: 2,
            })
        };
        let ticket = request();
        first.pending = Some(ticket.clone());
        first.requested = false;
        other.pending = Some(request());
        let result = |config| Publication {
            config,
            provider: provider(),
            stamp,
            rows: Ok(Vec::new()),
        };
        assert!(!other.publish(&ticket, result(first.config.clone()), stamp));
        assert!(other.pending.is_some());
        assert!(!first.publish(&ticket, result(other.config.clone()), stamp));
        first.pending = Some(ticket.clone());
        assert!(first.publish(&ticket, result(first.config.clone()), stamp));
        assert!(!first.due(stamp));
        let authority = first.authority.clone();
        let changed = Spec::QueryList(QueryListConfig {
            query: "f list beta".into(),
            manual_refresh_only: true,
            ..Default::default()
        });
        first.apply_layout(3, &changed, stamp);
        assert!(!authority.load(Ordering::Acquire));
        assert!(first.due(stamp) && first.publication.is_none());
        assert!(!first.publish(&ticket, result(first.config.clone()), stamp));
        assert_eq!(changed.visible_rows(20), 6);
        assert!(!Card::new(3, &changed).due(stamp));
        let old = other.pending.clone().unwrap();
        other.retire();
        assert!(!other.publish(&old, result(other.config.clone()), stamp));
        assert!(other.due(stamp));
    }

    #[test]
    fn filter_limit_diagnostic_precedence_and_literal_fill_are_stock() {
        let mut config = Config::default();
        assert_eq!(config.engine, "omni_search");
        assert_eq!(config.query, "o list");
        assert_eq!(config.limit, 6);
        assert_eq!(config.click_behavior, ClickBehavior::RunAction);
        config.engine = " folders ".into();
        config.query = "f list chosen kind:folder".into();
        config.limit = 0;
        let label = "  literal query:do not execute  ";
        let (rows, receipt) = config
            .query_results(true, |id, query| {
                assert_eq!((id, query), ("folders", "f list chosen"));
                Ok((
                    vec![
                        action("omit", "other"),
                        action(label, "folder"),
                        action("later", "folder"),
                    ],
                    17,
                ))
            })
            .unwrap();
        assert_eq!(receipt, 17);
        assert_eq!(rows.len(), 1);
        let outcome = fill_query(&rows[0]);
        assert_eq!(query_set_outcome_text(&outcome), Some(label));
        assert!(outcome.activate_first_result.is_none());
        let disabled = Provider {
            enabled: false,
            ..provider()
        };
        assert_eq!(
            disabled.query(&Spec::Pinned(config.clone())).err().unwrap(),
            "Engine 'folders' is disabled in plugin settings."
        );
        assert_eq!(
            provider()
                .query(&Spec::Pinned(config.clone()))
                .err()
                .unwrap(),
            "plugin unavailable"
        );
        config.query.clear();
        assert_eq!(
            disabled.query(&Spec::Pinned(config.clone())).err().unwrap(),
            "Set a query in the widget settings."
        );
    }

    #[test]
    fn folder_run_distinguishes_fallback_rows_from_explicitly_persisted_defaults() {
        use super::{folders, persisted_page_matches};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.json");
        let store = path.to_str().unwrap();
        let defaults = folders::default_folders();
        assert!(!persisted_page_matches(store, &defaults));
        std::fs::write(store, " \r\n\t").unwrap();
        assert!(!persisted_page_matches(store, &defaults));
        std::fs::write(store, "{bad").unwrap();
        assert!(!persisted_page_matches(store, &defaults));
        std::fs::write(store, serde_json::to_vec(&defaults).unwrap()).unwrap();
        assert!(persisted_page_matches(store, &defaults));
    }

    fn assert_query_list_jump_order(list: &super::Origin) {
        use super::{Row, SlotIdentity, Target, result_key};
        use crate::gpui_frontend::{
            JumpGeometryDraft, JumpModeController, PhysicalKeydown, clipped_jump_geometry,
            scoped_jump,
        };
        use gpui_kit::{Bounds, Modifiers, point, px, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::{HintMap, TargetKind, TargetMetadata};

        let target = |target: Target| {
            let (name, label, order) = target.metadata();
            TargetMetadata::new(
                scoped_jump::target_id("dashboard-pinned", 7, name),
                label,
                TargetKind::Button,
                order as u64,
            )
        };
        let first = target(Target::Row(list.clone()));
        let header = target(Target::Refresh(list.scope.clone()));
        assert_eq!(first.label(), list.action().label);
        assert_eq!(first.visual_order(), 0);
        assert_eq!(header.visual_order(), 0);
        assert_eq!(header.label(), "Refresh");
        let key = result_key(list.action(), list.scope.config.query(), 0);
        assert_eq!(list.row.key, key);
        assert!(!key.contains(&list.action().action));
        assert_ne!(key, result_key(list.action(), "another query", 0));
        let mut other = list.clone();
        if let SlotIdentity::Id { occurrence, .. } = &mut other.scope.slot {
            *occurrence += 1;
        }
        assert_ne!(first.id(), target(Target::Row(other.clone())).id());
        assert_ne!(header.id(), target(Target::Refresh(other.scope)).id());
        let mut duplicate = list.clone();
        duplicate.index = 1;
        duplicate.row = Arc::new(Row {
            action: list.action().clone(),
            source: None,
            key: result_key(list.action(), list.scope.config.query(), 1),
        });
        let duplicate = target(Target::Row(duplicate));
        assert_ne!(first.id(), duplicate.id());
        let controls = [duplicate.clone(), header.clone(), first.clone()];
        // Header and first result both use zero. Stock's length-prefixed
        // body namespace precedes header when visual order ties.
        let hints = HintMap::assign_with_alphabet(controls.clone(), &Default::default()).unwrap();
        assert_eq!(
            hints
                .assignments()
                .iter()
                .map(|a| a.target().id())
                .collect::<Vec<_>>(),
            [first.id(), header.id(), duplicate.id()]
        );
        let mut draft = JumpGeometryDraft::new(7);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(64.)));
        for (y, metadata) in [64., 0., 32.].into_iter().zip(controls) {
            let bounds = Bounds::new(point(px(0.), px(y)), size(px(100.), px(32.)));
            draft
                .targets
                .extend(clipped_jump_geometry(metadata, bounds, viewport));
        }
        let mut controller = JumpModeController::new(true, Default::default(), Default::default());
        let frame = draft.finish(
            None,
            &[],
            &controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(!frame.has_target(duplicate.id()));
        for (letter, id) in [(b'A', first.id()), (b'B', header.id())] {
            assert!(controller.start(&frame));
            let key = PhysicalKeydown {
                hwnd: 1,
                virtual_key: letter.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let selected = controller.process_key_down(key, Some(&frame), 7);
            assert_eq!(selected.selected_target.as_ref(), Some(id));
            let held =
                controller.process_key_down(PhysicalKeydown { held: true, ..key }, Some(&frame), 7);
            assert!(held.consumed && held.selected_target.is_none());
            for virtual_key in [0x0d, 0x20] {
                let fresh = controller.process_key_down(
                    PhysicalKeydown { virtual_key, ..key },
                    Some(&frame),
                    7,
                );
                assert!(!fresh.consumed && fresh.selected_target.is_none());
            }
        }
    }

    #[test]
    fn query_list_bookmarks_use_filtered_bounded_publications_and_checked_pages() {
        use super::{bookmarks, QueryListConfig, RowSource};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let store = path.to_str().unwrap();
        let entries = ["alpha", "beta"].map(|name| bookmarks::BookmarkEntry {
            url: format!("https://example.test/{name}"),
            alias: Some(format!("Research {name}")),
        });
        bookmarks::save_bookmarks(store, &entries).unwrap();
        let provider = Provider {
            engine: Engine::Bookmarks(Arc::new(bookmarks::BookmarksPlugin::new_for_path_with_wake(store, None))),
            ..provider()
        };
        let config = Spec::QueryList(QueryListConfig {
            query: "Bm LIST Research kind:bookmark".into(),
            count: 1,
            ..Default::default()
        });
        let rows = provider.query_with_stores(&config, "", store).unwrap();
        assert_eq!(rows.len(), 2);
        let publication = Publication {
            config: Arc::new(config.clone()), provider: provider.clone(), stamp: provider.stamp(),
            rows: Ok(rows),
        };
        assert_eq!(publication.visible().len(), 1);
        let first = &publication.visible()[0];
        let Some(RowSource::Bookmark { page, command }) = &first.source else {
            panic!("missing checked bookmark");
        };
        assert_eq!(command.target, first.action.action);
        assert!(super::persisted_bookmarks_match(store, page));
        // The original publication stays valid on disk while membership is uncertain.
        // Its worker stamp must no longer match the live provider used for activation.
        let mut live = provider.clone();
        let id = config.engine().unwrap();
        live.enabled = super::association_membership_current(id, config.click(), false);
        assert_eq!(live.stamp(), publication.stamp);
        live.enabled = super::association_membership_current(id, config.click(), true);
        assert_eq!(live.stamp(), Stamp::Disabled);
        assert_ne!(live.stamp(), publication.stamp);
        assert!(live.query_with_stores(&config, "", store).is_err());
        assert!(!super::association_membership_current("folders", ClickBehavior::RunAction, true));
        assert!(super::association_membership_current("bookmarks", ClickBehavior::FillQuery, true));
        let duplicate: Arc<[_]> = vec![page[0].clone(), page[0].clone()].into();
        assert!(super::direct_bookmark_source(&duplicate, &first.action).is_none());
        bookmarks::save_bookmarks(store, &entries[1..]).unwrap();
        assert!(!super::persisted_bookmarks_match(store, page));
        provider.watch.bookmarks_revision.fetch_add(1, Ordering::AcqRel);
        assert_ne!(provider.stamp(), publication.stamp);
        let disabled = Provider { enabled: false, ..provider };
        assert_eq!(disabled.stamp(), Stamp::Disabled);
        assert!(disabled.query_with_stores(&config, "", store).is_err());
    }

    #[test]
    fn direct_bookmark_run_requires_exact_persisted_page_and_enabled_provider() {
        use super::{bookmarks, Engine, Provider, Spec};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let store = path.to_str().unwrap();
        let entry = bookmarks::BookmarkEntry {
            url: "https://example.test/document".into(),
            alias: Some("Research".into()),
        };
        bookmarks::save_bookmarks(store, &[entry.clone()]).unwrap();
        let provider = Provider {
            engine: Engine::Bookmarks(Arc::new(bookmarks::BookmarksPlugin::new_for_path_with_wake(store, None))),
            ..provider()
        };
        let config = Spec::Pinned(Config {
            engine: "bookmarks".into(),
            query: "bm list Research".into(),
            ..Default::default()
        });
        let rows = provider.query_with_stores(&config, "", store).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0].source, Some(super::RowSource::Bookmark { command, .. }) if command.target == entry.url));
        let missing = directory.path().join("missing.json");
        let unverified = provider.query_with_stores(&config, "", missing.to_str().unwrap()).unwrap();
        assert_eq!(unverified[0].action, rows[0].action);
        assert!(unverified[0].source.is_none());
        let changed = bookmarks::BookmarkEntry { alias: Some("Changed".into()), ..entry };
        bookmarks::save_bookmarks(store, &[changed]).unwrap();
        assert!(!super::persisted_bookmarks_match(store, match &rows[0].source {
            Some(super::RowSource::Bookmark { page, .. }) => page,
            _ => panic!("missing bookmark page"),
        }));
        let disabled = Provider { enabled: false, ..provider };
        assert!(disabled.query_with_stores(&config, "", store).is_err());
    }

    #[test]
    fn direct_folder_run_requires_the_published_row_raw_page_and_current_layout() {
        use super::{Origin, Row, RowSource, Scope, Source, Widget, folders};
        use crate::gpui_frontend::wake::HashWakeSignal;
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("folders.json");
        let store = store.to_str().unwrap();
        let path = directory.path().join("Café Alpha");
        std::fs::create_dir(&path).unwrap();
        let entry = folders::FolderEntry {
            label: "MuxFolderRun Alpha".into(),
            alias: Some("mux-folder-alpha".into()),
            path: path.to_str().unwrap().into(),
        };
        let write = |entry: &folders::FolderEntry| {
            std::fs::write(store, serde_json::to_vec(&[entry]).unwrap()).unwrap();
        };
        write(&entry);
        let layout = directory.path().join("dashboard.json");
        let config = Config {
            engine: "folders".into(),
            query: "f list MuxFolderRun".into(),
            limit: 1,
            ..Default::default()
        };
        let write_layout = |cfg: &Config| {
            let data = serde_json::json!({
                "slots": [
                    {"id":"run","widget":"pinned_query_results","row":0,"col":0,"settings":cfg},
                    {"id":"list","widget":"query_list","row":0,"col":1,"settings":{"query":"F LIST MuxFolderRun","count":1}}
                ]
            });
            std::fs::write(&layout, data.to_string()).unwrap();
        };
        write_layout(&config);
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(layout.to_str().unwrap().into());
        let source = Arc::new(Source::start(
            settings,
            true,
            directory.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default()),
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = source.snapshot() {
                break snapshot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Dashboard worker did not publish"
            );
            std::thread::yield_now();
        };
        let slot = &snapshot.slots[0];
        assert!(matches!(&slot.widget, Widget::PinnedResults(live) if live == &config));
        let provider = Provider {
            engine: Engine::Folders(Arc::new(folders::FoldersPlugin::new_for_path_with_wake(
                store, None,
            ))),
            ..provider()
        };
        let query = |config: &Config| {
            provider
                .query_with_folder_store(&Spec::Pinned(config.clone()), store)
                .unwrap()
        };
        let rows = query(&config);
        assert_eq!(rows.len(), 1);
        let row = rows[0].clone();
        // A retained provider row still renders, but without a selectable Run
        // target when the durable store no longer backs this page.
        let missing = directory.path().join("missing.json");
        let unsupported = provider
            .query_with_folder_store(&Spec::Pinned(config.clone()), missing.to_str().unwrap())
            .unwrap();
        assert_eq!(unsupported[0].action, row.action);
        assert!(unsupported[0].source.is_none());
        assert_eq!(row.action.label, "mux-folder-alpha");
        let stamp = provider.stamp();
        let mut card = Card::new(snapshot.generation, &Spec::Pinned(config.clone()));
        let origin = Origin {
            scope: Scope {
                source,
                slot: slot.identity.clone(),
                config: card.config.clone(),
                generation: snapshot.generation,
                epoch: 1,
                revision: 1,
            },
            publication: Arc::new(Publication {
                config: card.config.clone(),
                provider: provider.clone(),
                stamp,
                rows: Ok(rows),
            }),
            authority: card.authority.clone(),
            index: 0,
            row: row.clone(),
        };
        assert_eq!(origin.folder_command().unwrap().target, entry.path);
        assert!(origin.durable_folder_at(store));
        let list_slot = &snapshot.slots[1];
        let list_spec = Spec::from_widget(&list_slot.widget).unwrap();
        assert!(matches!(&list_spec, Spec::QueryList(_)));
        assert!(!list_spec.matches(&slot.widget));
        let mut list_card = Card::new(snapshot.generation, &list_spec);
        let list_rows = provider.query_with_folder_store(&list_spec, store).unwrap();
        assert_eq!(list_rows[0].action, row.action);
        let list = Origin {
            scope: Scope {
                slot: list_slot.identity.clone(),
                config: list_card.config.clone(),
                ..origin.scope.clone()
            },
            row: list_rows[0].clone(),
            publication: Arc::new(Publication {
                config: list_card.config.clone(),
                provider: provider.clone(),
                stamp,
                rows: Ok(list_rows),
            }),
            authority: list_card.authority.clone(),
            index: 0,
        };
        list_card.publication = Some(list.publication.clone());
        assert_query_list_jump_order(&list);
        assert_eq!(list.folder_command().unwrap().target, entry.path);
        assert!(list.durable_folder_at(store));
        assert!(list.offered(true, stamp, || panic!("folder must not route to document")));
        assert!(list.scope.mounted(&list_card));
        assert!(!list.scope.mounted(&card));
        let mut missing_origin = list.clone();
        missing_origin.row = unsupported[0].clone();
        missing_origin.publication = Arc::new(Publication {
            config: list_card.config.clone(),
            provider: provider.clone(),
            stamp,
            rows: Ok(unsupported),
        });
        assert!(missing_origin.published_row());
        assert!(!missing_origin.offered(true, stamp, || true));
        assert!(!list.publication.same_jump_page(&missing_origin.publication));
        assert!(list.publication.same_jump_page(&Publication {
            config: list_card.config.clone(),
            provider: provider.clone(),
            stamp,
            rows: provider.query_with_folder_store(&list_spec, store),
        }));
        assert!(list.handoff_page(&list_card, 1, true));
        assert!(!list.handoff_page(&card, 1, true));
        let mut mixed = list.clone();
        mixed.publication = origin.publication.clone();
        mixed.row = origin.row.clone();
        assert!(mixed.folder_command().is_none());
        let mut stale = origin.clone();
        stale.scope.config = Arc::new(Spec::Pinned(Config {
            engine: "omni_search".into(),
            ..config.clone()
        }));
        assert!(stale.folder_command().is_none());
        stale.scope.config = card.config.clone();
        stale.index = 1;
        assert!(stale.folder_command().is_none());
        stale.index = 0;
        for source in [Some(RowSource::Omni(OmniSource::Folder)), None] {
            stale.row = Arc::new(Row {
                action: row.action.clone(),
                key: row.key.clone(),
                source,
            });
            assert!(stale.folder_command().is_none());
        }
        stale.row = query(&config)[0].clone();
        assert!(
            stale.folder_command().is_none(),
            "an identical row from a different page"
        );
        let fill = Config {
            click_behavior: ClickBehavior::FillQuery,
            ..config.clone()
        };
        let mut wrong_action = origin.clone();
        wrong_action.scope.config = Arc::new(Spec::Pinned(fill.clone()));
        assert!(wrong_action.folder_command().is_none());
        let fill_rows = query(&fill);
        assert!(fill_rows[0].source.is_none());
        assert_eq!(fill_rows[0].action, row.action);
        for text in ["f add C:\\Folder", "f rm MuxFolderRun"] {
            let rows = query(&Config {
                query: text.into(),
                ..config.clone()
            });
            assert_eq!(rows.len(), 1);
            assert!(rows[0].source.is_none());
        }
        let page = Arc::from([entry.clone()]);
        assert!(
            super::direct_folder_source(
                &page,
                &Action {
                    args: Some("--bad".into()),
                    ..row.action.clone()
                }
            )
            .is_none()
        );
        write(&folders::FolderEntry {
            label: "hidden label changed".into(),
            ..entry.clone()
        });
        assert!(!origin.durable_folder_at(store));
        assert!(!list.durable_folder_at(store));
        write(&entry);
        card.publication = Some(origin.publication.clone());
        assert!(origin.handoff_page(&card, 1, true));
        card.retire();
        assert!(
            !origin.layout_current(),
            "deactivation must revoke the launch"
        );
        assert!(origin.handoff_page(&card, 2, false));
        assert!(!origin.handoff_page(&card, 2, true));
        assert!(!origin.handoff_page(&card, 3, false));
        card.publication = None;
        assert!(!origin.handoff_page(&card, 2, false));
        card.publication = Some(origin.publication.clone());
        provider
            .watch
            .folders_revision
            .fetch_add(1, Ordering::AcqRel);
        assert!(!origin.handoff_page(&card, 2, false));
        assert!(!origin.layout_current());
        assert!(!list.layout_current());
        provider
            .watch
            .folders_revision
            .fetch_sub(1, Ordering::AcqRel);
        let mut next = origin.clone();
        next.authority = card.authority.clone();
        assert!(next.durable_folder_at(store));
        assert!(list.durable_folder_at(store));
        list_card.retire();
        assert!(!list.layout_current());
        assert!(list.handoff_page(&list_card, 2, false));
        assert!(!list.handoff_page(&list_card, 2, true));
        write_layout(&fill);
        assert!(!next.durable_folder_at(store));
    }

    #[cfg(windows)]
    #[test]
    fn run_requires_the_original_saved_document_at_the_app_ordinal() {
        let row = action("exact", "muxfixture");
        let catalog = [row.clone()];
        assert_eq!(
            checked_document(&row, 0, &catalog, &catalog)
                .unwrap()
                .target,
            row.action
        );
        assert!(checked_document(&row, 1, &catalog, &catalog).is_none());
        assert!(checked_document(&row, 0, &catalog, &[]).is_none());
        let changed = Action {
            args: Some("--different".into()),
            ..row.clone()
        };
        assert!(checked_document(&row, 0, &[changed], &catalog).is_none());
        let query = Action {
            action: "query:never run".into(),
            ..row
        };
        let commands = [query.clone()];
        assert!(checked_document(&query, 0, &commands, &commands).is_none());
    }
}
