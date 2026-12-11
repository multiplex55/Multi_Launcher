//! Stock Frequent Commands projection and exact checked query activation.
use super::*;
use multi_launcher::actions::load_actions;
use multi_launcher::dashboard::widgets::FrequentCommandsConfig;
use multi_launcher::usage::{USAGE_FILE, load_usage};

#[derive(Clone, Debug, PartialEq, Eq)]
struct FrequentRow {
    index: usize,
    wire: String,
    usage: u32,
    action: Action,
}

#[derive(Clone)]
struct Origin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    catalog_revision: u64,
    count: usize,
    row: FrequentRow,
}

pub(super) fn configured(settings: &serde_json::Value) -> FrequentCommandsConfig {
    serde_json::from_value(settings.clone()).unwrap_or_default()
}

fn project(count: usize, usage: &HashMap<String, u32>, actions: &[Action]) -> Vec<FrequentRow> {
    let mut ranked: Vec<_> = usage.iter().collect();
    // Stock promises descending usage but does not define the order of ties.
    ranked.sort_unstable_by(|(left_wire, left_usage), (right_wire, right_usage)| {
        right_usage.cmp(left_usage).then_with(|| left_wire.cmp(right_wire))
    });
    ranked.into_iter().take(count).enumerate().map(|(index, (wire, usage))| FrequentRow {
        index,
        wire: wire.clone(),
        usage: *usage,
        action: actions.iter().find(|action| action.action == *wire).cloned()
            .unwrap_or_else(|| Action {
                label: wire.clone(), desc: "Command".into(), action: wire.clone(), args: None,
            }),
    }).collect()
}

