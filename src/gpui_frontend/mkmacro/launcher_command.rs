//! A saved MkMacro asks the retained Search editor to publish one exact query.
//! The worker owns cancellation. Only the root may claim and present a result.
use super::*;
use multi_launcher::mkmacro::{
    LauncherCommandKind, LauncherCommandResponse as Response, PendingLauncherCommand, RuntimeState,
};

pub(super) struct SearchEcho {
    query: String,
    generation: u64,
}

impl SearchEcho {
    fn consume(slot: &mut Option<Self>, query: &str, generation: u64) -> bool {
        slot.take().is_some_and(|echo| echo.generation == generation && echo.query == query)
    }
}

fn supported_query(query: &str) -> bool {
    // Validate the interpolated value, including text supplied by variables.
    // These providers publish provisional rows or replace them asynchronously.
    !query.trim().is_empty() && !query.contains(['\r', '\n', '\0'])
        && !super::named::is_named_query(query)
        && !calculator_search::eligible_query(query)
        && !tempfile_search::supported_query(query)
        && !window_search::query_is_windows(query)
        && !file_search::typed_query(query)
        && !missing_search::query_is_missing(query)
        && !omni_search::is_omni_query(query)
}

enum Disposition {
    Empty,
    Activate(InstalledSearchInvocation),
    Select(usize),
}

fn disposition(
    results: &LauncherSearchResults,
    query: &str,
    generation: u64,
    terminal: bool,
) -> Result<Disposition, String> {
    if !terminal || results.generation != generation || results.query != query || results.selected.is_some() {
        return Err("Launcher results changed or are still loading.".into());
    }
    match results.actions.as_slice() {
        [] => Ok(Disposition::Empty),
        [row] => {
            if matches!(row.origin, LauncherResultOrigin::Saved | LauncherResultOrigin::CachedCommand
                | LauncherResultOrigin::Provider(_))
                && let Ok(installed) = parse_installed_search_invocation(row.action.clone(), ActivationSource::Macro)
                && matches!(installed.route, InstalledSearchRoute::HashOpen
                    | InstalledSearchRoute::Help | InstalledSearchRoute::QuerySet(_))
            {
                return Ok(Disposition::Activate(installed));
            }
            Err("This launcher action is unavailable for macro playback.".into())
        }
        rows => Ok(Disposition::Select(rows.len())),
    }
}

