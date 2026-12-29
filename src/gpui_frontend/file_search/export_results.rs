//! Checked export of the current File Search projection.
use super::*;
use multi_launcher::{
    common::atomic_file::save_atomic_if,
    file_search::export::{self, ContentExportRow, FilenameExportRow},
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportAction {
    CopyVisible,
    SaveTsv,
    CopySelected,
    CopyPaths,
}

const MENU: [(ExportAction, &str); 4] = [
    (ExportAction::CopyVisible, "Copy visible results"),
    (ExportAction::SaveTsv, "Save visible results as TSV\u{2026}"),
    (ExportAction::CopySelected, "Copy selected result"),
    (ExportAction::CopyPaths, "Copy visible full paths"),
];

#[derive(Clone)]
struct Receipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    epoch: u64,
    search: Option<SearchId>,
    generation: u64,
    kind: SearchKind,
    selected: Option<SelectionReceipt>,
}

pub(super) struct ExportState {
    epoch: Arc<AtomicU64>,
    focus: FocusHandle,
    menu_epoch: Rc<Cell<u64>>,
    pub(super) pending: bool,
    pub(super) feedback: Option<String>,
}

impl ExportState {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            epoch: Arc::new(AtomicU64::new(1)),
            focus,
            menu_epoch: Rc::new(Cell::new(0)),
            pending: false,
            feedback: None,
        }
    }
}

enum Payload {
    Filename(Vec<FilenameExportRow>),
    Content(Vec<ContentExportRow>),
    Selected(String),
}

impl Payload {
    fn render(self, action: ExportAction) -> Result<String, String> {
        match (action, self) {
            (ExportAction::CopySelected, Self::Selected(text)) => Ok(text),
            (ExportAction::CopyVisible, Self::Filename(rows)) => {
                export::non_empty_export(export::all_visible_filename_results(&rows))
            }
            (ExportAction::CopyVisible, Self::Content(rows)) => {
                export::non_empty_export(export::all_visible_content_results(&rows))
            }
            (ExportAction::SaveTsv, Self::Filename(rows)) if !rows.is_empty() => {
                Ok(export::filename_results_tsv(&rows))
            }
            (ExportAction::SaveTsv, Self::Content(rows)) if !rows.is_empty() => {
                Ok(export::content_results_tsv(&rows))
            }
            (ExportAction::CopyPaths, Self::Filename(rows)) => {
                export::visible_full_paths(rows.iter().map(|row| row.path.as_path()))
            }
            (ExportAction::CopyPaths, Self::Content(rows)) => {
                export::visible_full_paths(rows.iter().map(|row| row.path.as_path()))
            }
            _ => Err("There are no visible file-search results to export.".into()),
        }
    }
}

fn content_row(row: &ContentRow, file: &ContentFileResult) -> ContentExportRow {
    ContentExportRow {
        path: row.path.clone(),
        file_name: file.file_name.clone(),
        directory: row
            .path
            .parent()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        line_number: row.found.line_number,
        column: row.found.column,
        line_preview: row.found.line.clone(),
        total_matches_in_file: file.total_matches,
        file_truncated: file.truncated,
    }
}

struct ExportAuthority {
    mount: utility_mount::MountReceipt,
    epoch: Arc<AtomicU64>,
    revision: u64,
    admission: Arc<RestartAdmission>,
    visibility: RootVisibility,
    visibility_revision: u64,
    native: NativeWindow,
    popout: bool,
}

impl ExportAuthority {
    fn current(&self) -> bool {
        self.mount.is_current()
            && self.epoch.load(Ordering::Acquire) == self.revision
            && !self.admission.is_fenced()
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility_revision,
                Some(self.native),
                self.popout,
            )
            && current_foreground_identity() == Some(self.native.identity)
    }
}

fn write_tsv(path: &std::path::Path, text: &str, current: impl Fn() -> bool) -> Result<(), String> {
    if !current() {
        return Err("The File Search results changed before export.".into());
    }
    save_atomic_if(path, text.as_bytes(), current)
        .map_err(|error| format!("Could not save File Search results: {error:#}"))
}

struct MenuExport {
    owner: WeakEntity<FileSearchView>,
    receipt: Receipt,
    action: ExportAction,
    menu_focus: FocusHandle,
    epoch: u64,
    visibility_revision: u64,
}

