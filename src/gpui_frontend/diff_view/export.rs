//! Save a snapshot of the committed comparison, never the editable drafts.
use super::*;
use multi_launcher::{
    common::atomic_file::save_atomic_if,
    diff::{
        folder_export::{FolderExportFormat as FolderFormat, FolderExportSnapshot},
        model::{FolderCompareState, FolderDisplayFilter},
        text_export::{TextExportFormat as TextFormat, TextExportSnapshot},
    },
};
use std::{cell::Cell, path::Path, rc::Rc, sync::atomic::AtomicBool};

#[derive(Default)]
pub(super) struct State {
    menu_epoch: Rc<Cell<u64>>,
    active: Option<Arc<AtomicBool>>,
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.active.is_some()
    }

    fn owns(&self, token: &Arc<AtomicBool>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, token))
    }

    pub(super) fn retire(&mut self) {
        self.menu_epoch.set(self.menu_epoch.get().wrapping_add(1));
        if let Some(token) = self.active.take() {
            token.store(false, Ordering::Release);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.retire();
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Complete,
    Filtered,
}

#[derive(Clone, Copy)]
enum Action {
    Folder(FolderFormat, Scope),
    Text(TextFormat),
}

const FOLDER: &[(&str, Action)] = &[
    (
        "CSV · Complete model",
        Action::Folder(FolderFormat::Csv, Scope::Complete),
    ),
    (
        "CSV · Current filter",
        Action::Folder(FolderFormat::Csv, Scope::Filtered),
    ),
    (
        "HTML · Complete model",
        Action::Folder(FolderFormat::Html, Scope::Complete),
    ),
    (
        "HTML · Current filter",
        Action::Folder(FolderFormat::Html, Scope::Filtered),
    ),
    (
        "Plain text · Complete model",
        Action::Folder(FolderFormat::PlainText, Scope::Complete),
    ),
    (
        "Plain text · Current filter",
        Action::Folder(FolderFormat::PlainText, Scope::Filtered),
    ),
];
const TEXT: &[(&str, Action)] = &[
    ("Unified diff", Action::Text(TextFormat::UnifiedDiff)),
    ("Summary", Action::Text(TextFormat::PlainTextSummary)),
    (
        "HTML side-by-side",
        Action::Text(TextFormat::HtmlSideBySide),
    ),
];

enum Report {
    Folder(FolderExportSnapshot, FolderFormat),
    Text(TextExportSnapshot, TextFormat),
}

impl Report {
    fn folder(state: &FolderCompareState, format: FolderFormat, scope: Scope) -> Self {
        let snapshot = match scope {
            Scope::Complete => FolderExportSnapshot::complete(&state.model),
            Scope::Filtered => FolderExportSnapshot::filtered(
                &state.model,
                state.display_filter.clone(),
                &state.path_filter,
                state.sort.descending,
            ),
        };
        Self::Folder(snapshot, format)
    }

    fn text(model: &TextViewModel, format: TextFormat) -> Self {
        let name = |path: Option<&Path>, fallback: &str| {
            path.map_or_else(|| fallback.to_owned(), |p| p.to_string_lossy().into_owned())
        };
        Self::Text(
            TextExportSnapshot::text(
                name(model.left_path.as_deref(), "left"),
                name(model.right_path.as_deref(), "right"),
                model.left.source(),
                model.right.source(),
            ),
            format,
        )
    }

    fn destination(&self) -> (&'static str, &'static str) {
        match self {
            Self::Folder(_, format) => (
                "folder-comparison",
                match format {
                    FolderFormat::Csv => "csv",
                    FolderFormat::Html => "html",
                    FolderFormat::PlainText => "txt",
                },
            ),
            Self::Text(_, format) => (
                "comparison",
                match format {
                    TextFormat::UnifiedDiff => "diff",
                    TextFormat::PlainTextSummary => "txt",
                    TextFormat::HtmlSideBySide => "html",
                },
            ),
        }
    }

    fn save(self, path: Option<&Path>, current: impl Fn() -> bool) -> Result<(), String> {
        let Some(path) = path else { return Ok(()) };
        if !current() {
            return Err("Diff export is no longer active.".into());
        }
        let contents = match self {
            Self::Text(snapshot, format) => snapshot.render(format),
            Self::Folder(snapshot, format) => snapshot.render(format),
        };
        save_atomic_if(path, contents.as_bytes(), current)
            .map_err(|error| format!("Could not export {}: {error:#}", path.display()))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Text([u64; 4]),
    Folder(u64, u64, FolderDisplayFilter, String, bool),
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    mount: MountIdentity,
    host: WindowId,
    id: u64,
    source: Source,
}

struct Selection {
    owner: WeakEntity<DiffView>,
    target: Target,
    action: Action,
    menu_focus: FocusHandle,
    epoch: u64,
    visibility_revision: u64,
}

impl Selection {
    // A kit menu may still own focus during its click callback. Only wait for
    // that particular menu to dismiss, never another menu or dialog.
    fn deliver(self, window: &mut Window, app: &mut App, retries: u8) {
        let wait = self
            .owner
            .update(app, |view, cx| {
                if view.export.menu_epoch.get() != self.epoch
                    || window.window_handle().window_id() != self.target.host
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || view.export_target().as_ref() != Some(&self.target)
                {
                    return false;
                }
                if context_stack_has_primary(&window.context_stack(), "PopupMenu") {
                    return self.menu_focus.contains_focused(window, cx);
                }
                view.start_export(&self, window, cx);
                false
            })
            .unwrap_or(false);
        if wait && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(window, app, retries - 1));
        }
    }
}

