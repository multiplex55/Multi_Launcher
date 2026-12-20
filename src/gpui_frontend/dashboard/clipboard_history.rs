//! Watched, read-only Dashboard Clipboard History and exact row copy receipts.
use super::*;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use multi_launcher::clipboard_modify::clipboard::ClipboardBackend;
use multi_launcher::common::json_watch::{JsonWatcher, watch_json};
use multi_launcher::common::persistence::LoadState;
use multi_launcher::dashboard::widgets::clipboard_history_widget_action;
use multi_launcher::plugins::clipboard::{
    GuardedHistoryOutcome, clipboard_version, copy_history_if_unchanged, load_history_typed,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

pub(super) fn recent_widget(settings: &serde_json::Value) -> Widget {
    use multi_launcher::dashboard::widgets::ClipboardRecentWidget;
    // The registry exports the widget constructor, but not its config type.
    // Infer that type so serde and the default count stay owned by stock.
    fn decode<C: serde::de::DeserializeOwned + Default>(
        _: fn(C) -> ClipboardRecentWidget, settings: &serde_json::Value,
    ) -> (C, bool) {
        match serde_json::from_value(settings.clone()) {
            Ok(config) => (config, true),
            Err(_) => (C::default(), false),
        }
    }
    let (config, valid) = decode(ClipboardRecentWidget::new, settings);
    Widget::ClipboardRecent { count: config.count, valid }
}

impl Widget {
    pub(super) fn clipboard_count(&self) -> Option<usize> {
        match self {
            Self::ClipboardRecent { count, .. } => Some(*count),
            Self::ClipboardSnippets(config) => Some(config.clipboard_count),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct Snapshot {
    rows: Arc<Vec<String>>,
    stamp: (u64, u64),
}

impl Snapshot {
    pub(super) fn rows_with_version(&self) -> ((u64, u64), Arc<Vec<String>>) {
        (self.stamp, self.rows.clone())
    }
}

pub(super) struct Watch {
    path: PathBuf,
    epoch: Arc<AtomicU64>,
    published: Arc<Mutex<Option<Snapshot>>>,
    watcher: Option<JsonWatcher>,
    observed: Option<(u64, u64)>,
}

impl Watch {
    pub(super) fn new(path: PathBuf, epoch: Arc<AtomicU64>, published: Arc<Mutex<Option<Snapshot>>>) -> Self {
        Self { path, epoch, published, watcher: None, observed: None }
    }

    pub(super) fn refresh(&mut self, needed: bool, sender: &SyncSender<()>, active: &Arc<AtomicBool>) {
        if !needed {
            if self.watcher.take().is_some() {
                self.epoch.fetch_add(1, Ordering::AcqRel);
                self.observed = None;
                *self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            }
            return;
        }
        if self.watcher.is_none() {
            let active = active.clone();
            let sender = sender.clone();
            let epoch = self.epoch.clone();
            self.watcher = watch_json(&self.path, move || {
                if active.load(Ordering::Acquire) {
                    epoch.fetch_add(1, Ordering::AcqRel);
                    let _ = sender.try_send(());
                }
            }).ok();
            if self.watcher.is_none() {
                return;
            }
        }
        let stamp = (self.epoch.load(Ordering::Acquire), clipboard_version());
        if self.observed == Some(stamp) {
            return;
        }
        self.observed = Some(stamp);
        let rows = match load_history_typed(&self.path) {
            Ok(LoadState::Loaded(rows)) => Some(rows),
            Ok(LoadState::Missing | LoadState::Empty) => Some(Vec::new()),
            Err(_) => None,
        };
        let current = (self.epoch.load(Ordering::Acquire), clipboard_version());
        if current != stamp {
            let _ = sender.try_send(());
            return;
        }
        *self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = rows.map(|rows| Snapshot {
            rows: Arc::new(rows), stamp,
        });
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct CopyOrigin {
    source: Arc<Source>,
    selection: Selection,
    slot: Option<SlotIdentity>,
    generation: u64,
    epoch: u64,
    revision: u64,
}

#[derive(Clone)]
struct Selection {
    painted: Snapshot,
    index: usize,
}

impl Selection {
    fn copy(&self, path: &std::path::Path, backend: &dyn ClipboardBackend, current: &dyn Fn() -> bool) -> GuardedHistoryOutcome {
        copy_history_if_unchanged(path, &self.painted.rows, self.index, backend, current)
    }
}

impl CopyOrigin {
    pub(in crate::gpui_frontend) fn is_radial(&self) -> bool { self.slot.is_none() }

    pub(in crate::gpui_frontend) fn radial(source: Arc<Source>, stamp: (u64, u64), index: usize, text: &str) -> Option<Self> {
        let painted = source.current_clipboard_history()?;
        if painted.stamp != stamp || painted.rows.get(index).map(String::as_str) != Some(text) {
            return None;
        }
        Some(Self { source, selection: Selection { painted, index }, slot: None, generation: 0, epoch: 0, revision: 0 })
    }

    pub(in crate::gpui_frontend) fn index(&self) -> usize { self.selection.index }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        let Some(identity) = &self.slot else { return self.current_snapshot(); };
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation && snapshot.slots.iter().any(|slot| {
                &slot.identity == identity
                    && slot.widget.clipboard_count().is_some_and(|count| self.index() < count)
            })
        })
    }

    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.layout_current() && self.current_snapshot()
    }

    fn current_snapshot(&self) -> bool {
        self.source.current_clipboard_history().is_some_and(|live| {
            live.stamp == self.selection.painted.stamp && Arc::ptr_eq(&live.rows, &self.selection.painted.rows)
        })
    }

    pub(in crate::gpui_frontend) fn copy(&self, backend: &dyn ClipboardBackend, current: &dyn Fn() -> bool) -> GuardedHistoryOutcome {
        self.selection.copy(&self.source.clipboard_path, backend, current)
    }
}

impl Source {
    pub(super) fn current_clipboard_history(&self) -> Option<Snapshot> {
        let published = self.clipboard_history.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let stamp = (self.clipboard_epoch.load(Ordering::Acquire), clipboard_version());
        published.as_ref().filter(|snapshot| snapshot.stamp == stamp).cloned()
    }
}

fn preview(text: &str) -> String {
    let trimmed = text.trim();
    const MAX_BYTES: usize = 60;
    if trimmed.len() <= MAX_BYTES {
        return trimmed.to_owned();
    }
    let end = trimmed.floor_char_boundary(MAX_BYTES);
    format!("{}…", &trimmed[..end])
}

const THIN_THUMB: f32 = 2.0;
const HOVERED_THUMB: f32 = 10.0;
const THIN_THUMB_OPACITY: f32 = 0.6;

#[derive(Clone)]
struct ClipboardDragScrollHandle {
    scroll: ScrollHandle,
    drag_in_progress: Rc<Cell<bool>>,
}

impl ScrollbarHandle for ClipboardDragScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.scroll.set_offset(offset);
    }

    fn content_size(&self) -> Size<Pixels> {
        (self.scroll.max_offset() + self.scroll.bounds().size.into()).into()
    }

    fn start_drag(&self) {
        self.drag_in_progress.set(true);
    }

    fn end_drag(&self) {
        self.drag_in_progress.set(false);
    }
}

