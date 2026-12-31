//! The Recent Commands card replays the exact selected saved History entry.
use super::*;
use super::pinned_commands::dialogs::{Request, Route};
use multi_launcher::history::HistoryEntry;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct ReplayOrigin {
    pub(super) source: Arc<Source>,
    pub(super) slot: SlotIdentity,
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) revision: u64,
    pub(super) card: Card,
}

#[derive(Clone)]
pub(super) enum Card {
    Recent(usize),
    CommandHistory(Arc<AtomicBool>),
}

impl ReplayOrigin {
    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && snapshot.slots.iter().any(|slot| {
                    slot.identity == self.slot
                        && match (&slot.widget, &self.card) {
                            (Widget::RecentCommands(config), Card::Recent(count)) => config.count == *count,
                            (Widget::CommandHistory(_), Card::CommandHistory(lease)) => lease.load(Ordering::Acquire),
                            _ => false,
                        }
                })
        })
    }
}

pub(super) type History = Arc<VecDeque<HistoryEntry>>;

#[derive(Clone)]
pub(super) struct JumpRow {
    origin: ReplayOrigin,
    target: Target,
}

#[derive(Clone)]
enum Target {
    Saved(Arc<history_search::Receipt>),
    Dialog { history: History, index: usize, route: Route },
}

fn dialog_at(history: &VecDeque<HistoryEntry>, index: usize, count: usize) -> Option<Route> {
    if index >= count { return None; }
    Route::classify(&history.get(index)?.action)
}

fn recorded_query(route: Route, entry: &HistoryEntry) -> Option<&str> {
    route.search_label(&entry.action).map(|_| entry.query.as_str())
}

fn current_history_row(
    receipt: &history_search::Receipt,
    current: &VecDeque<HistoryEntry>,
    count: usize,
    catalog: u64,
    verified_folders: &[Action],
) -> bool {
    receipt.index < count
        && receipt.canonical_revision == catalog
        && current == receipt.snapshot.as_ref()
        && current.get(receipt.index) == Some(&receipt.entry)
        && (receipt.kind != history_search::SavedKind::Folder
            || verified_folders.contains(&receipt.inner))
}

impl JumpRow {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let Card::Recent(count) = &self.origin.card else { return false; };
        !root.external_launch.operation_pending()
            && root.dashboard_recent_command_origin_current(&self.origin, window, cx)
            && match &self.target {
                Target::Saved(receipt) => multi_launcher::history::with_history(|history| {
                    current_history_row(receipt, history, *count, root.search_catalog.canonical_revision,
                        &root.search_catalog.verified_folders)
                }).unwrap_or(false),
                Target::Dialog { history, index, route } => route.enabled(root)
                    && dialog_at(history, *index, *count) == Some(*route)
                    && multi_launcher::history::with_history(|live| live == history.as_ref()).unwrap_or(false),
            }
    }
}

pub(super) fn jump_name(entry: &HistoryEntry, occurrence: usize) -> String {
    multi_launcher::dashboard::widgets::jump_action_identity(
        &entry.action,
        None,
        Some(&entry.query),
        Some(entry.timestamp),
        occurrence,
    )
}

pub(super) fn history_snapshot() -> Option<History> {
    multi_launcher::history::with_history(|history| Arc::new(history.clone()))
}

fn visible_history(
    history: &VecDeque<HistoryEntry>,
    count: usize,
) -> impl Iterator<Item = &HistoryEntry> {
    history.iter().take(count)
}

fn history_row_key(entry: &HistoryEntry) -> (&str, Option<&str>, &str, i64) {
    (
        &entry.action.action,
        entry.action.args.as_deref(),
        &entry.query,
        entry.timestamp,
    )
}

fn history_row_id(key: (&str, Option<&str>, &str, i64), occurrence: usize) -> (&'static str, u64) {
    let mut hasher = DefaultHasher::new();
    (key, occurrence).hash(&mut hasher);
    ("dashboard-recent-command", hasher.finish())
}

