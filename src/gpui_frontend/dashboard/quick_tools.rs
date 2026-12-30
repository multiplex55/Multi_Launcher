//! Auto-submit is one Dashboard action, including the first Search publication.
//! No provider callback or later editor event holds activation authority.
use super::*;

fn execute_outcome(action: &Action) -> Option<CommandOutcome> {
    let invocation = parse_command(action.clone(), None, ActivationSource::Dashboard).ok()?;
    let Command::Query(command @ QueryCommand::ExecuteFirst { .. }) = invocation.command else {
        return None;
    };
    let mut outcome = handle_query(&command, invocation.source);
    if outcome.activate_first_result.take() != Some(ActivationSource::Dashboard) {
        return None;
    }
    let query = query_set_outcome_text(&outcome)?;
    (!query.trim().is_empty() && !query.contains('\0')).then_some(outcome)
}

/// A replace_all Change is still queued after the synchronous Search publication.
/// This receipt can only suppress that echo. It cannot execute a result.
pub(super) struct SearchEcho {
    query: String,
    generation: u64,
}

impl SearchEcho {
    fn new(query: String, generation: u64) -> Self {
        Self { query, generation }
    }

    fn consume(slot: &mut Option<Self>, query: &str, generation: u64) -> bool {
        slot.take().is_some_and(|echo| echo.generation == generation && echo.query == query)
    }

    fn adopt_adjacent_publication(&mut self, query: &str, provisional: u64, terminal: u64) {
        if adjacent_publication_matches(query, provisional, &self.query, self.generation, terminal) {
            self.generation = terminal;
        }
    }
}

struct Submission {
    query: String,
    generation: u64,
    dashboard_epoch: u64,
    command_epoch: u64,
    omni: Option<Arc<omni_search::Projection>>,
    omni_basis: Option<OmniBasis>,
    copy_witness: Option<CopyWitness>,
}

#[derive(Clone)]
struct CopyWitness {
    source: Arc<Source>, painted: Arc<Snapshot>, slot: SlotIdentity,
    index: usize, occurrence: usize, action: Action,
}

impl CopyWitness {
    fn current(&self) -> bool {
        claim_submitted_tool(&self.source, &self.source, &self.painted, &self.slot,
            self.index, self.occurrence, &self.action)
    }
}

fn static_copy_row(row: &LauncherSearchResult, query: &str) -> Option<(&'static str, String)> {
    let LauncherResultOrigin::Provider(name) = &row.origin else { return None; };
    match name.as_str() {
        "text_case" if text_emoji_search::is_current("text_case", query, &row.action, None, None) => {
            let text = text_emoji_search::classify("text_case", &row.action)?;
            (!text.contains('\0')).then(|| ("text_case", text.to_owned()))
        }
        "unit_convert" if unit_convert_search::is_current(query, &row.action, None, None) => {
            let unit_convert_search::UnitRoute::Copy(text) = unit_convert_search::classify("unit_convert", &row.action)? else { return None; };
            (!text.contains('\0')).then_some(("unit_convert", text))
        }
        _ => None,
    }
}

fn quick_tool_provider_enabled(name: &str, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled.is_none_or(|plugins| plugins.contains(name))
        && multi_launcher::settings::provider_search_capability_enabled(caps, name)
}

fn saved_row_current(row: &LauncherSearchResult, saved: &[Action], verified_folders: &[Action]) -> bool {
    row.origin == LauncherResultOrigin::Saved && saved.contains(&row.action)
        && (row.saved_search_document(verified_folders).is_some()
            || saved_folder::candidate(&row.action).is_none()
            || verified_folders.contains(&row.action))
}

struct QuickSearchBasis {
    configuration: radial_runtime::query::QueryConfigurationWitness,
    enabled: Option<HashSet<String>>,
    capabilities: Option<HashMap<String, Vec<String>>>,
    canonical_revision: u64,
    index_generation: Option<u64>,
    ranking: (bool, f32, f32),
    associations: (u64, u64),
}

