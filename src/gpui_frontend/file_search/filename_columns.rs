//! Filename table projection, column chooser and local header resize.
use super::*;
use multi_launcher::file_search::{
    matching::filename_match_quality_label,
    settings::{FileSearchColumn as Column, FileSearchFilenameSort as Sort},
};
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

const DEFAULTS: &[Column] = &[Column::Name, Column::Directory, Column::MatchQuality];
const OPTIONAL: &[Column] = &[Column::Kind, Column::Size, Column::Modified];
const GAP: f32 = 6.0;

#[derive(Default)]
pub(super) struct ColumnState {
    widths: BTreeMap<Column, u32>,
    resize: Option<Resize>,
    menu_epoch: Rc<Cell<u64>>,
}

impl ColumnState {
    pub(super) fn resizing(&self) -> bool { self.resize.is_some() }

    pub(super) fn cancel_resize(&mut self) {
        self.resize = None;
    }

    pub(super) fn reconcile_widths(
        &mut self,
        old: &BTreeMap<Column, u32>,
        current: &BTreeMap<Column, u32>,
    ) {
        if old != current {
            self.widths
                .retain(|column, _| old.get(column) == current.get(column));
            self.cancel_resize();
        }
    }
}

#[derive(Clone)]
struct Drag {
    owner: EntityId,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    column: Column,
}

struct Resize {
    drag: Drag,
    x: Pixels,
    width: u32,
    columns: Vec<Column>,
}

pub(super) struct Layout(Vec<(Column, u32)>);

fn visible_columns(configured: &[Column]) -> Vec<Column> {
    let columns: Vec<_> = configured
        .iter()
        .copied()
        .filter(|column| DEFAULTS.contains(column) || OPTIONAL.contains(column))
        .collect();
    if columns.is_empty() {
        DEFAULTS.to_vec()
    } else {
        columns
    }
}

fn toggle_column(columns: &mut Vec<Column>, column: Column) -> bool {
    if !OPTIONAL.contains(&column) {
        return false;
    }
    if !columns.contains(&column) {
        columns.push(column);
        true
    } else if columns.iter().any(|other| *other != column) {
        columns.retain(|other| *other != column);
        true
    } else {
        false
    }
}

fn label(column: Column) -> &'static str {
    match column {
        Column::Name => "Name",
        Column::Directory => "Directory",
        Column::MatchQuality => "Match quality",
        Column::Kind => "Type",
        Column::Size => "Size",
        Column::Modified => "Modified",
        _ => "",
    }
}

fn default_width(column: Column) -> u32 {
    match column {
        Column::Name => 180,
        Column::Directory => 260,
        Column::MatchQuality => 110,
        Column::Kind => 70,
        Column::Size => 80,
        Column::Modified => 130,
        _ => 100,
    }
}

fn column_width(
    column: Column,
    live: &BTreeMap<Column, u32>,
    authored: &BTreeMap<Column, u32>,
) -> u32 {
    live.get(&column)
        .or_else(|| authored.get(&column))
        .copied()
        .unwrap_or_else(|| default_width(column))
        .clamp(24, 4096)
}