impl RootWindow {
    pub(super) fn dashboard_recent_commands_tile(
        &mut self,
        slot: &Slot,
        config: &RecentCommandsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        history: Option<&History>,
        jump: Option<DashboardJumpDraft>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let mut card = div()
            .id("dashboard-recent-commands")
            .flex()
            .flex_col()
            .items_start()
            .gap(px(metrics.item_spacing_y))
            .min_w_0()
            .child(Label::new("Recent commands"));
        let Some(history) = history else {
            return card.into_any_element();
        };
        let origin = ReplayOrigin {
            source: self.dashboard_source.clone(),
            slot: slot.identity.clone(),
            generation,
            epoch,
            revision,
            card: Card::Recent(config.count),
        };
        let mut occurrences = HashMap::new();
        for (index, entry) in visible_history(history, config.count).enumerate() {
            let key = history_row_key(entry);
            let occurrence = occurrences.entry(key).or_insert(0usize);
            let duplicate = *occurrence;
            let id = history_row_id(key, duplicate);
            *occurrence += 1;
            let click = origin.clone();
            let painted = history.clone();
            let button = Button::new(id)
                .label(entry.action.label.clone())
                .small()
                .h(px(metrics.row_min_height))
                .px(px(metrics.button_padding_x))
                .max_w_full()
                .tab_stop(true)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_dashboard_recent_command(
                        click.clone(),
                        painted.clone(),
                        index,
                        window,
                        cx,
                    );
                }));
            if let Some(draft) = jump.as_ref()
                && !self.external_launch.operation_pending()
                && let Some(target) = dialog_at(history, index, config.count)
                    .filter(|route| route.enabled(self))
                    .map(|route| Target::Dialog { history: history.clone(), index, route })
                    .or_else(|| history_search::Receipt::from_snapshot(
                        history.clone(), index, self.search_catalog.canonical_saved.clone(),
                        self.search_catalog.canonical_revision, &self.search_catalog.verified_folders,
                    ).map(|receipt| Target::Saved(Arc::new(receipt))))
            {
                let row = JumpRow {
                    origin: origin.clone(),
                    target,
                };
                card = card.child(self.dashboard_ui.pinned_commands.wrap_recent_command(
                    button,
                    &slot.identity,
                    row,
                    jump_name(entry, duplicate),
                    index,
                    draft.clone(),
                    cx,
                ));
            } else {
                card = card.child(button);
            }
        }
        card.into_any_element()
    }

    pub(in crate::gpui_frontend) fn dashboard_recent_command_origin_current(
        &self,
        origin: &ReplayOrigin,
        window: &Window,
        cx: &App,
    ) -> bool {
        Arc::ptr_eq(&self.dashboard_source, &origin.source)
            && origin.layout_current()
            && self.dashboard_action_current(
                origin.generation,
                &origin.slot,
                origin.epoch,
                origin.revision,
                window,
                cx,
            )
    }

    fn activate_dashboard_recent_command(
        &mut self,
        origin: ReplayOrigin,
        painted: Arc<VecDeque<HistoryEntry>>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx)
            || self.external_launch.operation_pending()
            || !self.dashboard_recent_command_origin_current(&origin, window, cx)
        {
            return;
        }
        if !multi_launcher::history::with_history(|current| current == painted.as_ref())
            .unwrap_or(false)
        {
            self.launcher_search_error =
                Some("Recent commands changed. Choose the current row again.".into());
            cx.notify();
            return;
        }
        if let Card::Recent(count) = &origin.card
            && let Some(route) = dialog_at(&painted, index, *count)
        {
            self.open_recent_dialog(origin, painted, index, route, window, cx);
            return;
        }
        let Some(receipt) = history_search::Receipt::from_snapshot(
            painted,
            index,
            self.search_catalog.canonical_saved.clone(),
            self.search_catalog.canonical_revision,
            &self.search_catalog.verified_folders,
        ) else {
            self.launcher_search_error = Some(
                "This recent command has no matching saved action that can be reopened.".into(),
            );
            cx.notify();
            return;
        };
        self.replay_dashboard_history(origin, Arc::new(receipt), window, cx);
    }

    fn open_recent_dialog(
        &mut self, origin: ReplayOrigin, history: History, index: usize,
        route: Route, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !route.enabled(self) || window.has_active_prompt() { return; }
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let host = window.window_handle();
        let request = Request::begin(self, cx);
        let focused = Arc::new(AtomicBool::new(true));
        let live = focused.clone();
        let subscription = cx.on_blur(&focus, window, move |_, _, _| live.store(false, Ordering::Release));
        let target = JumpRow { origin: origin.clone(), target: Target::Dialog { history: history.clone(), index, route } };
        let expected = history.clone();
        let source = origin.clone();
        let work = cx.background_executor().spawn(async move {
            let Some(entry) = expected.get(index) else { return false; };
            multi_launcher::history::checked_history_snapshot_matches(
                multi_launcher::history::HISTORY_FILE, &expected, index, entry, || source.layout_current(),
            ).unwrap_or(false)
        });
        cx.spawn(async move |root, cx| {
            let _subscription = subscription;
            let verified = work.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                let _permit = permit;
                if !focused.load(Ordering::Acquire) || !focus.is_focused(window)
                    || window.has_active_dialog(cx) || !target.current(root, window, cx) { return; }
                let Some(query) = request.current_query(root, window, cx) else { return; };
                if !verified {
                    root.launcher_search_error = Some("Could not verify recent commands. Choose the current row again.".into());
                    cx.notify();
                    return;
                }
                let Some(entry) = history.get(index) else { return; };
                // Recent Commands restores the recorded query, even when the button label differs.
                if let Some(recorded) = recorded_query(route, entry).filter(|recorded| *recorded != query) {
                    if !root.publish_dashboard_dialog_label(query, recorded, origin.revision, window, cx)
                        || !Arc::ptr_eq(&origin.source, &root.dashboard_source)
                        || !origin.layout_current() || !route.enabled(root)
                        || !multi_launcher::history::with_history(|live| live == history.as_ref()).unwrap_or(false)
                    { return; }
                }
                route.dispatch(root, window, cx);
            });
        }).detach();
    }

    pub(super) fn replay_dashboard_history(
        &mut self,
        origin: ReplayOrigin,
        receipt: Arc<history_search::Receipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native_window else {
            return;
        };
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: origin.revision,
            native,
            admission: self.restart_admission.clone(),
        };
        self.start_dashboard_history_replay(receipt, origin, guard, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{history_row_id, history_row_key, visible_history};
    use multi_launcher::{
        actions::Action, dashboard::widgets::RecentCommandsConfig, history::HistoryEntry,
    };
    use std::collections::VecDeque;

    fn entry(target: &str, query: &str) -> HistoryEntry {
        HistoryEntry {
            query: query.into(),
            query_lc: query.to_lowercase(),
            timestamp: 1700000001,
            source: Some("Enter".into()),
            action: Action {
                label: "Open Café".into(),
                desc: "Owned document".into(),
                action: target.into(),
                args: None,
            },
        }
    }

    #[test]
    fn recent_dialog_routes_are_bounded_and_preserve_the_recorded_query() {
        let mut rows = VecDeque::from([entry("diagram:studio", "graph"), entry("help:show", "help search")]);
        assert!(super::dialog_at(&rows, 1, 1).is_none());
        let help = super::dialog_at(&rows, 1, 2).unwrap();
        assert_eq!(super::recorded_query(help, &rows[1]), Some("help search"));
        assert_eq!(super::recorded_query(super::dialog_at(&rows, 0, 2).unwrap(), &rows[0]), None);
        rows[1].action.args = Some("payload".into());
        assert!(super::dialog_at(&rows, 1, 2).is_none());
        rows[0] = entry("password:copy:16", "password");
        assert!(super::dialog_at(&rows, 0, 2).is_none());
    }

    #[test]
    fn dashboard_recent_jump_requires_exact_order_count_and_catalog_even_for_duplicate_entries() {
        use super::{current_history_row, history_search::Receipt, jump_name};
        use std::sync::Arc;
        let first = entry("https://example.invalid/a", "original alpha");
        let second = entry("https://example.invalid/b", "original beta");
        let snapshot = Arc::new(VecDeque::from([
            first.clone(),
            first.clone(),
            second.clone(),
        ]));
        let saved: Arc<[Action]> = vec![first.action.clone(), second.action.clone()].into();
        let receipt = Receipt::from_snapshot(snapshot.clone(), 1, saved.clone(), 7, &[]).unwrap();
        assert!(current_history_row(&receipt, &snapshot, 2, 7, &[]));
        assert!(!current_history_row(&receipt, &snapshot, 1, 7, &[]));
        assert!(!current_history_row(&receipt, &snapshot, 2, 8, &[]));
        let mut changed = (*snapshot).clone();
        changed.swap(0, 2);
        assert_eq!(changed[1], receipt.entry);
        assert!(!current_history_row(&receipt, &changed, 2, 7, &[]));
        assert_ne!(jump_name(&first, 0), jump_name(&first, 1));
        assert_ne!(jump_name(&first, 0), jump_name(&second, 0));
        for changed in [
            HistoryEntry {
                query: "fresh".into(),
                ..first.clone()
            },
            HistoryEntry {
                timestamp: first.timestamp + 1,
                ..first.clone()
            },
            HistoryEntry {
                action: Action {
                    args: Some(String::new()),
                    ..first.action.clone()
                },
                ..first.clone()
            },
        ] {
            assert_ne!(jump_name(&first, 0), jump_name(&changed, 0));
        }
        let missing = Arc::new(VecDeque::from([entry("query:unsupported", "missing")]));
        assert!(Receipt::from_snapshot(missing, 0, saved, 7, &[]).is_none());
    }

    #[test]
    fn dashboard_recent_commands_count_and_equal_label_identity() {
        let entry = HistoryEntry {
            query: "Café original one".into(),
            query_lc: String::new(),
            timestamp: 1,
            source: None,
            action: Action {
                label: "Report".into(),
                desc: "Report".into(),
                action: "one.pdf".into(),
                args: None,
            },
        };
        let history: VecDeque<_> = std::iter::repeat_n(entry.clone(), 60).collect();
        assert_eq!(
            visible_history(&history, RecentCommandsConfig::default().count).count(),
            5
        );
        assert_eq!(visible_history(&history, 0).count(), 0);
        assert_eq!(visible_history(&history, 51).count(), 51);
        assert_eq!(visible_history(&history, 1000).count(), 60);
        let mut second = entry.clone();
        second.query = "Café original two".into();
        second.action.action = "two.pdf".into();
        assert_ne!(
            history_row_id(history_row_key(&entry), 0),
            history_row_id(history_row_key(&second), 0)
        );
        assert_ne!(
            history_row_id(history_row_key(&entry), 0),
            history_row_id(history_row_key(&entry), 1)
        );
    }
}