impl QuickSearchBasis {
    fn capture(root: &RootWindow) -> Self {
        Self { configuration: radial_runtime::query::QueryConfigurationWitness::capture(root),
            enabled: root.enabled_plugins.clone(), capabilities: root.enabled_capabilities.clone(),
            canonical_revision: root.search_catalog.canonical_revision, index_generation: root.search_catalog.index_generation,
            ranking: (root.search_catalog.match_exact, root.search_catalog.fuzzy_weight, root.search_catalog.usage_weight),
            associations: OmniBasis::association_stamp(&root.search_catalog.providers.association_watch) }
    }
    fn current(&self, root: &RootWindow) -> bool {
        self.configuration.current() && self.enabled == root.enabled_plugins && self.capabilities == root.enabled_capabilities
            && self.canonical_revision == root.search_catalog.canonical_revision && self.index_generation == root.search_catalog.index_generation
            && self.ranking == (root.search_catalog.match_exact, root.search_catalog.fuzzy_weight, root.search_catalog.usage_weight)
            && self.associations == OmniBasis::association_stamp(&root.search_catalog.providers.association_watch)
            && root.plugin_membership_pending.is_none()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct OmniBasis {
    catalog: (u64, u64),
    associations: (u64, u64),
    enabled: Option<HashSet<String>>,
    capabilities: Option<HashMap<String, Vec<String>>>,
    canonical_revision: u64,
    index_generation: Option<u64>,
}

impl OmniBasis {
    fn association_stamp(watch: &omni_search::AssociationWatch) -> (u64, u64) {
        (watch.folders_revision.load(Ordering::Acquire), watch.bookmarks_revision.load(Ordering::Acquire))
    }
    fn completed_catalog(&self) -> Self {
        let mut expected = self.clone();
        expected.catalog.0 = expected.catalog.0.wrapping_add(1);
        expected
    }
}

fn omni_row_supported(projection: &omni_search::Projection, row: &LauncherSearchResult) -> bool {
    let Some(child) = projection.source_for(&row.action) else { return false; };
    match &row.origin {
        LauncherResultOrigin::Omni(source) => *source == child,
        LauncherResultOrigin::OmniNote { version, note } => child == multi_launcher::plugins::omni_search::OmniSource::Note && projection.note_for(&row.action)
            .is_some_and(|(current, selected)| current == *version && Arc::ptr_eq(&selected, note)),
        _ => false,
    }
}

pub(super) struct PendingCalculator {
    submission: Submission,
    painted: Arc<Snapshot>,
    source: Arc<Source>,
    slot: SlotIdentity,
    index: usize,
    occurrence: usize,
    action: Action,
    native: NativeWindow,
    revision: u64,
    focus: FocusHandle,
    focus_live: Arc<AtomicBool>,
    _focus_guard: Subscription,
    settings: Option<serde_json::Value>,
    enabled: Option<HashSet<String>>,
    capabilities: Option<HashMap<String, Vec<String>>>,
    canonical_revision: u64,
    index_generation: Option<u64>,
    published: bool,
}

pub(in crate::gpui_frontend) struct PendingOmni {
    submission: Submission,
    painted: Arc<Snapshot>,
    source: Arc<Source>,
    slot: SlotIdentity,
    index: usize,
    occurrence: usize,
    action: Action,
    native: NativeWindow,
    revision: u64,
    focus: FocusHandle,
    focus_live: Arc<AtomicBool>,
    _focus_guard: Subscription,
    owner_generation: u64,
    authority: Arc<AtomicBool>,
    original_projection: Arc<omni_search::Projection>,
    basis: OmniBasis,
}

pub(in crate::gpui_frontend) type PendingWindow = PendingSearch<window_search::SearchRequest>;
pub(in crate::gpui_frontend) type PendingFile = PendingSearch<file_search::ProbeIdentity>;
pub(in crate::gpui_frontend) type PendingTempfile = PendingSearch<tempfile_search::SearchReceipt>;
pub(in crate::gpui_frontend) type PendingProjection = PendingSearch<ProjectionOwner>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum ProjectionOwner { Relationship, NamedMacro, Missing }

pub(in crate::gpui_frontend) struct PendingSearch<Owner> {
    submission: Submission,
    painted: Arc<Snapshot>,
    source: Arc<Source>,
    slot: SlotIdentity,
    index: usize,
    occurrence: usize,
    action: Action,
    native: NativeWindow,
    revision: u64,
    focus: FocusHandle,
    focus_live: Arc<AtomicBool>,
    _focus_guard: Subscription,
    owner: Owner,
    basis: QuickSearchBasis,
    file_settings: Option<multi_launcher::file_search::settings::FileSearchSettings>,
    missing_membership: Option<missing_search::MembershipWitness>,
}

// Hiding Dashboard wakes the source worker. Its unchanged publication has
// a fresh allocation, while any layout change (even a revert) advances generation.
fn claim_submitted_tool(
    source: &Arc<Source>,
    issued: &Arc<Source>,
    painted: &Snapshot,
    slot: &SlotIdentity,
    index: usize,
    occurrence: usize,
    action: &Action,
) -> bool {
    Arc::ptr_eq(source, issued) && source.claim(|snapshot| {
        matching_tool(snapshot, painted.generation, slot, index, occurrence, action)
            && (std::ptr::eq(snapshot, painted)
                || (snapshot.layout == painted.layout
                    && snapshot.pinned_favorites_stamp == painted.pinned_favorites_stamp
                    && snapshot.pinned_favorites == painted.pinned_favorites))
    })
}

impl<Owner: PartialEq> PendingSearch<Owner> {
    fn configuration_current(&self, root: &RootWindow) -> bool {
        self.basis.current(root)
            && self.file_settings.as_ref().is_none_or(|settings| settings == &root.file_search_settings)
            && self.missing_membership.as_ref().is_none_or(|witness| witness.current())
    }

    fn accept_publication(&mut self, root: &RootWindow, owner: &Owner, query: &str, provisional: u64,
        terminal: u64, provisional_unselected: bool, cx: &App) -> bool {
        if !provisional_unselected || &self.owner != owner
            || !adjacent_publication_matches(query, provisional, &self.submission.query, self.submission.generation, terminal)
            || self.submission.dashboard_epoch != root.dashboard_epoch || self.submission.command_epoch != root.search_command_epoch
            || root.launcher_results.query != query || root.launcher_results.selected.is_some()
            || root.query.read(cx).value().as_str() != query || !self.focus_live.load(Ordering::Acquire)
            || !self.configuration_current(root) { return false; }
        self.submission.generation = terminal;
        true
    }

    fn delivery_current(&self, root: &RootWindow, window: &mut Window, cx: &mut Context<RootWindow>) -> bool {
        let query = &self.submission.query;
        root.launcher_results.generation == self.submission.generation && root.launcher_results.selected.is_none()
            && root.launcher_results.query.as_str() == query.as_str() && root.query.read(cx).value().as_str() == query.as_str()
            && self.submission.dashboard_epoch == root.dashboard_epoch && self.submission.command_epoch == root.search_command_epoch
            && self.configuration_current(root) && self.focus_live.load(Ordering::Acquire) && self.focus.is_focused(window)
            && root.quick_tool_host_current(self.native, self.revision, window, cx)
            && claim_submitted_tool(&root.dashboard_source, &self.source, &self.painted,
                &self.slot, self.index, self.occurrence, &self.action)
            && root.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
    }
}

impl PendingOmni {
    fn expected_basis(&self) -> OmniBasis {
        self.basis.completed_catalog()
    }
}

fn adjacent_publication_matches(query: &str, provisional: u64, expected_query: &str,
    expected_provisional: u64, terminal: u64) -> bool {
    query == expected_query && provisional == expected_provisional
        && terminal == provisional.wrapping_add(1).max(1)
}

enum FirstResult {
    SearchRow,
}

fn offline_tool_provider(name: &str) -> bool {
    matches!(name, "xml_toolkit" | "regex_tester" | "table_utility" | "csv")
}

fn offline_tool_current(
    row: &LauncherSearchResult,
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let LauncherResultOrigin::Provider(name) = &row.origin else { return false; };
    use multi_launcher::plugin::Plugin;
    let plugin: &dyn Plugin = match name.as_str() {
        "xml_toolkit" => &multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin,
        "regex_tester" => &multi_launcher::plugins::regex_tester::RegexTesterPlugin,
        "table_utility" => &multi_launcher::plugins::table_utility::TableUtilityPlugin,
        "csv" => &multi_launcher::plugins::csv::CsvPlugin,
        _ => return false,
    };
    search_providers::search_routed([plugin], query, enabled, caps)
        .iter().any(|(provider, action)| provider == name && action == &row.action)
}

fn provider_row_current(
    row: &LauncherSearchResult, query: &str, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let LauncherResultOrigin::Provider(name) = &row.origin else { return false; };
    if !quick_tool_provider_enabled(name, enabled, caps) { return false; }
    if offline_tool_provider(name) { return offline_tool_current(row, query, enabled, caps); }
    if name == "json_utility" { return json_utility::provider_is_current(query, &row.action, enabled, caps); }
    if name == "favorites" {
        return favorite_search::is_supported(&row.action) || favorite_search::removal_label(&row.action).is_some()
            || search_providers::search_routed(
                [&multi_launcher::plugins::fav::FavBrowsePlugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps,
            ).iter().any(|(provider, action)| provider == name && action == &row.action);
    }
    // Other providers retain their normal Search activation owner, which checks
    // the published typed result before performing an effect.
    true
}

fn row_can_submit(row: &LauncherSearchResult) -> bool {
    // Execute First would recursively submit another result. Passive rows have
    // no activation owner. All other rows go through the normal Search owner.
    !network_search::passive(row)
        && row.action.action != "error"
        && parse_action(&row.action).is_ok_and(|command| {
            !matches!(command, Command::Query(QueryCommand::ExecuteFirst { .. }) | Command::Launcher(_)
                | Command::Clipboard(multi_launcher::commands::ClipboardCommand::CopyGeneratedPassword { .. }))
                && match (&row.origin, &command) {
                    (LauncherResultOrigin::Provider(name), Command::External(_)) =>
                        external_launch::provider_association(&row.origin, &row.action).is_some()
                            || (name == "favorites" && favorite_search::is_supported(&row.action)),
                    (LauncherResultOrigin::CachedCommand, Command::External(_)) => false,
                    (LauncherResultOrigin::Saved, Command::External(_)) => {
                        #[cfg(windows)]
                        if row.saved_shortcut().is_some() { return true; }
                        row.saved_external().is_some() || row.saved_url().is_some()
                            || row.saved_search_document(&[]).is_some() || saved_folder::candidate(&row.action).is_some()
                    }
                    _ => true,
                }
        })
}

impl Submission {
    fn new(query: String, previous: u64, dashboard_epoch: u64, command_epoch: u64) -> Self {
        Self {
            query,
            generation: previous.wrapping_add(1).max(1),
            // apply_launcher_query_change invalidates the former Dashboard body once.
            dashboard_epoch: dashboard_epoch.wrapping_add(1),
            command_epoch,
            omni: None,
            omni_basis: None,
            copy_witness: None,
        }
    }

    fn accept_calculator_publication(&mut self, published: &mut bool, query: &str, provisional: u64, terminal: u64) -> bool {
        if *published || !adjacent_publication_matches(query, provisional, &self.query, self.generation, terminal) {
            return false;
        }
        self.generation = terminal;
        *published = true;
        true
    }

    fn first(
        self,
        results: &LauncherSearchResults,
        terminal: bool,
        dashboard_epoch: u64,
        command_epoch: u64,
    ) -> Result<Option<FirstResult>, &'static str> {
        if self.dashboard_epoch != dashboard_epoch || self.command_epoch != command_epoch {
            return Ok(None);
        }
        if !terminal || process_search::query_is_process(&self.query) || (omni_search::is_omni_query(&self.query) && self.omni.is_none()) {
            return Err("Auto submit is unavailable for this search. Choose a result when ready.");
        }
        if results.generation != self.generation || results.query != self.query
            || results.selected.is_some()
        {
            return Ok(None);
        }
        let Some(row) = results.resolve_result(self.generation, 0, &self.query) else { return Ok(None); };
        if let Some(projection) = self.omni {
            return if row_can_submit(&row) && omni_row_supported(&projection, &row) {
                Ok(Some(FirstResult::SearchRow))
            } else {
                Err("The first result doesn't support auto submit. Choose a result in Search.")
            };
        }
        if row_can_submit(&row) {
            return Ok(Some(FirstResult::SearchRow));
        }
        Err("The first result doesn't support auto submit. Choose a result in Search.")
    }

    fn first_process(&self, results: &LauncherSearchResults, terminal: bool, dashboard_epoch: u64,
        command_epoch: u64) -> Option<LauncherSearchResult> {
        if !terminal || !process_search::query_is_process(&self.query)
            || self.dashboard_epoch != dashboard_epoch || self.command_epoch != command_epoch
            || results.generation != self.generation || results.query != self.query || results.selected.is_some() { return None; }
        results.resolve_result(self.generation, 0, &self.query)
    }
}

impl RootWindow {
    fn quick_tool_omni_basis(&self) -> Option<OmniBasis> {
        if !self.omni_search_enabled() { return None; }
        let providers = &self.search_catalog.providers;
        Some(OmniBasis {
            catalog: providers.omni.catalog_stamp(),
            associations: OmniBasis::association_stamp(&providers.association_watch),
            enabled: self.enabled_plugins.clone(), capabilities: self.enabled_capabilities.clone(),
            canonical_revision: self.search_catalog.canonical_revision,
            index_generation: self.search_catalog.index_generation,
        })
    }

    fn quick_tool_omni_projection(&self, query: &str, cold_apps: bool) -> Option<Arc<omni_search::Projection>> {
        if !self.omni_search_enabled() { return None; }
        let providers = &self.search_catalog.providers;
        if providers.omni.settings().include_notes && (!providers.notes_started.load(Ordering::Acquire)
            || !providers.notes_error.lock().is_ok_and(|error| error.is_none())) { return None; }
        self.omni_search.current_authority()?;
        if cold_apps { providers.omni.cold_app_projection(query) } else { providers.omni.terminal_projection(query) }
    }

    fn quick_tool_terminal_omni(&self, query: &str) -> Option<Arc<omni_search::Projection>> {
        self.quick_tool_omni_projection(query, false)
    }

    fn quick_tool_row_current(&self, row: &LauncherSearchResult, query: &str) -> bool {
        if self.plugin_membership_uncertain || self.plugin_membership_pending.is_some() { return false; }
        let provider_enabled = |name: &str| quick_tool_provider_enabled(name, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref());
        if let LauncherResultOrigin::Provider(name) = &row.origin {
            if !self.search_catalog.providers.plugins().any(|provider| provider.name() == name)
                || !provider_row_current(row, query, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) { return false; }
        }
        match &row.origin {
            LauncherResultOrigin::Provider(name) if name == "random" =>
                self.search_catalog.providers.password_opener.current_row(
                    query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                ) || self.search_catalog.providers.random.receipt(
                    query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                ).is_some(),
            LauncherResultOrigin::Provider(name) if matches!(name.as_str(), "text_case" | "unit_convert") =>
                static_copy_row(row, query).is_some(),
            LauncherResultOrigin::Provider(name) if offline_tool_provider(name) => true,
            LauncherResultOrigin::Saved => saved_row_current(row, self.search_catalog.saved_actions(), &self.search_catalog.verified_folders),
            LauncherResultOrigin::CachedCommand => self.search_catalog.commands.contains(&row.action),
            LauncherResultOrigin::Indexed { .. } => indexed_applications::admitted_result(
                row, self.indexed_applications.snapshot.as_ref(),
                &self.search_catalog.actions[self.search_catalog.saved_count..],
            ).is_some(),
            LauncherResultOrigin::Provider(name) if name == "folders" => {
                !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "folders")
                    && self.search_catalog.providers.folder_row_is_current(
                        query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                    )
            }
            LauncherResultOrigin::Provider(name) if name == "bookmarks" => {
                !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "bookmarks")
                    && self.search_catalog.providers.bookmark_row_is_current(
                        query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                    )
            }
            LauncherResultOrigin::Provider(name) if name == "calculator" => {
                calculation_pad::current_provider(query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                    || calculator_search::classify(name, query, &row.action).is_some()
                    || self.calculator_search.history_result(self.launcher_results.generation, query, &row.action).is_some()
            }
            LauncherResultOrigin::Provider(name) if name == "mkmacro" => self.mkmacro_row_is_current(query, &row.action),
            // The published row retains the provider's typed receipt. Search's
            // activation owner validates it again before performing its action.
            LauncherResultOrigin::Provider(_) => true,
            LauncherResultOrigin::Missing { .. } => provider_enabled("missing"),
            LauncherResultOrigin::History(_) => provider_enabled("history"),
            LauncherResultOrigin::Omni(_) | LauncherResultOrigin::OmniNote { .. } => provider_enabled("omni_search"),
            LauncherResultOrigin::CalendarJump { .. } => provider_enabled("calendar"),
            LauncherResultOrigin::LinkNote(_) => provider_enabled("link"),
            LauncherResultOrigin::Note { .. } | LauncherResultOrigin::NoteRemove { .. }
                | LauncherResultOrigin::NoteNew { .. } => provider_enabled("notes"),
            LauncherResultOrigin::FavoriteRemove(_) => provider_enabled("favorites"),
            LauncherResultOrigin::TodoEdit(_) | LauncherResultOrigin::TodoAdd(_) | LauncherResultOrigin::TodoMutation(_)
                | LauncherResultOrigin::TodoLink(_) => provider_enabled("todo"),
            LauncherResultOrigin::TimerMutation(_) => provider_enabled("timer"),
            LauncherResultOrigin::StopwatchSearch(_) => provider_enabled("stopwatch"),
        }
    }

    pub(in crate::gpui_frontend) fn consume_quick_tool_search_echo(&mut self, query: &str) -> bool {
        SearchEcho::consume(
            &mut self.dashboard_ui.quick_tool_echo, query, self.launcher_results.generation,
        )
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_pending_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_calculator = None;
        self.dashboard_ui.pending_quick_tool_omni = None;
        self.dashboard_ui.pending_quick_tool_window = None;
        self.dashboard_ui.pending_quick_tool_file = None;
        self.dashboard_ui.pending_quick_tool_tempfile = None;
        self.dashboard_ui.pending_quick_tool_projection = None;
    }

    // The Search owner installs its projection before this normal refresh.
    // Keep only the exact pending request across the refresh, which retires
    // Dashboard work, and require the immediately adjacent publication.
    pub(in crate::gpui_frontend) fn refresh_quick_tool_projection(
        &mut self, owner: ProjectionOwner, query: &str, provisional: u64, scroll: bool,
        cx: &mut Context<Self>,
    ) -> Option<PendingProjection> {
        let pending = self.dashboard_ui.pending_quick_tool_projection.take().filter(|request| {
            request.owner == owner && request.submission.query == query && request.submission.generation == provisional
        });
        let unselected = self.launcher_results.selected.is_none();
        let terminal = self.refresh_launcher_results_inner(query.to_owned(), scroll, false, cx);
        let mut request = pending?;
        let terminal = if owner == ProjectionOwner::Missing {
            self.missing_search.quick_tool_state(request.missing_membership.as_ref()?, query,
                self.search_catalog.canonical_revision, self.search_catalog.canonical_saved.as_ref())?
        } else { terminal };
        let generation = self.launcher_results.generation;
        if !request.accept_publication(self, &owner, query, provisional, generation, unselected, cx) { return None; }
        if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
            echo.adopt_adjacent_publication(query, provisional, generation);
        }
        if terminal { return Some(request); }
        if (owner == ProjectionOwner::Relationship && !matches!(self.relationship_search, search_providers::RelationshipFlight::Idle))
            || owner == ProjectionOwner::Missing {
            self.dashboard_ui.pending_quick_tool_projection = Some(request);
        }
        None
    }

