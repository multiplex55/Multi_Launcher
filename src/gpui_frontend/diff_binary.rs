//! Retained presentation and bounded off-thread row cache for Binary Diff.
use super::*;
use gpui_kit::base::Selectable as _;
use multi_launcher::diff::{
    binary_compare::{BinaryDiffRange, BinaryRow, BinaryViewModel, MAX_BINARY_PAGE_ROWS},
    text_compare::NavigationDirection,
    worker::CancellationToken,
};
use std::ops::Range;

const OVERSCAN: usize = 24;
const ROW_HEIGHT: f32 = 25.0;
const SIDE_WIDTH: f32 = 421.0;
const TABLE_WIDTH: f32 = SIDE_WIDTH * 2.0 + 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Recompare,
    ReloadFiles,
    SwapSides,
}

#[derive(Clone)]
pub(super) struct CommandReceipt {
    model: std::sync::Weak<Mutex<BinaryViewModel>>,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ByteSelection {
    offset: u64,
    side: usize,
    left: Option<u8>,
    right: Option<u8>,
    changed: bool,
}

pub(super) struct LoadedBinary {
    model: BinaryViewModel,
    first_page: Vec<BinaryRow>,
    row_count: usize,
}

impl LoadedBinary {
    pub(super) fn from_model(
        mut model: BinaryViewModel,
        token: &CancellationToken,
    ) -> Result<Self, String> {
        let row_count = usize::try_from(model.row_count())
            .map_err(|_| "Binary comparison exceeds the supported row count.")?;
        let first_page = model.read_page(0, MAX_BINARY_PAGE_ROWS, token)?;
        Ok(Self {
            model,
            first_page,
            row_count,
        })
    }
}

pub(super) struct BinaryPresentation {
    model: Arc<Mutex<BinaryViewModel>>,
    token: CancellationToken,
    sources: [String; 2],
    row_count: usize,
    difference_count: usize,
    selected: Option<(usize, u64)>,
    selected_range: Option<BinaryDiffRange>,
    selected_byte: Option<ByteSelection>,
    byte_count: u64,
    details_open: bool,
    first_row: Option<BinaryRow>,
    page: Vec<BinaryRow>,
    page_start: usize,
    reading: bool,
    navigating: bool,
    rebuilding: bool,
    epoch: u64,
    error: Option<String>,
    operation_error: Option<String>,
    scroll: gpui_kit::UniformListScrollHandle,
}

impl BinaryPresentation {
    pub(super) fn navigation_pending(&self) -> bool {
        self.navigating || self.rebuilding
    }

    fn receipt(&self) -> CommandReceipt {
        CommandReceipt {
            model: Arc::downgrade(&self.model),
            epoch: self.epoch,
        }
    }

    pub(super) fn accepts(&self, receipt: &CommandReceipt) -> bool {
        self.epoch == receipt.epoch
            && !self.navigation_pending()
            && std::sync::Weak::ptr_eq(&receipt.model, &Arc::downgrade(&self.model))
    }

    pub(super) fn new(loaded: LoadedBinary, sources: [String; 2]) -> Self {
        let byte_count = loaded.model.left.len.max(loaded.model.right.len);
        Self {
            difference_count: loaded.model.differences.ranges.len(),
            model: Arc::new(Mutex::new(loaded.model)),
            token: CancellationToken::default(),
            sources,
            row_count: loaded.row_count,
            selected: None,
            selected_range: None,
            selected_byte: None,
            byte_count,
            details_open: false,
            first_row: loaded.first_page.first().cloned(),
            page: loaded.first_page,
            page_start: 0,
            reading: false,
            navigating: false,
            rebuilding: false,
            epoch: 0,
            error: None,
            operation_error: None,
            scroll: gpui_kit::UniformListScrollHandle::default(),
        }
    }

