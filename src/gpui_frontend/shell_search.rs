//! Shell Search projects a reviewed store on the bounded Search worker. Only
//! a currently published, explicitly activated result can enter the executor.
use super::*;
use multi_launcher::{
    commands::{CommandBus, LauncherRunPreferences, ShellCommand},
    common::query::split_action_filters,
    plugin::Plugin,
    plugins::shell::{self, ShellCmdSnapshot, ShellSearchRow},
};
use std::sync::atomic::AtomicBool;

struct Projection {
    raw: String,
    effective: String,
    version: u64,
    snapshot: ShellCmdSnapshot,
    rows: Vec<ShellSearchRow>,
}

impl Projection {
    fn load(raw: String, path: &str) -> anyhow::Result<Self> {
        let version = shell::shell_version();
        let snapshot = shell::load_shell_cmd_snapshot(path)?;
        let (effective, filters) = split_action_filters(&raw);
        let mut rows = shell::project_shell_search(&effective, snapshot.entries());
        rows.retain(|row| {
            use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters};
            action_matches_filters(&ActionFilterMetadata::from_action(row.action()), &filters)
        });
        Ok(Self {
            raw,
            effective,
            snapshot,
            version,
            rows,
        })
    }

    fn current(&self, raw: &str) -> bool {
        self.raw == raw && self.version == shell::shell_version()
    }

    fn receipt(&self, raw: &str, action: &Action) -> Option<&ShellSearchRow> {
        if !self.current(raw) {
            return None;
        }
        self.rows.iter().find(|row| row.action() == action)
    }
}

#[derive(Default)]
pub(super) struct ShellSearch {
    projection: Option<Arc<Projection>>,
}

impl Plugin for ShellSearch {
    fn name(&self) -> &str {
        "shell"
    }
    fn description(&self) -> &str {
        shell::ShellPlugin.description()
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["sh"]
    }
    fn commands(&self) -> Vec<Action> {
        shell::ShellPlugin.commands()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        if query.trim().eq_ignore_ascii_case("sh") {
            return shell::project_shell_search(query, &[])
                .into_iter()
                .map(|row| row.action().clone())
                .collect();
        }
        self.projection
            .as_ref()
            .filter(|p| p.effective == query && p.version == shell::shell_version())
            .map(|p| p.rows.iter().map(|row| row.action().clone()).collect())
            .unwrap_or_default()
    }
}

impl ShellSearch {
    pub(super) fn configure(&self, value: Option<&serde_json::Value>) {
        if let Some(value) = value {
            shell::ShellPlugin.apply_settings(value);
        }
    }

    pub(super) fn current(
        &self,
        raw: &str,
        action: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !multi_launcher::plugin::plugin_admitted_for_search(self, raw, enabled, caps) {
            return false;
        }
        if let Some(projection) = &self.projection
            && projection.receipt(raw, action).is_some()
        {
            return true;
        }
        // A raw command may also have the wire value "shell:dialog".
        // Only a routed bare query is an editor opener.
        action.action == "shell:dialog"
            && split_action_filters(raw)
                .0
                .trim()
                .eq_ignore_ascii_case("sh")
            && search_providers::search_routed([self as &dyn Plugin], raw, enabled, caps)
                .iter()
                .any(|(_, row)| row == action)
    }
}

fn published(
    results: &LauncherSearchResults,
    generation: u64,
    index: usize,
    query: &str,
    action: &Action,
) -> bool {
    results
        .resolve_result(generation, index, query)
        .is_some_and(|row| {
            row.action == *action
                && matches!(row.origin, LauncherResultOrigin::Provider(name) if name == "shell")
        })
}

fn claim(admission: &RestartAdmission, gate: &external_launch::EffectGate, current: bool) -> bool {
    current
        && admission
            .claim_if_unfenced(|| gate.claim(|| true))
            .unwrap_or(false)
}

fn terminal_handoff(
    run: bool,
    entered: bool,
    active: bool,
    foreground: Option<ForegroundIdentity>,
    native: ForegroundIdentity,
) -> bool {
    run && entered
        && !active
        && foreground.is_some_and(|other| other.process_id != native.process_id)
}