impl MenuExport {
    fn deliver(self, window: &mut Window, app: &mut App, retries: u8) {
        let wait = self
            .owner
            .update(app, |view, cx| {
                if view.export_state.menu_epoch.get() != self.epoch
                    || view.export_state.pending
                    || !view.export_receipt_current(&self.receipt)
                    || window.window_handle().window_id() != self.receipt.host
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || !view.root.upgrade().is_some_and(|root| {
                        root.read(cx)
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire)
                            == self.visibility_revision
                    })
                {
                    return false;
                }
                let contexts = window.context_stack();
                if context_stack_has_primary(&contexts, "PopupMenu") {
                    return self.menu_focus.contains_focused(window, cx);
                }
                if context_stack_has_primary(&contexts, "Dialog")
                    || context_stack_has_primary(&contexts, "AlertDialog")
                {
                    return false;
                }
                let Some(focus) = window.focused(cx) else {
                    return false;
                };
                if view.focus.is_focused(window) || view.focus.contains_focused(window, cx) {
                    view.run_export(
                        self.receipt.clone(),
                        self.action,
                        focus,
                        self.visibility_revision,
                        window,
                        cx,
                    );
                }
                false
            })
            .unwrap_or(false);
        if wait && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(window, app, retries - 1));
        }
    }
}

impl FileSearchView {
    pub(super) fn invalidate_export_projection(&mut self) {
        self.export_state.epoch.fetch_add(1, Ordering::AcqRel);
        self.export_state.feedback = None;
    }

    fn export_receipt(&self) -> Receipt {
        Receipt {
            mount: self.mount_receipt.clone(),
            host: self.host.window_id(),
            epoch: self.export_state.epoch.load(Ordering::Acquire),
            search: self.active,
            generation: self.generation,
            kind: self.kind,
            selected: self.selected_receipt(self.owner),
        }
    }

