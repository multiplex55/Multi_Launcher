//! Command History uses the stock pin store, not the Pinned Commands layout.
use super::*;
use multi_launcher::dashboard::widgets::{
    CommandHistoryConfig, CommandHistoryWidget, opaque_dashboard_action_identity,
};
use multi_launcher::history::{self, HISTORY_PINS_FILE, HistoryEntry};
use recent_commands::{Card, History, ReplayOrigin};
use std::time::Instant;

pub(super) fn enabled(snapshot: &Snapshot) -> bool {
    snapshot
        .slots
        .iter()
        .any(|slot| matches!(slot.widget, Widget::CommandHistory(_)))
}

struct Controls {
    filter: Option<(Entity<InputState>, Subscription)>,
    lease: Arc<AtomicBool>,
}

impl Controls {
    fn invalidate(&mut self) {
        self.lease.store(false, Ordering::Release);
        self.lease = Arc::new(AtomicBool::new(true));
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        self.lease.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct UiState {
    pub(super) pins: Option<History>,
    controls: HashMap<SlotIdentity, Controls>,
    last_read: Option<Instant>,
    read: Option<Arc<()>>,
    writing: bool,
    error: Option<String>,
}

impl UiState {
    pub(super) fn retain(&mut self, live: &HashSet<SlotIdentity>) {
        self.controls.retain(|slot, _| live.contains(slot));
    }

    fn publish(&mut self, result: anyhow::Result<std::collections::VecDeque<HistoryEntry>>) {
        match result {
            Ok(pins) => {
                self.error = None;
                if self.pins.as_deref() != Some(&pins) {
                    self.pins = Some(Arc::new(pins));
                    self.controls.values_mut().for_each(Controls::invalidate);
                }
            }
            Err(error) => self.error = Some(format!("Could not refresh history pins: {error}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Pin(usize),
    Ordinary(usize),
}

struct Rows {
    pins: History,
    history: History,
}

struct Presented<'a> {
    row: Row,
    action: &'a Action,
    missing: bool,
}

fn row_identity(entry: &HistoryEntry, occurrences: &mut HashMap<String, usize>) -> String {
    let occurrence = occurrences
        .entry(recent_commands::jump_name(entry, 0))
        .or_insert(0);
    let identity =
        opaque_dashboard_action_identity(&recent_commands::jump_name(entry, *occurrence));
    *occurrence += 1;
    identity
}

impl Rows {
    fn visible<'a>(
        &'a self,
        config: &CommandHistoryConfig,
        filter: &str,
        saved: &'a [Action],
        commands: &'a [Action],
    ) -> Vec<Presented<'a>> {
        let filter = filter.to_lowercase();
        let mut pins: Vec<_> = (0..self.pins.len()).collect();
        if !config.show_pinned_only {
            pins.sort_by_key(|&i| std::cmp::Reverse(self.pins[i].timestamp));
        }
        let suppressed: HashSet<_> = self
            .pins
            .iter()
            .map(|e| (&e.action.action, &e.action.args))
            .collect();
        let ordinary = self
            .history
            .iter()
            .enumerate()
            .take_while(|_| !config.show_pinned_only)
            .filter(|(_, e)| !suppressed.contains(&(&e.action.action, &e.action.args)))
            .map(|(i, _)| Row::Ordinary(i));
        pins.into_iter()
            .map(Row::Pin)
            .chain(ordinary)
            .filter_map(|row| {
                let entry = self.entry(row);
                // Resolve presentation independently of replay permission. Like the
                // stock lookup, prefer the last saved ID, then the first exact
                // command. The receipt still uses the original history payload.
                let resolved = if matches!(row, Row::Pin(_))
                    && history_search::is_window_operation_id(&entry.action.action)
                {
                    None
                } else {
                    saved
                        .iter()
                        .rev()
                        .find(|action| action.action == entry.action.action)
                        .or_else(|| {
                            commands.iter().find(|action| {
                                action.action == entry.action.action && action.args == entry.action.args
                            })
                        })
                };
                let action = resolved.unwrap_or(&entry.action);
                (filter.is_empty()
                    || entry.query_lc.contains(&filter)
                    || action.label.to_lowercase().contains(&filter))
                .then_some(Presented {
                    row,
                    action,
                    missing: matches!(row, Row::Pin(_)) && resolved.is_none(),
                })
            })
            .take(config.count)
            .collect()
    }

    fn entry(&self, row: Row) -> &HistoryEntry {
        match row {
            Row::Pin(i) => &self.pins[i],
            Row::Ordinary(i) => &self.history[i],
        }
    }

    fn receipt(
        &self,
        row: Row,
        canonical: Arc<[Action]>,
        revision: u64,
        folders: &[Action],
    ) -> Option<history_search::Receipt> {
        use history_search::ReplayStore;
        let (snapshot, index, store) = match row {
            Row::Pin(i) => (self.pins.clone(), i, ReplayStore::Pins),
            Row::Ordinary(i) => (
                self.history.clone(),
                i,
                ReplayStore::Mixed(self.pins.clone()),
            ),
        };
        let mut receipt =
            history_search::Receipt::from_snapshot(snapshot, index, canonical, revision, folders)?;
        receipt.store = store;
        Some(receipt)
    }

    fn update_pin(
        &self,
        path: &str,
        history_path: &std::path::Path,
        row: Row,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<std::collections::VecDeque<HistoryEntry>> {
        let pins_current =
            |pins: &[history::HistoryPin]| history_search::pin_entries(pins) == *self.pins;
        let saved = match row {
            Row::Ordinary(index) => history::checked_pin_history_entry(
                path,
                history_path,
                &self.history,
                index,
                pins_current,
                current,
            )?,
            Row::Pin(index) => history::update_pins(path, |pins| {
                anyhow::ensure!(
                    current() && pins_current(pins),
                    "History pins changed; choose the row again"
                );
                pins.remove(index);
                Ok(true)
            })?,
        };
        Ok(history_search::pin_entries(&saved))
    }
}

#[derive(Clone)]
pub(super) struct Target {
    origin: ReplayOrigin,
    history: Option<History>,
    catalog: u64,
}

impl Target {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        root.dashboard_recent_command_origin_current(&self.origin, window, cx)
            && root.search_catalog.canonical_revision == self.catalog
            && self.history.as_ref().is_none_or(|expected| {
                history::with_history(|rows| rows == expected.as_ref()).unwrap_or(false)
            })
    }
}

impl RootWindow {
    pub(super) fn refresh_dashboard_history_pins(
        &mut self,
        enabled: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.dashboard_ui.command_history;
        if !enabled {
            state.read = None;
            state.pins = None;
            state.last_read = None;
            state.error = None;
            return;
        }
        if state.writing
            || state.read.is_some()
            || (self.dashboard_source.reduce_work_when_unfocused() && !window.is_window_active())
            || state
                .last_read
                .is_some_and(|time| time.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        state.last_read = Some(Instant::now());
        let token = Arc::new(());
        state.read = Some(token.clone());
        let task = cx
            .background_executor()
            .spawn(async { history_search::read_pins(HISTORY_PINS_FILE) });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.command_history;
                if state
                    .read
                    .as_ref()
                    .is_some_and(|read| Arc::ptr_eq(read, &token))
                {
                    state.read = None;
                    state.publish(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn change_history_pin(
        &mut self,
        origin: ReplayOrigin,
        rows: Arc<Rows>,
        row: Row,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let state = &mut self.dashboard_ui.command_history;
        if state.writing {
            return;
        }
        state.read = None;
        state.writing = true;
        let task = cx.background_executor().spawn(async move {
            let result = rows.update_pin(
                HISTORY_PINS_FILE,
                std::path::Path::new(history::HISTORY_FILE),
                row,
                || origin.layout_current(),
            );
            drop(permit);
            result
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.command_history;
                state.writing = false;
                state.last_read = Some(Instant::now());
                match result {
                    Ok(pins) => state.publish(Ok(pins)),
                    Err(error) => {
                        root.launcher_search_error =
                            Some(format!("Could not update history pins: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn dashboard_command_history_tile(
        &mut self,
        slot: &Slot,
        config: &CommandHistoryConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        history: Option<&History>,
        jump: Option<DashboardJumpDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = appearance::current(cx).metrics;
        let warning = appearance::to_hsla(appearance::current(cx).palette.warning);
        let mut card = div()
            .id("dashboard-command-history")
            .flex()
            .flex_col()
            .items_start()
            .gap(px(metrics.item_spacing_y))
            .min_w_0()
            .w_full()
            .child(Label::new("Command history").text_size(px(metrics.body_text_size)));
        let state = &mut self.dashboard_ui.command_history;
        let controls = state
            .controls
            .entry(slot.identity.clone())
            .or_insert_with(|| Controls {
                filter: None,
                lease: Arc::new(AtomicBool::new(true)),
            });
        if config.show_filter && controls.filter.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx));
            let key = slot.identity.clone();
            let subscription = cx.subscribe(&input, move |root, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(controls) = root.dashboard_ui.command_history.controls.get_mut(&key)
                    {
                        controls.invalidate();
                    }
                    root.retire_dashboard_pinned_jump();
                    cx.notify();
                }
            });
            controls.filter = Some((input, subscription));
        } else if !config.show_filter {
            controls.filter = None;
        }
        let origin = ReplayOrigin {
            source: self.dashboard_source.clone(),
            slot: slot.identity.clone(),
            generation,
            epoch,
            revision,
            card: Card::CommandHistory(controls.lease.clone()),
        };
        let mut target = Target {
            origin,
            history: None,
            catalog: self.search_catalog.canonical_revision,
        };
        let mut filter = String::new();
        if let Some((input, _)) = &controls.filter {
            filter = input.read(cx).value().to_string();
            let mut field = Input::new(input)
                .aria_label("History filter")
                .into_any_element();
            if let Some(draft) = jump.clone() {
                field = self.dashboard_ui.pinned_commands.wrap_history_filter(
                    field,
                    input.focus_handle(cx),
                    &slot.identity,
                    target.clone(),
                    draft,
                    cx,
                );
            }
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .child(Label::new("Filter"))
                    .child(div().flex_1().min_w_0().child(field)),
            );
        }
        if let Some(error) = state.error.as_ref() {
            card = card.child(Label::new(error.clone()));
        }
        let Some(pins) = state.pins.clone() else {
            if state.error.is_none() {
                card = card.child(Label::new("Loading history pins…"));
            }
            return card.into_any_element();
        };
        if !config.show_pinned_only {
            target.history = history.cloned();
            if history.is_none() {
                card = card.child(Label::new("History unavailable."));
            }
        }
        let rows = Arc::new(Rows {
            pins,
            history: target.history.clone().unwrap_or_default(),
        });
        let visible = rows.visible(
            config,
            &filter,
            &self.search_catalog.canonical_saved,
            &self.search_catalog.commands,
        );
        if visible.is_empty() {
            card = card.child(Label::new("No history entries."));
        }
        let writing = state.writing;
        let mut occurrences = HashMap::new();
        for (
            index,
            Presented {
                row,
                action,
                missing,
            },
        ) in visible.into_iter().enumerate()
        {
            let entry = rows.entry(row);
            let identity = row_identity(entry, &mut occurrences);
            let pinned = matches!(row, Row::Pin(_));
            let receipt = rows
                .receipt(
                    row,
                    self.search_catalog.canonical_saved.clone(),
                    target.catalog,
                    &self.search_catalog.verified_folders,
                )
                .map(Arc::new);
            let mut button = |label: String,
                              role: &'static str,
                              name: &'static str,
                              order: usize,
                              run: Option<Arc<history_search::Receipt>>,
                              disabled: bool| {
                let local = format!("{identity}/{role}");
                let click = target.clone();
                let rows = rows.clone();
                let button = Button::new(SharedString::from(local.clone()))
                    .label(label)
                    .small()
                    .h(px(metrics.row_min_height))
                    .px(px(metrics.button_padding_x))
                    .tab_stop(!disabled)
                    .disabled(disabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if disabled
                            || window.has_active_dialog(cx)
                            || window.has_active_prompt()
                            || !click.current(root, window, cx)
                        {
                            return;
                        }
                        if let Some(receipt) = &run {
                            if !root.external_launch.operation_pending() {
                                root.replay_dashboard_history(
                                    click.origin.clone(),
                                    receipt.clone(),
                                    window,
                                    cx,
                                );
                            }
                        } else {
                            root.change_history_pin(click.origin.clone(), rows.clone(), row, cx);
                        }
                    }));
                if !disabled && let Some(draft) = jump.clone() {
                    self.dashboard_ui.pinned_commands.wrap_history_button(
                        button,
                        &slot.identity,
                        target.clone(),
                        &local,
                        name,
                        order,
                        draft,
                        cx,
                    )
                } else {
                    button.into_any_element()
                }
            };
            let mut line = div()
                .id(SharedString::from(identity.clone()))
                .flex()
                .items_center()
                .gap_1()
                .child(button(
                    if pinned { "★" } else { "☆" }.into(),
                    "pin",
                    if pinned {
                        "Unpin history entry"
                    } else {
                        "Pin history entry"
                    },
                    index * 2 + 1,
                    None,
                    writing,
                ));
            if missing {
                line = line
                    .child(
                        div()
                            .text_color(warning)
                            .child(format!("{} (missing)", action.label)),
                    )
                    .child(button(
                        "Unpin".into(),
                        "unpin",
                        "Unpin unavailable history action",
                        index * 2 + 2,
                        None,
                        writing,
                    ));
            } else {
                let disabled = receipt.is_none() || self.external_launch.operation_pending();
                line = line.child(button(
                    action.label.clone(),
                    "run",
                    "Run history action",
                    index * 2 + 2,
                    receipt,
                    disabled,
                ));
            }
            card = card.child(
                line.child(Label::new(CommandHistoryWidget::format_timestamp(
                    entry.timestamp,
                ))),
            );
        }
        card.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommandHistoryConfig, Row, Rows, UiState, Widget, history_search, project, row_identity,
    };
    use multi_launcher::actions::Action;
    use multi_launcher::dashboard::{DashboardLayout, WidgetRegistry};
    use multi_launcher::history::{self, HISTORY_PINS_FILE, HistoryEntry, HistoryPin};
    use std::{
        cell::Cell,
        collections::{HashMap, VecDeque},
        sync::Arc,
    };

    fn entry(query: &str, args: Option<&str>, timestamp: i64) -> HistoryEntry {
        HistoryEntry {
            query: query.into(),
            query_lc: query.to_lowercase(),
            action: Action {
                action: "https://example.invalid/history".into(),
                args: args.map(str::to_owned),
                label: "Generated action".into(),
                desc: "Fixture".into(),
            },
            timestamp,
            source: None,
        }
    }

    #[test]
    fn window_pin_dashboard_keeps_metadata_missing_despite_catalog_collisions() {
        for id in ["window:close:42", "window:switch:42"] {
            let mut original = entry("win Editor", Some("fixture"), 7);
            original.action.action = id.into();
            let collision = Action {
                label: "Unrelated saved label".into(),
                desc: "Unrelated description".into(),
                ..original.action.clone()
            };
            let rows = Rows {
                pins: Arc::new(VecDeque::from([original.clone()])),
                history: Arc::default(),
            };
            let catalog = std::slice::from_ref(&collision);
            for saved in [catalog, &[][..]] {
                let presented = rows.visible(&CommandHistoryConfig::default(), "", saved, catalog);
                assert_eq!(presented.len(), 1);
                assert!(presented[0].missing);
                assert_eq!(presented[0].action, &original.action);
                assert!(rows.receipt(Row::Pin(0), vec![original.action.clone()].into(), 1, &[]).is_none());
            }
        }
    }

    #[test]
    fn dashboard_command_history_projects_config_and_preserves_duplicate_order_and_exact_args() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"slots":[{"id":"history","widget":"command_history","row":0,"col":0,
            "settings":{"count":2,"show_filter":false,"show_pinned_only":true}}]}"#,
        )
        .unwrap();
        let slots =
            project(&DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap());
        let Widget::CommandHistory(config) = &slots[0].widget else {
            panic!("history card missing")
        };
        assert!(!config.show_filter && config.show_pinned_only);
        assert_eq!(config.count, 2);
        let duplicate = entry("Rare Query", Some(""), 7);
        let rows = Rows {
            pins: Arc::new(VecDeque::from([
                entry("old", None, 1),
                entry("new", None, 3),
                entry("tie", None, 3),
            ])),
            history: Arc::new(VecDeque::from([
                entry("Rare suppressed", None, 9),
                duplicate.clone(),
                duplicate.clone(),
            ])),
        };
        let visible = |config: &CommandHistoryConfig, filter: &str| {
            rows.visible(config, filter, &[], &[])
                .into_iter()
                .map(|item| item.row)
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(config, ""), [Row::Pin(0), Row::Pin(1)]);
        let mixed = CommandHistoryConfig::default();
        assert_eq!(
            visible(&mixed, ""),
            [
                Row::Pin(1),
                Row::Pin(2),
                Row::Pin(0),
                Row::Ordinary(1),
                Row::Ordinary(2),
            ]
        );
        assert_eq!(
            visible(&mixed, "rArE"),
            [Row::Ordinary(1), Row::Ordinary(2)]
        );
        assert_eq!(
            visible(&CommandHistoryConfig { count: 1, ..mixed }, "GENERATED"),
            [Row::Pin(1)]
        );
        let mut identities = HashMap::new();
        let first = row_identity(&duplicate, &mut identities);
        assert_ne!(first, row_identity(&duplicate, &mut identities));
        assert_ne!(
            first,
            row_identity(&entry("Rare Query", None, 7), &mut identities)
        );
        assert!(!first.contains("Rare Query"));
    }

    #[test]
    fn dashboard_command_history_rename_filters_current_presentation_without_authorizing_replay() {
        let original = entry("Pinned", None, 7);
        let ordinary = entry("Ordinary", Some(""), 6);
        let rows = Rows {
            pins: Arc::new(VecDeque::from([original.clone()])),
            history: Arc::new(VecDeque::from([ordinary.clone()])),
        };
        let saved: Arc<[Action]> = vec![Action {
            label: "Renamed target".into(),
            desc: "Current description".into(),
            ..original.action.clone()
        }]
        .into();
        let commands = [Action {
            label: "Renamed command".into(),
            ..ordinary.action.clone()
        }];
        let config = CommandHistoryConfig::default();
        let visible = rows.visible(&config, "RENAMED", &saved, &commands);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].action, &saved[0]);
        assert_eq!(visible[1].action, &saved[0]);
        let commands_only = rows.visible(&config, "Renamed command", &[], &commands);
        assert_eq!(commands_only.len(), 1);
        assert_eq!(commands_only[0].row, Row::Ordinary(0));
        assert_eq!(commands_only[0].action, &commands[0]);
        assert!(!visible[0].missing);
        assert!(
            rows.visible(&config, "Generated", &saved, &commands)
                .is_empty()
        );
        assert!(rows.receipt(Row::Pin(0), saved.clone(), 5, &[]).is_none());
        let changed_args: Arc<[Action]> = vec![Action {
            args: Some(String::new()),
            ..original.action.clone()
        }]
        .into();
        let pinned = CommandHistoryConfig {
            show_pinned_only: true,
            ..config
        };
        let renamed_with_args = [Action {
            args: Some("--changed".into()),
            ..saved[0].clone()
        }];
        let renamed = rows.visible(&pinned, "Renamed target", &renamed_with_args, &commands);
        assert_eq!(renamed.len(), 1);
        assert!(!renamed[0].missing);
        assert!(
            rows.receipt(Row::Pin(0), renamed_with_args.into(), 5, &[])
                .is_none()
        );
        let visible = rows.visible(&pinned, "Generated", &changed_args, &commands);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].action, &changed_args[0]);
        assert!(!visible[0].missing);
        assert!(rows.receipt(Row::Pin(0), changed_args, 5, &[]).is_none());
        assert_eq!(rows.entry(Row::Pin(0)), &original);
        assert_eq!(rows.entry(Row::Ordinary(0)), &ordinary);
        assert!(rows.visible(&pinned, "Pinned", &[], &commands)[0].missing);
    }

    #[test]
    fn dashboard_command_history_pin_reload_and_checked_replay_keep_full_provenance() {
        let pin = entry("Pinned original", None, 13);
        let other = entry("Different query", None, 13);
        let mut state = UiState::default();
        state.publish(Ok(VecDeque::from([pin.clone(), other.clone()])));
        let rows = Rows {
            pins: state.pins.clone().unwrap(),
            history: Arc::default(),
        };
        state.publish(Err(anyhow::anyhow!("bad pins")));
        assert_eq!(state.pins.as_ref(), Some(&rows.pins));
        assert!(state.error.is_some());
        let saved: Arc<[Action]> = vec![pin.action.clone()].into();
        let receipt = rows.receipt(Row::Pin(1), saved.clone(), 5, &[]).unwrap();
        assert_eq!(receipt.entry, other);
        assert_eq!(receipt.index, 1);
        assert!(receipt.pins_current(&rows.pins));
        let dir = tempfile::tempdir().unwrap();
        let actions = dir.path().join("actions.json");
        let history = dir.path().join(history::HISTORY_FILE);
        let pins = dir.path().join(HISTORY_PINS_FILE);
        std::fs::write(&actions, serde_json::to_vec(saved.as_ref()).unwrap()).unwrap();
        let first = HistoryPin::from_history(&pin);
        let second = HistoryPin::from_history(&other);
        history::save_pins(pins.to_str().unwrap(), &[first.clone(), second.clone()]).unwrap();
        let claimed = Cell::new(false);
        let check = || {
            history_search::checked_entry(
                &receipt,
                &actions,
                &history,
                || true,
                |_| Ok(()),
                || {
                    claimed.set(true);
                    true
                },
                None,
            )
        };
        check().unwrap();
        assert!(claimed.replace(false));
        history::save_pins(pins.to_str().unwrap(), &[second, first]).unwrap();
        assert!(check().is_err());
        assert!(!claimed.get());
        assert!(rows.receipt(Row::Pin(1), Arc::from([]), 5, &[]).is_none());
        assert!(
            rows.receipt(Row::Pin(1), vec![pin.action.clone(); 2].into(), 5, &[])
                .is_none()
        );
        state.publish(Ok(VecDeque::from([other, pin])));
        assert!(state.error.is_none());
        assert!(!receipt.pins_current(state.pins.as_ref().unwrap()));
        let mixed = Rows {
            pins: Arc::default(),
            history: rows.pins.clone(),
        };
        let ordinary = mixed.receipt(Row::Ordinary(0), saved, 5, &[]).unwrap();
        assert_eq!(ordinary.entry.query, "Pinned original");
        assert!(!ordinary.pins_current(&rows.pins));
    }

    #[test]
    fn dashboard_command_history_star_checks_disk_and_unpins_exact_missing_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_PINS_FILE);
        let path = path.to_str().unwrap();
        let history_path = dir.path().join(history::HISTORY_FILE);
        let original = entry("Original query", Some(""), 12);
        let rows = Rows {
            pins: Arc::default(),
            history: Arc::new(VecDeque::from([original.clone()])),
        };
        std::fs::write(&history_path, b"[]").unwrap();
        assert!(
            rows.update_pin(path, &history_path, Row::Ordinary(0), || true)
                .is_err()
        );
        std::fs::write(
            &history_path,
            serde_json::to_vec(rows.history.as_ref()).unwrap(),
        )
        .unwrap();
        let pinned = rows
            .update_pin(path, &history_path, Row::Ordinary(0), || true)
            .unwrap();
        assert_eq!(pinned[0], original);
        let sibling = entry("Duplicate", Some(""), 4);
        history::save_pins(
            path,
            &[
                HistoryPin::from_history(&original),
                HistoryPin::from_history(&sibling),
            ],
        )
        .unwrap();
        let rows = Rows {
            pins: Arc::new(history_search::read_pins(path).unwrap()),
            ..rows
        };
        let mut changed = sibling.clone();
        changed.query = "Newer query".into();
        history::save_pins(
            path,
            &[
                HistoryPin::from_history(&original),
                HistoryPin::from_history(&changed),
            ],
        )
        .unwrap();
        assert!(
            rows.update_pin(path, &history_path, Row::Pin(1), || true)
                .is_err()
        );
        let rows = Rows {
            pins: Arc::new(history_search::read_pins(path).unwrap()),
            ..rows
        };
        assert!(
            rows.update_pin(path, &history_path, Row::Pin(1), || false)
                .is_err()
        );
        rows.update_pin(path, &history_path, Row::Pin(1), || true)
            .unwrap();
        assert_eq!(
            history_search::read_pins(path).unwrap(),
            VecDeque::from([original])
        );
    }
}
