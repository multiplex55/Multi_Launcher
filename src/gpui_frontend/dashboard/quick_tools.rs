//! Auto-submit is one Dashboard action, including the first Search publication.
//! No provider callback or later editor event holds activation authority.
use super::*;
use multi_launcher::commands::CalculatorCommand;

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
    fn consume(slot: &mut Option<Self>, query: &str, generation: u64) -> bool {
        slot.take().is_some_and(|echo| echo.generation == generation && echo.query == query)
    }

    fn adopt_calculator_publication(&mut self, query: &str, provisional: u64, terminal: u64) {
        if calculator_publication_matches(query, provisional, &self.query, self.generation, terminal) {
            self.generation = terminal;
        }
    }
}

struct Submission {
    query: String,
    generation: u64,
    dashboard_epoch: u64,
    command_epoch: u64,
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

fn calculator_publication_matches(query: &str, provisional: u64, expected_query: &str,
    expected_provisional: u64, terminal: u64) -> bool {
    query == expected_query && provisional == expected_provisional
        && terminal == provisional.wrapping_add(1).max(1)
}

enum FirstResult {
    Utility(InstalledSearchInvocation),
    SearchRow,
}

// Only routes with an existing checked activation owner are eligible. The owner
// revalidates its source when the published row is dispatched.
fn supported_search_row(row: &LauncherSearchResult) -> bool {
    match &row.origin {
        LauncherResultOrigin::Saved => {
            #[cfg(windows)]
            if row.saved_shortcut().is_some() { return true; }
            row.saved_external().is_some() || row.saved_url().is_some()
                || row.saved_document().is_some() || saved_folder::candidate(&row.action).is_some()
        }
        LauncherResultOrigin::Indexed { .. } | LauncherResultOrigin::Note { .. }
        | LauncherResultOrigin::TodoEdit(_) => true,
        LauncherResultOrigin::Provider(name) if name == "folders" || name == "bookmarks" => {
            external_launch::provider_association(&row.origin, &row.action).is_some()
        }
        LauncherResultOrigin::Provider(name) if name == "calculator" => matches!(parse_action(&row.action),
            Ok(Command::Calculator(CalculatorCommand::CopyResult { .. } | CalculatorCommand::CopyHistory { .. }))),
        _ => false,
    }
}

impl Submission {
    fn new(query: String, previous: u64, dashboard_epoch: u64, command_epoch: u64) -> Self {
        Self {
            query,
            generation: previous.wrapping_add(1).max(1),
            // apply_launcher_query_change invalidates the former Dashboard body once.
            dashboard_epoch: dashboard_epoch.wrapping_add(1),
            command_epoch,
        }
    }

