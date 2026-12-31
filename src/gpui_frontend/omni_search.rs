//! Retained Omni projection over the launcher's existing watched owners.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::omni_search::{
    OmniAppCatalog, OmniRow, OmniSearchSettings, OmniSource, OmniSources, project_omni,
};
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, RwLock};
use std::sync::atomic::AtomicU8;

#[derive(Clone, Copy)]
pub(super) enum Source { Folder = 1, Bookmark = 2 }

#[derive(Default)]
pub(super) struct AssociationWatch {
    signal: Arc<HashWakeSignal>,
    pending: AtomicU8,
    pub(super) folders_revision: AtomicU64,
    pub(super) bookmarks_revision: AtomicU64,
}

impl AssociationWatch {
    pub(super) fn callback(self: &Arc<Self>, source: Source) -> Arc<dyn Fn() + Send + Sync> {
        let watch = self.clone();
        Arc::new(move || {
            let revision = match source {
                Source::Folder => &watch.folders_revision,
                Source::Bookmark => &watch.bookmarks_revision,
            };
            revision.fetch_add(1, Ordering::AcqRel);
            watch.pending.fetch_or(source as u8, Ordering::Release);
            watch.signal.notify();
        })
    }

    fn drain(&self) -> Changes {
        Changes(self.pending.swap(0, Ordering::AcqRel))
    }

    pub(super) fn close(&self) { self.signal.close(); }
}

#[derive(Clone, Copy)]
struct Changes(u8);

impl Changes {
    fn has(self, source: Source) -> bool { self.0 & source as u8 != 0 }

    fn affects_query(self, query: &str, settings: &OmniSearchSettings,
        enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        let direct = |provider: &str| enabled.is_none_or(|set| set.contains(provider))
            && multi_launcher::settings::provider_search_capability_enabled(caps, provider);
        match effective.split_whitespace().next() {
            Some(head) if head.eq_ignore_ascii_case("o") =>
                (self.has(Source::Folder) && child_enabled(&OmniSource::Folder, settings, enabled, caps))
                || (self.has(Source::Bookmark) && child_enabled(&OmniSource::Bookmark, settings, enabled, caps)),
            Some(head) if head.eq_ignore_ascii_case("f") =>
                self.has(Source::Folder) && direct("folders")
                    && multi_launcher::common::strip_prefix_ci(&effective, "f add ").is_none(),
            Some(head) if head.eq_ignore_ascii_case("bm") =>
                self.has(Source::Bookmark) && direct("bookmarks")
                    && !effective.eq_ignore_ascii_case("bm") && !effective.eq_ignore_ascii_case("bm add")
                    && multi_launcher::common::strip_prefix_ci(&effective, "bm add ").is_none(),
            _ => false,
        }
    }
}

type AliasMap = HashMap<String, Option<String>>;

impl LauncherSearchCatalog {
    // Saved targets use the same exact-mode alias precedence as the shared
    // composer. Compare both sources together before replacing either map.
    pub(super) fn apply_association_aliases(&mut self, query: &str,
        folders: Option<AliasMap>, bookmarks: Option<AliasMap>) -> bool {
        use multi_launcher::actions::search::{alias_matches_lc, parse_app_prefix};
        use multi_launcher::common::query::{action_matches_filters, split_action_filters};
        let changed = (self.match_exact || self.fuzzy_weight <= 0.0)
            && parse_app_prefix(query).is_some_and(|term| {
                let (term, filters) = split_action_filters(term);
                let needle = term.trim().to_lowercase();
                !needle.is_empty() && self.actions.iter().zip(&self.filter_metadata).any(|(row, metadata)| {
                    action_matches_filters(metadata, &filters)
                        && alias_matches_lc(&row.action, &needle, &self.folder_aliases_lc, &self.bookmark_aliases_lc)
                            != alias_matches_lc(&row.action, &needle,
                                folders.as_ref().unwrap_or(&self.folder_aliases_lc),
                                bookmarks.as_ref().unwrap_or(&self.bookmark_aliases_lc))
                })
            });
        let targets_changed = folders.as_ref().is_some_and(|aliases| aliases != &self.folder_aliases_lc)
            || bookmarks.as_ref().is_some_and(|aliases| aliases != &self.bookmark_aliases_lc);
        if targets_changed { self.hotfolder_launcher.revoke(); }
        if let Some(aliases) = folders { self.folder_aliases_lc = aliases; }
        if let Some(aliases) = bookmarks { self.bookmark_aliases_lc = aliases; }
        if targets_changed {
            self.hotfolder_launcher.publish(&self.canonical_saved, &self.folder_aliases_lc, &self.bookmark_aliases_lc);
        }
        changed
    }
}

pub(super) fn is_omni_query(raw: &str) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(raw).0;
    effective
        .split_whitespace()
        .next()
        .is_some_and(|head| head.eq_ignore_ascii_case("o"))
}

pub(super) fn notes_enabled(
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
    include_notes: bool,
) -> bool {
    include_notes
        && enabled.is_none_or(|enabled| enabled.contains("omni_search"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "omni_search")
}

fn child_enabled(
    source: &OmniSource,
    settings: &OmniSearchSettings,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let included = match source {
        OmniSource::Folder => settings.include_folders,
        OmniSource::Bookmark => settings.include_bookmarks,
        _ => false,
    };
    included
        && enabled.is_none_or(|set| set.contains("omni_search"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "omni_search")
}

fn action_hash(action: &Action) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    action.label.hash(&mut hasher);
    action.desc.hash(&mut hasher);
    action.action.hash(&mut hasher);
    action.args.hash(&mut hasher);
    hasher.finish()
}
pub(super) struct Projection {
    query: String,
    rows: HashMap<u64, Vec<OmniRow>>,
    notes: Option<Arc<super::search_providers::NoteSnapshot>>,
    todos: Option<(Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>)>,
    calendar: Option<(Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>)>,
    settings_revision: (Arc<AtomicU64>, u64),
    catalog_revision: u64,
}
impl Projection {
    pub(super) fn same_other_sources(&self, other: &Self) -> bool {
        fn same<T>(a: Option<&Arc<T>>, b: Option<&Arc<T>>) -> bool {
            match (a, b) { (Some(a), Some(b)) => Arc::ptr_eq(a, b), (None, None) => true, _ => false }
        }
        same(self.notes.as_ref(), other.notes.as_ref())
            && same(self.todos.as_ref().map(|(owner, _)| owner), other.todos.as_ref().map(|(owner, _)| owner))
            && same(self.todos.as_ref().map(|(_, snapshot)| snapshot), other.todos.as_ref().map(|(_, snapshot)| snapshot))
            && same(self.calendar.as_ref().map(|(owner, _)| owner), other.calendar.as_ref().map(|(owner, _)| owner))
            && same(self.calendar.as_ref().map(|(_, snapshot)| snapshot), other.calendar.as_ref().map(|(_, snapshot)| snapshot))
    }
    pub(super) fn settings_current(&self) -> bool { self.settings_revision.0.load(Ordering::Acquire) == self.settings_revision.1 }
    pub fn calendar_stamp(&self) -> Option<(Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>)> {
        self.calendar.clone()
    }
    pub fn source_for(&self, action: &Action) -> Option<OmniSource> {
        if self.settings_revision.0.load(Ordering::Acquire) != self.settings_revision.1 { return None; }
        let source = self
            .rows
            .get(&action_hash(action))?
            .iter()
            .find(|row| &row.action == action)
            .map(|row| row.source.clone())?;
        if source == OmniSource::Note && self.note_for(action).is_none() {
            return None;
        }
        Some(source)
    }
    pub fn note_for(
        &self,
        action: &Action,
    ) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        if self.settings_revision.0.load(Ordering::Acquire) != self.settings_revision.1 { return None; }
        let snapshot = self.notes.as_ref()?;
        if snapshot.version != multi_launcher::plugins::note::note_version() {
            return None;
        }
        let Command::Note(multi_launcher::commands::NoteCommand::Open { slug }) =
            parse_action(action).ok()?
        else {
            return None;
        };
        Some((snapshot.version, snapshot.by_slug.get(&slug)?.clone()))
    }
    pub fn todo_for(&self, action: &Action) -> Option<(Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, multi_launcher::plugins::todo::CheckedTodoReceipt, Arc<AtomicU64>, u64)> {
        if self.settings_revision.0.load(Ordering::Acquire) != self.settings_revision.1 { return None; }
        let (owner, snapshot) = self.todos.as_ref()?;
        Some((owner.clone(), owner.receipt(snapshot, action)?, self.settings_revision.0.clone(), self.settings_revision.1))
    }
    pub fn calendar_for(&self, action: &Action) -> Option<(Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>, Arc<AtomicU64>, u64)> {
        if self.settings_revision.0.load(Ordering::Acquire) != self.settings_revision.1 || self.source_for(action) != Some(OmniSource::Calendar) { return None; }
        let (owner, snapshot) = self.calendar.as_ref()?;
        if !snapshot.actionable || !Arc::ptr_eq(&owner.snapshot(), snapshot) { return None; }
        Some((owner.clone(), snapshot.clone(), self.settings_revision.0.clone(), self.settings_revision.1))
    }
}

