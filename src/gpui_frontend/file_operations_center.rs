//! Attached File Operations Center. Only the shared read-only Duplicate planner is available.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    file_operations::ScanCancellation,
    file_transfer::{
        EntryKind, ReviewState, SourceObservation, TransferAction, TransferDraft, TransferReview,
        inspect_source, inspect_source_tree, recheck_source_metadata, review_transfer,
    },
    plugin::Plugin,
    plugins::file_operations::FileOperationsPlugin,
};
use std::path::PathBuf;
pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::FileOperationsCenter;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.,
    height: 320.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 800.,
    height: 650.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::Dialog(DialogCommand::FileOperationsCenter))
    ) && search_providers::search_routed(
        [&FileOperationsPlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == "file_operations" && current == *action)
}

fn review_duplicate(path: &PathBuf, cancel: &ScanCancellation) -> Result<TransferReview, String> {
    // Reject folders before requesting a tree. A replacement during observation
    // must not silently turn this single-file review into a different proposal.
    let expected = inspect_source(path, cancel).map_err(|err| err.to_string())?;
    if expected.metadata().kind != EntryKind::File {
        return Err("Choose a single file for Duplicate review.".into());
    }
    let tree =
        inspect_source_tree(std::slice::from_ref(path), cancel).map_err(|err| err.to_string())?;
    if !matches!(tree.entries(), [entry] if matches!(entry.observation(), SourceObservation::Ready(current) if current == &expected))
    {
        return Err("The selected file changed. Review the selection again.".into());
    }
    let review = review_transfer(
        Arc::new(tree),
        TransferDraft {
            action: TransferAction::Duplicate,
            verify: false,
        },
        cancel,
    )
    .map_err(|err| err.to_string())?;
    recheck_source_metadata(&expected, cancel).map_err(|err| err.to_string())?;
    Ok(review)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ticket {
    mount: MountIdentity,
    revision: u64,
}

#[derive(Default)]
struct Draft {
    revision: u64,
    source: Option<PathBuf>,
    picker: Option<Arc<AtomicBool>>,
    pending: Option<ScanCancellation>,
    review: Option<TransferReview>,
    notice: Option<String>,
}

impl Draft {
    fn ticket(&self, mount: MountIdentity) -> Ticket {
        Ticket {
            mount,
            revision: self.revision,
        }
    }
    fn invalidate(&mut self) {
        if let Some(lease) = self.picker.take() {
            lease.store(false, Ordering::Release);
        }
        if let Some(cancel) = self.pending.take() {
            cancel.cancel();
        }
        self.review = None;
        self.notice = None;
        self.revision = self.revision.wrapping_add(1);
    }
    fn select(&mut self, source: PathBuf) {
        self.invalidate();
        self.source = Some(source);
    }
    fn finish_picker(&mut self, lease: &Arc<AtomicBool>, current: bool, selected: Option<PathBuf>) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, lease))
        {
            return;
        }
        self.picker = None;
        if current && let Some(source) = selected {
            self.select(source);
        }
    }
    fn begin_review(
        &mut self,
        mount: MountIdentity,
    ) -> Option<(Ticket, PathBuf, ScanCancellation)> {
        if self.pending.is_some() || self.picker.is_some() {
            return None;
        }
        let path = self.source.clone()?;
        self.invalidate();
        let cancel = ScanCancellation::new();
        self.pending = Some(cancel.clone());
        Some((self.ticket(mount), path, cancel))
    }
    fn finish_review(
        &mut self,
        mount: MountIdentity,
        ticket: Ticket,
        path: &PathBuf,
        result: Result<TransferReview, String>,
    ) {
        if ticket != self.ticket(mount)
            || self.source.as_ref() != Some(path)
            || self.pending.take().is_none()
        {
            return;
        }
        match result {
            Ok(review) => self.review = Some(review),
            Err(error) => self.notice = Some(error),
        }
    }
}

pub(super) struct FileOperationsCenterView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    draft: Draft,
}

