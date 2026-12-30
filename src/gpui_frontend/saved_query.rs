//! A saved Execute First row authorizes one current Search publication.
//! The editor echo can suppress a duplicate refresh, never activate a result.
use super::*;

pub(super) fn outcome(command: &Command, source: ActivationSource) -> Option<CommandOutcome> {
    let Command::Query(command @ QueryCommand::ExecuteFirst { .. }) = command else {
        return None;
    };
    if !matches!(source, ActivationSource::Enter | ActivationSource::Click) {
        return None;
    }
    let mut outcome = handle_query(command, source);
    if outcome.activate_first_result.take() != Some(source) {
        return None;
    }
    let query = query_set_outcome_text(&outcome)?;
    (!query.trim().is_empty() && !query.contains('\0')).then_some(outcome)
}

pub(super) struct Echo {
    query: String,
    generation: u64,
}

impl Echo {
    pub(super) fn consume(slot: &mut Option<Self>, query: &str, generation: u64) -> bool {
        slot.take()
            .is_some_and(|echo| echo.generation == generation && echo.query == query)
    }

    pub(super) fn advance(slot: &mut Option<Self>, query: &str, previous: u64, generation: u64) {
        if let Some(echo) = slot.as_mut().filter(|echo| echo.query == query && echo.generation == previous) {
            echo.generation = generation;
        }
    }
}

struct Submission {
    query: String,
    generation: u64,
    epoch: u64,
    revision: u64,
}

pub(super) struct Pending {
    submission: Submission,
    source: ActivationSource,
    origin: LauncherResultActivationOrigin,
}

impl Pending {
    pub(super) fn generation(&self) -> u64 { self.submission.generation }

    pub(super) fn matches_request(&self, query: &str, provisional: u64) -> bool {
        self.submission.query == query && self.generation() == provisional.wrapping_add(1).max(1)
    }
}

impl Submission {
    fn first(
        &self,
        results: &LauncherSearchResults,
        terminal: bool,
        epoch: u64,
        revision: u64,
    ) -> Option<LauncherSearchResult> {
        if !terminal
            || self.epoch != epoch
            || self.revision != revision
            || results.selected.is_some()
        {
            return None;
        }
        results.resolve_result(self.generation, 0, &self.query)
    }
}

