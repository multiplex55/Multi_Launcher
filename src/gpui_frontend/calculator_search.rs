//! Calculator search admission, history recording, and checked numeric-copy activation.
use super::RootWindow;
use gpui_kit::Context;
use multi_launcher::actions::Action;
use multi_launcher::commands::{ActivationSource, CalculatorCommand, Command, parse_action};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::calc_history::{CALC_HISTORY_FILE, MAX_ENTRIES, append_entry};
use multi_launcher::plugins_builtin::CalculatorPlugin;
use std::collections::{HashMap, HashSet};

pub(super) const SEARCH_PENDING_STATUS: &str = "Wait for the Calculator search to finish.";

pub(super) fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|enabled| enabled.contains("calculator"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "calculator")
}

impl RootWindow {
    pub(super) fn record_dashboard_calculation(&mut self, value: DashboardScalar, cx: &mut Context<Self>) {
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.calculator_search.dashboard_writes.push_back((value, permit));
        self.start_pending_calculator_search(cx);
    }

    pub(super) fn retire_calculator_membership(&mut self) {
        self.calculator_search.retire_membership();
        self.retire_dashboard_pending_quick_tool();
    }

    pub(super) fn start_pending_calculator_search(&mut self, cx: &mut Context<Self>) {
        if self.calculator_search.active {
            return;
        }
        // Serialize accepted card publications with Search so an immediate
        // history read cannot overtake a write or reorder two cards.
        if let Some((value, permit)) = self.calculator_search.begin_dashboard_write() {
            let task = cx.background_executor().spawn(async move {
                let _permit = permit;
                value.append_on_refresh();
            });
            cx.spawn(async move |root, cx| {
                task.await;
                let _ = root.update(cx, |root, cx| {
                    root.calculator_search.active = false;
                    if root.restart_status.as_deref() == Some(SEARCH_PENDING_STATUS) {
                        root.restart_status = None;
                    }
                    root.start_pending_calculator_search(cx);
                    cx.notify();
                });
            }).detach();
            return;
        }
        let Some(pending) = self.calculator_search.pending.take() else {
            return;
        };
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if !self.calculator_search.pending_current(&pending) || !publication_is_current(pending.generation,
            self.launcher_results.generation, &pending.query, &self.launcher_results.query, self.query.read(cx).value().as_str(),
            enabled(effective.as_deref(), self.enabled_capabilities.as_ref()), self.restart_admission.is_fenced()) { return; }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let Some(issued) = self.calculator_search.begin(&pending) else { return; };
        let query = pending.query.clone();
        let settings = self.search_catalog.calculator_settings.clone();
        let worker_enabled = effective.map(|membership| membership.into_owned());
        let caps = self.enabled_capabilities.clone();
        let task = cx.background_executor().spawn(async move {
            let output = run_search(&query, settings, worker_enabled, caps);
            (output, permit)
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (output, permit) = task.await;
            let accepted = owner.update(cx, |root, cx| {
                let effective = super::plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                let gate_enabled = enabled(effective.as_deref(), root.enabled_capabilities.as_ref());
                let current = publication_is_current(
                    pending.generation,
                    root.launcher_results.generation,
                    &pending.query,
                    &root.launcher_results.query,
                    root.query.read(cx).value().as_str(),
                    gate_enabled,
                    root.restart_admission.is_fenced(),
                ) && root.calculator_search.active_current(&issued);
                let live = configured_calculator(root.search_catalog.calculator_settings.as_ref());
                let Some(output) = output.admit(current, live.save_on_enter()) else {
                    root.quick_tool_calculator_publication(&pending.query, pending.generation, false);
                    return None;
                };
                let scalar = output.rows.iter().find_map(|(name, action)| {
                    classify(name, &pending.query, action).map(|_| action.clone())
                });
                let save_on_enter = output.save_on_enter;
                let mut actions = pending.other_rows;
                actions.splice(pending.insert_at..pending.insert_at, output.rows);
                root.publish_launcher_provider_results(pending.query.clone(), actions, false, cx);
                let generation = root.launcher_results.generation;
                root.calculator_search.scalar = scalar.map(|action| ScalarPublication {
                    generation, query: pending.query.clone(), action, save_on_enter,
                });
                super::saved_query::Echo::advance(
                    &mut root.saved_query_echo, &pending.query, pending.generation, generation,
                );
                root.calculator_search.history = output.history.map(|entries| HistoryReceipt {
                    generation,
                    entries,
                });
                root.quick_tool_calculator_publication(&pending.query, pending.generation, true);
                cx.notify();
                let write = output.append.map(|entry| {
                    cx.background_executor().spawn(async move {
                        append_entry(CALC_HISTORY_FILE, entry, MAX_ENTRIES).is_ok()
                    })
                });
                #[cfg(windows)]
                let gesture = root.calculator_search.take_gesture_publication(&issued, &pending.query, generation);
                #[cfg(not(windows))]
                let gesture = ();
                Some((write, generation, gesture))
            });
            // Publication claims the write. Keep the lane and restart permit until it
            // finishes so even an immediate history query observes the accepted entry.
            if let Ok(Some((write, generation, gesture))) = accepted {
                let write_ok = match write { Some(write) => write.await, None => true };
                if let Some(root) = owner.upgrade() {
                    let host = cx.update(|app| root.read(app).root_window);
                    if let Some(host) = host {
                        let _ = super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                            if root.calculator_search.active_current(&issued) {
                                root.deliver_dashboard_calculator_quick_tool(generation, window, cx);
                                if write_ok {
                                    root.deliver_saved_query_calculator(generation, window, cx);
                                }
                            }
                        });
                    }
                    #[cfg(windows)]
                    let _ = root.update(cx, |root, cx| {
                        if let Some(execution) = gesture {
                            if root.calculator_gesture_copy_current(&issued.query, generation, cx).is_some() {
                                root.schedule_gesture_query_execution(execution, true, cx);
                            }
                        }
                    });
                    #[cfg(not(windows))]
                    let _ = gesture;
                }
            }
            let _ = owner.update(cx, |root, cx| {
                if !root.calculator_search.finish(&issued) { return; }
                if root.restart_status.as_deref() == Some(SEARCH_PENDING_STATUS) {
                    root.restart_status = None;
                }
                drop(permit);
                root.start_pending_calculator_search(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(Default)]
pub(super) struct SearchOwner {
    pub active: bool,
    dashboard_writes: std::collections::VecDeque<(DashboardScalar, super::EffectPermit)>,
    active_request: Option<SearchRequest>,
    pub pending: Option<PendingSearch>,
    history: Option<HistoryReceipt>,
    scalar: Option<ScalarPublication>,
    saved_query: Option<super::saved_query::Pending>,
    membership_revision: u64,
    #[cfg(windows)]
    gesture: Option<(SearchRequest, super::gesture_query::PendingExecution)>,
}

struct ScalarPublication {
    generation: u64,
    query: String,
    action: Action,
    save_on_enter: bool,
}

#[cfg(test)]
#[test]
fn saved_scalar_receipt_checks_generation_query_action_and_live_save_mode() {
    let query = "= 6 * 7";
    for save_on_enter in [false, true] {
        let settings = serde_json::json!({"save_on_enter": save_on_enter});
        let output = run_search(query, Some(settings.clone()), None, None);
        let action = output.rows[0].1.clone();
        let owner = SearchOwner {
            scalar: Some(ScalarPublication {
                generation: 12, query: query.into(), action: action.clone(), save_on_enter,
            }),
            ..Default::default()
        };
        assert!(owner.scalar_current(12, query, &action, Some(&settings)));
        assert!(!owner.scalar_current(13, query, &action, Some(&settings)));
        assert!(!owner.scalar_current(12, "= 7 * 6", &action, Some(&settings)));
        let changed = serde_json::json!({"save_on_enter": !save_on_enter});
        assert!(!owner.scalar_current(12, query, &action, Some(&changed)));
        let mut forged = action.clone();
        forged.action = "calc:43".into();
        forged.label = "6 * 7 = 43".into();
        assert!(!owner.scalar_current(12, query, &forged, Some(&settings)));
        let mut retired = owner;
        retired.retire_history();
        assert!(!retired.scalar_current(12, query, &action, Some(&settings)));
    }
}

impl ScalarPublication {
    fn current(&self, generation: u64, query: &str, action: &Action, save_on_enter: bool) -> bool {
        self.generation == generation && self.query == query && self.action == *action
            && self.save_on_enter == save_on_enter
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchRequest {
    generation: u64,
    query: String,
    membership_revision: u64,
}

impl SearchOwner {
    fn begin_dashboard_write(&mut self) -> Option<(DashboardScalar, super::EffectPermit)> {
        if self.active { return None; }
        let write = self.dashboard_writes.pop_front()?;
        self.active = true;
        Some(write)
    }

    pub(super) fn defer_saved_query(&mut self, pending: super::saved_query::Pending) {
        self.saved_query = Some(pending);
    }

    pub(super) fn take_saved_query(&mut self, generation: u64) -> Option<super::saved_query::Pending> {
        if !self.saved_query.as_ref().is_some_and(|pending| pending.generation() == generation) { return None; }
        self.saved_query.take()
    }

    pub(super) fn scalar_current(
        &self, generation: u64, query: &str, action: &Action, settings: Option<&serde_json::Value>,
    ) -> bool {
        self.scalar.as_ref().is_some_and(|receipt| {
            receipt.current(generation, query, action, configured_calculator(settings).save_on_enter())
        })
    }

    #[cfg(windows)]
    pub(super) fn defer_gesture(&mut self, execution: super::gesture_query::PendingExecution, query: &str, generation: u64)
        -> Result<(), super::gesture_query::PendingExecution> {
        let request = self.active_request.as_ref().filter(|r| self.active_current(r) && r.query == query && r.generation == generation)
            .cloned().or_else(|| self.pending.as_ref().filter(|p| self.pending_current(p) && p.query == query && p.generation == generation)
                .map(|p| SearchRequest { query: p.query.clone(), generation: p.generation, membership_revision: p.membership_revision }));
        let Some(request) = request else { return Err(execution); };
        self.gesture = Some((request, execution));
        Ok(())
    }

    #[cfg(windows)]
    fn take_gesture_publication(&mut self, issued: &SearchRequest, query: &str, terminal: u64) -> Option<super::gesture_query::PendingExecution> {
        if !self.active_current(issued) || issued.query != query || terminal != issued.generation.wrapping_add(1).max(1) { return None; }
        take_owned_gesture(&mut self.gesture, issued)
    }

    pub(super) fn owns_request(&self, query: &str, generation: u64) -> bool {
        self.active_request.as_ref().is_some_and(|issued| self.active_current(issued) && issued.generation == generation && issued.query == query)
            || self.pending.as_ref().is_some_and(|pending| self.pending_current(pending) && pending.generation == generation && pending.query == query)
    }

    pub(super) fn enqueue(&mut self, query: String, generation: u64, other_rows: Vec<(String, Action)>, insert_at: usize) {
        self.pending = Some(PendingSearch { query, generation, other_rows, insert_at, membership_revision: self.membership_revision });
    }

    pub(super) fn retire_membership(&mut self) {
        self.membership_revision = self.membership_revision.wrapping_add(1);
        self.pending = None;
        self.retire_history();
        #[cfg(windows)]
        { self.gesture = None; }
        // An admitted evaluation or accepted history append owns the active
        // lane until its completion; no replacement worker can overtake it.
    }

    fn pending_current(&self, pending: &PendingSearch) -> bool { pending.membership_revision == self.membership_revision }

    fn begin(&mut self, pending: &PendingSearch) -> Option<SearchRequest> {
        if self.active || !self.dashboard_writes.is_empty() || !self.pending_current(pending) { return None; }
        let issued = SearchRequest { generation: pending.generation, query: pending.query.clone(), membership_revision: pending.membership_revision };
        self.active = true;
        self.active_request = Some(issued.clone());
        Some(issued)
    }

    fn active_current(&self, issued: &SearchRequest) -> bool {
        self.active && issued.membership_revision == self.membership_revision && self.active_request.as_ref() == Some(issued)
    }

    fn finish(&mut self, issued: &SearchRequest) -> bool {
        if self.active_request.as_ref() != Some(issued) { return false; }
        if self.saved_query.as_ref().is_some_and(|pending| pending.matches_request(&issued.query, issued.generation)) {
            self.saved_query = None;
        }
        #[cfg(windows)]
        { take_owned_gesture(&mut self.gesture, issued); }
        self.active = false;
        self.active_request = None;
        true
    }
}

#[cfg(any(test, windows))]
fn take_owned_gesture<T>(pending: &mut Option<(SearchRequest, T)>, issued: &SearchRequest) -> Option<T> {
    if !pending.as_ref().is_some_and(|(owner, _)| owner == issued) { return None; }
    pending.take().map(|(_, execution)| execution)
}

#[cfg(test)]
#[test]
fn quick_tool_calculator_request_ownership_is_exact_for_pending_and_active_lanes() {
    let mut owner = SearchOwner::default();
    owner.enqueue("= 2+2".into(), 9, Vec::new(), 0);
    assert!(owner.owns_request("= 2+2", 9));
    assert!(!owner.owns_request("= 2+2", 8));
    assert!(!owner.owns_request("= 3+1", 9));
    let pending = owner.pending.take().unwrap();
    let issued = owner.begin(&pending).unwrap();
    assert!(owner.owns_request("= 2+2", 9));
    assert!(owner.finish(&issued));
    assert!(!owner.owns_request("= 2+2", 9));
}

#[cfg(test)]
#[test]
fn calculator_membership_retires_active_and_queued_authority_but_drains_accepted_append() {
    use multi_launcher::settings::PluginMembershipTarget;
    let canonical = HashSet::from(["calculator".to_owned(), "dropcalc".to_owned(), "custom".to_owned()]);
    let pending_membership = super::plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::Calculator)).unwrap();
    assert!(!enabled(Some(pending_membership.as_ref()), None));
    assert!(pending_membership.contains("dropcalc") && pending_membership.contains("custom"));
    let disabled = pending_membership.into_owned();
    let mut owner = SearchOwner::default();
    owner.enqueue("= 2+2".into(), 9, Vec::new(), 0);
    let active = owner.pending.take().unwrap();
    let issued = owner.begin(&active).unwrap();
    let entry = HistoryEntry { expr: "2+2".into(), result: "4".into() };
    let accepted = SearchOutput { rows: Vec::new(), history: None, save_on_enter: false, append: Some(entry.clone()) }
        .admit(owner.active_current(&issued), false).unwrap();
    owner.history = Some(HistoryReceipt { generation: 10, entries: vec![entry.clone()] });
    owner.enqueue("= list".into(), 11, Vec::new(), 0);
    assert!(owner.owns_request("= list", 11));
    owner.retire_membership(); // Admission invalidates unclaimed output and next queued work.
    assert!(owner.active && owner.pending.is_none() && owner.history.is_none());
    assert!(!owner.active_current(&issued));
    assert!(!owner.owns_request("= 2+2", 9));
    assert!(!owner.owns_request("= list", 11));
    assert!(SearchOutput { rows: Vec::new(), history: None, save_on_enter: false, append: Some(entry.clone()) }
        .admit(owner.active_current(&issued), false).is_none());
    assert!(!enabled(Some(&disabled), None));
    owner.retire_membership(); // Settled disable leaves the admitted lane running.
    assert!(owner.active);
    let mut written = Vec::new();
    written.extend(accepted.append); // Only previously accepted output may append while fenced.
    assert_eq!(written, [entry]);
    owner.retire_membership(); // Re-enable admission and settlement permit a new request, never the old one.
    owner.retire_membership();
    assert!(enabled(Some(&canonical), None));
    owner.enqueue("= 2+2".into(), 12, Vec::new(), 0);
    let fresh = owner.pending.take().unwrap();
    assert!(owner.begin(&fresh).is_none()); // Cannot overtake the accepted append's lane.
    assert!(owner.finish(&issued));
    assert!(!owner.finish(&issued));
    assert!(owner.begin(&active).is_none());
    let current = owner.begin(&fresh).unwrap();
    assert!(owner.active_current(&current));
    assert!(!owner.active_current(&issued));
    assert!(owner.owns_request("= 2+2", 12));
    owner.retire_membership(); // Known cancellation also requires a newly issued result.
    assert!(owner.active && !owner.active_current(&current));
    assert!(owner.finish(&current));
    assert!(!owner.active);
}

pub(super) struct PendingSearch {
    pub query: String,
    pub generation: u64,
    pub other_rows: Vec<(String, Action)>,
    pub insert_at: usize,
    membership_revision: u64,
}

pub(super) fn publication_is_current(
    expected_generation: u64,
    current_generation: u64,
    expected_query: &str,
    result_query: &str,
    live_query: &str,
    gate_enabled: bool,
    fenced: bool,
) -> bool {
    expected_generation == current_generation
        && expected_query == result_query
        && expected_query == live_query
        && gate_enabled
        && !fenced
}

type HistoryEntry = multi_launcher::plugins::calc_history::CalcHistoryEntry;

/// Execute a frozen Calculator selection through the same checked clipboard and
/// history owner used by radial dispatch.
pub(super) fn checked_radial_effect(
    identity: &multi_launcher::radial::dynamic::RuntimeTargetIdentity,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> anyhow::Result<()> {
    use multi_launcher::radial::dynamic::RuntimeTargetIdentity as Identity;
    match identity {
        Identity::CalculatorScalar { expression, result, .. } =>
            multi_launcher::actions::calc::copy_result_checked(result, expression, current),
        Identity::CalculatorHistory { .. } => {
            let history = radial_history_result(identity)
                .ok_or_else(|| anyhow::anyhow!("Calculator history receipt changed"))?;
            copy_checked_history_with(&history,
                || multi_launcher::plugins::calc_history::load_history(CALC_HISTORY_FILE),
                |value| {
                    anyhow::ensure!(current(), "The Calculator request changed");
                    multi_launcher::actions::clipboard::calc_to_clipboard(value)
                })
        }
        _ => anyhow::bail!("The Calculator receipt changed"),
    }
}

struct HistoryReceipt {
    generation: u64,
    entries: Vec<HistoryEntry>,
}

pub(super) struct SearchOutput {
    pub rows: Vec<(String, Action)>,
    history: Option<Vec<HistoryEntry>>,
    save_on_enter: bool,
    append: Option<HistoryEntry>,
}

impl SearchOutput {
    fn admit(self, current: bool, save_on_enter: bool) -> Option<Self> {
        (current && self.save_on_enter == save_on_enter).then_some(self)
    }
}

fn configured_calculator(settings: Option<&serde_json::Value>) -> CalculatorPlugin {
    let mut plugin = CalculatorPlugin::default();
    if let Some(settings) = settings {
        plugin.apply_settings(settings);
    }
    plugin
}

/// A read-only Dashboard projection of one stock Calculator result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DashboardScalar {
    pub(super) action: Action,
    pub(super) result: String,
    pub(super) expression: String,
    pub(super) save_on_enter: bool,
}

impl DashboardScalar {
    pub(super) fn project(query: &str, settings: Option<&serde_json::Value>) -> Option<Self> {
        let expression = scalar_expression(query)?;
        let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
        let calculator = configured_calculator(settings);
        let (action, _) = calculator.project_scalar(&effective)?;
        let metadata = multi_launcher::common::query::ActionFilterMetadata::from_action(&action);
        if !multi_launcher::common::query::action_matches_filters(&metadata, &filters) {
            return None;
        }
        let result = classify("calculator", query, &action)?.result;
        Some(Self { action, result, expression, save_on_enter: calculator.save_on_enter() })
    }

    /// The caller owns publication admission and performs this work off the UI thread.
    pub(super) fn append_on_refresh(&self) {
        self.append_on_refresh_with(|entry| append_entry(CALC_HISTORY_FILE, entry, MAX_ENTRIES));
    }

    fn append_on_refresh_with(&self, append: impl FnOnce(HistoryEntry) -> anyhow::Result<()>) {
        if !self.save_on_enter {
            let _ = append(HistoryEntry { expr: self.expression.clone(), result: self.result.clone() });
        }
    }
}

/// A terminal, read-only Calculator result. The stock search normally appends
/// immediately when Save on Enter is off. Radial queries defer that append until
/// the selected result is explicitly activated.
#[derive(Clone, Debug)]
pub(super) struct RadialProjection {
    pub rows: Vec<Action>,
    history: Option<Vec<HistoryEntry>>,
    scalar: Option<ScalarResult>,
    save_on_enter: bool,
}

impl RadialProjection {
    pub(super) fn project(query: &str, settings: Option<&serde_json::Value>) -> Result<Self, String> {
        Self::project_with(query, settings, || {
            multi_launcher::plugins::calc_history::load_history(CALC_HISTORY_FILE)
                .map(|entries| entries.into_iter().collect())
                .map_err(|error| error.to_string())
        })
    }

    fn project_with(
        query: &str, settings: Option<&serde_json::Value>,
        read_history: impl FnOnce() -> Result<Vec<HistoryEntry>, String>,
    ) -> Result<Self, String> {
        let calculator = configured_calculator(settings);
        let save_on_enter = calculator.save_on_enter();
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        let (history, scalar) = if history_query(query) {
            (Some(read_history()?), None)
        } else if let Some((action, _)) = calculator.project_scalar(&effective) {
            let scalar = classify("calculator", query, &action).ok_or_else(|| "Invalid Calculator projection".to_owned())?;
            (None, Some(ScalarResult { result: scalar.result, expression: scalar_expression(query) }))
        } else {
            (None, None)
        };
        struct ProjectionPlugin<'a> { history: Option<&'a [HistoryEntry]>, scalar: Option<Action> }
        impl Plugin for ProjectionPlugin<'_> {
            fn name(&self) -> &str { "calculator" }
            fn description(&self) -> &str { "Calculator" }
            fn capabilities(&self) -> &[&str] { &["search"] }
            fn search(&self, _: &str) -> Vec<Action> {
                if let Some(history) = self.history {
                    multi_launcher::plugins_builtin::calculator_history_rows(history)
                } else {
                    self.scalar.iter().cloned().collect()
                }
            }
        }
        let scalar_action = scalar.as_ref().map(|value| Action {
            label: format!("{} = {}", value.expression.as_deref().unwrap_or_default(), value.result),
            desc: "Calculator".into(), action: format!("calc:{}", value.result),
            args: save_on_enter.then(|| value.expression.clone()).flatten(),
        });
        let plugin = ProjectionPlugin { history: history.as_deref(), scalar: scalar_action };
        let rows = super::search_providers::search_routed([&plugin as &dyn Plugin], query, None, None)
            .into_iter().map(|(_, action)| action).collect();
        Ok(Self { rows, history, scalar, save_on_enter })
    }

    pub(super) fn identity(&self, action: &Action) -> Option<multi_launcher::radial::dynamic::RuntimeTargetIdentity> {
        use multi_launcher::radial::dynamic::RuntimeTargetIdentity as Identity;
        if !self.rows.contains(action) { return None; }
        if let Some(history) = &self.history {
            let index = action.action.strip_prefix("calc:history:")?.parse::<usize>().ok()?;
            let entry = history.get(index)?;
            return (multi_launcher::plugins_builtin::calculator_history_row(index, entry) == *action)
                .then(|| Identity::CalculatorHistory { index, expression: entry.expr.clone(), result: entry.result.clone(), save_on_enter: self.save_on_enter });
        }
        let scalar = self.scalar.as_ref()?;
        Some(Identity::CalculatorScalar { expression: scalar.expression.clone()?, result: scalar.result.clone(), save_on_enter: self.save_on_enter })
    }
}

/// Verify the frozen wire action and typed command against the projection.
pub(super) fn radial_command_matches(
    identity: &multi_launcher::radial::dynamic::RuntimeTargetIdentity, action: &Action, command: &Command,
) -> bool {
    use multi_launcher::radial::dynamic::RuntimeTargetIdentity as Identity;
    match (identity, command) {
        (Identity::CalculatorScalar { expression, result, save_on_enter },
         Command::Calculator(CalculatorCommand::CopyResult { result: selected, expression: selected_expr })) => {
            selected == result && selected_expr.as_ref() == save_on_enter.then_some(expression)
                && action.desc == "Calculator" && action.label == format!("{expression} = {result}")
                && action.action == format!("calc:{result}") && action.args.as_ref() == selected_expr.as_ref()
        }
        (Identity::CalculatorHistory { index, expression, result, .. },
         Command::Calculator(CalculatorCommand::CopyHistory { index: selected })) => {
            selected == index && *action == multi_launcher::plugins_builtin::calculator_history_row(*index,
                &HistoryEntry { expr: expression.clone(), result: result.clone() })
        }
        _ => false,
    }
}

pub(super) fn radial_history_result(
    identity: &multi_launcher::radial::dynamic::RuntimeTargetIdentity,
) -> Option<HistoryResult> {
    let multi_launcher::radial::dynamic::RuntimeTargetIdentity::CalculatorHistory { index, expression, result, .. } = identity else { return None; };
    Some(HistoryResult { index: *index, entry: HistoryEntry { expr: expression.clone(), result: result.clone() } })
}

// Route evaluation through the same capability and action filters as stock.
// Each request owns one provider invocation, before any row filtering.
struct ScalarPlugin {
    calculator: CalculatorPlugin,
    append: std::sync::OnceLock<HistoryEntry>,
}

impl Plugin for ScalarPlugin {
    fn name(&self) -> &str { self.calculator.name() }
    fn description(&self) -> &str { self.calculator.description() }
    fn capabilities(&self) -> &[&str] { self.calculator.capabilities() }
    fn search(&self, query: &str) -> Vec<Action> {
        let Some((action, entry)) = self.calculator.project_scalar(query) else {
            return Vec::new();
        };
        if let Some(entry) = entry {
            self.append.get_or_init(|| entry);
        }
        vec![action]
    }
}

pub(super) fn history_query(query: &str) -> bool {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    multi_launcher::plugins_builtin::calculator_history_query(&filtered)
}

pub(super) fn eligible_query(query: &str) -> bool {
    history_query(query) || scalar_expression(query).is_some()
}

struct HistoryPlugin<'a>(&'a [HistoryEntry]);
impl multi_launcher::plugin::Plugin for HistoryPlugin<'_> {
    fn name(&self) -> &str { "calculator" }
    fn description(&self) -> &str { "Calculator" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn search(&self, query: &str) -> Vec<Action> {
        if history_query(query) { multi_launcher::plugins_builtin::calculator_history_rows(self.0) }
        else { Vec::new() }
    }
}

pub(super) fn run_search(
    query: &str,
    settings: Option<serde_json::Value>,
    enabled: Option<std::collections::HashSet<String>>,
    caps: Option<std::collections::HashMap<String, Vec<String>>>,
) -> SearchOutput {
    let calculator = configured_calculator(settings.as_ref());
    let save_on_enter = calculator.save_on_enter();
    if history_query(query) {
        let entries: Vec<_> = multi_launcher::plugins::calc_history::load_history(
            multi_launcher::plugins::calc_history::CALC_HISTORY_FILE,
        ).unwrap_or_default().into_iter().collect();
        let rows = super::search_providers::search_routed(
            [&HistoryPlugin(&entries) as &dyn Plugin], query, enabled.as_ref(), caps.as_ref(),
        );
        SearchOutput { rows, history: Some(entries), save_on_enter, append: None }
    } else {
        let plugin = ScalarPlugin { calculator, append: Default::default() };
        let rows = super::search_providers::search_routed(
            [&plugin as &dyn Plugin], query, enabled.as_ref(), caps.as_ref(),
        );
        SearchOutput { rows, history: None, save_on_enter, append: plugin.append.into_inner() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HistoryResult {
    pub index: usize,
    pub entry: HistoryEntry,
}

pub(super) fn history_index(name: &str, query: &str, action: &Action) -> Option<usize> {
    if name != "calculator" || !history_query(query) || action.desc != "Calculator" || action.args.is_some() {
        return None;
    }
    let Command::Calculator(CalculatorCommand::CopyHistory { index }) = parse_action(action).ok()? else { return None; };
    (action.action == format!("calc:history:{index}")).then_some(index)
}

impl SearchOwner {
    pub(super) fn retire_history(&mut self) {
        self.history = None;
        self.scalar = None;
        self.saved_query = None;
    }

    pub(super) fn history_result(&self, generation: u64, query: &str, action: &Action) -> Option<HistoryResult> {
        let index = history_index("calculator", query, action)?;
        let receipt = self.history.as_ref().filter(|receipt| receipt.generation == generation)?;
        let entry = receipt.entries.get(index)?;
        (multi_launcher::plugins_builtin::calculator_history_row(index, entry) == *action)
            .then(|| HistoryResult { index, entry: entry.clone() })
    }
}

pub(super) fn copy_checked_history_with(
    result: &HistoryResult,
    read: impl FnOnce() -> anyhow::Result<std::collections::VecDeque<HistoryEntry>>,
    copy: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let entries = read()?;
    let current = entries.get(result.index).filter(|entry| *entry == &result.entry)
        .ok_or_else(|| anyhow::anyhow!("The Calculator history result is stale; refresh and try again"))?;
    #[cfg(windows)]
    anyhow::ensure!(
        !current.result.contains('\0'),
        "The Calculator history value contains a NUL character and cannot be copied exactly"
    );
    copy(&current.result)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ScalarResult {
    pub result: String,
    pub expression: Option<String>,
}

fn gesture_published_scalar(
    results: &super::LauncherSearchResults, query: &str, action: &Action, generation: u64, save_on_enter: bool,
) -> Option<ScalarResult> {
    let row = results.resolve_result(generation, 0, query)?;
    if !matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "calculator") || row.action != *action { return None; }
    let scalar = classify("calculator", query, action)?;
    (scalar.expression.is_some() == save_on_enter).then_some(scalar)
}

impl RootWindow {
    pub(super) fn calculator_gesture_copy_current(&self, query: &str, generation: u64, cx: &super::Context<Self>) -> Option<ScalarResult> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if !enabled(effective.as_deref(), self.enabled_capabilities.as_ref()) { return None; }
        let row = self.launcher_results.resolve_result(generation, 0, query)?;
        gesture_published_scalar(&self.launcher_results, query, &row.action, generation,
            configured_calculator(self.search_catalog.calculator_settings.as_ref()).save_on_enter())
    }
}

pub(super) fn scalar_expression(query: &str) -> Option<String> {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    let expression = filtered.trim().strip_prefix('=')?.trim();
    if expression.is_empty()
        || expression.eq_ignore_ascii_case("history")
        || expression.eq_ignore_ascii_case("list")
    {
        return None;
    }
    Some(expression.to_owned())
}

pub(super) fn classify(name: &str, query: &str, action: &Action) -> Option<ScalarResult> {
    if name != "calculator" || action.desc != "Calculator" {
        return None;
    }
    let source = scalar_expression(query)?;
    let Command::Calculator(CalculatorCommand::CopyResult { result, expression }) =
        parse_action(action).ok()?
    else {
        return None;
    };
    if result.is_empty()
        || action.action.strip_prefix("calc:") != Some(result.as_str())
        || expression.as_ref().is_some_and(|value| value != &source)
        || action.label != format!("{source} = {result}")
    {
        return None;
    }
    Some(ScalarResult { result, expression })
}

/// Recheck a DropCalc row against the stock provider before admitting its
/// numeric `calc:` payload to the checked clipboard route.
pub(super) fn classify_dropcalc(
    name: &str,
    query: &str,
    action: &Action,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Option<ScalarResult> {
    if name != "dropcalc" || action.desc != "DropCalc" || action.args.is_some() {
        return None;
    }
    let provider = multi_launcher::plugins::dropcalc::DropCalcPlugin;
    if !super::search_providers::search_routed(
        [&provider as &dyn Plugin], query, enabled, caps,
    )
    .iter()
    .any(|(provider, candidate)| provider == "dropcalc" && candidate == action)
    {
        return None;
    }
    let Command::Calculator(CalculatorCommand::CopyResult {
        result,
        expression: None,
    }) = parse_action(action).ok()?
    else {
        return None;
    };
    if !result.parse::<f64>().ok()?.is_finite() {
        return None;
    }
    Some(ScalarResult {
        result,
        expression: None,
    })
}

pub(super) fn explicit_dropcalc_copy(
    name: &str,
    query: &str,
    action: &Action,
    source: ActivationSource,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Option<ScalarResult> {
    if !matches!(source, ActivationSource::Enter | ActivationSource::Click) {
        return None;
    }
    classify_dropcalc(name, query, action, enabled, caps)
}

#[cfg(test)]
mod tests {
    use super::{classify, classify_dropcalc, explicit_dropcalc_copy, scalar_expression};
    use multi_launcher::actions::Action;
    use multi_launcher::commands::ActivationSource;

    #[::core::prelude::v1::test]
    fn dashboard_history_writes_precede_immediate_search_in_publication_order() {
        let admission = std::sync::Arc::new(crate::gpui_restart::RestartAdmission::default());
        let mut owner = super::SearchOwner::default();
        for query in ["= 6 * 7", "= 10 + 1"] {
            let scalar = super::DashboardScalar::project(query, None).unwrap();
            owner.dashboard_writes.push_back((scalar, admission.admit().unwrap()));
        }
        owner.enqueue("= history".into(), 8, Vec::new(), 0);
        let pending = owner.pending.take().unwrap();
        for result in ["42", "11"] {
            assert!(owner.begin(&pending).is_none());
            let (scalar, _permit) = owner.begin_dashboard_write().unwrap();
            assert_eq!(scalar.result, result);
            assert!(owner.begin_dashboard_write().is_none());
            assert!(owner.begin(&pending).is_none());
            owner.active = false;
        }
        assert!(owner.begin(&pending).is_some());
    }

    #[::core::prelude::v1::test]
    fn dashboard_scalar_projects_stock_actions_and_filters_without_history_effects() {
        use super::{DashboardScalar, configured_calculator};
        for save in [false, true] {
            let settings = serde_json::json!({"save_on_enter": save});
            for query in ["= 6 * 7", "id:calc:42 = 6 * 7", "kind:calculator = 6 * 7"] {
                let projected = DashboardScalar::project(query, Some(&settings)).unwrap();
                let (effective, _) = multi_launcher::common::query::split_action_filters(query);
                let (stock, _) = configured_calculator(Some(&settings)).project_scalar(&effective).unwrap();
                assert_eq!(projected.action, stock);
                assert_eq!(projected.result, "42");
                assert_eq!(projected.expression, "6 * 7");
                assert_eq!(projected.save_on_enter, save);
            }
        }
        for query in ["id:calc:43 = 6 * 7", "!kind:calculator = 6 * 7", "= history", "calc pad", "= ("] {
            assert!(DashboardScalar::project(query, None).is_none(), "{query}");
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_history_is_best_effort_and_only_immediate_mode_writes() {
        use super::{DashboardScalar, HistoryEntry};
        use std::cell::RefCell;
        let entries = RefCell::new(Vec::new());
        for save in [false, true] {
            let settings = serde_json::json!({"save_on_enter": save});
            let scalar = DashboardScalar::project("= 6 * 7", Some(&settings)).unwrap();
            scalar.append_on_refresh_with(|entry| {
                entries.borrow_mut().push(entry);
                anyhow::bail!("simulated history failure")
            });
        }
        assert_eq!(*entries.borrow(), [HistoryEntry { expr: "6 * 7".into(), result: "42".into() }]);
    }

    #[test]
    fn gesture_scalar_requires_exact_first_terminal_calculator_and_save_mode() {
        use super::{gesture_published_scalar, super::{LauncherResultOrigin, LauncherSearchResults}};
        let query = "= 6 * 7";
        for save in [false, true] {
            let output = super::run_search(query, Some(serde_json::json!({"save_on_enter": save})), None, None);
            let action = output.rows[0].1.clone();
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions(query.into(), vec![action.clone(), action.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("calculator".into());
            results.actions[1].origin = LauncherResultOrigin::Provider("calculator".into());
            let generation = results.generation;
            assert_eq!(gesture_published_scalar(&results, query, &action, generation, save).unwrap().result, "42");
            assert!(gesture_published_scalar(&results, query, &action, generation, !save).is_none());
            assert!(gesture_published_scalar(&results, "= 7 * 6", &action, generation, save).is_none());
            assert!(gesture_published_scalar(&results, query, &action, generation.wrapping_add(1), save).is_none());
            let mut forged = action.clone();
            forged.desc = "DropCalc".into();
            assert!(gesture_published_scalar(&results, query, &forged, generation, save).is_none());
            results.actions[0].origin = LauncherResultOrigin::Provider("dropcalc".into());
            assert!(gesture_published_scalar(&results, query, &action, generation, save).is_none());
        }
    }

    #[test]
    fn gesture_waiter_consumes_only_its_exact_request_once() {
        use super::{SearchRequest, take_owned_gesture};
        let old = SearchRequest { generation: 4, query: "= 6 * 7".into(), membership_revision: 2 };
        let newer = SearchRequest { generation: 5, ..old.clone() };
        let mut pending = Some((newer.clone(), "new"));
        assert_eq!(take_owned_gesture(&mut pending, &old), None);
        assert_eq!(take_owned_gesture(&mut pending, &SearchRequest { membership_revision: 3, ..newer.clone() }), None);
        assert_eq!(take_owned_gesture(&mut pending, &newer), Some("new"));
        assert_eq!(take_owned_gesture(&mut pending, &newer), None);
    }

    #[::core::prelude::v1::test]
    fn radial_projection_is_read_only_and_retains_exact_scalar_mode() {
        use super::{RadialProjection, radial_command_matches};
        use multi_launcher::commands::parse_action;
        use multi_launcher::radial::dynamic::RuntimeTargetIdentity as Identity;
        for save in [false, true] {
            let settings = serde_json::json!({"save_on_enter": save});
            let projection = RadialProjection::project_with("= 6 * 7", Some(&settings), || panic!("scalar must not read history")).unwrap();
            let row = &projection.rows[0];
            assert_eq!(row.args.as_deref(), save.then_some("6 * 7"));
            let identity = projection.identity(row).unwrap();
            assert_eq!(identity, Identity::CalculatorScalar { expression: "6 * 7".into(), result: "42".into(), save_on_enter: save });
            assert!(radial_command_matches(&identity, row, &parse_action(row).unwrap()));
            let mut stale = row.clone();
            stale.label.push('!');
            assert!(projection.identity(&stale).is_none());
            assert!(!radial_command_matches(&identity, &stale, &parse_action(&stale).unwrap()));
        }
        let filtered = RadialProjection::project_with("id:unrelated = 42", None, || panic!("unexpected history read")).unwrap();
        assert!(filtered.rows.is_empty());
        let invalid = RadialProjection::project_with("= (", None, || panic!("unexpected history read")).unwrap();
        assert!(invalid.rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn radial_history_preserves_wire_index_and_rejects_failed_reads() {
        use super::{HistoryEntry, RadialProjection, radial_command_matches, radial_history_result};
        use multi_launcher::commands::parse_action;
        let entries = vec![
            HistoryEntry { expr: "first".into(), result: "1".into() },
            HistoryEntry { expr: "second".into(), result: "2".into() },
        ];
        let projection = RadialProjection::project_with("id:calc:history:1 = list", None, || Ok(entries.clone())).unwrap();
        assert_eq!(projection.rows.len(), 1);
        let row = &projection.rows[0];
        let identity = projection.identity(row).unwrap();
        assert!(radial_command_matches(&identity, row, &parse_action(row).unwrap()));
        let history = radial_history_result(&identity).unwrap();
        assert_eq!(history.index, 1);
        assert_eq!(history.entry, entries[1]);
        assert!(RadialProjection::project_with("= history", None, || Err("read failed".into())).is_err());
        assert!(RadialProjection::project_with("= history", None, || Ok(vec![])).unwrap().rows.is_empty());
    }

    #[test]
    fn save_on_enter_stock_search_publishes_exact_expression_without_copy() {
        let enabled = std::collections::HashSet::from(["calculator".to_owned()]);
        let query = "= 6 * 7";
        let output = super::run_search(
            query,
            Some(serde_json::json!({"save_on_enter": true})),
            Some(enabled),
            None,
        );
        let output = output.admit(true, true).unwrap();
        assert!(output.append.is_none());
        let rows = output.rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.action, "calc:42");
        assert_eq!(rows[0].1.args.as_deref(), Some("6 * 7"));
        assert_eq!(
            super::classify(&rows[0].0, query, &rows[0].1)
                .unwrap()
                .result,
            "42"
        );
    }

    #[test]
    fn immediate_history_claim_requires_current_search_and_effective_preference() {
        use super::{publication_is_current, run_search};
        let query = "= 6 * 7";
        for (generation, published, live, enabled, fenced, save_on_enter) in [
            (5, query, query, true, false, false), // preference toggled twice
            (3, "= 42", query, true, false, false),
            (3, query, "= 42", true, false, false),
            (3, query, query, false, false, false),
            (3, query, query, true, true, false),
            (3, query, query, true, false, true),
        ] {
            let output = run_search(query, None, None, None);
            assert!(output.append.is_some());
            let current = publication_is_current(3, generation, query, published, live, enabled, fenced);
            assert!(output.admit(current, save_on_enter).is_none());
        }
        let deferred = run_search(query, Some(serde_json::json!({"save_on_enter": true})), None, None);
        assert!(deferred.admit(true, false).is_none());
    }

    #[test]
    fn accepted_scalar_owns_one_write_even_after_later_supersession() {
        use super::{HistoryEntry, run_search};
        let query = "id:calc:42 = 6 * 7";
        let mut accepted = run_search(query, None, None, None).admit(true, false).unwrap();
        assert_eq!(accepted.rows.len(), 1);
        let action = &accepted.rows[0].1;
        assert_eq!(action.args, None);
        assert_eq!(classify("calculator", query, action).unwrap().result, "42");
        let entry = accepted.append.take().unwrap();
        assert!(accepted.append.is_none());
        assert!(run_search("= 7 * 6", None, None, None).admit(false, false).is_none());
        assert_eq!(entry, HistoryEntry { expr: "6 * 7".into(), result: "42".into() });
    }

    #[test]
    fn scalar_routing_gates_evaluation_before_action_filtering() {
        use super::run_search;
        let disabled = std::collections::HashMap::from([("calculator".to_owned(), Vec::new())]);
        for output in [
            run_search("= 42", None, None, Some(disabled)),
            run_search("= 42", None, Some(Default::default()), None),
            run_search("= (", None, None, None),
        ] {
            assert!(output.rows.is_empty());
            assert!(output.append.is_none());
        }
        // Stock evaluates before filtering the action, so a hidden result
        // still records a current, successful calculation.
        let filtered = run_search("id:unrelated = 42", None, None, None);
        assert!(filtered.rows.is_empty());
        assert_eq!(filtered.append.unwrap().expr, "42");
    }

    #[test]
    fn calculator_publication_rejects_stale_generation_query_and_gates() {
        use super::publication_is_current;
        assert!(publication_is_current(
            3, 3, "= 2+2", "= 2+2", "= 2+2", true, false
        ));
        assert!(!publication_is_current(
            3, 4, "= 2+2", "= 2+2", "= 2+2", true, false
        ));
        assert!(!publication_is_current(
            3, 3, "= 2+2", "= 2+2", "= 3+1", true, false
        ));
        assert!(!publication_is_current(
            3, 3, "= 2+2", "= 2+2", "= 2+2", false, false
        ));
        assert!(!publication_is_current(
            3, 3, "= 2+2", "= 2+2", "= 2+2", true, true
        ));
    }

    #[test]
    fn scalar_result_requires_current_expression_and_typed_origin() {
        let action = Action {
            label: "2 + 2 = 4".into(),
            desc: "Calculator".into(),
            action: "calc:4".into(),
            args: Some("2 + 2".into()),
        };
        assert!(classify("calculator", "= 2 + 2", &action).is_some());
        assert!(classify("other", "= 2 + 2", &action).is_none());
        assert!(classify("calculator", "= 3 + 1", &action).is_none());
        assert!(scalar_expression("= history").is_none());
        assert!(scalar_expression("= list").is_none());
        assert!(scalar_expression("= ").is_none());
    }

    #[test]
    fn dropcalc_requires_exact_stock_numeric_row_and_search_admission() {
        use multi_launcher::{
            commands::{CalculatorCommand, Command, parse_action},
            plugin::Plugin,
            plugins::dropcalc::DropCalcPlugin,
        };
        use std::collections::{HashMap, HashSet};

        let plugin = DropCalcPlugin;
        let enabled = HashSet::from(["dropcalc".to_owned()]);
        let caps = HashMap::from([("dropcalc".to_owned(), vec!["search".to_owned()])]);
        for (query, expected) in [
            ("drop 1/128 100", "54.36"),
            ("drop 0.5 3", "87.50"),
        ] {
            let rows = plugin.search(query);
            assert_eq!(rows.len(), 1);
            let action = &rows[0];
            let scalar = classify_dropcalc(
                "dropcalc", query, action, Some(&enabled), Some(&caps),
            ).expect("the exact stock result is eligible for explicit copy");
            assert_eq!(scalar.result, expected);
            assert_eq!(scalar.expression, None);
            assert!(matches!(parse_action(action), Ok(Command::Calculator(
                CalculatorCommand::CopyResult { result, expression: None }
            )) if result == expected));
        }

        assert!(plugin.search("drop 1/0 3").is_empty());
        assert!(classify_dropcalc(
            "dropcalc", "drop 1/0 3", &Action {
                label: "100.00% chance after 3 tries".into(),
                desc: "DropCalc".into(), action: "calc:100.00".into(), args: None,
            }, Some(&enabled), Some(&caps),
        ).is_none());

        let query = "drop 1/128 100";
        let row = plugin.search(query).remove(0);
        assert!(classify_dropcalc("calculator", query, &row, Some(&enabled), Some(&caps)).is_none());
        assert!(classify_dropcalc("dropcalc", "drop 0.5 3", &row, Some(&enabled), Some(&caps)).is_none());
        let mut stale = row.clone();
        stale.action = "calc:999".into();
        assert!(classify_dropcalc("dropcalc", query, &stale, Some(&enabled), Some(&caps)).is_none());
        let non_finite = plugin.search("drop NaN 3").remove(0);
        assert!(classify_dropcalc(
            "dropcalc", "drop NaN 3", &non_finite, Some(&enabled), Some(&caps),
        ).is_none());
        assert!(classify_dropcalc("dropcalc", query, &row, Some(&HashSet::new()), Some(&caps)).is_none());
        let no_search = HashMap::from([("dropcalc".to_owned(), Vec::new())]);
        assert!(classify_dropcalc("dropcalc", query, &row, Some(&enabled), Some(&no_search)).is_none());

        for source in [ActivationSource::Enter, ActivationSource::Click] {
            assert!(explicit_dropcalc_copy(
                "dropcalc", query, &row, source, Some(&enabled), Some(&caps),
            ).is_some());
        }
        for source in [ActivationSource::Dashboard, ActivationSource::Gesture] {
            assert!(explicit_dropcalc_copy(
                "dropcalc", query, &row, source, Some(&enabled), Some(&caps),
            ).is_none());
        }
    }

    #[test]
    fn history_aliases_preserve_filtered_wire_index_and_receipt_generation() {
        use super::{HistoryEntry, HistoryPlugin, HistoryReceipt, SearchOwner, history_query};
        use multi_launcher::plugin::Plugin;
        let entries = vec![
            HistoryEntry { expr: "first".into(), result: "1".into() },
            HistoryEntry { expr: "second".into(), result: "2".into() },
        ];
        let plugin = HistoryPlugin(&entries);
        for query in ["calc list", "= LIST", "= History", "id:calc:history:1 = list"] {
            assert!(history_query(query));
        }
        let rows = super::super::search_providers::search_routed(
            [&plugin as &dyn Plugin], "id:calc:history:1 = list", None, None,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.action, "calc:history:1");
        let owner = SearchOwner { history: Some(HistoryReceipt { generation: 9, entries }), ..Default::default() };
        let result = owner.history_result(9, "id:calc:history:1 = list", &rows[0].1).unwrap();
        assert_eq!(result.index, 1);
        assert_eq!(result.entry.expr, "second");
        assert!(owner.history_result(10, "= list", &rows[0].1).is_none());
    }

    #[test]
    fn history_copy_rechecks_entire_entry_and_never_writes() {
        use super::{HistoryEntry, HistoryResult, copy_checked_history_with};
        use std::cell::RefCell;
        use std::collections::VecDeque;
        let entry = HistoryEntry { expr: "a = b".into(), result: "c".into() };
        let result = HistoryResult { index: 0, entry: entry.clone() };
        let copied = RefCell::new(Vec::new());
        copy_checked_history_with(&result, || Ok(VecDeque::from([entry.clone()])), |value| {
            copied.borrow_mut().push(value.to_owned()); Ok(())
        }).unwrap();
        assert_eq!(*copied.borrow(), ["c"]);
        copied.borrow_mut().clear();
        // The alternate entry renders the same label while representing different data.
        let different = HistoryEntry { expr: "a".into(), result: "b = c".into() };
        assert!(copy_checked_history_with(&result, || Ok(VecDeque::from([different])), |_| {
            panic!("stale entry must not copy")
        }).is_err());
        assert!(copy_checked_history_with(&result, || anyhow::bail!("read failed"), |_| {
            panic!("failed read must not copy")
        }).is_err());
        assert!(copy_checked_history_with(&result, || Ok(VecDeque::from([entry])), |_| {
            anyhow::bail!("clipboard failed")
        }).is_err());
        assert!(copied.borrow().is_empty());
        #[cfg(windows)]
        {
            let nul_entry = HistoryEntry { expr: "nul".into(), result: "a\0b".into() };
            let nul_result = HistoryResult { index: 0, entry: nul_entry.clone() };
            assert!(copy_checked_history_with(&nul_result, || Ok(VecDeque::from([nul_entry])), |_| {
                panic!("NUL value must not reach the clipboard")
            }).is_err());
        }
    }

}
