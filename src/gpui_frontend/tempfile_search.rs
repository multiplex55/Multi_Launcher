//! Bounded, generation-bound projection of checked temporary-file rows.
use super::*;
use multi_launcher::actions::tempfiles::ListedTempFile;
use multi_launcher::plugin::Plugin;

struct Request {
    query: String,
    generation: u64,
    revision: u64,
    other: Vec<(String, Action)>,
    enabled: Option<HashSet<String>>,
    caps: Option<HashMap<String, Vec<String>>>,
}

#[derive(Default)]
pub(super) struct Owner {
    active: bool,
    revision: u64,
    cancellation: Arc<AtomicU64>,
    pending: Option<Request>,
    projection: Option<(String, HashMap<String, Action>)>,
    published: Option<(String, u64, Vec<ListedTempFile>, Arc<AtomicBool>)>,
    diagnostic: Option<String>,
}
impl Owner {
    pub fn revision(&self) -> u64 { self.revision }
    pub fn retire(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.cancellation.fetch_add(1, Ordering::AcqRel);
        self.pending = None;
        self.projection = None;
        self.diagnostic = None;
        if let Some((_, _, _, authority)) = self.published.take() { authority.store(false, Ordering::Release); }
    }
    pub fn diagnostic(&self) -> Option<&String> { self.diagnostic.as_ref() }
    pub fn projected(&self, query: &str, action: &Action) -> bool {
        self.projection.as_ref().is_some_and(|(raw, rows)| raw == query && rows.get(&action.action) == Some(action))
    }
    pub fn receipt(&self, generation: u64, query: &str, action: &Action) -> Option<(ListedTempFile, Arc<AtomicBool>)> {
        let (raw, published, rows, authority) = self.published.as_ref()?;
        if raw != query || *published != generation || !authority.load(Ordering::Acquire) { return None; }
        rows.iter().find(|row| row.action == *action).cloned().map(|row| (row, authority.clone()))
    }
}
impl Drop for Owner { fn drop(&mut self) { self.retire(); } }
pub(super) fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|plugins| plugins.contains("tempfile"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "tempfile")
}
pub(super) fn current_create(query: &str, action: &Action, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled(plugins, caps) && search_providers::tempfile_rows(query, plugins, caps).iter().any(|candidate| candidate == action)
        && matches!(parse_action(action), Ok(Command::Storage(StorageCommand::TempfileNew(_))))
}
pub(super) fn current_open(query: &str, action: &Action, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled(plugins, caps) && search_providers::tempfile_rows(query, plugins, caps).iter().any(|candidate| candidate == action)
        && multi_launcher::plugins::tempfile::open_directory_action("tmp open").as_ref() == Some(action)
}
pub(super) fn current_clear(query: &str, action: &Action, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective_query, _) = multi_launcher::common::query::split_action_filters(query);
    enabled(plugins, caps)
        && multi_launcher::plugins::tempfile::clear_action(&effective_query).as_ref() == Some(action)
        && search_providers::tempfile_rows(query, plugins, caps).iter().any(|candidate| candidate == action)
        && matches!(parse_action(action), Ok(Command::Storage(StorageCommand::TempfileClear)))
}
pub(super) fn publication_allows(query: &str, action: &Action, scanned: bool,
    plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    super::tempfile_view::current_provider(query, action, plugins, caps)
        || scanned || current_create(query, action, plugins, caps) || current_open(query, action, plugins, caps)
        || current_clear(query, action, plugins, caps)
}
pub(super) fn list_query(query: &str) -> bool {
    let (query, _) = multi_launcher::common::query::split_action_filters(query);
    multi_launcher::plugins::tempfile::list_filter(&query).is_some()
}
pub(super) fn mutation_query(query: &str) -> bool {
    let (query, _) = multi_launcher::common::query::split_action_filters(query);
    multi_launcher::plugins::tempfile::remove_filter(&query).is_some()
        || multi_launcher::plugins::tempfile::alias_parts(&query).is_some()
}
pub(super) fn supported_query(query: &str) -> bool { list_query(query) || mutation_query(query) }
struct Rows<'a>(&'a [ListedTempFile]);
impl Plugin for Rows<'_> {
    fn name(&self) -> &str { "tempfile" }
    fn description(&self) -> &str { "Manage temporary files" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["tmp"] }
    fn search(&self, _: &str) -> Vec<Action> { self.0.iter().map(|row| row.action.clone()).collect() }
}
/// Independent terminal projection of identity-bearing temporary-file results.
pub(super) struct RadialProjection {
    query: String,
    rows: Vec<ListedTempFile>,
    immediate: Vec<Action>,
    complete: bool,
}
impl RadialProjection {
    pub(super) fn project(query: &str, current: impl Fn() -> bool) -> Result<Self, String> {
        Self::project_in(&multi_launcher::plugins::tempfile::storage_dir(), query, current)
    }
    pub(super) fn project_complete(query: &str, current: impl Fn() -> bool) -> Result<Self, String> {
        Self::project_with_completeness(&multi_launcher::plugins::tempfile::storage_dir(), query, current, true)
    }
    fn project_in(dir: &std::path::Path, query: &str, current: impl Fn() -> bool) -> Result<Self, String> {
        Self::project_with_completeness(dir, query, current, false)
    }
    fn project_with_completeness(dir: &std::path::Path, query: &str, current: impl Fn() -> bool, complete: bool) -> Result<Self, String> {
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        let rows = if supported_query(query) {
            let result = if complete {
                multi_launcher::actions::tempfiles::list_complete_checked_in(dir, &effective, &current)
            } else {
                multi_launcher::actions::tempfiles::list_checked_in(dir, &effective, &current)
            };
            result.map_err(|error| error.to_string())?
        } else { Vec::new() };
        if !current() { return Err("Temporary files request retired".into()); }
        Ok(Self { query: query.to_owned(), rows, immediate: search_providers::tempfile_rows(&effective, None, None), complete })
    }
    pub(super) fn rows(&self) -> Vec<Action> {
        self.rows.iter().map(|row| row.action.clone()).chain(self.immediate.iter().cloned()).collect()
    }
    pub(super) fn command(&self, query: &str, action: &Action, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<Command> {
        if self.query != query || !enabled(plugins, caps)
            || self.rows().iter().filter(|row| *row == action).count() != 1 { return None; }
        let command = parse_action(action).ok()?;
        let immediate = self.immediate.contains(action) && search_providers::tempfile_rows(query, plugins, caps).contains(action);
        let valid = match &command {
            Command::Query(QueryCommand::Set { .. }) | Command::Storage(StorageCommand::TempfileDialog) => immediate,
            Command::Storage(StorageCommand::TempfileNew(_)) => immediate && current_create(query, action, plugins, caps),
            Command::Storage(StorageCommand::TempfileOpen) => immediate && current_open(query, action, plugins, caps),
            Command::Storage(StorageCommand::TempfileClear) => immediate && current_clear(query, action, plugins, caps),
            Command::External(_) => list_query(query) && self.select(action).is_some(),
            Command::Storage(StorageCommand::TempfileRemove(_) | StorageCommand::TempfileAlias { .. }) => mutation_query(query) && self.select(action).is_some(),
            _ => false,
        };
        valid.then_some(command)
    }
    pub(super) fn select(&self, action: &Action) -> Option<ListedTempFile> {
        let mut matches = self.rows.iter().filter(|row| row.action == *action);
        let row = matches.next()?;
        matches.next().is_none().then(|| row.clone())
    }

    pub(super) fn completed_empty(&self, query: &str) -> bool {
        self.complete && self.query == query && self.rows.is_empty() && self.immediate.is_empty()
    }
}
pub(super) fn requires_listed_target(command: &Command) -> bool {
    matches!(command, Command::External(_) | Command::Storage(StorageCommand::TempfileRemove(_) | StorageCommand::TempfileAlias { .. }))
}

/// Execute through the same checked storage effects and command completions as Search.
pub(super) fn execute_radial(
    command: Command, action: &Action, listed: Option<&ListedTempFile>, source: ActivationSource,
    settings: &external_launch::Settings, current: &dyn Fn() -> bool, claim: impl Fn() -> bool,
) -> Result<multi_launcher::commands::CommandOutcome, multi_launcher::commands::CommandError> {
    use multi_launcher::actions::tempfiles::{self, CreateAndOpenOutcome, PublishedReason};
    use multi_launcher::commands::{CommandBus, CommandError, LauncherRunPreferences};
    let preferences = LauncherRunPreferences { clear_query_after_run: settings.clear_query_after_run,
        hide_after_run: settings.hide_after_run, refocus: false };
    let opened = |outcome| match outcome {
        CreateAndOpenOutcome::Opened(_) => Ok(()),
        CreateAndOpenOutcome::Published { path, reason } => {
            let reason = match reason {
                PublishedReason::Superseded => "request was superseded",
                PublishedReason::Changed => "the file changed",
                PublishedReason::OpenFailed => "the file association failed",
            };
            anyhow::bail!("Temporary file at {} could not be opened: {reason}", path.display())
        }
    };
    match &command {
        Command::Storage(StorageCommand::TempfileNew(alias)) => {
            let effect = tempfiles::create_immediate_and_open_with_effect(alias.as_deref(), current, &claim).and_then(opened);
            CommandBus.complete_checked_tempfile_new(StorageCommand::TempfileNew(alias.clone()), action, source, settings.preserve_command, preferences, effect)
        }
        Command::Storage(StorageCommand::TempfileOpen) => {
            let effect = tempfiles::open_directory_checked(current, &claim);
            CommandBus.complete_checked_tempfile_open(action, source, preferences, effect)
        }
        Command::External(_) => {
            let row = listed.filter(|row| row.action == *action).ok_or_else(|| CommandError::new("launcher", "Temporary file result changed"))?;
            let effect = tempfiles::open_listed_with_effect(row, current, &claim).and_then(opened);
            CommandBus.complete_checked_tempfile_search_open(row, source, preferences, effect)
        }
        Command::Storage(storage @ (StorageCommand::TempfileRemove(_) | StorageCommand::TempfileAlias { .. })) => {
            let row = listed.filter(|row| row.action == *action).ok_or_else(|| CommandError::new("launcher", "Temporary file result changed"))?;
            let effect = tempfiles::mutate_listed_with_effect(row, current, &claim);
            CommandBus.complete_checked_tempfile_mutation(storage.clone(), action, source, effect, preferences)
        }
        _ => Err(CommandError::new("launcher", "Temporary file operation unavailable")),
    }
}
#[derive(Clone)]
pub(super) struct UiReveal {
    pub action: Action,
    pub query: String,
    pub source: ActivationSource,
    pub command: Command,
}

impl RootWindow {
    pub(super) fn queue_radial_tempfile_ui(
        &mut self, binding: multi_launcher::radial::dynamic::FrozenBinding, clear: UiReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
        config: multi_launcher::radial::model::ConfigRevision, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(current(), "The radial temporary-file query changed.");
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) && window.is_window_active() {
            return self.dispatch_radial_tempfile_ui(&clear, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = radial_saved_actions::Reveal { revision, config, foreground, keyboard_target: None, binding,
            command: clear.command.clone(), snippet: None, window_close: None,
            file_search: None, note_history: None, mention: None, todo: None, missing: None,
            tempfile_ui: Some(clear), current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)),
            "The launcher could not accept the radial temporary-file review.");
        Ok(())
    }

