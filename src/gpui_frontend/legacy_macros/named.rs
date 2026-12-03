//! Checked named Search admission and the scoped legacy step runner.

use super::*;
use multi_launcher::commands::MacroCommand;
use multi_launcher::plugins::macros::{
    legacy_macro_delay_after, project_legacy_macro_search, resolve_legacy_macro_step,
    verify_legacy_macro_document,
};
use std::time::Duration;

const PROVIDER: &str = "macros";

#[derive(Default)]
pub(in crate::gpui_frontend) struct NamedRun {
    active: Option<Arc<()>>,
    folder_lease: Option<FolderLease>,
    status: Option<(u64, String, SharedString)>,
}

impl NamedRun {
    #[inline(never)]
    pub(in crate::gpui_frontend) fn status_element(
        &self,
        epoch: u64,
        query: &str,
        text_size: f32,
    ) -> Option<AnyElement> {
        let (_, _, status) = self
            .status
            .as_ref()
            .filter(|(issued, source, _)| *issued == epoch && source == query)?;
        Some(
            Label::new(status.clone())
                .id("launcher-legacy-macro-status")
                .text_size(px(text_size))
                .into_any_element(),
        )
    }

    fn retire(&mut self) {
        self.active = None;
        self.folder_lease = None;
    }

    fn owns(&self, token: &Arc<()>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, token))
    }
}

fn named_entry<'a>(query: &str, row: &Action, entries: &'a [MacroEntry]) -> Option<&'a MacroEntry> {
    let Ok(Command::Macro(MacroCommand::RunLegacy(name))) = parse_action(row) else {
        return None;
    };
    if name != row.label
        || name.is_empty()
        || name.trim() != name
        || row.args.is_some()
        || row.action.eq_ignore_ascii_case("macro:dialog")
    {
        return None;
    }
    let (base, _) = multi_launcher::common::query::split_action_filters(query);
    if !project_legacy_macro_search(entries, &base).contains(row) {
        return None;
    }
    let mut candidates = entries
        .iter()
        .filter(|entry| entry.label.eq_ignore_ascii_case(&name));
    let entry = candidates.next()?;
    (entry.label == name && candidates.next().is_none()).then_some(entry)
}

#[derive(Debug)]
enum Step {
    MissingScanComplete,
    Folder(external_launch::GuardedFolder),
}

#[derive(Debug)]
struct Plan {
    steps: Vec<(Step, Option<Duration>)>,
}

impl Plan {
    fn prepare(
        entry: &MacroEntry,
        missing_enabled: bool,
        folder_store: Option<&str>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!entry.steps.is_empty(), "This macro has no steps.");
        let steps = entry.steps.iter().enumerate().map(|(index, step)| {
            let action = resolve_legacy_macro_step(step, |_| None);
            let step = if missing_enabled && step.command.trim() == "missing:status:complete"
                && action.action == "missing:status:complete" && action.args.is_none()
            {
                Step::MissingScanComplete
            } else if let Some(store) = folder_store
                && index + 1 == entry.steps.len()
                && step.command == action.action && step.args.is_none() && action.args.is_none()
            {
                let row = Action { desc: action.action.clone(), ..action };
                Step::Folder(external_launch::GuardedFolder::prepare(store, row)
                    .map_err(|error| anyhow::anyhow!("Step {} could not open the saved Folder. The macro did not run: {error}", index + 1))?)
            } else {
                anyhow::bail!("Step {} is unavailable in GPUI. The macro did not run.", index + 1);
            };
            Ok((step, legacy_macro_delay_after(entry, index)))
        }).collect::<anyhow::Result<_>>()?;
        Ok(Self { steps })
    }

    fn requires_missing(&self) -> bool {
        self.steps
            .iter()
            .any(|(step, _)| matches!(step, Step::MissingScanComplete))
    }

    fn has_folder(&self) -> bool {
        matches!(self.steps.last(), Some((Step::Folder(_), _)))
    }
}

struct FolderLease {
    gate: Arc<external_launch::EffectGate>,
    live: Arc<AtomicBool>,
    _blur: Subscription,
    _query_change: Subscription,
}