impl DiffView {
    fn export_target(&self) -> Option<Target> {
        let id = self.current_view_id();
        let source = match &self.workspace.current_view.view {
            DomainView::TextCompare(_) => {
                let result = self.comparisons.get(&id)?.model.comparison.as_ref()?;
                Source::Text([
                    result.left_source_id,
                    result.right_source_id,
                    result.left_revision,
                    result.right_revision,
                ])
            }
            DomainView::FolderCompare(state) => Source::Folder(
                self.folders.get(&id)?.generation,
                state.model.revision,
                state.display_filter.clone(),
                state.path_filter.clone(),
                state.sort.descending,
            ),
            DomainView::Start | DomainView::BinaryCompare(_) => return None,
        };
        Some(Target {
            mount: self.mount,
            host: self.host,
            id,
            source,
        })
    }

    pub(super) fn render_export(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let target = self.export_target()?;
        let actions = match target.source {
            Source::Text(_) => TEXT,
            Source::Folder(..) => FOLDER,
        };
        let owner = cx.weak_entity();
        let menu_epoch = self.export.menu_epoch.clone();
        let visibility = self.root.upgrade()?.read(cx).root_visibility.clone();
        Some(
            div()
                .flex()
                .child(
                    Button::new("diff-export")
                        .label(if self.export.pending() {
                            "Exporting…"
                        } else {
                            "Export…"
                        })
                        .small()
                        .tab_stop(true)
                        .disabled(self.action_blocked(cx) || self.folder_rules.is_some())
                        .dropdown_menu(move |mut menu, _, cx| {
                            let epoch = menu_epoch.get().wrapping_add(1);
                            menu_epoch.set(epoch);
                            let menu_focus = menu.focus_handle(cx);
                            let visibility_revision =
                                visibility.request_revision.load(Ordering::Acquire);
                            for &(label, action) in actions {
                                let owner = owner.clone();
                                let target = target.clone();
                                let menu_focus = menu_focus.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, app| {
                                        let selection = Selection {
                                            owner: owner.clone(),
                                            target: target.clone(),
                                            action,
                                            menu_focus: menu_focus.clone(),
                                            epoch,
                                            visibility_revision,
                                        };
                                        window.defer(app, move |window, app| {
                                            selection.deliver(window, app, 2)
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                )
                .into_any_element(),
        )
    }

    fn start_export(&mut self, selection: &Selection, window: &mut Window, cx: &mut Context<Self>) {
        if self.action_blocked(cx)
            || self.folder_rules.is_some()
            || !self.callback_current(selection.target.mount, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let owner = cx.entity_id();
        if !root
            .diff_view
            .as_ref()
            .is_some_and(|v| v.entity_id() == owner)
        {
            return;
        }
        let visibility = root.root_visibility.clone();
        let visibility_revision = selection.visibility_revision;
        if visibility.request_revision.load(Ordering::Acquire) != visibility_revision {
            return;
        }
        let admission = root.restart_admission.clone();
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else {
            self.error = Some("Activate Diff before exporting.".into());
            cx.notify();
            return;
        };
        if Some(native) != self.native || current_foreground_identity() != Some(native.identity) {
            return;
        }
        let Some(permit) = admission.admit() else {
            return;
        };
        let target = selection.target.clone();
        let report = match (&self.workspace.current_view.view, selection.action) {
            (DomainView::FolderCompare(state), Action::Folder(format, scope)) => {
                Report::folder(state, format, scope)
            }
            (DomainView::TextCompare(_), Action::Text(format)) => {
                let Some(comparison) = self.comparisons.get(&target.id) else {
                    return;
                };
                Report::text(&comparison.model, format)
            }
            _ => return,
        };
        let (stem, extension) = report.destination();
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter(extension, &[extension])
            .set_file_name(format!("{stem}.{extension}"));
        let token = Arc::new(AtomicBool::new(true));
        self.export.active = Some(token.clone());
        self.error = None;
        let host = window.window_handle();
        let weak = cx.weak_entity();
        let receipt = self.receipt.clone();
        let popout = self.popout;
        let worker_token = token.clone();
        let worker_admission = admission.clone();
        let current = move || {
            worker_token.load(Ordering::Acquire)
                && receipt.is_current()
                && !worker_admission.is_fenced()
                && json_utility::native_host_current(
                    &visibility,
                    visibility_revision,
                    Some(native),
                    popout,
                )
                && current_foreground_identity() == Some(native.identity)
        };
        let task = cx.background_executor().spawn(async move {
            let path = if current() { picker.save_file() } else { None };
            (path, current)
        });
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let (path, current) = task.await;
            let Some(view) = weak.upgrade() else { return };
            // The native picker temporarily deactivates the GPUI window. Its
            // activation notification may still be queued when the dialog
            // returns, so check the actual active owner and foreground HWND.
            let authorized = path.is_some()
                && update_kit_window_content(host, &view, cx, |view, window, cx| {
                    view.export.owns(&token)
                        && view.export_target().as_ref() == Some(&target)
                        && view.is_mounted_in(window.window_handle().window_id(), popout)
                        && !view.rehosting
                        && !window.has_active_prompt()
                        && !window.has_active_dialog(cx)
                        && !view.running.get()
                        && view.folder_rules.is_none()
                        && view.native == Some(native)
                        && checked_active_dialog_owner(window).ok().flatten() == Some(native)
                        && current()
                        && view.root.upgrade().is_some_and(|root| {
                            let root = root.read(cx);
                            Arc::ptr_eq(&admission, &root.restart_admission)
                                && root
                                    .diff_view
                                    .as_ref()
                                    .is_some_and(|v| v.entity_id() == owner)
                                && if popout {
                                    root.diff_host.popup.as_ref().is_some_and(|p| {
                                        p.window.window_id() == target.host
                                            && p.native == Some(native)
                                    })
                                } else {
                                    root.floating_workspace.is_mounted(KEY, target.mount)
                                        && root.floating_workspace_host_is_current()
                                        && root.external_owner_is_current(
                                            window.focused(cx).as_ref(),
                                            window,
                                            cx,
                                        )
                                }
                        })
                })
                .unwrap_or(false);
            let result = if authorized {
                cx.background_executor()
                    .spawn(async move { report.save(path.as_deref(), current) })
                    .await
            } else if path.is_some() {
                Err("Diff export cancelled because the active comparison or window changed.".into())
            } else {
                Ok(())
            };
            let _ = weak.update(cx, |view, cx| {
                if view.export.owns(&token) {
                    view.export.retire();
                    if view.receipt.is_current()
                        && view.export_target().as_ref() == Some(&target)
                        && let Err(error) = result
                    {
                        view.error = Some(error);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diff::folder_compare::{FolderEntry, FolderStatus};

    #[::core::prelude::v1::test]
    fn text_snapshot_preserves_committed_names_and_content_in_all_formats() {
        let mut model = TextViewModel::new_memory(
            "before\n".into(),
            "after\n".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        model.left_path = Some("stored.txt".into());
        for &(label, action) in TEXT {
            let Action::Text(format) = action else {
                panic!("{label}")
            };
            let report = Report::text(&model, format);
            assert_eq!(report.destination().0, "comparison");
            let Report::Text(snapshot, _) = report else {
                unreachable!()
            };
            assert_eq!(
                snapshot,
                TextExportSnapshot::text("stored.txt", "right", "before\n", "after\n")
            );
            assert!(!snapshot.render(format).is_empty());
        }
        let report = Report::text(&model, TextFormat::UnifiedDiff);
        model.left_path = None;
        drop(model);
        let Report::Text(snapshot, _) = report else {
            unreachable!()
        };
        assert!(
            snapshot
                .render(TextFormat::UnifiedDiff)
                .contains("--- stored.txt")
        );
    }

    #[::core::prelude::v1::test]
    fn complete_and_filtered_folder_reports_freeze_distinct_orders() {
        let mut state = FolderCompareState::default();
        for (path, status) in [
            ("dir/a", FolderStatus::LeftOnly),
            ("dir/b", FolderStatus::Identical),
            ("dir/c", FolderStatus::LeftOnly),
            ("other", FolderStatus::LeftOnly),
        ] {
            state.model.entries.insert(
                path.into(),
                FolderEntry {
                    relative_path: path.into(),
                    left: None,
                    right: None,
                    metadata_status: status,
                    effective_status: status,
                    content_checked: false,
                },
            );
        }
        state.display_filter = FolderDisplayFilter::LeftOnly;
        state.path_filter = "DIR".into();
        state.sort.descending = true;
        let reports = FOLDER
            .iter()
            .map(|&(_, action)| {
                let Action::Folder(format, scope) = action else {
                    unreachable!()
                };
                (scope, Report::folder(&state, format, scope))
            })
            .collect::<Vec<_>>();
        state.model.entries.clear();
        for (scope, report) in reports {
            assert_eq!(report.destination().0, "folder-comparison");
            let Report::Folder(snapshot, format) = report else {
                unreachable!()
            };
            let names = snapshot
                .rows
                .iter()
                .map(|row| row.relative_path.as_str())
                .collect::<Vec<_>>();
            match scope {
                Scope::Complete => assert_eq!(names, ["dir/a", "dir/b", "dir/c", "other"]),
                Scope::Filtered => assert_eq!(names, ["dir/c", "dir/a"]),
            }
            assert!(!snapshot.render(format).is_empty());
        }
    }

    #[::core::prelude::v1::test]
    fn retiring_a_picker_revokes_only_that_attempt() {
        let mut state = State::default();
        let first = Arc::new(AtomicBool::new(true));
        state.active = Some(first.clone());
        assert!(state.pending() && state.owns(&first));
        state.retire();
        assert!(!state.pending() && !first.load(Ordering::Acquire));
        let second = Arc::new(AtomicBool::new(true));
        state.active = Some(second.clone());
        assert!(!state.owns(&first) && state.owns(&second));
        drop(state);
        assert!(!second.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn cancellation_and_stale_authority_never_replace_the_destination() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("comparison.diff");
        std::fs::write(&path, "original").unwrap();
        let report = || {
            Report::Text(
                TextExportSnapshot::text("left", "right", "before\n", "after\n"),
                TextFormat::UnifiedDiff,
            )
        };
        report().save(None, || panic!("cancelled")).unwrap();
        assert!(report().save(Some(&path), || false).is_err());
        let active = Cell::new(true);
        assert!(
            report()
                .save(Some(&path), || active.replace(false))
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        report().save(Some(&path), || true).unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("+after"));
    }
}