    fn export_receipt_current(&self, receipt: &Receipt) -> bool {
        self.open
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount_receipt)
            && receipt.host == self.host.window_id()
            && receipt.generation == self.generation
            && receipt.search == self.active
            && receipt.kind == self.kind
            && receipt.epoch == self.export_state.epoch.load(Ordering::Acquire)
    }

    fn snapshot_export(&self, receipt: &Receipt, action: ExportAction) -> Option<Payload> {
        if !self.export_receipt_current(receipt) {
            return None;
        }
        if action == ExportAction::CopySelected {
            let row = receipt
                .selected
                .as_ref()
                .filter(|row| self.selected_receipt(self.owner).as_ref() == Some(row))?;
            let text = match self.kind {
                SearchKind::Filename => {
                    export::selected_filename_result_path(self.results.get(row.index)?)
                }
                SearchKind::Content => {
                    let result = self.content_rows.get(row.index)?;
                    if Some(&result.key) != row.content_key.as_ref() {
                        return None;
                    }
                    export::selected_content_match_line(&result.found)
                }
            };
            return Some(Payload::Selected(text));
        }
        // Stock exports the full refined projection, independently of the GPUI
        // page currently mounted and without emitting group-heading rows.
        let count = self.refinement.count(self.row_count());
        if count == 0 {
            return None;
        }
        let indices = (0..count).map(|position| self.refinement.original_index(position));
        match self.kind {
            SearchKind::Filename => Some(Payload::Filename(
                indices
                    .map(|index| export::filename_export_row(&self.results[index]))
                    .collect(),
            )),
            SearchKind::Content => {
                let mut start = 0;
                let mut groups = HashMap::new();
                for group in &self.content_groups {
                    if group.count > 0 {
                        groups.insert(start, &group.file);
                    }
                    start += group.count;
                }
                let rows: Option<Vec<_>> = indices
                    .map(|index| {
                        let row = self.content_rows.get(index)?;
                        Some(content_row(row, groups.get(&row.group_start)?))
                    })
                    .collect();
                rows.map(Payload::Content)
            }
        }
    }

    #[inline(never)]
    pub(super) fn render_export_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let receipt = self.export_receipt();
        let has_selected = receipt.selected.is_some();
        let menu_epoch = self.export_state.menu_epoch.clone();
        self.jump_existing(Button::new("file-search-export")
            .label("Export")
            .small()
            .tab_stop(true)
            .track_focus(&self.export_state.focus)
            .disabled(self.rehosting || self.form.picker_pending || self.export_state.pending)
            .dropdown_menu(move |mut menu, _, cx| {
                let epoch = menu_epoch.get().wrapping_add(1);
                menu_epoch.set(epoch);
                let menu_focus = menu.focus_handle(cx);
                let visibility_revision = owner
                    .upgrade()
                    .and_then(|view| view.read(cx).root.upgrade())
                    .map(|root| {
                        root.read(cx)
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire)
                    });
                for (action, label) in MENU {
                    let owner = owner.clone();
                    let receipt = receipt.clone();
                    let menu_focus = menu_focus.clone();
                    let enabled = action != ExportAction::CopySelected || has_selected;
                    menu = menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(
                        move |_, window, app| {
                            let Some(visibility_revision) = visibility_revision else {
                                return;
                            };
                            let action = MenuExport {
                                owner: owner.clone(),
                                receipt: receipt.clone(),
                                action,
                                menu_focus: menu_focus.clone(),
                                epoch,
                                visibility_revision,
                            };
                            window.defer(app, move |window, app| action.deliver(window, app, 2));
                        },
                    ));
                }
                menu
            }), "export", "Export", &self.export_state.focus, !self.export_state.pending, cx)
            .into_any_element()
    }

    fn run_export(
        &mut self,
        receipt: Receipt,
        action: ExportAction,
        focus: FocusHandle,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_state.pending
            || !focus.is_focused(window)
            || !self.owns_focus(window, cx)
            || !self.form_gesture_current(&receipt.mount, window, cx)
        {
            return;
        }
        let Some(payload) = self.snapshot_export(&receipt, action) else {
            if action != ExportAction::CopySelected
                && self.export_receipt_current(&receipt)
                && self.refinement.count(self.row_count()) == 0
            {
                self.export_state.feedback =
                    Some("There are no visible file-search results to export.".into());
                cx.notify();
            }
            return;
        };
        let epoch = (self.export_state.epoch.clone(), receipt.epoch);
        self.start_checked_file_search_payload(
            receipt, action == ExportAction::SaveTsv, focus, visibility_revision,
            epoch, move || payload.render(action), window, cx,
        );
    }

    pub(super) fn copy_search_diagnostic(
        &mut self,
        full: bool,
        focus: FocusHandle,
        mount: utility_mount::MountReceipt,
        revision: u64,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_state.pending
            || !self.diagnostics.is_current_open(revision)
            || !focus.is_focused(window)
            || !self.owns_focus(window, cx)
            || !self.form_gesture_current(&mount, window, cx)
        {
            return;
        }
        let Some(payload) = self.diagnostics.clipboard_text(full) else {
            self.export_state.feedback = Some("There are no file-search diagnostics to copy.".into());
            cx.notify();
            return;
        };
        self.start_checked_file_search_payload(
            self.export_receipt(), false, focus, visibility_revision,
            (self.diagnostics.epoch.clone(), revision), move || Ok(payload), window, cx,
        );
    }

    fn start_checked_file_search_payload(
        &mut self,
        receipt: Receipt,
        save: bool,
        focus: FocusHandle,
        visibility_revision: u64,
        (epoch, revision): (Arc<AtomicU64>, u64),
        render: impl FnOnce() -> Result<String, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(root), Some(native), Some(permit)) =
            (self.root.upgrade(), self.native, self.admission.admit())
        else {
            return;
        };
        let visibility = root.read(cx).root_visibility.clone();
        if visibility.request_revision.load(Ordering::Acquire) != visibility_revision {
            return;
        }
        let authority = ExportAuthority {
            mount: receipt.mount.clone(),
            epoch: epoch.clone(),
            revision,
            admission: self.admission.clone(),
            visibility_revision,
            visibility,
            native,
            popout: self.popout,
        };
        let copy = !save;
        let lease = Arc::new(AtomicBool::new(true));
        if copy {
            let admitted = root.update(cx, |root, cx| {
                if root.clipboard_modify_startup.pending
                    || root
                        .clipboard_modify_view
                        .as_ref()
                        .is_some_and(|view| view.read(cx).blocks_close())
                    || !root
                        .external_launch
                        .begin_auxiliary_effect(lease.clone(), true)
                {
                    return false;
                }
                if let Some(modify) = &root.clipboard_modify_view {
                    modify.update(cx, |view, cx| {
                        view.retire_read_for_effect();
                        cx.notify();
                    });
                }
                true
            });
            if !admitted {
                self.export_state.feedback =
                    Some("Another clipboard action is still active.".into());
                cx.notify();
                return;
            }
        }
        self.export_state.pending = true;
        self.export_state.feedback = None;
        // Clipboard remains bound to focus. Save temporarily yields native
        // focus to its own picker and checks the exact parent on return.
        let copy_guards = copy.then(|| {
            let blur = lease.clone();
            let activation = lease.clone();
            (
                cx.on_blur(&focus, window, move |_, _, _| {
                    blur.store(false, Ordering::Release)
                }),
                cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() {
                        activation.store(false, Ordering::Release);
                    }
                }),
            )
        });
        let picker = (!copy).then(|| {
            let name = match receipt.kind {
                SearchKind::Filename => "filename-results.tsv",
                SearchKind::Content => "content-results.tsv",
            };
            rfd::FileDialog::new()
                .set_parent(&*window)
                .add_filter("TSV", &["tsv"])
                .set_file_name(name)
        });
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && authority.current();
            if !current() {
                return Ok::<Option<String>, String>(None);
            }
            let text = render()?;
            if let Some(picker) = picker {
                if !current() {
                    return Ok(None);
                }
                let Some(destination) = picker.save_file() else {
                    return Ok(None);
                };
                write_tsv(&destination, &text, current)?;
                Ok(Some(format!("Exported to {}", destination.display())))
            } else {
                external_launch::copy_if_current(
                    &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                    &text,
                    &current,
                )?;
                Ok(Some("Copied to clipboard.".into()))
            }
        });
        cx.spawn(async move |view, cx| {
            let _permit = permit;
            let _guards = copy_guards;
            let result = task.await;
            if copy {
                let _ = root.update(cx, |root, cx| {
                    root.external_launch.finish_auxiliary_effect(&lease);
                    if root.launcher_search_error.as_deref()
                        == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT)
                    {
                        root.launcher_search_error = None;
                    }
                    if let Some(view) = &root.clipboard_modify_view {
                        view.update(cx, |view, cx| view.launcher_effect_settled(cx));
                    }
                    if root.restart_status.as_deref() == Some(file_search_preview::WAIT) {
                        root.restart_status = None;
                    }
                    cx.notify();
                });
            }
            let _ = view.update(cx, |view, cx| {
                view.export_state.pending = false;
                if view.open
                    && receipt.mount.is_current()
                    && epoch.load(Ordering::Acquire) == revision
                {
                    match result {
                        Ok(Some(message)) | Err(message) => {
                            view.export_state.feedback = Some(message)
                        }
                        Ok(None) => {}
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{ExportAction, Payload, content_row, write_tsv};
    use super::{FileSearchResultKey, append_content_rows};
    use multi_launcher::file_search::model::{ContentFileResult, ContentMatch};
    use std::{collections::HashMap, path::PathBuf};

    #[test]
    fn file_search_export_serializes_exact_refined_unicode_match_and_group_metadata() {
        let path = PathBuf::from("File Search Export Corpus").join("Parit\u{00e9} alpha.txt");
        let mut found = ContentMatch::new(1, "\u{00c9}lan	needle".into(), 6, 12);
        found.column = Some(7);
        let file = ContentFileResult {
            path: path.clone(),
            file_name: "Parit\u{00e9} alpha.txt".into(),
            modified: None,
            filename_relevance: None,
            arrival_index: 0,
            total_matches: 2,
            matches: vec![found, ContentMatch::new(2, "decoy needle".into(), 6, 12)],
            truncated: false,
        };
        let mut rows = Vec::new();
        let group = append_content_rows(&mut rows, &mut HashMap::new(), file);
        assert!(matches!(
            rows[0].key,
            FileSearchResultKey::Content { occurrence: 0, .. }
        ));
        let refined = content_row(&rows[0], &group.file);
        let text = Payload::Content(vec![refined.clone()])
            .render(ExportAction::SaveTsv)
            .unwrap();
        assert_eq!(text.lines().count(), 2);
        assert_eq!(
            text.lines().nth(1).unwrap(),
            format!("{}	1	8	\u{00c9}lan needle	2	false", path.display())
        );
        let paths = Payload::Content(vec![refined.clone(), refined])
            .render(ExportAction::CopyPaths)
            .unwrap();
        assert_eq!(paths, path.display().to_string());
    }

    #[test]
    fn file_search_export_revocation_preserves_selected_destination() {
        use std::cell::Cell;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("r\u{00e9}sultats.tsv");
        std::fs::write(&path, "previous").unwrap();
        let checks = Cell::new(0);
        let current = || {
            checks.set(checks.get() + 1);
            checks.get() < 2
        };
        assert!(write_tsv(&path, "uncommitted", current).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
