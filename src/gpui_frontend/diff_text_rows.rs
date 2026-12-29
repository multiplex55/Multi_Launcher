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
    colors: Rc<RefCell<Colors>>,
}

impl Viewport {
    pub(super) fn invalidate(&mut self) {
        // A file may have been replaced with different text at the same revision.
        // A worker for the previous contents must never publish into this cache.
        self.colors = Rc::default();
        self.fixed.0.borrow_mut().deferred_scroll_to_item = None;
        if let Some(state) = self.wrapped.get() {
            state.remeasure();
        }
    }

    fn wrapped_state(&self, count: usize) -> &ListState {
        let state = self
            .wrapped
            .get_or_init(|| ListState::new(count, ListAlignment::Top, px(150.)));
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
            return;
        }
        let state = self.wrapped_state(count);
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
        count: usize,
        wrap: bool,
        cx: &Context<DiffView>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let render = move |index, app: &App| {
            let view = owner.upgrade()?;
            let comparison = view.read(app).comparisons.get(&id)?;
            row(comparison, index, &owner, app)
        };
        if wrap {
            let state = self.wrapped_state(count);
            gpui_kit::list(state.clone(), move |index, _, app| {
                render(index, app).unwrap_or_else(|| Empty.into_any_element())
            })
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .into_any_element()
        } else {
            gpui_kit::uniform_list("diff-text-rows", count, move |range, _, app| {
                range
                    .filter_map(|index| render(index, app))
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.fixed)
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

fn row(
    comparison: &Comparison,
    index: usize,
    owner: &WeakEntity<DiffView>,
    app: &App,
) -> Option<AnyElement> {
    let model = &comparison.model;
    let row = model.comparison.as_ref()?.rows.get(index)?;
    let status = row_status(row.kind, row.importance);
    let weights = pane_weights(comparison.settings.pane_split);
    let cells = [row.left, row.right]
        .into_iter()
        .enumerate()
        .map(|(side, line)| {
            let document = [&model.left, &model.right][side];
            let number = line.map_or_else(String::new, |i| (i + 1).to_string());
            let text = line
                .and_then(|i| comparison.lines[side].get(i))
                .and_then(|range| document.source().get(range.clone()))
                .unwrap_or("");
            let preview = preview(text);
            let styles = if let Some(line) = line.filter(|_| model.syntax && !preview.is_empty()) {
                comparison
                    .viewport
                    .highlights(side, line, &preview, model, owner, app)
            } else {
                Vec::new()
            };
            let styled = StyledText::new(preview).with_highlights(styles);
            div()
                .id(["diff-result-left", "diff-result-right"][side])
                .flex()
                .flex_basis(px(0.))
                .flex_grow(weights[side])
                .min_w(px(0.))
                .overflow_hidden()
                .gap_1()
                .child(
                    div()
                        .max_w(gpui::relative(0.4))
                        .w(px(42.))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(Label::new(number).truncate()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(model.wrap, |cell| cell.whitespace_normal())
                        .when(!model.wrap, |cell| cell.whitespace_nowrap().text_ellipsis())
                        .child(styled),
                )
        });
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
            .gap_2()
            .when(model.wrap, |row| row.items_start())
            .when(!model.wrap, |row| row.items_center().h(px(25.)))
            .child(div().w(px(80.)).flex_shrink_0().child(Label::new(status)))
            .children(cells)
            .into_any_element(),
    )
}

fn preview(text: &str) -> String {
    match text.char_indices().nth(512) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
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
    use super::{SyntaxCache, Viewport, highlight, pane_weights, preview};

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
        assert_eq!(preview(&format!("{source}more")), format!("{source}…"));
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
