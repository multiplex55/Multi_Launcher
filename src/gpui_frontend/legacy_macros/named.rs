//! Checked named Search admission and the supported inert legacy steps.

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    MissingScanComplete,
}

impl Step {
    fn acknowledge(self) {
        match self {
            // The stock action is an acknowledgement row without an effect.
            Self::MissingScanComplete => (),
        }
    }
}

#[derive(Debug)]
struct Plan {
    steps: Vec<(Step, Option<Duration>)>,
}

impl Plan {
    fn prepare(entry: &MacroEntry, missing_enabled: bool) -> anyhow::Result<Self> {
        anyhow::ensure!(!entry.steps.is_empty(), "This macro has no steps.");
        let steps = entry
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let action = resolve_legacy_macro_step(step, |_| None);
                anyhow::ensure!(
                    missing_enabled
                        && step.command.trim() == "missing:status:complete"
                        && action.action == "missing:status:complete"
                        && action.args.is_none(),
                    "Step {} is unavailable in GPUI. The macro did not run.",
                    index + 1
                );
                Ok((
                    Step::MissingScanComplete,
                    legacy_macro_delay_after(entry, index),
                ))
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { steps })
    }

    fn step(&self, index: usize, dispatch: impl FnOnce(Step)) -> Option<Option<Duration>> {
        let (action, delay) = *self.steps.get(index)?;
        dispatch(action);
        Some(delay)
    }
}

fn prepare_canonical(
    path: &std::path::Path,
    query: &str,
    row: &Action,
    projected: &[MacroEntry],
    missing_enabled: bool,
) -> anyhow::Result<Plan> {
    let opened = open_legacy_macro_document(path)?;
    anyhow::ensure!(
        opened.entries() == projected,
        "Macros changed. Search again before running this macro."
    );
    let Some(entry) = named_entry(query, row, opened.entries()) else {
        anyhow::bail!("This saved macro is no longer uniquely available.");
    };
    let plan = Plan::prepare(entry, missing_enabled)?;
    verify_legacy_macro_document(&opened)?;
    Ok(plan)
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
                        root.legacy_macro_run.active = None;
                        return None;
                    }
                    match prepared {
                        Ok(plan) if root.legacy_macro_provider_enabled("missing") => Some(plan),
                        result => {
                            root.legacy_macro_run.active = None;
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
            if let Some(plan) = plan {
                let mut completed = 0;
                for index in 0..plan.steps.len() {
                    let delay = root
                        .update(cx, |root, cx| {
                            if !root.legacy_macro_run.owns(&token)
                                || !root.legacy_macro_provider_enabled(PROVIDER)
                                || !root.legacy_macro_provider_enabled("missing")
                            {
                                return None;
                            }
                            root.restart_admission
                                .claim_if_unfenced(|| plan.step(index, |step| step.acknowledge()))
                                .flatten()
                                .inspect(|_| {
                                    completed += 1;
                                    tracing::info!(
                                        step = completed,
                                        total = plan.steps.len(),
                                        "Legacy macro step completed"
                                    );
                                    root.legacy_macro_run.status = Some((
                                        epoch,
                                        query.clone(),
                                        format!(
                                            "Macro running · {completed}/{} steps",
                                            plan.steps.len()
                                        )
                                        .into(),
                                    ));
                                    cx.notify();
                                })
                        })
                        .ok()
                        .flatten();
                    match delay {
                        Some(Some(mut remaining)) => {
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
                                            && root.legacy_macro_provider_enabled("missing")
                                    })
                                    .unwrap_or(false)
                                {
                                    break;
                                }
                            }
                        }
                        Some(None) => (),
                        None => break,
                    }
                }
                let _ = root.update(cx, |root, cx| {
                    if !root.legacy_macro_run.owns(&token) {
                        return;
                    }
                    root.legacy_macro_run.active = None;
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
                        root.legacy_macro_run.active = None;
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
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true).is_ok());
        let mut changed = projected.clone();
        changed[0].steps[0].delay_ms += 1;
        write(&changed);
        assert_eq!(
            project_legacy_macro_search(&changed, "macro list"),
            [row.clone()]
        );
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true).is_err());
    }

    #[test]
    fn legacy_macro_named_preflight_checks_every_step_then_dispatches_in_saved_order() {
        let status = "missing:status:complete";
        let mut record = entry("Inert", &[status, status]);
        record.steps[0].args = Some("  ".into());
        let plan = Plan::prepare(&record, true).unwrap();
        let mut effects = Vec::new();
        assert_eq!(
            plan.step(0, |step| effects.push(step)),
            Some(Some(Duration::from_millis(125)))
        );
        assert_eq!(plan.step(1, |step| effects.push(step)), Some(None));
        assert_eq!(
            effects,
            [Step::MissingScanComplete, Step::MissingScanComplete]
        );
        record.auto_delay_ms = Some(3);
        let plan = Plan::prepare(&record, true).unwrap();
        assert_eq!(plan.step(0, |_| {}), Some(Some(Duration::from_millis(3))));
        assert!(Plan::prepare(&record, false).is_err());
        record.steps[1].command = "shell:unavailable".into();
        assert!(Plan::prepare(&record, true).is_err());
        assert_eq!(effects.len(), 2);
    }
}