fn clipboard_scrollbar<H: ScrollbarHandle + Clone>(scroll: &H, foreground: Hsla) -> Scrollbar {
    // Match the stock floating thumb at rest and on thumb hover/drag.
    // Track width, inset and minimum length also affect hit testing.
    Scrollbar::new(scroll).viewport_from_layout().styles(|styles| {
        styles
            .thumb(|thumb| thumb.width(px(THIN_THUMB)).bg(foreground.opacity(THIN_THUMB_OPACITY)))
            .thumb_hover(|thumb| thumb.width(px(HOVERED_THUMB)).bg(foreground))
            .thumb_active(|thumb| thumb.width(px(HOVERED_THUMB)).bg(foreground))
    })
}

pub(super) fn card_viewport(
    overflow: OverflowMode, scroll: &ScrollHandle, drag_in_progress: &Rc<Cell<bool>>, slot_index: usize, foreground: Hsla,
    content: impl IntoIterator<Item = AnyElement>,
) -> Stateful<Div> {
    let panel = div().id(("dashboard-clipboard-body", slot_index)).relative()
        .flex().flex_col().flex_1().min_h_0().min_w_0().overflow_hidden();
    let viewport = div().id("dashboard-clipboard-body-viewport")
        .flex().flex_col().flex_1().min_h_0().min_w_0().children(content);
    if overflow == OverflowMode::Clip {
        return panel.child(viewport.overflow_hidden());
    }
    let always = overflow == OverflowMode::Scroll;
    let hover_group = SharedString::from(format!("dashboard-clipboard-scroll-{slot_index}"));
    let drag_aware_scroll = ClipboardDragScrollHandle {
        scroll: scroll.clone(),
        drag_in_progress: drag_in_progress.clone(),
    };
    let max_offset = scroll.max_offset();
    let mut bars = clipboard_scrollbar(&drag_aware_scroll, foreground);
    let resting_thumb = foreground.opacity(THIN_THUMB_OPACITY);
    if always {
        bars = bars.mode(ScrollbarMode::Always);
    }
    let is_dragging = drag_in_progress.get();
    let mut scrollbar_overlay = div().absolute().inset_0();
    if always {
        // Keep the thumb visible over the body and during a captured drag that
        // crosses the card edge; hide it once the drag ends outside the card.
        if is_dragging {
            scrollbar_overlay = scrollbar_overlay.opacity(1.0);
        } else {
            scrollbar_overlay = scrollbar_overlay
                .opacity(0.0)
                .group_hover(hover_group.clone(), |overlay| overlay.opacity(1.0));
        }
    }
    scrollbar_overlay = scrollbar_overlay.child(bars);
    panel.group(hover_group.clone())
        .child(viewport.overflow_scroll().track_scroll(scroll))
        .child(scrollbar_overlay)
        // Stock AlwaysVisible allocates no-travel thumbs, but its floating
        // style paints them only while the body is hovered.
        .when(always && max_offset.x == px(0.0), |panel| {
            panel.child(div().absolute().left_0().right_0().bottom_0().h(px(THIN_THUMB))
                .group_hover(hover_group.clone(), |rail| rail.bg(resting_thumb)))
        })
        .when(always && max_offset.y == px(0.0), |panel| {
            panel.child(div().absolute().right_0().top_0().bottom_0().w(px(THIN_THUMB))
                .group_hover(hover_group, |rail| rail.bg(resting_thumb)))
        })
}

