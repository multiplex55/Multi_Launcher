//! Ordered projection and checked activation for the Pinned Commands card.
use super::*;
use multi_launcher::actions::{ActionIdLookup, load_actions};
use multi_launcher::dashboard::widgets::{PinnedCommandsConfig, PinnedLayout, resolve_pinned_action};
use multi_launcher::plugins::fav::{FAV_FILE, FavEntry, load_favs};

#[derive(Default)]
pub(super) struct UiState {
    lookup: Option<(u64, Arc<ActionIdLookup>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PinnedRow {
    index: usize,
    occurrence: usize,
    key: String,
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
    config: Arc<PinnedCommandsConfig>,
    favorites: Arc<Vec<FavEntry>>,
    row: PinnedRow,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct DocumentOrigin {
    pin: Origin,
    canonical: Arc<[Action]>,
    catalog_epoch: Arc<AtomicU64>,
}

pub(super) fn configured(settings: &serde_json::Value) -> PinnedCommandsConfig {
    serde_json::from_value(settings.clone()).unwrap_or_default()
}

fn project(
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> Vec<PinnedRow> {
    let mut counts = HashMap::new();
    config.action_ids.iter().enumerate().filter_map(|(index, key)| {
        let action = resolve_pinned_action(actions, favorites, key)?;
        let identity = (action.action.clone(), action.args.clone(), action.label.clone());
        let count = counts.entry(identity).or_insert(0);
        let occurrence = *count;
        *count += 1;
        Some(PinnedRow { index, occurrence, key: key.clone(), action })
    }).collect()
}

fn query_invocation(action: &Action) -> Option<multi_launcher::commands::CommandInvocation> {
    let invocation = parse_command(action.clone(), Some(action.label.clone()), ActivationSource::Dashboard).ok()?;
    matches!(&invocation.command, Command::Query(QueryCommand::Set { .. })).then_some(invocation)
}

fn checked_query(
    row: &PinnedRow,
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> Option<CommandOutcome> {
    if !row_is_current(row, config, actions, favorites) {
        return None;
    }
    let invocation = query_invocation(&row.action)?;
    let Command::Query(command) = &invocation.command else { return None; };
    let outcome = handle_query(command, invocation.source);
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

fn row_is_current(
    row: &PinnedRow,
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> bool {
    config.action_ids.get(row.index) == Some(&row.key)
        && project(config, actions, favorites).iter().any(|current| current == row)
}

fn saved_document_for_row(
    row: &PinnedRow,
    actions: &ActionIdLookup,
) -> Option<multi_launcher::commands::ExternalCommand> {
    // This branch owns saved Actions documents. Favorite document dispatch
    // will need its own authority, even when the path is also in Actions.
    if row.key.starts_with("fav:") || actions.get(&row.key) != Some(&row.action) {
        return None;
    }
    external_launch::saved_document(&row.action)
}

impl Origin {
    fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && snapshot.pinned_favorites.as_ref().is_some_and(|entries| entries == &self.favorites)
                && snapshot.slots.iter().any(|slot| {
                    slot.identity == self.slot
                        && matches!(&slot.widget, Widget::PinnedCommands(config) if config == self.config.as_ref())
                })
        })
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.search_catalog.canonical_revision == self.catalog_revision
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && self.layout_current()
    }

    fn durable_catalog(&self, expected: &[Action]) -> anyhow::Result<(ActionIdLookup, Vec<FavEntry>)> {
        let layout = DashboardLayout::reload(self.source.path(), &WidgetRegistry::with_defaults())?;
        anyhow::ensure!(super::project(&layout).iter().any(|slot| {
            slot.identity == self.slot
                && matches!(&slot.widget, Widget::PinnedCommands(config) if config == self.config.as_ref())
        }), "Pinned command slot changed.");
        let actions = load_actions(crate::gpui_frontend::add_action::ACTIONS_FILE)?;
        let favorites = load_favs(FAV_FILE)?;
        anyhow::ensure!(actions.as_slice() == expected && favorites.as_slice() == self.favorites.as_slice(),
            "Pinned command catalog changed.");
        Ok((ActionIdLookup::new(Arc::new(actions)), favorites))
    }
}

impl DocumentOrigin {
    pub(in crate::gpui_frontend) fn action(&self) -> &Action {
        &self.pin.row.action
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.pin.current(root, window, cx)
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.catalog_epoch.load(Ordering::Acquire) == self.pin.catalog_revision
            && self.pin.layout_current()
    }

    pub(in crate::gpui_frontend) fn durable_document(
        &self,
        action: &Action,
        command: &multi_launcher::commands::ExternalCommand,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(action == self.action() && self.layout_current(), "Pinned document changed.");
        let (actions, favorites) = self.pin.durable_catalog(&self.canonical)?;
        anyhow::ensure!(row_is_current(&self.pin.row, &self.pin.config, &actions, &favorites)
            && saved_document_for_row(&self.pin.row, &actions).as_ref() == Some(command),
            "Pinned document changed.");
        Ok(())
    }
}

impl RootWindow {
    fn pinned_actions(&mut self) -> Arc<ActionIdLookup> {
        let revision = self.search_catalog.canonical_revision;
        let lookup = &mut self.dashboard_ui.pinned_commands.lookup;
        if let Some((_, actions)) = lookup.as_ref().filter(|(issued, _)| *issued == revision) {
            return actions.clone();
        }
        let actions = Arc::new(ActionIdLookup::new(Arc::new(self.search_catalog.canonical_saved.to_vec())));
        *lookup = Some((revision, actions.clone()));
        actions
    }

    pub(super) fn dashboard_pinned_commands_tile(
        &mut self,
        slot: &Slot,
        config: &PinnedCommandsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        favorites: Option<&Arc<Vec<FavEntry>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = appearance::current(cx).metrics;
        let gap = px(metrics.item_spacing_x);
        let mut card = div().id("dashboard-pinned-commands").min_w_0().flex().gap_x(gap)
            .gap_y(px(metrics.item_spacing_y)).items_start();
        card = match config.layout {
            PinnedLayout::List => card.flex_col(),
            PinnedLayout::Grid => card.flex_wrap(),
        };
        if config.action_ids.is_empty() {
            return card.child(Label::new("Pick actions or favorites in the widget settings.")
                .id("dashboard-pins-empty")).into_any_element();
        }
        let Some(favorites) = favorites else {
            return card.child(Label::new("Favorites unavailable.").id("dashboard-pins-unavailable"))
                .into_any_element();
        };
        let actions = self.pinned_actions();
        let rows = project(config, &actions, favorites);
        if rows.is_empty() {
            return card.child(Label::new("Pick actions or favorites in the widget settings.")
                .id("dashboard-pins-empty")).into_any_element();
        }
        let config = Arc::new(config.clone());
        for row in rows {
            let origin = Origin {
                source: self.dashboard_source.clone(),
                slot: slot.identity.clone(),
                generation,
                epoch,
                revision,
                catalog_revision: self.search_catalog.canonical_revision,
                config: config.clone(),
                favorites: favorites.clone(),
                row,
            };
            let label = origin.row.action.label.clone();
            let supported = query_invocation(&origin.row.action).is_some()
                || saved_document_for_row(&origin.row, &actions).is_some();
            card = card.child(Button::new(("dashboard-pinned-command", origin.row.index))
                .small().h(px(28.)).px(px(metrics.button_padding_x))
                .max_w_full().label(label.clone()).accessibility_label(label)
                .tab_stop(supported).disabled(!supported)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_dashboard_pin(origin.clone(), window, cx);
                })));
        }
        card.into_any_element()
    }

    fn activate_dashboard_pin(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || !origin.current(self, window, cx) {
            return;
        }
        if let Some(command) = saved_document_for_row(&origin.row, &self.pinned_actions()) {
            let Some(native) = self.native_window else { return; };
            let guard = external_launch::OmniGuard {
                catalog: Arc::new(AtomicBool::new(true)),
                lease: Arc::new(AtomicBool::new(true)),
                effect_gate: Arc::new(external_launch::EffectGate::default()),
                visibility: self.root_visibility.clone(),
                revision: origin.revision,
                native,
                admission: self.restart_admission.clone(),
            };
            let origin = DocumentOrigin {
                pin: origin,
                canonical: self.search_catalog.canonical_saved.clone(),
                catalog_epoch: self.search_catalog.canonical_epoch.clone(),
            };
            self.start_dashboard_pinned_document(command, origin, guard, window, cx);
            return;
        }
        if query_invocation(&origin.row.action).is_none() {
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
        let expected_actions = self.search_catalog.canonical_saved.clone();
        let reviewed = origin.clone();
        let work = cx.background_executor().spawn(async move {
            let (lookup, favorites) = reviewed.durable_catalog(&expected_actions)?;
            checked_query(&reviewed.row, &reviewed.config, &lookup, &favorites)
                .ok_or_else(|| anyhow::anyhow!("Pinned command changed."))
        });
        cx.spawn(async move |root, cx| {
            let _focus_guard = focus_guard;
            let outcome = work.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !focus_lease.load(Ordering::Acquire)
                    || !focus.is_focused(window) || window.has_active_dialog(cx)
                    || !origin.current(root, window, cx)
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
    use super::{Action, ActionIdLookup, FavEntry, PinnedCommandsConfig, PinnedLayout,
        checked_query, project, query_invocation};
    use multi_launcher::commands::{ActivationSource, QueryPolicy};
    use std::sync::Arc;

    #[cfg(windows)]
    #[test]
    fn pinned_saved_document_admits_exact_catalog_occurrence_and_rejects_favorite_aliases() {
        use super::{row_is_current, saved_document_for_row};

        let first = action(r"C:\Pinned fixtures\Café first witness.txt", None);
        let second = action(r"C:\Pinned fixtures\Café second witness.txt", Some(""));
        let lookup = ActionIdLookup::new(Arc::new(vec![first.clone(), second.clone()]));
        let favorite = FavEntry {
            label: first.label.clone(),
            action: first.action.clone(),
            args: first.args.clone(),
        };
        let config = PinnedCommandsConfig {
            action_ids: vec![first.action.clone(), second.action.clone(), first.action.clone(),
                format!("fav:{}", favorite.label)],
            layout: PinnedLayout::Grid,
        };
        let favorites = [favorite];
        let rows = project(&config, &lookup, &favorites);
        let third = &rows[2];
        assert_eq!(third.occurrence, 1);
        assert_eq!(saved_document_for_row(third, &lookup).unwrap().target, first.action);
        assert_eq!(saved_document_for_row(&rows[1], &lookup).unwrap().target, second.action);
        assert!(saved_document_for_row(&rows[3], &lookup).is_none());

        let mut changed = config;
        changed.action_ids.swap(1, 2);
        assert!(!row_is_current(third, &changed, &lookup, &favorites));
        let new_catalog = ActionIdLookup::new(Arc::new(vec![
            Action { args: Some("should-not-launch".into()), ..first },
            second,
        ]));
        let changed_rows = project(&changed, &new_catalog, &favorites);
        assert!(saved_document_for_row(&changed_rows[0], &new_catalog).is_none());
    }

    fn action(wire: &str, args: Option<&str>) -> Action {
        Action {
            label: "Pinned witness".into(), desc: String::new(), action: wire.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn pinned_query_checks_configured_occurrence_payload_and_stock_audit_label() {
        let first = action("query:first", None);
        let second = action("query:second", Some(r#"{"query":"witness"}"#));
        let lookup = ActionIdLookup::new(Arc::new(vec![first.clone(), second.clone()]));
        let config = PinnedCommandsConfig {
            action_ids: vec![first.action.clone(), "missing".into(), second.action.clone(), first.action.clone()],
            layout: PinnedLayout::Grid,
        };
        let rows = project(&config, &lookup, &[]);
        assert_eq!(rows.iter().map(|row| (row.index, row.occurrence)).collect::<Vec<_>>(),
            [(0, 0), (2, 0), (3, 1)]);
        let outcome = checked_query(&rows[1], &config, &lookup, &[]).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("second witness".into()));
        let invocation = query_invocation(&rows[1].action).unwrap();
        assert_eq!(invocation.query_override.as_deref(), Some("Pinned witness"));
        assert_eq!(invocation.source, ActivationSource::Dashboard);
        let changed = ActionIdLookup::new(Arc::new(vec![first, action("query:second", Some(r#"{"query":"changed"}"#))]));
        assert!(checked_query(&rows[1], &config, &changed, &[]).is_none());
        let mut moved = config.clone();
        moved.action_ids.swap(0, 2);
        assert!(checked_query(&rows[1], &moved, &lookup, &[]).is_none());
        assert!(query_invocation(&action("queryexec:second", None)).is_none());
    }

    #[test]
    fn pinned_query_rejects_a_new_first_matching_favorite() {
        let lookup = ActionIdLookup::new(Arc::new(Vec::new()));
        let config = PinnedCommandsConfig { action_ids: vec!["fav:Witness".into()], ..Default::default() };
        let painted = FavEntry { label: "witness".into(), action: "query:first".into(), args: None };
        let row = project(&config, &lookup, std::slice::from_ref(&painted)).remove(0);
        let latest = [FavEntry { label: "WITNESS".into(), action: "query:other".into(), args: None }, painted];
        assert!(checked_query(&row, &config, &lookup, &latest).is_none());
    }
}
