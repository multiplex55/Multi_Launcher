//! Attached Folder comparison over the shared Diff projection.
use super::*;
use gpui_kit::ScrollStrategy;
use gpui_kit::base::Selectable;
use multi_launcher::diff::{
    folder_compare::{FolderStatus, project_folder_rows},
    folder_runtime::FolderRoots,
    model::{FolderCompareState, FolderDisplayFilter},
    settings::FolderSortColumn,
    watch::FolderWatch,
};
use std::path::PathBuf;

pub(super) struct Row {
    path: PathBuf,
    depth: usize,
    branch: bool,
    status: FolderStatus,
    sizes: [Option<u64>; 2],
}

pub(super) fn project(state: &FolderCompareState) -> Vec<Row> {
    let aligned = (!state.alignment_overrides.is_empty()).then(|| {
        state
            .model
            .with_alignment_overrides(&state.alignment_overrides)
    });
    let model = aligned.as_ref().unwrap_or(&state.model);
    let by_path: HashMap<_, _> = model
        .entries
        .values()
        .map(|entry| (entry.relative_path.as_path(), entry))
        .collect();
    project_folder_rows(
        model,
        state.display_filter.clone(),
        &state.path_filter,
        &state.expanded_nodes,
        state.sort.clone(),
    )
    .into_iter()
    .filter_map(|row| {
        let entry = by_path.get(row.path.as_path())?;
        Some(Row {
            path: row.path,
            depth: row.depth,
            branch: row.has_children,
            status: entry.effective_status,
            sizes: [&entry.left, &entry.right]
                .map(|side| side.as_ref()?.metadata.as_ref().map(|meta| meta.size)),
        })
    })
    .collect()
}

pub(super) struct FolderPresentation {
    rows: Vec<Row>,
    scroll: gpui_kit::UniformListScrollHandle,
    pub(super) roots: Option<FolderRoots>,
    watch: Option<Box<FolderWatch>>,
    pub(super) watch_error: Option<String>,
    refresh: WatchRefresh,
    next_root_check: std::time::Instant,
    watch_generation: u64,
    root_check_pending: bool,
}

#[derive(Default)]
struct WatchRefresh {
    observed: u64,
    attempted: u64,
    changed_at: Option<std::time::Instant>,
}

#[cfg(test)]
mod tests {
    use super::WatchRefresh;
    use std::time::{Duration, Instant};

    #[test]
    fn folder_watch_coalesces_and_retries_only_new_revisions() {
        let now = Instant::now();
        let mut state = WatchRefresh::default();
        assert!(!state.ready(now, 1));
        assert!(!state.ready(now + Duration::from_millis(100), 2));
        assert!(state.ready(now + Duration::from_millis(230), 2));
        assert!(state.ready(now + Duration::from_millis(250), 2));
        state.attempted = 2;
        assert!(!state.ready(now + Duration::from_millis(400), 2));
        assert!(!state.ready(now + Duration::from_millis(410), 3));
        assert!(state.ready(now + Duration::from_millis(540), 3));
    }
}

impl WatchRefresh {
    fn ready(&mut self, now: std::time::Instant, revision: u64) -> bool {
        if revision != self.observed {
            self.observed = revision;
            self.changed_at = Some(now);
        }
        self.observed != self.attempted
            && self
                .changed_at
                .is_some_and(|changed| now.duration_since(changed) >= Duration::from_millis(120))
    }
}

impl FolderPresentation {
    pub(super) fn new(
        rows: Vec<Row>,
        roots: Option<FolderRoots>,
        watch: Option<Result<Box<FolderWatch>, String>>,
    ) -> Self {
        let mut presentation = Self {
            rows,
            scroll: gpui_kit::UniformListScrollHandle::default(),
            roots,
            watch: None,
            watch_error: None,
            refresh: WatchRefresh::default(),
            next_root_check: std::time::Instant::now() + Duration::from_secs(2),
            watch_generation: 0,
            root_check_pending: false,
        };
        if let Some(watch) = watch {
            presentation.set_watch(watch);
        }
        presentation
    }

    pub(super) fn set_watch(&mut self, watch: Result<Box<FolderWatch>, String>) {
        self.refresh = WatchRefresh::default();
        self.next_root_check = std::time::Instant::now() + Duration::from_secs(2);
        self.watch_generation = self.watch_generation.wrapping_add(1);
        (self.watch, self.watch_error) = match watch {
            Ok(watch) => (Some(watch), None),
            Err(error) => (None, Some(format!("Folder watcher unavailable: {error}"))),
        };
    }