    pub(super) fn replace(&mut self, mut loaded: LoadedBinary) {
        let selection = self.selected.and_then(|(_, offset)| {
            let ranges = &loaded.model.differences.ranges;
            let index = ranges.partition_point(|range| range.start < offset);
            ranges
                .get(index)
                .filter(|range| range.start == offset)
                .map(|_| (index, offset))
        });
        let selected_range =
            selection.and_then(|(index, _)| loaded.model.differences.ranges.get(index).copied());
        loaded.model.current_difference = selection.map(|(index, _)| index);
        let mut next = Self::new(loaded, self.sources.clone());
        next.selected = selection;
        next.selected_range = selected_range;
        next.details_open = self.details_open;
        next.scroll = self.scroll.clone();
        *self = next;
    }

    fn row(&self, index: usize) -> Option<&BinaryRow> {
        // UniformList also asks for the first item to measure row size.
        if index == 0 {
            return self.first_row.as_ref();
        }
        self.page.get(index.checked_sub(self.page_start)?)
    }

    fn needs_page(&self, visible: &Range<usize>) -> bool {
        self.error.is_none()
            && !self.rebuilding
            && !self.reading
            && visible.clone().any(|index| self.row(index).is_none())
    }

    fn start_page(
        &mut self,
        visible: Range<usize>,
        cx: &mut Context<diff_view::DiffView>,
        id: u64,
    ) {
        if !self.needs_page(&visible) {
            return;
        }
        let start = visible.start.saturating_sub(OVERSCAN);
        let count = (visible.end - start)
            .saturating_add(OVERSCAN)
            .min(MAX_BINARY_PAGE_ROWS);
        self.reading = true;
        let model = self.model.clone();
        let expected = Arc::downgrade(&model);
        let epoch = self.epoch;
        let token = self.token.clone();
        let job = cx.background_executor().spawn(async move {
            model
                .lock()
                .map_err(|_| "The Binary comparison is unavailable.".to_owned())?
                .read_page(start as u64, count, &token)
        });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = job.await;
            let _ = owner.update(cx, |view, cx| {
                let Some(binary) = view.binary.get_mut(&id) else {
                    return;
                };
                if binary.epoch != epoch
                    || !std::sync::Weak::ptr_eq(&expected, &Arc::downgrade(&binary.model))
                {
                    return;
                }
                binary.reading = false;
                match result {
                    Ok(page) => {
                        binary.page_start = start;
                        binary.page = page;
                    }
                    Err(error) => {
                        binary.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn navigate(
        &mut self,
        direction: NavigationDirection,
        id: u64,
        cx: &mut Context<diff_view::DiffView>,
    ) {
        if self.navigation_pending() || self.difference_count == 0 || self.error.is_some() {
            return;
        }
        self.navigating = true;
        let model = self.model.clone();
        let expected = Arc::downgrade(&model);
        let byte = self.selected_byte.map(|selection| selection.offset);
        let job = cx.background_executor().spawn(async move {
            let mut model = model
                .lock()
                .map_err(|_| "The Binary comparison is unavailable.".to_owned())?;
            if let Some(offset) = byte {
                model.current_difference =
                    difference_from_byte(&model.differences.ranges, offset, direction);
                model.pending_scroll_offset = model
                    .current_difference
                    .and_then(|index| model.differences.ranges.get(index).map(|range| range.start));
            } else {
                model.navigate(direction);
            }
            let found = model
                .current_difference
                .zip(model.pending_scroll_offset.take())
                .and_then(|(index, offset)| {
                    model
                        .differences
                        .ranges
                        .get(index)
                        .copied()
                        .map(|range| (index, offset, range, model.bytes_per_row))
                });
            Ok::<_, String>(found)
        });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = job.await;
            let _ = owner.update(cx, |view, cx| {
                let Some(binary) = view.binary.get_mut(&id) else {
                    return;
                };
                if !std::sync::Weak::ptr_eq(&expected, &Arc::downgrade(&binary.model)) {
                    return;
                }
                binary.navigating = false;
                match result {
                    Ok(Some((index, offset, range, width))) => {
                        binary.selected = Some((index, offset));
                        binary.selected_range = Some(range);
                        binary.selected_byte = None;
                        if let Ok(row) = usize::try_from(offset / width as u64) {
                            binary.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => binary.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Rebuilds using the held file handles. Reload is owned by the workspace
    /// path loader because it must open the current paths again.
    pub(super) fn start_rebuild(
        &mut self,
        command: Command,
        id: u64,
        cx: &mut Context<diff_view::DiffView>,
    ) {
        if self.navigation_pending() || command == Command::ReloadFiles {
            return;
        }
        self.rebuilding = true;
        self.operation_error = None;
        self.reading = false;
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        let model = self.model.clone();
        let expected = Arc::downgrade(&model);
        let token = self.token.clone();
        let job = cx.background_executor().spawn(async move {
            let mut model = model
                .lock()
                .map_err(|_| "The Binary comparison is unavailable.".to_owned())?;
            rebuild_model(&mut model, command)?;
            model.current_difference = None;
            model.pending_scroll_offset = None;
            let count = model.differences.ranges.len();
            let first_page = model.read_page(0, MAX_BINARY_PAGE_ROWS, &token);
            Ok((count, first_page))
        });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = job.await;
            let _ = owner.update(cx, |view, cx| {
                let Some(binary) = view.binary.get_mut(&id) else {
                    return;
                };
                if binary.epoch != epoch
                    || !std::sync::Weak::ptr_eq(&expected, &Arc::downgrade(&binary.model))
                {
                    return;
                }
                binary.rebuilding = false;
                let mut commit_swap = false;
                match result {
                    Ok((count, page)) => {
                        binary.difference_count = count;
                        binary.selected = None;
                        binary.selected_range = None;
                        binary.selected_byte = None;
                        binary.page_start = 0;
                        match page {
                            Ok(page) => {
                                binary.first_row = page.first().cloned();
                                binary.page = page;
                                binary.error = None;
                            }
                            Err(error) => {
                                binary.first_row = None;
                                binary.page.clear();
                                binary.error = Some(error);
                            }
                        }
                        if command == Command::SwapSides {
                            binary.sources.swap(0, 1);
                            commit_swap = true;
                        }
                    }
                    Err(error) => binary.operation_error = Some(error),
                }
                if commit_swap {
                    view.commit_binary_swap(id, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn rebuild_model(model: &mut BinaryViewModel, command: Command) -> Result<(), String> {
    match command {
        Command::Recompare => model.recompare(),
        Command::SwapSides => {
            let result = model.swap_sides();
            if result.is_err() {
                // swap_sides swaps the handles before building the new index.
                std::mem::swap(&mut model.left, &mut model.right);
            }
            result
        }
        Command::ReloadFiles => Err("Reload requires reopening the files.".to_owned()),
    }
}

fn difference_from_byte(
    ranges: &[BinaryDiffRange],
    offset: u64,
    direction: NavigationDirection,
) -> Option<usize> {
    if ranges.is_empty() {
        return None;
    }
    let index = match direction {
        NavigationDirection::First => 0,
        NavigationDirection::Last => ranges.len() - 1,
        NavigationDirection::Next => {
            let next = ranges.partition_point(|range| range.start <= offset);
            if next == ranges.len() { 0 } else { next }
        }
        NavigationDirection::Previous => {
            let before = ranges.partition_point(|range| range.start < offset);
            if before == 0 {
                ranges.len() - 1
            } else {
                before - 1
            }
        }
    };
    Some(index)
}

impl Drop for BinaryPresentation {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[inline(never)]
pub(super) fn render(
    binary: &BinaryPresentation,
    id: u64,
    mount: floating_workspace::MountIdentity,
    cx: &Context<diff_view::DiffView>,
) -> AnyElement {
    let source =
        |side: &'static str, path: &str| Label::new(format!("{side}: {path}")).id(side).truncate();
    let selection = binary.selected.map_or_else(
        || format!("0/{} differences", binary.difference_count),
        |(index, offset)| {
            format!(
                "Difference {}/{} at {offset:08X}",
                index + 1,
                binary.difference_count
            )
        },
    );
    let selection = binary.selected_byte.map_or(selection, |byte| {
        format!(
            "{} byte at {:08X}",
            if byte.side == 0 { "Left" } else { "Right" },
            byte.offset
        )
    });
    let disabled =
        binary.navigation_pending() || binary.difference_count == 0 || binary.error.is_some();
    let buttons = [
        ("First", NavigationDirection::First),
        ("Previous", NavigationDirection::Previous),
        ("Next", NavigationDirection::Next),
        ("Last", NavigationDirection::Last),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, direction))| {
        let receipt = binary.receipt();
        Button::new(("diff-binary-nav", index))
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.callback_current(mount, window, cx)
                    && !view.action_blocked(cx)
                    && view.current_view_id() == id
                    && let Some(binary) = view.binary.get_mut(&id)
                    && binary.accepts(&receipt)
                {
                    binary.navigate(direction, id, cx);
                }
            }))
    });
    let commands = [
        ("Recompare", Command::Recompare),
        ("Reload Files", Command::ReloadFiles),
        ("Swap Sides", Command::SwapSides),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, command))| {
        let receipt = binary.receipt();
        Button::new(("diff-binary-command", index))
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(binary.navigation_pending())
            .on_click(cx.listener(move |view, _, window, cx| {
                view.binary_command(mount, id, receipt.clone(), command, window, cx);
            }))
    });
    let details_receipt = binary.receipt();
    let details = Button::new("diff-binary-details")
        .label("Byte details")
        .small()
        .tab_stop(true)
        .selected(binary.details_open)
        .disabled(binary.navigation_pending())
        .on_click(cx.listener(move |view, _, window, cx| {
            if view.callback_current(mount, window, cx)
                && !view.action_blocked(cx)
                && view.current_view_id() == id
                && let Some(binary) = view.binary.get_mut(&id)
                && binary.accepts(&details_receipt)
            {
                binary.details_open = !binary.details_open;
                cx.notify();
            }
        }));
    let owner = cx.weak_entity();
    let interaction = RowInteraction {
        owner: owner.clone(),
        receipt: binary.receipt(),
        mount,
        id,
    };
    let rows = gpui_kit::uniform_list(
        "diff-binary-rows",
        binary.row_count,
        move |range, window, app| {
            let Some(view) = owner.upgrade() else {
                return Vec::new();
            };
            let state = view.read(app);
            let Some(binary) = state
                .binary
                .get(&id)
                .filter(|_| state.current_view_id() == id)
            else {
                return Vec::new();
            };
            let request = binary.needs_page(&range).then(|| range.clone());
            let items = range
                .map(|index| {
                    let row = binary.row(index);
                    render_row(
                        index,
                        row,
                        binary.selected.map(|(_, offset)| offset),
                        binary.selected_byte,
                        &interaction,
                    )
                })
                .collect::<Vec<_>>();
            if let Some(target) = request {
                let owner = owner.clone();
                let receipt = interaction.receipt.clone();
                window.defer(app, move |_, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current_view_id() == id
                            && let Some(binary) = view.binary.get_mut(&id)
                            && binary.accepts(&receipt)
                        {
                            binary.start_page(target, cx, id);
                        }
                    });
                });
            }
            items
        },
    )
    .track_scroll(&binary.scroll)
    .flex_1()
    .min_h(px(0.0))
    .w_full();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .gap_1()
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(source("Left", &binary.sources[0])),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(source("Right", &binary.sources[1])),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .children(buttons)
                .children(commands)
                .child(details)
                .child(Label::new(selection).id("diff-binary-selection"))
                .child(Label::new("Read-only · 16 bytes/row").id("diff-binary-width")),
        )
        .children(render_details(binary))
        .children(
            binary
                .error
                .clone()
                .map(|error| Label::new(error).id("diff-binary-error")),
        )
        .children(
            binary
                .operation_error
                .clone()
                .map(|error| Label::new(error).id("diff-binary-operation-error")),
        )
        .child(
            div()
                .id("diff-binary-horizontal")
                .overflow_x_scroll()
                .min_h(px(0.0))
                .flex()
                .flex_1()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(TABLE_WIDTH))
                        .child(rows),
                ),
        )
        .into_any_element()
}

#[derive(Clone)]
struct RowInteraction {
    owner: WeakEntity<diff_view::DiffView>,
    receipt: CommandReceipt,
    mount: floating_workspace::MountIdentity,
    id: u64,
}

impl RowInteraction {
    fn select(&self, selection: ByteSelection, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |view, cx| {
            if !view.callback_current(self.mount, window, cx)
                || view.action_blocked(cx)
                || view.current_view_id() != self.id
            {
                return;
            }
            let Some(binary) = view.binary.get_mut(&self.id) else {
                return;
            };
            if !binary.accepts(&self.receipt)
                || selection.offset >= binary.byte_count
                || (selection.left.is_none() && selection.right.is_none())
            {
                return;
            }
            binary.selected_byte = Some(selection);
            binary.selected = None;
            binary.selected_range = None;
            cx.notify();
        });
    }
}

fn render_details(binary: &BinaryPresentation) -> Option<AnyElement> {
    if !binary.details_open {
        return None;
    }
    let detail = if let Some(byte) = binary.selected_byte {
        let describe = |value: Option<u8>| {
            value.map_or_else(
                || "Absent".to_owned(),
                |value| {
                    let ascii = if value.is_ascii_graphic() || value == b' ' {
                        value as char
                    } else {
                        '.'
                    };
                    format!("{value:02X} · {value} · {ascii}")
                },
            )
        };
        format!(
            "Offset {:08X} · {}\nLeft {}\nRight {}",
            byte.offset,
            if byte.changed { "Changed" } else { "Equal" },
            describe(byte.left),
            describe(byte.right)
        )
    } else if let Some(range) = binary.selected_range {
        format!(
            "Difference at {:08X} · Left {} bytes · Right {} bytes",
            range.start, range.left_len, range.right_len
        )
    } else {
        "Select a byte or navigate to a difference to inspect it.".into()
    };
    Some(
        div()
            .id("diff-binary-details-panel")
            .font_family("Consolas")
            .child(Label::new(detail))
            .into_any_element(),
    )
}

fn render_row(
    index: usize,
    row: Option<&BinaryRow>,
    selected: Option<u64>,
    selected_byte: Option<ByteSelection>,
    interaction: &RowInteraction,
) -> AnyElement {
    let offset = row.map_or(index as u64 * 16, |row| row.offset);
    let line = div()
        .id(("diff-binary-row", index))
        .flex()
        .items_center()
        .gap_2()
        .h(px(ROW_HEIGHT))
        .w_full()
        .font_family("Consolas")
        .text_size(px(11.5));
    if let Some(row) = row {
        line.child(side(
            "binary-left-side",
            0,
            row,
            selected,
            selected_byte,
            interaction,
        ))
        .child(side(
            "binary-right-side",
            1,
            row,
            selected,
            selected_byte,
            interaction,
        ))
        .into_any_element()
    } else {
        line.child(Label::new(format!("{offset:08X}")).id("binary-placeholder-offset"))
            .into_any_element()
    }
}

fn side(
    id: &'static str,
    side: usize,
    row: &BinaryRow,
    selected: Option<u64>,
    selected_byte: Option<ByteSelection>,
    interaction: &RowInteraction,
) -> impl IntoElement {
    let offset = row.offset;
    let cells = if side == 0 { &row.left } else { &row.right };
    let selection = |column: usize| ByteSelection {
        offset: offset + column as u64,
        side,
        left: row.left.get(column).and_then(|cell| cell.byte),
        right: row.right.get(column).and_then(|cell| cell.byte),
        changed: row
            .left
            .get(column)
            .or_else(|| row.right.get(column))
            .is_some_and(|cell| cell.changed),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(1.0))
        .w(px(SIDE_WIDTH))
        .flex_shrink_0()
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .child(Label::new(format!("{offset:08X}")).id("binary-offset")),
        )
        .children(cells.iter().enumerate().map(|(column, cell)| {
            let text = cell
                .byte
                .map_or_else(|| "--".to_owned(), |byte| format!("{byte:02X}"));
            let choice = selection(column);
            let active = selected == Some(choice.offset)
                || selected_byte.is_some_and(|b| b.offset == choice.offset);
            let interaction = interaction.clone();
            div()
                .id(("binary-byte", column))
                .w(px(14.0))
                .flex_shrink_0()
                .when(cell.changed, |cell| cell.bg(rgb(0x704b23)))
                .when(active, |cell| cell.bg(rgb(0x2662a0)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, app| {
                    interaction.select(choice, window, app);
                })
                .child(
                    Label::new(text)
                        .id("binary-byte-value")
                        .when(cell.changed || active, |label| {
                            label.text_color(rgb(0xffffff))
                        }),
                )
        }))
        .child(
            div()
                .w(px(112.0))
                .flex_shrink_0()
                .flex()
                .children(cells.iter().enumerate().map(|(column, cell)| {
                    let choice = selection(column);
                    let interaction = interaction.clone();
                    let active = selected == Some(choice.offset)
                        || selected_byte.is_some_and(|b| b.offset == choice.offset);
                    div()
                        .id(("binary-ascii-byte", column))
                        .w(px(7.))
                        .flex_shrink_0()
                        .when(cell.changed, |cell| cell.bg(rgb(0x704b23)))
                        .when(active, |cell| cell.bg(rgb(0x2662a0)))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, window, app| {
                            interaction.select(choice, window, app);
                        })
                        .child(
                            Label::new(BinaryRow::ascii(std::slice::from_ref(cell)))
                                .id("binary-ascii-value"),
                        )
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::{BinaryPresentation, Command, LoadedBinary, difference_from_byte, rebuild_model};
    use multi_launcher::diff::{
        binary_compare::{BinaryDiffRange, BinaryRow, BinaryViewModel},
        model::{BinaryCompareState, DiffView, PreparedPaths},
        settings::DiffConfigV1,
        text_compare::NavigationDirection,
        worker::CancellationToken,
    };

    #[::core::prelude::v1::test]
    fn byte_navigation_selects_strict_neighbors_and_wraps() {
        let ranges = [
            BinaryDiffRange {
                start: 2,
                left_len: 3,
                right_len: 3,
            },
            BinaryDiffRange {
                start: 8,
                left_len: 1,
                right_len: 1,
            },
            BinaryDiffRange {
                start: 20,
                left_len: 2,
                right_len: 2,
            },
        ];
        assert_eq!(
            difference_from_byte(&ranges, 3, NavigationDirection::Next),
            Some(1)
        );
        assert_eq!(
            difference_from_byte(&ranges, 3, NavigationDirection::Previous),
            Some(0)
        );
        assert_eq!(
            difference_from_byte(&ranges, 8, NavigationDirection::Previous),
            Some(0)
        );
        assert_eq!(
            difference_from_byte(&ranges, 20, NavigationDirection::Next),
            Some(0)
        );
        assert_eq!(
            difference_from_byte(&ranges, 0, NavigationDirection::Previous),
            Some(2)
        );
        assert_eq!(
            difference_from_byte(&[], 0, NavigationDirection::First),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn commands_reject_retired_or_busy_binary_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let paths = [temp.path().join("left.bin"), temp.path().join("right.bin")];
        std::fs::write(&paths[0], b"\0A").unwrap();
        std::fs::write(&paths[1], b"\0B").unwrap();
        let state = BinaryCompareState {
            left: Some(paths[0].clone()),
            right: Some(paths[1].clone()),
            relative_path: None,
        };
        let token = CancellationToken::default();
        let model = BinaryViewModel::load_checked(&state, 0.5, &token).unwrap();
        let loaded = LoadedBinary::from_model(model, &token).unwrap();
        let mut view = BinaryPresentation::new(loaded, ["left".into(), "right".into()]);
        let receipt = view.receipt();
        assert!(view.accepts(&receipt));
        view.rebuilding = true;
        assert!(view.navigation_pending());
        assert!(!view.accepts(&receipt));
        view.rebuilding = false;
        view.epoch += 1;
        assert!(!view.accepts(&receipt));
    }

    #[::core::prelude::v1::test]
    fn failed_swap_restores_held_sources_and_previous_index() {
        let temp = tempfile::tempdir().unwrap();
        let paths = [temp.path().join("left.bin"), temp.path().join("right.bin")];
        std::fs::write(&paths[0], b"\0A").unwrap();
        std::fs::write(&paths[1], b"\0B").unwrap();
        let state = BinaryCompareState {
            left: Some(paths[0].clone()),
            right: Some(paths[1].clone()),
            relative_path: None,
        };
        let mut model =
            BinaryViewModel::load_checked(&state, 0.5, &CancellationToken::default()).unwrap();
        let index = model.differences.clone();
        let generation = model.generation;
        // Force a short read without modifying files held open by the model.
        model.left.len += 1;
        assert!(rebuild_model(&mut model, Command::SwapSides).is_err());
        assert_eq!(model.left.path.as_ref(), Some(&paths[0]));
        assert_eq!(model.right.path.as_ref(), Some(&paths[1]));
        assert_eq!(model.differences, index);
        assert_eq!(model.generation, generation);
    }

    #[test]
    fn diff_binary_reads_bounded_pages_at_stock_difference_offsets() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.bin");
        let right = temp.path().join("right.bin");
        let a = vec![b'A'; 5000];
        let mut b = a[..4999].to_vec();
        b[4097] = b'B';
        std::fs::write(&left, &a).unwrap();
        std::fs::write(&right, &b).unwrap();
        let state = BinaryCompareState {
            left: Some(left),
            right: Some(right),
            relative_path: None,
        };
        let token = CancellationToken::default();
        let model = BinaryViewModel::load_checked(&state, 0.5, &token).unwrap();
        let mut loaded = LoadedBinary::from_model(model, &token).unwrap();
        assert_eq!(loaded.first_page.len(), 128);
        assert_eq!(loaded.model.read_page(1, 500, &token).unwrap().len(), 128);
        loaded.model.navigate(NavigationDirection::First);
        assert_eq!(loaded.model.pending_scroll_offset.take(), Some(4097));
        let first = loaded
            .model
            .read_page(256, 1, &token)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(first.offset, 4096);
        assert!(first.left[1].changed && first.right[1].changed);
        assert_eq!(BinaryRow::ascii(&first.right), "ABAAAAAAAAAAAAAA");
        loaded.model.navigate(NavigationDirection::Last);
        assert_eq!(loaded.model.pending_scroll_offset.take(), Some(4999));
        let last = loaded
            .model
            .read_page(312, 500, &token)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(last.offset, 4992);
        assert!(last.right[7].changed && last.right[7].byte.is_none());

        let mut view = BinaryPresentation::new(loaded, ["left.bin".into(), "right.bin".into()]);
        view.page_start = 312;
        view.page = vec![last];
        assert_eq!(view.row(0).unwrap().offset, 0);
        assert_eq!(view.row(312).unwrap().offset, 4992);
        assert!(view.needs_page(&(128..136)));
        assert!(!view.needs_page(&(0..1)));

        token.cancel();
        assert!(BinaryViewModel::load_checked(&state, 0.5, &token).is_err());
        assert!(view.model.lock().unwrap().read_page(0, 1, &token).is_err());
    }

    #[test]
    fn diff_binary_rejects_pages_after_admitted_source_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.bin");
        let right = temp.path().join("right.bin");
        std::fs::write(&left, b"\0BCD").unwrap();
        std::fs::write(&right, "ABED").unwrap();
        let state = BinaryCompareState {
            left: Some(left.clone()),
            right: Some(right),
            relative_path: None,
        };
        let token = CancellationToken::default();
        let mut model = BinaryViewModel::load_checked(&state, 0.5, &token).unwrap();
        let paths = [state.left.as_ref().unwrap(), state.right.as_ref().unwrap()]
            .map(|path| path.to_string_lossy().into_owned());
        let mut prepared = PreparedPaths::resolve(paths, &DiffConfigV1::default(), &token).unwrap();
        assert!(matches!(prepared.view(), DiffView::BinaryCompare(_)));
        std::fs::rename(&left, temp.path().join("old.bin")).unwrap();
        std::fs::write(left, "ABCD").unwrap();
        assert!(model.read_page(0, 1, &token).is_err());
        assert!(prepared.load_binary(0.5, &token).is_err());
    }
}
