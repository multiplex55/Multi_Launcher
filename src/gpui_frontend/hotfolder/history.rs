//! Runtime observations and confirmed terminal history clearing.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::{
    gui::hotfolder_runtime::HotFolderDriverSnapshot,
    hotfolder::{HotFolderExecutionAction, HotFolderExecutionReceipt},
};

const HISTORY_ROWS: usize = 128;

pub(super) struct RuntimeReport {
    status: String,
    details: Vec<String>,
    history: Vec<String>,
    full_history: Vec<String>,
    terminal_ids: Option<Vec<u128>>,
}

fn terminal_ids(snapshot: &HotFolderDriverSnapshot) -> Option<Vec<u128>> {
    let execution = snapshot.execution.as_ref()?;
    (snapshot.plugin_enabled && !execution.shutdown).then(|| {
        execution
            .receipts
            .iter()
            .map(|row| row.operation_id)
            .collect()
    })
}

fn reviewed_history(
    confirmation: Option<Receipt>,
    receipt: Receipt,
    reviewed: Option<&[u128]>,
    current: Option<&[u128]>,
) -> bool {
    confirmation == Some(receipt) && reviewed.is_some() && reviewed == current
}

impl RuntimeReport {
    pub(super) fn from_snapshot(snapshot: &HotFolderDriverSnapshot) -> Self {
        let state = match (snapshot.running, snapshot.paused, snapshot.plugin_enabled) {
            (true, true, _) => "Paused",
            (true, false, _) => "Running in the background",
            (false, _, true) => "Starting or reconnecting",
            _ => "Stopped",
        };
        let mut details = Vec::new();
        if let Some(runtime) = &snapshot.runtime {
            details.push(format!(
                "Roots {} · rules {} · settling {} · ready {}",
                runtime.active_roots,
                runtime.active_rules,
                runtime.pending_files,
                runtime.ready_candidates
            ));
            for diagnostic in runtime.diagnostics.iter().take(8) {
                let rule = diagnostic
                    .rule_id
                    .as_ref()
                    .map_or_else(String::new, |id| format!(" · rule {}", id.as_str()));
                details.push(format!("Watcher diagnostic: {:?}{rule}", diagnostic.kind));
            }
        }
        let progress = snapshot.execution_progress;
        if let Some(id) = progress.operation_id {
            let cancel = if progress.cancellation_requested {
                " · cancellation requested"
            } else {
                ""
            };
            details.push(format!(
                "In-flight action #{id}{cancel} · awaiting terminal receipt"
            ));
        } else if snapshot
            .execution
            .as_ref()
            .is_some_and(|execution| execution.active)
        {
            details.push("In-flight action · awaiting terminal receipt".into());
        }
        let history_for = |full_paths| {
            if let Some(execution) = &snapshot.execution {
                if execution.receipts.is_empty() {
                    vec!["No terminal receipts yet.".into()]
                } else {
                    execution
                        .receipts
                        .iter()
                        .rev()
                        .take(HISTORY_ROWS)
                        .map(|receipt| receipt_text(receipt, full_paths))
                        .collect()
                }
            } else {
                vec!["History is available when Hot Folder is enabled.".into()]
            }
        };
        let history = history_for(false);
        let full_history = history_for(true);
        if let Some(execution) = &snapshot.execution {
            if execution.recovery_required > 0 {
                details.push(format!(
                    "{} recovery record(s) retained",
                    execution.recovery_required
                ));
            }
            if execution.journal_error.is_some() {
                details.push("Execution journal error. History may be incomplete.".into());
            }
        }
        Self {
            status: state.into(),
            details,
            history,
            full_history,
            terminal_ids: terminal_ids(snapshot),
        }
    }
}