    fn accept_calculator_publication(&mut self, published: &mut bool, query: &str, provisional: u64, terminal: u64) -> bool {
        if *published || !calculator_publication_matches(query, provisional, &self.query, self.generation, terminal) {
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
        if !terminal || omni_search::is_omni_query(&self.query) {
            return Err("Auto submit is unavailable for this search. Choose a result when ready.");
        }
        if results.generation != self.generation || results.query != self.query
            || results.selected.is_some()
        {
            return Ok(None);
        }
        let Some(row) = results.actions.first() else { return Ok(None); };
        if supported_search_row(row) {
            return Ok(Some(FirstResult::SearchRow));
        }
        if matches!(row.origin, LauncherResultOrigin::Saved | LauncherResultOrigin::CachedCommand
            | LauncherResultOrigin::Provider(_))
            && let Ok(installed) = parse_installed_search_invocation(
                row.action.clone(), ActivationSource::Dashboard,
            )
            && matches!(installed.route, InstalledSearchRoute::HashOpen | InstalledSearchRoute::Help
                | InstalledSearchRoute::QuerySet(_))
        {
            return Ok(Some(FirstResult::Utility(installed)));
        }
        Err("The first result doesn't support auto submit. Choose a result in Search.")
    }
}

impl RootWindow {
    fn quick_tool_row_current(&self, row: &LauncherSearchResult, query: &str) -> bool {
        match &row.origin {
            LauncherResultOrigin::Saved => self.search_catalog.saved_actions().contains(&row.action)
                && (saved_folder::candidate(&row.action).is_none()
                    || self.search_catalog.verified_folders.contains(&row.action)),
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
                self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains(name))
                    && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), name)
                    && (calculator_search::classify(name, query, &row.action).is_some()
                        || self.calculator_search.history_result(self.launcher_results.generation, query, &row.action).is_some())
            }
            LauncherResultOrigin::Note { .. } | LauncherResultOrigin::TodoEdit(_) => true,
            _ => false,
        }
    }

    pub(in crate::gpui_frontend) fn consume_quick_tool_search_echo(&mut self, query: &str) -> bool {
        SearchEcho::consume(
            &mut self.dashboard_ui.quick_tool_echo, query, self.launcher_results.generation,
        )
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_calculator_quick_tool(&mut self) {
        self.dashboard_ui.pending_quick_tool_calculator = None;
    }

    pub(in crate::gpui_frontend) fn quick_tool_calculator_publication(&mut self, query: &str,
        provisional: u64, accepted: bool) {
        let terminal = self.launcher_results.generation;
        if accepted && terminal == provisional.wrapping_add(1).max(1) {
            if let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
                echo.adopt_calculator_publication(query, provisional, terminal);
            }
        }
        let Some(request) = self.dashboard_ui.pending_quick_tool_calculator.as_mut() else { return; };
        if request.submission.generation != provisional || request.submission.query != query { return; }
        if !accepted || !request.submission.accept_calculator_publication(&mut request.published, query, provisional, terminal) {
            self.retire_dashboard_calculator_quick_tool();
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
            || !Arc::ptr_eq(&self.dashboard_source, &request.source)
            || !self.dashboard_source.claim(|snapshot| std::ptr::eq(snapshot, request.painted.as_ref())
                && matching_tool(snapshot, request.painted.generation, &request.slot, request.index, request.occurrence, &request.action))
            || self.search_catalog.calculator_settings != request.settings
            || self.enabled_plugins != request.enabled || self.enabled_capabilities != request.capabilities
            || self.search_catalog.canonical_revision != request.canonical_revision
            || self.search_catalog.index_generation != request.index_generation
            || !self.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
        { return; }
        let actual = request.submission.query.clone();
        self.dispatch_quick_tool_first(request.submission, &actual, true, window, cx);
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
        let Some(outcome) = execute_outcome(action) else {
            self.launcher_search_error = Some("Auto submit needs a single-line query.".into());
            cx.notify();
            return;
        };
        let Some(query) = query_set_outcome_text(&outcome).map(str::to_owned) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let submission = Submission::new(
            query, self.launcher_results.generation, epoch, self.claim_search_command_epoch(),
        );
        if let Err(error) = self.apply_query_set_outcome(outcome, permit, window, cx) {
            self.launcher_search_error = Some(error);
            cx.notify();
            return;
        }
        let actual = self.query.read(cx).value().to_string();
        self.calendar_results.retire();
        let terminal = self.apply_launcher_query_change(actual.clone(), cx);
        self.dashboard_ui.quick_tool_echo = Some(SearchEcho {
            query: actual.clone(), generation: self.launcher_results.generation,
        });
        if actual != submission.query
            || !self.launcher_result_activation_is_live(LauncherResultActivationOrigin::DashboardQuickTool, window, cx)
            || !self.quick_tool_host_current(native, revision, window, cx)
            || !self.dashboard_source.claim(still_painted)
        {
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
        self.dispatch_quick_tool_first(submission, &actual, terminal, window, cx);
    }

    fn dispatch_quick_tool_first(&mut self, submission: Submission, actual: &str, terminal: bool, window: &mut Window, cx: &mut Context<Self>) {
        match submission.first(&self.launcher_results, terminal, self.dashboard_epoch, self.search_command_epoch) {
            Ok(None) => return,
            Err(error) => self.launcher_search_error = Some(error.into()),
            Ok(Some(FirstResult::SearchRow)) => {
                let Some(row) = self.launcher_results.resolve_result(
                    self.launcher_results.generation, 0, &actual,
                ) else { return; };
                if !self.quick_tool_row_current(&row, &actual) { return; }
                self.activate_launcher_result(
                    self.launcher_results.generation, 0, ActivationSource::Dashboard,
                    LauncherResultActivationOrigin::DashboardQuickTool, window, cx,
                );
            }
            Ok(Some(FirstResult::Utility(installed))) => {
                let Some(permit) = self.restart_admission.admit() else { return; };
                let replaces_query = matches!(installed.route, InstalledSearchRoute::QuerySet(_));
                if let Err(error) = self.dispatch_search_utility(installed, permit, window, cx) {
                    self.launcher_search_error = Some(error);
                }
                if replaces_query && let Some(echo) = self.dashboard_ui.quick_tool_echo.as_mut() {
                    // Both queued Changes read the final value. Let the second one publish it.
                    echo.query = self.query.read(cx).value().to_string();
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(command: &str) -> Action {
        Action { label: command.into(), desc: String::new(), action: command.into(), args: None }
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
            let Some(FirstResult::Utility(installed)) = submission.first(&results, true, 8, 9).unwrap() else {
                panic!("expected a utility route");
            };
            assert_eq!(installed.invocation.source, ActivationSource::Dashboard);
            assert_eq!(installed.invocation.original_action, first);
            if let InstalledSearchRoute::QuerySet(outcome) = installed.route {
                assert_eq!(query_set_outcome_text(&outcome), Some("  exact  "));
            }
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
        assert!(!supported_search_row(&folder));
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
        for first in ["queryexec:hash", "launcher:toggle", "settings:open", "legacy:unknown"] {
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
        results.replace(query.into(), vec![unsupported, calculation], Default::default(), 10);
        assert!(submission.accept_calculator_publication(&mut published, query, provisional, results.generation));
        assert!(submission.first(&results, true, 8, 9).is_err());
    }

    #[::core::prelude::v1::test]
    fn delayed_calculator_retargets_only_the_original_programmatic_echo() {
        let mut echo = SearchEcho { query: "= 2+2".into(), generation: 9 };
        echo.adopt_calculator_publication("= other", 9, 10);
        echo.adopt_calculator_publication("= 2+2", 8, 9);
        assert_eq!(echo.generation, 9);
        echo.adopt_calculator_publication("= 2+2", 9, 10);
        let mut slot = Some(echo);
        assert!(SearchEcho::consume(&mut slot, "= 2+2", 10));
        assert!(!SearchEcho::consume(&mut slot, "= 2+2", 10));
    }
}