impl FileOperationsCenterView {
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn current(&self, ticket: Ticket, cx: &App) -> bool {
        self.open
            && !self.admission.is_fenced()
            && ticket == self.draft.ticket(self.mount)
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .floating_workspace
                    .is_mounted(KEY, ticket.mount)
            })
    }

    fn choose(&mut self, ticket: Ticket, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) || self.draft.picker.is_some() || self.draft.pending.is_some()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let host = window.window_handle();
        if !root.floating_workspace.is_mounted(KEY, self.mount)
            || root
                .root_window
                .is_none_or(|w| w.window_id() != host.window_id())
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|n| Some(*n) == root.native_window)
        else {
            self.draft.notice = Some("Activate the launcher before choosing a file.".into());
            cx.notify();
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let active = Arc::new(AtomicBool::new(true));
        self.draft.picker = Some(active.clone());
        let lease = active.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if !lease.load(Ordering::Acquire)
                || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    false,
                )
            {
                return None;
            }
            picker.pick_file()
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let path = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                let current = view.current(ticket, cx)
                    && window.window_handle().window_id() == host.window_id()
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        false,
                    )
                    && view
                        .root
                        .upgrade()
                        .is_some_and(|root| root.read(cx).native_window == Some(native));
                view.draft.finish_picker(&active, current, path);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn review(&mut self, ticket: Ticket, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some((issued, source, cancel)) = self.draft.begin_review(self.mount) else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let review = review_duplicate(&source, &cancel);
            (source, review)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let (path, result) = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.current(issued, cx) {
                    view.draft.finish_review(view.mount, issued, &path, result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for FileOperationsCenterView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ticket = self.draft.ticket(self.mount);
        let busy = self.draft.pending.is_some() || self.draft.picker.is_some();
        let root = self.root.clone();
        let mut body = div()
            .id("file-operations-body")
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(Label::new("Transfer draft"))
            .child(Label::new("Duplicate"))
            .child(
                div().flex().child(
                    Button::new("file-operations-choose")
                        .label("Choose file…")
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |view, _, window, cx| view.choose(ticket, window, cx)),
                        ),
                ),
            )
            .child(Label::new(format!(
                "Sources: {}",
                usize::from(self.draft.source.is_some())
            )));
        if let Some(source) = &self.draft.source {
            body =
                body.child(Label::new(source.display().to_string()).id("file-operations-source"));
        }
        let mut controls = div().flex().flex_wrap().gap_2().child(
            Button::new("file-operations-review")
                .label("Review")
                .disabled(busy || self.draft.source.is_none())
                .on_click(cx.listener(move |view, _, _, cx| view.review(ticket, cx))),
        );
        if self.draft.pending.is_some() || self.draft.review.is_some() {
            controls = controls.child(
                Button::new("file-operations-cancel")
                    .label("Cancel review")
                    .disabled(self.draft.picker.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current(ticket, cx) && view.draft.picker.is_none() {
                            view.draft.invalidate();
                            view.draft.notice = Some("Review cancelled.".into());
                            cx.notify();
                        }
                    })),
            );
        }
        body = body.child(controls);
        if self.draft.pending.is_some() {
            body = body.child(Label::new("Reviewing…"));
        }
        if let Some(message) = &self.draft.notice {
            body = body.child(Label::new(message.clone()).id("file-operations-notice"));
        }
        if let Some(review) = &self.draft.review {
            body = body.child(Label::new("Review"));
            if let [row] = review.rows()
                && let Some(entry) = review.source().get(row.source())
            {
                let state = match row.state() {
                    ReviewState::Vacant(_) => "Ready".to_owned(),
                    ReviewState::Blocked(reason) => format!("Blocked ({reason:?})"),
                    ReviewState::Conflict(_) => "Choose an action".to_owned(),
                    _ => "Not ready".to_owned(),
                };
                let target = row
                    .destination_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Destination unavailable".into());
                let text = format!("{} → {} — {}", entry.path().display(), target, state);
                body = body.child(Label::new(text).id("file-operations-review-row"));
            }
        }
        div()
            .id("file-operations-pane")
            .role(Role::Group)
            .aria_label("File Operations Center")
            .key_context("FileOperationsCenterPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .child(
                div().flex().flex_shrink_0().child(
                    Button::new("file-operations-close")
                        .label("Close")
                        .on_click(move |_, window, app| {
                            let root = root.clone();
                            window.defer(app, move |window, app| {
                                let _ = root.update(app, |root, cx| {
                                    root.close_file_operations_center_view(ticket.mount, window, cx)
                                });
                            });
                        }),
                ),
            )
            .child(body)
    }
}

impl RootWindow {
    #[inline(never)]
    pub(super) fn open_file_operations_center_view(
        &mut self,
        source: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        let mount = if let Some(view) = &self.file_operations_center_view {
            view.update(cx, |view, cx| {
                if !view.open {
                    let next = view.mount.generation.wrapping_add(1).max(1);
                    view.mount = MountIdentity {
                        generation: next,
                        session_epoch: next,
                    };
                    view.open = true;
                    cx.notify();
                }
                view.mount
            })
        } else {
            let mount = MountIdentity {
                generation: 1,
                session_epoch: 1,
            };
            let root = cx.weak_entity();
            let admission = self.restart_admission.clone();
            self.file_operations_center_view = Some(cx.new(|cx| FileOperationsCenterView {
                open: true,
                mount,
                root,
                admission,
                draft: Draft::default(),
                focus: cx.focus_handle(),
                resize_focus: cx.focus_handle(),
            }));
            mount
        };
        if let Some(source) = source
            && let Some(view) = &self.file_operations_center_view
        {
            view.update(cx, |view, cx| {
                view.draft.select(source);
                cx.notify();
            });
        }
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
    }

