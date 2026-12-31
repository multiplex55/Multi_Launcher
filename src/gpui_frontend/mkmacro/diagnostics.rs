use super::*;
use multi_launcher::mkmacro::{
    DiagnosticScope, DiagnosticSeverity, MkDiagnostic, MonitorValidation, ValidationContext, analyze_document,
    RecordingInsertError, RecordingInsertHistory, RecordingPlan, RecordingTarget,
    StepInstanceGenerations, monitor_descriptors, validate_document_with_context,
};
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

const DIAGNOSTICS_HEADER_HEIGHT: f32 = 24.;
const DIAGNOSTICS_ROW_HEIGHT: f32 = 22.;
const DIAGNOSTICS_NOTICE_HEIGHT: f32 = 18.;

fn diagnostics_min_height(expanded: bool, notice: bool) -> f32 {
    DIAGNOSTICS_HEADER_HEIGHT
        + (if expanded { DIAGNOSTICS_ROW_HEIGHT } else { 0. })
        + (if notice { DIAGNOSTICS_NOTICE_HEIGHT } else { 0. })
}

/// Owns the authoring document and invalidates its analysis whenever a caller
/// acquires mutable access. Read-only UI work does not scan or hash the draft.
#[derive(Default)]
pub(super) struct Draft {
    document: MkMacroDocument,
    revision: Arc<()>,
    step_generations: StepInstanceGenerations,
    recording_insert_history: RecordingInsertHistory,
}

impl Draft {
    pub(super) fn revision(&self) -> &Arc<()> {
        &self.revision
    }

    pub(super) fn replace(&mut self, document: MkMacroDocument) {
        self.step_generations
            .reconcile(&MkMacroDocument::default());
        self.recording_insert_history = RecordingInsertHistory::default();
        self.document = document;
        self.revision = Arc::new(());
        self.step_generations.reconcile(&self.document);
    }

    /// Replaces the working document while preserving generations for rows
    /// that survive the replacement. Use this for structural transactions
    /// applied to a checked candidate and for store canonicalization after Save.
    pub(super) fn replace_preserving_step_instances(&mut self, document: MkMacroDocument) {
        self.document = document;
        self.revision = Arc::new(());
        self.step_generations.reconcile(&self.document);
    }

    pub(super) fn reconcile_step_instances(&mut self) {
        self.step_generations.reconcile(&self.document);
    }

    #[cfg(test)]
    pub(super) fn step_generation(&self, macro_id: u64, step_id: u64) -> Option<u64> {
        self.step_generations.generation(macro_id, step_id)
    }

    pub(super) fn macro_generation(&self, macro_id: u64) -> Option<u64> {
        self.step_generations.macro_generation(macro_id)
    }

    pub(super) fn recording_target(
        &self,
        macro_id: u64,
        anchor_step_id: Option<u64>,
    ) -> Option<RecordingTarget> {
        let target = RecordingTarget {
            macro_id,
            macro_generation: self.macro_generation(macro_id),
            insertion_anchor_step_id: anchor_step_id,
            insertion_anchor_generation: anchor_step_id
                .and_then(|step_id| self.step_generations.generation(macro_id, step_id)),
        };
        self.recording_target_status(target).ok().map(|()| target)
    }

    pub(super) fn recording_target_choices(&self) -> Vec<(u64, u64, String)> {
        let mut occurrences = std::collections::HashMap::new();
        for item in &self.document.macros {
            *occurrences.entry(item.id).or_insert(0usize) += 1;
        }
        self.document
            .macros
            .iter()
            .filter(|item| occurrences.get(&item.id) == Some(&1))
            .filter_map(|item| {
                self.macro_generation(item.id)
                    .map(|generation| (item.id, generation, item.name.clone()))
            })
            .collect()
    }

    pub(super) fn recording_target_status(
        &self,
        target: RecordingTarget,
    ) -> Result<(), RecordingInsertError> {
        multi_launcher::mkmacro::validate_recording_target(
            &self.document,
            target,
            &self.step_generations,
        )?;
        if target.insertion_anchor_step_id.is_some()
            && target.insertion_anchor_generation.is_none()
        {
            return Err(RecordingInsertError::MissingOrReusedAnchor);
        }
        Ok(())
    }

    pub(super) fn recording_preview_document(
        &self,
        target: RecordingTarget,
        plan: &RecordingPlan,
    ) -> Result<MkMacroDocument, RecordingInsertError> {
        multi_launcher::mkmacro::recording_review_preview_document(
            &self.document,
            target,
            plan,
            &self.step_generations,
        )
    }

    pub(super) fn apply_recording_plan(
        &mut self,
        target: RecordingTarget,
        plan: &RecordingPlan,
    ) -> Result<Vec<u64>, RecordingInsertError> {
        self.recording_target_status(target)?;
        let inserted = self.recording_insert_history.apply(
            &mut self.document,
            target,
            plan,
            &self.step_generations,
        )?;
        self.revision = Arc::new(());
        self.step_generations.reconcile(&self.document);
        Ok(inserted)
    }

    pub(super) fn recording_insert_can_undo(&self) -> bool {
        self.recording_insert_history
            .can_undo(&self.document, &self.step_generations)
    }

    pub(super) fn recording_insert_can_redo(&self) -> bool {
        self.recording_insert_history
            .can_redo(&self.document, &self.step_generations)
    }

    pub(super) fn undo_recording_insert(&mut self) -> Result<(), RecordingInsertError> {
        self.recording_insert_history
            .undo(&mut self.document, &self.step_generations)?;
        self.revision = Arc::new(());
        self.step_generations.reconcile(&self.document);
        Ok(())
    }

    pub(super) fn redo_recording_insert(&mut self) -> Result<(), RecordingInsertError> {
        self.recording_insert_history
            .redo(&mut self.document, &self.step_generations)?;
        self.revision = Arc::new(());
        self.step_generations.reconcile(&self.document);
        Ok(())
    }
}