fn bounded_offset(offset: Point<Pixels>, limit: Point<Pixels>) -> Point<Pixels> {
    point(offset.x.clamp(-limit.x, Pixels::ZERO), offset.y.clamp(-limit.y, Pixels::ZERO))
}

fn inner_wheel_consumed(before: Point<Pixels>, after: Point<Pixels>, limit: Point<Pixels>) -> bool {
    bounded_offset(before, limit) != bounded_offset(after, limit)
}

impl RootWindow {
    pub(super) fn dashboard_clipboard_history_tile(
        &self, slot: &Slot, generation: u64,
        epoch: u64, revision: u64, scroll: &ScrollHandle, cx: &Context<Self>,
    ) -> AnyElement {
        let Some(count) = slot.widget.clipboard_count() else {
            return gpui::Empty.into_any_element();
        };
        let standalone = matches!(&slot.widget, Widget::ClipboardRecent { .. });
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let Some(painted) = self.dashboard_source.current_clipboard_history().filter(|snapshot| !snapshot.rows.is_empty()) else {
            return if standalone {
                Label::new("No clipboard history.").text_size(px(metrics.body_text_size)).into_any_element()
            } else {
                gpui::Empty.into_any_element()
            };
        };
        let foreground = appearance::to_hsla(theme.palette.primary_text);
        let inner_scroll = scroll.clone();
        let before_wheel = Rc::new(Cell::new(None));
        let before_capture = before_wheel.clone();
        let capture_scroll = scroll.clone();
        let capture = canvas(|_, _, _| (), move |_, _, window, _| {
            let before_capture = before_capture.clone();
            let capture_scroll = capture_scroll.clone();
            window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                if phase == gpui::DispatchPhase::Capture {
                    before_capture.set(Some(capture_scroll.offset()));
                }
            });
        }).absolute().inset_0();
        let history = div().id("dashboard-clipboard-history-rows")
            .flex().flex_col().flex_1().min_h_0().min_w_0().items_start()
            .gap(px(metrics.item_spacing_y)).overflow_scroll().track_scroll(scroll)
            .on_scroll(move |_, _, app| {
                // Div's built-in bubble handler has already applied its own
                // wheel conversion and axis policy. Compare the real movement.
                let after = inner_scroll.offset();
                let limit = inner_scroll.max_offset();
                let clamped = bounded_offset(after, limit);
                if clamped != after {
                    inner_scroll.set_offset(clamped);
                }
                if before_wheel.take().is_some_and(|before| inner_wheel_consumed(before, after, limit)) {
                    app.stop_propagation();
                }
            })
            .children(painted.rows.iter().take(count).enumerate().map(|(index, text)| {
                let origin = CopyOrigin { source: self.dashboard_source.clone(), selection: Selection { painted: painted.clone(), index }, slot: Some(slot.identity.clone()), generation, epoch, revision };
                Button::new(("dashboard-clipboard-history-row", index)).label(preview(text))
                    .tooltip(SharedString::from(text.clone())).small().flex_shrink_0()
                    .h(px(metrics.row_min_height)).px(px(metrics.button_padding_x)).tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.start_dashboard_clipboard_copy(clipboard_history_widget_action(origin.index()).action, origin.clone(), window, cx);
                    }))
            }));
        // egui's inner clipboard list does not shrink to its rows. Its group
        // consumes one body viewport before the following Snippets section.
        div().id("dashboard-clipboard-history").h_full().flex_shrink_0()
            .flex().flex_col().gap(px(metrics.item_spacing_y))
            .when(!standalone, |group| group.child(Label::new("Clipboard").text_size(px(metrics.body_text_size))))
            .child(div().id("dashboard-clipboard-history-list").relative()
                .flex().flex_col().flex_1().min_h_0().min_w_0().overflow_hidden()
                .child(history)
                .child(capture)
                .child(div().absolute().inset_0().child(clipboard_scrollbar(scroll, foreground))))
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn dashboard_clipboard_history_origin_current(
        &self, origin: &CopyOrigin, window: &Window, cx: &App,
    ) -> bool {
        Arc::ptr_eq(&self.dashboard_source, &origin.source) && origin.layout_current()
            && origin.slot.as_ref().is_none_or(|slot| self.dashboard_action_current(origin.generation, slot, origin.epoch, origin.revision, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{CopyOrigin, HashWakeSignal, Source, Widget};
    use multi_launcher::common::atomic_file::save_atomic_replaceable;
    use super::{GuardedHistoryOutcome, Selection, Snapshot, inner_wheel_consumed, point, preview, px};
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fake(Mutex<Vec<String>>);
    impl ClipboardBackend for Fake {
        fn read_text(&self) -> Result<String, ClipboardError> { panic!("copy must not read clipboard") }
        fn write_text(&self, value: &str) -> Result<(), ClipboardError> {
            self.0.lock().unwrap().push(value.to_owned());
            Ok(())
        }
    }

    fn selection() -> Selection {
        let prefix = format!("{}猫", "x".repeat(59));
        let rows = vec![format!("{prefix} first"), format!("{prefix} second")];
        Selection { painted: Snapshot { rows: Arc::new(rows), stamp: (1, 1) }, index: 1 }
    }

    #[test]
    fn dashboard_clipboard_recent_projects_stock_defaults_and_live_count_changes() {
        use super::super::{DashboardLayout, WidgetRegistry, project, retain_widget_runtime_config};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"id":"recent","widget":"clipboard_recent","row":0,"col":0,"settings":{}},
            {"widget":"clipboard_snippets","row":1,"col":0,"settings":{"clipboard_count":3}}
        ]}"#).unwrap();
        let mut layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let mut slots = project(&layout);
        assert_eq!(slots.len(), 2);
        assert!(matches!(slots[0].widget, Widget::ClipboardRecent { count: 6, .. }));
        for (setting, expected) in [(serde_json::json!(2), 2), (serde_json::json!("bad"), 2), (serde_json::json!(0), 0)] {
            layout.slots[0].settings = serde_json::json!({"count": setting});
            layout.slots[1].settings = serde_json::json!({"clipboard_count": 1});
            let mut next = project(&layout);
            let retained = retain_widget_runtime_config(&slots, &mut next);
            assert_eq!(retained, vec![(slots[1].identity.clone(), next[1].identity.clone())]);
            assert_eq!(next[0].widget.clipboard_count(), Some(expected));
            assert_eq!(next[1].widget.clipboard_count(), Some(3));
            slots = next;
        }
    }

    #[test]
    fn dashboard_clipboard_recent_watches_alone_and_revokes_stale_copy_authority() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let history = dir.path().join("clipboard_history.json");
        std::fs::write(&path, br#"{"slots":[{"id":"same","widget":"clipboard_recent","row":0,"col":0,"settings":{"count":1}}]}"#).unwrap();
        std::fs::write(&history, br#"["full text","out of range"]"#).unwrap();
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.enabled = true;
        settings.show_when_query_empty = true;
        settings.config_path = Some(path.to_string_lossy().into_owned());
        let source = Arc::new(Source::start(settings, true, history, Arc::new(HashWakeSignal::default())));
        let wait = |predicate: &dyn Fn(&super::super::Snapshot) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(snapshot) = source.snapshot().filter(|snapshot| predicate(snapshot)) {
                    break snapshot;
                }
                assert!(std::time::Instant::now() < deadline, "Dashboard worker did not publish");
                std::thread::yield_now();
            }
        };
        let first = wait(&|snapshot| snapshot.slots.len() == 1);
        let painted = source.current_clipboard_history().unwrap();
        let (stamp, rows) = source.radial_clipboard_rows().unwrap();
        assert_eq!(stamp, painted.stamp);
        assert!(Arc::ptr_eq(&rows, &painted.rows));
        let radial = CopyOrigin::radial(source.clone(), stamp, 0, &rows[0]).unwrap();
        assert!(radial.is_radial() && radial.current());
        assert!(CopyOrigin::radial(source.clone(), stamp, 0, "different text").is_none());
        assert!(CopyOrigin::radial(source.clone(), (stamp.0.wrapping_add(1), stamp.1), 0, &rows[0]).is_none());
        let origin = CopyOrigin {
            source: source.clone(), selection: Selection { painted, index: 0 },
            slot: Some(first.slots[0].identity.clone()), generation: first.generation, epoch: 1, revision: 1,
        };
        let backend = Fake::default();
        assert_eq!(origin.copy(&backend, &|| origin.current()), GuardedHistoryOutcome::Updated);
        let mut hidden = origin.clone();
        hidden.selection.index = 1;
        assert!(!hidden.layout_current());
        assert_eq!(hidden.copy(&backend, &|| hidden.current()), GuardedHistoryOutcome::Stale);

        let replacement = format!("  {}猫 exact replacement\n", "x".repeat(59));
        let rows = vec![replacement.clone(), "out of range".to_owned()];
        save_atomic_replaceable(&source.clipboard_path, &serde_json::to_vec(&rows).unwrap()).unwrap();
        // Only the real file watcher can advance this epoch. Wait for the
        // matching publication, not merely a notification or an old snapshot.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let refreshed = loop {
            if let Some(painted) = source.current_clipboard_history().filter(|snapshot| {
                snapshot.stamp.0 != origin.selection.painted.stamp.0 && *snapshot.rows == rows
            }) {
                let candidate = CopyOrigin {
                    selection: Selection { painted, index: 0 },
                    ..origin.clone()
                };
                // A replacement may produce multiple notifications. A revoked
                // receipt cannot write; only retry with a fresh publication.
                match candidate.copy(&backend, &|| candidate.current()) {
                    GuardedHistoryOutcome::Updated => break candidate,
                    GuardedHistoryOutcome::Stale => {}
                    other => panic!("unexpected refreshed copy result: {other:?}"),
                }
            }
            assert!(std::time::Instant::now() < deadline, "history replacement was not published");
            std::thread::yield_now();
        };
        assert!(!origin.current());
        assert!(!radial.current());
        let (new_stamp, new_rows) = refreshed.selection.painted.rows_with_version();
        assert_ne!(new_stamp, stamp);
        assert_eq!(new_rows.as_slice(), rows.as_slice());
        assert_eq!(origin.copy(&backend, &|| origin.current()), GuardedHistoryOutcome::Stale);
        assert_ne!(preview(&replacement), replacement);
        save_atomic_replaceable(&path, br#"{"slots":[{"id":"same","widget":"clipboard_snippets","row":0,"col":0,"settings":{"show_system":false}}]}"#).unwrap();
        let combined = wait(&|snapshot| matches!(snapshot.slots.first().map(|slot| &slot.widget), Some(Widget::ClipboardSnippets(_))));
        assert!(!refreshed.layout_current());
        let rebound = CopyOrigin { generation: combined.generation, ..refreshed };
        assert!(!rebound.layout_current());
        let combined_origin = CopyOrigin {
            slot: Some(combined.slots[0].identity.clone()),
            selection: Selection { painted: source.current_clipboard_history().unwrap(), index: 0 },
            ..rebound
        };
        assert!(combined_origin.current());
        save_atomic_replaceable(&path, br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#).unwrap();
        wait(&|snapshot| matches!(snapshot.slots.first().map(|slot| &slot.widget), Some(Widget::Timers(_))));
        assert!(source.current_clipboard_history().is_none());
        assert!(!combined_origin.current());
        assert_eq!(backend.0.lock().unwrap().as_slice(), &["full text", replacement.as_str()]);
        source.shutdown();
    }

    #[test]
    fn dashboard_clipboard_inner_wheel_hands_off_when_empty_or_at_edge() {
        let vertical = |y| point(px(0.0), px(y));
        let both = |x, y| point(px(x), px(y));
        assert!(!inner_wheel_consumed(vertical(0.0), vertical(-20.0), vertical(0.0)));
        assert!(!inner_wheel_consumed(vertical(-100.0), vertical(-120.0), vertical(100.0)));
        assert!(!inner_wheel_consumed(vertical(0.0), vertical(20.0), vertical(100.0)));
        assert!(inner_wheel_consumed(vertical(-90.0), vertical(-120.0), vertical(100.0)));
        assert!(inner_wheel_consumed(both(-2.0, -10.0), both(-2.125, -10.0), both(50.0, 100.0)));
    }

    #[test]
    fn dashboard_clipboard_same_preview_copies_exact_full_occurrence() {
        let selected = selection();
        let rows = &selected.painted.rows;
        let label = preview(&rows[0]);
        assert_eq!(label, format!("{}…", "x".repeat(59)));
        assert_eq!(label, preview(&rows[1]));
        assert_ne!(rows[0], rows[1]);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("clipboard_history.json");
        std::fs::write(&path, serde_json::to_vec(rows.as_ref()).unwrap()).unwrap();
        let backend = Fake::default();
        assert_eq!(selected.copy(&path, &backend, &|| true), GuardedHistoryOutcome::Updated);
        assert_eq!(backend.0.lock().unwrap().as_slice(), &[rows[1].clone()]);
    }

    #[test]
    fn dashboard_clipboard_stale_reorder_refuses_same_preview() {
        let selected = selection();
        let mut reordered = selected.painted.rows.as_ref().clone();
        reordered.swap(0, 1);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("clipboard_history.json");
        std::fs::write(&path, serde_json::to_vec(&reordered).unwrap()).unwrap();
        let backend = Fake::default();
        assert_eq!(selected.copy(&path, &backend, &|| true), GuardedHistoryOutcome::Conflict);
        assert!(backend.0.lock().unwrap().is_empty());
    }
}
