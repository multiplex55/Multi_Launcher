use super::*;
use super::todo_query;
use crate::gpui_frontend::{LauncherResultOrigin, LauncherSearchResult};
use multi_launcher::radial::dynamic::MutableResultCatalogVersions;
use multi_launcher::radial::model::QueryRunMode;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// Only rank once every routed provider can supply a terminal projection.
/// Returning an error leaves the original launcher and its provider receipts intact.
fn terminal_provider_rows(root: &RootWindow, query: &str, windows: Option<&WindowProjection>, file: Option<&Option<super::super::file_search::ScopedReceipt>>, calculator: Option<&super::super::calculator_search::RadialProjection>, notes: Option<&super::super::search_providers::NoteRelationshipProjection>, todos: Option<&todo_query::Projection>, timer: Option<&super::super::timer_search::RadialProjection>, missing: Option<&super::super::missing_search::RadialProjection>, tempfile: Option<&super::super::tempfile_search::RadialProjection>) -> Result<TerminalRows, String> {
    if query.trim().is_empty() {
        return Ok(TerminalRows { rows: Vec::new(), history: None });
    }
    let effective = super::super::plugin_editor::effective_membership(
        root.enabled_plugins.as_ref(), root.plugin_membership_pending,
    );
    if let Some(owner) = pending_owner(
        query, root.enabled_plugins.as_ref(), effective.as_deref(),
        root.enabled_capabilities.as_ref(), root.mkmacro_search_enabled(),
    ) {
        if !(owner == "Windows" && windows.is_some() || owner == "File Search" && file.is_some() || owner == "Calculator" && calculator.is_some() || owner == "Note relationships" && notes.is_some() || owner == "Todo" && todos.is_some() || owner == "Timer" && timer.is_some() || owner == "Missing" && missing.is_some() || owner == "Temporary files" && tempfile.is_some()) { return Err(format!("{owner} requires its launcher owner receipt")); }
    }
    let mut projected = project_terminal_rows(root.search_catalog.providers.plugins(), query,
        effective.as_deref(), root.enabled_capabilities.as_ref(),
        root.plugin_membership_pending.map(|plugin| plugin.id()),
        |plugin, effective| {
            if plugin.name() == "notes" {
                if let Some(notes) = notes { return Ok(notes.rows()); }
            }
            if plugin.name() == "calculator" {
                if let Some(calculator) = calculator { return Ok(calculator.rows.clone()); }
            }
            if plugin.name() == "file_search" {
                if let Some(receipt) = file { return Ok(receipt.iter().map(|receipt| receipt.action().clone()).collect()); }
            }
            if plugin.name() == "windows" {
                if let Some(windows) = windows { return Ok(windows.rows.iter().map(|row| row.action.clone()).collect()); }
            }
            if plugin.name() == "timer" {
                if let Some(timer) = timer { return Ok(timer.rows().into_iter().map(|(_, action)| action).collect()); }
            }
            if plugin.name() == "missing" {
                if let Some(missing) = missing { return Ok(missing.rows().into_iter().map(|(_, action)| action).collect()); }
            }
            if plugin.name() == "tempfile" {
                if let Some(tempfile) = tempfile { return Ok(tempfile.rows()); }
            }
            root.search_catalog.providers.retained_projection(plugin, effective)
        })?;
    if let Some(todos) = todos { projected.rows.extend(todos.rows()); }
    Ok(projected)
}

/// Foreground Search can append rows after the metadata provider pass or
/// suspend publication for an owner. These routes cannot be ranked from
/// metadata alone, including when the current owner has no rows.
pub(super) fn pending_owner(
    query: &str, configured: Option<&HashSet<String>>, effective: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>, named_macros: bool,
) -> Option<&'static str> {
    use super::super::{calculator_search, file_search, missing_search, mkmacro, search_providers,
        tempfile_search, timer_search, todo_links, window_search};
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    let enabled = |name: &str| effective.is_none_or(|set| set.contains(name))
        && multi_launcher::settings::provider_search_capability_enabled(caps, name);
    if named_macros && mkmacro::named::is_named_query(query) { return Some("Macro"); }
    if todo_links::enabled(effective, caps) {
        if todo_links::is_query(query)
            || multi_launcher::plugins::todo::todo_edit_filter(&filtered).is_some() {
            return Some("Todo");
        }
    }
    if enabled("notes") && search_providers::note_relationship_query(&filtered) {
        return Some("Note relationships");
    }
    if enabled("timer") && timer_search::requires_owner(query) { return Some("Timer"); }
    if missing_search::enabled(effective, caps) && missing_search::query_is_missing(query) {
        return Some("Missing");
    }
    if tempfile_search::enabled(effective, caps) && (tempfile_search::supported_query(query) || !search_providers::tempfile_rows(query, effective, caps).is_empty()) {
        return Some("Temporary files");
    }
    if file_search::enabled(effective, caps) && file_search::typed_query(query) {
        return Some("File Search");
    }
    if window_search::enabled(effective, caps) && window_search::query_is_windows(query) {
        return Some("Windows");
    }
    if configured.is_none_or(|set| set.contains("calculator"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "calculator")
        && calculator_search::eligible_query(query) {
        return Some("Calculator");
    }
    None
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct WindowProjection {
    pub generation: u64,
    pub rows: Vec<multi_launcher::plugins::windows::WindowOperationRow>,
}

impl WindowProjection {
    pub(in crate::gpui_frontend) fn selected(&self, row: &LauncherSearchResult) -> Option<&multi_launcher::plugins::windows::WindowOperationRow> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "windows") { return None; }
        let mut matches = self.rows.iter().filter(|candidate| super::super::window_search::row_matches_action(candidate, &row.action));
        let selected = matches.next()?;
        matches.next().is_none().then_some(selected)
    }
}

fn designer_window_binding_matches(binding: &FrozenBinding, result: &LauncherSearchResult,
    row: &multi_launcher::plugins::windows::WindowOperationRow, command: &Command, generation: u64) -> bool {
    use multi_launcher::plugins::windows::WindowOperation;
    let FrozenBinding::Runtime { target: ActionTarget::Window { hwnd }, selected_action, action_id,
        identity: Some(RuntimeTargetIdentity::WindowNativeSnapshot { target, native, catalog_generation }) } = binding else {
        return false;
    };
    let operation_matches = match (row.operation, command) {
        (WindowOperation::Switch, Command::System(multi_launcher::commands::SystemCommand::WindowSwitch(selected))) =>
            selected == hwnd && *action_id == action_ids::RESULT_EXECUTE,
        (WindowOperation::Close, Command::System(multi_launcher::commands::SystemCommand::WindowClose(selected))) =>
            selected == hwnd && *action_id == action_ids::WINDOW_CLOSE,
        _ => false,
    };
    operation_matches && usize::try_from(*hwnd).ok() == Some(row.identity.native.hwnd)
        && selected_action == &row.action && result.action == row.action && target == &row.identity.descriptor
        && native == &row.identity.native && *catalog_generation == generation
        && matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows")
        && super::super::window_search::row_matches_action(row, &result.action)
}