impl Deref for Draft {
    type Target = MkMacroDocument;

    fn deref(&self) -> &Self::Target {
        &self.document
    }
}

impl DerefMut for Draft {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.revision = Arc::new(());
        &mut self.document
    }
}

struct Entry {
    diagnostic: MkDiagnostic,
    summary: String,
    tooltip: String,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    pending: Option<Arc<()>>,
    result: Option<ResultSet>,
    environment: Option<Arc<Environment>>,
    refresh: Option<RefreshRequest>,
    refreshing: bool,
    expanded: bool,
    opening: Arc<()>,
    scroll: gpui_kit::UniformListScrollHandle,
}

#[derive(Clone)]
struct ResultSet {
    revision: Arc<()>,
    rows: Arc<[Entry]>,
    environment_pending: bool,
}

struct Environment {
    document: MkMacroDocument,
    findings: Vec<MkDiagnostic>,
}

struct MarkerEnvironmentCheck {
    result: ResultSet,
    environment: Arc<Environment>,
    root_failure: Option<String>,
}

impl Environment {
    fn check(document: MkMacroDocument, store: &MkMacroStore, semantic: &[MkDiagnostic]) -> Self {
        let monitors = monitor_descriptors();
        let findings = validate_document_with_context(
            &document,
            ValidationContext {
                asset_root: Some(&store.asset_root()),
                monitors: match &monitors {
                    Ok(monitors) => MonitorValidation::Available(monitors),
                    Err(_) => MonitorValidation::EnumerationFailed,
                },
            },
        )
        .into_iter()
        .filter(|finding| !semantic.contains(finding))
        .collect();
        Self { document, findings }
    }

    fn visible_in<'a>(
        &'a self,
        document: &'a MkMacroDocument,
    ) -> impl Iterator<Item = MkDiagnostic> + 'a {
        let exact = self.document == *document;
        self.findings
            .iter()
            .filter(move |finding| {
                exact || same_diagnostic_source(&self.document, document, finding)
            })
            .cloned()
    }
}

fn same_diagnostic_source(
    old: &MkMacroDocument,
    current: &MkMacroDocument,
    finding: &MkDiagnostic,
) -> bool {
    let Some((old_macro, old_step)) = resolve_source(old, finding.macro_id, finding.step_id) else {
        return false;
    };
    let Some((macro_index, step_index)) =
        resolve_source(current, finding.macro_id, finding.step_id)
    else {
        return false;
    };
    match (old_step, step_index) {
        (Some(a), Some(b)) => {
            old.macros[old_macro].steps[a].action == current.macros[macro_index].steps[b].action
        }
        (None, None) => old.macros[old_macro] == current.macros[macro_index],
        _ => false,
    }
}

struct RefreshRequest {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    revision: Arc<()>,
    store: Arc<MkMacroStore>,
    draft: MkMacroDocument,
}

impl RefreshRequest {
    fn owned_by(&self, view: &Manager) -> bool {
        view.mounted(self.host, view.popout)
            && !view.rehosting
            && self.mount.matches(&view.mount)
            && Arc::ptr_eq(&self.revision, &view.draft.revision)
            && view
                .store
                .as_ref()
                .is_some_and(|store| Arc::ptr_eq(store, &self.store))
    }
}

impl ResultSet {
    #[cfg(test)]
    fn analyze(document: MkMacroDocument, revision: Arc<()>) -> Self {
        let semantic = analyze_document(&document).diagnostics;
        Self::assemble(&document, revision, semantic, None)
    }

    fn assemble(
        document: &MkMacroDocument,
        revision: Arc<()>,
        mut findings: Vec<MkDiagnostic>,
        environment: Option<&Environment>,
    ) -> Self {
        let environment_pending = environment.is_some_and(|checked| checked.document != *document);
        if let Some(environment) = environment {
            for finding in environment.visible_in(document) {
                if !findings.contains(&finding) {
                    findings.push(finding);
                }
            }
        }
        let names: BTreeMap<_, _> = document
            .macros
            .iter()
            .map(|item| (item.id, &item.name))
            .collect();
        let rows = findings
            .into_iter()
            .map(|diagnostic| {
                let severity = match diagnostic.severity {
                    DiagnosticSeverity::Fatal => "Error",
                    DiagnosticSeverity::Warning => "Warning",
                };
                let owner = names
                    .get(&diagnostic.macro_id)
                    .map_or("Document", |name| name.as_str());
                let summary = format!("{severity} · {owner}: {}", diagnostic.message);
                let tooltip = format!("{}\nCode: {}", diagnostic.message, diagnostic.code);
                Entry {
                    diagnostic,
                    summary,
                    tooltip,
                }
            })
            .collect();
        Self {
            revision,
            rows,
            environment_pending,
        }
    }

    fn current(&self, draft: &Draft) -> bool {
        Arc::ptr_eq(&self.revision, &draft.revision)
    }
}

fn check_marker_environment(
    document: MkMacroDocument,
    revision: Arc<()>,
    store: &MkMacroStore,
    root_macro_id: u64,
) -> MarkerEnvironmentCheck {
    let analysis = analyze_document(&document);
    let environment = Arc::new(Environment::check(
        document.clone(),
        store,
        &analysis.diagnostics,
    ));
    let mut root_findings = analysis.diagnostics.clone();
    for finding in environment.visible_in(&document) {
        if !root_findings.contains(&finding) {
            root_findings.push(finding);
        }
    }
    let root_failure = analysis
        .graph
        .root_diagnostics(root_macro_id, &root_findings)
        .into_iter()
        .find(|finding| finding.severity == DiagnosticSeverity::Fatal)
        .map(|finding| finding.message.clone());
    let result = ResultSet::assemble(
        &document,
        revision,
        analysis.diagnostics,
        Some(&environment),
    );
    MarkerEnvironmentCheck {
        result,
        environment,
        root_failure,
    }
}