    pub(in crate::gpui_frontend) fn deliver_quick_tool_projection(
        &mut self, request: PendingProjection, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !request.delivery_current(self, window, cx) { return; }
        let query = request.submission.query.clone();
        self.dispatch_quick_tool_first(request.submission, &query, true, window, cx);
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_tempfile_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_tempfile = None;
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_tempfile_request(&mut self, owner: &tempfile_search::SearchReceipt) {
        if self.dashboard_ui.pending_quick_tool_tempfile.as_ref().is_some_and(|request| &request.owner == owner) {
            self.retire_dashboard_tempfile_quick_tool();
        }
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_file_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_file = None;
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_window_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_window = None;
    }

    pub(in crate::gpui_frontend) fn claim_quick_tool_window_publication(&mut self,
        owner: window_search::SearchRequest, query: &str, provisional: u64, epoch: u64, provisional_unselected: bool, cx: &App) -> Option<PendingWindow> {
        let terminal = self.launcher_results.generation;
        if owner.matches_publication(query, provisional, epoch, terminal) {
            if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() { echo.adopt_adjacent_publication(query, provisional, terminal); }
        }
        let mut request = self.dashboard_ui.pending_quick_tool_window.take()?;
        if !owner.matches_publication(query, provisional, epoch, terminal)
            || !request.accept_publication(self, &owner, query, provisional, terminal, provisional_unselected, cx) { return None; }
        Some(request)
    }

    pub(in crate::gpui_frontend) fn deliver_quick_tool_window_publication(&mut self, request: PendingWindow,
        window: &mut Window, cx: &mut Context<Self>) {
        let query = &request.submission.query;
        let generation = request.submission.generation;
        if !request.delivery_current(self, window, cx) { return; }
        let Some(first) = self.launcher_results.resolve_result(generation, 0, query) else { return; };
        if !self.window_search.quick_tool_switch_current(&request.owner, generation, query, &first) {
            self.launcher_search_error = Some("The first result doesn't support auto submit. Choose a result in Search.".into());
            cx.notify();
            return;
        }
        if !request.configuration_current(self) { return; }
        self.activate_launcher_result(generation, 0, ActivationSource::Dashboard,
            LauncherResultActivationOrigin::DashboardQuickTool, window, cx);
    }

    pub(in crate::gpui_frontend) fn claim_quick_tool_file_publication(&mut self,
        owner: file_search::ProbeIdentity, query: &str, provisional: u64, provisional_unselected: bool, cx: &App) -> Option<PendingFile> {
        let terminal = self.launcher_results.generation;
        if owner.matches_publication(query, provisional, terminal) {
            if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() { echo.adopt_adjacent_publication(query, provisional, terminal); }
        }
        let mut request = self.dashboard_ui.pending_quick_tool_file.take()?;
        if !owner.matches_publication(query, provisional, terminal)
            || !request.accept_publication(self, &owner, query, provisional, terminal, provisional_unselected, cx) { return None; }
        Some(request)
    }

    pub(in crate::gpui_frontend) fn deliver_quick_tool_file_publication(&mut self, request: PendingFile,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.file_search_membership_enabled() { return; }
        if !request.delivery_current(self, window, cx) { return; }
        let query = &request.submission.query;
        let generation = request.submission.generation;
        let Some(first) = self.launcher_results.resolve_result(generation, 0, query) else { return; };
        if self.file_search_probe.quick_tool_receipt(&request.owner, generation, query, &first,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(), self.restart_admission.is_fenced()).is_none() {
            self.launcher_search_error = Some("The first result doesn't support auto submit. Choose a result in Search.".into());
            cx.notify();
            return;
        }
        if !request.configuration_current(self) { return; }
        self.activate_launcher_result(generation, 0, ActivationSource::Dashboard,
            LauncherResultActivationOrigin::DashboardQuickTool, window, cx);
    }

    pub(in crate::gpui_frontend) fn claim_quick_tool_tempfile_publication(&mut self,
        owner: tempfile_search::SearchReceipt, query: &str, provisional: u64, provisional_unselected: bool, cx: &App) -> Option<PendingTempfile> {
        let terminal = self.launcher_results.generation;
        if owner.matches_publication(query, provisional, terminal) {
            if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() { echo.adopt_adjacent_publication(query, provisional, terminal); }
        }
        let mut request = self.dashboard_ui.pending_quick_tool_tempfile.take()?;
        if !owner.matches_publication(query, provisional, terminal)
            || !request.accept_publication(self, &owner, query, provisional, terminal, provisional_unselected, cx) { return None; }
        Some(request)
    }

    pub(in crate::gpui_frontend) fn deliver_quick_tool_tempfile_publication(&mut self, request: PendingTempfile,
        window: &mut Window, cx: &mut Context<Self>) {
        if !request.delivery_current(self, window, cx) { return; }
        let query = &request.submission.query;
        let generation = request.submission.generation;
        let Some(first) = self.launcher_results.resolve_result(generation, 0, query) else { return; };
        if !tempfile_search::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || !self.tempfile_search.quick_tool_open(&request.owner, generation, query, &first) {
            self.launcher_search_error = Some("The first result doesn't support auto submit. Choose a result in Search.".into());
            cx.notify();
            return;
        }
        if !request.configuration_current(self) { return; }
        self.activate_launcher_result(generation, 0, ActivationSource::Dashboard,
            LauncherResultActivationOrigin::DashboardQuickTool, window, cx);
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_omni_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_omni = None;
    }

    pub(in crate::gpui_frontend) fn quick_tool_omni_refresh_echo(&mut self, request: &PendingOmni) {
        if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
            echo.adopt_adjacent_publication(&request.submission.query, request.submission.generation, self.launcher_results.generation);
        }
    }