    pub(super) fn dispatch_radial_tempfile_ui(&mut self, clear: &UiReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let effective = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        anyhow::ensure!(current() && parse_action(&clear.action).ok().as_ref() == Some(&clear.command)
            && !window.has_active_dialog(cx) && !window.has_active_prompt() && !self.external_launch.operation_pending(),
            "The radial temporary-file destination is unavailable.");
        match &clear.command {
            Command::Storage(StorageCommand::TempfileClear) => {
                anyhow::ensure!(current_clear(&clear.query, &clear.action, effective.as_deref(), self.enabled_capabilities.as_ref()),
                    "The radial temporary-file review is unavailable.");
                let launcher_query = self.query.read(cx).value().to_string();
                anyhow::ensure!(self.start_tempfile_clear_from(tempfile_clear::Origin::Radial { current, launcher_query },
                    clear.query.clone(), clear.action.clone(), clear.source, window, cx),
                    "The launcher could not admit the radial temporary-file review.");
            }
            Command::Storage(StorageCommand::TempfileDialog) => {
                anyhow::ensure!(tempfile_view::current_provider(&clear.query, &clear.action, effective.as_deref(), self.enabled_capabilities.as_ref())
                    && window.is_window_active() && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                    && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx),
                    "The launcher could not admit the radial temporary-file editor.");
                self.open_tempfile(window, cx);
                anyhow::ensure!(self.tempfile_view.as_ref().is_some_and(|view| view.read(cx).open), "The temporary-file editor did not open.");
            }
            _ => anyhow::bail!("The radial temporary-file destination changed."),
        }
        Ok(())
    }
}
impl RootWindow {
    pub(super) fn start_tempfile_search(&mut self, query: String, other: Vec<(String, Action)>, scroll: bool, cx: &mut Context<Self>) {
        self.publish_launcher_provider_results(query.clone(), other.clone(), scroll, cx);
        let enabled = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            .map(|membership| membership.into_owned());
        if !self::enabled(enabled.as_ref(), self.enabled_capabilities.as_ref()) { return; }
        self.tempfile_search.pending = Some(Request { query, generation: self.launcher_results.generation,
            revision: self.tempfile_search.revision, other, enabled, caps: self.enabled_capabilities.clone() });
        self.launch_tempfile_search(cx);
    }
    fn launch_tempfile_search(&mut self, cx: &mut Context<Self>) {
        if self.tempfile_search.active { return; }
        if self.restart_admission.is_fenced() { self.tempfile_search.retire(); return; }
        let Some(request) = self.tempfile_search.pending.take() else { return; };
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if !enabled(effective.as_deref(), self.enabled_capabilities.as_ref()) { return; }
        self.tempfile_search.active = true;
        let query = request.query.clone();
        let plugin_set = request.enabled.clone();
        let caps = request.caps.clone();
        let cancellation = self.tempfile_search.cancellation.clone();
        let expected = cancellation.load(Ordering::Acquire);
        let task = cx.background_executor().spawn(async move {
            let (effective, _) = multi_launcher::common::query::split_action_filters(&query);
            let rows = multi_launcher::actions::tempfiles::list_checked_in(&multi_launcher::plugins::tempfile::storage_dir(), &effective, || cancellation.load(Ordering::Acquire) == expected).map_err(|error| error.to_string())?;
            let routed = search_providers::search_routed([&Rows(&rows) as &dyn Plugin], &query, plugin_set.as_ref(), caps.as_ref());
            let accepted: HashSet<_> = routed.into_iter().filter(|(name, _)| name == "tempfile")
                .map(|(_, action)| (action.label, action.desc, action.action, action.args)).collect();
            Ok::<_, String>(rows.into_iter().filter(|row| accepted.contains(&(row.action.label.clone(), row.action.desc.clone(), row.action.action.clone(), row.action.args.clone()))).collect::<Vec<_>>())
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let rows = task.await;
            let _ = root.update(cx, |root, cx| {
                root.tempfile_search.active = false;
                let current = root.tempfile_search.revision == request.revision
                    && root.launcher_results.generation == request.generation && root.launcher_results.query == request.query
                    && root.query.read(cx).value().as_str() == request.query
                    && root.root_visibility.active.load(Ordering::Acquire) && root.root_visibility.visible.load(Ordering::Acquire)
                    && !root.restart_admission.is_fenced() && enabled(
                        super::plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending).as_deref(),
                        root.enabled_capabilities.as_ref());
                if current { match rows { Ok(rows) => {
                    root.tempfile_search.diagnostic = None;
                    let mut combined = request.other;
                    let names: Vec<_> = root.search_catalog.providers.plugins().map(|plugin| plugin.name().to_owned()).collect();
                    let position = names.iter().position(|name| name == "tempfile").unwrap_or(names.len());
                    let index = combined.iter().position(|(name, _)| names.iter().position(|candidate| candidate == name).is_some_and(|i| i > position)).unwrap_or(combined.len());
                    for (offset, row) in rows.iter().enumerate() { combined.insert(index + offset, ("tempfile".into(), row.action.clone())); }
                    root.tempfile_search.projection = Some((request.query.clone(), rows.iter().map(|row| (row.action.action.clone(), row.action.clone())).collect()));
                    root.publish_launcher_provider_results(request.query.clone(), combined, false, cx);
                    root.tempfile_search.projection = None;
                    root.tempfile_search.published = Some((request.query, root.launcher_results.generation, rows, Arc::new(AtomicBool::new(true))));
                    cx.notify();
                }, Err(error) => {
                    root.tempfile_search.diagnostic = Some(format!("Could not list temporary files: {error}"));
                    cx.notify();
                } } }
                root.launch_tempfile_search(cx);
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn designer_tempfile_mutations_require_exact_unique_listing_and_live_effect() {
        use super::{RadialProjection, Command, StorageCommand, ActivationSource, requires_listed_target, execute_radial};
        use std::sync::atomic::Ordering;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("owned.txt");
        let sibling = dir.path().join("sibling.txt");
        std::fs::write(&file, b"owned").unwrap();
        std::fs::write(&sibling, b"sibling").unwrap();
        let settings = super::external_launch::Settings { preserve_command: false, clear_query_after_run: false,
            hide_after_run: false, history_limit: 10, enable_toasts: false, show_error_toasts: false,
            show_inline_errors: false, toast_duration: 1.0, clipboard_modify_hide_after_apply: false };
        let new = RadialProjection::project_in(dir.path(), "tmp new witness", || true).unwrap();
        let command = new.command("tmp new witness", &new.rows()[0], None, None).unwrap();
        assert!(matches!(command, Command::Storage(StorageCommand::TempfileNew(_))));
        assert!(!requires_listed_target(&command));
        for query in ["tmp alias owned.txt invalid/alias", "tmp alias owned.txt witness"] {
            let mut projection = RadialProjection::project_in(dir.path(), query, || true).unwrap();
            let action = projection.rows()[0].clone();
            let listed = projection.select(&action).unwrap();
            let command = projection.command(query, &action, None, None).unwrap();
            assert!(requires_listed_target(&command));
            projection.rows.push(listed.clone());
            assert!(projection.select(&action).is_none());
            assert!(projection.command(query, &action, None, None).is_none());
            assert!(execute_radial(command.clone(), &action, None, ActivationSource::RadialRelease, &settings, &|| true, || panic!("missing listing" )).is_err());
            assert!(execute_radial(command.clone(), &action, Some(&listed), ActivationSource::RadialRelease, &settings, &|| false, || panic!("stale reveal")).is_err());
            if !query.contains('/') {
                let host_live = AtomicBool::new(true);
                assert!(execute_radial(command.clone(), &action, Some(&listed), ActivationSource::RadialRelease, &settings,
                    &|| host_live.load(Ordering::Acquire), || { host_live.store(false, Ordering::Release); true }).is_err());
                assert!(file.exists());
            }
            let claimed = AtomicBool::new(false);
            let claim = || claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok();
            let outcome = execute_radial(command, &action, Some(&listed), ActivationSource::RadialRelease, &settings, &|| true, claim);
            if query.contains('/') {
                assert!(outcome.is_err());
                assert!(!claimed.load(Ordering::Acquire));
                assert!(file.exists());
            } else {
                assert!(outcome.is_ok());
                assert!(claimed.load(Ordering::Acquire));
                assert!(!file.exists());
            }
        }
        let renamed = dir.path().join("temp_witness.txt");
        let query = "tmp rm witness";
        let projection = RadialProjection::project_in(dir.path(), query, || true).unwrap();
        let action = projection.rows()[0].clone();
        let command = projection.command(query, &action, None, None).unwrap();
        let listed = projection.select(&action).unwrap();
        let claim = AtomicBool::new(false);
        let attempt = || execute_radial(command.clone(), &action, Some(&listed), ActivationSource::RadialRelease, &settings,
            &|| true, || claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok());
        assert!(attempt().is_ok());
        assert!(attempt().is_err());
        assert!(!renamed.exists());
        std::fs::write(&renamed, b"replacement").unwrap();
        assert!(execute_radial(command, &action, Some(&listed), ActivationSource::RadialRelease, &settings,
            &|| true, || panic!("replacement cannot claim the old operation")).is_err());
        assert_eq!(std::fs::read(&renamed).unwrap(), b"replacement");
        assert_eq!(std::fs::read(&sibling).unwrap(), b"sibling");
    }
    #[::core::prelude::v1::test]
    fn designer_tempfile_empty_and_duplicate_admission() {
        let directory = tempfile::tempdir().unwrap();
        let mut projection = super::RadialProjection::project_in(directory.path(), "tmp", || true).unwrap();
        let stock = projection.rows()[0].clone();
        assert!(!projection.completed_empty("tmp"));
        projection.immediate.push(stock.clone());
        assert!(projection.command("tmp", &stock, None, None).is_none());
        let empty = super::RadialProjection { query: "tmp list".into(), rows: Vec::new(), immediate: Vec::new(), complete: true };
        assert!(empty.completed_empty("tmp list"));
        assert!(!empty.completed_empty("tmp"));
        assert!(super::RadialProjection::project_in(directory.path(), "tmp list", || false).is_err());
    }
    #[::core::prelude::v1::test]
    fn radial_command_admission_rejects_nonstock_stale_and_disabled_rows() {
        let directory = tempfile::tempdir().unwrap();
        let projection = super::RadialProjection::project_in(directory.path(), "tmp", || true).unwrap();
        let stock = projection.rows().remove(0);
        assert!(matches!(projection.command("tmp", &stock, None, None),
            Some(super::Command::Storage(super::StorageCommand::TempfileDialog))));
        assert!(projection.command("tmp open", &stock, None, None).is_none());
        assert!(projection.command("tmp", &stock, Some(&std::collections::HashSet::new()), None).is_none());
        let mut forged = stock.clone();
        forged.action = "query:other".into();
        assert!(projection.command("tmp", &forged, None, None).is_none());
        forged.action = "tempfile:invalid".into();
        assert!(projection.command("tmp", &forged, None, None).is_none());
    }
    #[::core::prelude::v1::test]
    fn radial_immediate_projection_does_not_require_storage_scan() {
        let directory = tempfile::tempdir().unwrap();
        let absent = directory.path().join("missing");
        let projection = super::RadialProjection::project_in(&absent, "tmp clear", || true).unwrap();
        let clear = multi_launcher::plugins::tempfile::clear_action("tmp clear").unwrap();
        assert_eq!(projection.rows(), vec![clear.clone()]);
        assert!(projection.select(&clear).is_none());
    }
    #[::core::prelude::v1::test]
    fn radial_projection_rejects_retired_scan_and_forged_row() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("owned.txt");
        std::fs::write(&path, b"owned").unwrap();
        let projection = super::RadialProjection::project_in(directory.path(), "tmp list owned", || true).unwrap();
        let row = multi_launcher::plugins::tempfile::list_action(&path);
        assert!(projection.select(&row).is_some());
        let mut forged = row;
        forged.label.push('!');
        assert!(projection.select(&forged).is_none());
        assert!(super::RadialProjection::project_in(directory.path(), "tmp list owned", || false).is_err());
    }
    #[::core::prelude::v1::test]
    fn clear_requires_exact_installed_stock_row_and_capability() {
        let enabled = std::collections::HashSet::from(["tempfile".to_owned()]);
        let action = multi_launcher::plugins::tempfile::clear_action(" tmp clear ").unwrap();
        assert_eq!(
            super::search_providers::tempfile_rows("tmp clear", Some(&enabled), None),
            vec![action.clone()]
        );
        assert!(super::current_clear("tmp clear", &action, Some(&enabled), None));
        assert!(super::current_clear("!id:unrelated tmp clear", &action, Some(&enabled), None));
        assert!(!super::current_clear("!id:tempfile:clear tmp clear", &action, Some(&enabled), None));
        assert!(super::publication_allows("tmp clear", &action, false, Some(&enabled), None));
        assert!(!super::current_clear("tmp clear extra", &action, Some(&enabled), None));
        assert!(!super::current_clear("tmp clear", &action, Some(&std::collections::HashSet::new()), None));
        let caps = std::collections::HashMap::from([("tempfile".to_owned(), Vec::new())]);
        assert!(!super::current_clear("tmp clear", &action, Some(&enabled), Some(&caps)));
        let mut forged = action.clone();
        forged.desc.push('!');
        assert!(!super::current_clear("tmp clear", &forged, Some(&enabled), None));
        assert!(multi_launcher::plugin::Plugin::search(
            &multi_launcher::plugins::tempfile::TempfilePlugin,
            "tmp clear",
        ).contains(&action));
    }

    #[::core::prelude::v1::test]
    fn immediate_open_requires_exact_provider_row_and_capability() {
        let enabled = std::collections::HashSet::from(["tempfile".to_owned()]);
        let row = super::super::search_providers::tempfile_rows("tmp open", Some(&enabled), None).remove(0);
        assert!(super::current_open("tmp open", &row, Some(&enabled), None));
        assert!(super::publication_allows("tmp open", &row, false, Some(&enabled), None));
        assert!(!super::current_open("tmp open extra", &row, Some(&enabled), None));
        assert!(!super::current_open("tmp open", &row, Some(&std::collections::HashSet::new()), None));
        let caps = std::collections::HashMap::from([("tempfile".to_owned(), Vec::new())]);
        assert!(!super::current_open("tmp open", &row, Some(&enabled), Some(&caps)));
        let mut forged = row.clone(); forged.desc.push('!');
        assert!(!super::current_open("tmp open", &forged, Some(&enabled), None));
    }

    #[::core::prelude::v1::test]
    fn immediate_create_requires_exact_live_provider_row() {
        let enabled = std::collections::HashSet::from(["tempfile".to_owned()]);
        let action = super::super::search_providers::tempfile_rows("tmp new café notes", Some(&enabled), None).remove(0);
        assert!(super::current_create("tmp new café notes", &action, Some(&enabled), None));
        assert!(super::publication_allows("tmp new café notes", &action, false, Some(&enabled), None));
        assert!(!super::publication_allows("tmp new café notes", &action, false, Some(&std::collections::HashSet::new()), None));
        assert!(!super::current_create("tmp new other", &action, Some(&enabled), None));
        assert!(!super::current_create("tmp new café notes", &action, Some(&std::collections::HashSet::new()), None));
        let mut forged = action.clone(); forged.label.push('!');
        assert!(!super::current_create("tmp new café notes", &forged, Some(&enabled), None));
    }

    use super::{Owner, enabled, list_query, mutation_query};
    use std::sync::{Arc, atomic::AtomicBool};

    #[::core::prelude::v1::test]
    fn exact_stock_composition_and_retired_receipt() {
        let temporary = tempfile::tempdir().unwrap();
        let dir = temporary.path().join("owned");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Café.txt"), b"owned").unwrap();
        let query = "tmp list CAFÉ";
        let rows = multi_launcher::actions::tempfiles::list_checked_in(&dir, query, || true).unwrap();
        let action = rows[0].action.clone();
        let catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let composed = catalog.compose(query, vec![("tempfile".into(), action.clone())], false);
        assert!(composed.iter().any(|row| row.action == action));
        let mut owner = Owner::default();
        owner.diagnostic = Some("Could not list temporary files: denied".into());
        owner.published = Some((query.into(), 7, rows, Arc::new(AtomicBool::new(true))));
        assert!(owner.receipt(7, query, &action).is_some());
        assert!(owner.receipt(8, query, &action).is_none());
        assert!(owner.receipt(7, "tmp list other", &action).is_none());
        owner.retire();
        assert!(owner.diagnostic().is_none());
        assert!(owner.receipt(7, query, &action).is_none());
        assert!(list_query(query));
        assert!(!list_query("tmp open"));
        assert!(!enabled(Some(&std::collections::HashSet::new()), None));
    }

    #[::core::prelude::v1::test]
    fn mutation_receipt_preserves_stock_query_and_full_action() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("Café.txt");
        std::fs::write(&path, b"owned").unwrap();
        let query = "tmp alias Café.txt new name";
        let rows = multi_launcher::actions::tempfiles::list_checked_in(temporary.path(), query, || true).unwrap();
        assert_eq!(rows.len(), 1);
        let action = multi_launcher::plugins::tempfile::alias_action(&path, "Café.txt", "new name");
        assert_eq!(rows[0].action, action);
        let mut owner = Owner::default();
        owner.published = Some((query.into(), 2, rows, Arc::new(AtomicBool::new(true))));
        assert!(owner.receipt(2, query, &action).is_some());
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(owner.receipt(2, query, &forged).is_none());
        assert!(owner.receipt(2, "tmp alias Café.txt other", &action).is_none());
        owner.retire();
        assert!(owner.receipt(2, query, &action).is_none());
        assert!(mutation_query("tmp rm CAFÉ"));
        assert!(!mutation_query("tmp alias Café.txt"));
    }
}