#[derive(Default)]
pub(super) struct InlineDiagnostics<'a> {
    result: Option<&'a ResultSet>,
    macro_rows: Vec<&'a Entry>,
    step_rows: BTreeMap<u64, Vec<&'a Entry>>,
}

fn inline_severity(severity: DiagnosticSeverity, cx: &App) -> (&'static str, gpui::Hsla) {
    let palette = appearance::current(cx).palette;
    match severity {
        DiagnosticSeverity::Fatal => ("Error", appearance::to_hsla(palette.error)),
        DiagnosticSeverity::Warning => ("Warning", appearance::to_hsla(palette.warning)),
    }
}

impl<'a> InlineDiagnostics<'a> {
    fn from_result(result: Option<&'a ResultSet>, draft: &Draft, macro_id: u64) -> Self {
        let mut inline = Self::default();
        let Some(result) = result.filter(|result| result.current(draft)) else {
            return inline;
        };
        inline.result = Some(result);
        for entry in result.rows.iter() {
            let finding = &entry.diagnostic;
            if finding.scope != DiagnosticScope::Macro || finding.macro_id != macro_id {
                continue;
            }
            if let Some(step_id) = finding.step_id {
                inline.step_rows.entry(step_id).or_default().push(entry);
            } else {
                inline.macro_rows.push(entry);
            }
        }
        inline
    }

    pub(super) fn step_badge(
        &self,
        view: &Manager,
        step_id: u64,
        cx: &mut Context<Manager>,
    ) -> Option<AnyElement> {
        let rows = self.step_rows.get(&step_id)?;
        let first = rows.iter().find(|row| row.diagnostic.severity == DiagnosticSeverity::Fatal)
            .unwrap_or(&rows[0]);
        let (label, color) = inline_severity(first.diagnostic.severity, cx);
        let findings = rows.iter().map(|row| row.tooltip.as_str()).collect::<Vec<_>>().join("\n\n");
        let tooltip = format!("{label}\n{findings}");
        let preferred_width = if first.diagnostic.severity == DiagnosticSeverity::Fatal { 34. } else { 52. };
        let receipt = InlineBadgeReceipt {
            macro_id: first.diagnostic.macro_id,
            step_id,
            mount: view.mount.clone(),
            table_epoch: view.step_table_epoch.clone(),
            result: self.result?.clone(),
        };
        let disabled = !view.authoring_unblocked(cx)
            || view.preserves_numeric_text(cx)
            || view.pending_playback_value(cx);
        Some(div()
            .id("mkmacro-step-diagnostic")
            .flex()
            .items_center()
            .w(px(preferred_width))
            .min_w(px(9.))
            .overflow_hidden()
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("mkmacro-step-diagnostic-label")
                    .ghost()
                    .small()
                    .w_full()
                    .h(px(20.))
                    .px(px(0.))
                    .accessibility_label(label)
                    .tab_stop(!disabled)
                    .disabled(disabled)
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let shape = |text: SharedString, window: &mut Window| {
                                    let run = gpui::TextRun {
                                        len: text.len(),
                                        font: window.text_style().font(),
                                        color,
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    };
                                    window.text_system().shape_line(text, px(13.), &[run], None)
                                };
                                let line = shape(label.into(), window);
                                if line.width() <= bounds.size.width {
                                    line
                                } else {
                                    shape("!".into(), window)
                                }
                            },
                            |bounds, line, window, cx| {
                                let _ = line.paint(
                                    bounds.origin, bounds.size.height, gpui::TextAlign::Left,
                                    None, window, cx,
                                );
                            },
                        )
                        .w_full()
                        .h(px(20.)),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.reveal_inline_diagnostic(&receipt, window, cx);
                    })),
            )
            .into_any_element())
    }

    pub(super) fn macro_notices(&self, cx: &App) -> Option<AnyElement> {
        (!self.macro_rows.is_empty()).then(|| {
            div().id("mkmacro-macro-diagnostic-notices")
                .w_full()
                .min_h(px(0.))
                .max_h(px(44.))
                .overflow_y_scroll()
                .child(div().flex().flex_col().w_full().children(
                    self.macro_rows.iter().enumerate().map(|(index, entry)| {
                        let (label, color) = inline_severity(entry.diagnostic.severity, cx);
                        let tooltip = entry.tooltip.clone();
                        div()
                            .id(("mkmacro-macro-diagnostic", index as u64))
                            .w_full()
                            .tooltip(move |_, cx| {
                                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
                            })
                            .child(Label::new(format!("{label} · {}", entry.diagnostic.message))
                                .id("mkmacro-macro-diagnostic-label")
                                .text_size(px(13.)).text_color(color)
                                .w_full().min_w(px(0.)).truncate())
                    }),
                ))
                .into_any_element()
        })
    }
}

impl Manager {
    pub(super) fn inline_diagnostics(&self, macro_id: u64) -> InlineDiagnostics<'_> {
        InlineDiagnostics::from_result(self.diagnostics.result.as_ref(), &self.draft, macro_id)
    }
}

struct InlineBadgeReceipt {
    macro_id: u64,
    step_id: u64,
    mount: utility_mount::MountReceipt,
    table_epoch: Arc<()>,
    result: ResultSet,
}

