use super::*;
use multi_launcher::file_search::{
    diagnostics::{FileSearchDiagnostics, format_status_line},
    model::{SearchBackend, SearchDiagnostic},
};

fn missing_ripgrep_fallback(from: SearchBackend, to: SearchBackend) -> bool {
    from == SearchBackend::Ripgrep && to == SearchBackend::Native
}

pub(super) struct DiagnosticsState {
    pub(super) epoch: Arc<AtomicU64>,
    disclosure_focus: FocusHandle,
    copy_focus: FocusHandle,
    command_focus: FocusHandle,
    open: bool,
    status: SearchStatus,
    data: FileSearchDiagnostics,
    message: Option<String>,
    result_limit: usize,
    pub(super) recovery_revision: u64,
    pub(super) recovery_visible: bool,
    pub(super) recovery_dismissed: bool,
    pub(super) recovery_pending: bool,
    locate_focus: FocusHandle,
    dismiss_focus: FocusHandle,
}

impl DiagnosticsState {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            epoch: Arc::new(AtomicU64::new(1)),
            disclosure_focus: cx.focus_handle(),
            copy_focus: cx.focus_handle(),
            command_focus: cx.focus_handle(),
            open: false,
            status: SearchStatus::Pending,
            data: FileSearchDiagnostics::default(),
            message: None,
            result_limit: 0,
            recovery_revision: 0,
            recovery_visible: false,
            recovery_dismissed: false,
            recovery_pending: false,
            locate_focus: cx.focus_handle(),
            dismiss_focus: cx.focus_handle(),
        }
    }

    fn changed(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn reset(&mut self) {
        self.recovery_revision = self.recovery_revision.wrapping_add(1);
        self.recovery_visible = false;
        self.changed();
        self.data.clear();
        self.status = SearchStatus::Pending;
        self.message = None;
    }

    pub(super) fn begin(&mut self, result_limit: usize) {
        self.reset();
        self.result_limit = result_limit;
        self.status = SearchStatus::Running;
    }

    pub(super) fn expanded(&self) -> bool {
        self.open
    }

    pub(super) fn set_message(&mut self, message: String) {
        self.message = Some(message);
    }

    pub(super) fn is_current_open(&self, revision: u64) -> bool {
        self.open && self.epoch.load(Ordering::Acquire) == revision
    }

    pub(super) fn clipboard_text(&self, full_command: bool) -> Option<String> {
        if full_command {
            return self
                .data
                .full_command_text()
                .filter(|text| !text.trim().is_empty());
        }
        safe_diagnostics_copy(&self.data)
    }

    fn truncated(&self) -> bool {
        self.data.filename_result_limit_truncation.is_some()
            || self.data.global_matched_file_truncation.is_some()
    }

    pub(super) fn record(&mut self, event: &SearchEvent, kind: SearchKind) {
        match event {
            SearchEvent::Started { backend, .. } => {
                self.status = SearchStatus::Running;
                self.data.backend = Some(*backend);
            }
            SearchEvent::BackendFallback {
                from, to, reason, ..
            } => {
                if missing_ripgrep_fallback(*from, *to) {
                    self.recovery_revision = self.recovery_revision.wrapping_add(1);
                    self.recovery_visible = !self.recovery_dismissed;
                }
                self.data.backend = Some(*to);
                let warning = if missing_ripgrep_fallback(*from, *to) {
                    "ripgrep was not found. Native content search is being used.".to_owned()
                } else {
                    format!("Search backend fallback: {from:?} \u{2192} {to:?}: {reason}")
                };
                self.message = Some(warning.clone());
                self.data.record(SearchDiagnostic::Warning(format!(
                    "{warning} Reason: {reason}"
                )));
            }
            SearchEvent::Progress { progress, .. }
                if progress.global_truncated && !self.truncated() =>
            {
                let limit = self.result_limit;
                self.data.record(match kind {
                    SearchKind::Filename => SearchDiagnostic::FilenameResultsTruncated { limit },
                    SearchKind::Content => SearchDiagnostic::GlobalMatchedFilesTruncated { limit },
                });
            }
            SearchEvent::Diagnostic { diagnostic, .. } => self.data.record(diagnostic.clone()),
            SearchEvent::Completed { .. } => self.status = SearchStatus::Completed,
            SearchEvent::Cancelled { .. } => self.status = SearchStatus::Cancelled,
            SearchEvent::Failed { error, .. } => {
                self.status = SearchStatus::Failed;
                self.message = Some(error.clone());
            }
            _ => return,
        }
        self.changed();
    }
}