fn basename(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || "(unknown file)".into(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn history_path(path: &std::path::Path, full_paths: bool) -> String {
    if full_paths {
        path.display().to_string()
    } else {
        basename(path)
    }
}

fn history_reason(reason: Option<&str>, full_paths: bool) -> Option<String> {
    reason
        .filter(|_| full_paths)
        .map(|reason| format!("\nReason: {reason}"))
}

fn partial_explanation(
    action: HotFolderExecutionAction,
    phase: HotFolderExecutionPhase,
    has_outputs: bool,
) -> &'static str {
    match (action, phase, has_outputs) {
        (HotFolderExecutionAction::Move, HotFolderExecutionPhase::SourceRemoval, true) => {
            "The destination was created and the source was retained after removal failed."
        }
        (HotFolderExecutionAction::Copy, _, true) => {
            "A destination output was retained. The input remains available."
        }
        _ => {
            "The operation stopped after a mutation boundary. Inspect the recorded outputs and recovery status."
        }
    }
}

fn receipt_text(receipt: &HotFolderExecutionReceipt, full_paths: bool) -> String {
    let action = match receipt.action {
        HotFolderExecutionAction::RegisteredLauncherAction => "Registered action".into(),
        other => format!("{other:?}"),
    };
    let time = i64::try_from(receipt.started_unix_nanos / 1_000_000_000)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map_or_else(
            || "(time unavailable)".into(),
            |utc| {
                utc.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            },
        );
    let durability = if receipt.durable {
        "Durable terminal receipt"
    } else {
        "Terminal receipt not durable"
    };
    // Free-form errors can include paths. Show the failed phase and observed
    // outputs without disclosing parent directories or external arguments.
    let mut text = format!(
        "{:?} · {action} · {time} · {} ms · {durability}\nRule {} · input {}",
        receipt.status,
        receipt.duration_ms,
        receipt.rule_id.as_str(),
        history_path(&receipt.source_path, full_paths)
    );
    if receipt.status != HotFolderTerminalStatus::Success {
        text.push_str(&format!(" · phase {:?}", receipt.phase));
    }
    if receipt.status == HotFolderTerminalStatus::Partial {
        text.push_str(&format!(
            "\n{}",
            partial_explanation(receipt.action, receipt.phase, !receipt.outputs.is_empty())
        ));
    }
    if let Some(reason) = history_reason(receipt.reason.as_deref(), full_paths) {
        text.push_str(&reason);
    }
    for output in receipt.outputs.iter().take(8) {
        text.push_str(&format!(
            "\nOutput {:?}: {}",
            output.kind,
            history_path(&output.path, full_paths)
        ));
    }
    if let Some(id) = receipt.external_run_id {
        text.push_str(&format!("\nOwned MkMacro run ID {id}"));
    }
    text
}

impl HotFolderView {
    pub(super) fn keep_history(&mut self, receipt: Receipt, cx: &mut Context<Self>) {
        if self.receipt() != receipt || self.pending.is_some() || self.clear_confirmation.is_none()
        {
            return;
        }
        self.clear_confirmation = None;
        self.generation = self.generation.wrapping_add(1);
        self.notice = None;
        cx.notify();
    }

    fn review_history(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx)
            || !self.can_publish(window, cx)
            || window.has_active_dialog(cx)
            || self.pending.is_some()
            || self.editor.is_some()
            || self.preview.is_some()
            || self.delete_confirmation.is_some()
            || self.clear_confirmation.is_some()
            || self
                .report
                .as_ref()
                .and_then(|report| report.terminal_ids.as_ref())
                .is_none()
        {
            return;
        }
        self.focus.focus(window, cx);
        self.generation = self.generation.wrapping_add(1);
        self.clear_confirmation = Some(self.receipt());
        self.notice = None;
        cx.notify();
    }

    fn confirm_clear_history(
        &mut self,
        receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(receipt, window, cx)
            || !self.can_publish(window, cx)
            || window.has_active_dialog(cx)
            || self.pending.is_some()
            || self.clear_confirmation != Some(receipt)
        {
            return;
        }
        let reviewed = self
            .report
            .as_ref()
            .and_then(|report| report.terminal_ids.clone());
        let confirmation = self.clear_confirmation.take();
        self.generation = self.generation.wrapping_add(1);
        self.control(
            ControlKind::ClearHistory,
            |driver| {
                let snapshot = driver
                    .checked_snapshot()
                    .map_err(|_| "Hot Folder owner state is unavailable.")?;
                if !reviewed_history(
                    confirmation,
                    receipt,
                    reviewed.as_deref(),
                    terminal_ids(&snapshot).as_deref(),
                ) {
                    return Err(
                        "History changed or is unavailable. Refresh status and review it again.",
                    );
                }
                driver.clear_history()
            },
            window,
            cx,
        );
        cx.notify();
    }

    pub(super) fn clear_history_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let receipt = self.receipt();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Label::new("Clear all completed operations from history? Recovery and duplicate detection records will be kept.")
                    .id("hf-clear-history-explanation").w_full().whitespace_normal(),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        self.jump.button(Button::new("hf-confirm-clear-history")
                            .small()
                            .label("Clear Terminal History")
                            .disabled(self.clear_confirmation != Some(receipt))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.confirm_clear_history(receipt, window, cx)
                            })), "hf-confirm-clear-history", "Clear Terminal History", self.clear_confirmation == Some(receipt), cx),
                    )
                    .child(
                        self.jump.button(Button::new("hf-keep-history")
                            .small()
                            .label("Keep History")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(receipt, window, cx)
                                    && !window.has_active_dialog(cx)
                                    && !window.has_active_prompt()
                                {
                                    view.keep_history(receipt, cx);
                                }
                            })), "hf-keep-history", "Keep History", true, cx),
                    ),
            )
    }

    pub(super) fn runtime_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let receipt = self.receipt();
        let state = self
            .report
            .as_ref()
            .map_or("Unavailable", |report| report.status.as_str());
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .min_w(px(0.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new(format!("Runtime snapshot · {state}")).id("hf-runtime-state"))
                    .child(
                        self.jump.button(
                            Button::new("hotfolder-refresh-status")
                                .small()
                                .label("Refresh status")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !view.current(receipt, window, cx)
                                        || view.pending.is_some()
                                        || window.has_active_dialog(cx)
                                        || window.has_active_prompt()
                                        || view.editor.is_some()
                                        || view.preview.is_some()
                                        || view.delete_confirmation.is_some()
                                    {
                                        return;
                                    }
                                    let snapshot = view
                                        .runtime
                                        .try_lock()
                                        .ok()
                                        .and_then(|driver| driver.checked_snapshot().ok());
                                    view.report =
                                        snapshot.as_ref().map(RuntimeReport::from_snapshot);
                                    view.jump = Default::default();
                                    cx.notify();
                                })),
                            "hotfolder-refresh-status",
                            "Refresh status",
                            true,
                            cx,
                        ),
                    ),
            );
        if let Some(report) = &self.report {
            panel = panel
                .children(
                    report
                        .details
                        .iter()
                        .cloned()
                        .enumerate()
                        .map(|(index, text)| {
                            directory_label(text).id(format!("hf-runtime-detail-{index}"))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Terminal history").id("hf-history-heading"))
                        .child({
                            let shown = self.show_full_paths;
                            self.jump.button(
                                Button::new("hf-history-full-paths")
                                    .small()
                                    .label("Show full paths and reasons")
                                    .selected(shown)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if view.current(receipt, window, cx)
                                            && view.can_publish(window, cx)
                                            && !window.has_active_dialog(cx)
                                            && view.pending.is_none()
                                            && view.show_full_paths == shown
                                        {
                                            view.show_full_paths = !shown;
                                            view.jump = Default::default();
                                            cx.notify();
                                        }
                                    })),
                                "hf-history-full-paths",
                                "Show full paths and reasons",
                                true,
                                cx,
                            )
                        })
                        .child(
                            self.jump.button(
                                Button::new("hf-clear-history")
                                    .small()
                                    .label("Clear History…")
                                    .disabled(report.terminal_ids.is_none())
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.review_history(receipt, window, cx)
                                    })),
                                "hf-clear-history",
                                "Clear History…",
                                report.terminal_ids.is_some(),
                                cx,
                            ),
                        ),
                )
                .child(
                    div()
                        .id("hotfolder-terminal-history")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .children(
                            (if self.show_full_paths {
                                &report.full_history
                            } else {
                                &report.history
                            })
                            .iter()
                            .cloned()
                            .enumerate()
                            .map(|(index, text)| {
                                div().id(("hotfolder-terminal-row", index)).py_1().child(
                                    directory_label(text).id(format!("hf-history-receipt-{index}")),
                                )
                            }),
                        ),
                );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HotFolderDriverSnapshot, RuntimeReport, basename, history_path, history_reason,
        partial_explanation,
    };
    use multi_launcher::hotfolder::{
        HotFolderExecutionAction, HotFolderExecutionPhase, HotFolderExecutionProgress,
        HotFolderExecutionSnapshot, HotFolderRuntimeSnapshot,
    };

    #[test]
    fn hotfolder_clear_history_requires_current_confirmation_and_terminal_rows() {
        use super::{MountIdentity, Receipt, reviewed_history};
        let receipt = Receipt {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 2,
            },
            generation: 3,
        };
        let ids = Some(&[41u128, 42][..]);
        assert!(reviewed_history(Some(receipt), receipt, ids, ids));
        assert!(!reviewed_history(None, receipt, ids, ids));
        assert!(!reviewed_history(
            Some(receipt),
            Receipt {
                generation: 4,
                ..receipt
            },
            ids,
            ids
        ));
        assert!(!reviewed_history(
            Some(receipt),
            Receipt {
                mount: MountIdentity {
                    generation: 1,
                    session_epoch: 3
                },
                ..receipt
            },
            ids,
            ids
        ));
        assert!(!reviewed_history(
            Some(receipt),
            receipt,
            ids,
            Some(&[41, 43])
        ));
        assert!(!reviewed_history(Some(receipt), receipt, ids, None));
        assert!(!reviewed_history(Some(receipt), receipt, None, None));
    }

    #[test]
    fn hotfolder_clear_history_requires_enabled_execution_and_preserves_recovery_reporting() {
        let mut snapshot = HotFolderDriverSnapshot {
            execution: Some(HotFolderExecutionSnapshot {
                paused: false,
                shutdown: false,
                active: false,
                completed_runs: 2,
                suppressed_duplicates: 1,
                suppressed_outputs: 0,
                global_throttled_until: None,
                tripped_rules: vec![],
                recovery_required: 1,
                receipts: vec![],
                journal_error: None,
            }),
            ..Default::default()
        };
        assert!(
            RuntimeReport::from_snapshot(&snapshot)
                .terminal_ids
                .is_none()
        );
        snapshot.plugin_enabled = true;
        let report = RuntimeReport::from_snapshot(&snapshot);
        assert_eq!(report.terminal_ids, Some(vec![]));
        assert_eq!(report.history, ["No terminal receipts yet."]);
        assert!(
            report
                .details
                .iter()
                .any(|line| line.contains("1 recovery"))
        );
        snapshot.execution.as_mut().unwrap().shutdown = true;
        assert!(
            RuntimeReport::from_snapshot(&snapshot)
                .terminal_ids
                .is_none()
        );
        snapshot.execution = None;
        assert!(
            RuntimeReport::from_snapshot(&snapshot)
                .terminal_ids
                .is_none()
        );
    }

    #[test]
    fn runtime_report_distinguishes_candidate_progress_from_terminal_history() {
        let mut snapshot = HotFolderDriverSnapshot {
            running: true,
            paused: true,
            runtime: Some(HotFolderRuntimeSnapshot {
                active_roots: 2,
                active_rules: 3,
                pending_files: 4,
                ready_candidates: 5,
                ..Default::default()
            }),
            execution_progress: HotFolderExecutionProgress {
                operation_id: Some(77),
                cancellation_requested: true,
            },
            ..Default::default()
        };
        let report = RuntimeReport::from_snapshot(&snapshot);
        assert_eq!(report.status, "Paused");
        assert_eq!(
            report.details[0],
            "Roots 2 · rules 3 · settling 4 · ready 5"
        );
        assert!(report.details[1].contains("#77 · cancellation requested"));
        assert!(report.history[0].contains("available when Hot Folder is enabled"));
        snapshot.execution_progress = Default::default();
        snapshot.execution = Some(HotFolderExecutionSnapshot {
            paused: true,
            shutdown: false,
            active: true,
            completed_runs: 4,
            suppressed_duplicates: 0,
            suppressed_outputs: 0,
            global_throttled_until: None,
            tripped_rules: vec![],
            recovery_required: 2,
            receipts: vec![],
            journal_error: Some("private/directory".into()),
        });
        let report = RuntimeReport::from_snapshot(&snapshot);
        assert!(report.details[1].contains("awaiting terminal receipt"));
        assert!(report.details[2].contains("2 recovery"));
        assert!(report.details[3].contains("journal error"));
        assert!(!report.details.join(" ").contains("private"));
        assert_eq!(report.history, ["No terminal receipts yet."]);
    }

    #[test]
    fn history_basename_never_falls_back_to_the_parent_path() {
        assert_eq!(
            basename(std::path::Path::new("private/folder/input.txt")),
            "input.txt"
        );
        assert_eq!(
            basename(std::path::Path::new("private/..")),
            "(unknown file)"
        );
    }

    #[::core::prelude::v1::test]
    fn history_details_require_opt_in_and_explain_partial_outputs() {
        let path = std::path::Path::new("private/folder/input.txt");
        assert_eq!(history_path(path, false), "input.txt");
        assert_eq!(history_path(path, true), path.display().to_string());
        let reason = Some("failed to remove private/folder/input.txt");
        assert_eq!(history_reason(reason, false), None);
        assert!(
            history_reason(reason, true)
                .unwrap()
                .contains(reason.unwrap())
        );
        assert!(
            partial_explanation(
                HotFolderExecutionAction::Move,
                HotFolderExecutionPhase::SourceRemoval,
                true
            )
            .contains("source was retained")
        );
        assert!(
            partial_explanation(
                HotFolderExecutionAction::Copy,
                HotFolderExecutionPhase::Published,
                true
            )
            .contains("input remains")
        );
        assert!(
            partial_explanation(
                HotFolderExecutionAction::Move,
                HotFolderExecutionPhase::SourceRemoval,
                false
            )
            .contains("recovery")
        );
    }
}