impl Manager {
    fn reveal_inline_diagnostic(
        &mut self,
        receipt: &InlineBadgeReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected != Some(receipt.macro_id)
            || !Arc::ptr_eq(&receipt.table_epoch, &self.step_table_epoch)
            || !self.live(&receipt.mount, window)
            || self.field_host != window.window_handle().window_id()
            || !self.authoring_unblocked(cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
            || !receipt.result.current(&self.draft)
            || !self.diagnostics.result.as_ref().is_some_and(|current| {
                Arc::ptr_eq(&current.rows, &receipt.result.rows)
            })
        {
            return;
        }
        let Some((macro_index, Some(step_index))) =
            resolve_source(&self.draft, receipt.macro_id, Some(receipt.step_id))
        else {
            return;
        };
        let steps = &self.draft.macros[macro_index].steps;
        if !self.step_folds.project(receipt.macro_id, steps, step_fields::flat_step_rows(steps))
            .iter().any(|projection| projection.source_index == step_index)
        {
            return;
        }
        self.reveal_diagnostic_row((receipt.macro_id, receipt.step_id), window, cx);
        cx.notify();
    }
}

fn resolve_source(
    document: &MkMacroDocument,
    macro_id: u64,
    step_id: Option<u64>,
) -> Option<(usize, Option<usize>)> {
    let mut owners = document
        .macros
        .iter()
        .enumerate()
        .filter(|(_, item)| item.id == macro_id && macro_id != 0);
    let (macro_index, item) = owners.next()?;
    if owners.next().is_some() {
        return None;
    }
    let Some(step_id) = step_id else {
        return Some((macro_index, None));
    };
    let mut steps = item
        .steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step.id == step_id && step_id != 0);
    let (step_index, _) = steps.next()?;
    steps
        .next()
        .is_none()
        .then_some((macro_index, Some(step_index)))
}