fn query_action_id(close_window: bool) -> multi_launcher::universal_actions::ActionId {
    if close_window { action_ids::WINDOW_CLOSE } else { action_ids::RESULT_EXECUTE }
}

fn query_requirement(close_window: bool, confirmation_required: bool, action: &multi_launcher::universal_actions::UniversalAction) -> InteractionRequirement {
    if close_window && confirmation_required { InteractionRequirement::Confirmation }
    else { multi_launcher::radial::handoff::interaction_requirement(action) }
}

fn designer_tempfile_command_allowed(command: &Command) -> bool {
    use multi_launcher::commands::StorageCommand;
    matches!(command, Command::External(_) | Command::Query(QueryCommand::Set { .. })
        | Command::Storage(StorageCommand::TempfileNew(_) | StorageCommand::TempfileRemove(_)
            | StorageCommand::TempfileAlias { .. } | StorageCommand::TempfileClear
            | StorageCommand::TempfileDialog | StorageCommand::TempfileOpen))
}

pub(super) struct QueryReceipt {
    pub identity: RadialDispatchIdentity,
    pub query: String,
    pub revision: u64,
    pub versions: MutableResultCatalogVersions,
    pub enabled: Option<HashSet<String>>,
    pub caps: Option<HashMap<String, Vec<String>>>,
    pub membership_pending: Option<multi_launcher::settings::PluginMembershipTarget>,
    pub require_confirmation: bool,
    pub configuration: QueryConfigurationWitness,
    pub window: Option<WindowProjection>,
    // Outer None means File Search was not projected; inner None is a terminal empty projection.
    pub file: Option<Option<super::super::file_search::ScopedReceipt>>,
    pub calculator: Option<super::super::calculator_search::RadialProjection>,
    pub notes: Option<Arc<super::super::search_providers::NoteRelationshipProjection>>,
    pub todos: Option<Arc<todo_query::Projection>>,
    pub timer: Option<Arc<super::super::timer_search::RadialProjection>>,
    pub missing: Option<Arc<super::super::missing_search::RadialProjection>>,
    pub tempfile: Option<Arc<super::super::tempfile_search::RadialProjection>>,
    pub calculator_settings: Option<serde_json::Value>,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct QueryConfigurationWitness {
    configuration: Arc<AtomicU64>,
    expected_configuration: u64,
    canonical: Arc<AtomicU64>,
    expected_canonical: u64,
    versions: MutableResultCatalogVersions,
}

impl QueryConfigurationWitness {
    pub(in crate::gpui_frontend) fn capture(root: &RootWindow) -> Self {
        let configuration = root.radial_runtime.query_configuration_epoch.clone();
        let expected_configuration = configuration.load(Ordering::Acquire);
        Self { configuration, expected_configuration, canonical: root.search_catalog.canonical_epoch.clone(),
            expected_canonical: root.search_catalog.canonical_revision, versions: MutableResultCatalogVersions::current() }
    }

    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.configuration.load(Ordering::Acquire) == self.expected_configuration
            && self.canonical.load(Ordering::Acquire) == self.expected_canonical
            && self.versions == MutableResultCatalogVersions::current()
    }
}

impl QueryReceipt {
    pub(super) fn current(&self, root: &RootWindow, identity: &RadialDispatchIdentity, query: &str) -> bool {
        &self.identity == identity && self.query == query
            && self.configuration.current()
            && self.revision == root.search_catalog.canonical_revision
            && self.versions == MutableResultCatalogVersions::current()
            && self.enabled == root.enabled_plugins && self.caps == root.enabled_capabilities
            && self.membership_pending == root.plugin_membership_pending
            && self.require_confirmation == root.require_confirm_destructive
            && self.calculator_settings == root.search_catalog.calculator_settings
            && self.notes.as_ref().is_none_or(|notes| root.search_catalog.providers.radial_note_relationship_current(notes,
                &multi_launcher::common::query::split_action_filters(query).0))
            && self.todos.as_ref().is_none_or(|todos| todos.current())
            && self.timer.as_ref().is_none_or(|timer| timer.root_current(root))
            && self.missing.as_ref().is_none_or(|missing| missing.query_current(root, query))
            && !root.restart_admission.is_fenced()
    }
}

struct TerminalRows {
    rows: Vec<(String, Action)>,
    history: Option<super::super::history_search::Projection>,
}

fn project_terminal_rows<'a>(
    plugins: impl IntoIterator<Item = &'a dyn multi_launcher::plugin::Plugin>, query: &str,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>, excluded: Option<&str>,
    mut project: impl FnMut(&dyn multi_launcher::plugin::Plugin, &str) -> Result<Vec<Action>, String>,
) -> Result<TerminalRows, String> {
    let google = query.trim().to_lowercase().starts_with("g ")
        .then(|| HashSet::from(["web_search".to_owned()]));
    let mut history = None;
    let rows = multi_launcher::plugin::project_filtered_plugins_with_origin(
        plugins.into_iter().filter(|plugin| Some(plugin.name()) != excluded),
        query, google.as_ref().or(enabled), caps,
        |plugin, effective| {
            if plugin.name() == "history" {
                let (rows, projection) = super::super::history_search::Projection::isolated(effective)?;
                history = projection;
                Ok(rows)
            } else {
                project(plugin, effective)
            }
        },
    )?;
    if history.as_ref().is_some_and(|projection| !projection.is_current()) {
        return Err("History changed during read-only search".into());
    }
    Ok(TerminalRows { rows, history })
}

fn first_ranked<T>(rows: impl IntoIterator<Item = T>, freeze: impl FnOnce(T) -> Option<T>) -> Option<T> {
    freeze(rows.into_iter().next()?)
}

fn query_revision(revision: u64, origin: &LauncherResultOrigin) -> u64 {
    let mut stamp = std::collections::hash_map::DefaultHasher::new();
    revision.hash(&mut stamp);
    std::mem::discriminant(origin).hash(&mut stamp);
    match origin {
        LauncherResultOrigin::Indexed { generation, index } => { generation.hash(&mut stamp); index.hash(&mut stamp); }
        LauncherResultOrigin::Provider(name) => name.hash(&mut stamp),
        _ => {}
    }
    stamp.finish()
}

fn screen_draw_published(
    query: &str, action: &Action, busy: bool, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    super::super::screen_draw_capture::search_available(action, busy)
        && super::super::screen_draw_toolbar::current_provider(
            query, action, enabled, caps,
        )
}