    fn close_file_operations_center_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if let Some(view) = &self.file_operations_center_view {
            view.update(cx, |view, cx| {
                view.open = false;
                view.draft.invalidate();
                cx.notify();
            });
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_file_operations_center_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self
            .file_operations_center_view
            .as_ref()
            .map(|v| v.read(cx))
        else {
            return false;
        };
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            self.pane_escape_latched = true;
            self.close_file_operations_center_view(mount, window, cx);
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.file_operations_center_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    let mount = view.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.file_operations_center_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("file-operations-center-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("File Operations Center").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("file-operations-center-close")
                .label("×")
                .accessibility_label("Close File Operations Center")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_file_operations_center_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("file-operations-center-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize File Operations Center")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("FileOperationsCenterPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "file-operations-center-floating-frame".into(),
            "File Operations Center",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{Draft, MountIdentity, provider_is_current, review_duplicate, search_providers};
    use multi_launcher::file_transfer::{ReviewState, TransferAction};
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn mount(generation: u64) -> MountIdentity {
        MountIdentity {
            generation,
            session_epoch: generation,
        }
    }

    #[test]
    fn exact_file_operations_provider_aliases_require_enabled_current_rows() {
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["file_operations".to_owned()]);
        let disabled = HashMap::from([("file_operations".to_owned(), Vec::new())]);
        for query in [" FileOps ", "file operations", "FILE OPERATIONS CENTER"] {
            let rows =
                search_providers::search_routed(installed.plugins(), query, Some(&enabled), None);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, "file_operations");
            let mut action = rows[0].1.clone();
            assert!(provider_is_current(query, &action, Some(&enabled), None));
            assert!(!provider_is_current(
                "fileops extra",
                &action,
                Some(&enabled),
                None
            ));
            assert!(!provider_is_current(
                query,
                &action,
                Some(&HashSet::new()),
                None
            ));
            assert!(!provider_is_current(
                query,
                &action,
                Some(&enabled),
                Some(&disabled)
            ));
            action.args = Some("untrusted".into());
            assert!(!provider_is_current(query, &action, Some(&enabled), None));
        }
    }

    #[test]
    fn picker_cancel_and_stale_owner_preserve_the_current_draft() {
        let mut draft = Draft::default();
        let source = PathBuf::from("source");
        draft.select(source.clone());
        let first = Arc::new(AtomicBool::new(true));
        draft.picker = Some(first.clone());
        draft.finish_picker(&first, true, None);
        assert_eq!(draft.source.as_ref(), Some(&source));
        draft.picker = Some(first.clone());
        draft.invalidate();
        assert!(!first.load(Ordering::Acquire));
        let second = Arc::new(AtomicBool::new(true));
        draft.picker = Some(second.clone());
        draft.finish_picker(&first, true, Some("late".into()));
        assert!(draft.picker.is_some());
        draft.finish_picker(&second, false, Some("stale".into()));
        assert_eq!(draft.source.as_ref(), Some(&source));
        assert!(draft.picker.is_none());
        let third = Arc::new(AtomicBool::new(true));
        draft.picker = Some(third.clone());
        draft.finish_picker(&third, true, Some("replacement".into()));
        assert_eq!(draft.source, Some(PathBuf::from("replacement")));
        assert!(draft.pending.is_none() && draft.review.is_none());
    }

    #[test]
    fn late_review_cannot_overwrite_another_source_mount_or_request() {
        let mut draft = Draft::default();
        assert!(draft.begin_review(mount(1)).is_none());
        draft.select("first".into());
        let (old, path, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.select("next".into());
        assert!(cancel.is_cancelled());
        let (current, next, running) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), old, &path, Err("old".into()));
        draft.finish_review(mount(2), current, &next, Err("wrong host".into()));
        draft.finish_review(mount(1), current, &path, Err("wrong file".into()));
        assert!(draft.pending.is_some() && draft.notice.is_none());
        draft.invalidate();
        assert!(running.is_cancelled());
        draft.finish_review(mount(1), current, &next, Err("late".into()));
        assert!(draft.notice.is_none());
    }

    #[test]
    fn explicit_duplicate_review_uses_a_vacant_sibling_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("file.txt");
        std::fs::write(&source, b"unchanged").unwrap();
        let mut draft = Draft::default();
        draft.select(source.clone());
        let (ticket, path, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), ticket, &path, review_duplicate(&path, &cancel));
        let review = draft.review.as_ref().unwrap();
        assert_eq!(review.draft().action, TransferAction::Duplicate);
        assert_eq!(review.rows().len(), 1);
        let row = &review.rows()[0];
        assert!(matches!(row.state(), ReviewState::Vacant(_)));
        let destination = row.destination_path().unwrap();
        assert_eq!(destination.file_name().unwrap(), "file (copy).txt");
        assert!(!destination.exists());
        assert_eq!(std::fs::read(&source).unwrap(), b"unchanged");
        draft.invalidate();
        assert!(draft.review.is_none());
        assert_eq!(draft.source.as_ref(), Some(&source));
        assert!(review_duplicate(&dir.path().to_owned(), &cancel).is_err());
    }
}
