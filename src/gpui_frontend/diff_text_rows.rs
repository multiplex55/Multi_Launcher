//! Virtualized side-by-side text results. Each comparison owns its scroll and
//! highlight state, including when a folder child is temporarily in front of it.
use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::diff::syntax::{HighlightKey, SyntaxCache, language_for_path};
use multi_launcher::diff::text_compare::ChangeImportance;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Viewport {
    fixed: gpui_kit::UniformListScrollHandle,
    wrapped: OnceCell<gpui_kit::ListState>,
    right_fixed: gpui_kit::UniformListScrollHandle,
    right_wrapped: OnceCell<gpui_kit::ListState>,
    colors: Rc<RefCell<Colors>>,
    horizontal_limits: [OnceCell<f32>; 2],
}

impl Viewport {
    pub(super) fn invalidate(&mut self) {
        // A file may have been replaced with different text at the same revision.
        // A worker for the previous contents must never publish into this cache.
        self.colors = Rc::default();
        self.horizontal_limits = Default::default();
        self.fixed.0.borrow_mut().deferred_scroll_to_item = None;
        self.right_fixed.0.borrow_mut().deferred_scroll_to_item = None;
        if let Some(state) = self.wrapped.get() {
            state.remeasure();
        }
        if let Some(state) = self.right_wrapped.get() {
            state.remeasure();
        }
    }

    fn wrapped_state(&self, count: usize) -> &ListState {
        Self::side_wrapped_state(&self.wrapped, count)
    }

    fn side_wrapped_state(cell: &OnceCell<ListState>, count: usize) -> &ListState {
        let state = cell.get_or_init(|| ListState::new(count, ListAlignment::Top, px(150.)));
        if state.item_count() != count {
            let mut anchor = state.logical_scroll_top();
            if anchor.item_ix >= count {
                anchor.item_ix = count.saturating_sub(1);
                anchor.offset_in_item = px(0.);
            }
            state.reset(count);
            state.scroll_to(anchor);
        }
        state
    }

    pub(super) fn reveal(&self, index: usize, count: usize, wrap: bool) {
        if index >= count {
            return;
        }
        if !wrap {
            self.fixed.scroll_to_item(index, ScrollStrategy::Nearest);
            self.right_fixed
                .scroll_to_item(index, ScrollStrategy::Nearest);
            return;
        }
        Self::reveal_wrapped(self.wrapped_state(count), index);
        Self::reveal_wrapped(Self::side_wrapped_state(&self.right_wrapped, count), index);
    }

    pub(super) fn align_vertical(&self, enabled: bool, driver: DiffSide, wrap: bool, count: usize) {
        // The shared list is the left viewport. When separating, start the
        // right viewport at the same position. When joining, keep the driver.
        let right_to_left = enabled && driver == DiffSide::Right;
        if wrap {
            let left = self.wrapped_state(count);
            let right = Self::side_wrapped_state(&self.right_wrapped, count);
            if right_to_left {
                left.scroll_to(right.logical_scroll_top());
            } else {
                right.scroll_to(left.logical_scroll_top());
            }
        } else {
            let left = self.fixed.0.borrow().base_handle.clone();
            let right = self.right_fixed.0.borrow().base_handle.clone();
            if right_to_left {
                left.set_offset(right.offset());
            } else {
                right.set_offset(left.offset());
            }
        }
    }

    fn reveal_wrapped(state: &ListState, index: usize) {
        let viewport = state.viewport_bounds();
        if let Some(bounds) = state.bounds_for_item(index)
            && bounds.size.height <= viewport.size.height
        {
            if bounds.top() < viewport.top() || bounds.bottom() > viewport.bottom() {
                state.scroll_to_reveal_item(index);
            }
        } else {
            // Unmeasured rows have no pixel height. Anchor by row so a distant
            // difference is rendered directly, including very tall wrapped lines.
            state.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        }
    }