impl RootWindow {
    fn mkmacro_command_source(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(u64, NativeWindow, ForegroundIdentity, u64)> {
        let root = self.native_window?;
        let revision = self.root_visibility.current_visible_revision(root)?;
        let foreground = current_foreground_identity()?;
        let run = self.mkmacro_playback.active_id()?;
        let mount = self.mkmacro_playback.launcher_mount.as_ref()?;
        let manager = self.mkmacro.as_ref()?.read(cx);
        let native = manager.native?;
        let host_current = if manager.popout {
            self.mkmacro_popup.as_ref().is_some_and(|popup| {
                popup.window == manager.host && popup.native == Some(native)
            })
        } else {
            manager.host == window.window_handle() && native == root
        };
        if !mount.is_current() || !manager.mount.matches(mount)
            || !host_current || !manager.mounted(manager.host.window_id(), manager.popout)
            || manager.busy() || manager.close_prompt || manager.authoring_confirmation.is_some()
            || manager.folder_operation.is_some() || manager.has_recording_review()
            || !native_window_is_valid(native) || !native_window_is_valid(root)
            || (foreground != root.identity && foreground != native.identity)
            || self.mkmacro_playback.active_state() != Some(RuntimeState::Running)
            || self.root_window != Some(window.window_handle())
            || checked_native_window(window) != Ok(Some(root))
            || self.root_visibility.has_current_visibility_request()
            || self.restart_admission.is_fenced() || self.dashboard_body_owned(cx)
            || self.plugin_membership_pending.is_some() || window.has_active_prompt()
            || !self.gesture_query_destination_available(window, cx)
        {
            return None;
        }
        Some((run, root, foreground, revision))
    }

    pub(in crate::gpui_frontend) fn consume_mkmacro_search_echo(&mut self, query: &str) -> bool {
        SearchEcho::consume(&mut self.mkmacro_playback.launcher_search_echo, query, self.launcher_results.generation)
    }

    pub(in crate::gpui_frontend) fn begin_mkmacro_search(
        &mut self,
        mut pending: PendingLauncherCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = self.execute_mkmacro_search(&mut pending, window, cx)
            .unwrap_or_else(Response::Failed);
        pending.respond(response);
    }

    fn execute_mkmacro_search(
        &mut self,
        pending: &mut PendingLauncherCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Response, String> {
        let query = match &pending.request.kind {
            LauncherCommandKind::Query(query) if supported_query(query) => query.clone(),
            _ => return Err("Launcher Command requires a supported single-line query with immediate results.".into()),
        };
        let source = self.mkmacro_command_source(window, cx)
            .ok_or("Keep the launcher visible and the macro editor or launcher active.")?;
        let (_, root, foreground, revision) = source;
        let changed = "The macro or launcher changed before command delivery.";
        let turn = self.invocation.turn()
            .filter(|turn| turn.current() && !turn.pending() && !turn.help_pending()).ok_or(changed)?;
        if self.mkmacro_playback.launcher_search_echo.is_some() || self.gesture_query_execute.is_some() {
            return Err("Another launcher query is active.".into());
        }
        let generation = self.launcher_results.generation.wrapping_add(1).max(1);
        let epoch = self.search_command_epoch;
        let permit = self.restart_admission.admit().ok_or(changed)?;

        // Claim before *any* editor, history or provider mutation. Nothing in
        // this transaction yields the root until the response is settled.
        if !pending.claim_effect() { return Err(changed.into()); }
        self.set_launcher_query_and_local_focus(query.clone(), false, window, cx);
        let actual = self.query.read(cx).value().to_string();
        self.calendar_results.retire();
        let terminal = self.apply_launcher_query_change(actual.clone(), cx);
        // replace_all preserves Undo and queues Change even for identical text.
        // Consume only the publication we just performed, never a newer edit.
        self.mkmacro_playback.launcher_search_echo = Some(SearchEcho {
            query: actual.clone(), generation: self.launcher_results.generation,
        });
        if actual != query || self.mkmacro_command_source(window, cx) != Some(source)
            || self.search_command_epoch != epoch
            || !turn.current() || turn.pending() || turn.help_pending()
        {
            return Err(changed.into());
        }
        let outcome = disposition(&self.launcher_results, &query, generation, terminal)?;
        if matches!(outcome, Disposition::Empty) { return Ok(Response::NoResults); }
        if foreground != root.identity {
            activate_native_window(root)?;
        }
        if current_foreground_identity() != Some(root.identity)
            || !self.root_visibility.is_current_visible_revision(revision, root)
            || self.root_visibility.has_current_visibility_request()
        {
            return Err("The launcher could not take foreground.".into());
        }
        self.claim_search_command_epoch();
        let response = match outcome {
            Disposition::Empty => Response::NoResults,
            Disposition::Select(result_count) => {
                self.query.focus_handle(cx).focus(window, cx);
                if !self.query.focus_handle(cx).is_focused(window) {
                    return Err("Search could not receive focus.".into());
                }
                Response::PresentedForSelection { result_count }
            }
            Disposition::Activate(installed) => {
                let replaces_query = matches!(installed.route, InstalledSearchRoute::QuerySet(_));
                self.dispatch_search_utility(installed, permit, window, cx)?;
                if replaces_query && let Some(echo) = self.mkmacro_playback.launcher_search_echo.as_mut() {
                    // Both queued Changes read the final editor value. The
                    // second Change must still publish the Query Set result.
                    echo.query = self.query.read(cx).value().to_string();
                }
                Response::Activated
            }
        };
        cx.notify();
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(command: &str) -> Action {
        Action { label: command.into(), desc: String::new(), action: command.into(), args: None }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_consumes_only_its_own_search_change_once() {
        let receipt = || Some(SearchEcho { query: "hash".into(), generation: 17 });
        let mut slot = receipt();
        assert!(SearchEcho::consume(&mut slot, "hash", 17));
        assert!(!SearchEcho::consume(&mut slot, "hash", 17));
        let mut slot = receipt();
        assert!(!SearchEcho::consume(&mut slot, "newer", 17));
        assert!(slot.is_none());
        assert!(!SearchEcho::consume(&mut receipt(), "hash", 18));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_revalidates_expanded_queries_before_search() {
        for query in ["", "  ", "hash\nhelp", "a\rb", "a\0b", "win test", "fs name", "check missing", "o test", "mkmacro list", "mKmAcRo Compass"] {
            assert!(!supported_query(query), "{query:?}");
        }
        for query in ["  hash  ", "mkmacro", "qzjnullwitness3918"] {
            assert!(supported_query(query), "{query:?}");
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_uses_exact_terminal_generation_and_result_count() {
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("q".into(), vec![], Default::default(), 10);
        let generation = results.generation;
        assert!(matches!(disposition(&results, "q", generation, true), Ok(Disposition::Empty)));
        assert!(disposition(&results, "q", generation, false).is_err());
        results.replace_test_actions("q".into(), vec![action("help:show"), action("hash:open")], Default::default(), 10);
        assert!(disposition(&results, "q", generation, true).is_err());
        assert!(disposition(&results, "Q", results.generation, true).is_err());
        assert!(matches!(disposition(&results, "q", results.generation, true), Ok(Disposition::Select(2))));
        results.selected = Some(1);
        assert!(disposition(&results, "q", results.generation, true).is_err());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_single_result_keeps_macro_source_and_gates_other_effects() {
        let mut results = LauncherSearchResults::default();
        for command in ["hash:open", "help:show", "query:  exact  "] {
            let original = action(command);
            results.replace_test_actions("q".into(), vec![original.clone()], Default::default(), 10);
            let Disposition::Activate(installed) = disposition(&results, "q", results.generation, true).unwrap() else {
                panic!("expected one installed command");
            };
            assert_eq!(installed.invocation.source, ActivationSource::Macro);
            assert_eq!(installed.invocation.original_action, original);
            if let InstalledSearchRoute::QuerySet(outcome) = installed.route {
                assert_eq!(query_set_outcome_text(&outcome), Some("  exact  "));
            }
        }
        for unsupported in ["queryexec:hash", "settings:open", "mkmacro:run:1"] {
            results.replace_test_actions("q".into(), vec![action(unsupported)], Default::default(), 10);
            assert!(disposition(&results, "q", results.generation, true).is_err());
        }
    }
}
