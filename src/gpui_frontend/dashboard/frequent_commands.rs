//! Stock Frequent Commands projection and checked query and document activation.
use super::*;
use multi_launcher::actions::load_actions;
use multi_launcher::dashboard::widgets::FrequentCommandsConfig;
use multi_launcher::usage::{USAGE_FILE, load_usage};

#[derive(Clone, Debug, PartialEq, Eq)]
struct FrequentRow {
    index: usize,
    wire: String,
    usage: u32,
    saved_index: Option<usize>,
    action: Action,
}

#[derive(Clone)]
pub(super) struct Origin {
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
    ranked.into_iter().take(count).enumerate().map(|(index, (wire, usage))| {
        let saved_index = actions.iter().position(|action| action.action == *wire);
        FrequentRow {
            index,
            wire: wire.clone(),
            usage: *usage,
            saved_index,
            action: saved_index.map(|i| actions[i].clone()).unwrap_or_else(|| Action {
                label: wire.clone(), desc: "Command".into(), action: wire.clone(), args: None,
            }),
        }
    }).collect()
}

fn saved_document_for_row(row: &FrequentRow) -> Option<multi_launcher::commands::ExternalCommand> {
    // A synthesized fallback can have exactly the same fields as a saved Action.
    row.saved_index?;
    #[cfg(windows)]
    if !multi_launcher::actions::exec::ordinary_local_path_is_admissible(std::path::Path::new(&row.wire)) {
        return None;
    }
    #[cfg(not(windows))]
    if matches!(row.wire.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..]) {
        return None;
    }
    external_launch::saved_document(&row.action)
}

#[cfg(windows)]
fn check_document_target(
    row: &FrequentRow,
    command: &multi_launcher::commands::ExternalCommand,
    check_local: impl FnOnce(&std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(saved_document_for_row(row).as_ref() == Some(command), "Frequent document changed.");
    // A drive-qualified path can still name a mapped network volume. Check it
    // before the shared association worker attempts any file metadata reads.
    check_local(std::path::Path::new(&command.target))
        .map_err(|error| anyhow::anyhow!("Frequent document is unavailable: {error}"))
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

    pub(super) fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation && self.matches_slot(&snapshot.slots)
        })
    }

    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.search_catalog.canonical_revision == self.catalog_revision
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && self.layout_current()
            && row_current(
                &self.row, self.count, &root.search_catalog.usage, &root.search_catalog.canonical_saved,
            )
    }

    fn check_durable_row(&self, expected: &[Action]) -> anyhow::Result<()> {
        let layout = DashboardLayout::reload(self.source.path(), &WidgetRegistry::with_defaults())?;
        anyhow::ensure!(self.matches_slot(&super::project(&layout)), "Frequent command slot changed.");
        let actions = load_actions(crate::gpui_frontend::add_action::ACTIONS_FILE)?;
        let usage = load_usage(USAGE_FILE)?;
        anyhow::ensure!(actions.as_slice() == expected
            && row_current(&self.row, self.count, &usage, &actions),
            "Frequent command changed. Choose the current row again.");
        Ok(())
    }

    fn durable_query(&self, expected: &[Action]) -> anyhow::Result<CommandOutcome> {
        self.check_durable_row(expected)?;
        query_for(&self.row.action).ok_or_else(|| anyhow::anyhow!("Frequent command is no longer available."))
    }

    pub(super) fn durable_document(
        &self, expected: &[Action], command: &multi_launcher::commands::ExternalCommand,
    ) -> anyhow::Result<()> {
        self.check_durable_row(expected)?;
        #[cfg(windows)]
        { check_document_target(&self.row, command, multi_launcher::actions::exec::checked_local_file) }
        #[cfg(not(windows))]
        {
            anyhow::ensure!(saved_document_for_row(&self.row).as_ref() == Some(command),
                "Frequent document changed.");
            Ok(())
        }
    }

    pub(super) fn action(&self) -> &Action { &self.row.action }
    pub(super) fn catalog_revision(&self) -> u64 { self.catalog_revision }
    pub(super) fn revision(&self) -> u64 { self.revision }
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
            let supported = query_for(&row.action).is_some() || saved_document_for_row(&row).is_some();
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
        if window.has_active_dialog(cx) || window.has_active_prompt() || !origin.current(self, window, cx) {
            return;
        }
        if let Some(command) = saved_document_for_row(&origin.row) {
            self.start_dashboard_document(command, DocumentOrigin::frequent(origin, self), window, cx);
            return;
        }
        if query_for(&origin.row.action).is_none() {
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
                    || window.has_active_dialog(cx) || window.has_active_prompt() || !origin.current(root, window, cx)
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
    use super::{configured, project, query_for, row_current, saved_document_for_row};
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
    fn frequent_document_requires_exact_saved_rank_even_when_fallback_looks_identical() {
        let wire = r"C:\Documents\Ranked witness.txt";
        let usage = HashMap::from([(wire.into(), 8), ("query:first".into(), 9)]);
        let fallback = project(2, &usage, &[]).remove(1);
        assert!(saved_document_for_row(&fallback).is_none());
        let saved = [fallback.action.clone(), action(wire, Some("wrong duplicate"))];
        let row = project(2, &usage, &saved).remove(1);
        assert_eq!(row.action, fallback.action);
        assert_eq!(saved_document_for_row(&row).unwrap().target, wire);
        assert!(row_current(&row, 2, &usage, &saved));
        assert!(!row_current(&row, 2, &usage, &[]));
        assert!(!row_current(&row, 2, &usage, &saved[1..]));
        assert!(!row_current(&row, 1, &usage, &saved));
        let mut updated = usage;
        updated.insert(wire.into(), 7);
        assert!(!row_current(&row, 2, &updated, &saved));
        updated.insert(wire.into(), 10);
        assert!(!row_current(&row, 2, &updated, &saved));
    }

    #[test]
    #[cfg(windows)]
    fn frequent_document_rechecks_mapped_drive_policy_on_exact_target() {
        let wire = r"Z:\Mapped\witness.txt";
        let usage = HashMap::from([(wire.into(), 1)]);
        let row = project(1, &usage, &[action(wire, None)]).remove(0);
        let command = saved_document_for_row(&row).unwrap();
        let error = super::check_document_target(&row, &command, |target| {
            assert_eq!(target, std::path::Path::new(wire));
            anyhow::bail!("not a local volume")
        }).unwrap_err();
        assert!(error.to_string().contains("not a local volume"));
        let mut changed = command;
        changed.target = r"C:\Other.txt".into();
        assert!(super::check_document_target(&row, &changed, |_| panic!("checked a substitute")).is_err());
    }

    #[test]
    fn frequent_document_never_uses_a_later_duplicate_or_unsupported_target() {
        for (wire, args) in [
            (r"C:\Docs\a.txt", Some("arguments")),
            (r"C:\Docs\a.exe", None),
            (r"\\server\share\a.txt", None),
            ("fav:document.txt", None),
        ] {
            let usage = HashMap::from([(wire.into(), 1)]);
            let rows = project(1, &usage, &[action(wire, args), action(wire, None)]);
            assert!(saved_document_for_row(&rows[0]).is_none(), "{wire}");
        }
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