impl RootWindow {
    fn shell_enabled(&self) -> bool {
        !self.plugin_membership_uncertain
            && shell_commands::membership_enabled(
                self.enabled_plugins.as_ref(),
                self.plugin_membership_pending,
            )
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "shell",
            )
    }

    pub(super) fn shell_direct_current(&self, query: &str, action: &Action) -> bool {
        self.shell_enabled()
            && self.search_catalog.providers.shell.current(
                query,
                action,
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            )
    }

    pub(super) fn prepare_shell_search(
        &mut self,
        query: &str,
        scroll: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let effective = split_action_filters(query).0;
        if !self.shell_enabled()
            || multi_launcher::common::strip_prefix_ci(effective.trim(), "sh ").is_none()
        {
            self.search_catalog.providers.shell.projection = None;
            return false;
        }
        if self
            .search_catalog
            .providers
            .shell
            .projection
            .as_ref()
            .is_some_and(|p| p.current(query))
        {
            return false;
        }
        self.search_catalog.providers.shell.projection = None;
        let raw = query.to_owned();
        self.start_relationship_search(
            move || Some(Projection::load(raw, shell::SHELL_CMDS_FILE)),
            |root, result, cx| {
                if !root.shell_enabled() {
                    return false;
                }
                match result {
                    Ok(projection) => {
                        root.search_catalog.providers.shell.projection = Some(Arc::new(projection));
                        true
                    }
                    Err(_) => {
                        root.launcher_search_error = Some(
                            "Unable to read saved shell commands. Check the command file.".into(),
                        );
                        cx.notify();
                        false
                    }
                }
            },
            query.to_owned(),
            scroll,
            cx,
        );
        true
    }

    pub(super) fn activate_shell_search(
        &mut self,
        generation: u64,
        index: usize,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        query: String,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        if self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.external_launch.operation_pending()
            || self.external_launch.usage_repair_pending()
            || self.shell_editor.blocks_membership_change()
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !self.shell_direct_current(&query, &action)
            || !published(&self.launcher_results, generation, index, &query, &action)
        {
            return;
        }
        if split_action_filters(&query)
            .0
            .trim()
            .eq_ignore_ascii_case("sh")
        {
            self.claim_search_command_epoch();
            shell_commands::open(
                native,
                self.root_visibility.clone(),
                self.restart_admission.clone(),
                self.shell_editor.clone(),
                self.query.focus_handle(cx),
                window,
                cx,
            );
            return;
        }
        if !ordinary_result_activation_is_supported(origin, source) {
            return;
        }
        let Some(projection) = self.search_catalog.providers.shell.projection.clone() else {
            return;
        };
        let Some(row) = projection.receipt(&query, &action).cloned() else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let lease = Arc::new(AtomicBool::new(true));
        if !self
            .external_launch
            .begin_auxiliary_effect(lease.clone(), false)
        {
            return;
        }
        let epoch = self.claim_search_command_epoch();
        let epoch_signal = self.search_command_epoch_signal.clone();
        let generation_signal = self.launcher_results.generation_signal.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let guard = external_launch::OmniGuard {
            native,
            revision,
            visibility: self.root_visibility.clone(),
            admission: self.restart_admission.clone(),
            lease: lease.clone(),
            catalog: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::default(),
        };
        let blur = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        });
        let run = matches!(row.command(), ShellCommand::Run { .. });
        let entered = guard.effect_gate.clone();
        let inactive = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active()
                && !terminal_handoff(
                    run,
                    entered.is_entered(),
                    false,
                    current_foreground_identity(),
                    native.identity,
                )
            {
                inactive.store(false, Ordering::Release);
            }
        });
        let gate = guard.effect_gate.clone();
        let worker = self.shell_editor.worker();
        let settings = self.external_launch_preferences.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                guard.current()
                    && generation_signal.load(Ordering::Acquire) == generation
                    && epoch_signal.load(Ordering::Acquire) == epoch
                    && projection.version == shell::shell_version()
            };
            let result = shell::execute_shell_search_checked(
                shell::SHELL_CMDS_FILE,
                &projection.effective,
                &projection.snapshot,
                &row,
                current,
                || claim(&guard.admission, &guard.effect_gate, current()),
                multi_launcher::actions::shell::run,
            );
            let outcome = CommandBus.complete_checked_shell_search_action(
                &row,
                source,
                LauncherRunPreferences {
                    clear_query_after_run: settings.clear_query_after_run,
                    hide_after_run: settings.hide_after_run,
                    refocus: true,
                },
                result,
            );
            external_launch::bookkeep_checked_action(
                outcome,
                row.action().clone(),
                projection.raw.clone(),
                source,
                settings.history_limit,
            )
        });
        cx.spawn(async move |weak, cx| {
            let completion = task.await;
            drop((blur, activation, worker));
            let _ = weak.update(cx, |root, _| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if let Some(Ok(usage)) = &completion.usage_result {
                    root.search_catalog
                        .usage
                        .insert(action.action.clone(), *usage);
                }
            });
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &entity, cx, |root, window, cx| {
                if root.search_command_epoch != epoch
                    || root.query.read(cx).value().as_str() != query
                    || !published(&root.launcher_results, generation, index, &query, &action)
                    || !root.shell_enabled()
                    || root.restart_admission.is_fenced()
                    || !json_utility::native_host_current(
                        &root.root_visibility,
                        revision,
                        Some(native),
                        false,
                    )
                {
                    return;
                }
                // A successful spawn can itself move foreground away. Never
                // reclaim focus from the terminal when applying the outcome.
                let foreground = current_foreground_identity();
                let active = window.is_window_active();
                let focus_owned = active && foreground == Some(native.identity);
                if !lease.load(Ordering::Acquire)
                    || window.has_active_dialog(cx)
                    || window.has_active_prompt()
                    || !root.external_owner_is_current(Some(&focus), window, cx)
                    || !(focus_owned
                        || terminal_handoff(
                            run && completion.outcome.is_ok(),
                            gate.is_entered(),
                            active,
                            foreground,
                            native.identity,
                        ))
                {
                    return;
                }
                let mut replaced = false;
                let settings = root.external_launch_preferences.clone();
                match completion.outcome {
                    Ok(outcome) => {
                        if let QueryPolicy::Set(next) = outcome.query {
                            root.set_launcher_query_and_local_focus(
                                next,
                                focus_owned && outcome.focus,
                                window,
                                cx,
                            );
                            replaced = true;
                        } else if focus_owned && outcome.focus {
                            root.query.focus_handle(cx).focus(window, cx);
                        }
                        if outcome.visibility == VisibilityPolicy::Hide {
                            root.root_visibility.request_external_hide(revision);
                        }
                        if settings.enable_toasts {
                            root.present_notification::<ShellSearch>(
                                epoch,
                                0,
                                "Shell action completed".into(),
                                false,
                                settings.toast_duration,
                                window,
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        if settings.show_inline_errors {
                            root.launcher_search_error = Some(error.message.clone());
                        }
                        if error.toast && settings.enable_toasts && settings.show_error_toasts {
                            root.present_notification::<ShellSearch>(
                                epoch,
                                0,
                                error.message,
                                true,
                                settings.toast_duration,
                                window,
                                cx,
                            );
                        }
                    }
                }
                // A rejected stale command also needs a fresh disk projection.
                root.search_catalog.providers.shell.projection = None;
                if !replaced {
                    root.refresh_launcher_results_with_viewport(query, false, cx);
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn only_entered_terminal_launch_can_settle_after_external_departure() {
        let native = ForegroundIdentity {
            hwnd: 1,
            process_id: 1,
            thread_id: 1,
        };
        let external = Some(ForegroundIdentity {
            hwnd: 2,
            process_id: 2,
            thread_id: 2,
        });
        assert!(terminal_handoff(true, true, false, external, native));
        assert!(!terminal_handoff(false, true, false, external, native));
        assert!(!terminal_handoff(true, false, false, external, native));
        assert!(!terminal_handoff(true, true, true, external, native));
        assert!(!terminal_handoff(true, true, false, None, native));
        assert!(!terminal_handoff(
            true,
            true,
            false,
            Some(ForegroundIdentity { hwnd: 3, ..native }),
            native
        ));
    }

    #[::core::prelude::v1::test]
    fn shell_projection_binds_raw_query_filter_full_row_and_generation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("commands.json");
        let path = path.to_str().unwrap();
        std::fs::write(
            path,
            r#"[{"name":"First","args":"dialog"},{"name":"Second","args":"dialog"}]"#,
        )
        .unwrap();
        let raw = "kind:shell sh list";
        let provider = ShellSearch {
            projection: Some(Arc::new(Projection::load(raw.into(), path).unwrap())),
        };
        let enabled = HashSet::from(["shell".to_owned()]);
        let denied = HashMap::from([("shell".to_owned(), Vec::new())]);
        let routed =
            search_providers::search_routed([&provider as &dyn Plugin], raw, Some(&enabled), None);
        assert_eq!(routed.len(), 2);
        let action = routed[0].1.clone();
        assert_eq!(action.action, "shell:dialog");
        let projection = provider.projection.as_ref().unwrap();
        assert_eq!(
            projection.receipt(raw, &action).unwrap().command(),
            &ShellCommand::Run {
                command: "dialog".into(),
                keep_open: false
            }
        );
        assert!(provider.current(raw, &action, Some(&enabled), None));
        assert!(!provider.current(raw, &action, Some(&enabled), Some(&denied)));
        assert!(!provider.current(raw, &action, Some(&HashSet::new()), None));
        assert!(!provider.current("sh", &action, None, None));
        assert!(!provider.current("sh list", &action, None, None));
        let mut forged = action.clone();
        forged.args = Some("forged".into());
        assert!(!provider.current(raw, &forged, None, None));
        let excluded = Projection::load("sh list !kind:shell".into(), path).unwrap();
        assert!(excluded.rows.is_empty());
        let actions = routed
            .into_iter()
            .map(|(name, action)| LauncherSearchResult {
                action,
                origin: LauncherResultOrigin::Provider(name),
                display_label: None,
                hide_description: false,
            })
            .collect();
        let mut results = LauncherSearchResults::default();
        results.replace(raw.into(), actions, Default::default(), 0);
        let generation = results.generation;
        assert!(published(&results, generation, 0, raw, &action));
        assert!(!published(&results, generation, 1, raw, &action));
        assert!(!published(&results, generation, 0, "sh list", &action));
        results.replace(raw.into(), results.actions.clone(), Default::default(), 0);
        assert!(!published(&results, generation, 0, raw, &action));
        results.actions[0].origin = LauncherResultOrigin::Saved;
        assert!(!published(&results, results.generation, 0, raw, &action));
    }

    #[::core::prelude::v1::test]
    fn shell_effect_requires_current_owner_and_one_unfenced_claim() {
        let admission = RestartAdmission::default();
        let gate = external_launch::EffectGate::default();
        assert!(!claim(&admission, &gate, false));
        assert!(claim(&admission, &gate, true));
        assert!(!claim(&admission, &gate, true));
        admission.fence();
        assert!(!claim(
            &admission,
            &external_launch::EffectGate::default(),
            true
        ));
    }

    #[::core::prelude::v1::test]
    fn shell_completion_uses_typed_operation_and_stock_preferences_without_launch() {
        let settings = LauncherRunPreferences {
            clear_query_after_run: true,
            hide_after_run: true,
            refocus: true,
        };
        let row = shell::project_shell_search("sh echo example", &[]).remove(0);
        let settle = |source, result| {
            CommandBus.complete_checked_shell_search_action(&row, source, settings, result)
        };
        let outcome = settle(ActivationSource::Enter, Ok(())).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set(String::new()));
        assert_eq!(outcome.history, HistoryPolicy::Record);
        for query in [
            "sh dialog",
            "sh remove:example",
            "sh add:one|two",
            "sh add a|b one",
        ] {
            let collision = shell::project_shell_search(query, &[]).remove(0);
            let settled = CommandBus
                .complete_checked_shell_search_action(
                    &collision,
                    ActivationSource::Click,
                    settings,
                    Ok(()),
                )
                .unwrap();
            assert_eq!(settled.history, HistoryPolicy::Skip);
        }
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert!(settle(ActivationSource::Gesture, Ok(())).is_err());
        assert!(
            settle(
                ActivationSource::Click,
                Err(anyhow::anyhow!("launch failed"))
            )
            .unwrap_err()
            .message
            .contains("launch failed")
        );
        let editor = shell::project_shell_search("sh", &[]).remove(0);
        assert!(
            CommandBus
                .complete_checked_shell_search_action(
                    &editor,
                    ActivationSource::Enter,
                    settings,
                    Ok(())
                )
                .is_err()
        );
    }
}
