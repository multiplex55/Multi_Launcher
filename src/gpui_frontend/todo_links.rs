//! Exact-ID Todo Links Search. The source ID is a command argument, even though
//! the general Search grammar also uses `id:` as an action filter.
use super::*;
use multi_launcher::{
    commands::QueryCommand,
    common::query::{split_action_filters, tokenize_query_with_raw},
    linking::{EntityKey, LinkResolverCatalog, LinkTarget, parse_link_id},
    plugins::{link::{LinkPlugin, LinkSearchRequest, classify_link_search_query, project_link_search_actions},
        note::{self, Note}, todo::{self, CheckedTodoOwner, CheckedTodoSnapshot}},
};

// Preserve legacy IDs with spaces. Keep recognized filters around the command
// for the generic router. Fuzzy and JSON requests stay separate.
fn selector(query: &str) -> Option<(&str, &str, &str)> {
    let raw = query.trim();
    let mut command = raw;
    if raw.split_whitespace().next()?.contains(':') {
        for token in tokenize_query_with_raw(raw) {
            if !split_action_filters(&token.raw).0.is_empty() { break; }
            command = command.strip_prefix(&token.raw)?.trim_start();
        }
    }
    let leading = raw[..raw.len() - command.len()].trim_end();
    let suffix = multi_launcher::common::strip_prefix_ci(command, "todo links ")?
        .trim_start().strip_prefix("id:")?.trim();
    if suffix.is_empty() || suffix.contains("--json") { return None; }
    let mut id = suffix;
    for token in tokenize_query_with_raw(suffix).into_iter().skip(1).rev() {
        if !split_action_filters(&token.raw).0.is_empty() { break; }
        id = id.strip_suffix(&token.raw)?.trim_end();
    }
    Some((id, leading, suffix[id.len()..].trim_start()))
}

pub(super) fn is_query(query: &str) -> bool { selector(query).is_some() }

// Keep direct Link Search out of the Todo Links selector used by radial playback.
pub(super) fn direct_query(query: &str) -> bool {
    if !query.contains("link://") { return false; }
    let effective = split_action_filters(query).0;
    matches!(classify_link_search_query(&effective), LinkSearchRequest::Resolve(id)
        if parse_link_id(id).is_ok_and(|link| link.target_type == LinkTarget::Todo))
}

fn direct_rows(query: &str, todos: &[todo::TodoEntry]) -> Option<Vec<(String, Action)>> {
    multi_launcher::plugin::project_filtered_plugins_with_origin(
        [&LinkPlugin as &dyn multi_launcher::plugin::Plugin], query, None, None, |_, effective| {
            let request = classify_link_search_query(effective);
            let LinkSearchRequest::Resolve(id) = request else { return Err(()) };
            let link = parse_link_id(id).map_err(|_| ())?;
            if link.target_type != LinkTarget::Todo { return Err(()); }
            let mut catalog = LinkResolverCatalog::default();
            // The Link catalog tracks existence. The destination query resolves
            // duplicate IDs to its stock candidate guidance without editing a Todo.
            if todos.iter().any(|todo| todo.id == link.target_id) {
                catalog.add_target(EntityKey::new(LinkTarget::Todo, link.target_id));
            }
            Ok(project_link_search_actions(request, &catalog))
        },
    ).ok()
}

pub(super) fn exact_destination_id(action: &str) -> Option<&str> {
    let query = action.strip_prefix("query:")?;
    let id = query.strip_prefix("todo links id:")?;
    (selector(query) == Some((id, "", ""))).then_some(id)
}

pub(super) fn bare_query(query: &str) -> bool {
    !is_query(query) && split_action_filters(query).0.eq_ignore_ascii_case("todo links")
}

pub(super) fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|set| set.contains("todo"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "todo")
}

// Direct links belong to Link Search. Reading the checked Todo catalog does not
// admit Todo Search or any Todo mutation.
fn direct_link_admitted(
    plugins: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
    uncertain: bool,
    pending_membership: Option<&str>,
) -> bool {
    !uncertain && !matches!(pending_membership, Some("link" | "todo"))
        && link_search::provider_enabled(plugins, caps)
}

pub(super) struct Request {
    query: String,
    membership: Option<(Arc<AtomicU64>, u64)>,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
}

