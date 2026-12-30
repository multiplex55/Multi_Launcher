//! Stock Frequent Commands projection and checked activation of ranked rows.
use super::*;
use super::pinned_commands::dialogs::{Request, Route as DialogRoute};
use multi_launcher::actions::load_actions;
use multi_launcher::dashboard::widgets::FrequentCommandsConfig;
use multi_launcher::usage::{USAGE_FILE, load_usage};
use std::sync::OnceLock;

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

fn saved_command_for_row(row: &FrequentRow) -> Option<(SavedActionKind, multi_launcher::commands::ExternalCommand)> {
    // A fallback wire never acquires saved-action authority. The first exact
    // Action wins, including when that row is not supported.
    row.saved_index?;
    SavedActionKind::classify(&row.action)
}

fn available_command(row: &FrequentRow, verified: &[Action]) -> Option<(SavedActionKind, multi_launcher::commands::ExternalCommand)> {
    saved_command_for_row(row).filter(|(kind, _)| kind.available(&row.action, verified))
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

// Stock also displays usage-only keys. Only an exact, argument-free dialog
// can open from such a key. Saved document and external action checks stay separate.
fn dialog_for(row: &FrequentRow) -> Option<DialogRoute> {
    if row.wire != row.action.action { return None; }
    DialogRoute::classify(&row.action)
}

enum CheckedCommand {
    Query(CommandOutcome),
    Dialog(DialogRoute),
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
        self.check_durable_at(expected, crate::gpui_frontend::add_action::ACTIONS_FILE, USAGE_FILE, |_| true)
    }

    fn check_durable_at(
        &self,
        expected: &[Action],
        actions_path: &str,
        usage_path: &str,
        accept_usage: impl FnOnce(&HashMap<String, u32>) -> bool,
    ) -> anyhow::Result<()> {
        let layout = DashboardLayout::reload(&self.source.path(), &WidgetRegistry::with_defaults())?;
        anyhow::ensure!(self.matches_slot(&super::project(&layout)), "Frequent command slot changed.");
        let actions = load_actions(actions_path)?;
        let usage = load_usage(usage_path)?;
        anyhow::ensure!(actions.as_slice() == expected
            && accept_usage(&usage)
            && row_current(&self.row, self.count, &usage, &actions),
            "Frequent command changed. Choose the current row again.");
        Ok(())
    }

    fn durable_command(&self, expected: &[Action]) -> anyhow::Result<CheckedCommand> {
        self.check_durable_row(expected)?;
        if let Some(route) = dialog_for(&self.row) {
            return Ok(CheckedCommand::Dialog(route));
        }
        query_for(&self.row.action).map(CheckedCommand::Query)
            .ok_or_else(|| anyhow::anyhow!("Frequent command is no longer available."))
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

struct UsagePublication {
    effective: HashMap<String, u32>,
    own_increment: bool,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct SavedOrigin {
    origin: Origin,
    pub(in crate::gpui_frontend) kind: SavedActionKind,
    canonical: Arc<[Action]>,
    catalog_epoch: Arc<AtomicU64>,
    usage: Arc<HashMap<String, u32>>,
    publication: Arc<OnceLock<UsagePublication>>,
}

impl SavedOrigin {
    fn new(origin: Origin, kind: SavedActionKind, root: &RootWindow) -> Self {
        Self {
            origin,
            kind,
            canonical: root.search_catalog.canonical_saved.clone(),
            catalog_epoch: root.search_catalog.canonical_epoch.clone(),
            usage: Arc::new(root.search_catalog.usage.clone()),
            publication: Arc::new(OnceLock::new()),
        }
    }

    pub(in crate::gpui_frontend) fn action(&self) -> &Action { self.origin.action() }
    pub(in crate::gpui_frontend) fn revision(&self) -> u64 { self.origin.revision() }

    // Publication belongs to the root that issued the receipt. A later local
    // usage edit wins over both stale-read recovery and successful audit data.
    pub(in crate::gpui_frontend) fn publish_usage(&self, live: &mut HashMap<String, u32>) -> bool {
        if &*live != self.usage.as_ref() {
            return false;
        }
        if let Some(publication) = self.publication.get() {
            live.clone_from(&publication.effective);
        }
        true
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.origin.current(root, window, cx) && self.usage.as_ref() == &root.search_catalog.usage
            && self.kind.available(self.action(), &root.search_catalog.verified_folders)
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.catalog_epoch.load(Ordering::Acquire) == self.origin.catalog_revision && self.origin.layout_current()
    }

    pub(in crate::gpui_frontend) fn durable_association(
        &self, command: &multi_launcher::commands::ExternalCommand,
    ) -> anyhow::Result<()> {
        self.durable_association_at(command, crate::gpui_frontend::add_action::ACTIONS_FILE, USAGE_FILE)
    }

    fn durable_association_at(
        &self, command: &multi_launcher::commands::ExternalCommand, actions_path: &str, usage_path: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(saved_command_for_row(&self.origin.row)
            .is_some_and(|(kind, actual)| kind == self.kind && &actual == command),
            "Frequent saved action changed.");
        self.origin.check_durable_at(&self.canonical, actions_path, usage_path, |usage| {
            if usage == self.usage.as_ref() {
                return true;
            }
            // There is no Usage watcher. Reject this activation and render
            // the observed ranking so a fresh selection can succeed.
            let _ = self.publication.set(UsagePublication {
                effective: usage.clone(), own_increment: false,
            });
            false
        })
    }

    // The launch already succeeded. Never discard its audit when a competing
    // write changed Usage, but do withhold the stale label and focus handoff.
    pub(in crate::gpui_frontend) fn record_usage(&self, path: &str, key: &str) -> anyhow::Result<u32> {
        let (count, mut effective) = multi_launcher::usage::record_usage_with_prior(path, key)?;
        let own_increment = &effective == self.usage.as_ref() && key == self.origin.row.wire
            && count == self.origin.row.usage.saturating_add(1);
        effective.insert(key.to_owned(), count);
        let _ = self.publication.set(UsagePublication { effective, own_increment });
        Ok(count)
    }

    fn completed_usage(&self, live: &HashMap<String, u32>) -> bool {
        self.publication.get().is_some_and(|result| result.own_increment && &result.effective == live)
    }

    pub(in crate::gpui_frontend) fn handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        let epoch = self.origin.epoch;
        (root.dashboard_epoch == epoch
            || (!window.is_window_active() && root.dashboard_epoch == epoch.wrapping_add(1)))
            && Arc::ptr_eq(&self.origin.source, &root.dashboard_source)
            && self.layout_current()
            && self.kind.available(self.action(), &root.search_catalog.verified_folders)
            && self.completed_usage(&root.search_catalog.usage)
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
            .gap(px(metrics.item_spacing_y)).min_w_0().child(Label::new("Frequent commands"));
        for row in rows {
            let label = row.action.label.clone();
            let supported = query_for(&row.action).is_some() || saved_document_for_row(&row).is_some()
                || dialog_for(&row).is_some_and(|route| route.enabled(self))
                || available_command(&row, &self.search_catalog.verified_folders).is_some();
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
                    if supported {
                        root.activate_dashboard_frequent_command(origin.clone(), window, cx);
                    }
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
        if let Some((kind, command)) = available_command(&origin.row, &self.search_catalog.verified_folders) {
            let origin = SavedOrigin::new(origin, kind, self);
            self.start_dashboard_frequent_saved(command, origin, window, cx);
            return;
        }
        let dialog = dialog_for(&origin.row);
        if !dialog.is_some_and(|route| route.enabled(self)) && query_for(&origin.row.action).is_none() {
            return;
        }
        let request = Request::begin(self, cx);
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
        let work = cx.background_executor().spawn(async move { reviewed.durable_command(&expected) });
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
                let Some(issued_query) = request.current_query(root, window, cx) else { return; };
                match outcome {
                    Ok(CheckedCommand::Dialog(route)) => {
                        if dialog != Some(route) || !route.enabled(root) { return; }
                        if let Some(label) = route.search_label(origin.action()) {
                            if !root.publish_dashboard_dialog_label(issued_query, label, origin.revision, window, cx)
                                || !Arc::ptr_eq(&origin.source, &root.dashboard_source)
                                || !origin.layout_current() || !route.enabled(root)
                                || origin.catalog_revision != root.search_catalog.canonical_revision
                                || !row_current(&origin.row, origin.count, &root.search_catalog.usage, &root.search_catalog.canonical_saved)
                            { return; }
                        }
                        route.dispatch(root, window, cx);
                    }
                    Ok(CheckedCommand::Query(outcome)) => {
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

    #[cfg(windows)]
    #[test]
    fn frequent_application_requires_first_canonical_row_and_exact_rank() {
        let wire = r"C:\Fixture app\Alias.exe";
        let usage = HashMap::from([(wire.to_owned(), 4), ("query:other".into(), 5)]);
        let catalog = [action(wire, Some("--first")), action(wire, Some("--never"))];
        let fallback = project(2, &usage, &[]).remove(1);
        assert!(super::saved_command_for_row(&fallback).is_none());
        let row = project(2, &usage, &catalog).remove(1);
        assert_eq!(row.saved_index, Some(0));
        let (kind, command) = super::saved_command_for_row(&row).unwrap();
        assert_eq!(kind, super::SavedActionKind::Application);
        assert_eq!(command.args.as_deref(), Some("--first"));
        assert!(!row_current(&row, 1, &usage, &catalog));
        assert!(!row_current(&row, 2, &usage, &catalog[1..]));
        let mut reordered = usage;
        reordered.insert(wire.into(), 6);
        assert!(!row_current(&row, 2, &reordered, &catalog));
        for invalid in ["tool.exe", r"\\host\share\tool.exe", r"C:\app.cmd", "fav:tool.exe"] {
            let actions = [action(invalid, Some("--first")), action(invalid, None)];
            let row = project(1, &HashMap::from([(invalid.into(), 1)]), &actions).remove(0);
            assert_eq!(row.saved_index, Some(0));
            assert!(super::saved_command_for_row(&row).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn frequent_application_rechecks_durable_snapshot_and_tracks_only_its_own_rank_change() {
        check_saved_ranking(super::SavedActionKind::Application, r"C:\Fixture\app.exe", Some("--first"));
    }

    #[cfg(windows)]
    #[test]
    fn frequent_folder_and_url_recheck_durable_snapshot_and_own_usage_reorder() {
        check_saved_ranking(super::SavedActionKind::Folder, r"C:\Fixture\Café Alpha", None);
        check_saved_ranking(super::SavedActionKind::Url,
            "http://127.0.0.1:38123/fixture%20path?probe=Alpha%2fTag", None);
    }

    #[cfg(windows)]
    #[test]
    fn frequent_folder_and_url_require_first_saved_match_and_verified_folder_membership() {
        use super::{SavedActionKind, available_command};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        let url = "HTTPS://Example.COM:443/a.txt?probe=Mixed%2fValue#Part";
        for (wire, kind) in [(path, SavedActionKind::Folder), (url, SavedActionKind::Url)] {
            let usage = HashMap::from([(wire.into(), 7)]);
            let saved = action(wire, Some("  "));
            let mut later = action(wire, None);
            later.label.push_str(" duplicate");
            let verified = if kind == SavedActionKind::Folder {
                crate::gpui_frontend::saved_folder::verified_actions(&[saved.clone(), later.clone()])
            } else {
                vec![]
            };
            let fallback = project(1, &usage, &[]).remove(0);
            assert!(available_command(&fallback, &verified).is_none());
            let ranked = project(1, &usage, &[saved, later.clone()]).remove(0);
            let (actual, command) = available_command(&ranked, &verified).unwrap();
            assert_eq!((actual, command.target.as_str()), (kind, wire));
            assert_eq!(ranked.saved_index, Some(0));
            if kind == SavedActionKind::Folder {
                assert!(available_command(&ranked, &[later.clone()]).is_none());
            }
            let unsupported = project(1, &usage, &[action(wire, Some("--unsupported")), later]).remove(0);
            assert!(available_command(&unsupported, &verified).is_none());
        }
        for raw in ["https://user:pwd@example.com", "https://host/%2Z", "ftp://host/", r"\\host\share\folder"] {
            let row = project(1, &HashMap::from([(raw.into(), 1)]), &[action(raw, None)]).remove(0);
            assert!(available_command(&row, &[row.action.clone()]).is_none(), "{raw}");
        }
    }

    #[cfg(windows)]
    fn check_saved_ranking(kind: super::SavedActionKind, wire: &str, args: Option<&str>) {
        use super::{Origin, SavedOrigin, Source};
        use crate::gpui_frontend::wake::HashWakeSignal;
        use multi_launcher::usage::{load_usage, save_usage};
        use std::sync::{Arc, OnceLock, atomic::{AtomicU64, Ordering}};

        let temp = tempfile::tempdir().unwrap();
        let layout = temp.path().join("dashboard.json");
        let actions = temp.path().join("actions.json");
        let usage_path = temp.path().join("usage.json");
        let path = usage_path.to_str().unwrap();
        let write_layout = |count: usize| {
            std::fs::write(&layout, serde_json::json!({"slots":[{
                "id":"fixture", "widget":"frequent_commands", "row":0, "col":0, "settings":{"count":count}
            }]}).to_string()).unwrap();
        };
        write_layout(2);
        let catalog = vec![action(wire, args), action(wire, Some("--second"))];
        let usage = HashMap::from([(wire.to_owned(), 4), ("query:other".to_owned(), 5)]);
        std::fs::write(&actions, serde_json::to_vec(&catalog).unwrap()).unwrap();
        save_usage(path, &usage).unwrap();
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(layout.to_str().unwrap().into());
        let source = Arc::new(Source::start(settings, true, temp.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default())));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = source.snapshot() { break snapshot; }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        let receipt = SavedOrigin {
            kind,
            origin: Origin {
                source: source.clone(), slot: snapshot.slots[0].identity.clone(),
                generation: snapshot.generation, epoch: 3, revision: 4, catalog_revision: 5,
                count: 2, row: project(2, &usage, &catalog).remove(1),
            },
            canonical: catalog.clone().into(), catalog_epoch: Arc::new(AtomicU64::new(5)),
            usage: Arc::new(usage.clone()), publication: Arc::new(OnceLock::new()),
        };
        let fresh = || SavedOrigin { publication: Arc::new(OnceLock::new()), ..receipt.clone() };
        let (selected_kind, command) = super::saved_command_for_row(&receipt.origin.row).unwrap();
        assert_eq!(selected_kind, kind);
        let check = |origin: &SavedOrigin| origin.durable_association_at(&command, actions.to_str().unwrap(), path);
        let mut wrong = command.clone();
        wrong.target.push('x');
        assert!(receipt.durable_association_at(&wrong, actions.to_str().unwrap(), path).is_err());
        check(&receipt).unwrap();
        assert!(receipt.layout_current());
        receipt.catalog_epoch.store(6, Ordering::Release);
        assert!(!receipt.layout_current());
        assert_eq!(receipt.record_usage(path, wire).unwrap(), 5);
        let own = load_usage(path).unwrap();
        assert_eq!(project(2, &own, &catalog)[0].wire, wire);
        assert!(receipt.completed_usage(&own));
        assert!(!receipt.completed_usage(&usage));
        let mut live = usage.clone();
        assert!(receipt.publish_usage(&mut live));
        assert_eq!(live, own);

        // A pre-spawn rank change refuses the old selection but publishes
        // the verified map. The next painted rank is immediately actionable.
        let stale = fresh();
        assert!(check(&stale).is_err());
        let mut recovered = usage.clone();
        assert!(stale.publish_usage(&mut recovered));
        assert_eq!(recovered, own);
        assert!(!stale.completed_usage(&recovered));
        let mut next = fresh();
        next.origin.row = project(2, &recovered, &catalog).remove(0);
        next.usage = Arc::new(recovered);
        check(&next).unwrap();

        let mut changed = usage.clone();
        changed.insert("query:other".into(), 6);
        save_usage(path, &changed).unwrap();
        assert!(!stale.publish_usage(&mut changed));
        assert_eq!(changed["query:other"], 6);
        let other = fresh();
        assert_eq!(other.record_usage(path, wire).unwrap(), 5);
        assert!(!other.completed_usage(&own));
        let mut latest = usage.clone();
        assert!(other.publish_usage(&mut latest));
        assert_eq!(latest, load_usage(path).unwrap());
        assert!(!other.completed_usage(&latest));
        assert!(!receipt.completed_usage(&latest));

        // A failed audit cannot synthesize a count or claim label handoff.
        save_usage(path, &usage).unwrap();
        let failed = fresh();
        check(&failed).unwrap();
        std::fs::write(path, b"invalid").unwrap();
        assert!(failed.record_usage(path, wire).is_err());
        let mut retained = usage.clone();
        assert!(failed.publish_usage(&mut retained));
        assert_eq!(retained, usage);
        assert!(!failed.completed_usage(&retained));
        std::fs::write(path, b"[]").unwrap();
        save_usage(path, &usage).unwrap();
        check(&fresh()).unwrap();
        std::fs::write(&actions, serde_json::to_vec(&catalog[1..]).unwrap()).unwrap();
        assert!(check(&fresh()).is_err());
        std::fs::write(&actions, serde_json::to_vec(&catalog).unwrap()).unwrap();
        write_layout(1);
        assert!(check(&fresh()).is_err());
        source.shutdown();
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
        let wire = r"C:\Docs\a.txt";
        let usage = HashMap::from([(wire.into(), 1)]);
        let rows = project(1, &usage, &[action(wire, Some("arguments")), action(wire, None)]);
        assert_eq!(saved_document_for_row(&rows[0]).unwrap().args.as_deref(), Some("arguments"));
        for (wire, args) in [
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
    fn frequent_dialog_keys_never_promote_arguments_or_external_operations() {
        for wire in ["settings:dialog", "diagram:studio", "foldersize:open", "json_utility:format"] {
            let usage = HashMap::from([(wire.to_owned(), 7)]);
            let fallback = project(1, &usage, &[]).remove(0);
            assert!(super::dialog_for(&fallback).is_some());
            let saved = project(1, &usage, &[action(wire, None)]).remove(0);
            assert_eq!(super::dialog_for(&saved), super::dialog_for(&fallback));
            assert!(!row_current(&fallback, 1, &usage, &[action(wire, None)]));
            let with_args = project(1, &usage, &[action(wire, Some("payload")), action(wire, None)]).remove(0);
            assert!(super::dialog_for(&with_args).is_none());
        }
        for wire in ["settings:dialog ", "query:settings", "clipboard:example", "launcher:hide", "rename:run"] {
            let usage = HashMap::from([(wire.to_owned(), 7)]);
            assert!(super::dialog_for(&project(1, &usage, &[])[0]).is_none());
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