pub(super) fn supported_child(source: &OmniSource, action: &Action) -> bool {
    match source {
        OmniSource::Folder => {
            super::external_launch::provider_association_by_name("folders", action).is_some()
        }
        OmniSource::Bookmark => {
            super::external_launch::provider_association_by_name("bookmarks", action).is_some()
        }
        OmniSource::App { .. } => parse_action(action).is_ok_and(|command| {
            super::external_launch::ordinary_external(&command).is_some()
                || super::external_launch::document_external(action, &command).is_some()
                || super::external_launch::url_external(action, &command).is_some()
                || super::saved_folder::candidate(action).is_some()
                || super::indexed_applications::supported_shape(action)
                || {
                    #[cfg(windows)]
                    {
                        super::external_launch::saved_shortcut(action).is_some()
                    }
                    #[cfg(not(windows))]
                    {
                        false
                    }
                }
        }),
        OmniSource::Note => matches!(
            parse_action(action),
            Ok(Command::Note(
                multi_launcher::commands::NoteCommand::Open { .. }
            ))
        ),
        OmniSource::Todo => matches!(parse_action(action), Ok(Command::Todo(multi_launcher::commands::TodoCommand::Done { .. }))),
        OmniSource::Calendar => matches!(parse_action(action), Ok(Command::Calendar(multi_launcher::commands::CalendarCommand::Open { .. } | multi_launcher::commands::CalendarCommand::Search { .. } | multi_launcher::commands::CalendarCommand::Upcoming))),
    }
}

pub(super) struct Provider {
    folders: Option<Arc<multi_launcher::plugins::folders::FoldersPlugin>>,
    bookmarks: Option<Arc<multi_launcher::plugins::bookmarks::BookmarksPlugin>>,
    notes: Arc<Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>>,
    note_snapshots: Arc<super::search_providers::NoteSnapshots>,
    settings: RwLock<OmniSearchSettings>,
    catalog: RwLock<Option<Arc<OmniAppCatalog>>>,
    catalog_revision: AtomicU64,
    projected: Mutex<Option<Arc<Projection>>>,
    todos: RwLock<Option<Arc<Mutex<Option<Result<Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, String>>>>>>,
    calendar: RwLock<Option<Arc<Mutex<Option<Result<Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, String>>>>>>,
    settings_revision: Arc<AtomicU64>,
}

impl Provider {
    fn saved_app_current(&self, query: &str, action: &Action, source: &OmniSource) -> bool {
        // A saved app does not depend on unrelated Notes or Calendar snapshots.
        matches!(source, OmniSource::App { .. })
            && self.settings().include_apps
            && self.catalog_ready()
            && self.projection(query).is_some_and(|projection| {
                projection.source_for(action).as_ref() == Some(source)
                    && self.catalog_stamp() == (projection.catalog_revision, projection.settings_revision.1)
            })
    }

    pub(super) fn launch_projection_current(&self, query: &str, action: &Action, source: &OmniSource, issued: &Arc<Projection>) -> bool {
        if !self.terminal_projection(query).is_some_and(|current| Arc::ptr_eq(&current, issued))
            || issued.source_for(action).as_ref() != Some(source) { return false; }
        match source {
            OmniSource::App { .. } => self.settings().include_apps
                && self.catalog_revision.load(Ordering::Acquire) == issued.catalog_revision && self.catalog_ready(),
            OmniSource::Folder | OmniSource::Bookmark => self.child_is_current(query, action, source.clone(), issued, None, None),
            _ => false,
        }
    }

    pub(super) fn gesture_projection_current(&self, query: &str, action: &Action, source: &OmniSource, issued: &Arc<Projection>) -> bool {
        if !self.terminal_projection(query).is_some_and(|current| Arc::ptr_eq(&current, issued))
            || issued.source_for(action).as_ref() != Some(source) { return false; }
        match source {
            OmniSource::Note => self.settings().include_notes && issued.note_for(action).is_some(),
            OmniSource::Calendar => self.settings().include_calendar && issued.calendar_for(action).is_some(),
            OmniSource::Todo => self.settings().include_todos && issued.todo_for(action).is_some(),
            _ => self.launch_projection_current(query, action, source, issued),
        }
    }

    // A successful toggle publishes a new snapshot. Only that exact acknowledged
    // snapshot may replace the original Todo evidence for UI settlement.
    pub(super) fn todo_settlement_current(&self, action: &Action, issued: &Arc<Projection>,
        owner: &Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
        acknowledged: &Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>) -> bool {
        self.settings().include_todos
            && issued.settings_revision.0.load(Ordering::Acquire) == issued.settings_revision.1
            && issued.source_for(action) == Some(OmniSource::Todo)
            && issued.todos.as_ref().is_some_and(|(original, _)| Arc::ptr_eq(original, owner))
            && self.todos.read().ok().and_then(|slot| slot.clone()).and_then(|slot| {
                slot.lock().ok().and_then(|value| value.as_ref()?.as_ref().ok().cloned())
            }).is_some_and(|current| Arc::ptr_eq(&current, owner))
            && Arc::ptr_eq(&owner.snapshot(), acknowledged)
    }
    pub fn new(
        folders: Option<Arc<multi_launcher::plugins::folders::FoldersPlugin>>,
        bookmarks: Option<Arc<multi_launcher::plugins::bookmarks::BookmarksPlugin>>,
        notes: Arc<Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>>,
        note_snapshots: Arc<super::search_providers::NoteSnapshots>,
    ) -> Self {
        Self {
            folders,
            bookmarks,
            notes,
            note_snapshots,
            settings: RwLock::new(OmniSearchSettings::default()),
            catalog: RwLock::new(None),
            catalog_revision: AtomicU64::new(0),
            projected: Mutex::new(None),
            todos: RwLock::new(None),
            calendar: RwLock::new(None),
            settings_revision: Arc::new(AtomicU64::new(1)),
        }
    }
    pub fn attach_todos(&self, owner: Arc<Mutex<Option<Result<Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, String>>>>) {
        if let Ok(mut slot) = self.todos.write() { *slot = Some(owner); }
    }
    pub fn attach_calendar(&self, owner: Arc<Mutex<Option<Result<Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, String>>>>) {
        if let Ok(mut slot) = self.calendar.write() { *slot = Some(owner); }
    }
    pub fn configure(&self, value: Option<&serde_json::Value>) {
        self.apply_categories(value.and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default());
    }
    pub fn apply_categories(&self, settings: OmniSearchSettings) -> bool {
        let Ok(mut current) = self.settings.write() else { return false; };
        if *current == settings { return false; }
        *current = settings;
        self.settings_revision.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut projection) = self.projected.lock() { *projection = None; }
        true
    }
    pub fn install(&self, catalog: Option<Arc<OmniAppCatalog>>) {
        if let Ok(mut current) = self.catalog.write() {
            *current = catalog;
            self.catalog_revision.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub(super) fn retire_membership(&self) {
        self.settings_revision.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut projection) = self.projected.lock() { *projection = None; }
        self.install(None);
    }
    pub fn settings(&self) -> OmniSearchSettings {
        self.settings
            .read()
            .map(|value| value.clone())
            .unwrap_or_default()
    }
    pub fn projection(&self, raw_query: &str) -> Option<Arc<Projection>> {
        let effective = multi_launcher::common::query::split_action_filters(raw_query).0;
        self.projected
            .lock()
            .ok()?
            .as_ref()
            .filter(|value| value.query == effective && value.settings_revision.0.load(Ordering::Acquire) == value.settings_revision.1)
            .cloned()
    }
    pub fn source_for(&self, raw_query: &str, action: &Action) -> Option<OmniSource> {
        self.projection(raw_query)?.source_for(action)
    }

    /// A Quick Tool can consume only a complete installed projection.
    pub(super) fn terminal_projection(&self, raw_query: &str) -> Option<Arc<Projection>> {
        self.ready_projection(raw_query, false)
    }

    pub(super) fn cold_app_projection(&self, raw_query: &str) -> Option<Arc<Projection>> {
        self.ready_projection(raw_query, true)
    }

    fn ready_projection(&self, raw_query: &str, cold_apps: bool) -> Option<Arc<Projection>> {
        let projection = self.projection(raw_query)?;
        let settings = self.settings.read().ok()?;
        if self.catalog_stamp() != (projection.catalog_revision, projection.settings_revision.1)
            || (cold_apps && (!settings.include_apps || self.catalog_ready()))
            || (!cold_apps && settings.include_apps && !self.catalog_ready())
            || (settings.include_folders && self.folders.is_none())
            || (settings.include_bookmarks && self.bookmarks.is_none())
            || (settings.include_notes && !projection.notes.as_ref().is_some_and(|snapshot| {
                self.notes.lock().is_ok_and(|owner| owner.is_some())
                    && snapshot.version == multi_launcher::plugins::note::note_version()
                    && self.note_snapshots.current().is_some_and(|current| Arc::ptr_eq(&current, snapshot))
            }))
            || (settings.include_todos && !projection.todos.as_ref().is_some_and(|(owner, snapshot)| {
                snapshot.actionable && snapshot.status.is_none() && Arc::ptr_eq(&owner.snapshot(), snapshot)
                    && self.todos.read().ok().and_then(|slot| slot.clone()).and_then(|slot| {
                        slot.lock().ok().and_then(|value| value.as_ref()?.as_ref().ok().cloned())
                    }).is_some_and(|current| Arc::ptr_eq(&current, owner))
            }))
            || (settings.include_calendar && !projection.calendar.as_ref().is_some_and(|(owner, snapshot)| {
                snapshot.actionable && snapshot.status.is_none() && Arc::ptr_eq(&owner.snapshot(), snapshot)
                    && self.calendar.read().ok().and_then(|slot| slot.clone()).and_then(|slot| {
                        slot.lock().ok().and_then(|value| value.as_ref()?.as_ref().ok().cloned())
                    }).is_some_and(|current| Arc::ptr_eq(&current, owner))
            }))
        { return None; }
        Some(projection)
    }

    /// Check an Omni child against its original projection and the same watched child owner.
    pub(super) fn child_is_current(
        &self,
        raw_query: &str,
        action: &Action,
        source: OmniSource,
        issued: &Arc<Projection>,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        let settings = self.settings();
        if !child_enabled(&source, &settings, enabled, caps)
            || !self
                .projection(raw_query)
                .is_some_and(|current| Arc::ptr_eq(&current, issued))
            || issued.source_for(action) != Some(source.clone())
        {
            return false;
        }
        let effective = multi_launcher::common::query::split_action_filters(raw_query).0;
        project_omni(
            &effective,
            &settings,
            &OmniSources {
                folders: self.folders.as_deref().map(|owner| owner as &dyn Plugin),
                bookmarks: self.bookmarks.as_deref().map(|owner| owner as &dyn Plugin),
                apps: None,
                notes: None,
                todos: None,
                calendar: None,
            },
        )
        .iter()
        .any(|row| row.source == source && row.action == *action)
    }
}