struct Source {
    request: Request,
    version: u64,
    direct: bool,
}

pub(super) struct Projection {
    source: Arc<Source>,
    rows: Vec<Arc<Receipt>>,
    complete: bool,
}

pub(super) enum Destination {
    Note(Arc<Note>),
    Set(String),
}

pub(super) struct Receipt {
    source: Arc<Source>,
    pub(super) action: Action,
    destination: Destination,
}

impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TodoLink").field("action", &self.action)
            .field("generation", &self.source.request.snapshot.generation)
            .field("version", &self.source.version).finish()
    }
}

impl PartialEq for Receipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source) && self.action == other.action
    }
}

impl Eq for Receipt {}

fn destination(row: &Action, notes: &[Note]) -> Option<Destination> {
    if row.args.is_some() { return None; }
    if let Some(query) = row.action.strip_prefix("query:") {
        // Missing, ambiguous and empty sources only offer stock query guidance.
        return (query == "todo links " || is_query(query)).then(|| Destination::Set(query.to_owned()));
    }
    let link = parse_link_id(row.action.strip_prefix("link:open:")?).ok()?;
    if link.anchor.is_some() { return None; }
    match link.target_type {
        LinkTarget::Note => {
            let mut matches = notes.iter().filter(|note| note.slug == link.target_id);
            let note = matches.next()?;
            matches.next().is_none().then(|| Destination::Note(Arc::new(note.clone())))
        }
        LinkTarget::Todo => {
            let query = format!("todo links id:{}", link.target_id);
            // Missing and ambiguous IDs belong to the destination query's
            // guidance. This handoff never opens or mutates a Todo directly.
            (selector(&query) == Some((link.target_id.as_str(), "", "")))
                .then_some(Destination::Set(query))
        }
        _ => None,
    }
}

impl Request {
    pub(super) fn pinned(query: &str, owner: Arc<CheckedTodoOwner>, snapshot: Arc<CheckedTodoSnapshot>) -> Self {
        Self { query: query.to_owned(), membership: None, owner, snapshot }
    }

    pub(super) fn with_membership(mut self, membership: Option<(Arc<AtomicU64>, u64)>) -> Self {
        self.membership = membership;
        self
    }

    pub(super) fn project_for_launcher(self) -> Option<Projection> {
        if !direct_query(&self.query) { return self.project(); }
        if !self.snapshot.actionable || !Arc::ptr_eq(&self.owner.snapshot(), &self.snapshot) {
            return None;
        }
        let routed = direct_rows(&self.query, &self.snapshot.entries)?;
        let source = Arc::new(Source { request: self, version: note::note_version(), direct: true });
        let rows = routed.into_iter().filter_map(|(_, action)| {
            let destination = if action.action == "query:link " && action.args.is_none() {
                Destination::Set("link ".to_owned())
            } else {
                destination(&action, &[])?
            };
            Some(Arc::new(Receipt { source: source.clone(), action, destination }))
        }).collect();
        source.current().then_some(Projection { source, rows, complete: false })
    }

    pub(super) fn project(self) -> Option<Projection> {
        if !self.snapshot.actionable || !Arc::ptr_eq(&self.owner.snapshot(), &self.snapshot) {
            return None;
        }
        let (id, leading, trailing) = selector(&self.query)?;
        let (version, notes) = note::note_cache_snapshot_with_version().ok()?;
        let actions = todo::todo_links_for_id(id, &self.snapshot.entries, &notes);
        let routed = search_providers::search_routed(
            [&search_providers::TodoEditRows(&actions) as &dyn multi_launcher::plugin::Plugin],
            &format!("{leading} todo links {trailing}"), None, None,
        );
        let source = Arc::new(Source { request: self, version, direct: false });
        let routed_count = routed.len();
        let rows: Vec<_> = routed.into_iter().filter_map(|(_, action)| {
            let destination = destination(&action, &notes)?;
            Some(Arc::new(Receipt { source: source.clone(), action, destination }))
        }).collect();
        let complete = rows.len() == routed_count;
        source.current().then_some(Projection { source, rows, complete })
    }
}

impl Source {
    fn current(&self) -> bool {
        self.request.membership.as_ref().is_none_or(|(epoch, revision)| epoch.load(Ordering::Acquire) == *revision)
            && (self.direct || self.version == note::note_version()) && self.request.snapshot.actionable
            && Arc::ptr_eq(&self.request.snapshot, &self.request.owner.snapshot())
    }