/// Apply the same publication gates as foreground Search. Unknown owners
/// must supply their own receipt before they can participate in ranking.
fn publication_allowed(
    root: &RootWindow, query: &str, provider: &str, action: &Action,
) -> Result<bool, String> {
    use super::super::{
        self as frontend, base_convert_search, batch_rename, color_pick,
        clipboard_history, dashboard_editor, diff_view, duplicate_finder, explorer_tabs,
        folder_size, gesture_editor, hotfolder, multi_manager, ocr_selection,
        search_replace, settings_navigation,
        tempfile_search, timer_view, todo_view, unit_convert_search,
    };
    let enabled = root.enabled_plugins.as_ref();
    let caps = root.enabled_capabilities.as_ref();
    Ok(match provider {
        "history" => true, // compose_with_history checks the captured receipt
        "screen_draw" => screen_draw_published(query, action, root.screen_draw_host.is_busy(), enabled, caps),
        "ocr" => ocr_selection::current_provider(query, action, enabled, caps),
        "color_picker" => color_pick::current_provider(&root.search_catalog.providers.color_picker, query, action, enabled, caps),
        "base_convert" => base_convert_search::classify(provider, action).is_some(),
        "unit_convert" => unit_convert_search::classify(provider, action).is_some(),
        "dropcalc" => frontend::calculator_search::classify_dropcalc(provider, query, action, enabled, caps).is_some(),
        "clipboard" => clipboard_history::current_provider(query, action, enabled, caps),
        "tempfile" => tempfile_search::publication_allows(query, action, false, enabled, caps),
        "timer" => timer_view::current_provider(query, action, enabled, caps),
        "todo" => todo_view::current_provider(query, action, enabled, caps),
        "calendar" => query.trim().eq_ignore_ascii_case("cal")
            && root.calendar_direct_current(query, action),
        "mouse_gestures" => gesture_editor::current_provider(query, action, enabled, caps),
        "favorites" => frontend::favorite_search::is_launchable(action)
            || frontend::is_supported_launcher_search_action(action),
        "settings" if action.action == "settings:search" =>
            settings_navigation::current_provider(query, action, enabled, caps).is_some(),
        "settings" if action.action == "dashboard:settings" =>
            dashboard_editor::current_provider(query, action, enabled, caps),
        "diff" => root.diff_membership_enabled()
            && diff_view::provider_is_current(query, action, enabled, caps),
        "batch_rename" => batch_rename::provider_is_current(query, action, enabled, caps),
        "search_replace" => search_replace::provider_is_current(query, action, enabled, caps),
        "explorer_tabs" => explorer_tabs::provider_is_current(query, action, enabled, caps),
        "hotfolder" => hotfolder::provider_is_current(query, action, enabled, caps),
        "duplicate_finder" => duplicate_finder::current_provider(query, action, enabled, caps),
        "MultiManager" => multi_manager::current_provider(query, action, enabled, caps),
        "folder_size" => folder_size::current_provider(query, action, enabled, caps),
        #[cfg(windows)]
        "file_operations" => frontend::file_operations_center::provider_is_current(query, action, enabled, caps),
        #[cfg(windows)]
        "file_lock" => frontend::file_lock::current_provider(query, action, enabled, caps),
        #[cfg(windows)]
        "zip_extractor" => frontend::zip_provider_is_current(provider, query, action, enabled, caps),
        #[cfg(windows)]
        "downloads_triage" => frontend::is_downloads_triage_opener(action),
        name if super::super::external_launch::AssociationKind::from_provider_name(name).is_some() =>
            super::super::external_launch::provider_association_by_name(name, action).is_some(),
        "hash_generator" | "settings" | "help" | "activity" | "notification_inbox"
        | "json_utility" | "xml_toolkit" | "regex_tester" | "markdown_studio"
        | "diagram_studio" | "qr" | "table_utility" | "csv" | "screenshot"
        | "pinboard" | "crop" | "recording" | "image_compare" | "brightness"
        | "volume" | "convert_panel" | "text_case" | "emoji" | "asciiart" | "lorem"
        | "random" => frontend::provider_action_is_publishable(
            &root.search_catalog.providers, provider, query, action, enabled, caps,
        ),
        _ => return Err(format!("{provider} requires its launcher publication receipt")),
    })
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn freeze_designer_stopwatch_first(&self, query: &str,
        projection: &super::super::stopwatch_search::DesignerProjection,
    ) -> Result<(super::super::stopwatch_search::SearchRow, LauncherSearchResult), String> {
        if !projection.root_current(self, query) { return Err("Stopwatch source changed.".into()); }
        let effective = super::super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if let Some(owner) = pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) {
            return Err(format!("{owner} requires its launcher owner receipt"));
        }
        let projected = project_terminal_rows(self.search_catalog.providers.plugins(), query, effective.as_deref(), self.enabled_capabilities.as_ref(), self.plugin_membership_pending.map(|plugin| plugin.id()), |plugin, effective_query| {
            if plugin.name() == "stopwatch" { return Ok(projection.rows()); }
            self.search_catalog.providers.retained_projection(plugin, effective_query)
        })?;
        let empty = projected.rows.is_empty();
        let mut rows = Vec::new();
        for (provider, action) in projected.rows {
            if provider == "stopwatch" || publication_allowed(self, query, &provider, &action)? { rows.push((provider, action)); }
        }
        let row = self.search_catalog.compose_with_note_projection(query, rows, empty, projected.history.as_ref(), None)
            .into_iter().next().ok_or("No executable first launcher result is available")?;
        if projected.history.as_ref().is_some_and(|history| !history.is_current()) || !projection.root_current(self, query) {
            return Err("Stopwatch source changed.".into());
        }
        let selected = projection.select(&row).ok_or("The first result is not a checked Stopwatch target")?;
        Ok((selected, row))
    }
    pub(in crate::gpui_frontend) fn freeze_designer_tempfile_first(
        &self, query: &str, projection: &super::super::tempfile_search::RadialProjection,
    ) -> Result<(FrozenBinding, LauncherSearchResult, Command), String> {
        let effective = super::super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        let (selection, row) = self.freeze_radial_projected_first(
            query, None, None, None, None, None, None, None, Some(projection),
        )?;
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "tempfile") {
            return Err("The first result requires its own checked test destination".into());
        }
        let command = projection.command(query, &row.action, effective.as_deref(), self.enabled_capabilities.as_ref())
            .ok_or("Temporary file result changed")?;
        if !designer_tempfile_command_allowed(&command)
            || super::super::tempfile_search::requires_listed_target(&command) && projection.select(&row.action).is_none()
            || !matches!(&selection.binding, FrozenBinding::Runtime { selected_action, action_id, .. }
                if selected_action == &row.action && *action_id == action_ids::RESULT_EXECUTE)
        { return Err("Temporary file operation requires a different checked destination".into()); }
        Ok((selection.binding, row, command))
    }

    pub(in crate::gpui_frontend) fn designer_tempfile_empty(
        &self, query: &str, projection: &super::super::tempfile_search::RadialProjection,
    ) -> bool {
        let effective = super::super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        super::super::tempfile_search::enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
            && projection.completed_empty(query)
            && terminal_provider_rows(self, query, None, None, None, None, None, None, None, Some(projection))
                .is_ok_and(|rows| rows.rows.is_empty())
    }
    pub(in crate::gpui_frontend) fn freeze_designer_missing_first(
        &self, query: &str, projection: &super::super::missing_search::RadialProjection,
    ) -> Result<(FrozenBinding, LauncherSearchResult, usize), String> {
        if !projection.query_current(self, query) { return Err("Missing source changed".into()); }
        let (selection, row) = self.freeze_radial_projected_first(
            query, None, None, None, None, None, None, Some(projection), None,
        )?;
        let index = projection.select(&row).ok_or("The first result is not a checked Missing target")?;
        if !matches!(&selection.binding, FrozenBinding::Runtime {
            target: ActionTarget::Generic { action }, selected_action, action_id, identity: None
        } if action == &row.action && selected_action == &row.action && *action_id == action_ids::RESULT_EXECUTE)
            || !projection.root_matches(self, &row.action, index) {
            return Err("The first Missing target changed".into());
        }
        Ok((selection.binding, row, index))
    }

    pub(in crate::gpui_frontend) fn designer_missing_empty(
        &self, query: &str, projection: &super::super::missing_search::RadialProjection,
    ) -> bool {
        projection.query_current(self, query) && projection.completed_clean()
            && terminal_provider_rows(self, query, None, None, None, None, None, None, Some(projection), None)
                .is_ok_and(|rows| rows.rows.is_empty())
    }
    pub(in crate::gpui_frontend) fn freeze_designer_relationship_first(
        &self, query: &str, projection: &super::super::search_providers::NoteRelationshipProjection,
    ) -> Result<(FrozenBinding, LauncherSearchResult, Command), String> {
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        if !projection.complete() || !self.search_catalog.providers.radial_note_relationship_current(projection, &effective)
            || self.plugin_membership_pending.is_some_and(|p| p.id() == "notes")
            || !self.enabled_plugins.as_ref().is_none_or(|p| p.contains("notes"))
            || !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "notes")
        { return Err("Note relationship source changed".into()); }
        let row = self.radial_terminal_first(query, None, None, None, Some(projection), None, None, None, None)?;
        let command = parse_action(&row.action).map_err(|error| error.to_string())?;
        let binding = match &row.origin {
            LauncherResultOrigin::Note { version, note } if projection.source(&row.action)
                .is_some_and(|(v, n)| v == *version && Arc::ptr_eq(&n, note))
                && matches!(&command, Command::Note(multi_launcher::commands::NoteCommand::Open { slug }) if slug == &note.slug) =>
                FrozenBinding::Runtime { target: ActionTarget::Note { slug: note.slug.clone() },
                    selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE,
                    identity: Some(RuntimeTargetIdentity::Note { catalog_version: *version }) },
            LauncherResultOrigin::Provider(name) if name == "notes" && projection.mention_destination(&row.action)
                && matches!(&command, Command::Query(QueryCommand::Set { query, argument: None })
                    if super::super::todo_links::exact_destination_id(&row.action.action).is_some()
                        && row.action.action == format!("query:{query}")) =>
                FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                    selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None },
            _ => return Err("The first result requires its own checked test destination".into()),
        };
        Ok((binding, row, command))
    }

    pub(in crate::gpui_frontend) fn designer_relationship_empty(
        &self, query: &str, projection: &super::super::search_providers::NoteRelationshipProjection,
    ) -> bool {
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        projection.complete() && self.search_catalog.providers.radial_note_relationship_current(projection, &effective)
            && terminal_provider_rows(self, query, None, None, None, Some(projection), None, None, None, None)
                .is_ok_and(|rows| rows.rows.is_empty())
    }
    pub(in crate::gpui_frontend) fn freeze_designer_todo_navigation(
        &self, query: &str,
    ) -> Result<(LauncherSearchResult, Command), String> {
        let row = self.radial_terminal_first(query, None, None, None, None, None, None, None, None)?;
        if !self.todo_edit_search_enabled()
            || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "todo")
            || !super::super::todo_view::current_provider(query, &row.action,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        {
            return Err("The first result is not a current Todo navigation action".into());
        }
        let command = parse_action(&row.action).map_err(|error| error.to_string())?;
        let valid = (row.action == multi_launcher::plugins::todo::todo_dialog_action()
            && matches!(&command, Command::Todo(multi_launcher::commands::TodoCommand::Dialog)))
            || (row.action == multi_launcher::plugins::todo::todo_view_action()
                && matches!(&command, Command::Todo(multi_launcher::commands::TodoCommand::View)))
            || (row.action == multi_launcher::plugins::todo::todo_links_usage_action()
                && matches!(&command, Command::Query(QueryCommand::Set { query, argument: None }) if query == "todo links "));
        if !valid { return Err("Unsupported Todo navigation action".into()); }
        Ok((row, command))
    }

    pub(in crate::gpui_frontend) fn designer_todo_navigation_empty(&self, query: &str) -> bool {
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        self.todo_edit_search_enabled()
            && ["todo", "todo view", "todo links"].iter().any(|q| effective.eq_ignore_ascii_case(q))
            && terminal_provider_rows(self, query, None, None, None, None, None, None, None, None)
                .is_ok_and(|rows| rows.rows.is_empty())
    }
    pub(in crate::gpui_frontend) fn freeze_designer_todo_first(
        &self, query: &str, projection: &todo_query::Projection,
    ) -> Result<(FrozenBinding, LauncherSearchResult, todo_query::Selection), String> {
        if !projection.root_current(self, query) {
            return Err("Todo source changed".into());
        }
        let (selection, row) = self.freeze_radial_projected_first(
            query, None, None, None, None, Some(projection), None, None, None,
        )?;
        let selected = projection.select(&row)
            .ok_or_else(|| "The first result requires its own checked test destination".to_owned())?;
        if !selected.matches_binding(&selection.binding) || !projection.root_current(self, query) {
            return Err("The first Todo result changed".into());
        }
        Ok((selection.binding, row, selected))
    }

    pub(in crate::gpui_frontend) fn designer_todo_projection_empty(
        &self, query: &str, projection: &todo_query::Projection,
    ) -> bool {
        projection.root_current(self, query)
            && terminal_provider_rows(self, query, None, None, None, None, Some(projection), None, None, None)
                .is_ok_and(|rows| rows.rows.is_empty())
    }

    /// Freeze the actual ranked result and retain the exact provider operation.
    pub(in crate::gpui_frontend) fn freeze_designer_window_first(&mut self, query: &str, projection: &WindowProjection)
        -> Result<(FrozenBinding, LauncherSearchResult, multi_launcher::plugins::windows::WindowOperationRow, Command), String> {
        if self.shared_window_catalog().window_catalog().generation() != projection.generation {
            return Err("The window catalog changed.".into());
        }
        let (selection, result) = self.freeze_radial_projected_first(query, Some(projection), None, None, None, None, None, None, None)?;
        let row = projection.selected(&result).ok_or("The first result is not an exact window operation.")?.clone();
        let command = parse_action(&result.action).map_err(|error| error.to_string())?;
        if !designer_window_binding_matches(&selection.binding, &result, &row, &command, projection.generation)
            || self.shared_window_catalog().window_catalog().generation() != projection.generation {
            return Err("The first window operation changed.".into());
        }
        Ok((selection.binding, result, row, command))
    }

    pub(in crate::gpui_frontend) fn designer_window_projection_empty(&mut self, query: &str, projection: &WindowProjection) -> bool {
        self.shared_window_catalog().window_catalog().generation() == projection.generation
            && terminal_provider_rows(self, query, Some(projection), None, None, None, None, None, None, None)
                .is_ok_and(|rows| rows.rows.is_empty())
    }

    fn radial_terminal_first(&self, query: &str, windows: Option<&WindowProjection>, file: Option<&Option<super::super::file_search::ScopedReceipt>>, calculator: Option<&super::super::calculator_search::RadialProjection>, notes: Option<&super::super::search_providers::NoteRelationshipProjection>, todos: Option<&todo_query::Projection>, timer: Option<&super::super::timer_search::RadialProjection>, missing: Option<&super::super::missing_search::RadialProjection>, tempfile: Option<&super::super::tempfile_search::RadialProjection>) -> Result<LauncherSearchResult, String> {
        let projected = terminal_provider_rows(self, query, windows, file, calculator, notes, todos, timer, missing, tempfile)?;
        let empty = projected.rows.is_empty()
            && !(self.todo_edit_search_enabled() && super::super::todo_links::bare_query(query));
        let mut rows = Vec::new();
        for (provider, action) in projected.rows {
            if (provider == "windows" && windows.is_some()) || (provider == "file_search" && file.is_some()) || (provider == "calculator" && calculator.is_some()) || (provider == "notes" && notes.is_some()) || (provider == "todo" && todos.is_some()) || (provider == "timer" && timer.is_some()) || (provider == "missing" && missing.is_some()) || (provider == "tempfile" && tempfile.is_some()) || publication_allowed(self, query, &provider, &action)? {
                rows.push((provider, action));
            }
        }
        let first = first_ranked(self.search_catalog.compose_with_note_projection(query, rows, empty, projected.history.as_ref(), notes), |row| {
            matches!(&row.origin, LauncherResultOrigin::Saved | LauncherResultOrigin::Indexed { .. }
                | LauncherResultOrigin::CachedCommand | LauncherResultOrigin::Provider(_) | LauncherResultOrigin::Note { .. }).then_some(row)
        });
        if projected.history.as_ref().is_some_and(|history| !history.is_current()) {
            return Err("History changed during read-only search".into());
        }
        first.ok_or_else(|| "No executable first launcher result is available".to_owned())
    }

    pub(in crate::gpui_frontend) fn freeze_radial_first(&self, query: &str) -> Result<(ResolvedDeferredSelection, LauncherSearchResult), String> {
        self.freeze_radial_projected_first(query, None, None, None, None, None, None, None, None)
    }

    pub(in crate::gpui_frontend) fn freeze_radial_calculator_first(&self, query: &str, calculator: &super::super::calculator_search::RadialProjection) -> Result<(ResolvedDeferredSelection, LauncherSearchResult), String> {
        self.freeze_radial_projected_first(query, None, None, Some(calculator), None, None, None, None, None)
    }

    pub(in crate::gpui_frontend) fn freeze_designer_timer_first(&self, query: &str,
        projection: Option<&super::super::timer_search::RadialProjection>,
    ) -> Result<(Option<super::super::timer_search::SearchRow>, LauncherSearchResult), String> {
        if projection.is_some_and(|projection| !projection.root_current(self)) {
            return Err("Timer query changed".into());
        }
        let row = self.radial_terminal_first(query, None, None, None, None, None, projection, None, None)?;
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "timer") {
            return Err("The first result requires its own checked test destination".into());
        }
        if let Some(projection) = projection {
            let selected = projection.select(&row).ok_or("Timer result changed")?;
            let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None };
            if !selected.matches_binding(&binding) { return Err("Timer occurrence is unavailable".into()); }
            return Ok((Some(selected), row));
        }
        if !super::super::timer_view::current_provider(query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "timer") {
            return Err("Timer result changed".into());
        }
        Ok((None, row))
    }

    pub(in crate::gpui_frontend) fn designer_timer_projection_empty(&self, query: &str,
        projection: &super::super::timer_search::RadialProjection,
    ) -> bool {
        projection.root_current(self) && terminal_provider_rows(self, query, None, None, None, None, None, Some(projection), None, None)
            .is_ok_and(|projection| projection.rows.is_empty())
    }

    pub(in crate::gpui_frontend) fn freeze_designer_file_first(&self, query: &str, scoped: &super::super::file_search::ScopedReceipt) -> Result<(ResolvedDeferredSelection, LauncherSearchResult), String> {
        self.freeze_radial_projected_first(query, None, Some(&Some(scoped.clone())), None, None, None, None, None, None)
    }

    pub(in crate::gpui_frontend) fn designer_file_projection_empty(&self, query: &str, scoped: &super::super::file_search::ScopedReceipt) -> bool {
        terminal_provider_rows(self, query, None, Some(&Some(scoped.clone())), None, None, None, None, None, None)
            .is_ok_and(|projection| projection.rows.is_empty())
    }

    pub(super) fn freeze_radial_projected_first(&self, query: &str, windows: Option<&WindowProjection>, file: Option<&Option<super::super::file_search::ScopedReceipt>>, calculator: Option<&super::super::calculator_search::RadialProjection>, notes: Option<&super::super::search_providers::NoteRelationshipProjection>, todos: Option<&todo_query::Projection>, timer: Option<&super::super::timer_search::RadialProjection>, missing: Option<&super::super::missing_search::RadialProjection>, tempfile: Option<&super::super::tempfile_search::RadialProjection>) -> Result<(ResolvedDeferredSelection, LauncherSearchResult), String> {
        let revision = self.search_catalog.canonical_revision;
        let versions = MutableResultCatalogVersions::current();
        if notes.is_some_and(|notes| !self.search_catalog.providers.radial_note_relationship_current(notes, &multi_launcher::common::query::split_action_filters(query).0)) {
            return Err("Note relationship receipt changed".into());
        }
        let row = self.radial_terminal_first(query, windows, file, calculator, notes, todos, timer, missing, tempfile)?;
        if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "tempfile") {
            let projection = tempfile.ok_or_else(|| "Temporary file receipt unavailable".to_owned())?;
            let effective = super::super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
            let command = projection.command(query, &row.action, effective.as_deref(), self.enabled_capabilities.as_ref())
                .ok_or_else(|| "Temporary file result changed".to_owned())?;
            let requirement = if matches!(command, Command::Storage(multi_launcher::commands::StorageCommand::TempfileClear | multi_launcher::commands::StorageCommand::TempfileDialog) | Command::Query(QueryCommand::Set { .. })) {
                InteractionRequirement::LauncherUi
            } else { InteractionRequirement::None };
            if !projection.rows().contains(&row.action) || revision != self.search_catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
                return Err("Temporary file result changed".into());
            }
            let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None };
            return Ok((ResolvedDeferredSelection { binding, requirement,
                origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                    selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                    result_catalog_versions: Some(versions), explanation: None } }, row));
        }
        if missing.is_some() && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "missing") {
            missing.and_then(|projection| projection.select(&row)).ok_or_else(|| "Missing target cannot be edited".to_owned())?;
            if revision != self.search_catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
                return Err("Launcher catalogs changed during read-only search".into());
            }
            let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None };
            return Ok((ResolvedDeferredSelection { binding, requirement: InteractionRequirement::LauncherUi,
                origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                    selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                    result_catalog_versions: Some(versions), explanation: None } }, row));
        }
        if let Some(selected) = timer.and_then(|timer| timer.select(&row)) {
            let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None };
            if !selected.matches_binding(&binding) { return Err("Timer occurrence is unavailable".into()); }
            if revision != self.search_catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
                return Err("Launcher catalogs changed during read-only search".into());
            }
            return Ok((ResolvedDeferredSelection { binding, requirement: InteractionRequirement::None,
                origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                    selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                    result_catalog_versions: Some(versions), explanation: None } }, row));
        }
        if let Some(selected) = todos.and_then(|todos| todos.select(&row)) {
            let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: row.action.clone() },
                selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None };
            if !selected.matches_binding(&binding) { return Err("Todo operation changed".into()); }
            if revision != self.search_catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
                return Err("Launcher catalogs changed during read-only search".into());
            }
            return Ok((ResolvedDeferredSelection { binding, requirement: InteractionRequirement::LauncherUi,
                origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                    selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                    result_catalog_versions: Some(versions), explanation: None } }, row));
        }
        let selected_note = match &row.origin {
            LauncherResultOrigin::Note { version, note } if notes.is_some_and(|projection|
                projection.source(&row.action).is_some_and(|(current, source)| current == *version && Arc::ptr_eq(&source, note))) => Some(*version),
            _ => None,
        };
        let selected_calculator = if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "calculator") {
            Some(calculator.and_then(|projection| projection.identity(&row.action)).ok_or_else(|| "Calculator query operation receipt changed".to_owned())?)
        } else { None };
        let selected_window = windows.and_then(|projection| projection.selected(&row).map(|candidate| (projection.generation, candidate)));
        if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "windows") && selected_window.is_none() {
            return Err("Window query operation receipt changed".into());
        }
        let command = parse_action(&row.action).map_err(|error| error.to_string())?;
        let association = super::super::external_launch::provider_association(&row.origin, &row.action);
        let selected_file = file.and_then(|receipt| receipt.as_ref()).is_some_and(|receipt| matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search") && receipt.matches(query, &row.action));
        if file.is_some() && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search") && !selected_file {
            return Err("File Search query operation receipt changed".into());
        }
        let executable = selected_file || selected_calculator.is_some() || supported(&command) || association.is_some() || row.saved_url().is_some();
        if (!executable || catalog_command(&command)) && selected_window.is_none() && selected_note.is_none() {
            return Err("The first launcher result has no checked radial execution route".into());
        }
        let catalog = &self.search_catalog;
        let context = ActionTargetResolverContext::new(&catalog.folder_aliases_lc,
            &catalog.bookmark_aliases_lc, catalog.saved_actions());
        let resolved = ActionTargetResolver.resolve(&row.action, &context);
        let context = multi_launcher::universal_actions::ActionResolutionContext::new(
            multi_launcher::universal_actions::ActionSurface::RadialMenu, query);
        let close_window = selected_window.is_some_and(|(_, row)| row.operation == multi_launcher::plugins::windows::WindowOperation::Close);
        let action_id = query_action_id(close_window);
        let primary = UniversalActionRegistry.resolve(&resolved, &context).into_iter()
            .find(|action| action.id == action_id && action.is_available())
            .ok_or_else(|| "The first launcher result has no available primary action".to_owned())?;
        let requirement = if selected_file { InteractionRequirement::LauncherUi } else { query_requirement(close_window, self.require_confirm_destructive, &primary) };
        if revision != catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
            return Err("Launcher catalogs changed during read-only search".into());
        }
        let selection = ResolvedDeferredSelection {
            binding: FrozenBinding::Runtime { target: resolved.target, selected_action: row.action.clone(),
                action_id: primary.id, identity: selected_calculator.or_else(|| selected_note.map(|catalog_version| RuntimeTargetIdentity::Note { catalog_version })).or_else(|| selected_window.map(|(generation, row)| RuntimeTargetIdentity::WindowNativeSnapshot { target: row.identity.descriptor.clone(), native: row.identity.native, catalog_generation: generation })) },
            requirement,
            origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                result_catalog_versions: Some(versions), explanation: None },
        };
        Ok((selection, row))
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, HashSet};

    #[::core::prelude::v1::test]
    fn designer_tempfile_admits_only_typed_stock_mutation_routes() {
        use super::{Command, parse_action};
        use multi_launcher::commands::StorageCommand;
        use crate::gpui_frontend::tempfile_search::requires_listed_target;
        for (command, listed) in [
            (StorageCommand::TempfileNew(Some("witness".into())), false),
            (StorageCommand::TempfileRemove("witness.txt".into()), true),
            (StorageCommand::TempfileAlias { path: "witness.txt".into(), alias: "new".into() }, true),
            (StorageCommand::TempfileClear, false),
        ] {
            let command = Command::Storage(command);
            assert!(super::designer_tempfile_command_allowed(&command));
            assert_eq!(requires_listed_target(&command), listed);
        }
        let malformed = Action { action: "tempfile:alias:missing-delimiter".into(), label: "bad".into(), desc: String::new(), args: None };
        assert!(!super::designer_tempfile_command_allowed(&parse_action(&malformed).unwrap()));
    }

    #[::core::prelude::v1::test]
    fn isolated_file_projection_obeys_provider_filter_and_terminal_empty() {
        use crate::gpui_frontend::{file_search, search_providers};
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["file_search".to_owned()]);
        let query = "fs content owned-fixture-unscoped-term";
        let receipt = file_search::project_radial_typed_search(query).unwrap();
        let project = |query: &str, row: Option<&file_search::ScopedReceipt>| {
            super::project_terminal_rows(providers.plugins(), query, Some(&enabled), None, None,
                |_, _| Ok(row.into_iter().map(|row| row.action().clone()).collect()))
        };
        let rows = project(query, Some(&receipt)).unwrap().rows;
        assert_eq!(rows, vec![("file_search".to_owned(), receipt.action().clone())]);
        assert!(project(query, None).unwrap().rows.is_empty());
        let excluded = "fs content owned-fixture-unscoped-term id:unrelated";
        let (filtered, filters) = multi_launcher::common::query::split_action_filters(excluded);
        assert_eq!(filtered, query);
        assert_eq!(filters.include_ids, vec!["unrelated".to_owned()]);
        assert!(project(excluded, Some(&receipt)).unwrap().rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn issued_configuration_witness_cannot_reacquire_later_policy_or_catalog_revision() {
        use super::{Arc, AtomicU64, MutableResultCatalogVersions, Ordering, QueryConfigurationWitness};
        let configuration = Arc::new(AtomicU64::new(1));
        let canonical = Arc::new(AtomicU64::new(2));
        let issued = QueryConfigurationWitness { configuration: configuration.clone(), expected_configuration: 1,
            canonical: canonical.clone(), expected_canonical: 2, versions: MutableResultCatalogVersions::current() };
        assert!(issued.current());
        let confirmed = issued.clone();
        configuration.fetch_add(1, Ordering::AcqRel);
        assert!(!issued.current());
        assert!(!confirmed.current());
        let new_request = QueryConfigurationWitness { expected_configuration: 2, ..issued.clone() };
        assert!(new_request.current());
        canonical.fetch_add(1, Ordering::AcqRel);
        assert!(!new_request.current());
        assert!(!issued.current());
    }

    #[::core::prelude::v1::test]
    fn windows_receipt_rejects_wrong_origin_or_operation() {
        use super::{LauncherResultOrigin, LauncherSearchResult, WindowProjection};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let native = WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 };
        let action = Action { label: "Window".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let identity = WindowSwitchIdentity {
            native,
            descriptor: WindowTargetIdentity { hwnd: 42, pid: 7, executable: Some("app.exe".into()), process_path: None, class_name: Some("fixture".into()) },
        };
        let row = WindowOperationRow { operation: WindowOperation::Switch, action: action.clone(), identity, published_title: "Window".into() };
        let mut projected = WindowProjection { generation: 1, rows: vec![row] };
        let mut result = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("windows".into()), display_label: None, hide_description: false };
        assert!(projected.selected(&result).is_some());
        projected.rows.push(projected.rows[0].clone());
        assert!(projected.selected(&result).is_none());
        projected.rows.pop();
        result.origin = LauncherResultOrigin::Saved;
        assert!(projected.selected(&result).is_none());
        result.origin = LauncherResultOrigin::Provider("windows".into());
        projected.rows[0].operation = WindowOperation::Close;
        assert!(projected.selected(&result).is_none());
    }

    #[::core::prelude::v1::test]
    fn designer_window_requires_exact_first_binding_operation_and_generation() {
        use super::{LauncherResultOrigin, LauncherSearchResult};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        use multi_launcher::commands::SystemCommand;
        let native = WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 };
        let descriptor = WindowTargetIdentity { hwnd: 42, pid: 7, executable: Some("app.exe".into()), process_path: None, class_name: Some("fixture".into()) };
        let action = Action { label: "Close Window".into(), desc: "Windows".into(), action: "window:close:42".into(), args: None };
        let row = WindowOperationRow { operation: WindowOperation::Close, action: action.clone(),
            identity: WindowSwitchIdentity { native, descriptor: descriptor.clone() }, published_title: "Window".into() };
        let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Provider("windows".into()), display_label: None, hide_description: false };
        let binding = super::FrozenBinding::Runtime { target: super::ActionTarget::Window { hwnd: 42 },
            selected_action: action, action_id: super::action_ids::WINDOW_CLOSE,
            identity: Some(super::RuntimeTargetIdentity::WindowNativeSnapshot { target: descriptor, native, catalog_generation: 3 }) };
        let close = super::Command::System(SystemCommand::WindowClose(42));
        assert!(super::designer_window_binding_matches(&binding, &result, &row, &close, 3));
        assert!(!super::designer_window_binding_matches(&binding, &result, &row, &close, 4));
        assert!(!super::designer_window_binding_matches(&binding, &result, &row, &super::Command::System(SystemCommand::WindowSwitch(42)), 3));
        let mut changed = row.clone();
        changed.identity.native.tid += 1;
        assert!(!super::designer_window_binding_matches(&binding, &result, &changed, &close, 3));
        changed = row;
        changed.action.label.push('!');
        assert!(!super::designer_window_binding_matches(&binding, &result, &changed, &close, 3));
    }

    #[::core::prelude::v1::test]
    fn filtered_window_close_selects_the_destructive_action_and_confirmation_policy() {
        use multi_launcher::universal_actions::{ActionResolutionContext, ActionSafety, ActionSurface, ActionTarget, ResolvedActionTarget, UniversalActionRegistry, action_ids};
        use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters, split_action_filters};
        let query = "win id:window:close:42";
        let (filtered, filters) = split_action_filters(query);
        assert_eq!(filtered, "win");
        let switch = Action { label: "Switch Window".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let close = Action { label: "Close Window".into(), desc: "Windows".into(), action: "window:close:42".into(), args: None };
        assert!(!action_matches_filters(&ActionFilterMetadata::from_action(&switch), &filters));
        assert!(action_matches_filters(&ActionFilterMetadata::from_action(&close), &filters));
        let selected = ResolvedActionTarget { target: ActionTarget::Window { hwnd: 42 }, custom_action_index: None,
            selected_action: close };
        let context = ActionResolutionContext::new(ActionSurface::RadialMenu, query);
        let primary = UniversalActionRegistry.resolve(&selected, &context).into_iter().find(|action| action.id == super::query_action_id(true)).unwrap();
        assert_eq!(primary.id, action_ids::WINDOW_CLOSE);
        assert_eq!(primary.safety, ActionSafety::Destructive);
        assert_eq!(super::query_requirement(true, true, &primary), super::InteractionRequirement::Confirmation);
        assert_eq!(super::query_requirement(true, false, &primary), super::InteractionRequirement::None);
        assert_eq!(super::query_action_id(false), action_ids::RESULT_EXECUTE);
    }
    struct Unfinished;
    impl multi_launcher::plugin::Plugin for Unfinished {
        fn name(&self) -> &str { "unfinished" }
        fn description(&self) -> &str { "Test nonterminal provider" }
        fn capabilities(&self) -> &[&str] { &["search"] }
        fn search(&self, _: &str) -> Vec<super::Action> { panic!("nonterminal provider must not be called") }
    }

    #[::core::prelude::v1::test]
    fn incomplete_provider_set_never_returns_partial_terminal_rows() {
        use multi_launcher::plugin::Plugin;
        use super::project_terminal_rows;
        let providers: [&dyn Plugin; 2] = [&Unfinished, &multi_launcher::plugins_builtin::WebSearchPlugin];
        let project = |plugin: &dyn Plugin, query: &str| {
            if plugin.name() == "web_search" {
                Ok(Plugin::search(&multi_launcher::plugins_builtin::WebSearchPlugin, query))
            } else {
                Err(format!("{} requires a retained projection", plugin.name()))
            }
        };
        assert!(project_terminal_rows(providers, "a", None, None, None, project).err().unwrap().contains("unfinished"));
        let google = project_terminal_rows(providers, "g rust", None, None, None, project).unwrap();
        assert_eq!(google.rows.len(), 1);
        assert_eq!(google.rows[0].0, "web_search");
        assert!(project_terminal_rows(providers, "anything", Some(&Default::default()), None, None, project).unwrap().rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn installed_projection_matches_foreground_routing_for_default_queries() {
        use crate::gpui_frontend::search_providers;
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for query in ["notepad", "g rust", "kind:https g rust", "xml", "activity", "check missing"] {
            let projected = super::project_terminal_rows(providers.plugins(), query, None, None, None,
                |plugin, effective| providers.retained_projection(plugin, effective));
            if query == "check missing" {
                assert!(projected.is_err());
                continue;
            }
            let actual = projected.unwrap().rows;
            let expected = search_providers::search_routed(providers.plugins(), query, None, None);
            assert_eq!(actual, expected, "{query}");
        }
        let disabled = Default::default();
        let projected = super::project_terminal_rows(providers.plugins(), "xml", Some(&disabled), None, None,
            |plugin, effective| providers.retained_projection(plugin, effective)).unwrap();
        assert!(projected.rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn unrelated_process_owner_does_not_block_terminal_first_but_matching_query_requires_receipt() {
        use crate::gpui_frontend::search_providers;
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let process = providers.plugins().find(|plugin| plugin.name() == "processes").unwrap();
        for unrelated in ["notepad", "app Notepad", "tmp new witness", "tmp alias owned.txt witness"] {
            assert!(providers.retained_projection(process, unrelated).unwrap().is_empty(), "{unrelated}");
        }
        for matching in ["ps", "PSK notepad", "pss chrome"] {
            assert!(providers.retained_projection(process, matching).is_err_and(|error| error.contains("processes")), "{matching}");
        }
    }

    #[::core::prelude::v1::test]
    fn windows_radial_query_owner_obeys_pending_effective_membership() {
        use multi_launcher::settings::PluginMembershipTarget;
        let enabled = HashSet::from(["windows".to_owned(), "virtual_desktop".to_owned()]);
        let pending = crate::gpui_frontend::plugin_editor::effective_membership(Some(&enabled), Some(PluginMembershipTarget::Windows)).unwrap();
        assert_eq!(super::pending_owner("win witness", Some(&enabled), Some(pending.as_ref()), None, false), None);
        assert_eq!(super::pending_owner("win witness", Some(&enabled), Some(&enabled), None, false), cfg!(windows).then_some("Windows"));
    }

    #[::core::prelude::v1::test]
    fn retained_composition_preserves_canonical_saved_identity() {
        use crate::gpui_frontend::{LauncherResultOrigin, tests::completion_catalog};
        use multi_launcher::actions::Action;
        let saved = Action {
            label: "Notepad".into(), desc: "Saved reference".into(),
            action: "https://example.com/notepad".into(), args: None,
        };
        let catalog = completion_catalog(vec![saved.clone()], true, None);
        let projected = super::project_terminal_rows(catalog.providers.plugins(), "app Notepad", None, None, None,
            |plugin, query| catalog.providers.retained_projection(plugin, query)).unwrap();
        let rows = catalog.compose_with_history("app Notepad", projected.rows, true, projected.history.as_ref());
        assert_eq!(rows[0].action, saved);
        assert_eq!(rows[0].origin, LauncherResultOrigin::Saved);
    }

    #[::core::prelude::v1::test]
    fn foreground_owner_additions_cannot_be_ranked_from_metadata() {
        use crate::gpui_frontend::search_providers::{self, TimerMutationRows, TodoEditRows};
        use multi_launcher::plugin::Plugin;
        let timer_row = Action {
            label: "Pause timer 42".into(), desc: "Timer".into(),
            action: "timer:pause:42".into(), args: None,
        };
        let todo_row = Action {
            label: "Edit task".into(), desc: "Todo".into(),
            action: "todo:edit:fixture".into(), args: None,
        };
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (query, owner, extra) in [
            ("timer pause 42", "Timer", &timer_row),
            ("todo edit task", "Todo", &todo_row),
        ] {
            let metadata = search_providers::search_routed(providers.plugins(), query, None, None);
            let timer = [timer_row.clone()];
            let todo = [todo_row.clone()];
            let augmented = if owner == "Timer" {
                search_providers::search_routed([&TimerMutationRows(&timer) as &dyn Plugin], query, None, None)
            } else {
                search_providers::search_routed([&TodoEditRows(&todo) as &dyn Plugin], query, None, None)
            };
            assert!(!metadata.iter().any(|(_, row)| row == extra));
            assert!(augmented.iter().any(|(_, row)| row == extra));
            assert_eq!(super::pending_owner(query, None, None, None, false), Some(owner));
        }
        let disabled = HashSet::new();
        assert_eq!(super::pending_owner("timer pause 42", Some(&disabled), Some(&disabled), None, false), None);
        assert_eq!(super::pending_owner("todo edit task", Some(&disabled), Some(&disabled), None, false), None);
        for query in ["tmp list", "tmp rm test", "fs name", "check missing", "= 2+2", "todo links id:one"] {
            assert!(super::pending_owner(query, None, None, None, false).is_some(), "{query}");
        }
        assert_eq!(super::pending_owner("todo links", None, None, None, false), None);
        assert_eq!(super::pending_owner("notepad", None, None, None, false), None);
    }

    #[::core::prelude::v1::test]
    fn screen_draw_publication_respects_live_busy_state() {
        use crate::gpui_frontend::search_providers::ScreenDrawBare;
        use multi_launcher::plugin::Plugin;
        let action = Plugin::search(&ScreenDrawBare, "sd toolbar").pop().unwrap();
        assert!(super::screen_draw_published("sd toolbar", &action, false, None, None));
        assert!(!super::screen_draw_published("sd toolbar", &action, true, None, None));
        let disabled = HashSet::new();
        assert!(!super::screen_draw_published("sd toolbar", &action, false, Some(&disabled), None));
    }

    #[::core::prelude::v1::test]
    fn unfreezable_first_does_not_select_the_second() {
        assert_eq!(super::first_ranked([1, 2], |row| (row == 2).then_some(row)), None);
        assert_eq!(super::first_ranked([2, 1], |row| Some(row)), Some(2));
    }

    #[::core::prelude::v1::test]
    fn terminal_source_receipt_changes_with_origin_and_index_generation() {
        use super::{LauncherResultOrigin as Origin, query_revision};
        assert_ne!(query_revision(1, &Origin::Saved), query_revision(2, &Origin::Saved));
        assert_ne!(query_revision(1, &Origin::Saved), query_revision(1, &Origin::Indexed { generation: 1, index: 0 }));
        assert_ne!(query_revision(1, &Origin::Indexed { generation: 1, index: 0 }), query_revision(1, &Origin::Indexed { generation: 2, index: 0 }));
    }
}