fn query_for(action: &Action) -> Option<CommandOutcome> {
    let invocation = parse_command(action.clone(), Some(action.label.clone()), ActivationSource::Dashboard).ok()?;
    let Command::Query(command @ QueryCommand::Set { .. }) = &invocation.command else { return None; };
    let outcome = handle_query(command, invocation.source);
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

fn row_current(row: &FrequentRow, count: usize, usage: &HashMap<String, u32>, actions: &[Action]) -> bool {
    project(count, usage, actions).get(row.index) == Some(row)
}

impl Origin {
    fn matches_slot(&self, slots: &[Slot]) -> bool {
        slots.iter().any(|slot| {
            slot.identity == self.slot
                && matches!(&slot.widget, Widget::FrequentCommands(config) if config.count == self.count)
        })
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.search_catalog.canonical_revision == self.catalog_revision
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && self.source.claim(|snapshot| {
                snapshot.generation == self.generation && self.matches_slot(&snapshot.slots)
            })
            && row_current(
                &self.row, self.count, &root.search_catalog.usage, &root.search_catalog.canonical_saved,
            )
    }

    fn durable_query(&self, expected: &[Action]) -> anyhow::Result<CommandOutcome> {
        let layout = DashboardLayout::reload(self.source.path(), &WidgetRegistry::with_defaults())?;
        anyhow::ensure!(self.matches_slot(&super::project(&layout)), "Frequent command slot changed.");
        let actions = load_actions(crate::gpui_frontend::add_action::ACTIONS_FILE)?;
        let usage = load_usage(USAGE_FILE)?;
        anyhow::ensure!(actions.as_slice() == expected
            && row_current(&self.row, self.count, &usage, &actions),
            "Frequent command changed. Choose the current row again.");
        query_for(&self.row.action).ok_or_else(|| anyhow::anyhow!("Frequent command is no longer available."))
    }
}

impl RootWindow {
    pub(super) fn dashboard_frequent_commands_tile(
        &self,
        slot: &Slot,
        config: &FrequentCommandsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = appearance::current(cx).metrics;
        let rows = project(config.count, &self.search_catalog.usage, &self.search_catalog.canonical_saved);
        let mut card = div().id("dashboard-frequent-commands").flex().flex_col().items_start()
            .gap(px(metrics.item_spacing_y)).min_w_0()
            .child(Label::new("Frequent commands").id("dashboard-frequent-heading")
                .text_size(px(metrics.body_text_size)));
        for row in rows {
            let label = row.action.label.clone();
            let supported = query_for(&row.action).is_some();
            let origin = Origin {
                source: self.dashboard_source.clone(),
                slot: slot.identity.clone(),
                generation, epoch, revision,
                catalog_revision: self.search_catalog.canonical_revision,
                count: config.count,
                row,
            };
            card = card.child(Button::new(SharedString::from(format!("dashboard-frequent-command:{}", origin.row.wire)))
                .label(label.clone()).accessibility_label(label).small()
                .h(px(metrics.row_min_height)).px(px(metrics.button_padding_x)).max_w_full()
                .disabled(!supported).tab_stop(supported)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_dashboard_frequent_command(origin.clone(), window, cx);
                })));
        }
        card.into_any_element()
    }

    fn activate_dashboard_frequent_command(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || !origin.current(self, window, cx)
            || query_for(&origin.row.action).is_none()
        {
            return;
        }
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let focus_lease = Arc::new(AtomicBool::new(true));
        let lease = focus_lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| {
            lease.store(false, Ordering::Release);
        });
        let host = window.window_handle();
        let expected = self.search_catalog.canonical_saved.clone();
        let reviewed = origin.clone();
        let work = cx.background_executor().spawn(async move { reviewed.durable_query(&expected) });
        cx.spawn(async move |root, cx| {
            let _focus_guard = focus_guard;
            let outcome = work.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !focus_lease.load(Ordering::Acquire) || !focus.is_focused(window)
                    || window.has_active_dialog(cx) || !origin.current(root, window, cx)
                {
                    return;
                }
                match outcome {
                    Ok(outcome) => {
                        let _ = root.apply_query_set_outcome(outcome, permit, window, cx);
                    }
                    Err(error) => {
                        root.launcher_search_error = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{configured, project, query_for, row_current};
    use multi_launcher::actions::Action;
    use multi_launcher::commands::QueryPolicy;
    use std::collections::HashMap;

    fn action(wire: &str, args: Option<&str>) -> Action {
        Action {
            label: "Same caption".into(), desc: String::new(),
            action: wire.into(), args: args.map(str::to_owned),
        }
    }

    #[test]
    fn frequent_commands_keep_raw_count_and_first_saved_exact_args() {
        let actions = [
            action("query:first", None),
            action("query:second", Some(r#"{"query":"pinned witness"}"#)),
            action("query:second", Some(r#"{"query":"wrong duplicate"}"#)),
        ];
        let usage = HashMap::from([("query:first".into(), 7), ("query:second".into(), 12)]);
        let rows = project(5, &usage, &actions);
        assert_eq!(rows.iter().map(|row| row.wire.as_str()).collect::<Vec<_>>(), ["query:second", "query:first"]);
        assert_eq!(query_for(&rows[0].action).unwrap().query, QueryPolicy::Set("second pinned witness".into()));
        assert!(project(0, &usage, &actions).is_empty());
        assert_eq!(configured(&serde_json::Value::Null).count, 5);
        assert_eq!(configured(&serde_json::json!({"count": 77})).count, 77);
    }

    #[test]
    fn frequent_commands_refuse_stale_usage_rank_and_gate_fallback_wires() {
        let usage = HashMap::from([("query:literal".into(), 12), ("queryexec:foreign".into(), 7)]);
        let rows = project(2, &usage, &[]);
        assert_eq!(rows[0].action.label, "query:literal");
        assert_eq!(rows[0].action.desc, "Command");
        assert_eq!(query_for(&rows[0].action).unwrap().query, QueryPolicy::Set("literal".into()));
        assert!(query_for(&rows[1].action).is_none());
        let stale = HashMap::from([("query:literal".into(), 12), ("queryexec:foreign".into(), 13)]);
        assert!(!row_current(&rows[0], 2, &stale, &[]));
        assert!(!row_current(&rows[0], 2, &usage, &[action("query:literal", None)]));
    }
}
