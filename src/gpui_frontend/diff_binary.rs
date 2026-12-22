//! Retained presentation and bounded off-thread row cache for Binary Diff.
use super::*;
use multi_launcher::diff::{
    binary_compare::{BinaryCell, BinaryRow, BinaryViewModel, MAX_BINARY_PAGE_ROWS},
    text_compare::NavigationDirection,
    worker::CancellationToken,
};
use std::ops::Range;

const OVERSCAN: usize = 24;
const ROW_HEIGHT: f32 = 25.0;
const SIDE_WIDTH: f32 = 421.0;
const TABLE_WIDTH: f32 = SIDE_WIDTH * 2.0 + 8.0;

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
    first_row: Option<BinaryRow>,
    page: Vec<BinaryRow>,
    page_start: usize,
    reading: bool,
    navigating: bool,
    error: Option<String>,
    scroll: gpui_kit::UniformListScrollHandle,
}

impl BinaryPresentation {
    pub(super) fn navigation_pending(&self) -> bool { self.navigating }

    pub(super) fn new(loaded: LoadedBinary, sources: [String; 2]) -> Self {
        Self {
            difference_count: loaded.model.differences.ranges.len(),
            model: Arc::new(Mutex::new(loaded.model)),
            token: CancellationToken::default(),
            sources,
            row_count: loaded.row_count,
            selected: None,
            first_row: loaded.first_page.first().cloned(),
            page: loaded.first_page,
            page_start: 0,
            reading: false,
            navigating: false,
            error: None,
            scroll: gpui_kit::UniformListScrollHandle::default(),
        }
    }

    pub(super) fn replace(&mut self, mut loaded: LoadedBinary) {
        let selection = self.selected.and_then(|(_, offset)| {
            loaded
                .model
                .differences
                .ranges
                .iter()
                .enumerate()
                .find_map(|(index, range)| (range.start == offset).then_some((index, offset)))
        });
        loaded.model.current_difference = selection.map(|(index, _)| index);
        let mut next = Self::new(loaded, self.sources.clone());
        next.selected = selection;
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
                if !std::sync::Weak::ptr_eq(&expected, &Arc::downgrade(&binary.model)) {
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
        if self.navigating || self.difference_count == 0 || self.error.is_some() {
            return;
        }
        self.navigating = true;
        let model = self.model.clone();
        let expected = Arc::downgrade(&model);
        let job = cx.background_executor().spawn(async move {
            let mut model = model
                .lock()
                .map_err(|_| "The Binary comparison is unavailable.".to_owned())?;
            model.navigate(direction);
            Ok::<_, String>(
                model
                    .current_difference
                    .zip(model.pending_scroll_offset.take())
                    .map(|(difference, offset)| (difference, offset, model.bytes_per_row)),
            )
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
                    Ok(Some((index, offset, width))) => {
                        binary.selected = Some((index, offset));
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
    let disabled = binary.navigating || binary.difference_count == 0 || binary.error.is_some();
    let buttons = [
        ("First", NavigationDirection::First),
        ("Previous", NavigationDirection::Previous),
        ("Next", NavigationDirection::Next),
        ("Last", NavigationDirection::Last),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, direction))| {
        Button::new(("diff-binary-nav", index))
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.callback_current(mount, window, cx) && view.current_view_id() == id
                    && let Some(binary) = view.binary.get_mut(&id)
                {
                    binary.navigate(direction, id, cx);
                }
            }))
    });
    let owner = cx.weak_entity();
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
                    render_row(index, row, binary.selected.map(|(_, offset)| offset))
                })
                .collect::<Vec<_>>();
            if let Some(target) = request {
                let owner = owner.clone();
                window.defer(app, move |_, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current_view_id() == id
                            && let Some(binary) = view.binary.get_mut(&id)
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
                .child(Label::new(selection).id("diff-binary-selection"))
                .child(Label::new("Read-only · 16 bytes/row").id("diff-binary-width")),
        )
        .children(
            binary
                .error
                .clone()
                .map(|error| Label::new(error).id("diff-binary-error")),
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

fn render_row(index: usize, row: Option<&BinaryRow>, selected: Option<u64>) -> AnyElement {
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
        line.child(side("binary-left-side", offset, &row.left, selected))
            .child(side("binary-right-side", offset, &row.right, selected))
            .into_any_element()
    } else {
        line.child(Label::new(format!("{offset:08X}")).id("binary-placeholder-offset"))
            .into_any_element()
    }
}

fn side(
    id: &'static str,
    offset: u64,
    cells: &[BinaryCell],
    selected: Option<u64>,
) -> impl IntoElement {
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
            let active = selected == Some(offset + column as u64);
            div()
                .id(("binary-byte", column))
                .w(px(14.0))
                .flex_shrink_0()
                .when(cell.changed, |cell| cell.bg(rgb(0x704b23)))
                .when(active, |cell| cell.bg(rgb(0x2662a0)))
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
                .child(Label::new(BinaryRow::ascii(cells)).id("binary-ascii")),
        )
}

#[cfg(test)]
mod tests {
    use super::{BinaryPresentation, LoadedBinary};
    use multi_launcher::diff::{
        binary_compare::{BinaryRow, BinaryViewModel},
        model::{BinaryCompareState, DiffView, PreparedPaths},
        settings::DiffConfigV1,
        text_compare::NavigationDirection,
        worker::CancellationToken,
    };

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