impl Manager {
    pub(super) fn launch_marker_preflight(
        &mut self,
        mut request: super::playback::MarkerPreflight,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self
            .store
            .as_ref()
            .filter(|store| Arc::ptr_eq(store, &request.store))
            .cloned()
        else {
            self.abandon_marker_preflight(&request.operation, &request.diagnostics_operation, cx);
            return;
        };
        request.diagnostics_operation = Arc::new(());
        self.diagnostics.refresh = None;
        self.diagnostics.pending = Some(request.diagnostics_operation.clone());
        self.diagnostics.refreshing = true;
        let draft = self.draft.clone();
        let revision = self.draft.revision().clone();
        let root_macro_id = request.macro_id;
        let host = request.host;
        let operation = request.operation.clone();
        let diagnostics_operation = request.diagnostics_operation.clone();
        cx.spawn(async move |manager, cx| {
            let checked = cx
                .background_executor()
                .spawn(async move {
                    check_marker_environment(draft, revision, &store, root_macro_id)
                })
                .await;
            let Some(entity) = manager.upgrade() else {
                return;
            };
            let completion = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                let diagnostic_current = view
                    .diagnostics
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &diagnostics_operation));
                if !diagnostic_current || !request.source_current(view, window, cx) {
                    view.abandon_marker_preflight(
                        &operation,
                        &diagnostics_operation,
                        cx,
                    );
                    return;
                }
                view.diagnostics.pending = None;
                view.diagnostics.refreshing = false;
                view.diagnostics.environment = Some(checked.environment);
                view.diagnostics.result = Some(checked.result);
                request.root_failure = checked.root_failure;
                view.continue_marker_preflight(request, window, cx);
            });
            if completion.is_err() {
                let _ = entity.update(cx, |view, cx| {
                    view.abandon_marker_preflight(
                        &operation,
                        &diagnostics_operation,
                        cx,
                    );
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn abandon_marker_preflight(
        &mut self,
        operation: &Arc<()>,
        diagnostics_operation: &Arc<()>,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, operation))
        {
            self.pending = None;
        }
        if self
            .diagnostics
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, diagnostics_operation))
        {
            self.diagnostics.pending = None;
            self.diagnostics.refreshing = false;
        }
        cx.notify();
    }

    pub(super) fn can_refresh_environment(&self, cx: &App) -> bool {
        self.authoring_unblocked(cx)
            && self.store.is_some()
            && self.diagnostics.refresh.is_none()
            && !self.diagnostics.refreshing
    }

    fn environment_request(&self) -> Option<RefreshRequest> {
        Some(RefreshRequest {
            mount: self.mount.clone(),
            host: self.host.window_id(),
            revision: self.draft.revision.clone(),
            store: self.store.as_ref()?.clone(),
            draft: self.draft.clone(),
        })
    }

    pub(super) fn request_environment_refresh(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_refresh_environment(cx)
            || !self.live(&self.mount, window)
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return;
        }
        self.diagnostics.refresh = self.environment_request();
        self.refresh_diagnostics(cx);
        cx.notify();
    }

    pub(super) fn refresh_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.baseline.is_none() || self.rehosting || self.diagnostics.pending.is_some() {
            return;
        }
        let refresh = self
            .diagnostics
            .refresh
            .take()
            .filter(|request| request.owned_by(self));
        // Like stock, the first check on open captures the current environment.
        let refresh = refresh.or_else(|| {
            self.diagnostics
                .environment
                .is_none()
                .then(|| self.environment_request())
                .flatten()
        });
        if refresh.is_none()
            && self
                .diagnostics
                .result
                .as_ref()
                .is_some_and(|result| result.current(&self.draft))
        {
            return;
        }
        let mount = self.mount.clone();
        let host = self.host.window_id();
        let previous_environment = self.diagnostics.environment.clone();
        let (draft, revision, store) = match refresh {
            Some(request) => (request.draft, request.revision, Some(request.store)),
            None => (self.draft.clone(), self.draft.revision.clone(), None),
        };
        let checked_store = store.clone();
        let token = Arc::new(());
        self.diagnostics.refreshing = store.is_some();
        self.diagnostics.pending = Some(token.clone());
        cx.spawn(async move |manager, cx| {
            let (result, fresh_environment) = cx
                .background_executor()
                .spawn(async move {
                    let semantic = analyze_document(&draft).diagnostics;
                    match store {
                        Some(store) => {
                            let environment =
                                Arc::new(Environment::check(draft, &store, &semantic));
                            let result = ResultSet::assemble(
                                &environment.document,
                                revision,
                                semantic,
                                Some(&environment),
                            );
                            (result, Some(environment))
                        }
                        None => (
                            ResultSet::assemble(
                                &draft,
                                revision,
                                semantic,
                                previous_environment.as_deref(),
                            ),
                            None,
                        ),
                    }
                })
                .await;
            let _ = manager.update(cx, |view, cx| {
                if !view
                    .diagnostics
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &token))
                {
                    return;
                }
                view.diagnostics.pending = None;
                view.diagnostics.refreshing = false;
                if view.mounted(host, view.popout)
                    && !view.rehosting
                    && mount.matches(&view.mount)
                    && result.current(&view.draft)
                    && checked_store.is_none_or(|checked| {
                        view.store
                            .as_ref()
                            .is_some_and(|store| Arc::ptr_eq(store, &checked))
                    })
                {
                    if let Some(environment) = fresh_environment {
                        view.diagnostics.environment = Some(environment);
                    }
                    view.diagnostics.result = Some(result);
                }
                // Coalesce intervening edits and any queued Refresh checks into
                // the next render's one immutable request.
                if view.open {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn navigate_diagnostic(
        &mut self,
        index: usize,
        issued: &ResultSet,
        opening: &Arc<()>,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.diagnostics.expanded
            || !Arc::ptr_eq(opening, &self.diagnostics.opening)
            || !self.live(mount, window)
            || self.field_host != window.window_handle().window_id()
            || !self.authoring_unblocked(cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
            || !issued.current(&self.draft)
            || !self
                .diagnostics
                .result
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(&current.rows, &issued.rows))
        {
            return;
        }
        let Some(entry) = issued.rows.get(index) else {
            return;
        };
        let macro_id = entry.diagnostic.macro_id;
        let step_id = entry.diagnostic.step_id;
        let Some((macro_index, step_index)) = resolve_source(&self.draft, macro_id, step_id) else {
            return;
        };
        if self.selected != Some(macro_id) {
            if self
                .selected()
                .is_some_and(|item| item.description != self.description.read(cx).value().as_str())
            {
                // Preserve the current text and wait for diagnostics for that draft.
                self.sync_description_draft(cx);
                cx.notify();
                return;
            }
            self.select(Some(macro_id), window, cx);
        }
        if let (Some(step_id), Some(step_index)) = (step_id, step_index) {
            self.step_folds.expand_ancestors(
                macro_id,
                &self.draft.macros[macro_index].steps,
                step_index,
            );
            self.reveal_diagnostic_row((macro_id, step_id), window, cx);
            cx.notify();
        }
    }

    pub(super) fn recorder_shortcut_conflict(&self) -> Option<&str> {
        let result = self.diagnostics.result.as_ref().filter(|result| result.current(&self.draft))?;
        result.rows.iter()
            .find(|entry| entry.diagnostic.code == "duplicate_recorder_control_hotkey")
            .map(|entry| entry.diagnostic.message.as_str())
    }

    pub(super) fn diagnostics_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let result = self.diagnostics.result.as_ref()?;
        let notice = (result.current(&self.draft) && result.environment_pending).then(|| {
            div().h(px(DIAGNOSTICS_NOTICE_HEIGHT)).flex_shrink_0().child(
                Label::new("External image and monitor checks need refresh.")
                .id("mkmacro-environment-pending")
                .text_size(px(13.))
                .text_color(appearance::to_hsla(
                    appearance::current(cx).palette.primary_text,
                ))
            )
        });
        if result.rows.is_empty() {
            return notice.map(IntoElement::into_any_element);
        }
        let expanded = self.diagnostics.expanded;
        let has_notice = notice.is_some();
        let title = format!("Diagnostics ({})", result.rows.len());
        let mount = self.mount.clone();
        let header_mount = mount.clone();
        let enabled = self.authoring_unblocked(cx) && result.current(&self.draft);
        let palette = appearance::current(cx).palette;
        let error = appearance::to_hsla(palette.error);
        let warning = appearance::to_hsla(palette.warning);
        let mut panel = div()
            .id("mkmacro-diagnostics")
            .flex()
            .flex_col()
            .min_h(px(diagnostics_min_height(expanded, has_notice)))
            .w_full()
            .child(
                Button::new("mkmacro-diagnostics-toggle")
                    .small()
                    .ghost()
                    .self_start()
                    .h(px(DIAGNOSTICS_HEADER_HEIGHT))
                    .flex_shrink_0()
                    .px(px(4.))
                    .label(format!("{} {title}", if expanded { "▼" } else { "▶" }))
                    .accessibility_label(title)
                    .tab_stop(true)
                    .disabled(!self.authoring_unblocked(cx))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.live(&header_mount, window)
                            && view.authoring_unblocked(cx)
                            && !window.has_active_dialog(cx)
                            && !window.has_active_prompt()
                            && view.diagnostics.expanded == expanded
                        {
                            view.diagnostics.expanded = !expanded;
                            view.diagnostics.opening = Arc::new(());
                            cx.notify();
                        }
                    })),
            );
        if expanded {
            let result = result.clone();
            let count = result.rows.len();
            let owner = cx.weak_entity();
            let opening = self.diagnostics.opening.clone();
            let list =
                gpui_kit::uniform_list("mkmacro-diagnostics-rows", count, move |range, _, _| {
                    range
                        .filter_map(|index| {
                            let entry = result.rows.get(index)?;
                            let tooltip = entry.tooltip.clone();
                            let owner = owner.clone();
                            let issued = result.clone();
                            let handler_mount = mount.clone();
                            let opening = opening.clone();
                            let color = match entry.diagnostic.severity {
                                DiagnosticSeverity::Fatal => error,
                                DiagnosticSeverity::Warning => warning,
                            };
                            Some(
                                div()
                                    .id(("mkmacro-diagnostic-row", index as u64))
                                    .h(px(DIAGNOSTICS_ROW_HEIGHT))
                                    .w_full()
                                    .min_w(px(0.))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                tooltip.clone(),
                                            )
                                        })
                                        .into()
                                    })
                                    .child(
                                        Button::new("mkmacro-diagnostic-source")
                                            .ghost()
                                            .small()
                                            .h(px(DIAGNOSTICS_ROW_HEIGHT))
                                            .w_full()
                                            .min_w(px(0.))
                                            .justify_start()
                                            .px(px(4.))
                                            .disabled(!enabled || entry.diagnostic.macro_id == 0)
                                            .accessibility_label(entry.summary.clone())
                                            .child(
                                                Label::new(entry.summary.clone())
                                                    .id("mkmacro-diagnostic-caption")
                                                    .text_size(px(13.))
                                                    .text_color(color)
                                                    .w_full()
                                                    .min_w(px(0.))
                                                    .truncate(),
                                            )
                                            .on_click(move |_, window, app| {
                                                let _ = owner.update(app, |view, cx| {
                                                    view.navigate_diagnostic(
                                                        index,
                                                        &issued,
                                                        &opening,
                                                        &handler_mount,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.diagnostics.scroll)
                .min_h(px(DIAGNOSTICS_ROW_HEIGHT))
                .h(px((count as f32 * DIAGNOSTICS_ROW_HEIGHT).min(150.)))
                .w_full();
            panel = panel.child(
                div()
                    .id("mkmacro-diagnostics-scroll")
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h(px(DIAGNOSTICS_ROW_HEIGHT))
                    .w_full()
                    .child(list)
                    .vertical_scrollbar(&self.diagnostics.scroll),
            );
        }
        Some(panel.children(notice).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn diagnostics_reserves_a_row_and_notice_when_expanded() {
        assert_eq!(diagnostics_min_height(false, false), 24.);
        assert_eq!(diagnostics_min_height(true, false), 46.);
        assert_eq!(diagnostics_min_height(false, true), 42.);
        assert_eq!(diagnostics_min_height(true, true), 64.);
    }

    fn recording_document() -> (MkMacroDocument, u64) {
        let mut document = MkMacroDocument::default();
        let macro_id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document,
            None,
        )
        .unwrap();
        let item = document
            .macros
            .iter_mut()
            .find(|item| item.id == macro_id)
            .unwrap();
        item.steps.push(MkStep {
            id: 41,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload {
                fixed_ms: 250,
                ..Default::default()
            }),
        });
        (document, macro_id)
    }

    fn delay_recording_plan() -> RecordingPlan {
        use multi_launcher::mkmacro::{
            PlannedStep, RecordingProvenance, RecordingSourceSpan, ReviewStepId,
        };

        RecordingPlan {
            steps: vec![PlannedStep {
                review_id: ReviewStepId(1),
                source: RecordingSourceSpan { first: 0, last: 0 },
                association_source: 0,
                provenance: RecordingProvenance::Literal,
                action: MkAction::Delay(MkDelayPayload {
                    fixed_ms: 400,
                    ..Default::default()
                }),
                enabled: true,
                breakpoint: false,
                delay_after_ms: 0,
                repeat: 1,
                on_error: Default::default(),
                metadata: Default::default(),
            }],
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_inline_diagnostics_use_exact_macro_step_and_current_revision() {
        let mut draft = Draft::default();
        let entry = |scope, macro_id, step_id, severity| Entry {
            diagnostic: MkDiagnostic {
                scope,
                macro_id,
                step_id,
                severity,
                code: "test",
                message: "witness".into(),
                target_macro_id: None,
                cycle_path: Vec::new(),
            },
            summary: String::new(),
            tooltip: "witness\nCode: test".into(),
        };
        let result = ResultSet {
            revision: draft.revision.clone(),
            rows: vec![
                entry(
                    DiagnosticScope::Macro,
                    7,
                    Some(31),
                    DiagnosticSeverity::Warning,
                ),
                entry(DiagnosticScope::Macro, 7, None, DiagnosticSeverity::Fatal),
                entry(
                    DiagnosticScope::Macro,
                    9,
                    Some(31),
                    DiagnosticSeverity::Fatal,
                ),
                entry(
                    DiagnosticScope::Document,
                    7,
                    None,
                    DiagnosticSeverity::Fatal,
                ),
            ]
            .into(),
            environment_pending: false,
        };
        let visible = InlineDiagnostics::from_result(Some(&result), &draft, 7);
        assert_eq!(visible.macro_rows.len(), 1);
        assert_eq!(
            visible.macro_rows[0].diagnostic.severity,
            DiagnosticSeverity::Fatal
        );
        assert_eq!(visible.step_rows.len(), 1);
        let step = &visible.step_rows[&31];
        assert_eq!(step.len(), 1);
        assert_eq!(step[0].diagnostic.severity, DiagnosticSeverity::Warning);
        assert!(visible.step_rows.get(&32).is_none());
        draft.replace(MkMacroDocument::default());
        let stale = InlineDiagnostics::from_result(Some(&result), &draft, 7);
        assert!(stale.macro_rows.is_empty() && stale.step_rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn recording_draft_apply_undo_redo_and_full_replacement_keep_anchor_lifetimes_exact() {
        let (document, macro_id) = recording_document();
        let mut draft = Draft::default();
        draft.replace(document.clone());
        let captured_generation = draft.step_generation(macro_id, 41).unwrap();
        let target = RecordingTarget {
            macro_id,
            macro_generation: draft.macro_generation(macro_id),
            insertion_anchor_step_id: Some(41),
            insertion_anchor_generation: Some(captured_generation),
        };
        assert_eq!(draft.recording_target_status(target), Ok(()));
        assert_eq!(
            draft.recording_target_status(RecordingTarget {
                insertion_anchor_generation: None,
                ..target
            }),
            Err(RecordingInsertError::MissingOrReusedAnchor)
        );

        let inserted = draft
            .apply_recording_plan(target, &delay_recording_plan())
            .unwrap();
        assert_eq!(draft.macros[0].steps.len(), 2);
        assert_eq!(draft.macros[0].steps[0].id, 41);
        assert!(draft.recording_insert_can_undo());
        assert_eq!(document.macros[0].steps.len(), 1);

        draft.undo_recording_insert().unwrap();
        assert_eq!(draft.macros[0].steps.len(), 1);
        assert!(draft.recording_insert_can_redo());
        draft.redo_recording_insert().unwrap();
        assert_eq!(draft.macros[0].steps[1].id, inserted[0]);
        assert!(draft.recording_insert_can_undo());

        let surviving_generation = draft.step_generation(macro_id, 41).unwrap();
        let canonical_document: MkMacroDocument = (&*draft).clone();
        draft.replace_preserving_step_instances(canonical_document);
        assert_eq!(draft.step_generation(macro_id, 41), Some(surviving_generation));
        assert!(draft.recording_insert_can_undo());

        draft.replace(document);
        let replacement_generation = draft.step_generation(macro_id, 41).unwrap();
        assert_ne!(replacement_generation, captured_generation);
        assert_ne!(draft.macro_generation(macro_id), target.macro_generation);
        assert!(!draft.recording_insert_can_undo());
        // A full replacement retires the macro instance as well as its rows,
        // so the shared macro identity error takes precedence over the stale anchor.
        assert_eq!(
            draft.recording_target_status(target),
            Err(RecordingInsertError::MissingTargetMacro)
        );
    }

    #[::core::prelude::v1::test]
    fn recording_target_captures_current_macro_and_anchor_generations() {
        let (document, macro_id) = recording_document();
        let mut draft = Draft::default();
        draft.replace(document);

        let target = draft.recording_target(macro_id, Some(41)).unwrap();
        assert_eq!(target.macro_generation, draft.macro_generation(macro_id));
        assert_eq!(target.insertion_anchor_step_id, Some(41));
        assert_eq!(target.insertion_anchor_generation, draft.step_generation(macro_id, 41));
        assert_eq!(draft.recording_target_status(target), Ok(()));
        assert!(draft.recording_target(macro_id, Some(u64::MAX)).is_none());
    }

    #[::core::prelude::v1::test]
    fn recording_draft_reconciles_deleted_and_reused_step_ids_between_edits() {
        let (document, macro_id) = recording_document();
        let mut draft = Draft::default();
        draft.replace(document);
        let captured_generation = draft.step_generation(macro_id, 41).unwrap();
        let target = RecordingTarget {
            macro_id,
            macro_generation: draft.macro_generation(macro_id),
            insertion_anchor_step_id: Some(41),
            insertion_anchor_generation: Some(captured_generation),
        };

        let mut without_anchor: MkMacroDocument = (&*draft).clone();
        without_anchor.macros[0].steps.clear();
        draft.replace_preserving_step_instances(without_anchor);
        assert_eq!(draft.step_generation(macro_id, 41), None);

        let mut reused: MkMacroDocument = (&*draft).clone();
        reused.macros[0].steps.push(MkStep {
            id: 41,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload {
                fixed_ms: 250,
                ..Default::default()
            }),
        });
        draft.replace_preserving_step_instances(reused);

        assert_ne!(draft.step_generation(macro_id, 41), Some(captured_generation));
        assert_eq!(
            draft.recording_target_status(target),
            Err(RecordingInsertError::MissingOrReusedAnchor)
        );
    }

    #[::core::prelude::v1::test]
    fn recording_draft_rejects_deleted_and_recreated_macro_instances() {
        let (document, macro_id) = recording_document();
        let mut draft = Draft::default();
        draft.replace(document.clone());
        let captured_generation = draft.macro_generation(macro_id).unwrap();
        let captured_target = RecordingTarget {
            macro_id,
            macro_generation: Some(captured_generation),
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        };
        assert_eq!(draft.recording_target_status(captured_target), Ok(()));

        draft.replace_preserving_step_instances(MkMacroDocument::default());
        draft.replace_preserving_step_instances(document);
        let replacement_generation = draft.macro_generation(macro_id).unwrap();
        assert_ne!(replacement_generation, captured_generation);
        assert_eq!(
            draft.recording_target_status(captured_target),
            Err(RecordingInsertError::MissingTargetMacro)
        );

        let retargeted = RecordingTarget {
            macro_generation: Some(replacement_generation),
            ..captured_target
        };
        assert_eq!(draft.recording_target_status(retargeted), Ok(()));
        assert_eq!(
            draft.recording_target_choices(),
            vec![(macro_id, replacement_generation, "New Macro".to_owned())]
        );
    }

    #[::core::prelude::v1::test]
    fn recording_preview_uses_the_current_draft_generation_without_mutating_it() {
        let (document, macro_id) = recording_document();
        let mut draft = Draft::default();
        draft.replace(document.clone());
        let target = RecordingTarget {
            macro_id,
            macro_generation: draft.macro_generation(macro_id),
            insertion_anchor_step_id: Some(999),
            insertion_anchor_generation: Some(1),
        };

        let preview = draft
            .recording_preview_document(target, &delay_recording_plan())
            .expect("preview should use the captured live macro without requiring an insertion anchor");

        assert_eq!(draft.document, document);
        assert_eq!(preview.macros[0].steps.len(), 1);
        assert!(preview.macros[0].enabled);

        draft.replace(document.clone());
        assert_eq!(
            draft.recording_preview_document(target, &delay_recording_plan()),
            Err(RecordingInsertError::MissingTargetMacro)
        );
        assert_eq!(draft.document, document);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_environment_refresh_rechecks_real_assets_and_retires_changed_sources() {
        use multi_launcher::mkmacro::{MkImagePayload, MkImageRef, MkWaitOptions};
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let macro_id = add_macro(&mut document).unwrap();
        document.macros[0].steps.push(MkStep {
            id: 47,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            metadata: Default::default(),
            on_error: Default::default(),
            action: MkAction::ImageFind(MkImagePayload {
                image: MkImageRef::from_filename("witness.png"),
                wait: MkWaitOptions {
                    timeout_ms: 500,
                    poll_interval_ms: 20,
                },
                region: Default::default(),
                tolerance: 0,
                alpha: Default::default(),
                return_point: Default::default(),
                not_found_policy: Default::default(),
                outputs: Default::default(),
            }),
        });
        let semantic = analyze_document(&document).diagnostics;
        assert!(
            !semantic
                .iter()
                .any(|finding| finding.code == "reference_image_missing")
        );
        let checked = Environment::check(document.clone(), &store, &semantic);
        assert!(checked.findings.iter().any(|finding| {
            finding.macro_id == macro_id
                && finding.step_id == Some(47)
                && finding.code == "reference_image_missing"
        }));

        let mut renamed = document.clone();
        renamed.macros[0].name = "Renamed".into();
        let merged = ResultSet::assemble(&renamed, Arc::new(()), semantic.clone(), Some(&checked));
        assert!(merged.environment_pending);
        assert!(
            merged
                .rows
                .iter()
                .any(|row| row.diagnostic.code == "reference_image_missing")
        );
        renamed.macros[0].steps[0].action = MkAction::Delay(Default::default());
        assert!(
            !checked
                .visible_in(&renamed)
                .any(|finding| finding.code == "reference_image_missing")
        );

        std::fs::create_dir_all(store.asset_root()).unwrap();
        image::RgbaImage::new(1, 1)
            .save(store.asset_root().join("witness.png"))
            .unwrap();
        let refreshed = Environment::check(document, &store, &semantic);
        assert!(
            !refreshed
                .findings
                .iter()
                .any(|finding| finding.code == "reference_image_missing")
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_diagnostics_analyze_undeployed_draft_and_resolve_exact_step() {
        let mut document = MkMacroDocument::default();
        let id = add_macro(&mut document).unwrap();
        document.macros[0].steps.push(MkStep {
            id: 47,
            enabled: true,
            breakpoint: false,
            repeat: 0,
            delay_after_ms: 0,
            metadata: Default::default(),
            on_error: Default::default(),
            action: MkAction::Delay(Default::default()),
        });
        let result = ResultSet::analyze(document.clone(), Arc::new(()));
        assert!(result.rows.iter().any(|row| {
            row.diagnostic.macro_id == id
                && row.diagnostic.step_id == Some(47)
                && row.tooltip.contains(row.diagnostic.code)
        }));
        assert_eq!(resolve_source(&document, id, Some(47)), Some((0, Some(0))));
        let copy = document.macros[0].steps[0].clone();
        document.macros[0].steps.push(copy);
        assert_eq!(resolve_source(&document, id, Some(47)), None);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_diagnostics_reject_old_revisions_and_ambiguous_sources() {
        let mut draft = Draft::default();
        let result = ResultSet::analyze(draft.clone(), draft.revision.clone());
        assert!(result.current(&draft));
        let _read = draft.macros.len();
        assert!(result.current(&draft));
        draft.replace(
            serde_json::from_value(serde_json::json!({
                "macros": [
                    { "id": 11, "name": "First", "steps": [] },
                    { "id": 22, "name": "Second", "steps": [] }
                ]
            }))
            .unwrap(),
        );
        assert!(!result.current(&draft));
        assert_eq!(resolve_source(&draft, 22, None), Some((1, None)));
        assert_eq!(resolve_source(&draft, 22, Some(50)), None);
        let result = ResultSet::analyze(draft.clone(), draft.revision.clone());
        draft.macros[0].id = 22;
        assert!(!result.current(&draft));
        assert_eq!(resolve_source(&draft, 22, None), None);
        assert_eq!(resolve_source(&draft, 0, None), None);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_marker_preflight_scopes_fatal_findings_to_enabled_root_closure() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let root = add_macro(&mut document).unwrap();
        let unrelated = add_macro(&mut document).unwrap();
        document
            .macros
            .iter_mut()
            .find(|item| item.id == unrelated)
            .unwrap()
            .playback
            .speed_percent = 0;
        let call = MkStep {
            id: 81,
            enabled: false,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            metadata: Default::default(),
            on_error: Default::default(),
            action: multi_launcher::mkmacro::MkAction::CallMacro(
                multi_launcher::mkmacro::MkCallMacroPayload {
                    macro_id: unrelated,
                    ..Default::default()
                },
            ),
        };
        document
            .macros
            .iter_mut()
            .find(|item| item.id == root)
            .unwrap()
            .steps
            .push(call.clone());

        let disabled = check_marker_environment(document.clone(), Arc::new(()), &store, root);
        assert!(disabled.root_failure.is_none());
        assert!(disabled.result.rows.iter().any(|row| {
            row.diagnostic.macro_id == unrelated && row.diagnostic.code == "invalid_speed"
        }));

        document.macros[0].steps[0].enabled = true;
        let enabled = check_marker_environment(document, Arc::new(()), &store, root);
        assert!(enabled
            .root_failure
            .as_deref()
            .is_some_and(|reason| reason.contains("speed")));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_marker_preflight_includes_fresh_environment_fatal_findings() {
        use multi_launcher::mkmacro::{MkImagePayload, MkImageRef, MkWaitOptions};

        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let root = add_macro(&mut document).unwrap();
        document.macros[0].steps.push(MkStep {
            id: 91,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            metadata: Default::default(),
            on_error: Default::default(),
            action: multi_launcher::mkmacro::MkAction::ImageFind(MkImagePayload {
                image: MkImageRef::from_filename("missing-marker-preflight.png"),
                wait: MkWaitOptions {
                    timeout_ms: 500,
                    poll_interval_ms: 20,
                },
                region: Default::default(),
                tolerance: 0,
                alpha: Default::default(),
                return_point: Default::default(),
                not_found_policy: Default::default(),
                outputs: Default::default(),
            }),
        });

        let checked = check_marker_environment(document, Arc::new(()), &store, root);
        assert!(checked
            .root_failure
            .as_deref()
            .is_some_and(|message| message.contains("missing-marker-preflight.png")));
        assert!(checked.result.rows.iter().any(|row| {
            row.diagnostic.macro_id == root
                && row.diagnostic.step_id == Some(91)
                && row.diagnostic.code == "reference_image_missing"
        }));
    }
}