#[derive(Default)]
pub(super) struct Owner {
    generation: u64,
    current: Option<Arc<AtomicBool>>,
    building: bool,
}
impl Owner {
    fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        if let Some(old) = self.current.take() {
            old.store(false, Ordering::Release);
        }
        self.generation = self.generation.wrapping_add(1).max(1);
        let current = Arc::new(AtomicBool::new(true));
        self.current = Some(current.clone());
        self.building = true;
        (self.generation, current)
    }
    pub fn authority(&self, generation: u64) -> Option<Arc<AtomicBool>> {
        (self.generation == generation)
            .then(|| self.current.clone())
            .flatten()
            .filter(|current| current.load(Ordering::Acquire))
    }
    pub(super) fn app_lease(&self) -> Option<(u64, Arc<AtomicBool>)> {
        self.current_authority().map(|authority| (self.generation, authority))
    }
    pub(super) fn building_app_lease(&self) -> Option<(u64, Arc<AtomicBool>)> {
        self.building.then(|| self.app_lease()).flatten()
    }
    fn settle_build(&mut self, generation: u64, authority: &Arc<AtomicBool>) -> bool {
        if !self.building || !self.authority(generation).is_some_and(|current| Arc::ptr_eq(&current, authority)) { return false; }
        self.building = false;
        true
    }
    pub fn current_authority(&self) -> Option<Arc<AtomicBool>> {
        self.authority(self.generation)
    }
    pub fn retire(&mut self) {
        self.building = false;
        if let Some(current) = self.current.take() {
            current.store(false, Ordering::Release);
        }
    }
}

fn saved_opener(
    child: &OmniSource,
    action: &Action,
    saved: &[Action],
    owner: &Owner,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
    source: ActivationSource,
) -> Option<(&'static str, InstalledSearchInvocation)> {
    let OmniSource::App { generation, ordinal } = child else { return None };
    if action.args.is_some() || saved.get(*ordinal) != Some(action) {
        return None;
    }
    owner.authority(*generation)?;
    let invocation = parse_installed_search_invocation(action.clone(), source).ok()?;
    // Only passive, payload-free tools are available through an Omni saved label.
    let provider = match (action.action.as_str(), &invocation.route) {
        ("hash:open", InstalledSearchRoute::HashOpen) => "hash_generator",
        ("activity:open", InstalledSearchRoute::Activity) => "activity",
        ("regex:open", InstalledSearchRoute::RegexTester) => "regex_tester",
        ("xml:open", InstalledSearchRoute::XmlUtility) => "xml_toolkit",
        ("json_utility:open", InstalledSearchRoute::JsonUtility(multi_launcher::commands::JsonUtilityIntent::General)) => "json_utility",
        ("markdown:studio", InstalledSearchRoute::MarkdownStudio) => "markdown_studio",
        ("diagram:studio", InstalledSearchRoute::DiagramStudio) => "diagram_studio",
        ("settings:dialog", InstalledSearchRoute::Settings) => "settings",
        ("help:show", InstalledSearchRoute::Help) => "help",
        _ => return None,
    };
    (enabled.is_none_or(|plugins| plugins.contains(provider))
        && multi_launcher::settings::provider_search_capability_enabled(caps, provider))
        .then_some((provider, invocation))
}