fn supported_first(
    query: &str,
    row: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
    calculator_current: bool,
) -> bool {
    // Some async providers publish provisional rows even on a successful
    // refresh. Only a direct, reproducible provider result can run here.
    use multi_launcher::commands::{
        BatchRenameCommand, JsonUtilityCommand, JsonUtilityIntent, SearchReplaceCommand,
        XmlToolkitCommand,
    };
    let LauncherResultOrigin::Provider(name) = &row.origin else {
        return false;
    };
    let action = &row.action;
    if name == "calculator" {
        // The worker's publication receipt proves the exact scalar. Never
        // evaluate an expression on the UI thread to revalidate it.
        if !calculator_current || !calculator_search::enabled(enabled, capabilities) {
            return false;
        }
        let (_, filters) = multi_launcher::common::query::split_action_filters(query);
        return calculator_search::classify(name, query, action).is_some()
            && multi_launcher::common::query::action_matches_filters(
                &multi_launcher::common::query::ActionFilterMetadata::from_action(action), &filters,
            );
    }
    if let Some(web) = search_providers::WebProvider::from_name(name) {
        return enabled.is_none_or(|plugins| plugins.contains(name))
            && external_launch::provider_association_by_name(name, action)
            .is_some_and(|(kind, _)| kind == external_launch::AssociationKind::Web(web))
            && web.is_current(query, action, enabled, capabilities);
    }
    if action.args.is_some() {
        return false;
    }
    let exact = |token: &str| query.trim().eq_ignore_ascii_case(token);
    match (name.as_str(), parse_action(action)) {
        ("hash_generator", Ok(Command::HashGenerator(HashGeneratorCommand::Open))) => {
            exact("hash")
                && multi_launcher::plugin::search_filtered_plugins(
                    [
                        &multi_launcher::plugins::hash_generator::HashGeneratorPlugin
                            as &dyn multi_launcher::plugin::Plugin,
                    ],
                    query,
                    enabled,
                    capabilities,
                )
                .first()
                    == Some(action)
        }
        ("activity", Ok(Command::Dialog(DialogCommand::Activity))) => {
            exact("activity") && activity::provider_is_current(query, action, enabled, capabilities)
        }
        ("regex_tester", Ok(Command::Dialog(DialogCommand::RegexTester))) => {
            exact("regex")
                && regex_tester::provider_is_current(query, action, enabled, capabilities)
        }
        ("xml_toolkit", Ok(Command::XmlToolkit(XmlToolkitCommand::Open))) => {
            exact("xml") && xml_utility::provider_is_current(query, action, enabled, capabilities)
        }
        (
            "json_utility",
            Ok(Command::JsonUtility(JsonUtilityCommand::Open {
                intent: JsonUtilityIntent::General,
            })),
        ) => {
            exact("json") && json_utility::provider_is_current(query, action, enabled, capabilities)
        }
        ("convert_panel", Ok(Command::Dialog(DialogCommand::Convert))) => {
            (exact("conv") || exact("convert"))
                && convert_panel::current_row(query, action, enabled, capabilities)
        }
        ("markdown_studio", Ok(Command::Dialog(DialogCommand::MarkdownStudio))) => {
            exact("markdown studio")
                && markdown_studio::provider_is_current(query, action, enabled, capabilities)
        }
        ("diagram_studio", Ok(Command::Dialog(DialogCommand::DiagramStudio))) => {
            let plugin = multi_launcher::plugins::diagram_studio::DiagramStudioPlugin;
            exact("diagram studio")
                && search_providers::search_routed(
                    [&plugin as &dyn multi_launcher::plugin::Plugin],
                    query,
                    enabled,
                    capabilities,
                )
                .first()
                .is_some_and(|(provider, current)| provider == name && current == action)
        }
        ("batch_rename", Ok(Command::BatchRename(BatchRenameCommand::Open))) => {
            exact("rename")
                && batch_rename::provider_is_current(query, action, enabled, capabilities)
        }
        ("search_replace", Ok(Command::SearchReplace(SearchReplaceCommand::Open))) => {
            exact("replace")
                && search_replace::provider_is_current(query, action, enabled, capabilities)
        }
        #[cfg(windows)]
        ("file_operations", Ok(Command::Dialog(DialogCommand::FileOperationsCenter))) => {
            (exact("fileops") || exact("file operations") || exact("file operations center"))
                && file_operations_center::provider_is_current(query, action, enabled, capabilities)
        }
        _ => false,
    }
}

impl RootWindow {
    fn saved_query_host_current(&self, revision: u64, window: &mut Window, cx: &mut App) -> bool {
        #[cfg(windows)]
        if self.root_visibility.has_current_visibility_request()
            || self.gesture_query_execute.is_some()
            || !self
                .native_window
                .is_some_and(|native| root_owns_keyboard(native))
        {
            return false;
        }
        self.root_window == Some(window.window_handle())
            && json_utility::native_host_current(
                &self.root_visibility,
                revision,
                self.native_window,
                false,
            )
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !self.query.read(cx).has_active_composition()
            && !self.restart_admission.is_fenced()
            && !self.plugin_membership_uncertain
            && self.plugin_membership_pending.is_none()
            && !self
                .invocation
                .turn()
                .is_some_and(|turn| !turn.current() || turn.pending() || turn.help_pending())
    }

