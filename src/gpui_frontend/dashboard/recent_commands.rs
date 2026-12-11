//! The Recent Commands card replays the exact selected saved History entry.
use super::*;
use multi_launcher::history::HistoryEntry;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct ReplayOrigin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
}

impl ReplayOrigin {
    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && snapshot.slots.iter().any(|slot| {
                    slot.identity == self.slot && matches!(&slot.widget, Widget::RecentCommands(_))
                })
        })
    }
}

pub(super) fn history_snapshot() -> Option<Arc<VecDeque<HistoryEntry>>> {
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
        &self,
        slot: &Slot,
        config: &RecentCommandsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        history: Option<&Arc<VecDeque<HistoryEntry>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let title = match &slot.identity {
            SlotIdentity::Id { id, .. } => id.clone(),
            _ => format!("recent_commands ({}, {})", slot.row, slot.col),
        };
        let mut card = div()
            .id("dashboard-recent-commands")
            .flex()
            .flex_col()
            .items_start()
            .gap(px(metrics.item_spacing_y))
            .min_w_0()
            .child(Label::new(title).text_size(px(metrics.heading_text_size)))
            .child(Label::new("Recent commands").text_size(px(metrics.body_text_size)));
        let Some(history) = history else {
            return card.into_any_element();
        };
        let origin = ReplayOrigin {
            source: self.dashboard_source.clone(),
            slot: slot.identity.clone(),
            generation,
            epoch,
            revision,
        };
        let mut occurrences = HashMap::new();
        for (index, entry) in visible_history(history, config.count).enumerate() {
            let key = history_row_key(entry);
            let occurrence = occurrences.entry(key).or_insert(0usize);
            let id = history_row_id(key, *occurrence);
            *occurrence += 1;
            let origin = origin.clone();
            let painted = history.clone();
            card = card.child(
                Button::new(id)
                    .label(entry.action.label.clone())
                    .small()
                    .h(px(metrics.row_min_height))
                    .px(px(metrics.button_padding_x))
                    .max_w_full()
                    .tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.activate_dashboard_recent_command(
                            origin.clone(),
                            painted.clone(),
                            index,
                            window,
                            cx,
                        );
                    })),
            );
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
        self.start_dashboard_history_replay(Arc::new(receipt), origin, guard, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{history_row_id, history_row_key, visible_history};
    use multi_launcher::{
        actions::Action, dashboard::widgets::RecentCommandsConfig, history::HistoryEntry,
    };
    use std::collections::VecDeque;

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
