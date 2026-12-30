//! Folder table columns, resizing, and durable sort and width preferences.
use super::*;
use gpui_kit::{CursorStyle, DragMoveEvent};
use multi_launcher::diff::settings::{FolderColumnWidthsV1, FolderSortStateV1};
use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue, ScopedSettingsError};

const COLUMNS: [(&str, Option<FolderSortColumn>); 8] = [
    ("Left path", Some(FolderSortColumn::Path)),
    ("Left size", Some(FolderSortColumn::LeftSize)),
    ("Left modified", Some(FolderSortColumn::LeftModified)),
    ("Status", Some(FolderSortColumn::Status)),
    ("Right path", Some(FolderSortColumn::Path)),
    ("Right size", Some(FolderSortColumn::RightSize)),
    ("Right modified", Some(FolderSortColumn::RightModified)),
    ("Actions", None),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Drag {
    mount: MountIdentity,
    view: u64,
    generation: u64,
    column: usize,
}

pub(super) struct Resize {
    drag: Drag,
    x: Pixels,
    width: f32,
    original: FolderColumnWidthsV1,
}

fn resized_width(width: f32, origin: Pixels, position: Pixels) -> f32 {
    (width + (position - origin).as_f32()).clamp(
        multi_launcher::diff::settings::FOLDER_COLUMN_MIN,
        multi_launcher::diff::settings::FOLDER_COLUMN_MAX,
    )
}

pub(super) fn cell(width: f32, content: impl IntoElement) -> AnyElement {
    div().w(px(width)).flex_shrink_0().min_w(px(0.0)).overflow_hidden()
        .child(content).into_any_element()
}

pub(super) fn width(columns: [f32; 8]) -> f32 {
    columns.iter().sum::<f32>() + (columns.len() - 1) as f32 * 8.0
}

pub(super) fn modified(time: Option<std::time::SystemTime>) -> String {
    time.map_or_else(|| "—".into(), |time| {
        chrono::DateTime::<chrono::Local>::from(time).format("%Y-%m-%d %H:%M:%S").to_string()
    })
}

pub(super) fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 { return format!("{bytes} B"); }
    let mut amount = bytes as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit + 1 < UNITS.len() { amount /= 1024.0; unit += 1; }
    format!("{amount:.1} {}", UNITS[unit])
}