fn column_value(column: Column, row: &FilenameResult) -> String {
    const MISSING: &str = "\u{2014}";
    match column {
        Column::Name => row.file_name.clone(),
        Column::Directory => row
            .parent_directory
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        Column::MatchQuality => filename_match_quality_label(row.match_quality).into(),
        Column::Kind => format!("{:?}", row.kind),
        Column::Size => {
            let Some(bytes) = row.size else {
                return MISSING.into();
            };
            for (unit, divisor) in [("GiB", 1 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)] {
                if bytes >= divisor {
                    return format!("{:.1} {unit}", bytes as f64 / divisor as f64);
                }
            }
            format!("{bytes} bytes")
        }
        Column::Modified => row
            .modified
            .map(|time| {
                chrono::DateTime::<chrono::Local>::from(time)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| MISSING.into()),
        _ => String::new(),
    }
}

fn sort_target(column: Column, sort: Sort) -> Option<(&'static str, Sort)> {
    const UP: &str = " \u{2191}";
    const DOWN: &str = " \u{2193}";
    Some(match (column, sort) {
        (Column::Name, Sort::FilenameAscending) => (UP, Sort::FilenameDescending),
        (Column::Name, Sort::FilenameDescending) => (DOWN, Sort::FilenameAscending),
        (Column::Name, _) => ("", Sort::FilenameAscending),
        (Column::Size, Sort::SizeLargest) => (DOWN, Sort::SizeSmallest),
        (Column::Size, Sort::SizeSmallest) => (UP, Sort::SizeLargest),
        (Column::Size, _) => ("", Sort::SizeLargest),
        (Column::Modified, Sort::ModifiedNewest) => (DOWN, Sort::ModifiedOldest),
        (Column::Modified, Sort::ModifiedOldest) => (UP, Sort::ModifiedNewest),
        (Column::Modified, _) => ("", Sort::ModifiedNewest),
        (Column::MatchQuality, Sort::Relevance) => (" \u{2022}", Sort::Relevance),
        (Column::MatchQuality, _) => ("", Sort::Relevance),
        _ => return None,
    })
}

impl Layout {
    pub(super) fn width(&self) -> f32 {
        self.0.iter().map(|(_, width)| *width as f32).sum::<f32>()
            + GAP * self.0.len().saturating_sub(1) as f32
            + 16.0
    }

    pub(super) fn render_row(&self, row: &FilenameResult) -> AnyElement {
        div()
            .flex()
            .gap(px(GAP))
            .items_center()
            .w_full()
            .children(self.0.iter().map(|(column, width)| {
                div()
                    .w(px(*width as f32))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(column_value(*column, row))
            }))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Toggle(Column),
    Reset,
}

struct ColumnMenu {
    owner: WeakEntity<FileSearchView>,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    scope: u64,
    focus: FocusHandle,
    visibility: u64,
    columns: Vec<Column>,
    choice: Choice,
}

impl ColumnMenu {
    fn deliver(self, window: &mut Window, app: &mut App, retries: u8) {
        let wait = self
            .owner
            .update(app, |view, cx| {
                if view.filename_columns.menu_epoch.get() != self.scope
                    || view.kind != SearchKind::Filename
                    || !view.request_filters.loaded
                    || !self.mount.matches(&view.mount_receipt)
                    || !self.mount.is_current()
                    || !view.is_mounted_in(self.host, view.popout)
                    || view.rehosting
                    || window.window_handle().window_id() != self.host
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || view.request_filters.draft.filename_columns != self.columns
                    || !view.root.upgrade().is_some_and(|root| {
                        root.read(cx)
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire)
                            == self.visibility
                    })
                {
                    return false;
                }
                let contexts = window.context_stack();
                if context_stack_has_primary(&contexts, "PopupMenu") {
                    return self.focus.contains_focused(window, cx);
                }
                if !view.focus.contains_focused(window, cx)
                    || !view.form_gesture_current(&self.mount, window, cx)
                {
                    return false;
                }
                let mut desired = view.request_filters.draft.clone();
                let mut columns = visible_columns(&desired.filename_columns);
                match self.choice {
                    Choice::Toggle(column) => {
                        if !toggle_column(&mut columns, column) {
                            return false;
                        }
                    }
                    Choice::Reset => {
                        columns = DEFAULTS.to_vec();
                        view.filename_columns.widths.clear();
                        view.results_scroll
                            .set_offset(point(px(0.0), view.results_scroll.offset().y));
                        cx.notify();
                    }
                }
                view.filename_columns.cancel_resize();
                desired.filename_columns = columns;
                view.author_request_filters(desired, cx);
                false
            })
            .unwrap_or(false);
        if wait && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(window, app, retries - 1));
        }
    }
}