    pub(super) fn rows(
        &self,
        id: u64,
        projection: Rc<Vec<usize>>,
        wrap: bool,
        sync_vertical: bool,
        split: f32,
        target: Option<TextNavigationTarget>,
        mount: MountIdentity,
        cx: &Context<DiffView>,
    ) -> AnyElement {
        let weights = pane_weights(split);
        let owner = cx.weak_entity();
        let body = if sync_vertical {
            self.list_rows(id, projection, wrap, None, mount, cx)
        } else {
            let panes = (0..2).map(|side| {
                let owner = owner.clone();
                div()
                    .id(("diff-text-pane", side))
                    .flex()
                    .flex_col()
                    .flex_basis(px(0.))
                    .flex_grow(weights[side])
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .on_scroll(move |event, window, app| {
                        if event.delta.pixel_delta(window.line_height()).y.is_zero() { return; }
                        let _ = owner.update(app, |view, cx| {
                            if view.callback_current(mount, window, cx)
                                && view.text_control_target().is_some_and(|target| target.id == id)
                                && let Some(comparison) = view.comparisons.get_mut(&id)
                            {
                                comparison.model.scroll.set_driver([DiffSide::Left, DiffSide::Right][side]);
                            }
                        });
                    })
                    .child(self.list_rows(id, projection.clone(), wrap, Some(side), mount, cx))
                    .into_any_element()
            }).collect::<Vec<_>>();
            let mut panes = panes;
            panes.insert(1, divider(usize::MAX, target, mount, &owner));
            div().flex().flex_1().min_h(px(0.)).w_full().children(panes).into_any_element()
        };
        let moving = owner.clone();
        let releasing = owner.clone();
        let pressing = owner.clone();
        let capture = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let pressing = pressing.clone();
                window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture { return; }
                    let Some(view) = pressing.upgrade() else { return };
                    if view.read(cx).comparisons.get(&id)
                        .is_some_and(|c| c.split_drag.is_some() || c.drag_selection.is_some())
                    {
                        view.update(cx, |view, cx| view.end_text_drag(mount, id, cx));
                    }
                });
                let moving = moving.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture { return; }
                    let Some(view) = moving.upgrade() else { return };
                    let active = view.read(cx).comparisons.get(&id).is_some_and(|c|
                        c.split_drag.is_some() || (!event.dragging() && c.drag_selection.is_some()));
                    if !active { return; }
                    view.update(cx, |view, cx| {
                        if event.dragging() {
                            view.move_text_split(mount, id, bounds, event.position, window, cx);
                        } else {
                            view.end_text_drag(mount, id, cx);
                        }
                    });
                });
                let releasing = releasing.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture || event.button != gpui::MouseButton::Left { return; }
                    let Some(view) = releasing.upgrade() else { return };
                    let active = view.read(cx).comparisons.get(&id)
                        .is_some_and(|c| c.split_drag.is_some() || c.drag_selection.is_some());
                    if active {
                        view.update(cx, |view, cx| {
                            view.move_text_split(mount, id, bounds, event.position, window, cx);
                            view.end_text_drag(mount, id, cx);
                        });
                    }
                });
            },
        ).absolute().inset_0();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(body)
            .child(capture)
            .into_any_element()
    }

    fn list_rows(
        &self,
        id: u64,
        projection: Rc<Vec<usize>>,
        wrap: bool,
        side: Option<usize>,
        mount: MountIdentity,
        cx: &Context<DiffView>,
    ) -> AnyElement {
        let count = projection.len();
        let owner = cx.weak_entity();
        let render = move |index, app: &App| {
            let view = owner.upgrade()?;
            let comparison = view.read(app).comparisons.get(&id)?;
            let index = *projection.get(index)?;
            row(comparison, id, index, side, mount, &owner, app)
        };
        if wrap {
            let state = if side == Some(1) {
                Self::side_wrapped_state(&self.right_wrapped, count)
            } else {
                self.wrapped_state(count)
            };
            gpui_kit::list(state.clone(), move |index, _, app| {
                render(index, app).unwrap_or_else(|| Empty.into_any_element())
            })
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .into_any_element()
        } else {
            let (identity, handle) = if side == Some(1) {
                ("diff-text-right-rows", &self.right_fixed)
            } else {
                ("diff-text-rows", &self.fixed)
            };
            gpui_kit::uniform_list(identity, count, move |range, _, app| {
                range
                    .filter_map(|index| render(index, app))
                    .collect::<Vec<_>>()
            })
            .track_scroll(handle)
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .into_any_element()
        }
    }
}