pub(super) fn header(view: &DiffView, state: &FolderCompareState, id: u64, generation: u64, cx: &Context<DiffView>) -> AnyElement {
    let widths = state.column_widths.validated().as_array();
    let mount = view.mount;
    let mut header = div().flex().items_center().gap(px(8.0)).h(px(32.0)).flex_shrink_0();
    for (index, (label, column)) in COLUMNS.into_iter().enumerate() {
        let content = if let Some(column) = column {
            let suffix = if state.sort.column == column { if state.sort.descending { " ↓" } else { " ↑" } } else { "" };
            Button::new(("diff-folder-column-sort", index)).label(format!("{label}{suffix}"))
                .small().tab_stop(true).w_full().on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx)
                        || !view.folders.get(&id).is_some_and(|p| p.generation == generation) { return; }
                    let mut changed = false;
                    view.update_folder(id, |state, presentation| {
                        state.sort.descending = state.sort.column == column && !state.sort.descending;
                        state.sort.column = column;
                        presentation.rows = project(state);
                        presentation.reveal_anchor(state);
                        changed = true;
                    });
                    if changed { view.queue_folder_table_preferences(id, cx); cx.notify(); }
                })).into_any_element()
        } else {
            Button::new("diff-folder-reset-columns").label("Reset Columns").small().w_full()
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx)
                        || !view.folders.get(&id).is_some_and(|p| p.generation == generation) { return; }
                    let widths = FolderColumnWidthsV1::for_viewport(window.viewport_size().width.as_f32()).validated();
                    let mut changed = false;
                    view.update_folder(id, |state, _| { changed = state.column_widths != widths; state.column_widths = widths; });
                    if changed { view.queue_folder_table_preferences(id, cx); cx.notify(); }
                })).into_any_element()
        };
        let drag = Drag { mount, view: id, generation, column: index };
        let grip = div().id(("diff-folder-column-grip", index)).absolute().right_0().top_0().bottom_0()
            .w(px(5.0)).occlude().cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                if !view.callback_current(mount, window, cx) { return; }
                if let Some(p) = view.folders.get_mut(&id) && p.generation == generation {
                    let DomainView::FolderCompare(state) = &view.workspace.current_view.view else { return; };
                    p.resize = Some(Resize { drag, x: event.position.x, width: widths[index], original: state.column_widths });
                }
            }))
            .on_drag(drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(cx.listener(move |view, event: &DragMoveEvent<Drag>, window, cx| {
                if *event.drag(cx) != drag || !view.callback_current(drag.mount, window, cx) { return; }
                let Some(p) = view.folders.get(&drag.view) else { return; };
                let Some(resize) = p.resize.as_ref() else { return; };
                if p.generation != drag.generation || resize.drag != drag { return; }
                let width = resized_width(resize.width, resize.x, event.event.position.x);
                view.update_folder(drag.view, |state, _| state.column_widths.set(drag.column, width));
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |view, _, window, cx| finish_resize(view, drag, window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |view, _, window, cx| finish_resize(view, drag, window, cx)));
        header = header.child(div().relative().w(px(widths[index])).flex_shrink_0().child(content).child(grip));
    }
    #[cfg(debug_assertions)]
    let header = header.debug_selector(|| "diff-folder-header".into());
    header.into_any_element()
}

fn finish_resize(view: &mut DiffView, drag: Drag, window: &mut Window, cx: &mut Context<DiffView>) {
    if !view.callback_current(drag.mount, window, cx) { return; }
    let Some(p) = view.folders.get_mut(&drag.view) else { return; };
    if !p.resize.as_ref().is_some_and(|r| r.drag == drag) { return; }
    let Some(resize) = p.resize.take() else { return; };
    let changed = matches!(&view.workspace.current_view.view, DomainView::FolderCompare(state) if state.column_widths != resize.original);
    if changed { view.queue_folder_table_preferences(drag.view, cx); }
}

#[derive(Clone, Copy, PartialEq)]
struct Values {
    sort: FolderSortStateV1,
    widths: FolderColumnWidthsV1,
}

impl Values {
    fn from_state(state: &FolderCompareState) -> Self {
        Self { sort: FolderSortStateV1 { column: state.sort.column, descending: state.sort.descending }, widths: state.column_widths.validated() }
    }
    fn from_config(config: &multi_launcher::diff::settings::DiffConfigV1) -> Self {
        Self { sort: config.folder_sort, widths: config.folder_column_widths.validated() }
    }
    fn changes(self, desired: Self) -> Vec<ScopedSettingChange> {
        [
            (ScopedSetting::DiffFolderSort, ScopedSettingValue::DiffFolderSort(self.sort), ScopedSettingValue::DiffFolderSort(desired.sort)),
            (ScopedSetting::DiffFolderColumnWidths, ScopedSettingValue::DiffFolderColumnWidths(self.widths), ScopedSettingValue::DiffFolderColumnWidths(desired.widths)),
        ].into_iter().filter_map(|(field, baseline, desired)| {
            (baseline != desired).then_some(ScopedSettingChange { field, baseline, desired })
        }).collect()
    }
}

#[derive(Default)]
pub(in super::super) struct Preferences {
    pending: bool,
    queued: Option<Values>,
}

impl Preferences {
    pub(in super::super) fn pending(&self) -> bool { self.pending }
}

impl DiffView {
    pub(super) fn queue_folder_table_preferences(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.workspace.current_view.id != id { return; }
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else { return; };
        self.folder_table_preferences.queued = Some(Values::from_state(state));
        self.flush_folder_table_preferences(cx);
    }

    fn flush_folder_table_preferences(&mut self, cx: &mut Context<Self>) {
        if self.folder_table_preferences.pending { return; }
        let Some(desired) = self.folder_table_preferences.queued.take() else { return; };
        let changes = Values::from_config(&self.workspace.settings).changes(desired);
        if changes.is_empty() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else {
            self.error = Some("Folder table preferences could not be saved while restarting.".into());
            cx.notify(); return;
        };
        let path = state.settings_path.clone();
        let workers = state.settings_save_workers.clone();
        let (receiver, token) = match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
            Ok(pair) => pair,
            Err(error) => { self.error = Some(error); cx.notify(); return; }
        };
        self.folder_table_preferences.pending = true;
        let root = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = super::super::super::settings_diff::receive(receiver, cx).await
                .unwrap_or_else(|| Err(ScopedSettingsError::CommittedUnverified("Writer closed without a receipt.".into())));
            let verified = match result {
                Ok(ack) if super::super::super::settings_actions::ack_matches(&changes, &ack) => {
                    let snapshot = match workers.begin_scoped_preferences_read(path) {
                        Ok(receiver) => super::super::super::settings_diff::receive(receiver, cx).await
                            .unwrap_or_else(|| Err("Reader closed without a snapshot.".into())),
                        Err(error) => Err(error),
                    };
                    snapshot.and_then(|settings| {
                        if changes.iter().any(|change| change.field.value(&settings) != change.desired) {
                            return Err("Folder table preferences changed after saving.".into());
                        }
                        super::super::super::settings_diff::preferences(&settings).map(|config| Values::from_config(&config))
                    })
                }
                Ok(_) => Err("Unexpected folder table save acknowledgement.".into()),
                Err(error) => Err(error.to_string()),
            };
            workers.acknowledge_boolean_preference_save(token.id());
            if let Ok(values) = &verified {
                let values = *values;
                let _ = root.update(cx, |root, cx| {
                    root.diff_preferences.folder_sort = values.sort;
                    root.diff_preferences.folder_column_widths = values.widths;
                    cx.notify();
                });
            }
            let _ = weak.update(cx, |view, cx| {
                view.folder_table_preferences.pending = false;
                match verified {
                    Ok(values) => {
                        view.workspace.settings.folder_sort = values.sort;
                        view.workspace.settings.folder_column_widths = values.widths;
                        view.flush_folder_table_preferences(cx);
                    }
                    Err(error) => {
                        view.folder_table_preferences.queued = None;
                        view.error = Some(format!("Could not save folder table preferences: {error}"));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn horizontal_extent_includes_all_columns_and_gaps() {
        let columns = FolderColumnWidthsV1::default().as_array();
        assert_eq!(width(columns), columns.iter().sum::<f32>() + 56.0);
        assert!(width(columns) > 880.0);
        let mut resized = columns;
        resized[7] += 50.0;
        assert_eq!(width(resized), width(columns) + 50.0);
    }

    #[::core::prelude::v1::test]
    fn column_sort_and_resize_preserve_bounds_and_independent_preferences() {
        let config = multi_launcher::diff::settings::DiffConfigV1::default();
        let before = Values::from_config(&config);
        let mut after = before;
        after.sort.column = FolderSortColumn::RightModified;
        after.sort.descending = true;
        after.widths.set(6, resized_width(170.0, px(50.0), px(90.0)));
        assert_eq!(after.widths.right_modified, 210.0);
        assert_eq!(after.changes(before).len(), 2);
        assert_eq!(resized_width(100.0, px(100.0), px(-1000.0)), multi_launcher::diff::settings::FOLDER_COLUMN_MIN);
        assert_eq!(resized_width(100.0, px(0.0), px(5000.0)), multi_launcher::diff::settings::FOLDER_COLUMN_MAX);
        assert_eq!(COLUMNS[2].1, Some(FolderSortColumn::LeftModified));
        assert_eq!(COLUMNS[6].1, Some(FolderSortColumn::RightModified));
    }
}