impl Drop for FolderLease {
    fn drop(&mut self) {
        self.gate.revoke_pending();
        self.live.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
struct FolderAuthority {
    guard: external_launch::OmniGuard,
    epoch_signal: Arc<AtomicU64>,
    epoch: u64,
    settings_path: String,
}

impl FolderAuthority {
    fn saved_sources_are_current(
        &self,
        macro_document: &LegacyMacroDocument,
        requires_missing: bool,
    ) -> bool {
        self.epoch_signal.load(Ordering::Acquire) == self.epoch
            && verify_legacy_macro_document(macro_document).is_ok()
            && multi_launcher::settings::Settings::load(&self.settings_path).is_ok_and(|settings| {
                [
                    Some(PROVIDER),
                    Some("folders"),
                    requires_missing.then_some("missing"),
                ]
                .into_iter()
                .flatten()
                .all(|provider| {
                    settings
                        .enabled_plugins
                        .as_ref()
                        .is_none_or(|enabled| enabled.contains(provider))
                        && multi_launcher::settings::provider_search_capability_enabled(
                            settings.enabled_capabilities.as_ref(),
                            provider,
                        )
                })
            })
            && self.epoch_signal.load(Ordering::Acquire) == self.epoch
    }
}

fn prepare_canonical(
    path: &std::path::Path,
    query: &str,
    row: &Action,
    projected: &[MacroEntry],
    missing_enabled: bool,
    folder_store: Option<&str>,
) -> anyhow::Result<(LegacyMacroDocument, Plan)> {
    let opened = open_legacy_macro_document(path)?;
    anyhow::ensure!(
        opened.entries() == projected,
        "Macros changed. Search again before running this macro."
    );
    let Some(entry) = named_entry(query, row, opened.entries()) else {
        anyhow::bail!("This saved macro is no longer uniquely available.");
    };
    let plan = Plan::prepare(entry, missing_enabled, folder_store)?;
    verify_legacy_macro_document(&opened)?;
    Ok((opened, plan))
}

impl RootWindow {
    fn legacy_macro_provider_enabled(&self, provider: &str) -> bool {
        !self
            .plugin_membership_pending
            .is_some_and(|plugin| plugin.id() == provider)
            && self
                .enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains(provider))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                provider,
            )
    }

    pub(in crate::gpui_frontend) fn legacy_macro_row_is_current(
        &self,
        query: &str,
        row: &Action,
    ) -> bool {
        self.legacy_macro_provider_enabled(PROVIDER)
            && (current_provider(
                query,
                row,
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            ) || named_entry(
                query,
                row,
                &self.search_catalog.providers.legacy_macro_projection(),
            )
            .is_some())
    }