fn pane_weights(split: f32) -> [f32; 2] {
    // Plugin settings allow a wider range than restored session geometry.
    let left = if (0.1..=0.9).contains(&split) {
        split
    } else {
        0.5
    };
    [left, 1. - left]
}

fn row_status(kind: DiffRowKind, importance: ChangeImportance) -> &'static str {
    match kind {
        DiffRowKind::Equal => "",
        DiffRowKind::Modified if importance == ChangeImportance::Unimportant => "Rule match",
        DiffRowKind::Modified => "Changed",
        DiffRowKind::Deleted => "Left only",
        DiffRowKind::Inserted => "Right only",
        DiffRowKind::Ignored => "Ignored",
    }
}

fn divider(
    index: usize, target: Option<TextNavigationTarget>, mount: MountIdentity, owner: &WeakEntity<DiffView>,
) -> AnyElement {
    let owner = owner.clone();
    div()
        .id(("diff-text-divider", index))
        .w(px(6.)).min_h(px(25.)).self_stretch().flex_shrink_0()
        .bg(gpui::rgb(0x73777d))
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .role(Role::Group)
        .aria_label("Resize comparison panes")
        .when_some(target, |divider, target| divider.on_mouse_down(gpui::MouseButton::Left, move |_, window, app| {
            let _ = owner.update(app, |view, cx| view.begin_text_split(mount, target, window, cx));
        }))
        .into_any_element()
}

fn horizontal_extent(source: &str, lines: &[Range<usize>]) -> f32 {
    let mut widest = 0_f32;
    for range in lines {
        // Four columns per tab and wide Unicode glyphs bound the possible width.
        // Most short lines cannot exceed the largest line already measured.
        if range.len() as f32 * 36. <= widest { continue; }
        let Some(line) = source.get(range.clone()) else { continue };
        let width: f32 = line.chars().map(|c| match c {
            '\t' => 36.,
            c if c.is_ascii() => 9.,
            _ => 16.,
        }).sum();
        widest = widest.max(width);
    }
    widest + 32.
}