    pub(super) fn submit_saved_query(
        &mut self,
        outcome: CommandOutcome,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if !ordinary_result_activation_is_supported(origin, source)
            || self.saved_query_echo.is_some()
            || !self.saved_query_host_current(revision, window, cx)
        {
            return;
        }
        let Some(query) = query_set_outcome_text(&outcome).map(str::to_owned) else {
            return;
        };
        let mut submission = Submission {
            query,
            generation: self.launcher_results.generation.wrapping_add(1).max(1),
            epoch: self.search_command_epoch,
            revision,
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        if let Err(error) = self.apply_query_set_outcome(outcome, permit, window, cx) {
            self.launcher_search_error = Some(error);
            cx.notify();
            return;
        }
        let actual = self.query.read(cx).value().to_string();
        self.calendar_results.retire();
        let terminal = self.apply_launcher_query_change(actual.clone(), cx);
        self.saved_query_echo = Some(Echo {
            query: actual.clone(),
            generation: self.launcher_results.generation,
        });
        if actual != submission.query
            || !self.search_input_is_live(window, cx)
            || !self.saved_query_host_current(revision, window, cx)
        {
            return;
        }
        if !terminal && self.calculator_search.owns_request(&actual, self.launcher_results.generation) {
            submission.generation = self.launcher_results.generation.wrapping_add(1).max(1);
            self.calculator_search.defer_saved_query(Pending { submission, source, origin });
            return;
        }
        let Some(first) = submission.first(
            &self.launcher_results,
            terminal,
            self.search_command_epoch,
            self.root_visibility
                .request_revision
                .load(Ordering::Acquire),
        ) else {
            return;
        };
        if !supported_first(
            &actual,
            &first,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
            false,
        ) {
            self.launcher_search_error =
                Some("This first result needs manual selection in Search.".into());
            cx.notify();
            return;
        }
        self.activate_launcher_result(submission.generation, 0, source, origin, window, cx);
    }

    pub(super) fn deliver_saved_query_calculator(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.calculator_search.take_saved_query(generation) else { return; };
        let submission = &pending.submission;
        if self.query.read(cx).value().as_str() != submission.query
            || !self.search_input_is_live(window, cx)
            || !self.saved_query_host_current(submission.revision, window, cx)
            || !ordinary_result_activation_is_supported(pending.origin, pending.source)
        {
            return;
        }
        let Some(first) = submission.first(
            &self.launcher_results, true, self.search_command_epoch,
            self.root_visibility.request_revision.load(Ordering::Acquire),
        ) else { return; };
        let calculator_current = self.calculator_search.scalar_current(
            generation, &submission.query, &first.action,
            self.search_catalog.calculator_settings.as_ref(),
        );
        if !matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "calculator")
            || !supported_first(&submission.query, &first, self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(), calculator_current)
        {
            self.launcher_search_error = Some("This first result needs manual selection in Search.".into());
            cx.notify();
            return;
        }
        self.activate_launcher_result(generation, 0, pending.source, pending.origin, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supported_first(
        query: &str,
        row: &LauncherSearchResult,
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        super::supported_first(query, row, enabled, capabilities, false)
    }

    fn wrapper(target: &str) -> Action {
        Action {
            label: "Saved first".into(),
            desc: String::new(),
            action: format!("queryexec:{target}"),
            args: Some(r#"{"query":"ignored"}"#.into()),
        }
    }

    fn hash_row() -> LauncherSearchResult {
        use multi_launcher::plugin::Plugin;
        LauncherSearchResult {
            action: multi_launcher::plugins::hash_generator::HashGeneratorPlugin
                .search("hash")
                .remove(0),
            origin: LauncherResultOrigin::Provider("hash_generator".into()),
            display_label: None,
            hide_description: false,
        }
    }

    #[::core::prelude::v1::test]
    fn saved_query_preserves_literal_suffix_and_only_admits_ordinary_activation() {
        use LauncherResultActivationOrigin::*;
        let action = wrapper("  東 hash  ");
        let command = parse_action(&action).unwrap();
        for (origin, source) in [
            (DeferredSearchEnter, ActivationSource::Enter),
            (ResultWidget, ActivationSource::Enter),
            (ResultWidget, ActivationSource::Click),
        ] {
            assert!(ordinary_result_activation_is_supported(origin, source));
            let set = outcome(&command, source).unwrap();
            assert_eq!(query_set_outcome_text(&set), Some("  東 hash  "));
            assert_eq!(set.history, HistoryPolicy::Skip);
            assert!(parse_installed_search_invocation(action.clone(), source).is_err());
        }
        for other in [
            ActivationSource::Gesture,
            ActivationSource::Dashboard,
            ActivationSource::Macro,
        ] {
            assert!(outcome(&command, other).is_none());
        }
        assert!(!ordinary_result_activation_is_supported(DeferredGesture, ActivationSource::Enter));
        assert!(!ordinary_result_activation_is_supported(
            DashboardQuickTool,
            ActivationSource::Click
        ));
        assert!(!ordinary_result_activation_is_supported(
            DeferredSearchEnter,
            ActivationSource::Click
        ));
        let admitted = supported_saved_search_actions(
            vec![
                action.clone(),
                wrapper(""),
                wrapper("  "),
                wrapper("hash\nother"),
                wrapper("hash\r"),
                wrapper("ha\0sh"),
            ],
            &[],
        );
        assert_eq!(admitted, vec![action]);
    }

    #[::core::prelude::v1::test]
    fn saved_query_first_requires_an_exact_fresh_terminal_publication() {
        let mut results = LauncherSearchResults::default();
        let publish = |results: &mut LauncherSearchResults| {
            results.replace(
                "hash".into(),
                vec![hash_row()],
                ResolvedQueryResultsLayout::default(),
                1,
            )
        };
        publish(&mut results);
        let submission = Submission {
            query: "hash".into(),
            generation: results.generation,
            epoch: 7,
            revision: 8,
        };
        assert_eq!(submission.first(&results, true, 7, 8), Some(hash_row()));
        assert!(submission.first(&results, false, 7, 8).is_none());
        assert!(submission.first(&results, true, 6, 8).is_none());
        assert!(submission.first(&results, true, 7, 9).is_none());
        results.selected = Some(0);
        assert!(submission.first(&results, true, 7, 8).is_none());
        publish(&mut results);
        assert!(submission.first(&results, true, 7, 8).is_none());
    }

    #[::core::prelude::v1::test]
    fn saved_query_never_skips_a_nested_or_unsupported_first_row() {
        let mut results = LauncherSearchResults::default();
        let nested = LauncherSearchResult {
            origin: LauncherResultOrigin::Saved,
            action: wrapper("hash"),
            ..hash_row()
        };
        results.replace(
            "hash".into(),
            vec![nested.clone(), hash_row()],
            ResolvedQueryResultsLayout::default(),
            1,
        );
        let submission = Submission {
            query: "hash".into(),
            generation: results.generation,
            epoch: 1,
            revision: 2,
        };
        let first = submission.first(&results, true, 1, 2).unwrap();
        assert_eq!(first, nested);
        assert!(!supported_first("hash", &first, None, None));
        let mut row = hash_row();
        assert!(supported_first("hash", &row, None, None));
        assert!(!supported_first("hash", &row, Some(&HashSet::new()), None));
        assert!(!supported_first(
            "hash",
            &row,
            None,
            Some(&HashMap::from([("hash_generator".into(), vec![])]))
        ));
        assert!(!supported_first("other", &row, None, None));
        row.action.args = Some("stale".into());
        assert!(!supported_first("hash", &row, None, None));
    }

    #[::core::prelude::v1::test]
    fn saved_query_openers_require_exact_enabled_provider_rows() {
        use multi_launcher::{plugin::Plugin, plugins};
        let cases: &[(&str, &dyn Plugin)] = &[
            ("hash", &plugins::hash_generator::HashGeneratorPlugin),
            ("activity", &plugins::activity::ActivityPlugin),
            ("regex", &plugins::regex_tester::RegexTesterPlugin),
            ("xml", &plugins::xml_toolkit::XmlToolkitPlugin),
            ("json", &plugins::json_utility::JsonUtilityPlugin),
            ("conv", &plugins::convert_panel::ConvertPanelPlugin),
            ("convert", &plugins::convert_panel::ConvertPanelPlugin),
            (
                "markdown studio",
                &plugins::markdown_studio::MarkdownStudioPlugin,
            ),
            (
                "diagram studio",
                &plugins::diagram_studio::DiagramStudioPlugin,
            ),
            ("rename", &plugins::batch_rename::BatchRenamePlugin),
            ("replace", &plugins::search_replace::SearchReplacePlugin),
            #[cfg(windows)]
            ("fileops", &plugins::file_operations::FileOperationsPlugin),
            #[cfg(windows)]
            (
                "file operations",
                &plugins::file_operations::FileOperationsPlugin,
            ),
            #[cfg(windows)]
            (
                "file operations center",
                &plugins::file_operations::FileOperationsPlugin,
            ),
        ];
        for &(query, plugin) in cases {
            let name = plugin.name().to_owned();
            let mut row = LauncherSearchResult {
                action: plugin.search(query).remove(0),
                origin: LauncherResultOrigin::Provider(name.clone()),
                display_label: None,
                hide_description: false,
            };
            let enabled = HashSet::from([name.clone()]);
            assert!(
                supported_first(query, &row, Some(&enabled), None),
                "{query}"
            );
            assert!(
                !supported_first(query, &row, Some(&HashSet::new()), None),
                "{query}"
            );
            assert!(
                !supported_first(query, &row, None, Some(&HashMap::from([(name, vec![])]))),
                "{query}"
            );
            assert!(!supported_first(
                &format!("{query} other"),
                &row,
                None,
                None
            ));
            let mut forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            assert!(!supported_first(query, &forged, None, None));
            let mut payload = row.clone();
            payload.action.args = Some("unexpected".into());
            assert!(!supported_first(query, &payload, None, None));
            let mut nested = row.clone();
            nested.action.action = "queryexec:hash".into();
            assert!(!supported_first(query, &nested, None, None));
            row.action.label.push('!');
            assert!(!supported_first(query, &row, None, None));
        }
        for query in ["json format", "json minify"] {
            let action = plugins::json_utility::JsonUtilityPlugin
                .search(query)
                .remove(0);
            let row = LauncherSearchResult {
                action,
                origin: LauncherResultOrigin::Provider("json_utility".into()),
                ..hash_row()
            };
            assert!(!supported_first(query, &row, None, None));
            assert!(!supported_first("json", &row, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn saved_query_requires_manual_activation_for_generated_passwords() {
        let row = LauncherSearchResult {
            action: multi_launcher::plugins::random::password_copy_action(20).unwrap(),
            origin: LauncherResultOrigin::Provider("random".into()),
            ..hash_row()
        };
        for query in ["rand pw 20", "random password 20"] {
            assert!(!supported_first(query, &row, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn saved_query_scalar_requires_worker_receipt_membership_and_filters() {
        use multi_launcher::plugins_builtin::CalculatorPlugin;
        let query = "= 2+2";
        let (plain, _) = CalculatorPlugin::default().project_scalar(query).unwrap();
        let mut row = LauncherSearchResult {
            action: plain,
            origin: LauncherResultOrigin::Provider("calculator".into()),
            display_label: None,
            hide_description: false,
        };
        let enabled = HashSet::from(["calculator".to_owned()]);
        let disabled = HashMap::from([("calculator".to_owned(), Vec::new())]);
        assert!(super::supported_first(query, &row, Some(&enabled), None, true));
        assert!(!super::supported_first(query, &row, Some(&HashSet::new()), None, true));
        assert!(!super::supported_first(query, &row, None, Some(&disabled), true));
        assert!(!super::supported_first("= 3+1", &row, None, None, true));
        assert!(!super::supported_first(query, &row, None, None, false));
        let mut forged = row.clone();
        forged.action.action = "calc:5".into();
        forged.action.label = "2+2 = 5".into();
        assert!(!super::supported_first(query, &forged, None, None, false));
        forged = row.clone();
        forged.origin = LauncherResultOrigin::Saved;
        assert!(!super::supported_first(query, &forged, None, None, true));
        row.action.args = Some("2+2".into());
        assert!(super::supported_first(query, &row, None, None, true));
        assert!(!super::supported_first(query, &row, None, None, false));
        assert!(!super::supported_first("!id:calc:4 = 2+2", &row, None, None, true));
        assert!(!super::supported_first("= history", &row, None, None, true));
    }

    #[::core::prelude::v1::test]
    fn saved_query_web_requires_exact_current_provider_result() {
        for query in ["g cats", "red cats", "rs cats", "osrs cats", "weather Paris", "wiki cats", "yt cats"] {
            let providers = search_providers::search_routed(
                [
                    search_providers::WebProvider::Google.plugin(),
                    search_providers::WebProvider::Reddit.plugin(),
                    search_providers::WebProvider::Runescape.plugin(),
                    search_providers::WebProvider::Weather.plugin(),
                    search_providers::WebProvider::Wikipedia.plugin(),
                    search_providers::WebProvider::Youtube.plugin(),
                ],
                query, None, None,
            );
            assert_eq!(providers.len(), 1, "{query}");
            let (name, action) = providers.into_iter().next().unwrap();
            let row = LauncherSearchResult {
                action, origin: LauncherResultOrigin::Provider(name.clone()),
                display_label: None, hide_description: false,
            };
            let enabled = HashSet::from([name.clone()]);
            let disabled = HashMap::from([(name, Vec::new())]);
            assert!(super::supported_first(query, &row, Some(&enabled), None, false), "{query}");
            assert!(!super::supported_first(query, &row, None, Some(&disabled), false), "{query}");
            assert!(!super::supported_first(query, &row, Some(&HashSet::new()), None, false), "{query}");
            assert!(!super::supported_first("other", &row, None, None, false));
            let mut forged = row.clone();
            forged.action.label.push('!');
            assert!(!super::supported_first(query, &forged, None, None, false));
            forged = row.clone();
            forged.action.action = "https://example.com/".into();
            assert!(!super::supported_first(query, &forged, None, None, false));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            assert!(!super::supported_first(query, &forged, None, None, false));
        }
    }

    #[::core::prelude::v1::test]
    fn saved_query_echo_is_consumed_once_and_never_survives_an_edit() {
        let echo = || {
            Some(Echo {
                query: "hash".into(),
                generation: 4,
            })
        };
        let mut slot = echo();
        assert!(Echo::consume(&mut slot, "hash", 4));
        assert!(!Echo::consume(&mut slot, "hash", 4));
        assert!(!Echo::consume(&mut echo(), "hash", 5));
        let mut slot = echo();
        assert!(!Echo::consume(&mut slot, "edited", 4));
        assert!(!Echo::consume(&mut slot, "hash", 4));
    }

    #[::core::prelude::v1::test]
    fn calculator_handoff_is_one_shot_and_echo_advances_only_its_own_publication() {
        let mut owner = calculator_search::SearchOwner::default();
        owner.defer_saved_query(Pending {
            submission: Submission { query: "= 2+2".into(), generation: 10, epoch: 3, revision: 4 },
            source: ActivationSource::Enter,
            origin: LauncherResultActivationOrigin::DeferredSearchEnter,
        });
        assert!(owner.take_saved_query(9).is_none());
        let pending = owner.take_saved_query(10).unwrap();
        assert!(pending.matches_request("= 2+2", 9));
        assert!(!pending.matches_request("= 3+1", 9));
        assert!(!pending.matches_request("= 2+2", 8));
        assert!(owner.take_saved_query(10).is_none());

        let mut echo = Some(Echo { query: "= 2+2".into(), generation: 9 });
        Echo::advance(&mut echo, "= 3+1", 9, 10);
        Echo::advance(&mut echo, "= 2+2", 8, 10);
        assert!(!Echo::consume(&mut echo, "= 2+2", 10));
        let mut echo = Some(Echo { query: "= 2+2".into(), generation: 9 });
        Echo::advance(&mut echo, "= 2+2", 9, 10);
        assert!(Echo::consume(&mut echo, "= 2+2", 10));
        assert!(!Echo::consume(&mut echo, "= 2+2", 10));
    }
}