    fn legacy_folder_authority(
        &mut self,
        epoch: u64,
        focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FolderAuthority> {
        let native = self.native_window?;
        if !self.legacy_macro_provider_enabled("folders")
            || !window.is_window_active()
            || current_foreground_identity() != Some(native.identity)
            || !self.external_owner_is_current(focus, window, cx)
        {
            return None;
        }
        let focus = focus?;
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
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
        let blur_gate = guard.effect_gate.clone();
        let blur_lease = guard.lease.clone();
        let blur = cx.on_blur(focus, window, move |_, _, _| {
            if blur_gate.revoke_pending() {
                blur_lease.store(false, Ordering::Release);
            }
        });
        let query_gate = guard.effect_gate.clone();
        let query_lease = guard.lease.clone();
        let query_change = cx.subscribe_in(
            &self.query,
            window,
            move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) && query_gate.revoke_pending() {
                    query_lease.store(false, Ordering::Release);
                }
            },
        );
        self.legacy_macro_run.folder_lease = Some(FolderLease {
            gate: guard.effect_gate.clone(),
            live: guard.lease.clone(),
            _blur: blur,
            _query_change: query_change,
        });
        Some(FolderAuthority {
            guard,
            epoch_signal: self.search_command_epoch_signal.clone(),
            epoch,
            settings_path: self.settings_path.clone(),
        })
    }

    pub(in crate::gpui_frontend) fn start_named_legacy_macro(
        &mut self,
        query: String,
        row: Action,
        generation: u64,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let projected = self.search_catalog.providers.legacy_macro_projection();
        if !self.legacy_macro_provider_enabled(PROVIDER)
            || named_entry(&query, &row, &projected).is_none()
            || window.has_active_dialog(cx)
        {
            return;
        }
        if self.legacy_macro_run.active.is_some() {
            self.launcher_search_error = Some("A macro is already running.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let host = window.window_handle().window_id();
        let token = Arc::new(());
        self.legacy_macro_run.active = Some(token.clone());
        self.legacy_macro_run.status = None;
        self.launcher_search_error = None;
        let path = self
            .app_data_root
            .path()
            .join(multi_launcher::plugins::macros::MACROS_FILE);
        let missing_enabled = self.legacy_macro_provider_enabled("missing");

        let focus = window.focused(cx);
        let folder_authority = self.legacy_folder_authority(epoch, focus.as_ref(), window, cx);
        let folder_store = folder_authority.as_ref().and_then(|_| {
            self.app_data_root
                .path()
                .join(multi_launcher::plugins::folders::FOLDERS_FILE)
                .into_os_string()
                .into_string()
                .ok()
        });

        cx.spawn_in(window, async move |root, cx| {
            let projected_for_worker = projected.clone();
            let input_query = query.clone();
            let input_row = row.clone();
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    prepare_canonical(
                        &path,
                        &input_query,
                        &input_row,
                        &projected_for_worker,
                        missing_enabled,
                        folder_store.as_deref(),
                    )
                })
                .await;
            let plan = root
                .update_in(cx, |root, window, cx| {
                    if !root.legacy_macro_run.owns(&token) {
                        return None;
                    }
                    let current = root.search_command_epoch == epoch
                        && root.launcher_results.generation == generation
                        && root.query.read(cx).value().as_str() == query
                        && Arc::ptr_eq(
                            &root.search_catalog.providers.legacy_macro_projection(),
                            &projected,
                        )
                        && root.legacy_macro_provider_enabled(PROVIDER)
                        && !root.restart_admission.is_fenced()
                        && window.window_handle().window_id() == host
                        && window.is_window_active()
                        && !window.has_active_dialog(cx);
                    if !current {
                        root.legacy_macro_run.retire();
                        return None;
                    }
                    match prepared {
                        Ok((document, plan)) if !plan.requires_missing() || root.legacy_macro_provider_enabled("missing") => {
                            if plan.has_folder() && (!root.legacy_macro_provider_enabled("folders")
                                || !root.external_owner_is_current(focus.as_ref(), window, cx)
                                || folder_authority.as_ref().is_none_or(|authority|
                                    !authority.guard.lease.load(Ordering::Acquire)
                                        || current_foreground_identity() != Some(authority.guard.native.identity)))
                            {
                                root.legacy_macro_run.retire();
                                root.launcher_search_error = Some("The saved Folder launch is no longer current. The macro did not run.".into());
                                cx.notify();
                                None
                            } else {
                                Some((document, plan))
                            }
                        },
                        result => {
                            root.legacy_macro_run.retire();
                            root.launcher_search_error = Some(result.err().map_or_else(
                                || {
                                    "The Missing provider is unavailable. The macro did not run."
                                        .to_owned()
                                },
                                |error| error.to_string(),
                            ));
                            cx.notify();
                            None
                        }
                    }
                })
                .ok()
                .flatten();
            drop(permit);
            if let Some((document, plan)) = plan {
                let document = Arc::new(document);
                let requires_missing = plan.requires_missing();
                let mut completed = 0;
                let mut failure = None;
                for (step, delay) in plan.steps.iter() {
                    let admitted = root.update_in(cx, |root, window, cx| {
                        if !root.legacy_macro_run.owns(&token)
                            || !root.legacy_macro_provider_enabled(PROVIDER)
                            || (requires_missing && !root.legacy_macro_provider_enabled("missing"))
                        {
                            return None;
                        }
                        if matches!(step, Step::Folder(_)) {
                            let authority = folder_authority.as_ref()?;
                            if root.search_command_epoch != epoch || !root.legacy_macro_provider_enabled("folders")
                                || !window.is_window_active() || window.has_active_dialog(cx)
                                || !root.external_owner_is_current(focus.as_ref(), window, cx)
                                || !authority.guard.lease.load(Ordering::Acquire)
                                || current_foreground_identity() != Some(authority.guard.native.identity)
                            {
                                return None;
                            }
                        }
                        root.restart_admission.admit()
                    }).ok().flatten();
                    let Some(permit) = admitted else { break; };
                    if let Step::Folder(folder) = step {
                        let Some(authority) = folder_authority.clone() else { break; };
                        let folder = folder.clone();
                        let document = document.clone();
                        let result = cx.background_executor().spawn(async move {
                            let _permit = permit;
                            folder.run(&authority.guard, || authority.saved_sources_are_current(&document, requires_missing))
                        }).await;
                        if let Err(error) = result {
                            failure = Some(format!("Could not open the saved Folder: {error}"));
                            break;
                        }
                    } else {
                        drop(permit);
                    }
                    let recorded = root.update(cx, |root, cx| {
                        if !root.legacy_macro_run.owns(&token) { return false; }
                        completed += 1;
                        tracing::info!(step = completed, total = plan.steps.len(), "Legacy macro step completed");
                        root.legacy_macro_run.status = Some((epoch, query.clone(), format!(
                            "Macro running · {completed}/{} steps", plan.steps.len()
                        ).into()));
                        cx.notify();
                        true
                    }).unwrap_or(false);
                    if !recorded { break; }
                    if let Some(mut remaining) = *delay {
                            // Check retirement even for long delays in hand-authored documents.
                            while !remaining.is_zero() {
                                let interval = remaining.min(Duration::from_secs(1));
                                cx.background_executor().timer(interval).await;
                                remaining -= interval;
                                if !root
                                    .update(cx, |root, _| {
                                        root.legacy_macro_run.owns(&token)
                                            && !root.restart_admission.is_fenced()
                                            && root.legacy_macro_provider_enabled(PROVIDER)
                                            && (!requires_missing || root.legacy_macro_provider_enabled("missing"))
                                    })
                                    .unwrap_or(false)
                                {
                                    break;
                                }
                            }
                    }
                }
                let _ = root.update(cx, |root, cx| {
                    if !root.legacy_macro_run.owns(&token) {
                        return;
                    }
                    root.legacy_macro_run.retire();
                    if let Some(error) = failure && root.search_command_epoch == epoch
                        && root.query.read(cx).value().as_str() == query
                    {
                        root.launcher_search_error = Some(error);
                    }
                    root.legacy_macro_run.status = Some((
                        epoch,
                        query.clone(),
                        if completed == plan.steps.len() {
                            format!("Macro completed · {completed} steps")
                        } else {
                            format!("Macro interrupted · {completed}/{} steps", plan.steps.len())
                        }
                        .into(),
                    ));
                    cx.notify();
                });
            } else {
                let _ = root.update(cx, |root, _| {
                    if root.legacy_macro_run.owns(&token) {
                        root.legacy_macro_run.retire();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, MacroEntry, Plan, Step, named_entry, prepare_canonical, project_legacy_macro_search,
    };
    use multi_launcher::plugins::macros::MacroStep;
    use std::time::Duration;

    fn entry(label: &str, commands: &[&str]) -> MacroEntry {
        MacroEntry {
            label: label.into(),
            desc: "Synthetic description".into(),
            auto_delay_ms: None,
            steps: commands
                .iter()
                .enumerate()
                .map(|(index, command)| MacroStep {
                    label: format!("Step {index}"),
                    command: (*command).into(),
                    args: None,
                    delay_ms: 125,
                })
                .collect(),
        }
    }

    #[test]
    fn legacy_macro_named_rows_preserve_stock_projection_and_refuse_ambiguous_or_reserved() {
        let first = entry("First", &[]);
        let rows = [first.clone(), entry("Witness", &[])];
        let projected = project_legacy_macro_search(&rows, "macro list");
        assert_eq!(
            projected
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["First", "Witness"]
        );
        assert_eq!(
            project_legacy_macro_search(&rows, "macro Synth desc"),
            projected
        );
        let row = &projected[0];
        assert!(row.args.is_none());
        assert_eq!(named_entry("macro list", row, &rows), Some(&first));
        assert!(named_entry("macro Witness", row, &rows).is_none());
        assert!(named_entry("macro list", row, &[first, entry("FIRST", &[])]).is_none());
        let reserved = [entry("dialog", &[])];
        let row = project_legacy_macro_search(&reserved, "macro list").remove(0);
        assert!(named_entry("macro list", &row, &reserved).is_none());
        let fake = Action {
            args: Some("arg".into()),
            ..projected[1].clone()
        };
        assert!(named_entry("macro list", &fake, &rows).is_none());
    }

    #[test]
    fn legacy_macro_named_plan_rejects_changed_canonical_steps_even_if_row_matches() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("macros.json");
        let projected = vec![entry("One", &["missing:status:complete"])];
        let row = project_legacy_macro_search(&projected, "macro list").remove(0);
        let write = |records: &[MacroEntry]| {
            std::fs::write(&path, serde_json::to_vec(records).unwrap()).unwrap()
        };
        write(&projected);
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true, None).is_ok());
        let mut changed = projected.clone();
        changed[0].steps[0].delay_ms += 1;
        write(&changed);
        assert_eq!(
            project_legacy_macro_search(&changed, "macro list"),
            [row.clone()]
        );
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true, None).is_err());
    }

    #[test]
    fn legacy_macro_accepts_exact_final_saved_folder_with_or_without_inert_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("folders.json");
        let destination = directory.path().join("Owned Test");
        std::fs::create_dir(&destination).unwrap();
        let target = destination.to_str().unwrap();
        let write = |label: &str| {
            std::fs::write(
                &store,
                serde_json::json!([{ "label": label, "path": target }]).to_string(),
            )
            .unwrap();
        };
        write("Owned Folder");
        let mut program = entry("Macro", &["missing:status:complete", target]);
        program.steps[1].label = "Owned Folder".into();
        program.steps[0].delay_ms = 30;
        let store = store.to_str();
        let prepared = Plan::prepare(&program, true, store).unwrap();
        assert!(
            matches!(prepared.steps.as_slice(), [(Step::MissingScanComplete, Some(delay)), (Step::Folder(_), None)] if *delay == Duration::from_millis(30))
        );
        assert!(prepared.requires_missing());
        assert!(Plan::prepare(&program, false, store).is_err());
        let mut folder_only = entry("Folder only", &[target]);
        folder_only.steps[0].label = "Owned Folder".into();
        let folder_only = Plan::prepare(&folder_only, false, store).unwrap();
        assert!(!folder_only.requires_missing());
        assert!(matches!(
            folder_only.steps.as_slice(),
            [(Step::Folder(_), None)]
        ));
        assert!(Plan::prepare(&program, true, None).is_err());
        program.steps[1].args = Some(String::new());
        assert!(Plan::prepare(&program, true, store).is_err());
        program.steps[1].args = None;
        program.steps.swap(0, 1);
        assert!(Plan::prepare(&program, true, store).is_err());
        program.steps.swap(0, 1);
        write("Renamed Folder");
        assert!(Plan::prepare(&program, true, store).is_err());
    }

    #[test]
    fn legacy_macro_named_preflight_checks_every_step_then_dispatches_in_saved_order() {
        let status = "missing:status:complete";
        let mut record = entry("Inert", &[status, status]);
        record.steps[0].args = Some("  ".into());
        let plan = Plan::prepare(&record, true, None).unwrap();
        assert!(
            matches!(plan.steps.as_slice(), [(Step::MissingScanComplete, Some(delay)), (Step::MissingScanComplete, None)] if *delay == Duration::from_millis(125))
        );
        record.auto_delay_ms = Some(3);
        let plan = Plan::prepare(&record, true, None).unwrap();
        assert_eq!(plan.steps[0].1, Some(Duration::from_millis(3)));
        assert!(Plan::prepare(&record, false, None).is_err());
        record.steps[1].command = "shell:unavailable".into();
        assert!(Plan::prepare(&record, true, None).is_err());
    }
}