    pub(in crate::gpui_frontend) fn claim_quick_tool_omni_publication(&mut self, generation: u64,
        authority: &Arc<AtomicBool>, cx: &App) -> Option<PendingOmni> {
        let request = self.dashboard_ui.pending_quick_tool_omni.take()?;
        if request.owner_generation != generation || !Arc::ptr_eq(&request.authority, authority)
            || !authority.load(Ordering::Acquire) || !request.focus_live.load(Ordering::Acquire)
            || self.launcher_results.generation != request.submission.generation
            || self.launcher_results.query != request.submission.query || self.launcher_results.selected.is_some()
            || self.query.read(cx).value().as_str() != request.submission.query
            || self.dashboard_epoch != request.submission.dashboard_epoch
            || self.search_command_epoch != request.submission.command_epoch
            || self.quick_tool_omni_basis().as_ref() != Some(&request.basis)
            || !self.quick_tool_omni_projection(&request.submission.query, true)
                .is_some_and(|current| Arc::ptr_eq(&current, &request.original_projection))
        { return None; }
        Some(request)
    }

    pub(in crate::gpui_frontend) fn deliver_quick_tool_omni_publication(&mut self, mut request: PendingOmni,
        window: &mut Window, cx: &mut Context<Self>) {
        let actual = request.submission.query.clone();
        let terminal = self.launcher_results.generation;
        let expected = request.expected_basis();
        if terminal != request.submission.generation.wrapping_add(1).max(1)
            || self.launcher_results.query != actual || self.launcher_results.selected.is_some()
            || self.query.read(cx).value().as_str() != actual
            || !request.focus_live.load(Ordering::Acquire) || !request.focus.is_focused(window)
            || !self.quick_tool_host_current(request.native, request.revision, window, cx)
            || !claim_submitted_tool(&self.dashboard_source, &request.source, &request.painted,
                &request.slot, request.index, request.occurrence, &request.action)
            || !self.omni_search.authority(request.owner_generation).is_some_and(|current| Arc::ptr_eq(&current, &request.authority))
            || self.quick_tool_omni_basis().as_ref() != Some(&expected)
            || !self.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
        { return; }
        let Some(projection) = self.quick_tool_terminal_omni(&actual) else { return; };
        if !request.original_projection.same_other_sources(&projection) { return; }
        request.submission.generation = terminal;
        request.submission.omni = Some(projection);
        request.submission.omni_basis = Some(expected);
        self.dispatch_quick_tool_first(request.submission, &actual, true, window, cx);
    }

