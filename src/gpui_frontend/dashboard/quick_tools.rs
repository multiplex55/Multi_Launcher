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
    fn consume(slot: &mut Option<Self>, query: &str, generation: u64) -> bool {
        slot.take().is_some_and(|echo| echo.generation == generation && echo.query == query)
    }
}

struct Submission {
    query: String,
    generation: u64,
    dashboard_epoch: u64,
    command_epoch: u64,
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
            LauncherResultOrigin::Note { .. } | LauncherResultOrigin::TodoEdit(_) => true,
            _ => false,
        }
    }

    pub(in crate::gpui_frontend) fn consume_quick_tool_search_echo(&mut self, query: &str) -> bool {
        SearchEcho::consume(
            &mut self.dashboard_ui.quick_tool_echo, query, self.launcher_results.generation,
        )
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
}