    pub(super) fn needs_watch(&self) -> bool {
        self.watch.is_none()
    }

    pub(super) fn acknowledge_refresh_attempt(&mut self) {
        if let Some(watch) = &self.watch {
            self.refresh.attempted = watch.revision();
        }
    }

    pub(super) fn replace_rows(&mut self, rows: Vec<Row>, view: &DomainView) {
        self.rows = rows;
        if let DomainView::FolderCompare(state) = view {
            self.reveal_anchor(state);
        }
    }

    fn reveal_anchor(&self, state: &FolderCompareState) {
        let position = self
            .rows
            .iter()
            .position(|row| state.scroll_anchor.as_ref() == Some(&row.path));
        if !self.rows.is_empty() {
            self.scroll
                .scroll_to_item(position.unwrap_or(0), ScrollStrategy::Nearest);
        }
    }
}

impl DiffView {
    pub(super) fn observe_folder_changes(&mut self, cx: &mut Context<Self>) {
        if self.watching_folders {
            return;
        }
        self.watching_folders = true;
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let active = owner.update(cx, |view, cx| {
                    if view.folders.is_empty() {
                        view.watching_folders = false;
                        return false;
                    }
                    view.poll_folder_changes(cx);
                    view.schedule_folder_root_check(cx);
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // Windows can stop delivering root notifications when the watched
    // directory itself is replaced. Recheck only the retained identity off
    // the UI thread, without running an idle tree scan.
    fn schedule_folder_root_check(&mut self, cx: &mut Context<Self>) {
        if self.running.get() {
            return;
        }
        let now = std::time::Instant::now();
        let Some((&id, presentation)) = self.folders.iter_mut().find(|(_, presentation)| {
            presentation.watch.is_some()
                && !presentation.root_check_pending
                && now >= presentation.next_root_check
        }) else {
            return;
        };
        let Some(roots) = presentation.roots.clone() else {
            return;
        };
        let generation = presentation.watch_generation;
        presentation.root_check_pending = true;
        presentation.next_root_check = now + Duration::from_secs(2);
        let expected = roots.clone();
        let task = cx
            .background_executor()
            .spawn(async move { roots.recheck() });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                let Some(presentation) = view.folders.get_mut(&id) else {
                    return;
                };
                presentation.root_check_pending = false;
                if let Err(error) = result
                    && presentation.roots.as_ref() == Some(&expected)
                    && presentation.watch_generation == generation
                {
                    presentation.watch = None;
                    presentation.watch_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn poll_folder_changes(&mut self, cx: &mut Context<Self>) {
        let id = self.workspace.current_view.id;
        let now = std::time::Instant::now();
        let mut refresh = false;
        for (&owner, presentation) in &mut self.folders {
            let Some(watch) = &presentation.watch else {
                continue;
            };
            if watch.failed() {
                presentation.watch = None;
                presentation.watch_error =
                    Some("Folder watcher stopped. Rescan to refresh these results.".into());
                cx.notify();
                continue;
            }
            if presentation.refresh.ready(now, watch.revision()) && id == owner {
                refresh = true;
            }
        }
        if refresh && !self.running.get() && self.folder_rules.is_none() {
            self.rescan_folder(id, cx);
        }
    }
    fn update_folder(
        &mut self,
        id: u64,
        update: impl FnOnce(&mut FolderCompareState, &mut FolderPresentation),
    ) {
        if self.workspace.current_view.id == id
            && !matches!(
                self.path_request.as_ref().map(|request| &request.target),
                Some(PathTarget::FolderRescan(..))
            )
            && let DomainView::FolderCompare(state) = &mut self.workspace.current_view.view
            && let Some(presentation) = self.folders.get_mut(&id)
        {
            update(state, presentation);
        }
    }
}

fn select(state: &mut FolderCompareState, path: PathBuf) {
    state.selected_paths.clear();
    state.selected_paths.insert(path.clone());
    state.scroll_anchor = Some(path.clone());
    state.primary_selection = Some(path);
}

fn status_label(status: FolderStatus) -> &'static str {
    match status {
        FolderStatus::Identical => "Identical",
        FolderStatus::Different => "Different",
        FolderStatus::LeftOnly => "Left only",
        FolderStatus::RightOnly => "Right only",
        FolderStatus::LeftNewer => "Left newer",
        FolderStatus::RightNewer => "Right newer",
        FolderStatus::PendingContentComparison => "Pending",
        FolderStatus::Unreadable => "Unreadable",
        FolderStatus::Error => "Error",
    }
}

#[inline(never)]
pub(super) fn render(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let owner = cx.weak_entity();
    let rows = gpui_kit::uniform_list(
        "diff-folder-rows",
        presentation.rows.len(),
        move |range, _, app| {
            let Some(owner) = owner.upgrade() else {
                return Vec::new();
            };
            let view = owner.read(app);
            let (Some(presentation), DomainView::FolderCompare(state)) =
                (view.folders.get(&id), &view.workspace.current_view.view)
            else {
                return Vec::new();
            };
            range
                .filter_map(|index| {
                    let row = presentation.rows.get(index)?;
                    let path = row.path.clone();
                    let label = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    let expanded = state.expanded_nodes.contains(&path);
                    let selected = state.primary_selection.as_ref() == Some(&path);
                    let select_owner = owner.downgrade();
                    let expand_owner = owner.downgrade();
                    let selected_path = path.clone();
                    let expansion = row.branch.then(|| {
                        Button::new(("diff-folder-expand", index))
                            .label(if expanded { "▾" } else { "▸" })
                            .small()
                            .tab_stop(true)
                            .on_click(move |_, _, app| {
                                let _ = expand_owner.update(app, |view, cx| {
                                    view.update_folder(id, |state, presentation| {
                                        if !state.expanded_nodes.remove(&path) {
                                            state.expanded_nodes.insert(path.clone());
                                        }
                                        presentation.rows = project(state);
                                    });
                                    cx.notify();
                                });
                            })
                    });
                    Some(
                        div()
                            .id(("diff-folder-row", index))
                            .h(px(28.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .pl(px(row.depth.min(40) as f32 * 12.0))
                                    .children(expansion)
                                    .child(
                                        Button::new(("diff-folder-entry", index))
                                            .label(label)
                                            .small()
                                            .tab_stop(true)
                                            .selected(selected)
                                            .on_click(move |_, _, app| {
                                                let _ = select_owner.update(app, |view, cx| {
                                                    view.update_folder(id, |state, _| {
                                                        select(state, selected_path.clone())
                                                    });
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                            .child(div().w(px(110.0)).child(status_label(row.status)))
                            .children(row.sizes.map(|size| {
                                div().w(px(92.0)).child(
                                    size.map_or_else(|| "—".to_owned(), |size| size.to_string()),
                                )
                            }))
                            .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        },
    )
    .track_scroll(&presentation.scroll)
    .flex_1()
    .min_h(px(0.0))
    .w_full();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .gap_1()
        .children(
            presentation
                .watch_error
                .as_ref()
                .filter(|error| Some(*error) != view.error.as_ref())
                .cloned()
                .map(|error| Label::new(error).id("diff-folder-watch-error")),
        )
        .child(
            Label::new(format!("Left: {}", state.left_root.display()))
                .id("diff-folder-left")
                .truncate(),
        )
        .child(
            Label::new(format!("Right: {}", state.right_root.display()))
                .id("diff-folder-right")
                .truncate(),
        )
        .child(render_controls(view, presentation, state, id, cx))
        .when(presentation.rows.is_empty(), |panel| {
            panel.child(Label::new("No matching entries."))
        })
        .child(rows)
        .into_any_element()
}

#[inline(never)]
fn render_controls(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let filters = render_filters(state, id, cx);
    let actions = render_actions(view, presentation, state, id, cx);
    let sort = render_sort(state, id, cx);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(filters)
        .child(actions)
        .child(sort)
        .into_any_element()
}

#[inline(never)]
fn render_filters(state: &FolderCompareState, id: u64, cx: &Context<DiffView>) -> AnyElement {
    let filters = [
        ("All", FolderDisplayFilter::All),
        ("Differences", FolderDisplayFilter::Differences),
        ("Identical", FolderDisplayFilter::Identical),
        ("Left only", FolderDisplayFilter::LeftOnly),
        ("Right only", FolderDisplayFilter::RightOnly),
        ("Errors", FolderDisplayFilter::Errors),
    ];
    let filters = filters
        .into_iter()
        .enumerate()
        .map(|(index, (label, filter))| {
            Button::new(("diff-folder-filter", index))
                .label(label)
                .small()
                .tab_stop(true)
                .disabled(state.display_filter == filter)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_folder(id, |state, presentation| {
                        state.display_filter = filter.clone();
                        presentation.rows = project(state);
                        presentation.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    });
                    cx.notify();
                }))
        });
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(filters)
        .into_any_element()
}

#[inline(never)]
fn render_sort(state: &FolderCompareState, id: u64, cx: &Context<DiffView>) -> AnyElement {
    let sort_headers = [
        ("Path", FolderSortColumn::Path),
        ("Status", FolderSortColumn::Status),
        ("Left bytes", FolderSortColumn::LeftSize),
        ("Right bytes", FolderSortColumn::RightSize),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, column))| {
        let label = if state.sort.column == column {
            format!("{label} {}", if state.sort.descending { "↓" } else { "↑" })
        } else {
            label.to_owned()
        };
        let button = Button::new(("diff-folder-sort", index))
            .label(label)
            .small()
            .tab_stop(true)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.update_folder(id, |state, presentation| {
                    state.sort.descending = state.sort.column == column && !state.sort.descending;
                    state.sort.column = column;
                    presentation.rows = project(state);
                    presentation.reveal_anchor(state);
                });
                cx.notify();
            }));
        match index {
            0 => div().flex_1().child(button),
            1 => div().w(px(110.0)).child(button),
            _ => div().w(px(92.0)).child(button),
        }
    });
    div()
        .flex()
        .gap_2()
        .children(sort_headers)
        .into_any_element()
}

#[inline(never)]
fn render_actions(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let open_path = state.primary_selection.clone();
    let can_open = open_path.as_ref().is_some_and(|path| {
        presentation.rows.iter().any(|row| &row.path == path)
            && view.workspace.folder_child_source(path).is_some()
    });
    let open_file = Button::new("diff-folder-open-file")
        .label("Compare selected file")
        .small()
        .tab_stop(true)
        .disabled(!can_open || view.running.get())
        .on_click(cx.listener(move |view, _, _, cx| {
            if let Some(path) = &open_path
                && view.workspace.current_view.id == id
                && let DomainView::FolderCompare(state) = &view.workspace.current_view.view
                && state.primary_selection.as_ref() == Some(path)
                && view.folders.get(&id).is_some_and(|presentation| {
                    presentation.rows.iter().any(|row| &row.path == path)
                })
            {
                view.open_folder_row(path, cx);
            }
        }));
    let navigation = [("Previous difference", false), ("Next difference", true)]
        .into_iter()
        .enumerate()
        .map(|(index, (label, forward))| {
            Button::new(("diff-folder-nav", index))
                .label(label)
                .small()
                .tab_stop(true)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_folder(id, |state, presentation| {
                        let rows = &presentation.rows;
                        let selected = rows
                            .iter()
                            .position(|row| Some(&row.path) == state.primary_selection.as_ref());
                        let mut differences = rows
                            .iter()
                            .enumerate()
                            .filter(|(_, row)| row.status.is_different());
                        let target = if forward {
                            differences
                                .find(|(index, _)| selected.is_none_or(|old| *index > old))
                                .or_else(|| {
                                    rows.iter()
                                        .enumerate()
                                        .find(|(_, row)| row.status.is_different())
                                })
                        } else {
                            differences
                                .rfind(|(index, _)| selected.is_none_or(|old| *index < old))
                                .or_else(|| {
                                    rows.iter()
                                        .enumerate()
                                        .rfind(|(_, row)| row.status.is_different())
                                })
                        };
                        if let Some((index, row)) = target {
                            select(state, row.path.clone());
                            presentation
                                .scroll
                                .scroll_to_item(index, ScrollStrategy::Nearest);
                        }
                    });
                    cx.notify();
                }))
        });
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(navigation)
        .child(open_file)
        .child(
            Button::new("diff-folder-rules")
                .label("Folder Rules")
                .small()
                .tab_stop(true)
                .disabled(view.running.get())
                .on_click(
                    cx.listener(move |view, _, window, cx| view.edit_folder_rules(id, window, cx)),
                ),
        )
        .child(
            Button::new("diff-folder-rescan")
                .label("Rescan")
                .small()
                .tab_stop(true)
                .disabled(view.running.get())
                .on_click(cx.listener(move |view, _, _, cx| view.rescan_folder(id, cx))),
        )
        .into_any_element()
}