// Backend-provided prose can contain a raw, escaped, or partial search pattern.
fn safe_diagnostics_copy(data: &FileSearchDiagnostics) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(backend) = data.backend {
        lines.push(format!("Backend: {backend:?}"));
    }
    if let Some(details) = &data.backend_execution {
        if let Some(command) = &details.command_without_query {
            lines.push(format!("Command: {command}"));
        }
        lines.push(format!("Started: {:?}", details.started_at));
        lines.push(format!("Ended: {:?}", details.ended_at));
        lines.push(format!("Cancelled: {}", details.cancelled));
    }
    if !data.fallback_warnings.is_empty() {
        lines.push(format!("Warnings: {}", data.fallback_warnings.len()));
    }
    if !data.inaccessible_paths.is_empty() {
        lines.push(format!(
            "Inaccessible count: {}",
            data.inaccessible_paths.len()
        ));
    }
    if !data.per_file_truncations.is_empty() {
        lines.push(format!(
            "Files with truncated content matches: {}",
            data.per_file_truncations.len()
        ));
    }
    if let Some(limit) = data.global_matched_file_truncation {
        lines.push(format!("Matched-file results truncated at {limit}."));
    }
    if let Some(limit) = data.filename_result_limit_truncation {
        lines.push(format!("Filename results truncated at {limit}."));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

impl FileSearchView {
    pub(super) fn render_search_diagnostics(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.diagnostics;
        let palette = appearance::current(cx).palette;
        let color = appearance::to_hsla(match state.status {
            _ if state.truncated() => palette.warning,
            SearchStatus::Pending | SearchStatus::Running => palette.primary_text,
            SearchStatus::Completed => palette.success,
            SearchStatus::Cancelled => palette.warning,
            SearchStatus::Failed => palette.error,
        });
        let count = match self.kind {
            SearchKind::Filename => self.results.len(),
            SearchKind::Content => self.content_files,
        };
        let mount = self.mount_receipt.clone();
        let revision = state.epoch.load(Ordering::Acquire);
        let recovery_revision = state.recovery_revision;
        let recovery_mount = mount.clone();
        let dismiss_mount = mount.clone();
        let locate_focus = state.locate_focus.clone();
        let dismiss_focus = state.dismiss_focus.clone();
        let detail =
            state.open.then(|| {
                let mut controls = div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.0))
                    .pl(px(18.0));
                let visibility_revision = self.root.upgrade().map(|root| {
                    root.read(cx)
                        .root_visibility
                        .request_revision
                        .load(Ordering::Acquire)
                });
                let has_command = state
                    .data
                    .backend_execution
                    .as_ref()
                    .is_some_and(|details| {
                        details
                            .command_for_display
                            .as_ref()
                            .is_some_and(|text| !text.trim().is_empty())
                    });
                for (full, label, id, focus) in [
                    (
                        false,
                        "Copy diagnostics",
                        "file-search-copy-diagnostics",
                        &state.copy_focus,
                    ),
                    (
                        true,
                        "Copy full command (may include query)",
                        "file-search-copy-command",
                        &state.command_focus,
                    ),
                ] {
                    if full && !has_command {
                        continue;
                    }
                    let jump_focus = focus.clone();
                    let focus = focus.clone();
                    let mount = mount.clone();
                    controls = controls.child(
                        self.jump_existing(Button::new(id)
                            .h(px(28.0))
                            .px_2()
                            .tab_stop(true)
                            .track_focus(&focus)
                            .label(label)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(visibility_revision) = visibility_revision {
                                    view.copy_search_diagnostic(
                                        full,
                                        focus.clone(),
                                        mount.clone(),
                                        revision,
                                        visibility_revision,
                                        window,
                                        cx,
                                    );
                                }
                            })), id, label, &jump_focus, true, cx),
                    );
                }
                controls.children(state.data.summary_lines().into_iter().enumerate().map(
                    |(index, line)| Label::new(line).id(("file-search-diagnostic-line", index)),
                ))
            });
        let toggle_label = if state.open {
            "\u{25BE}  Diagnostics"
        } else {
            "\u{25B8}  Diagnostics"
        };
        let toggle_focus = state.disclosure_focus.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .when(!state.open, |panel| panel.flex_row().flex_wrap().items_center())
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .text_color(color)
                    .child(div().size(px(6.0)).rounded_full().bg(color))
                    .child(
                        Label::new(format_status_line(state.status, count, state.truncated()))
                            .id("file-search-status")
                            .text_color(color),
                    ),
            )
            .child(
                self.jump_existing(Self::search_choice("file-search-diagnostics", false, cx)
                    .px(px(3.0))
                    .tab_stop(true)
                    .track_focus(&toggle_focus)
                    .label(toggle_label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.form_gesture_current(&mount, window, cx) {
                            view.diagnostics.open = !view.diagnostics.open;
                            view.diagnostics.changed();
                            cx.notify();
                        }
                    })), "diagnostics", "Diagnostics", &toggle_focus, true, cx),
            )
            .when_some(detail, |pane, detail| pane.child(detail))
            .when(state.recovery_visible, |pane| pane.child(
                div().flex().items_center().gap_2()
                    .child(Label::new("ripgrep (rg) was not found. Configure it for future searches."))
                    .child(self.jump_existing(Button::new("file-search-locate-rg").label("Locate rg.exe")
                        .tab_stop(true).track_focus(&locate_focus).disabled(state.recovery_pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.locate_ripgrep(&recovery_mount, recovery_revision, window, cx);
                        })), "locate-rg", "Locate ripgrep", &locate_focus, !state.recovery_pending, cx))
                    .child(self.jump_existing(Button::new("file-search-dismiss-rg").label("Dismiss")
                        .tab_stop(true).track_focus(&dismiss_focus).disabled(state.recovery_pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.recovery_current(&dismiss_mount, recovery_revision, window, cx) {
                                view.diagnostics.recovery_dismissed = true;
                                view.diagnostics.recovery_visible = false;
                                cx.notify();
                            }
                        })), "dismiss-rg", "Dismiss", &dismiss_focus, !state.recovery_pending, cx))
            ))
            .when_some(state.message.clone(), |pane, message| {
                let color = if state.status == SearchStatus::Failed {
                    palette.error
                } else {
                    palette.warning
                };
                pane.child(
                    Label::new(message)
                        .id("file-search-diagnostic-message")
                        .text_color(appearance::to_hsla(color)),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_search_rg_prompt_only_for_ripgrep_to_native() {
        use multi_launcher::file_search::model::SearchBackend;
        assert!(super::missing_ripgrep_fallback(SearchBackend::Ripgrep, SearchBackend::Native));
        assert!(!super::missing_ripgrep_fallback(SearchBackend::Native, SearchBackend::Ripgrep));
        assert!(!super::missing_ripgrep_fallback(SearchBackend::Native, SearchBackend::Native));
    }

    #[test]
    fn file_search_diagnostics_default_copy_keeps_redacted_command_and_excludes_backend_prose() {
        use multi_launcher::file_search::{
            diagnostics::FileSearchDiagnostics,
            model::{BackendExecutionDetails, SearchBackend, SearchDiagnostic},
        };

        let mut data = FileSearchDiagnostics::default();
        data.record(SearchDiagnostic::BackendExecution(Box::new(
            BackendExecutionDetails {
                backend: SearchBackend::Ripgrep,
                executable_path: None,
                version: None,
                resolution_source: None,
                command_for_display: Some("rg -e 'secret term'".into()),
                command_without_query: Some("rg -e '<query>'".into()),
                search_roots: Vec::new(),
                started_at: std::time::UNIX_EPOCH,
                ended_at: None,
                stderr: Some("backslash-escaped secret".into()),
                fallback_reason: Some("invalid term".into()),
                cancelled: false,
            },
        )));
        data.record(SearchDiagnostic::BackendStderr(
            "regex parse error: term".into(),
        ));
        data.record(SearchDiagnostic::Warning("fallback from secret".into()));
        data.record(SearchDiagnostic::GlobalMatchedFilesTruncated { limit: 2 });

        let text = super::safe_diagnostics_copy(&data).unwrap();
        assert!(text.contains("Command: rg -e '<query>'"));
        assert!(text.contains("Matched-file results truncated at 2."));
        assert!(!text.contains("secret"));
        assert!(!text.contains("term"));
        assert!(
            data.summary_lines()
                .iter()
                .any(|line| line.contains("regex parse error"))
        );
        assert_eq!(
            data.full_command_text().as_deref(),
            Some("rg -e 'secret term'")
        );
    }
}