impl RootWindow {
    fn omni_saved_opener(&self, child: &OmniSource, action: &Action, source: ActivationSource) -> Option<InstalledSearchInvocation> {
        let (provider, invocation) = saved_opener(
            child, action, self.search_catalog.saved_actions(), &self.omni_search,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(), source,
        )?;
        (!self.plugin_membership_uncertain
            && !self.pending_search_save.pending_for(provider)
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == provider)
            && self.search_catalog.providers.omni.settings().include_apps)
            .then_some(invocation)
    }

    pub(super) fn supported_omni_search_child(&self, child: &OmniSource, action: &Action) -> bool {
        supported_child(child, action)
            || self.omni_saved_opener(child, action, ActivationSource::Click).is_some()
    }

    pub(super) fn resolve_omni_launch(&self, child: &OmniSource, action: &Action) -> Option<(Arc<AtomicBool>, external_launch::OmniTarget, multi_launcher::commands::ExternalCommand)> {
        let settings = self.search_catalog.providers.omni.settings();
        let resolved = match child {
            OmniSource::Folder if settings.include_folders => {
                let Some(catalog) = self.omni_search.current_authority() else {
                    return None;
                };
                let Some((_, command)) =
                    external_launch::provider_association_by_name("folders", action)
                else {
                    return None;
                };
                (catalog, external_launch::OmniTarget::Folder, command)
            }
            OmniSource::Bookmark if settings.include_bookmarks => {
                let Some(catalog) = self.omni_search.current_authority() else {
                    return None;
                };
                let Some((_, command)) =
                    external_launch::provider_association_by_name("bookmarks", action)
                else {
                    return None;
                };
                (catalog, external_launch::OmniTarget::Bookmark, command)
            }
            OmniSource::App {
                generation,
                ordinal,
            } if settings.include_apps => {
                let Some(catalog) = self.omni_search.authority(*generation) else {
                    return None;
                };
                if self.search_catalog.actions.get(*ordinal) != Some(action) {
                    return None;
                }
                let Ok(Command::External(command)) = parse_action(action) else {
                    return None;
                };
                if *ordinal < self.search_catalog.saved_count {
                    let association = if external_launch::saved_url(action).is_some() {
                        Some(external_launch::AssociationKind::SavedUrl)
                    } else if external_launch::saved_document(action).is_some() {
                        Some(external_launch::AssociationKind::SavedDocument)
                    } else if self
                        .search_catalog
                        .verified_folders
                        .contains(action)
                    {
                        Some(external_launch::AssociationKind::SavedFolder)
                    } else {
                        #[cfg(windows)]
                        if external_launch::saved_shortcut(action).is_some() {
                            Some(external_launch::AssociationKind::SavedShortcut)
                        } else {
                            None
                        }
                        #[cfg(not(windows))]
                        {
                            None
                        }
                    };
                    if association.is_none()
                        && external_launch::saved_external(action).as_ref()
                            != Some(&command)
                    {
                        return None;
                    }
                    (
                        catalog,
                        external_launch::OmniTarget::Saved(association),
                        command,
                    )
                } else {
                    let index = *ordinal - self.search_catalog.saved_count;
                    let Some(index_generation) = self.search_catalog.index_generation else {
                        return None;
                    };
                    let indexed = LauncherSearchResult {
                        action: action.clone(),
                        origin: LauncherResultOrigin::Indexed {
                            generation: index_generation,
                            index,
                        },
                        display_label: None,
                        hide_description: false,
                    };
                    let Some(authority) = indexed_applications::admitted_result(
                        &indexed,
                        self.indexed_applications.snapshot.as_ref(),
                        &self.search_catalog.actions[self.search_catalog.saved_count..],
                    ) else {
                        return None;
                    };
                    (
                        catalog,
                        external_launch::OmniTarget::Indexed(authority),
                        command,
                    )
                }
            }
            _ => return None,
        };
        Some(resolved)
    }
    pub(super) fn omni_membership_enabled(&self) -> bool {
        self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("omni_search"))
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "omni_search")
    }

    pub(super) fn omni_search_enabled(&self) -> bool {
        self.omni_membership_enabled()
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "omni_search")
    }

    pub(super) fn retire_omni_membership(&mut self, cx: &mut Context<Self>) {
        if let Some(catalog) = self.omni_search.current_authority() {
            self.external_launch.retire_omni_catalog_before_effect(&catalog);
        }
        self.omni_search.retire();
        self.search_catalog.providers.omni.retire_membership();
        self.retire_dashboard_omni_quick_tool();
        self.calendar_results.retire_omni();
        if let Some(view) = &self.calendar_view {
            view.update(cx, |view, _| view.retire_omni_open());
        }
    }

    pub(super) fn reconcile_omni_membership(&mut self, cx: &mut Context<Self>) {
        if self.omni_search_enabled() && self.omni_search.current_authority().is_none() {
            self.rebuild_omni_catalog(cx);
        }
    }

    pub(super) fn apply_omni_categories(&mut self, categories: OmniSearchSettings, cx: &mut Context<Self>) {
        if self.search_catalog.providers.omni.settings() == categories { return; }
        self.external_launch.retire_omni_categories_before_effect();
        let had_replacement = self.calendar_results.retire_omni();
        if !self.search_catalog.providers.omni.apply_categories(categories) { return; }
        self.ensure_notes_owner(cx);
        let query = self.query.read(cx).value().to_string();
        if is_omni_query(&query) || had_replacement {
            self.refresh_launcher_results_preserving_entered_omni(query, cx);
        }
        cx.notify();
    }
    pub(super) fn start_omni_watch(&mut self, cx: &mut Context<Self>) {
        let watch = self.search_catalog.providers.association_watch.clone();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while watch.signal.wait().await {
                let changes = watch.drain();
                if changes.0 == 0 { continue; }
                if root
                    .update(cx, |root, cx| {
                        if root.restart_admission.is_fenced() { return; }
                        let query = root.query.read(cx).value().to_string();
                        let providers = &root.search_catalog.providers;
                        let folders = changes.has(Source::Folder).then(|| providers.folder_aliases()).flatten();
                        let bookmarks = changes.has(Source::Bookmark).then(|| providers.bookmark_aliases()).flatten();
                        let effective = plugin_editor::effective_membership(
                            root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                        let routed = changes.affects_query(&query, &providers.omni.settings(),
                            effective.as_deref(), root.enabled_capabilities.as_ref());
                        let local = root.search_catalog.apply_association_aliases(&query, folders, bookmarks);
                        if !routed && !local {
                            if root.has_dashboard_pinned_results() { cx.notify(); }
                            return;
                        }
                        if is_omni_query(&query) {
                            root.refresh_launcher_results_preserving_entered_omni(query, cx);
                        } else {
                            root.refresh_launcher_results_with_viewport(query, false, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn activate_omni(
        &mut self,
        result: &LauncherSearchResult,
        query: String,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        search_command_epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let LauncherResultOrigin::Omni(child) = &result.origin else {
            return;
        };
        if !self.omni_search_enabled()
            || self
                .search_catalog
                .providers
                .omni
                .source_for(&query, &result.action)
                .as_ref()
                != Some(child)
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let settings = self.search_catalog.providers.omni.settings();
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        if !supported_child(child, &result.action) {
            if !ordinary_result_activation_is_supported(origin, source) { return; }
            let provider = &self.search_catalog.providers.omni;
            if !provider.saved_app_current(&query, &result.action, child) { return; }
            let Some(invocation) = self.omni_saved_opener(child, &result.action, source) else { return };
            let Some(operation) = self.restart_admission.admit() else { return };
            self.dispatch_installed_route(invocation, query, search_command_epoch, operation, window, cx);
            return;
        }
        if *child == OmniSource::Calendar {
            if !settings.include_calendar { return; }
            let Some((owner, snapshot, scope, revision)) = self.search_catalog.providers.omni.projection(&query).and_then(|projection| projection.calendar_for(&result.action)) else { return; };
            let Some(catalog) = self.omni_search.current_authority() else { return; };
            match parse_action(&result.action) {
                Ok(Command::Calendar(multi_launcher::commands::CalendarCommand::Open { .. })) => {
                    self.open_calendar_view(query, result.action.clone(), result.origin.clone(), Some((snapshot, scope, revision, catalog)), window, cx);
                }
                Ok(Command::Calendar(command @ (multi_launcher::commands::CalendarCommand::Search { .. } | multi_launcher::commands::CalendarCommand::Upcoming))) => {
                    self.start_calendar_query(result.action.clone(), command, owner, snapshot, scope, revision, catalog, query, native, window, cx);
                }
                _ => {}
            }
            return;
        }
        if *child == OmniSource::Todo {
            if !settings.include_todos { return; }
            let Some((owner, receipt, scope, revision)) = self.search_catalog.providers.omni.projection(&query).and_then(|projection| projection.todo_for(&result.action)) else { return; };
            let Some(catalog) = self.omni_search.current_authority() else { return; };
            let guard = external_launch::OmniGuard { catalog, lease: Arc::new(AtomicBool::new(true)), effect_gate: Arc::new(external_launch::EffectGate::default()), visibility: self.root_visibility.clone(), revision: self.root_visibility.request_revision.load(Ordering::Acquire), native, admission: self.restart_admission.clone() };
            self.start_omni_todo(result.action.clone(), owner, receipt, scope, revision, guard, query, source, window, cx);
            return;
        }
        let Some((catalog, target, command)) = self.resolve_omni_launch(child, &result.action) else { return; };
        let guard = external_launch::OmniGuard {
            catalog,
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        self.start_omni_launch(
            result.action.clone(),
            command,
            target,
            guard,
            query,
            source,
            window,
            cx,
        );
    }

    pub(super) fn rebuild_omni_catalog(&mut self, cx: &mut Context<Self>) {
        self.retire_dashboard_omni_quick_tool();
        if !self.omni_search_enabled() {
            self.omni_search.retire();
            self.search_catalog.providers.omni.install(None);
            return;
        }
        let (generation, authority) = self.omni_search.begin();
        self.search_catalog.providers.omni.install(None);
        let actions = self.search_catalog.actions.clone();
        let worker_authority = authority.clone();
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            OmniAppCatalog::build(actions, generation, || {
                worker_authority.load(Ordering::Acquire) && !admission.is_fenced()
            })
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Some(catalog) = task.await else {
                return;
            };
            let claimed = root.update(cx, |root, cx| {
                if root.restart_admission.is_fenced() || !root.omni_search_enabled()
                    || !root.omni_search.settle_build(generation, &authority)
                {
                    return None;
                }
                let pending = root.claim_quick_tool_omni_publication(generation, &authority, cx);
                root.search_catalog
                    .providers
                    .omni
                    .install(Some(Arc::new(catalog)));
                let query = root.query.read(cx).value().to_string();
                if is_omni_query(&query) {
                    root.refresh_launcher_results_with_viewport(query, false, cx);
                }
                if let Some(request) = pending.as_ref() { root.quick_tool_omni_refresh_echo(request); }
                cx.notify();
                pending
            });
            if let Ok(Some(pending)) = claimed {
                if let Some(root) = root.upgrade() {
                    let host = cx.update(|app| root.read(app).root_window);
                    if let Some(host) = host {
                        let _ = super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.deliver_quick_tool_omni_publication(pending, window, cx);
                        });
                    }
                }
            }
        })
        .detach();
    }
}

impl Plugin for Provider {
    fn name(&self) -> &str {
        "omni_search"
    }
    fn description(&self) -> &str {
        "Search applications, folders and bookmarks (prefix: `o`)"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["o"]
    }
    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "o".into(),
                desc: "Omni".into(),
                action: "query:o ".into(),
                args: None,
            },
            Action {
                label: "o list".into(),
                desc: "Omni".into(),
                action: "query:o list".into(),
                args: None,
            },
        ]
    }
    fn search(&self, query: &str) -> Vec<Action> {
        let (actions, projection) = self.project_isolated(query);
        if let Ok(mut projected) = self.projected.lock() {
            *projected = Some(projection);
        }
        actions
    }
}

impl Provider {
    pub(super) fn catalog_ready(&self) -> bool {
        self.catalog.read().is_ok_and(|catalog| catalog.is_some())
    }

    pub(super) fn catalog_stamp(&self) -> (u64, u64) {
        (self.catalog_revision.load(Ordering::Acquire), self.settings_revision.load(Ordering::Acquire))
    }