    fn admitted(&self, root: &RootWindow, query: &str) -> bool {
        self.request.query == query
            && (if self.direct { root.direct_todo_link_enabled() } else { root.todo_edit_search_enabled() })
            && self.current()
            && self.request.membership.as_ref().is_none_or(|(epoch, _)| Arc::ptr_eq(epoch, &root.todo_membership_epoch))
            && root.todo_owner.lock().ok().is_some_and(|slot| matches!(slot.as_ref(),
                Some(Ok(owner)) if Arc::ptr_eq(owner, &self.request.owner)))
    }
}

impl Projection {
    pub(super) fn radial_complete(&self) -> bool { self.complete }
    pub(super) fn radial_rows(&self) -> &[Arc<Receipt>] { &self.rows }

    pub(super) fn radial_current(&self) -> bool { self.source.current() }

}

impl Receipt {
    pub(super) fn radial_destination(&self) -> &Destination { &self.destination }
    pub(super) fn radial_note_version(&self) -> u64 { self.source.version }

    pub(super) fn query(&self) -> &str { &self.source.request.query }

    pub(super) fn provider(&self) -> &'static str {
        if self.source.direct { "link" } else { "todo" }
    }

    pub(super) fn durable_current(&self, current: impl Fn() -> bool) -> bool {
        let request = &self.source.request;
        request.owner.durable_snapshot_current(&request.snapshot, || self.source.current() && current()).unwrap_or(false)
    }

    fn current(self: &Arc<Self>, root: &RootWindow, generation: u64, index: usize) -> bool {
        self.source.admitted(root, self.query())
            && (!self.source.direct || (!root.pending_search_save.pending_for("link")
                && !root.pending_search_save.pending_for("todo")))
            && self.published(&root.launcher_results, generation, index)
    }

    fn published(self: &Arc<Self>, results: &LauncherSearchResults, generation: u64, index: usize) -> bool {
        results.resolve_result(generation, index, self.query()).is_some_and(|row|
            row.action == self.action && matches!(row.origin, LauncherResultOrigin::TodoLink(receipt)
                if Arc::ptr_eq(&receipt, self)))
    }

    pub(super) fn current_note(self: &Arc<Self>, root: &RootWindow, generation: u64, index: usize,
        note: &Note, version: u64) -> bool {
        self.source.version == version && self.current(root, generation, index)
            && matches!(&self.destination, Destination::Note(expected) if expected.as_ref() == note)
    }
}