    pub(in crate::gpui_frontend) fn quick_tool_calculator_publication(&mut self, query: &str,
        provisional: u64, accepted: bool) {
        let terminal = self.launcher_results.generation;
        if accepted && terminal == provisional.wrapping_add(1).max(1) {
            if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
                echo.adopt_adjacent_publication(query, provisional, terminal);
            }
        }
        let Some(request) = self.dashboard_ui.pending_quick_tool_calculator.as_mut() else { return; };
        if request.submission.generation != provisional || request.submission.query != query { return; }
        if !accepted || !request.submission.accept_calculator_publication(&mut request.published, query, provisional, terminal) {
            self.dashboard_ui.pending_quick_tool_calculator = None;
            return;
        }
    }

    pub(in crate::gpui_frontend) fn deliver_dashboard_calculator_quick_tool(&mut self,
        generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_ui.pending_quick_tool_calculator.as_ref().is_none_or(|request|
            !request.published || request.submission.generation != generation) { return; }
        let request = self.dashboard_ui.pending_quick_tool_calculator.take().unwrap();
        if !request.focus_live.load(Ordering::Acquire) || !request.focus.is_focused(window)
            || self.query.read(cx).value().as_str() != request.submission.query
            || !self.quick_tool_host_current(request.native, request.revision, window, cx)
            || !claim_submitted_tool(&self.dashboard_source, &request.source, &request.painted,
                &request.slot, request.index, request.occurrence, &request.action)
            || self.search_catalog.calculator_settings != request.settings
            || self.enabled_plugins != request.enabled || self.enabled_capabilities != request.capabilities
            || self.search_catalog.canonical_revision != request.canonical_revision
            || self.search_catalog.index_generation != request.index_generation
            || !self.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
        { return; }
        let actual = request.submission.query.clone();
        self.dispatch_quick_tool_first(request.submission, &actual, true, window, cx);
    }

    // Pinned Commands and Plugin Home both publish a label before a dialog
    // captures the Search generation. Callers revalidate their own saved row
    // after publication, which intentionally advances the Dashboard epoch.
    pub(super) fn publish_dashboard_dialog_label(
        &mut self, issued_query: &str, label: &str, revision: u64,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(native) = self.native_window else { return false; };
        if self.dashboard_ui.quick_tool_echo.is_some() || self.saved_query_echo.is_some()
            || self.query.read(cx).value().as_str() != issued_query
            || !self.quick_tool_host_current(native, revision, window, cx)
        { return false; }
        let Some(permit) = self.restart_admission.admit() else { return false; };
        if let Err(error) = self.apply_query_set_outcome(
            CommandOutcome::query(label.to_owned()), permit, window, cx,
        ) {
            self.launcher_search_error = Some(error);
            cx.notify();
            return false;
        }
        let actual = self.query.read(cx).value().to_string();
        self.calendar_results.retire();
        self.apply_launcher_query_change(actual.clone(), cx);
        self.dashboard_ui.quick_tool_echo = Some(SearchEcho::new(
            actual.clone(), self.launcher_results.generation,
        ));
        actual == label && self.query.read(cx).value().as_str() == label
            && self.quick_tool_host_current(native, revision, window, cx)
    }

    fn quick_tool_host_current(
        &self, native: NativeWindow, revision: u64, window: &mut Window, cx: &mut App,
    ) -> bool {
        #[cfg(windows)]
        if self.root_visibility.has_current_visibility_request() || self.gesture_query_execute.is_some() {
            return false;
        }
        self.root_window == Some(window.window_handle())
            && self.native_window == Some(native)
            && checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !self.query.read(cx).has_active_composition()
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && !self.restart_admission.is_fenced() && self.plugin_membership_pending.is_none()
            && !self.invocation.turn().is_some_and(|turn| !turn.current() || turn.pending() || turn.help_pending())
    }

    fn pending_typed_quick_tool<Owner>(&self, submission: Submission, owner: Owner, painted: &Arc<Snapshot>,
        slot: &SlotIdentity, index: usize, occurrence: usize, action: &Action, native: NativeWindow,
        revision: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<PendingSearch<Owner>> {
        let focus = self.query.focus_handle(cx);
        if !focus.is_focused(window) { return None; }
        let focus_live = Arc::new(AtomicBool::new(true));
        let lease = focus_live.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| lease.store(false, Ordering::Release));
        Some(PendingSearch {
            submission, painted: painted.clone(), source: self.dashboard_source.clone(), slot: slot.clone(), index, occurrence,
            action: action.clone(), native, revision, focus, focus_live, _focus_guard: guard, owner,
            basis: QuickSearchBasis::capture(self),
            file_settings: None,
            missing_membership: None,
        })
    }

    pub(super) fn submit_dashboard_quick_tool(
        &mut self, painted: &Arc<Snapshot>, slot: &SlotIdentity, index: usize, occurrence: usize,
        action: &Action, epoch: u64, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native_window else { return; };
        let still_painted = |snapshot: &Snapshot| {
            std::ptr::eq(snapshot, painted.as_ref())
                && matching_tool(snapshot, painted.generation, slot, index, occurrence, action)
        };
        if self.dashboard_ui.quick_tool_echo.is_some()
            || !self.dashboard_action_current(painted.generation, slot, epoch, revision, window, cx)
            || !self.quick_tool_host_current(native, revision, window, cx)
            || !self.dashboard_source.claim(still_painted)
        {
            return;
        }
        let issued = self.dashboard_source.clone();
        let Some(outcome) = execute_outcome(action) else {
            self.launcher_search_error = Some("Auto submit needs a single-line query.".into());
            cx.notify();
            return;
        };
        let Some(query) = query_set_outcome_text(&outcome).map(str::to_owned) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let omni_basis = omni_search::is_omni_query(&query).then(|| self.quick_tool_omni_basis()).flatten();
        let process_basis = process_search::query_is_process(&query).then(|| QuickSearchBasis::capture(self));
        let mut submission = Submission::new(
            query, self.launcher_results.generation, epoch, self.claim_search_command_epoch(),
        );
        submission.copy_witness = Some(CopyWitness { source: issued.clone(), painted: painted.clone(),
            slot: slot.clone(), index, occurrence, action: action.clone() });
        if let Err(error) = self.apply_query_set_outcome(outcome, permit, window, cx) {
            self.launcher_search_error = Some(error);
            cx.notify();
            return;
        }
        let actual = self.query.read(cx).value().to_string();
        self.calendar_results.retire();
        let terminal = self.apply_launcher_query_change(actual.clone(), cx);
        self.dashboard_ui.quick_tool_echo = Some(SearchEcho::new(
            actual.clone(), self.launcher_results.generation,
        ));
        if actual != submission.query
            || !self.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
            || !self.quick_tool_host_current(native, revision, window, cx)
            || !claim_submitted_tool(&self.dashboard_source, &issued, painted, slot, index, occurrence, action)
        {
            return;
        }
        if let Some(basis) = process_basis {
            self.dispatch_quick_tool_process(submission, basis, terminal, window, cx);
            return;
        }
        if !terminal && missing_search::query_is_missing(&actual) && self.missing_search_enabled() {
            let witness = self.missing_search.witness();
            if let Some(ready) = self.missing_search.quick_tool_state(&witness, &actual,
                self.search_catalog.canonical_revision, self.search_catalog.canonical_saved.as_ref())
            {
                if ready {
                    self.dispatch_quick_tool_first(submission, &actual, true, window, cx);
                } else {
                    let pending = self.pending_typed_quick_tool(submission, ProjectionOwner::Missing, painted,
                        slot, index, occurrence, action, native, revision, window, cx);
                    self.dashboard_ui.pending_quick_tool_projection = pending.map(|mut request| {
                        request.missing_membership = Some(witness);
                        request
                    });
                    cx.notify();
                }
                return;
            }
        }
        if !terminal && !omni_search::is_omni_query(&actual)
            && let Some(owner) = self.window_search.quick_tool_request(&actual, submission.generation)
        {
            self.dashboard_ui.pending_quick_tool_window = self.pending_typed_quick_tool(submission, owner, painted, slot, index, occurrence, action, native, revision, window, cx);
            cx.notify();
            return;
        }
        if !terminal && !omni_search::is_omni_query(&actual)
            && let Some(owner) = self.file_search_probe.quick_tool_request(&actual, submission.generation)
        {
            let pending = self.pending_typed_quick_tool(submission, owner, painted, slot, index, occurrence, action, native, revision, window, cx);
            self.dashboard_ui.pending_quick_tool_file = pending.map(|mut request| {
                request.file_settings = Some(self.file_search_settings.clone());
                request
            });
            cx.notify();
            return;
        }
        if !terminal && !omni_search::is_omni_query(&actual)
            && let Some(owner) = self.tempfile_search.quick_tool_request(&actual, submission.generation)
        {
            self.dashboard_ui.pending_quick_tool_tempfile = self.pending_typed_quick_tool(submission, owner, painted, slot, index, occurrence, action, native, revision, window, cx);
            cx.notify();
            return;
        }
        if !terminal && !omni_search::is_omni_query(&actual)
            && self.calculator_search.owns_request(&actual, submission.generation) {
            let focus = self.query.focus_handle(cx);
            if !focus.is_focused(window) { return; }
            let focus_live = Arc::new(AtomicBool::new(true));
            let lease = focus_live.clone();
            let guard = cx.on_blur(&focus, window, move |_, _, _| lease.store(false, Ordering::Release));
            self.dashboard_ui.pending_quick_tool_calculator = Some(PendingCalculator {
                submission, painted: painted.clone(), source: self.dashboard_source.clone(), slot: slot.clone(), index, occurrence,
                action: action.clone(), native, revision, focus, focus_live, _focus_guard: guard,
                settings: self.search_catalog.calculator_settings.clone(), enabled: self.enabled_plugins.clone(),
                capabilities: self.enabled_capabilities.clone(), canonical_revision: self.search_catalog.canonical_revision,
                index_generation: self.search_catalog.index_generation, published: false,
            });
            cx.notify();
            return;
        }
        if !terminal {
            let owner = if mkmacro::named::is_named_query(&actual) && self.mkmacro_search_enabled() {
                Some(ProjectionOwner::NamedMacro)
            } else if !matches!(self.relationship_search, search_providers::RelationshipFlight::Idle) {
                Some(ProjectionOwner::Relationship)
            } else { None };
            if let Some(owner) = owner {
                self.dashboard_ui.pending_quick_tool_projection = self.pending_typed_quick_tool(
                    submission, owner, painted, slot, index, occurrence, action, native, revision, window, cx,
                );
                cx.notify();
                return;
            }
        }
        if terminal && omni_basis.is_some() && omni_basis == self.quick_tool_omni_basis() {
            submission.omni = self.quick_tool_terminal_omni(&actual);
            if submission.omni.is_none()
                && let Some(basis) = omni_basis.clone()
                && let Some((owner_generation, authority)) = self.omni_search.building_app_lease()
                && let Some(original_projection) = self.quick_tool_omni_projection(&actual, true)
            {
                let focus = self.query.focus_handle(cx);
                if !focus.is_focused(window) { return; }
                let focus_live = Arc::new(AtomicBool::new(true));
                let lease = focus_live.clone();
                let guard = cx.on_blur(&focus, window, move |_, _, _| lease.store(false, Ordering::Release));
                self.dashboard_ui.pending_quick_tool_omni = Some(PendingOmni {
                    submission, painted: painted.clone(), source: self.dashboard_source.clone(), slot: slot.clone(), index, occurrence,
                    action: action.clone(), native, revision, focus, focus_live, _focus_guard: guard,
                    owner_generation, authority, original_projection, basis,
                });
                cx.notify();
                return;
            }
            submission.omni_basis = omni_basis;
        }
        self.dispatch_quick_tool_first(submission, &actual, terminal, window, cx);
    }

    fn dispatch_quick_tool_first(&mut self, submission: Submission, actual: &str, terminal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let omni = submission.omni.clone();
        let omni_basis = submission.omni_basis.clone();
        let copy_witness = submission.copy_witness.clone();
        match submission.first(&self.launcher_results, terminal, self.dashboard_epoch, self.search_command_epoch) {
            Ok(None) => return,
            Err(error) => self.launcher_search_error = Some(error.into()),
            Ok(Some(FirstResult::SearchRow)) => {
                let Some(row) = self.launcher_results.resolve_result(
                    self.launcher_results.generation, 0, &actual,
                ) else { return; };
                if let Some(issued) = omni {
                    if !self.quick_tool_terminal_omni(actual).is_some_and(|current| Arc::ptr_eq(&issued, &current))
                        || !omni_row_supported(&issued, &row)
                        || omni_basis.is_none() || omni_basis != self.quick_tool_omni_basis() { return; }
                } else if !self.quick_tool_row_current(&row, actual) {
                    self.launcher_search_error = Some("The first result is no longer available. Choose a result in Search.".into());
                    cx.notify();
                    return;
                }
                if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "random")
                    && let Some(receipt) = self.search_catalog.providers.random.receipt(
                        actual, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                    )
                {
                    let Some(witness) = copy_witness else { return; };
                    if !witness.current() { return; }
                    let text = receipt.text().to_owned();
                    self.start_checked_provider_copy(row.action, text, actual.to_owned(), ActivationSource::Click,
                        "random", Arc::new(move || witness.current() && receipt.current()), window, cx);
                    return;
                }
                if let Some((provider, text)) = static_copy_row(&row, actual) {
                    let Some(witness) = copy_witness else { return; };
                    if !witness.current() { return; }
                    self.start_checked_provider_copy(row.action, text, actual.to_owned(), ActivationSource::Click,
                        provider, Arc::new(move || witness.current()), window, cx);
                    return;
                }
                let replaces_query = matches!(parse_action(&row.action), Ok(Command::Query(QueryCommand::Set { .. })));
                self.activate_launcher_result(
                    self.launcher_results.generation, 0, ActivationSource::Click,
                    LauncherResultActivationOrigin::ResultWidget, window, cx,
                );
                if replaces_query && let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
                    // Both queued Changes read the final value. Let the second one publish it.
                    echo.query = self.query.read(cx).value().to_string();
                }
            }
        }
        cx.notify();
    }

    fn dispatch_quick_tool_process(&mut self, submission: Submission, basis: QuickSearchBasis, terminal: bool,
        window: &mut Window, cx: &mut Context<Self>) {
        if !basis.current(self) { return; }
        let Some(row) = submission.first_process(&self.launcher_results, terminal, self.dashboard_epoch, self.search_command_epoch) else { return; };
        let processes = &self.search_catalog.providers.processes;
        let Some(issued) = processes.quick_tool_switch(&submission.query, &row, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) else {
            self.launcher_search_error = Some("The first result doesn't support auto submit. Choose a result in Search.".into());
            cx.notify();
            return;
        };
        if !processes.quick_tool_switch_current(&issued, &submission.query, &row, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || !basis.current(self) { return; }
        self.activate_launcher_result(submission.generation, 0, ActivationSource::Dashboard,
            LauncherResultActivationOrigin::DashboardQuickTool, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_uses_real_first_rows_including_calculation_pad() {
        use multi_launcher::plugin::Plugin;
        let calculator = search_providers::CalculatorMetadata::default();
        let cases: &[(&str, &dyn Plugin)] = &[
            ("calc pad", &calculator),
            ("hash", &multi_launcher::plugins::hash_generator::HashGeneratorPlugin),
            ("conv", &multi_launcher::plugins::convert_panel::ConvertPanelPlugin),
            ("rename", &multi_launcher::plugins::batch_rename::BatchRenamePlugin),
            ("replace", &multi_launcher::plugins::search_replace::SearchReplacePlugin),
            ("g cats", &multi_launcher::plugins_builtin::WebSearchPlugin),
            ("fav", &multi_launcher::plugins::fav::FavBrowsePlugin),
        ];
        for &(query, plugin) in cases {
            let name = plugin.name().to_owned();
            let enabled = HashSet::from([name.clone()]);
            let rows = search_providers::search_routed([plugin], query, Some(&enabled), None);
            let (provider, action) = rows.into_iter().next().expect(query);
            assert_eq!(provider, name);
            let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider(provider),
                display_label: None, hide_description: false };
            if query == "calc pad" {
                assert_eq!(row.action.label, "Open Calculation Pad");
                assert_eq!(row.action.action, "calc:pad");
                assert!(calculation_pad::current_provider(query, &row.action, Some(&enabled), None));
                assert!(!calculation_pad::current_provider(query, &row.action, Some(&HashSet::new()), None));
            }
            assert!(row_can_submit(&row), "{query}");
            assert!(provider_row_current(&row, query, Some(&enabled), None), "{query}");
            assert!(!provider_row_current(&row, query, Some(&HashSet::new()), None), "{query}");
            let denied = HashMap::from([(name, Vec::new())]);
            assert!(!provider_row_current(&row, query, Some(&enabled), Some(&denied)), "{query}");
            let mut results = LauncherSearchResults::default();
            let submission = Submission::new(query.into(), results.generation, 7, 9);
            results.replace(query.into(), vec![row.clone()], Default::default(), 10);
            assert!(matches!(submission.first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
            assert_eq!(results.resolve_result(results.generation, 0, query), Some(row));
        }
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_admits_favorite_urls_and_saved_documents() {
        let favorite = LauncherSearchResult {
            action: Action { label: "Site".into(), desc: "Fav".into(), action: "https://example.com/".into(), args: None },
            origin: LauncherResultOrigin::Provider("favorites".into()), display_label: None, hide_description: false,
        };
        assert!(favorite_search::is_supported(&favorite.action));
        assert!(row_can_submit(&favorite));
        assert!(provider_row_current(&favorite, "fav Site", None, None));
        assert!(!provider_row_current(&favorite, "fav Site", Some(&HashSet::new()), None));
        for extension in ["csv", "tsv", "md", "markdown"] {
            let row = LauncherSearchResult { action: Action { label: "Document".into(), desc: "Saved".into(),
                action: format!(r"C:\fixtures\document.{extension}"), args: None }, origin: LauncherResultOrigin::Saved,
                display_label: None, hide_description: false };
            assert!(row.saved_search_document(&[]).is_some(), "{extension}");
            assert!(saved_row_current(&row, std::slice::from_ref(&row.action), &[]), "{extension}");
            assert!(!saved_row_current(&row, &[], &[]));
        }
    }

    #[::core::prelude::v1::test]
    fn quick_tool_rejects_generated_password_with_manual_search_notice() {
        let row = LauncherSearchResult {
            action: Action { label: "Generate and copy password".into(),
                desc: "Password length: 20".into(), action: "password:copy:20".into(), args: None },
            origin: LauncherResultOrigin::Provider("random".into()),
            display_label: None, hide_description: false,
        };
        assert!(matches!(parse_action(&row.action),
            Ok(Command::Clipboard(multi_launcher::commands::ClipboardCommand::CopyGeneratedPassword { length: 20 }))));
        assert!(!row_can_submit(&row));
        let mut results = LauncherSearchResults::default();
        let submit = Submission::new("rand pw 20".into(), results.generation, 7, 9);
        results.replace("rand pw 20".into(), vec![row], Default::default(), 0);
        assert!(matches!(submit.first(&results, true, 8, 9),
            Err("The first result doesn't support auto submit. Choose a result in Search.")));
    }

    #[::core::prelude::v1::test]
    fn quick_tool_static_copy_requires_exact_provider_query_and_payload() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{text_case::TextCasePlugin, unit_convert::UnitConvertPlugin};
        for (provider, query, action) in [
            ("text_case", "case upper hello", TextCasePlugin.search("case upper hello").remove(0)),
            ("unit_convert", "conv 1 m to cm", UnitConvertPlugin.search("conv 1 m to cm").remove(0)),
        ] {
            let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider(provider.into()),
                display_label: None, hide_description: false };
            assert!(static_copy_row(&row, query).is_some());
            assert!(static_copy_row(&row, "unrelated").is_none());
            let mut forged = row.clone();
            forged.action.args = Some("changed".into());
            assert!(static_copy_row(&forged, query).is_none());
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            assert!(static_copy_row(&forged, query).is_none());
        }
    }

    fn action(command: &str) -> Action {
        Action { label: command.into(), desc: String::new(), action: command.into(), args: None }
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_process_never_uses_generic_or_lower_ranked_result() {
        let mut results = LauncherSearchResults::default();
        let query = "pss witness";
        let first = LauncherSearchResult { action: action("hash:open"), origin: LauncherResultOrigin::Saved, display_label: None, hide_description: false };
        let switch = LauncherSearchResult { action: Action { label: "Switch to witness".into(), desc: "PID 42".into(), action: "process:switch:42".into(), args: None },
            origin: LauncherResultOrigin::Provider("processes".into()), display_label: None, hide_description: false };
        let submit = Submission::new(query.into(), results.generation, 7, 9);
        let generic = Submission::new(query.into(), results.generation, 7, 9);
        results.replace(query.into(), vec![first.clone(), switch.clone()], Default::default(), 10);
        assert_eq!(submit.first_process(&results, true, 8, 9), Some(first));
        assert!(generic.first(&results, true, 8, 9).is_err());
        assert!(submit.first_process(&results, false, 8, 9).is_none());
        assert!(submit.first_process(&results, true, 9, 9).is_none());
        assert!(submit.first_process(&results, true, 8, 10).is_none());
        let current = Submission::new(query.into(), results.generation, 7, 9);
        results.replace(query.into(), vec![switch.clone()], Default::default(), 10);
        assert!(submit.first_process(&results, true, 8, 9).is_none());
        assert_eq!(current.first_process(&results, true, 8, 9), Some(switch));
        results.selected = Some(0);
        assert!(current.first_process(&results, true, 8, 9).is_none());
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_omni_requires_complete_exact_installed_first() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::omni_search::{OmniAppCatalog, OmniSearchSettings, OmniSource};
        let provider = omni_search::Provider::new(None, None, Arc::new(Default::default()), Arc::new(Default::default()));
        provider.apply_categories(OmniSearchSettings { include_apps: true, include_notes: false,
            include_todos: false, include_calendar: false, include_folders: false, include_bookmarks: false, ..Default::default() });
        let target = Action { label: "witness".into(), desc: String::new(), action: "https://example.com/".into(), args: None };
        let query = "o witness";
        provider.search(query);
        assert!(provider.terminal_projection(query).is_none());
        provider.install(Some(Arc::new(OmniAppCatalog::build(Arc::new(vec![target]), 17, || true).unwrap())));
        assert!(provider.terminal_projection(query).is_none());
        let actions = provider.search(query);
        let projection = provider.terminal_projection(query).unwrap();
        let row = LauncherSearchResult { action: actions[0].clone(), origin: LauncherResultOrigin::Omni(OmniSource::App { generation: 17, ordinal: 0 }), display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        let missing = Submission::new(query.into(), results.generation, 7, 9);
        let mut submission = Submission::new(query.into(), results.generation, 7, 9);
        submission.omni = Some(projection.clone());
        results.replace(query.into(), vec![row.clone()], Default::default(), 10);
        assert!(missing.first(&results, true, 8, 9).is_err());
        assert!(matches!(submission.first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
        let mut unsupported = row.clone();
        unsupported.origin = LauncherResultOrigin::Omni(OmniSource::Folder);
        let mut submission = Submission::new(query.into(), results.generation, 7, 9);
        submission.omni = Some(projection.clone());
        results.replace(query.into(), vec![unsupported, row], Default::default(), 10);
        assert!(submission.first(&results, true, 8, 9).is_err());
        let mut submission = Submission::new(query.into(), results.generation, 7, 9);
        submission.omni = Some(projection.clone());
        results.replace(query.into(), Vec::new(), Default::default(), 10);
        assert!(submission.first(&results, true, 8, 9).unwrap().is_none());
        provider.install(None);
        assert!(provider.terminal_projection(query).is_none());
        provider.apply_categories(OmniSearchSettings { include_apps: true, include_notes: true,
            include_todos: false, include_calendar: false, include_folders: false, include_bookmarks: false, ..Default::default() });
        provider.search(query);
        assert!(provider.terminal_projection(query).is_none());
        assert!(!projection.settings_current());
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_omni_rejects_changed_association_after_first_selection() {
        let watch = Arc::new(omni_search::AssociationWatch::default());
        let issued = OmniBasis { catalog: (3, 5), associations: OmniBasis::association_stamp(&watch),
            enabled: None, capabilities: None, canonical_revision: 7, index_generation: Some(11) };
        let mut submission = Submission::new("o witness".into(), 13, 17, 19);
        submission.omni_basis = Some(issued.clone());
        let mut current = issued;
        assert_eq!(submission.omni_basis.as_ref().map(|basis| basis == &current), Some(true));
        (watch.callback(omni_search::Source::Bookmark))();
        current.associations = OmniBasis::association_stamp(&watch);
        assert!(submission.omni_basis.as_ref().is_some_and(|basis| basis != &current));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_cold_omni_allows_only_one_catalog_revision_and_adjacent_echo() {
        let basis = OmniBasis { catalog: (3, 5), associations: (7, 11), enabled: None,
            capabilities: None, canonical_revision: 13, index_generation: Some(17) };
        let expected = basis.completed_catalog();
        assert_eq!(expected.catalog, (4, 5));
        assert!(basis != expected && expected != expected.completed_catalog());
        let mut stale = expected.clone();
        stale.associations.1 += 1;
        assert!(expected != stale);
        let mut echo = SearchEcho { query: "o witness".into(), generation: 21 };
        echo.adopt_adjacent_publication("o other", 21, 22);
        echo.adopt_adjacent_publication("o witness", 21, 23);
        assert_eq!(echo.generation, 21);
        echo.adopt_adjacent_publication("o witness", 21, 22);
        assert_eq!(echo.generation, 22);
        let mut echo = Some(echo);
        assert!(SearchEcho::consume(&mut echo, "o witness", 22));
        assert!(!SearchEcho::consume(&mut echo, "o witness", 22));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_window_echo_tracks_only_adjacent_terminal_publication() {
        let mut echo = SearchEcho { query: "win editor".into(), generation: 31 };
        echo.adopt_adjacent_publication("win other", 31, 32);
        echo.adopt_adjacent_publication("win editor", 30, 31);
        echo.adopt_adjacent_publication("win editor", 31, 33);
        assert_eq!(echo.generation, 31);
        echo.adopt_adjacent_publication("win editor", 31, 32);
        echo.adopt_adjacent_publication("win editor", 31, 32);
        assert_eq!(echo.generation, 32);
        let mut echo = Some(echo);
        assert!(SearchEcho::consume(&mut echo, "win editor", 32));
        assert!(!SearchEcho::consume(&mut echo, "win editor", 32));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_file_echo_tracks_only_exact_adjacent_terminal_publication() {
        let mut echo = SearchEcho { query: "fs content witness".into(), generation: 31 };
        echo.adopt_adjacent_publication("fs content other", 31, 32);
        echo.adopt_adjacent_publication("fs content witness", 30, 31);
        echo.adopt_adjacent_publication("fs content witness", 31, 33);
        assert_eq!(echo.generation, 31);
        echo.adopt_adjacent_publication("fs content witness", 31, 32);
        assert_eq!(echo.generation, 32);
        let mut echo = Some(echo);
        assert!(SearchEcho::consume(&mut echo, "fs content witness", 32));
        assert!(!SearchEcho::consume(&mut echo, "fs content witness", 32));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_tempfile_echo_tracks_only_exact_adjacent_terminal_publication() {
        let mut echo = SearchEcho { query: "tmp list witness".into(), generation: 31 };
        echo.adopt_adjacent_publication("tmp list other", 31, 32);
        echo.adopt_adjacent_publication("tmp list witness", 30, 31);
        echo.adopt_adjacent_publication("tmp list witness", 31, 33);
        assert_eq!(echo.generation, 31);
        echo.adopt_adjacent_publication("tmp list witness", 31, 32);
        assert_eq!(echo.generation, 32);
        let mut echo = Some(echo);
        assert!(SearchEcho::consume(&mut echo, "tmp list witness", 32));
        assert!(!SearchEcho::consume(&mut echo, "tmp list witness", 32));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_auto_requires_stock_execute_first_and_keeps_dashboard_origin() {
        let configured = multi_launcher::dashboard::QuickToolEntry {
            query: "  app query witness  ".into(), auto_submit: true,
        };
        let auto = QuickToolsWidget::action_for(&configured).unwrap();
        assert!(manual_outcome(&auto.action).is_none());
        let outcome = execute_outcome(&auto.action).unwrap();
        assert_eq!(query_set_outcome_text(&outcome), Some("app query witness"));
        for rejected in ["query:hash", "queryexec: ", "queryexec:a\nb", "hash:open"] {
            assert!(execute_outcome(&action(rejected)).is_none());
        }
        let mut results = LauncherSearchResults::default();
        for command in ["hash:open", "help:show", "query:  exact  "] {
            let submission = Submission::new("app query witness".into(), results.generation, 7, 9);
            let first = action(command);
            results.replace_test_actions(
                "app query witness".into(), vec![first.clone(), action("query:wrong")],
                Default::default(), 10,
            );
            assert!(matches!(submission.first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
            let installed = parse_installed_search_invocation(first.clone(), ActivationSource::Click).unwrap();
            assert_eq!(installed.invocation.source, ActivationSource::Click);
            assert_eq!(installed.invocation.original_action, first);
            if let InstalledSearchRoute::QuerySet(outcome) = installed.route {
                assert_eq!(query_set_outcome_text(&outcome), Some("  exact  "));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_accepts_only_unchanged_republication_from_same_live_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"widget":"quick_tools","row":0,"col":0,"settings":{"queries":[{"query":"regex","auto_submit":true}]}}]}"#).unwrap();
        let start = || {
            let mut settings = multi_launcher::settings::DashboardSettings::default();
            settings.config_path = Some(path.to_string_lossy().into_owned());
            Arc::new(Source::start(settings, true, dir.path().join("clipboard_history.json"),
                Arc::new(HashWakeSignal::default())))
        };
        let source = start();
        let wait = |prior: Option<&Arc<Snapshot>>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot()
                    && prior.is_none_or(|old| !Arc::ptr_eq(old, &snapshot))
                {
                    break snapshot;
                }
                assert!(std::time::Instant::now() < deadline, "Dashboard worker did not publish");
                std::thread::yield_now();
            }
        };
        let painted = wait(None);
        let slot = &painted.slots[0].identity;
        let Widget::QuickTools { actions, .. } = &painted.slots[0].widget else { panic!("expected tools"); };
        let action = &actions[0].action.action;
        let current = |snapshot: &Snapshot| claim_submitted_tool(&source, &source, snapshot, slot, 0, 0, action);
        assert!(current(&painted));
        let _ = source.sender.try_send(());
        let fresh = wait(Some(&painted));
        assert_eq!(fresh.generation, painted.generation);
        assert!(current(&painted));
        let mut changed = (*painted).clone();
        changed.generation += 2; // Identical layout following a change and revert.
        assert!(!current(&changed));
        changed.generation = painted.generation;
        changed.layout.warnings.push("changed".into());
        assert!(!current(&changed));
        changed.layout = painted.layout.clone();
        changed.pinned_favorites_stamp = Some((1, 1));
        assert!(!current(&changed));
        assert!(!claim_submitted_tool(&source, &source, &painted, slot, 1, 0, action));
        assert!(!claim_submitted_tool(&source, &source, &painted, slot, 0, 1, action));
        let mut other = action.clone();
        other.args = Some("unexpected".into());
        assert!(!claim_submitted_tool(&source, &source, &painted, slot, 0, 0, &other));
        let replacement = start();
        assert!(!claim_submitted_tool(&source, &replacement, &painted, slot, 0, 0, action));
        replacement.shutdown();
        source.shutdown();
        assert!(!current(&painted));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_offline_tools_require_exact_current_provider_first() {
        use multi_launcher::plugin::Plugin;
        let xml = multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin;
        let regex = multi_launcher::plugins::regex_tester::RegexTesterPlugin;
        let table = multi_launcher::plugins::table_utility::TableUtilityPlugin;
        let csv = multi_launcher::plugins::csv::CsvPlugin;
        for (query, plugin) in [
            ("xml", &xml as &dyn Plugin), ("regex", &regex as &dyn Plugin),
            ("table", &table as &dyn Plugin), ("csv", &csv as &dyn Plugin),
        ] {
            let name = plugin.name().to_owned();
            let row = LauncherSearchResult {
                action: plugin.search(query).pop().unwrap(),
                origin: LauncherResultOrigin::Provider(name.clone()),
                display_label: None,
                hide_description: false,
            };
            let mut results = LauncherSearchResults::default();
            let submit = |generation| Submission::new(query.into(), generation, 7, 9);
            let before = results.generation;
            results.replace(query.into(), vec![row.clone()], Default::default(), 10);
            assert!(matches!(submit(before).first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
            assert!(submit(before).first(&results, false, 8, 9).is_err());
            assert!(submit(before).first(&results, true, 8, 10).unwrap().is_none());
            assert!(!offline_tool_current(&row, query, Some(&HashSet::new()), None));
            let caps = HashMap::from([(name, Vec::new())]);
            assert!(!offline_tool_current(&row, query, None, Some(&caps)));
            assert!(!offline_tool_current(&row, "other", None, None));

            let mut rejected = Vec::new();
            if matches!(query, "table" | "csv") {
                let (other_query, other) = if query == "table" {
                    ("csv", &csv as &dyn Plugin)
                } else {
                    ("table", &table as &dyn Plugin)
                };
                let sibling_only = HashSet::from([other.name().to_owned()]);
                assert!(!offline_tool_current(&row, query, Some(&sibling_only), None));
                let sibling_disabled = HashMap::from([(other.name().to_owned(), Vec::new())]);
                assert!(offline_tool_current(&row, query, None, Some(&sibling_disabled)));
                rejected.push(LauncherSearchResult {
                    origin: LauncherResultOrigin::Provider(other.name().into()), ..row.clone()
                });
                rejected.push(LauncherSearchResult {
                    action: other.search(other_query).pop().unwrap(), ..row.clone()
                });
            }
            for origin in [LauncherResultOrigin::Saved, LauncherResultOrigin::CachedCommand,
                LauncherResultOrigin::Provider("json_utility".into())] {
                rejected.push(LauncherSearchResult { origin, ..row.clone() });
            }
            let mut changed = row.clone();
            changed.action.label.push('!');
            rejected.push(changed);
            let mut args = row.clone();
            args.action.args = Some(String::new());
            rejected.push(args);
            for command in ["hash:open", "json:open", "clipboard:open"] {
                rejected.push(LauncherSearchResult { action: action(command), ..row.clone() });
            }
            for invalid in rejected {
                assert!(!provider_row_current(&invalid, query, None, None));
                results.replace(query.into(), vec![invalid.clone(), row.clone()], Default::default(), 10);
                assert_eq!(results.resolve_result(results.generation, 0, query), Some(invalid));
                assert!(submit(before).first(&results, true, 8, 9).unwrap().is_none());
            }
            let entry = multi_launcher::dashboard::QuickToolEntry {
                query: query.into(), auto_submit: false,
            };
            let manual = QuickToolsWidget::action_for(&entry).unwrap();
            assert!(execute_outcome(&manual.action).is_none());
            assert_eq!(query_set_outcome_text(&manual_outcome(&manual.action).unwrap()), Some(query));
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_auto_selects_only_the_current_supported_first_row() {
        let mut results = LauncherSearchResults::default();
        let previous = results.generation;
        let mut folder = LauncherSearchResult {
            action: action("queryexec:wrong"),
            origin: LauncherResultOrigin::Provider("folders".into()),
            display_label: None,
            hide_description: false,
        };
        // A provider name alone cannot authorize an unrelated command.
        assert!(!row_can_submit(&folder));
        folder.origin = LauncherResultOrigin::Provider("unknown".into());
        results.replace("query".into(), vec![folder], Default::default(), 10);
        assert!(Submission::new("query".into(), previous, 7, 9)
            .first(&results, true, 8, 9).is_err());
        let row = LauncherSearchResult {
            action: action("https://example.com/"),
            origin: LauncherResultOrigin::Provider("bookmarks".into()),
            display_label: None,
            hide_description: false,
        };
        let previous = results.generation;
        results.replace("query".into(), vec![row], Default::default(), 10);
        assert!(matches!(Submission::new("query".into(), previous, 7, 9)
            .first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
        assert!(Submission::new("query".into(), previous, 7, 9)
            .first(&results, true, 9, 9).unwrap().is_none());
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_auto_never_falls_through_or_claims_provisional_stale_or_empty_results() {
        let mut results = LauncherSearchResults::default();
        let submit = |generation| Submission::new("hash".into(), generation, 7, 9);
        let before = results.generation;
        results.replace_test_actions("hash".into(), Vec::new(), Default::default(), 10);
        assert!(submit(before).first(&results, true, 8, 9).unwrap().is_none());
        let previous = results.generation;
        results.replace_test_actions("hash".into(), vec![action("hash:open")], Default::default(), 10);
        assert!(submit(previous).first(&results, false, 8, 9).is_err());
        assert!(submit(previous).first(&results, true, 8, 10).unwrap().is_none());
        assert!(submit(previous).first(&results, true, 9, 9).unwrap().is_none());
        results.selected = Some(0);
        assert!(submit(previous).first(&results, true, 8, 9).unwrap().is_none());
        let fresh = submit(results.generation);
        results.replace_test_actions("hash".into(), vec![action("hash:open")], Default::default(), 10);
        assert!(submit(previous).first(&results, true, 8, 9).unwrap().is_none());
        assert!(fresh.first(&results, true, 8, 9).unwrap().is_some());
        for first in ["queryexec:hash", "launcher:toggle", "legacy:unknown", "error"] {
            let submission = submit(results.generation);
            results.replace_test_actions(
                "hash".into(), vec![action(first), action("hash:open")], Default::default(), 10,
            );
            assert!(submission.first(&results, true, 8, 9).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_auto_consumes_only_its_own_change_and_requires_search_focus() {
        let echo = || Some(SearchEcho { query: "hash".into(), generation: 9 });
        let mut pending = echo();
        assert!(SearchEcho::consume(&mut pending, "hash", 9));
        assert!(!SearchEcho::consume(&mut pending, "hash", 9));
        assert!(!SearchEcho::consume(&mut echo(), "hash", 10));
        let mut displaced = echo();
        assert!(!SearchEcho::consume(&mut displaced, "other", 9));
        assert!(!SearchEcho::consume(&mut displaced, "hash", 9));
        let live = |focused, active| launcher_result_activation_is_current(
            true, true, true, focused, active, LauncherResultActivationOrigin::DashboardQuickTool,
        );
        assert!(live(true, true));
        assert!(!live(false, true));
        assert!(!live(true, false));
    }

    #[::core::prelude::v1::test]
    fn delayed_calculator_requires_exact_publication_and_only_ranked_first() {
        let query = "= 2 + 2";
        let calculation = LauncherSearchResult { action: Action { label: "2 + 2 = 4".into(), desc: "Calculator".into(),
            action: "calc:4".into(), args: Some("2 + 2".into()) }, origin: LauncherResultOrigin::Provider("calculator".into()),
            display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        let mut submission = Submission::new(query.into(), results.generation, 7, 9);
        let mut published = false;
        results.replace(query.into(), Vec::new(), Default::default(), 10);
        let provisional = results.generation;
        results.replace(query.into(), vec![calculation.clone()], Default::default(), 10);
        assert!(!submission.accept_calculator_publication(&mut published, "= other", provisional, results.generation));
        assert!(!submission.accept_calculator_publication(&mut published, query, provisional + 1, results.generation));
        assert!(submission.accept_calculator_publication(&mut published, query, provisional, results.generation));
        assert!(!submission.accept_calculator_publication(&mut published, query, provisional, results.generation));
        assert!(matches!(submission.first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));

        let mut unsupported = calculation.clone();
        unsupported.origin = LauncherResultOrigin::Provider("unknown".into());
        let mut submission = Submission::new(query.into(), results.generation, 7, 9);
        let mut published = false;
        results.replace(query.into(), Vec::new(), Default::default(), 10);
        let provisional = results.generation;
        results.replace(query.into(), vec![unsupported.clone(), calculation], Default::default(), 10);
        assert!(submission.accept_calculator_publication(&mut published, query, provisional, results.generation));
        assert!(matches!(submission.first(&results, true, 8, 9), Ok(Some(FirstResult::SearchRow))));
        assert_eq!(results.resolve_result(results.generation, 0, query), Some(unsupported.clone()));
        let enabled = HashSet::from(["calculator".to_owned()]);
        assert!(!provider_row_current(&unsupported, query, Some(&enabled), None));
    }

    #[::core::prelude::v1::test]
    fn delayed_calculator_retargets_only_the_original_programmatic_echo() {
        let mut echo = SearchEcho { query: "= 2+2".into(), generation: 9 };
        echo.adopt_adjacent_publication("= other", 9, 10);
        echo.adopt_adjacent_publication("= 2+2", 8, 9);
        assert_eq!(echo.generation, 9);
        echo.adopt_adjacent_publication("= 2+2", 9, 10);
        let mut slot = Some(echo);
        assert!(SearchEcho::consume(&mut slot, "= 2+2", 10));
        assert!(!SearchEcho::consume(&mut slot, "= 2+2", 10));
    }
}