    fn index_rows(rows: Vec<OmniRow>) -> (Vec<Action>, HashMap<u64, Vec<OmniRow>>) {
        let actions = rows.iter().map(|row| row.action.clone()).collect();
        let mut indexed = HashMap::<u64, Vec<OmniRow>>::new();
        for row in rows {
            indexed
                .entry(action_hash(&row.action))
                .or_default()
                .push(row);
        }
        (actions, indexed)
    }

    pub(super) fn query_list_calendar(&self) -> Option<(
        Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>,
        Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>,
    )> {
        let slot = self.calendar.read().ok()?.clone()?;
        let owner = slot.lock().ok()?.as_ref()?.as_ref().ok()?.clone();
        let snapshot = owner.snapshot();
        (snapshot.actionable && snapshot.status.is_none()).then_some((owner, snapshot))
    }

    /// Query List can consume saved documents and checked Calendar searches.
    /// Keep its receipts separate from the launcher's interactive projection.
    pub(super) fn project_query_list(&self, query: &str) -> Option<(Vec<Action>, Arc<Projection>)> {
        let (settings, revision) = self.settings.read().ok().map(|settings| {
            (settings.clone(), self.settings_revision.load(Ordering::Acquire))
        })?;
        let calendar = settings.include_calendar.then(|| self.query_list_calendar()).flatten();
        if !settings.include_apps && calendar.is_none() { return None; }
        let (catalog, catalog_revision) = {
            let catalog = self.catalog.read().ok()?;
            let apps = if settings.include_apps { Some(catalog.clone()?) } else { None };
            (apps, self.catalog_revision.load(Ordering::Acquire))
        };
        let rows = project_omni(query, &settings, &OmniSources {
            apps: catalog.as_deref(),
            folders: None, bookmarks: None, notes: None, todos: None,
            calendar: calendar.as_ref().map(|_| &multi_launcher::plugins::calendar::CalendarPlugin as &dyn Plugin),
        });
        let (actions, rows) = Self::index_rows(rows);
        Some((actions, Arc::new(Projection {
            query: query.to_owned(), rows, notes: None, todos: None, calendar,
            settings_revision: (self.settings_revision.clone(), revision), catalog_revision,
        })))
    }

    /// Dashboard requests retain their own projection without replacing Search's receipt.
    pub(super) fn project_isolated(&self, query: &str) -> (Vec<Action>, Arc<Projection>) {
        let (settings, settings_revision) = self.settings.read().map(|settings| (settings.clone(), self.settings_revision.load(Ordering::Acquire))).unwrap_or_else(|_| (OmniSearchSettings::default(), self.settings_revision.load(Ordering::Acquire)));
        let (catalog, catalog_revision) = self.catalog.read().map(|value| (value.clone(), self.catalog_revision.load(Ordering::Acquire))).unwrap_or((None, 0));
        let notes = if settings.include_notes {
            self.notes.lock().ok().and_then(|owner| owner.clone())
        } else {
            None
        };
        let note_snapshot = notes.as_ref().and_then(|_| self.note_snapshots.current());
        let todo_owner = settings.include_todos.then(|| self.todos.read().ok().and_then(|slot| slot.clone()).and_then(|slot| slot.lock().ok().and_then(|owner| owner.as_ref().and_then(|result| result.as_ref().ok()).cloned()))).flatten();
        let todo_snapshot = todo_owner.as_ref().map(|owner| owner.snapshot());
        let todo_provider = todo_snapshot.as_ref().map(|snapshot| TodoProjection(snapshot.clone()));
        let calendar_owner = settings.include_calendar.then(|| self.calendar.read().ok().and_then(|slot| slot.clone()).and_then(|slot| slot.lock().ok().and_then(|owner| owner.as_ref().and_then(|result| result.as_ref().ok()).cloned()))).flatten();
        let calendar_snapshot = calendar_owner.as_ref().map(|owner| owner.snapshot());
        let mut rows = project_omni(
            query,
            &settings,
            &OmniSources {
                folders: self.folders.as_deref().map(|owner| owner as &dyn Plugin),
                bookmarks: self.bookmarks.as_deref().map(|owner| owner as &dyn Plugin),
                apps: catalog.as_deref(),
                notes: notes.as_deref().map(|owner| owner as &dyn Plugin),
                todos: todo_provider.as_ref().map(|provider| provider as &dyn Plugin),
                calendar: calendar_snapshot.as_ref().filter(|snapshot| snapshot.actionable).map(|_| &multi_launcher::plugins::calendar::CalendarPlugin as &dyn Plugin),
            },
        );
        if note_snapshot.as_ref().is_none_or(|snapshot| {
            snapshot.version != multi_launcher::plugins::note::note_version()
        }) {
            rows.retain(|row| row.source != OmniSource::Note);
        }
        rows.retain(|row| row.source != OmniSource::Todo || todo_owner.as_ref().zip(todo_snapshot.as_ref())
            .is_some_and(|(owner, snapshot)| owner.receipt(snapshot, &row.action).is_some()));
        let (actions, indexed) = Self::index_rows(rows);
        let projection = Arc::new(Projection {
            query: query.to_owned(),
            rows: indexed,
            notes: note_snapshot,
            todos: todo_owner.zip(todo_snapshot),
            calendar: calendar_owner.zip(calendar_snapshot),
            settings_revision: (self.settings_revision.clone(), settings_revision), catalog_revision,
        });
        (actions, projection)
    }
}