fn row(
    comparison: &Comparison,
    id: u64,
    index: usize,
    pane: Option<usize>,
    mount: MountIdentity,
    owner: &WeakEntity<DiffView>,
    app: &App,
) -> Option<AnyElement> {
    let model = &comparison.model;
    let row = model.comparison.as_ref()?.rows.get(index)?;
    let result = model.comparison.as_ref()?;
    let target = TextNavigationTarget {
        id,
        sources: [result.left_source_id, result.right_source_id],
        revisions: [result.left_revision, result.right_revision],
    };
    let status = row_status(row.kind, row.importance);
    let weights = pane_weights(model.splitter);
    let mut cells = [row.left, row.right]
        .into_iter()
        .enumerate()
        .filter(|(side, _)| pane.is_none_or(|pane| pane == *side))
        .map(|(side, line)| {
            let document = [&model.left, &model.right][side];
            let number = line.map_or_else(String::new, |i| (i + 1).to_string());
            let text = line
                .and_then(|i| comparison.lines[side].get(i))
                .and_then(|range| document.source().get(range.clone()))
                .unwrap_or("");
            let preview = preview(text);
            let display = if model.visible_whitespace {
                multi_launcher::diff::text_compare::visible_whitespace(text, model.visible_line_endings)
            } else { text.to_owned() };
            let mut styles = if let Some(line) = line.filter(|_| model.syntax && !model.visible_whitespace && !preview.is_empty()) {
                comparison
                    .viewport
                    .highlights(side, line, preview, model, owner, app)
            } else {
                Vec::new()
            };
            let side_kind = [DiffSide::Left, DiffSide::Right][side];
            let ranges = if side == 0 { &row.left_ranges } else { &row.right_ranges };
            styles = mark_intraline(styles, ranges, text, model.visible_whitespace, model.current_intraline, index, side_kind);
            let current_match = model.current_find_match.and_then(|i| model.find_matches.get(i))
                .is_some_and(|m| m.row == index && m.side == side_kind);
            let styled = StyledText::new(display).with_highlights(styles);
            let selected = line.is_some_and(|line| model.source_line_selection.is_some_and(|s|
                s.side == side_kind && s.source_id == document.source_id() && s.revision == document.revision
                    && (s.start..s.end).contains(&line)));
            let bookmarked = line.is_some_and(|line| document.is_bookmarked(line));
            let anchored = line.is_some_and(|line| model.manual_alignments.binary_search_by_key(&line, |anchor| {
                if side == 0 { anchor.left_line } else { anchor.right_line }
            }).is_ok());
            let pending_anchor = line.is_some_and(|line| model.pending_alignment.is_some_and(|pending|
                pending.side == side_kind && pending.source_id == document.source_id()
                    && pending.revision == document.revision && pending.source_line == line));
            let horizontal = model.scroll.offsets(side_kind).0;
            let scroll_owner = owner.clone();
            let down_owner = owner.clone();
            let move_owner = owner.clone();
            div()
                .id(["diff-result-left", "diff-result-right"][side])
                .flex()
                .flex_basis(px(0.))
                .flex_grow(if pane.is_some() { 1. } else { weights[side] })
                .min_w(px(0.))
                .overflow_hidden()
                .gap_1()
                .when(selected || current_match, |cell| cell.bg(app.theme().list_active))
                .when_some(line, |cell, line| cell
                    .role(Role::Group)
                    .aria_label(format!("{} line {}", if side == 0 { "Left" } else { "Right" }, line + 1)))
                .when(!model.wrap, |cell| cell.on_scroll(move |event, window, app| {
                    let delta = event.delta.pixel_delta(window.line_height());
                    let dx = if event.modifiers.shift && delta.x.is_zero() { delta.y } else { delta.x };
                    if dx.is_zero() { return; }
                    let _ = scroll_owner.update(app, |view, cx| {
                        if !view.callback_current(mount, window, cx) || view.text_control_target() != Some(target) {
                            return;
                        }
                        let Some(comparison) = view.comparisons.get_mut(&id) else { return };
                        let source = if side == 0 { comparison.model.left.source() } else { comparison.model.right.source() };
                        let limit = *comparison.viewport.horizontal_limits[side].get_or_init(||
                            horizontal_extent(source, &comparison.lines[side]));
                        let scroll = &mut comparison.model.scroll;
                        let (x, y) = scroll.offsets(side_kind);
                        let x = (x - dx.as_f32()).clamp(0., limit);
                        scroll.drive(side_kind, x, y, 25., false);
                        cx.notify();
                    });
                    if event.modifiers.shift || dx.as_f32().abs() >= delta.y.as_f32().abs() {
                        app.stop_propagation();
                    }
                }))
                .when_some(line, |cell, line| cell
                    .on_mouse_down(gpui::MouseButton::Left, move |event, window, app| {
                        let _ = down_owner.update(app, |view, cx| view.select_text_line(
                            mount, target, index, side_kind, line, event.modifiers.shift, true, window, cx));
                    })
                    .on_mouse_move(move |event, window, app| {
                        if !event.dragging() { return; }
                        let Some(view) = move_owner.upgrade() else { return };
                        if !view.read(app).comparisons.get(&id)
                            .is_some_and(|c| c.drag_selection == Some((target, side_kind))) { return; }
                        view.update(app, |view, cx| view.select_text_line(
                            mount, target, index, side_kind, line, true, false, window, cx));
                    }))
                .when(side == 0, |cell| cell.child(div().w(px(72.)).flex_shrink_0().child(Label::new(status))))
                .child(
                    div()
                        .max_w(gpui::relative(0.4))
                        .w(px(56.))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(Label::new(format!("{}{}{}", if bookmarked { "★" } else { "" },
                            if anchored || pending_anchor { "↔" } else { "" }, number)).truncate()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .flex()
                        .when(model.wrap, |cell| cell.whitespace_normal())
                        .when(!model.wrap, |cell| cell.whitespace_nowrap())
                        .child(div().font_family("Consolas")
                            .when(!model.wrap, |text| text.flex_shrink_0().min_w_full().ml(px(-horizontal)))
                            .child(styled)),
                ).into_any_element()
        }).collect::<Vec<_>>();
    if pane.is_none() {
        cells.insert(1, divider(index, Some(target), mount, owner));
    }
    Some(
        div()
            .id(("diff-text-row", index))
            .when(model.current_row == Some(index), |row| {
                row.bg(app.theme().list_active)
                    .role(Role::Group)
                    .aria_label(format!("Current comparison row {}", index + 1))
            })
            .flex()
            .w_full()
            .min_h(px(25.))
            .when(model.wrap, |row| row.items_start())
            .when(!model.wrap, |row| row.items_center().h(px(25.)))
            .children(cells)
            .into_any_element(),
    )
}

fn preview(text: &str) -> &str {
    let end = text.char_indices().nth(512).map_or(text.len(), |(end, _)| end);
    &text[..end]
}

fn mark_intraline(
    styles: Vec<(Range<usize>, HighlightStyle)>,
    ranges: &[multi_launcher::diff::text_compare::IntralineRange],
    text: &str,
    visible_whitespace: bool,
    current: Option<multi_launcher::diff::text_compare::IntralineLocation>,
    row: usize,
    side: DiffSide,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let changes: Vec<_> = ranges
        .iter()
        .enumerate()
        .filter_map(|(index, range)| {
            let mut bytes = range.byte_start..range.byte_end.min(text.len());
            if visible_whitespace {
                let start = text.get(..bytes.start)?;
                let end = text.get(..bytes.end)?;
                bytes = multi_launcher::diff::text_compare::visible_whitespace(start, false).len()
                    ..multi_launcher::diff::text_compare::visible_whitespace(end, false).len();
            }
            (!bytes.is_empty() && (visible_whitespace || text.get(bytes.clone()).is_some()))
                .then_some((index, bytes))
        })
        .collect();
    let mut boundaries = Vec::new();
    for (range, _) in &styles {
        boundaries.extend([range.start, range.end]);
    }
    for (_, range) in &changes {
        boundaries.extend([range.start, range.end]);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    boundaries
        .windows(2)
        .filter_map(|pair| {
            let range = pair[0]..pair[1];
            let style = styles
                .iter()
                .find(|(span, _)| span.start <= range.start && span.end >= range.end)
                .map(|(_, style)| *style);
            let change = changes
                .iter()
                .find(|(_, span)| span.start <= range.start && span.end >= range.end);
            if style.is_none() && change.is_none() {
                return None;
            }
            let mut style = style.unwrap_or_default();
            if let Some((index, _)) = change {
                let active = current
                    .is_some_and(|loc| loc.row == row && loc.side == side && loc.range == *index);
                style.background_color =
                    Some(gpui::rgba(if active { 0xf2a43a99 } else { 0xd08d4055 }).into());
            }
            Some((range, style))
        })
        .collect()
}

type Key = (usize, usize, bool);
type Spans = Vec<(Range<usize>, [u8; 3])>;

#[derive(Default)]
struct Colors {
    queued: HashMap<Key, String>,
    running: bool,
    ready: HashMap<Key, Spans>,
    order: VecDeque<Key>,
}

impl Viewport {
    fn highlights(
        &self,
        side: usize,
        line: usize,
        text: &str,
        model: &TextViewModel,
        owner: &WeakEntity<DiffView>,
        app: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let paths = [model.left_path.as_ref(), model.right_path.as_ref()];
        if paths[side].and_then(|path| path.extension()).is_none() {
            return Vec::new();
        }
        let dark = matches!(
            appearance::current(app).appearance,
            multi_launcher::gui::theme::ResolvedAppearance::Dark
        );
        let key = (side, line, dark);
        let mut cache = self.colors.borrow_mut();
        if let Some(spans) = cache.ready.get(&key) {
            return spans
                .iter()
                .map(|(range, [r, g, b])| {
                    (
                        range.clone(),
                        HighlightStyle {
                            color: Some(gpui::rgb(u32::from_be_bytes([0, *r, *g, *b])).into()),
                            ..Default::default()
                        },
                    )
                })
                .collect();
        }
        if cache.running || cache.queued.len() >= 128 {
            return Vec::new();
        }
        let first = cache.queued.is_empty();
        cache.queued.entry(key).or_insert_with(|| text.to_owned());
        if first {
            // Collect this layout pass into one bounded job. Syntax parsing and
            // theme loading stay off the UI thread even on the first file open.
            let weak = Rc::downgrade(&self.colors);
            let owner = owner.clone();
            let paths = paths.map(|p| p.cloned());
            let revisions = [model.left.revision, model.right.revision];
            app.spawn(async move |cx| {
                let Some(cache) = weak.upgrade() else { return };
                let batch = {
                    let mut cache = cache.borrow_mut();
                    cache.running = true;
                    std::mem::take(&mut cache.queued)
                };
                drop(cache);
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let languages = paths.map(|p| language_for_path(p.as_deref()));
                        let mut caches = [SyntaxCache::default(), SyntaxCache::default()];
                        batch
                            .into_iter()
                            .map(|(key @ (side, line, dark), text)| {
                                let spans = highlight(
                                    &mut caches[side],
                                    &languages[side],
                                    revisions[side],
                                    line,
                                    dark,
                                    &text,
                                );
                                (key, spans)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let Some(cache) = weak.upgrade() else { return };
                let mut cache = cache.borrow_mut();
                cache.running = false;
                for (key, spans) in result {
                    cache.ready.insert(key, spans);
                    cache.order.push_back(key);
                    if cache.order.len() > 1024
                        && let Some(old) = cache.order.pop_front()
                    {
                        cache.ready.remove(&old);
                    }
                }
                drop(cache);
                let _ = owner.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        Vec::new()
    }
}

fn highlight(
    cache: &mut SyntaxCache,
    language: &str,
    revision: u64,
    line: usize,
    dark: bool,
    text: &str,
) -> Spans {
    if language == "Plain Text" {
        return Vec::new();
    }
    let key = HighlightKey {
        revision,
        language: language.into(),
        line,
        theme: if dark {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        }
        .into(),
    };
    let mut start = 0;
    cache
        .line(key, text)
        .iter()
        .filter_map(|fragment| {
            let end = start + fragment.text.len();
            let range = start..end;
            start = end;
            (!range.is_empty() && text.get(range.clone()) == Some(fragment.text.as_str()))
                .then_some((range, fragment.rgb))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{SyntaxCache, Viewport, highlight, mark_intraline, pane_weights, preview};

    #[test]
    fn intraline_marks_preserve_utf8_boundaries_and_visible_whitespace() {
        use multi_launcher::diff::model::DiffSide;
        use multi_launcher::diff::text_compare::{IntralineLocation, IntralineRange};

        let ranges = [IntralineRange {
            grapheme_start: 1,
            grapheme_end: 4,
            byte_start: 1,
            byte_end: 4,
        }];
        let source = "a \tbé";
        let display = multi_launcher::diff::text_compare::visible_whitespace(source, false);
        let styles = mark_intraline(
            Vec::new(),
            &ranges,
            source,
            true,
            Some(IntralineLocation {
                row: 3,
                side: DiffSide::Left,
                range: 0,
            }),
            3,
            DiffSide::Left,
        );
        assert_eq!(styles.len(), 1);
        assert_eq!(&display[styles[0].0.clone()], "·→   b");
        assert!(styles[0].1.background_color.is_some());
    }

    #[test]
    fn intraline_drops_ranges_outside_the_preview() {
        use multi_launcher::diff::model::DiffSide;
        use multi_launcher::diff::text_compare::IntralineRange;
        let ranges = [IntralineRange {
            grapheme_start: 0,
            grapheme_end: 1,
            byte_start: 1,
            byte_end: 2,
        }];
        assert!(
            mark_intraline(Vec::new(), &ranges, "é", false, None, 0, DiffSide::Left).is_empty()
        );
    }

    #[test]
    fn diff_text_reveal_anchors_unmeasured_rows_across_count_changes() {
        let viewport = Viewport::default();
        viewport.reveal(0, 0, true);
        assert!(viewport.wrapped.get().is_none());
        viewport.reveal(999, 1000, true);
        let state = viewport.wrapped.get().unwrap();
        assert_eq!(state.logical_scroll_top().item_ix, 999);
        viewport.reveal(1000, 1000, true);
        assert_eq!(state.logical_scroll_top().item_ix, 999);
        assert_eq!(viewport.wrapped_state(5).logical_scroll_top().item_ix, 4);
        viewport.reveal(1, 3, true);
        assert_eq!(state.item_count(), 3);
        assert_eq!(state.logical_scroll_top().item_ix, 1);
        assert!(viewport.fixed.0.borrow().deferred_scroll_to_item.is_none());
    }

    #[test]
    fn diff_text_fixed_reveal_is_bounded_and_retired_on_replacement() {
        let mut viewport = Viewport::default();
        viewport.reveal(7, 7, false);
        assert!(viewport.fixed.0.borrow().deferred_scroll_to_item.is_none());
        viewport.reveal(6, 7, false);
        let request = viewport.fixed.0.borrow().deferred_scroll_to_item.unwrap();
        assert_eq!(request.item_index, 6);
        assert!(matches!(request.strategy, super::ScrollStrategy::Nearest));
        assert!(viewport.wrapped.get().is_none());
        viewport.invalidate();
        assert!(viewport.fixed.0.borrow().deferred_scroll_to_item.is_none());
    }

    #[test]
    fn diff_text_rule_matches_are_distinct_from_changes_and_explicit_ignores() {
        use super::{ChangeImportance::*, DiffRowKind, row_status};
        assert_eq!(row_status(DiffRowKind::Modified, Unimportant), "Rule match");
        assert_eq!(row_status(DiffRowKind::Modified, Important), "Changed");
        assert_eq!(row_status(DiffRowKind::Ignored, Equal), "Ignored");
    }

    #[test]
    fn diff_text_pane_weights_keep_both_plugin_extremes() {
        for split in [0.1, 0.5, 0.9] {
            let [left, right] = pane_weights(split);
            assert_eq!(left, split);
            assert_eq!(left + right, 1.);
        }
        for invalid in [f32::NAN, 0.0, 1.] {
            assert_eq!(pane_weights(invalid), [0.5, 0.5]);
        }
    }

    #[test]
    fn diff_text_preview_stays_unicode_bounded_before_syntax_layout() {
        let source = "🙂".repeat(512);
        assert_eq!(preview(&source), source);
        assert_eq!(preview(&format!("{source}more")), source);
    }

    #[::core::prelude::v1::test]
    fn diff_text_horizontal_extent_includes_long_lines_tabs_and_unicode() {
        use super::horizontal_extent;
        let source = format!("a\t🙂\n{}", "x".repeat(1200));
        let ranges = [0..6, 7..source.len()];
        assert!(horizontal_extent(&source, &ranges) > 4096.);
        assert_eq!(horizontal_extent("a\t🙂", &[0..6]), 9. + 36. + 16. + 32.);
    }

    #[test]
    fn diff_text_syntax_maps_utf8_source_ranges_and_skips_plain_text() {
        let text = "fn café() { let n = 42; }";
        let mut cache = SyntaxCache::default();
        assert!(highlight(&mut cache, "Plain Text", 0, 0, false, text).is_empty());
        let spans = highlight(&mut cache, "Rust", 0, 0, false, text);
        assert_eq!(
            spans
                .iter()
                .map(|(range, _)| &text[range.clone()])
                .collect::<String>(),
            text
        );
        assert!(spans.windows(2).any(|pair| pair[0].1 != pair[1].1));
    }
}