impl FileSearchView {
    pub(super) fn filename_column_layout(&self) -> Layout {
        let criteria = &self.request_filters.draft;
        Layout(
            visible_columns(&criteria.filename_columns)
                .into_iter()
                .map(|column| {
                    (
                        column,
                        column_width(
                            column,
                            &self.filename_columns.widths,
                            &criteria.filename_widths,
                        ),
                    )
                })
                .collect(),
        )
    }

    #[inline(never)]
    pub(super) fn render_filename_columns_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let mount = self.mount_receipt.clone();
        let host = self.host.window_id();
        let columns = self.request_filters.draft.filename_columns.clone();
        let visible = visible_columns(&columns);
        let menu_epoch = self.filename_columns.menu_epoch.clone();
        div()
            .flex()
            .child(
                Button::new("file-search-column-options")
                    .label("Columns")
                    .small()
                    .tab_stop(true)
                    .disabled(
                        self.rehosting || self.form.picker_pending || !self.request_filters.loaded,
                    )
                    .dropdown_menu(move |mut menu, _, cx| {
                        let scope = menu_epoch.get().wrapping_add(1);
                        menu_epoch.set(scope);
                        let focus = menu.focus_handle(cx);
                        let Some(visibility) = owner
                            .upgrade()
                            .and_then(|view| view.read(cx).root.upgrade())
                            .map(|root| {
                                root.read(cx)
                                    .root_visibility
                                    .request_revision
                                    .load(Ordering::Acquire)
                            })
                        else {
                            return menu;
                        };
                        for (choice, caption) in OPTIONAL
                            .iter()
                            .copied()
                            .map(|column| (Choice::Toggle(column), label(column)))
                            .chain([(Choice::Reset, "Reset to defaults")])
                        {
                            if matches!(choice, Choice::Reset) {
                                menu = menu.separator();
                            }
                            let owner = owner.clone();
                            let mount = mount.clone();
                            let focus = focus.clone();
                            let columns = columns.clone();
                            let mut item = PopupMenuItem::new(caption);
                            if let Choice::Toggle(column) = choice {
                                item = item.checked(visible.contains(&column));
                            }
                            menu = menu.item(item.on_click(move |_, window, app| {
                                let operation = ColumnMenu {
                                    owner: owner.clone(),
                                    mount: mount.clone(),
                                    host,
                                    scope,
                                    focus: focus.clone(),
                                    visibility,
                                    columns: columns.clone(),
                                    choice,
                                };
                                window.defer(app, move |window, app| {
                                    operation.deliver(window, app, 2)
                                });
                            }));
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_filename_column_header(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sort = self.request_filters.draft.filename_sort;
        let mut header = div()
            .flex()
            .gap(px(GAP))
            .items_center()
            .w(px(layout.width() - 16.0))
            .flex_shrink_0();
        for (index, &(column, width)) in layout.0.iter().enumerate() {
            let head = if let Some((indicator, desired)) = sort_target(column, sort) {
                let mount = self.mount_receipt.clone();
                Button::new(("file-search-sort-column", index))
                    .accessibility_label(label(column))
                    .child(
                        div().w_full().overflow_hidden().text_ellipsis()
                            .child(format!("{}{indicator}", label(column))),
                    )
                    .small()
                    .ghost()
                    .px_0()
                    .w_full()
                    .overflow_hidden()
                    .tab_stop(true)
                    .disabled(
                        self.rehosting || self.form.picker_pending || !self.request_filters.loaded,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.change_filename_sort(&mount, sort, desired, window, cx);
                    }))
                    .into_any_element()
            } else {
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label(column))
                    .into_any_element()
            };
            header = header.child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(width as f32))
                    .child(head)
                    .child(self.render_column_grip(column, index, width, cx)),
            );
        }
        header.into_any_element()
    }

    fn render_column_grip(
        &self,
        column: Column,
        index: usize,
        width: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drag = Drag {
            owner: self.owner,
            mount: self.mount_receipt.clone(),
            host: self.host.window_id(),
            column,
        };
        let capture = drag.clone();
        div()
            .id(("file-search-column-resize", index))
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(5.0))
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if view.kind == SearchKind::Filename
                        && window.window_handle().window_id() == capture.host
                        && view.form_gesture_current(&capture.mount, window, cx)
                    {
                        view.filename_columns.resize = Some(Resize {
                            drag: capture.clone(),
                            x: event.position.x,
                            width,
                            columns: view.request_filters.draft.filename_columns.clone(),
                        });
                    }
                }),
            )
            .on_drag(drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(move |view, event: &DragMoveEvent<Drag>, window, cx| {
                    let payload = event.drag(cx).clone();
                    if payload.column != column {
                        return;
                    }
                    let Some(resize) = &view.filename_columns.resize else {
                        return;
                    };
                    if view.kind != SearchKind::Filename
                        || payload.owner != view.owner
                        || payload.host != window.window_handle().window_id()
                        || !payload.mount.matches(&resize.drag.mount)
                        || !view.form_gesture_current(&payload.mount, window, cx)
                        || view.request_filters.draft.filename_columns != resize.columns
                    {
                        return;
                    }
                    let next = (resize.width as f32 + (event.event.position.x - resize.x).as_f32())
                        .round()
                        .clamp(24.0, 4096.0) as u32;
                    if view.filename_columns.widths.insert(column, next) != Some(next) {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.filename_columns.cancel_resize()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.filename_columns.cancel_resize()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Column, ColumnState, DEFAULTS, Sort, column_width, sort_target, toggle_column,
        visible_columns,
    };
    use std::collections::BTreeMap;

    #[test]
    fn file_search_filename_columns_preserve_order_required_last_and_width_overrides() {
        let mut columns = visible_columns(&[Column::Directory, Column::Path, Column::Name]);
        assert_eq!(columns, [Column::Directory, Column::Name]);
        assert!(toggle_column(&mut columns, Column::Modified));
        assert!(toggle_column(&mut columns, Column::Kind));
        assert_eq!(
            columns,
            [
                Column::Directory,
                Column::Name,
                Column::Modified,
                Column::Kind
            ]
        );
        assert!(!toggle_column(&mut vec![Column::Size], Column::Size));
        assert_eq!(visible_columns(&[Column::Line]), DEFAULTS);
        let mut state = ColumnState::default();
        state.widths.insert(Column::Name, 214);
        state.widths.insert(Column::Size, 103);
        let old = BTreeMap::from([(Column::Name, 198)]);
        let changed = BTreeMap::from([(Column::Name, 161)]);
        assert_eq!(column_width(Column::Name, &state.widths, &old), 214);
        state.reconcile_widths(&old, &changed);
        assert_eq!(column_width(Column::Name, &state.widths, &changed), 161);
        assert_eq!(column_width(Column::Size, &state.widths, &changed), 103);
        assert_eq!(
            column_width(Column::Directory, &state.widths, &changed),
            260
        );
    }

    #[test]
    fn file_search_filename_column_headers_use_stock_sort_direction() {
        assert_eq!(sort_target(Column::Kind, Sort::Relevance), None);
        assert_eq!(
            sort_target(Column::Size, Sort::SizeLargest).unwrap().1,
            Sort::SizeSmallest
        );
        assert_eq!(
            sort_target(Column::Modified, Sort::ModifiedNewest)
                .unwrap()
                .1,
            Sort::ModifiedOldest
        );
        assert_eq!(
            sort_target(Column::Name, Sort::FilenameDescending)
                .unwrap()
                .1,
            Sort::FilenameAscending
        );
        assert_eq!(
            sort_target(Column::MatchQuality, Sort::ModifiedNewest)
                .unwrap()
                .1,
            Sort::Relevance
        );
    }
}