struct TodoProjection(Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>);
impl Plugin for TodoProjection {
    fn name(&self) -> &str { "todo" }
    fn description(&self) -> &str { "Todo snapshot" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn search(&self, query: &str) -> Vec<Action> {
        query.strip_prefix("todo list").map(|filter| multi_launcher::plugins::todo::project_todo_list(&self.0.entries, filter)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{Owner, Provider};
    use multi_launcher::actions::Action;
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::omni_search::{OmniAppCatalog, OmniSource};
    use std::{
        collections::{HashMap, HashSet},
        sync::{Arc, Mutex},
    };

    #[test]
    fn omni_saved_settings_and_help_accept_stock_payload_free_actions() {
        use super::{ActivationSource, saved_opener};
        use multi_launcher::plugin::Plugin;
        let mut owner = Owner::default();
        let (generation, _) = owner.begin();
        let settings = multi_launcher::plugins::settings::SettingsPlugin.commands().remove(0);
        let help = multi_launcher::plugins::help::HelpPlugin.search("help").remove(0);
        for (row, provider) in [(settings, "settings"), (help, "help")] {
            let child = OmniSource::App { generation, ordinal: 0 };
            let saved = std::slice::from_ref(&row);
            let enabled = HashSet::from([provider.to_owned()]);
            assert_eq!(saved_opener(&child, &row, saved, &owner, Some(&enabled), None,
                ActivationSource::Click).map(|entry| entry.0), Some(provider));
        }
    }

    #[test]
    fn omni_saved_opener_requires_exact_live_saved_ordinal_and_passive_command() {
        use super::{ActivationSource, saved_opener};
        let mut owner = Owner::default();
        let (generation, _) = owner.begin();
        let child = OmniSource::App { generation, ordinal: 0 };
        let action = |wire: &str| Action {
            label: "Same label".into(), desc: "Tool".into(), action: wire.into(), args: None,
        };
        for (wire, id) in [
            ("hash:open", "hash_generator"), ("activity:open", "activity"),
            ("regex:open", "regex_tester"), ("xml:open", "xml_toolkit"),
            ("json_utility:open", "json_utility"), ("markdown:studio", "markdown_studio"),
            ("diagram:studio", "diagram_studio"),
            ("settings:dialog", "settings"), ("help:show", "help"),
        ] {
            let row = action(wire);
            let saved = std::slice::from_ref(&row);
            let denied = HashMap::from([(id.to_owned(), Vec::new())]);
            for source in [ActivationSource::Click, ActivationSource::Enter] {
                assert_eq!(saved_opener(&child, &row, saved, &owner, None, None, source).map(|v| v.0), Some(id));
                assert!(saved_opener(&child, &row, saved, &owner, Some(&HashSet::new()), None, source).is_none());
                assert!(saved_opener(&child, &row, saved, &owner, None, Some(&denied), source).is_none());
            }
        }
        let row = action("regex:open");
        let click = ActivationSource::Click;
        let saved = [action("hash:open"), row.clone()];
        assert!(saved_opener(&child, &row, &saved, &owner, None, None, click).is_none());
        assert!(saved_opener(&child, &row, &[], &owner, None, None, click).is_none());
        for bad in [
            Action { args: Some("{}".into()), ..row.clone() }, action("json_utility:minify"),
            action("settings:search"), action("query:help"),
            action("screen_draw:toolbar"), action("queryexec:hash"),
        ] {
            assert!(saved_opener(&child, &bad, std::slice::from_ref(&bad), &owner, None, None, click).is_none());
        }
        owner.retire();
        assert!(saved_opener(&child, &row, std::slice::from_ref(&row), &owner, None, None, click).is_none());
    }

    #[test]
    fn omni_saved_opener_rejects_replaced_catalog_and_disabled_apps() {
        let provider = Provider::new(None, None, Arc::new(Default::default()), Arc::new(Default::default()));
        let row = Action { label: "My regex".into(), desc: "Tool".into(), action: "regex:open".into(), args: None };
        let catalog = Arc::new(OmniAppCatalog::build(Arc::new(vec![row.clone()]), 7, || true).unwrap());
        let child = OmniSource::App { generation: 7, ordinal: 0 };
        provider.install(Some(catalog.clone()));
        provider.search("o");
        assert!(provider.saved_app_current("o", &row, &child));
        assert!(!provider.saved_app_current("o", &row, &OmniSource::Bookmark));
        provider.install(Some(catalog));
        assert!(!provider.saved_app_current("o", &row, &child));
        provider.search("o");
        let mut settings = provider.settings();
        settings.include_apps = false;
        provider.apply_categories(settings);
        assert!(!provider.saved_app_current("o", &row, &child));
    }

    #[test]
    fn membership_retirement_revokes_projections_and_builds_until_fresh_reenable() {
        let provider = Provider::new(None, None, Arc::new(Default::default()), Arc::new(Default::default()));
        let action = Action { label: "Editor".into(), desc: "App".into(), action: "editor.exe".into(), args: None };
        let mut owner = Owner::default();
        let (generation, authority) = owner.begin();
        provider.install(Some(Arc::new(OmniAppCatalog::build(Arc::new(vec![action.clone()]), generation, || true).unwrap())));
        provider.search("o");
        let projection = provider.projection("o").unwrap();
        assert!(projection.source_for(&action).is_some());
        owner.retire();
        provider.retire_membership();
        assert!(!authority.load(std::sync::atomic::Ordering::Acquire));
        assert!(!owner.settle_build(generation, &authority));
        assert!(!provider.catalog_ready());
        assert!(provider.projection("o").is_none());
        assert!(projection.source_for(&action).is_none());
        let (fresh, fresh_authority) = owner.begin();
        assert!(!owner.settle_build(generation, &authority));
        assert!(owner.settle_build(fresh, &fresh_authority));
        provider.install(Some(Arc::new(OmniAppCatalog::build(Arc::new(vec![action.clone()]), fresh, || true).unwrap())));
        provider.search("o");
        assert!(provider.source_for("o", &action).is_some());
        assert!(projection.source_for(&action).is_none());
    }

    #[test]
    fn cold_catalog_requires_exact_live_build_and_complete_other_sources() {
        use multi_launcher::plugins::omni_search::OmniSearchSettings;
        let mut owner = Owner::default();
        assert!(owner.building_app_lease().is_none());
        let (old_generation, old) = owner.begin();
        let (generation, authority) = owner.begin();
        assert!(!owner.settle_build(old_generation, &old));
        assert!(!owner.settle_build(generation, &old));
        assert!(owner.building_app_lease().is_some_and(|(current, receipt)| current == generation && Arc::ptr_eq(&receipt, &authority)));
        let provider = Provider::new(None, None, Arc::new(Default::default()), Arc::new(Default::default()));
        provider.apply_categories(OmniSearchSettings { include_apps: true, include_notes: false,
            include_todos: false, include_calendar: false, include_folders: false, include_bookmarks: false });
        provider.search("o witness");
        let cold = provider.cold_app_projection("o witness").unwrap();
        assert!(provider.terminal_projection("o witness").is_none());
        assert!(owner.settle_build(generation, &authority));
        assert!(!owner.settle_build(generation, &authority));
        assert!(owner.building_app_lease().is_none());
        provider.install(Some(Arc::new(OmniAppCatalog::build(Arc::new(Vec::new()), generation, || true).unwrap())));
        provider.search("o witness");
        let terminal = provider.terminal_projection("o witness").unwrap();
        assert!(cold.same_other_sources(&terminal));
        assert!(provider.cold_app_projection("o witness").is_none());
        provider.install(None);
        let mut settings = provider.settings(); settings.include_calendar = true;
        provider.apply_categories(settings);
        provider.search("o witness");
        assert!(provider.cold_app_projection("o witness").is_none());
    }

    #[test]
    fn association_watch_coalesces_both_sources_and_closes_one_receiver() {
        use super::{AssociationWatch, Source};
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        let watch = Arc::new(AssociationWatch::default());
        let folder = watch.callback(Source::Folder);
        let bookmark = watch.callback(Source::Bookmark);
        let mut cx = Context::from_waker(Waker::noop());
        let poll = |cx: &mut Context<'_>| std::pin::pin!(watch.signal.wait()).poll(cx);
        assert_eq!(poll(&mut cx), Poll::Pending);
        folder();
        folder();
        bookmark();
        assert_eq!(poll(&mut cx), Poll::Ready(true));
        let both = watch.drain();
        assert!(both.has(Source::Folder) && both.has(Source::Bookmark));
        assert_eq!(watch.drain().0, 0);
        assert_eq!(poll(&mut cx), Poll::Pending);
        bookmark();
        assert_eq!(poll(&mut cx), Poll::Ready(true));
        let one = watch.drain();
        assert!(!one.has(Source::Folder) && one.has(Source::Bookmark));
        watch.close();
        assert_eq!(poll(&mut cx), Poll::Ready(false));
    }

    #[test]
    fn association_watch_distinguishes_direct_queries_from_omni_categories_and_static_commands() {
        use super::{Changes, Source};
        let folder = Changes(Source::Folder as u8);
        let bookmark = Changes(Source::Bookmark as u8);
        let mut settings = super::OmniSearchSettings::default();
        let direct = HashSet::from(["folders".to_owned(), "bookmarks".to_owned()]);
        let omni_off = HashMap::from([("omni_search".to_owned(), Vec::new())]);
        let direct_off = HashMap::from([("folders".to_owned(), Vec::new()), ("bookmarks".to_owned(), Vec::new())]);
        for (source, other, queries) in [
            (folder, bookmark, ["f", "F list", "kind:folder f mux", "f rm dev"]),
            (bookmark, folder, ["bm list", "BM mux", "bm list dev !id:other", "bm rm dev"]),
        ] {
            for query in queries {
                assert!(source.affects_query(query, &settings, Some(&direct), Some(&omni_off)), "{query}");
                assert!(!other.affects_query(query, &settings, None, None), "{query}");
                assert!(!source.affects_query(query, &settings, Some(&HashSet::new()), None));
                assert!(!source.affects_query(query, &settings, None, Some(&direct_off)));
            }
            assert!(source.affects_query("kind:app O shared", &settings, None, Some(&direct_off)));
            assert!(!source.affects_query("o shared", &settings, Some(&direct), None));
            assert!(!source.affects_query("o shared", &settings, None, Some(&omni_off)));
            for unrelated in ["", "files", "bm", "bm add", "bm add example.org", "f add C:/dev",
                "app mux", "mux", "note list", "g f list"] {
                assert!(!source.affects_query(unrelated, &settings, None, None), "{unrelated}");
            }
        }
        settings.include_folders = false;
        assert!(!folder.affects_query("o", &settings, None, None));
        assert!(bookmark.affects_query("o", &settings, None, None));
        settings.include_bookmarks = false;
        assert!(!bookmark.affects_query("o", &settings, None, None));
        assert!(bookmark.affects_query("bm list", &settings, None, None));
    }

    #[test]
    fn association_watch_updates_exact_app_aliases_without_retargeting_stale_rows() {
        use super::super::{LauncherSearchResults, tests::completion_catalog};
        let action = Action { label: "Saved".into(), desc: "Local".into(),
            action: "https://target.invalid/reference".into(), args: None };
        let mut catalog = completion_catalog(vec![action.clone()], true, None);
        let aliases = |alias: Option<&str>| HashMap::from([(action.action.clone(), alias.map(str::to_owned))]);
        let query = "app MuxWitness";
        assert!(!catalog.apply_association_aliases("muxwitness", None, Some(aliases(Some("muxwitness")))));
        assert!(catalog.compose("muxwitness", Vec::new(), true).is_empty());
        let mut results = LauncherSearchResults::default();
        results.replace(query.into(), catalog.compose(query, Vec::new(), true), Default::default(), 2);
        let generation = results.generation;
        assert_eq!(results.resolve_result(generation, 0, query).unwrap().action, action);
        assert!(!catalog.apply_association_aliases(query, None, Some(aliases(Some("muxwitness")))));
        assert!(!catalog.apply_association_aliases("app muxwitness id:unrelated", Some(aliases(None)), None));
        assert!(catalog.compose(query, Vec::new(), true).is_empty());
        // Removing the explicit Folder entry unmasks the Bookmark alias.
        assert!(catalog.apply_association_aliases(query, Some(HashMap::new()), None));
        assert_eq!(catalog.compose(query, Vec::new(), true)[0].action, action);
        assert!(catalog.apply_association_aliases(query, None, Some(aliases(Some("changed")))));
        results.replace(query.into(), catalog.compose(query, Vec::new(), true), Default::default(), 2);
        assert!(results.actions.is_empty());
        assert!(results.resolve_result(generation, 0, query).is_none());
        catalog.match_exact = false;
        catalog.fuzzy_weight = 0.75;
        assert!(!catalog.apply_association_aliases(query, None, Some(aliases(Some("muxwitness")))));
        catalog.fuzzy_weight = 0.0;
        assert!(catalog.apply_association_aliases(query, None, Some(HashMap::new())));
    }

    #[test]
    fn alias_children_follow_omni_gate_independent_of_direct_search() {
        let settings = multi_launcher::plugins::omni_search::OmniSearchSettings::default();
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let capabilities = HashMap::from([("folders".to_owned(), Vec::new()), ("bookmarks".to_owned(), Vec::new())]);
        assert!(super::child_enabled(&OmniSource::Folder, &settings, Some(&enabled), Some(&capabilities)));
        assert!(super::child_enabled(&OmniSource::Bookmark, &settings, Some(&enabled), Some(&capabilities)));
        let mut no_folder = settings.clone(); no_folder.include_folders = false;
        assert!(!super::child_enabled(&OmniSource::Folder, &no_folder, Some(&enabled), Some(&capabilities)));
        assert!(!super::child_enabled(&OmniSource::Bookmark, &settings, Some(&HashSet::new()), None));
        let no_omni_search = HashMap::from([("omni_search".to_owned(), Vec::new())]);
        assert!(!super::child_enabled(&OmniSource::Folder, &settings, Some(&enabled), Some(&no_omni_search)));
    }

    #[test]
    fn apps_only_query_does_not_mix_in_installed_folder_rows_or_replace_search() {
        use multi_launcher::plugins::folders;
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("folders.json");
        let store = store.to_str().unwrap();
        folders::save_folders(store, &[folders::FolderEntry {
            label: "shared folder".into(),
            path: dir.path().join("shared").to_string_lossy().into_owned(),
            alias: None,
        }]).unwrap();
        let provider = Provider::new(
            Some(Arc::new(folders::FoldersPlugin::new_for_path_with_wake(store, None))),
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(Default::default()),
        );
        let app = Action {
            label: "shared document".into(), desc: "muxdoc".into(),
            action: dir.path().join("shared.txt").to_string_lossy().into_owned(), args: None,
        };
        provider.install(Some(Arc::new(
            OmniAppCatalog::build(Arc::new(vec![app.clone()]), 19, || true).unwrap(),
        )));
        let all = provider.search("o shared");
        let original = provider.projection("o shared").unwrap();
        assert!(all.iter().any(|row| original.source_for(row) == Some(OmniSource::Folder)));
        let (apps, receipt) = provider.project_query_list("o list shared").unwrap();
        assert_eq!(apps, [app.clone()]);
        assert_eq!(receipt.source_for(&app), Some(OmniSource::App { generation: 19, ordinal: 0 }));
        assert!(Arc::ptr_eq(&original, &provider.projection("o shared").unwrap()));
        assert!(provider.projection("o list shared").is_none());
    }

    #[test]
    fn watched_folder_alias_requires_original_projection_and_live_omni_category() {
        use multi_launcher::plugins::folders;
        let dir = tempfile::tempdir().unwrap();
        let folder_path = dir.path().join("folders.json");
        let folder_store = folder_path.to_str().unwrap();
        folders::save_folders(
            folder_store,
            &[folders::FolderEntry {
                label: "shared folder".into(),
                path: dir.path().join("shared").to_string_lossy().into_owned(),
                alias: None,
            }],
        )
        .unwrap();
        let folder = Arc::new(folders::FoldersPlugin::new_for_path_with_wake(
            folder_store,
            Some(Arc::new(|| {})),
        ));
        let provider = Provider::new(
            Some(folder),
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(super::super::search_providers::NoteSnapshots::default()),
        );
        let actions = provider.search("o shared");
        let projection = provider.projection("o shared").unwrap();
        let folder = actions
            .iter()
            .find(|action| projection.source_for(action) == Some(OmniSource::Folder))
            .unwrap();
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let caps = HashMap::from([
            ("folders".to_owned(), Vec::new()),
            ("bookmarks".to_owned(), Vec::new()),
        ]);
        assert!(provider.child_is_current(
            "o shared",
            folder,
            OmniSource::Folder,
            &projection,
            Some(&enabled),
            Some(&caps)
        ));
        assert!(!provider.child_is_current(
            "o shared",
            folder,
            OmniSource::Bookmark,
            &projection,
            Some(&enabled),
            Some(&caps)
        ));
        assert!(!provider.child_is_current(
            "o other",
            folder,
            OmniSource::Folder,
            &projection,
            Some(&enabled),
            Some(&caps)
        ));
        let mut settings = provider.settings();
        settings.include_folders = false;
        assert!(provider.apply_categories(settings));
        assert!(!projection.settings_current());
        assert!(!provider.child_is_current(
            "o shared",
            folder,
            OmniSource::Folder,
            &projection,
            Some(&enabled),
            Some(&caps)
        ));
    }

    #[test]
    fn calendar_omni_projects_stock_routes_without_direct_calendar_gate() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let provider = Provider::new(None, None, Arc::new(Mutex::new(None)), Arc::new(super::super::search_providers::NoteSnapshots::default()));
        provider.attach_calendar(Arc::new(Mutex::new(Some(Ok(owner.clone())))));
        let enabled = HashSet::from(["omni_search".to_owned()]);
        for query in ["o", "o list"] {
            let rows = super::super::search_providers::search_routed([&provider as &dyn Plugin], query, Some(&enabled), None);
            assert!(rows.iter().any(|(_, action)| action.action == "calendar:open"));
            assert!(rows.iter().any(|(_, action)| action.action == "calendar:upcoming"));
        }
        let rows = provider.search("o café");
        let row = rows.iter().find(|action| action.action == "calendar:search:café").unwrap();
        let projection = provider.projection("o café").unwrap();
        assert!(projection.calendar_for(row).is_some());
        provider.configure(Some(&serde_json::json!({"include_calendar": false})));
        assert!(projection.calendar_for(row).is_none());
        assert!(provider.search("o café").iter().all(|action| !action.action.starts_with("calendar:")));
        owner.shutdown();
    }

    #[test]
    fn todo_projection_uses_snapshot_and_own_omni_gate() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("todo.json"), br#"[{"id":"one","text":"Caf\u00e9 task","done":false,"priority":2,"tags":[],"entity_refs":[]},{"id":"","text":"blank","done":false},{"id":"dupe","text":"duplicate one","done":false},{"id":"dupe","text":"duplicate two","done":true},{"id":"other","text":"ambiguous","done":false,"extra":1,"extra":2}]"#).unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = multi_launcher::plugins::todo::CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let provider = Provider::new(None, None, Arc::new(Mutex::new(None)), Arc::new(super::super::search_providers::NoteSnapshots::default()));
        provider.attach_todos(Arc::new(Mutex::new(Some(Ok(owner.clone())))));
        assert_eq!(owner.snapshot().entries.len(), 5);
        assert_eq!(provider.search("o").len(), 1);
        let rows = provider.search("o Café");
        assert_eq!(rows.len(), 1);
        let projection = provider.projection("o Café").unwrap();
        assert_eq!(projection.source_for(&rows[0]), Some(OmniSource::Todo));
        assert!(projection.todo_for(&rows[0]).is_some());
        let enabled = HashSet::from(["omni_search".to_owned()]);
        assert_eq!(super::super::search_providers::search_routed([&provider as &dyn Plugin], "o Café", Some(&enabled), None).len(), 1);
        let (_, receipt, _, _) = projection.todo_for(&rows[0]).unwrap();
        let original = owner.snapshot();
        let acknowledged = owner.toggle(&receipt, || true).unwrap();
        assert!(!Arc::ptr_eq(&original, &acknowledged));
        assert!(!provider.todo_settlement_current(&rows[0], &projection, &owner, &original));
        assert!(provider.todo_settlement_current(&rows[0], &projection, &owner, &acknowledged));
        assert!(projection.todo_for(&rows[0]).is_none());
        assert!(owner.toggle(&receipt, || true).is_err());
        provider.configure(Some(&serde_json::json!({"include_todos": false})));
        assert!(!provider.todo_settlement_current(&rows[0], &projection, &owner, &acknowledged));
        assert!(projection.todo_for(&rows[0]).is_none());
        assert!(provider.search("o Café").is_empty());
        owner.shutdown();
    }

    #[test]
    fn category_updates_revoke_old_projection_across_off_on() {
        let provider = Provider::new(None, None, Arc::new(Mutex::new(None)), Arc::new(super::super::search_providers::NoteSnapshots::default()));
        provider.search("o");
        let before = provider.projection("o").unwrap();
        let original = provider.settings();
        let mut disabled = original.clone(); disabled.include_calendar = false;
        assert!(provider.apply_categories(disabled));
        assert!(provider.projection("o").is_none());
        assert_ne!(before.settings_revision.0.load(std::sync::atomic::Ordering::Acquire), before.settings_revision.1);
        provider.search("o");
        let middle = provider.projection("o").unwrap();
        assert!(provider.apply_categories(original.clone()));
        assert_ne!(middle.settings_revision.0.load(std::sync::atomic::Ordering::Acquire), middle.settings_revision.1);
        assert!(!provider.apply_categories(original));
        provider.search("o");
        assert!(provider.projection("o").is_some());
    }

    #[test]
    fn omni_note_gate_does_not_depend_on_direct_notes_search() {
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let caps = HashMap::from([("notes".to_owned(), Vec::new())]);
        assert!(super::notes_enabled(Some(&enabled), Some(&caps), true));
        assert!(!super::notes_enabled(Some(&enabled), Some(&caps), false));
        assert!(!super::notes_enabled(Some(&HashSet::new()), None, true));
        let omni_disabled = HashMap::from([("omni_search".to_owned(), Vec::new())]);
        assert!(!super::notes_enabled(
            Some(&enabled),
            Some(&omni_disabled),
            true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn app_child_accepts_indexed_and_saved_windows_shapes() {
        let source = OmniSource::App {
            generation: 1,
            ordinal: 0,
        };
        let action = |path: &str| Action {
            label: "Target".into(),
            desc: path.into(),
            action: path.into(),
            args: None,
        };
        assert!(super::supported_child(
            &source,
            &action(r"\\?\C:\Apps\Editor.exe")
        ));
        assert!(super::supported_child(&source, &action(r"C:\Data")));
        assert!(super::supported_child(
            &source,
            &action(r"C:\Apps\Editor.lnk")
        ));
        assert!(!super::supported_child(
            &source,
            &action(r"\\.\C:\Apps\Editor.lnk")
        ));
    }

    #[test]
    fn projection_retains_exact_action_and_current_catalog_generation() {
        let provider = Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(super::super::search_providers::NoteSnapshots::default()),
        );
        let action = Action {
            label: "Editor".into(),
            desc: "App".into(),
            action: "editor.exe".into(),
            args: Some("--one".into()),
        };
        let catalog = OmniAppCatalog::build(Arc::new(vec![action.clone()]), 9, || true).unwrap();
        provider.install(Some(Arc::new(catalog)));
        assert_eq!(provider.search("o"), vec![action.clone()]);
        assert_eq!(
            provider.source_for("o", &action),
            Some(OmniSource::App {
                generation: 9,
                ordinal: 0
            })
        );
        let mut forged = action.clone();
        forged.args = Some("--two".into());
        assert!(provider.source_for("o", &forged).is_none());
        assert!(provider.source_for("o other", &action).is_none());
        let mut owner = Owner::default();
        let (first, old) = owner.begin();
        let (second, _) = owner.begin();
        assert!(!old.load(std::sync::atomic::Ordering::Acquire));
        assert!(owner.authority(first).is_none());
        assert!(owner.authority(second).is_some());
    }

    #[::core::prelude::v1::test]
    fn gesture_launch_projection_requires_exact_complete_current_source() {
        let provider = Provider::new(None, None, Arc::new(Default::default()), Arc::new(Default::default()));
        let mut settings = multi_launcher::plugins::omni_search::OmniSearchSettings::default();
        settings.include_notes = false;
        settings.include_todos = false;
        settings.include_calendar = false;
        settings.include_folders = false;
        settings.include_bookmarks = false;
        provider.apply_categories(settings.clone());
        let action = Action { label: "Editor".into(), desc: "App".into(), action: "editor.exe".into(), args: Some("--one".into()) };
        provider.install(Some(Arc::new(OmniAppCatalog::build(Arc::new(vec![action.clone()]), 12, || true).unwrap())));
        provider.search("o");
        let issued = provider.terminal_projection("o").unwrap();
        let source = OmniSource::App { generation: 12, ordinal: 0 };
        assert!(provider.launch_projection_current("o", &action, &source, &issued));
        let mut forged = action.clone();
        forged.args = Some("--two".into());
        assert!(!provider.launch_projection_current("o", &forged, &source, &issued));
        assert!(!provider.launch_projection_current("o", &action, &OmniSource::Folder, &issued));
        assert!(!provider.launch_projection_current("other", &action, &source, &issued));
        settings.include_apps = false;
        provider.apply_categories(settings);
        assert!(!provider.launch_projection_current("o", &action, &source, &issued));
    }

    #[::core::prelude::v1::test]
    fn gesture_launch_folder_and_bookmark_keep_child_and_projection_identity() {
        use multi_launcher::plugins::{bookmarks, folders};
        let dir = tempfile::tempdir().unwrap();
        let fp = dir.path().join("folders.json");
        let bp = dir.path().join("bookmarks.json");
        folders::save_folders(fp.to_str().unwrap(), &[folders::FolderEntry {
            label: "shared".into(), path: dir.path().join("shared").to_string_lossy().into_owned(), alias: None,
        }]).unwrap();
        bookmarks::save_bookmarks(bp.to_str().unwrap(), &[bookmarks::BookmarkEntry {
            url: "https://example.com/shared".into(), alias: Some("shared".into()),
        }]).unwrap();
        let provider = Provider::new(
            Some(Arc::new(folders::FoldersPlugin::new_for_path_with_wake(fp.to_str().unwrap(), Some(Arc::new(|| {}))))),
            Some(Arc::new(bookmarks::BookmarksPlugin::new_for_path_with_wake(bp.to_str().unwrap(), Some(Arc::new(|| {}))))),
            Arc::new(Default::default()), Arc::new(Default::default()),
        );
        let mut settings = multi_launcher::plugins::omni_search::OmniSearchSettings::default();
        settings.include_apps = false;
        settings.include_notes = false;
        settings.include_todos = false;
        settings.include_calendar = false;
        provider.apply_categories(settings);
        let rows = provider.search("o shared");
        let projection = provider.terminal_projection("o shared").unwrap();
        for source in [OmniSource::Folder, OmniSource::Bookmark] {
            let row = rows.iter().find(|row| projection.source_for(row) == Some(source.clone())).unwrap();
            assert!(provider.launch_projection_current("o shared", row, &source, &projection));
            let mut forged = row.clone();
            forged.args = Some("changed".into());
            assert!(!provider.launch_projection_current("o shared", &forged, &source, &projection));
        }
        provider.search("o other");
        let source = OmniSource::Folder;
        let row = rows.iter().find(|row| projection.source_for(row) == Some(source.clone())).unwrap();
        assert!(!provider.launch_projection_current("o shared", row, &source, &projection));
    }

    #[test]
    fn omni_routing_obeys_its_own_search_capability() {
        let provider = Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(super::super::search_providers::NoteSnapshots::default()),
        );
        provider.install(Some(Arc::new(
            OmniAppCatalog::build(
                Arc::new(vec![Action {
                    label: "Editor".into(),
                    desc: "App".into(),
                    action: "editor.exe".into(),
                    args: None,
                }]),
                1,
                || true,
            )
            .unwrap(),
        )));
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let routed = |enabled: Option<&HashSet<String>>,
                      caps: Option<&HashMap<String, Vec<String>>>| {
            super::super::search_providers::search_routed(
                [&provider as &dyn Plugin],
                "o",
                enabled,
                caps,
            )
        };
        assert_eq!(routed(Some(&enabled), None).len(), 1);
        assert!(routed(Some(&HashSet::new()), None).is_empty());
        assert!(
            routed(
                Some(&enabled),
                Some(&HashMap::from([("omni_search".into(), vec![])]))
            )
            .is_empty()
        );
    }

    #[test]
    fn exact_postfilter_rejects_subsequence_only_omni_result() {
        use fuzzy_matcher::skim::SkimMatcherV2;
        use multi_launcher::actions::search::{CachedSearchEntry, score_provider_candidate};
        let action = Action {
            label: "Primary Alpha".into(),
            desc: "Application".into(),
            action: "alpha.exe".into(),
            args: None,
        };
        let provider = Provider::new(
            None,
            None,
            Arc::new(Mutex::new(None)),
            Arc::new(super::super::search_providers::NoteSnapshots::default()),
        );
        provider.install(Some(Arc::new(
            OmniAppCatalog::build(Arc::new(vec![action.clone()]), 1, || true).unwrap(),
        )));
        assert_eq!(provider.search("o prmry"), vec![action.clone()]);
        assert!(
            score_provider_candidate(
                &action,
                &CachedSearchEntry::from_action(&action),
                "o prmry",
                "prmry",
                true,
                false,
                &SkimMatcherV2::default(),
                1.0,
                &HashMap::new(),
                &HashMap::new()
            )
            .is_none()
        );
    }
}