impl RootWindow {
    // Notes owns the source. Todo Search capability is checked separately
    // when composing results for the new query.
    pub(super) fn start_mention_handoff(&mut self, generation: u64, index: usize, epoch: u64,
        query: String, action: Action, source: ActivationSource, origin: LauncherResultActivationOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        let effective = split_action_filters(&query).0;
        let Some((version, todos)) = self.search_catalog.providers.mention_todos(&effective) else { return; };
        if exact_destination_id(&action.action).is_none()
            || !notes_provider_row_is_current(&self.search_catalog.providers, &query, &action,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) { return; }
        let Ok(Command::Query(command @ QueryCommand::Set { .. })) = parse_action(&action) else { return; };
        let Some(native) = self.native_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let host = window.window_handle();
        let focus = window.focused(cx);
        if window.has_active_dialog(cx) || !self.external_owner_is_current(focus.as_ref(), window, cx)
            || current_foreground_identity() != Some(native.identity) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let signal = self.launcher_results.generation_signal.clone();
        let activation = self.search_command_epoch_signal.clone();
        let check = cx.background_executor().spawn(async move {
            todos.durable_current(|| signal.load(Ordering::Acquire) == generation
                && activation.load(Ordering::Acquire) == epoch && note::note_version() == version
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity))
        });
        cx.spawn(async move |weak, cx| {
            if !check.await { return; }
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| {
                    if root.search_command_epoch != epoch || root.restart_admission.is_fenced()
                        || root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "notes")
                        || root.query.read(cx).value().as_str() != query
                        || !root.external_owner_is_current(focus.as_ref(), window, cx)
                        || window.has_active_dialog(cx) || root.dashboard_body_owned(cx)
                        || !root.launcher_result_activation_is_live(origin, window, cx)
                        || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                        || current_foreground_identity() != Some(native.identity) || note::note_version() != version
                        || !root.launcher_results.resolve_result(generation, index, &query).is_some_and(|row|
                            row.action == action && matches!(row.origin, LauncherResultOrigin::Provider(name) if name == "notes"))
                        || !notes_provider_row_is_current(&root.search_catalog.providers, &query, &action,
                            root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()) { return; }
                    let outcome = multi_launcher::commands::handlers::handle_query(&command, source);
                    if let Err(error) = root.apply_query_set_outcome(outcome, permit, window, cx) {
                        root.launcher_search_error = Some(error);
                    }
                    cx.notify();
                });
            });
        }).detach();
    }

    pub(super) fn direct_todo_link_enabled(&self) -> bool {
        direct_link_admitted(
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
            self.plugin_membership_uncertain, self.plugin_membership_pending.map(|plugin| plugin.id()),
        ) && !self.pending_search_save.pending_for("link") && !self.pending_search_save.pending_for("todo")
    }

    pub(super) fn todo_links_request(&self, query: &str) -> Option<Request> {
        let direct = direct_query(query);
        let admitted = if direct { self.direct_todo_link_enabled() }
            else { is_query(query) && self.todo_edit_search_enabled() };
        if !admitted
            || self.todo_links.as_ref().is_some_and(|projection| projection.source.admitted(self, query))
        { return None; }
        if !direct {
            if self.search_catalog.providers.notes_owner().lock().ok()?.is_none() { return None; }
        }
        let owner = self.todo_owner.lock().ok()?.as_ref()?.as_ref().ok()?.clone();
        let snapshot = owner.snapshot();
        snapshot.actionable.then(|| Request { query: query.to_owned(), owner, snapshot, membership: Some((self.todo_membership_epoch.clone(), self.todo_membership_epoch.load(Ordering::Acquire))) })
    }

    pub(super) fn install_todo_links(&mut self, projection: Projection) -> bool {
        if !projection.source.admitted(self, &self.launcher_results.query) { return false; }
        self.todo_links = Some(projection);
        true
    }

    pub(super) fn todo_links_rows(&self, query: &str) -> Vec<Arc<Receipt>> {
        self.todo_links.as_ref().filter(|projection| projection.source.admitted(self, query))
            .map_or_else(Vec::new, |projection| projection.rows.clone())
    }

    pub(super) fn activate_todo_link(&mut self, receipt: Arc<Receipt>, generation: u64, index: usize,
        epoch: u64, source: ActivationSource, origin: LauncherResultActivationOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.source.direct {
            self.apply_todo_link(receipt, generation, index, source, window, cx);
            return;
        }
        if !receipt.current(self, generation, index) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let host = window.window_handle();
        let focus = window.focused(cx);
        if window.has_active_dialog(cx) || !self.external_owner_is_current(focus.as_ref(), window, cx)
            || current_foreground_identity() != Some(native.identity) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let signal = self.launcher_results.generation_signal.clone();
        let activation = self.search_command_epoch_signal.clone();
        let checked = receipt.clone();
        let check = cx.background_executor().spawn(async move {
            let _permit = permit;
            checked.durable_current(|| signal.load(Ordering::Acquire) == generation
                && activation.load(Ordering::Acquire) == epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity))
        });
        cx.spawn(async move |weak, cx| {
            if !check.await { return; }
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| {
                    if root.search_command_epoch != epoch || root.restart_admission.is_fenced()
                        || !root.external_owner_is_current(focus.as_ref(), window, cx)
                        || window.has_active_dialog(cx) || root.dashboard_body_owned(cx)
                        || !root.launcher_result_activation_is_live(origin, window, cx)
                        || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                        || current_foreground_identity() != Some(native.identity) { return; }
                    root.apply_todo_link(receipt, generation, index, source, window, cx);
                });
            });
        }).detach();
    }

    fn apply_todo_link(&mut self, receipt: Arc<Receipt>, generation: u64, index: usize,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, generation, index)
            || self.query.read(cx).value().as_str() != receipt.query() { return; }
        match &receipt.destination {
            Destination::Note(note) => self.open_checked_note(
                note.as_ref().clone(), receipt.source.version,
                note_editor::OpenOrigin::TodoLink { generation, index, receipt: receipt.clone() }, window, cx,
            ),
            Destination::Set(query) => {
                let Some(permit) = self.restart_admission.admit() else { return; };
                let command = QueryCommand::Set { query: query.clone(), argument: None };
                let outcome = multi_launcher::commands::handlers::handle_query(&command, source);
                if let Err(error) = self.apply_query_set_outcome(outcome, permit, window, cx) {
                    self.launcher_search_error = Some(error);
                }
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn direct_todo_link_admission_uses_link_search_without_enabling_todo_search() {
        let plugins = HashSet::from(["link".to_owned()]);
        let caps = HashMap::from([("todo".to_owned(), Vec::new()),
            ("link".to_owned(), vec!["search".to_owned()])]);
        assert!(!enabled(Some(&plugins), Some(&caps)));
        assert!(direct_link_admitted(Some(&plugins), Some(&caps), false, None));
        assert!(!direct_link_admitted(Some(&plugins), Some(&caps), true, None));
        for pending in ["link", "todo"] {
            assert!(!direct_link_admitted(Some(&plugins), Some(&caps), false, Some(pending)));
        }
        assert!(!direct_link_admitted(Some(&HashSet::from(["todo".to_owned()])), Some(&caps), false, None));
        let disabled_link = HashMap::from([("link".to_owned(), Vec::new())]);
        assert!(!direct_link_admitted(Some(&plugins), Some(&disabled_link), false, None));
    }

    #[::core::prelude::v1::test]
    fn direct_todo_link_uses_stock_rows_and_hands_off_query_guidance() {
        use multi_launcher::platform::app_data::AppDataRoot;
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(todo::TODO_FILE);
        std::fs::write(&path, r#"[
            {"id":"other task","text":"Target","done":false},
            {"id":"duplicate","text":"One","done":false},
            {"id":"duplicate","text":"Two","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let request = |query: &str| Request::pinned(query, owner.clone(), snapshot.clone());
        let query = "link link://todo/other%20task";
        assert!(direct_query(query));
        assert!(!is_query(query));
        assert!(request(query).project().is_none());
        for other in ["link link://note/x", "link link://todo/", "link", "todo links id:x"] {
            assert!(!direct_query(other));
        }
        let projection = request(query).project_for_launcher().unwrap();
        assert_eq!(projection.rows.len(), 1);
        let row = &projection.rows[0];
        assert_eq!(row.provider(), "link");
        assert_eq!(row.action.action, "link:open:link://todo/other%20task");
        assert_eq!(row.action.label, "Open link://todo/other%20task");
        assert!(matches!(&row.destination, Destination::Set(query) if query == "todo links id:other task"));
        assert!(row.durable_current(|| true));
        assert!(!row.durable_current(|| false));
        let plugins = HashSet::from(["link".to_owned()]);
        let caps = HashMap::from([("link".to_owned(), vec!["search".to_owned()]),
            ("todo".to_owned(), Vec::new())]);
        assert!(direct_link_admitted(Some(&plugins), Some(&caps), false, None));
        assert!(!enabled(Some(&plugins), Some(&caps)));
        let catalog = super::super::tests::completion_catalog(Vec::new(), true, Some(&plugins));
        let composed = catalog.compose_with_relationships(query,
            vec![(row.provider().to_owned(), row.action.clone())], false, None, None, &projection.rows);
        assert_eq!(composed.len(), 1);
        assert_eq!(composed[0].action, row.action);
        assert!(matches!(&composed[0].origin, LauncherResultOrigin::TodoLink(receipt) if Arc::ptr_eq(receipt, row)));
        let mut published = LauncherSearchResults::default();
        published.replace(query.into(), composed, Default::default(), 2);
        assert!(row.published(&published, published.generation, 0));
        for (other_query, provider) in [(query, "todo"), ("link link://todo/missing", "link")] {
            let rows = catalog.compose_with_relationships(other_query,
                vec![(provider.to_owned(), row.action.clone())], false, None, None, &projection.rows);
            assert!(!rows.iter().any(|result| matches!(&result.origin, LauncherResultOrigin::TodoLink(_))));
        }
        let filtered = request("link link://todo/other%20task !kind:link").project_for_launcher().unwrap();
        assert!(filtered.rows.is_empty());
        let duplicate = request("link link://todo/duplicate").project_for_launcher().unwrap();
        assert!(matches!(&duplicate.rows[0].destination, Destination::Set(query) if query == "todo links id:duplicate"));
        assert_eq!(duplicate.rows[0].action.action, "link:open:link://todo/duplicate");
        for id in ["missing", "other%20task#heading"] {
            let retry = request(&format!("link link://todo/{id}")).project_for_launcher().unwrap();
            assert_eq!(retry.rows.len(), 1);
            assert_eq!(retry.rows[0].action.action, "query:link ");
            assert!(matches!(&retry.rows[0].destination, Destination::Set(query) if query == "link "));
        }
        let epoch = Arc::new(AtomicU64::new(0));
        let guarded = request(query).with_membership(Some((epoch.clone(), 0))).project_for_launcher().unwrap();
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!guarded.rows[0].durable_current(|| true));
        std::fs::write(path, "[]").unwrap();
        assert!(!row.durable_current(|| true));
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn todo_links_bare_usage_respects_filters_and_only_sets_the_query() {
        use multi_launcher::commands::{QueryPolicy, parse_action};
        let action = todo::todo_links_usage_action();
        let catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        for query in ["todo links ", "kind:Todo ToDo links"] {
            assert!(bare_query(query));
            let rows = search_providers::search_routed(
                [&search_providers::TodoViewBare as &dyn multi_launcher::plugin::Plugin],
                query, None, None,
            );
            assert_eq!(rows, vec![("todo".to_owned(), action.clone())]);
            assert!(todo_view::current_provider(query, &action, None, None));
            let composed = catalog.compose(query, rows, false);
            assert_eq!(composed.len(), 1);
            assert_eq!(composed[0].action, action);
        }
        assert!(!todo_view::current_provider("todo links !kind:todo", &action, None, None));
        assert!(!todo_view::current_provider("todo links", &action, Some(&HashSet::new()), None));
        assert!(!todo_view::current_provider("todo links", &action, None,
            Some(&HashMap::from([("todo".into(), Vec::new())]))));
        assert!(!bare_query("todo links id:source"));
        assert!(!bare_query("todo links fuzzy"));
        let Ok(Command::Query(command)) = parse_action(&action) else { panic!("expected usage query"); };
        let outcome = multi_launcher::commands::handlers::handle_query(&command, ActivationSource::Enter);
        assert_eq!(outcome.query, QueryPolicy::Set("todo links ".into()));
        assert!(outcome.activate_first_result.is_none());
    }

    #[::core::prelude::v1::test]
    fn todo_links_selector_reserves_only_the_source_id_and_preserves_filters() {
        assert_eq!(selector(" ToDo links id:legacy  source   kind:Links !id:other "),
            Some(("legacy  source", "", "kind:Links !id:other")));
        assert_eq!(selector("todo links id:target"), Some(("target", "", "")));
        assert_eq!(selector("kind:Links  !id:other todo links id:legacy source  !kind:missing"),
            Some(("legacy source", "kind:Links  !id:other", "!kind:missing")));
        for rejected in ["todo links", "todo links fuzzy", "todo links id:", "todo links id:x --json",
            "todo edit id:x", "other todo links id:x"] {
            assert!(!is_query(rejected), "{rejected}");
        }
        assert!(!enabled(Some(&HashSet::new()), None));
        assert!(!enabled(None, Some(&HashMap::from([("todo".into(), Vec::new())]))));
    }

    #[::core::prelude::v1::test]
    fn todo_links_checked_snapshot_binds_exact_rows_and_rejects_stale_sources() {
        use multi_launcher::platform::app_data::AppDataRoot;
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(todo::TODO_FILE), r#"[
            {"id":"legacy source","text":"Source","done":false,"entity_refs":[
                {"kind":"note","id":"anchor","title":"Owned Anchor"},
                {"kind":"todo","id":"other task","title":"Owned target"},
                {"kind":"todo","id":"other task","title":"Owned target"},
                {"kind":"todo","id":"duplicate"},
                {"kind":"todo","id":"missing"},
                {"kind":"event","id":"ignored"}
            ]},
            {"id":"other task","text":"Target","done":false},
            {"id":"duplicate","text":"One","done":false},
            {"id":"duplicate","text":"Two","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let project = |query: &str| Request {
            owner: owner.clone(), snapshot: snapshot.clone(), query: query.into(), membership: None,
        }.project();
        let query = "todo links id:legacy source";
        let epoch = Arc::new(AtomicU64::new(0));
        let guarded = Request::pinned(query, owner.clone(), snapshot.clone())
            .with_membership(Some((epoch.clone(), 0))).project().unwrap();
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!guarded.radial_current());
        assert!(!guarded.radial_rows()[0].durable_current(|| true));
        assert!(owner.snapshot().actionable);
        let before = project(query).unwrap();
        assert!(before.rows.iter().all(|row| row.provider() == "todo"));
        let targets: Vec<_> = before.rows.iter().filter(|row|
            matches!(row.destination, Destination::Set(_))).collect();
        assert_eq!(targets.len(), 3);
        let target = targets.iter().copied().find(|row| row.action.action.contains("other%20task")).unwrap();
        assert!(matches!(&target.destination, Destination::Set(query) if query == "todo links id:other task"));
        assert_eq!(target.action.action, "link:open:link://todo/other%20task?text=Owned%20target");
        for id in ["duplicate", "missing"] {
            let query = format!("todo links id:{id}");
            assert!(targets.iter().any(|row| matches!(&row.destination, Destination::Set(target) if target == &query)));
        }
        assert!(project("todo links id:legacy source !kind:links").unwrap().rows.is_empty());
        assert!(project("!kind:links todo links id:legacy source").unwrap().rows.is_empty());
        assert_eq!(project("kind:links todo links id:legacy source !id:unrelated").unwrap().rows.len(), before.rows.len());
        let duplicate = project("todo links id:duplicate").unwrap();
        assert_eq!(duplicate.rows.len(), 3);
        assert!(duplicate.rows[0].action.label.contains("2 matches"));
        assert!(duplicate.rows.iter().all(|row| matches!(row.destination, Destination::Set(_))));
        assert_eq!(project("todo links id:missing").unwrap().rows[0].action.label,
            "No todo found for \"id:missing\"");
        assert_eq!(project("todo links id:other task").unwrap().rows[0].action.label,
            "No links for todo other task");
        let linked = Note {
            slug: "anchor".into(), title: "Anchor".into(), alias: Some("Cedar Alias".into()),
            path: dir.path().join("anchor.md"), content: "# Anchor".into(),
            tags: Vec::new(), links: Vec::new(), aliases: Vec::new(), entity_refs: Vec::new(),
        };
        let links = todo::todo_links_for_id("legacy source", &snapshot.entries, std::slice::from_ref(&linked));
        let note = links.iter().find(|row| row.action.starts_with("link:open:link://note/")).unwrap();
        assert_eq!(note.action, "link:open:link://note/anchor?text=Owned%20Anchor");
        assert!(note.label.contains("title=Cedar Alias"));
        assert!(matches!(destination(note, std::slice::from_ref(&linked)),
            Some(Destination::Note(current)) if current.as_ref() == &linked));
        assert!(destination(note, &[]).is_none());
        let mut results = LauncherSearchResults::default();
        let row = LauncherSearchResult { action: target.action.clone(), origin: LauncherResultOrigin::TodoLink(target.clone()),
            display_label: None, hide_description: false };
        results.replace(query.into(), vec![row.clone()], Default::default(), 2);
        let generation = results.generation;
        assert!(target.published(&results, generation, 0));
        results.actions[0].action.label.push('!');
        assert!(!target.published(&results, generation, 0));
        results.replace("todo links id:other task".into(), vec![row], Default::default(), 2);
        assert!(!target.published(&results, generation, 0));
        assert!(!target.published(&results, results.generation, 0));
        assert!(target.durable_current(|| true));
        let basis = owner.edit_basis(&snapshot, "other task").unwrap();
        owner.edit(&basis, &todo::CheckedTodoEdit { text: "Changed".into(), priority: 0, tags: String::new() }, || true).unwrap();
        assert!(!before.source.current());
        assert!(!target.durable_current(|| true));
        assert!(project(query).is_none());
        owner.shutdown();
    }
}
