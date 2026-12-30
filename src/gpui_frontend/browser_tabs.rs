//! Retained Browser Tabs owner. Only explicit query admission or Rebuild may
//! start discovery. Repaint, result validation and worker wakes are passive.

use super::*;
use multi_launcher::actions::Action;
use multi_launcher::commands::{BrowserTabCommand, Command, parse_action};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::browser_tabs::{BrowserTabReceipt, BrowserTabsPlugin, SelectionError};
use multi_launcher::universal_actions::{ActionSafety, ActionTarget, UniversalAction, action_ids};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const ID: &str = "browser_tabs";

pub(super) fn enabled(
    membership: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    membership.is_none_or(|set| set.contains(ID))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, ID)
}

fn filter(query: &str) -> Option<&str> {
    let query = query.trim();
    let head = query.split_whitespace().next()?;
    head.eq_ignore_ascii_case("tab")
        .then(|| query[head.len()..].trim())
}

struct Session {
    plugin: BrowserTabsPlugin,
    wake: Arc<HashWakeSignal>,
    projected: Vec<(Action, BrowserTabReceipt)>,
    effective: String,
    raw: String,
    cold_ticket: Option<u64>,
    observed_ticket: Option<u64>,
    terminal_projection: Option<(String, Vec<(Action, BrowserTabReceipt)>)>,
    #[cfg(windows)]
    gesture: Option<(String, u64, u64, super::gesture_query::PendingExecution)>,
    alive: Arc<AtomicBool>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Cancel can synchronously notify during plugin destruction.
        self.alive.store(false, Ordering::Release);
        self.wake.close();
    }
}

#[derive(Default)]
pub(super) struct Owner {
    session: Option<Session>,
    settings: Option<serde_json::Value>,
    suspended: bool,
    review_epoch: u64,
    settings_revision: Arc<std::sync::atomic::AtomicU64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CacheEffect {
    Cleared,
    RebuildRequested(u64),
}

impl Owner {
    pub(super) fn settings(&self) -> Option<&serde_json::Value> { self.settings.as_ref() }
    pub(super) fn settings_revision(&self) -> Arc<std::sync::atomic::AtomicU64> { self.settings_revision.clone() }
    pub(super) fn adopt_settings(&mut self, settings: Option<&serde_json::Value>) -> bool {
        let changed = self.settings.as_ref() != settings;
        self.configure(settings);
        changed
    }

    pub(super) fn eligible_query(query: &str) -> bool {
        filter(&multi_launcher::common::query::split_action_filters(query).0).is_some()
    }

    pub(super) fn configure(&mut self, settings: Option<&serde_json::Value>) {
        if self.settings.as_ref() != settings {
            self.settings_revision.fetch_add(1, Ordering::AcqRel);
            if self.session.is_some() {
                self.retire();
            }
            self.settings = settings.cloned();
        }
    }

    pub(super) fn needs_resume(&self, query: &str) -> bool {
        self.suspended
            && filter(&multi_launcher::common::query::split_action_filters(query).0).is_some()
    }

    /// Call only for explicit query changes with effective (pending-excluded)
    /// membership. A new session supplies one signal for the root to watch.
    pub(super) fn admit(
        &mut self,
        query: &str,
        membership: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Arc<HashWakeSignal>> {
        if !enabled(membership, capabilities) {
            self.retire();
            return None;
        }
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        let term = filter(&effective)?;
        self.suspended = false;
        let settings = self.settings.as_ref();
        let mut watch = None;
        let session = self.session.get_or_insert_with(|| {
            let wake = Arc::new(HashWakeSignal::default());
            let signal = wake.clone();
            let mut plugin = BrowserTabsPlugin::for_gpui(Arc::new(move || signal.notify()));
            if let Some(settings) = settings {
                plugin.apply_settings(settings);
            }
            watch = Some(wake.clone());
            Session {
                plugin,
                wake,
                projected: Vec::new(),
                effective: String::new(),
                raw: String::new(),
                cold_ticket: None,
                observed_ticket: None,
                terminal_projection: None,
                #[cfg(windows)]
                gesture: None,
                alive: Arc::new(AtomicBool::new(true)),
            }
        });
        if !is_control(term) {
            // Never attach an old query's rows or ticket to a wake. The same
            // provider owns all filtering, refresh coalescing and cancellation.
            let cold = session.plugin.tab_publication_ticket().is_none();
            let (_, ticket) = session.plugin.search_tabs(&effective);
            session.cold_ticket = ticket.filter(|_| cold);
        } else {
            session.cold_ticket = None;
        }
        session.terminal_projection = None;
        session.observed_ticket = None;
        #[cfg(windows)]
        if session.gesture.as_ref().is_some_and(|(q, _, _, _)| q != query) { session.gesture = None; }
        watch
    }

    pub(super) fn project(
        &mut self,
        query: &str,
        membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) {
        self.revoke_review();
        if !enabled(membership, caps) {
            self.retire();
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        session.projected.clear();
        session.raw = query.to_owned();
        session.effective.clone_from(&effective);
        if let Some(term) = filter(&effective).filter(|term| !is_control(term)) {
            session.projected = match session.terminal_projection.take() {
                Some((raw, rows)) if raw == query => rows,
                _ => if let Some(ticket) = session.cold_ticket {
                    match session.plugin.terminal_tab_rows(ticket, term) {
                        None => Vec::new(),
                        Some(rows) => {
                            session.cold_ticket = None;
                            session.observed_ticket = Some(ticket);
                            rows.unwrap_or_default()
                        }
                    }
                } else {
                    let (ticket, rows) = session.plugin.projected_tab_rows(term);
                    session.observed_ticket = ticket;
                    rows
                },
            };
        }
    }

    #[cfg(windows)]
    pub(super) fn defer_gesture(&mut self, execution: super::gesture_query::PendingExecution,
        query: &str, generation: u64) -> Result<(), super::gesture_query::PendingExecution> {
        let Some(session) = self.session.as_mut() else { return Err(execution); };
        let Some(ticket) = session.cold_ticket else { return Err(execution); };
        if session.raw != query || !session.projected.is_empty()
            || !filter(&session.effective).is_some_and(|term| !is_control(term)) {
            return Err(execution);
        }
        session.gesture = Some((query.to_owned(), generation, ticket, execution));
        Ok(())
    }

    #[cfg(windows)]
    fn take_terminal_gesture(&mut self, query: &str, generation: u64)
        -> Option<super::gesture_query::PendingExecution> {
        let session = self.session.as_mut()?;
        let (issued_query, issued_generation, ticket, _) = session.gesture.as_ref()?;
        if issued_query != query || *issued_generation != generation {
            session.gesture = None;
            return None;
        }
        let ticket = *ticket;
        let term = filter(&session.effective).filter(|term| !is_control(term))?;
        let terminal = session.plugin.terminal_tab_rows(ticket, term)?;
        session.cold_ticket = None;
        let (_, _, _, execution) = session.gesture.take()?;
        let rows = terminal?;
        session.observed_ticket = Some(ticket);
        session.terminal_projection = Some((query.to_owned(), rows));
        Some(execution)
    }

    pub(super) fn revoke_review(&mut self) {
        self.review_epoch = self.review_epoch.wrapping_add(1);
    }

    pub(super) fn current(
        &self,
        query: &str,
        action: &Action,
        membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !enabled(membership, caps) {
            return false;
        }
        let Some(session) = &self.session else {
            return false;
        };
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        if filter(&effective).is_some_and(is_control) {
            return self
                .rows(query, membership, caps)
                .iter()
                .any(|(_, row)| row == action);
        }
        session.raw == query
            && session.effective == effective
            && session
                .projected
                .iter()
                .any(|(row, receipt)| row == action && receipt.is_current())
    }

    /// Retire on disable, settings replacement, pending exclusion or shutdown.
    pub(super) fn retire(&mut self) {
        self.revoke_review();
        self.suspended = true;
        self.session = None;
    }

    /// Advisory only. The notifier contains no ticket or success information.
    pub(super) fn take_wake(&self, wake: &Arc<HashWakeSignal>) -> bool {
        self.session.as_ref().is_some_and(|session| {
            Arc::ptr_eq(&session.wake, wake) && !session.plugin.take_tab_messages().is_empty()
        })
    }

    fn take_enabled_wake(&self, wake: &Arc<HashWakeSignal>, membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        enabled(membership, caps) && self.take_wake(wake)
    }

    fn owns_wake(&self, wake: &Arc<HashWakeSignal>) -> bool {
        self.session.as_ref().is_some_and(|session| Arc::ptr_eq(&session.wake, wake))
    }

    fn wake_already_projected(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.observed_ticket.is_some()
            && session.observed_ticket == session.plugin.tab_publication_ticket())
    }

    pub(super) fn rows(
        &self,
        query: &str,
        membership: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> Vec<(String, Action)> {
        search_providers::search_routed([self as &dyn Plugin], query, membership, capabilities)
    }

    /// The root must first match its displayed generation, row and activation
    /// origin. The retained signal identifies the owner that issued that row.
    pub(super) fn apply_control(
        &self,
        issued: &Arc<HashWakeSignal>,
        query: &str,
        action: &Action,
        membership: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<CacheEffect> {
        let session = self.session.as_ref()?;
        if !Arc::ptr_eq(issued, &session.wake)
            || !self
                .rows(query, membership, capabilities)
                .iter()
                .any(|(_, row)| row == action)
        {
            return None;
        }
        match parse_action(action).ok()? {
            Command::BrowserTab(BrowserTabCommand::Cache) => session
                .plugin
                .rebuild_tabs()
                .map(CacheEffect::RebuildRequested),
            Command::BrowserTab(BrowserTabCommand::Clear) => {
                session.plugin.clear_tabs();
                // A synchronous clear replaces any queued publication. Its
                // caller redraws passively, including when a wake was pending.
                let _ = session.plugin.take_tab_messages();
                Some(CacheEffect::Cleared)
            }
            _ => None,
        }
    }
}

fn is_control(term: &str) -> bool {
    term.eq_ignore_ascii_case("cache") || term.eq_ignore_ascii_case("clear")
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        ID
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn description(&self) -> &str {
        "Search and select verified browser tabs"
    }
    fn query_prefixes(&self) -> &[&str] {
        &["tab"]
    }
    fn commands(&self) -> Vec<Action> {
        // Cache controls stage their exact Search query. Only its live result
        // can issue a receipt and dispatch the control.
        [
            ("tab", "Browser tabs", "query:tab "),
            ("tab cache", "Rebuild browser tab cache", "query:tab cache"),
            ("tab clear", "Clear browser tab cache", "query:tab clear"),
        ]
        .into_iter()
        .map(|(label, desc, action)| Action {
            label: label.into(),
            desc: desc.into(),
            action: action.into(),
            args: None,
        })
        .collect()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        let Some(session) = self.session.as_ref() else {
            return Vec::new();
        };
        let Some(term) = filter(query) else {
            return Vec::new();
        };
        if is_control(term) {
            // Both reserved stock routes return immediately without discovery.
            return session.plugin.search(query);
        }
        if session.effective != query {
            return Vec::new();
        }
        session
            .projected
            .iter()
            .filter(|(_, receipt)| receipt.is_current())
            .map(|(row, _)| row.clone())
            .collect()
    }
}

/// The selected publication, retained without extending the provider lifetime.
#[derive(Clone)]
pub(super) struct ContextTarget(BrowserTabReceipt, Option<String>);

impl PartialEq for ContextTarget {
    fn eq(&self, other: &Self) -> bool { self.0.same_source(&other.0) && self.1 == other.1 }
}
impl Eq for ContextTarget {}
impl std::fmt::Debug for ContextTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BrowserTabContextTarget")
    }
}

fn context_activate_matches(item: &UniversalAction, action: &Action) -> bool {
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Normal || action.args.is_some()
        || item.id != action_ids::BROWSER_TAB_ACTIVATE { return false; }
    let ActionTarget::BrowserTab { runtime_id, .. } = &item.target else { return false; };
    let UniversalActionOperation::Command { command: Command::BrowserTab(BrowserTabCommand::Switch(id)), original_action } = &item.operation
        else { return false; };
    original_action == action && runtime_id == id
        && matches!(parse_action(action), Ok(Command::BrowserTab(BrowserTabCommand::Switch(parsed))) if &parsed == id)
}

fn context_copy_url(item: &UniversalAction, action: &Action) -> Option<String> {
    use multi_launcher::commands::ClipboardCommand;
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Normal || item.id != action_ids::BROWSER_TAB_COPY_URL || action.args.is_some() { return None; }
    let ActionTarget::BrowserTab { runtime_id, url: Some(url) } = &item.target else { return None; };
    let UniversalActionOperation::Command { command: Command::Clipboard(ClipboardCommand::SetText { text }), original_action } = &item.operation
        else { return None; };
    let description = action.desc.trim();
    if original_action != action || text != url || url != &action.desc || description.is_empty()
        || description.eq_ignore_ascii_case("Browser Tab") || description.eq_ignore_ascii_case("Browser tabs")
        || !matches!(parse_action(action), Ok(Command::BrowserTab(BrowserTabCommand::Switch(id))) if id == *runtime_id)
    { return None; }
    Some(url.clone())
}

#[derive(Clone)]
struct Issued {
    generation: u64,
    index: usize,
    epoch: u64,
    query: String,
    action: Action,
    source: ActivationSource,
    signal: Arc<HashWakeSignal>,
    native: NativeWindow,
    revision: u64,
}

impl Issued {
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let owner = &root.search_catalog.providers.browser_tabs;
        let membership = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        root.root_window
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && root.native_window == Some(self.native)
            && root.search_command_epoch == self.epoch
            && !root.restart_admission.is_fenced()
            && root.query.read(cx).value().as_str() == self.query
            && root
                .launcher_results
                .resolve_result(self.generation, self.index, &self.query)
                .is_some_and(|row| {
                    matches!(row.origin, LauncherResultOrigin::Provider(ref name) if name == ID)
                        && row.action == self.action
                })
            && owner
                .session
                .as_ref()
                .is_some_and(|session| Arc::ptr_eq(&session.wake, &self.signal))
            && owner.current(
                &self.query,
                &self.action,
                membership.as_deref(),
                root.enabled_capabilities.as_ref(),
            )
            && json_utility::native_host_current(
                &root.root_visibility,
                self.revision,
                Some(self.native),
                false,
            )
            && window.is_window_active()
            && !window.has_active_prompt()
            && current_foreground_identity() == Some(self.native.identity)
    }
}

#[derive(Clone)]
pub(super) struct Delivery {
    issued: Issued,
    pub(super) receipt: BrowserTabReceipt,
    generation: Arc<AtomicU64>,
    epoch: Arc<AtomicU64>,
    handoff: Arc<external_launch::EffectGate>,
    gesture: Option<super::gesture_query::GestureWindowReceipt>,
}

fn claim_handoff(
    gate: &external_launch::EffectGate,
    selection_entered: bool,
    issuer: ForegroundIdentity,
    target: ForegroundIdentity,
    foreground: Option<ForegroundIdentity>,
    current: impl FnOnce() -> bool,
) -> bool {
    gate.claim(|| {
        selection_entered && (foreground == Some(issuer) || foreground == Some(target)) && current()
    })
}

impl Delivery {
    pub(super) fn target(&self) -> ForegroundIdentity {
        let target = self.receipt.target();
        ForegroundIdentity {
            hwnd: target.hwnd,
            process_id: target.pid,
            thread_id: target.tid,
        }
    }

    fn signals_current(&self) -> bool {
        self.generation.load(Ordering::Acquire) == self.issued.generation
            && self.epoch.load(Ordering::Acquire) == self.issued.epoch
            && self.gesture.as_ref().is_none_or(|gesture| gesture.current())
    }

    pub(super) fn gesture(&self) -> Option<&super::gesture_query::GestureWindowReceipt> {
        self.gesture.as_ref()
    }

    pub(super) fn target_current(&self) -> bool {
        self.receipt.is_current() && multi_launcher::window_catalog::current_switch_window(self.receipt.target().hwnd)
            .is_some_and(|(_, selected)| selected.native == self.receipt.target())
    }

    fn claim_visible(&self, guard: &external_launch::OmniGuard, claim: impl FnOnce() -> bool) -> bool {
        if self.gesture.is_some() {
            external_launch::claim_gesture_copy_without_visibility_request(&guard.visibility, claim)
        } else { claim() }
    }

    pub(super) fn current(
        &self,
        root: &RootWindow,
        request: &external_launch::Request,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        self.signals_current()
            && self.issued.current(root, window, cx)
            && !window.has_active_dialog(cx)
            && !root.dashboard_body_owned(cx)
            && (self.gesture.is_none() || root.gesture_query_destination_available(window, cx))
            && self.issued.action == request.action
            && self.issued.source == request.source
            && self.issued.query == request.query
            && self.receipt.is_current()
    }

    pub(super) fn live(&self, guard: &external_launch::OmniGuard) -> bool {
        self.signals_current() && guard.receipt_current() && self.receipt.is_current()
            && (self.gesture.is_none() || external_launch::gesture_copy_visibility_current(&guard.visibility))
    }

    pub(super) fn execute(
        &self,
        request: &external_launch::Request,
        guard: &external_launch::OmniGuard,
    ) -> anyhow::Result<()> {
        use multi_launcher::window_activation::{
            CheckedWindowSwitch, activate_checked_window_switch,
        };
        use multi_launcher::window_catalog::{
            WindowNativeIdentity, current_switch_window, native_window_identity,
        };
        let issuer = self.issued.native.identity;
        let target = self.receipt.target();
        let valid_request = request.query == self.issued.query
            && request.source == self.issued.source
            && request.action == self.issued.action
            && guard.native == self.issued.native;
        let selected = self.receipt.select(
            &request.action,
            || {
                self.claim_visible(guard, || guard.effect_gate
                    .claim(|| valid_request && self.signals_current() && guard.current()))
            },
            || {
                self.claim_visible(guard, || claim_handoff(
                    &self.handoff,
                    guard.effect_gate.is_entered(),
                    issuer,
                    self.target(),
                    current_foreground_identity(),
                    || self.signals_current() && guard.receipt_current(),
                ))
            },
            || {
                if !self.live(guard) || native_window_identity(target.hwnd) != Some(target) {
                    return false;
                }
                let Some((_, selected)) = current_switch_window(target.hwnd) else {
                    return false;
                };
                if selected.native != target {
                    return false;
                }
                let delivery = self.clone();
                let guard = guard.clone();
                let checked = CheckedWindowSwitch {
                    initiating: WindowNativeIdentity {
                        hwnd: issuer.hwnd,
                        pid: issuer.process_id,
                        tid: issuer.thread_id,
                    },
                    selected,
                    is_current: Arc::new(move || {
                        delivery.handoff.is_entered() && delivery.live(&guard)
                    }),
                };
                activate_checked_window_switch(checked).is_ok()
                    && current_foreground_identity() == Some(self.target())
            },
        );
        match selected {
            Ok(()) if self.live(guard) && current_foreground_identity() == Some(self.target()) => {
                Ok(())
            }
            Ok(()) | Err(SelectionError::Unconfirmed) => anyhow::bail!(
                "The tab may have changed. Verify the active browser tab before trying again."
            ),
            Err(SelectionError::Unsupported) => {
                anyhow::bail!("This browser tab does not support checked selection.")
            }
            Err(_) => anyhow::bail!(
                "The browser tab is unavailable or has changed. Rebuild the tab cache."
            ),
        }
    }
}

impl RootWindow {
    fn context_browser_receipt(&self, source: &ContextFavoriteReceipt, cx: &App) -> Option<BrowserTabReceipt> {
        let membership = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        let query = self.query.read(cx).value();
        if self.restart_admission.is_fenced() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || !enabled(membership.as_deref(), self.enabled_capabilities.as_ref())
            || !source.matches(&self.launcher_results, query.as_str(), self.root_visibility.request_revision.load(Ordering::Acquire))
            || self.root_window.is_none_or(|host| host.window_id() != source.host) || self.native_window != source.native
            || !matches!(&source.result.origin, LauncherResultOrigin::Provider(name) if name == ID)
        { return None; }
        let session = self.search_catalog.providers.browser_tabs.session.as_ref()?;
        if session.raw != query.as_str() { return None; }
        let action = &source.result.action;
        let mut matching = session.projected.iter().filter(|(row, receipt)|
            row == action && receipt.action() == *action && receipt.is_current());
        let (_, receipt) = matching.next()?;
        if matching.next().is_some() { return None; }
        Some(receipt.clone())
    }

    pub(super) fn context_browser_choice(&self, item: &UniversalAction, source: &ContextFavoriteReceipt, cx: &App)
        -> Option<context_authoring::Choice> {
        if self.context_favorite_serial != source.serial { return None; }
        let copy = if context_activate_matches(item, &source.result.action) { None }
            else { Some(context_copy_url(item, &source.result.action)?) };
        self.context_browser_receipt(source, cx).map(|receipt| context_authoring::Choice::Browser(ContextTarget(receipt, copy)))
    }

    pub(super) fn start_context_browser(&mut self, source: ContextFavoriteReceipt, target: ContextTarget,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.context_favorite_serial != source.serial || !self.context_favorite_is_live(&source, window, cx)
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.external_launch.operation_pending()
            || !self.external_owner_is_current(source.previous_focus.as_ref(), window, cx)
            || self.context_browser_receipt(&source, cx).is_none_or(|current| !target.0.same_source(&current))
        { return; }
        let (Some(session), Some(native)) = (self.search_catalog.providers.browser_tabs.session.as_ref(), self.native_window) else { return; };
        if let Some(url) = target.1 {
            if url != source.result.action.desc { return; }
            self.copy_context_browser_url(target.0, url, source.serial, window, cx);
            return;
        }
        let issued = Issued { generation: source.generation, index: source.row, epoch: self.search_command_epoch,
            query: source.invocation.history_query.clone(), action: source.result.action.clone(), source: source.invocation.source,
            signal: session.wake.clone(), native, revision: source.visibility_revision };
        if !issued.current(self, window, cx) { return; }
        let guard = external_launch::OmniGuard { catalog: session.alive.clone(), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: issued.revision, native, admission: self.restart_admission.clone() };
        let delivery = Delivery { issued: issued.clone(), receipt: target.0,
            generation: self.launcher_results.generation_signal.clone(), epoch: self.search_command_epoch_signal.clone(),
            handoff: Arc::new(external_launch::EffectGate::default()), gesture: None };
        self.start_checked_browser_switch(issued.action, delivery, guard, issued.query, issued.source, window, cx);
    }

    fn copy_context_browser_url(&mut self, receipt: BrowserTabReceipt, url: String, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(focus), Some(native), Some(permit)) = (window.focused(cx), self.native_window, self.restart_admission.admit()) else { return; };
        if self.clipboard_modify_startup.pending || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close()) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&visibility, revision, Some(native), false)
            || current_foreground_identity() != Some(native.identity) { return; }
        let lease = Arc::new(AtomicBool::new(true));
        if !self.external_launch.begin_auxiliary_effect(lease.clone(), true) { return; }
        let epoch = self.claim_search_command_epoch();
        let epoch_signal = self.search_command_epoch_signal.clone();
        let context_epoch = self.context_favorite_epoch.clone();
        let generation = self.launcher_results.generation;
        let generation_signal = self.launcher_results.generation_signal.clone();
        let admission = self.restart_admission.clone();
        let blurred = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| { blurred.store(false, Ordering::Release); });
        let inactive = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.store(false, Ordering::Release); }
        });
        let worker = lease.clone();
        let task = cx.background_executor().spawn(async move {
            external_launch::copy_if_current(&multi_launcher::clipboard_modify::ArboardClipboardBackend, &url, &|| {
                worker.load(Ordering::Acquire) && !admission.is_fenced() && receipt.is_current()
                    && context_epoch.load(Ordering::Acquire) == serial
                    && epoch_signal.load(Ordering::Acquire) == epoch && generation_signal.load(Ordering::Acquire) == generation
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity) && worker.load(Ordering::Acquire)
            })
        });
        cx.spawn(async move |root, cx| {
            let _guards = (permit, blur, activation);
            let _result = task.await;
            let _ = root.update(cx, |root, cx| { root.external_launch.finish_auxiliary_effect(&lease); cx.notify(); });
        }).detach();
    }

    #[cfg(windows)]
    pub(super) fn gesture_browser_switch_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> Option<BrowserTabReceipt> {
        let membership = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || !enabled(membership.as_deref(), self.enabled_capabilities.as_ref())
            || self.query.read(cx).value().as_str() != query
            || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == ID)
            || !matches!(parse_action(&row.action), Ok(Command::BrowserTab(BrowserTabCommand::Switch(_))))
            || !self.launcher_results.resolve_result(generation, 0, query).is_some_and(|r|
                r.action == row.action && matches!(&r.origin, LauncherResultOrigin::Provider(name) if name == ID))
        { return None; }
        let owner = &self.search_catalog.providers.browser_tabs;
        if !owner.current(query, &row.action, membership.as_deref(), self.enabled_capabilities.as_ref()) { return None; }
        let session = owner.session.as_ref()?;
        let mut matching = session.projected.iter().filter(|(action, receipt)|
            action == &row.action && receipt.action() == row.action && receipt.is_current());
        let (_, receipt) = matching.next()?;
        if matching.next().is_some() { return None; }
        Some(receipt.clone())
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_browser_switch(&mut self, row: LauncherSearchResult, receipt: BrowserTabReceipt,
        query: String, generation: u64, gesture: super::gesture_query::GestureWindowReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.gesture_browser_switch_current(&query, &row, generation, cx) else { return; };
        if !receipt.same_source(&current) || !gesture.matches(&query, &row.action)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.gesture_query_destination_available(window, cx)
        { return; }
        let (Some(session), Some(native)) = (self.search_catalog.providers.browser_tabs.session.as_ref(), self.native_window) else { return; };
        let issued = Issued { generation, index: 0, epoch: self.search_command_epoch, query: query.clone(),
            action: row.action.clone(), source: ActivationSource::Gesture, signal: session.wake.clone(), native,
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        if !issued.current(self, window, cx) || !self.root_visibility.is_current_visible_revision(issued.revision, native)
            || self.root_visibility.has_current_visibility_request() || self.external_launch.operation_pending() { return; }
        let guard = external_launch::OmniGuard { catalog: session.alive.clone(), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: issued.revision, native, admission: self.restart_admission.clone() };
        let delivery = Delivery { issued, receipt, generation: self.launcher_results.generation_signal.clone(),
            epoch: self.search_command_epoch_signal.clone(), handoff: Arc::new(external_launch::EffectGate::default()),
            gesture: Some(gesture) };
        self.start_checked_browser_switch(row.action, delivery, guard, query, ActivationSource::Gesture, window, cx);
    }

    pub(super) fn browser_tabs_membership_enabled(&self) -> bool {
        let effective = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn browser_tabs_resume_needed(&self, query: &str) -> bool {
        self.search_catalog.providers.browser_tabs.needs_resume(query)
            && self.browser_tabs_membership_enabled() && self.browser_host_visible()
    }

    pub(super) fn retire_browser_tabs_membership(&mut self) {
        self.search_catalog.providers.browser_tabs.retire();
        self.retire_dashboard_browser_tabs_membership();
    }

    fn browser_host_visible(&self) -> bool {
        !self.restart_admission.is_fenced()
            && json_utility::native_host_current(
                &self.root_visibility,
                self.root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
                self.native_window,
                false,
            )
    }

    pub(super) fn admit_browser_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if filter(&multi_launcher::common::query::split_action_filters(query).0).is_none() {
            return;
        }
        if !self.browser_host_visible() {
            self.search_catalog.providers.browser_tabs.retire();
            return;
        }
        let membership = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        let owner = &mut self.search_catalog.providers.browser_tabs;
        let Some(signal) = owner.admit(
            query,
            membership.as_deref(),
            self.enabled_capabilities.as_ref(),
        ) else {
            return;
        };
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while signal.wait().await {
                if root
                    .update(cx, |root, cx| {
                        let effective = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                        if !root.browser_host_visible()
                            || !enabled(effective.as_deref(), root.enabled_capabilities.as_ref())
                            || !root.search_catalog.providers.browser_tabs.owns_wake(&signal)
                        {
                            return;
                        }
                        let query = root.query.read(cx).value().to_string();
                        #[cfg(windows)]
                        let provisional = root.launcher_results.generation;
                        let changed = root.search_catalog.providers.browser_tabs.take_wake(&signal)
                            && !root.search_catalog.providers.browser_tabs.wake_already_projected();
                        #[cfg(windows)]
                        let gesture = root.search_catalog.providers.browser_tabs
                            .take_terminal_gesture(&query, root.launcher_results.generation);
                        let (effective, _) =
                            multi_launcher::common::query::split_action_filters(&query);
                        if changed && filter(&effective).is_some_and(|term| !is_control(term)) {
                            let terminal = root.refresh_launcher_results_inner(query.clone(), false, false, cx);
                            #[cfg(windows)]
                            if let Some(gesture) = gesture.filter(|_| terminal
                                && root.launcher_results.generation == provisional.wrapping_add(1).max(1)
                                && root.query.read(cx).value().as_str() == query) {
                                root.schedule_gesture_query_execution(gesture, true, cx);
                            }
                            #[cfg(not(windows))]
                            let _ = terminal;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn start_browser_tab(
        &mut self,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(
            (origin, source),
            (
                LauncherResultActivationOrigin::DeferredSearchEnter,
                ActivationSource::Enter
            ) | (
                LauncherResultActivationOrigin::ResultWidget,
                ActivationSource::Click | ActivationSource::Enter
            )
        ) || window.has_active_dialog(cx)
            || self.external_launch.operation_pending()
            || !self.launcher_result_activation_is_live(origin, window, cx)
        {
            return;
        }
        let (Some(session), Some(native), Some(focus)) = (
            self.search_catalog.providers.browser_tabs.session.as_ref(),
            self.native_window,
            window.focused(cx),
        ) else {
            return;
        };
        let issued = Issued {
            generation,
            index,
            query,
            action,
            source,
            native,
            epoch: self.search_command_epoch,
            signal: session.wake.clone(),
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        if !issued.current(self, window, cx)
            || !self.external_owner_is_current(Some(&focus), window, cx)
        {
            return;
        }
        match parse_action(&issued.action) {
            Ok(Command::BrowserTab(BrowserTabCommand::Switch(_))) => {
                let Some((_, receipt)) = session
                    .projected
                    .iter()
                    .find(|(row, _)| row == &issued.action)
                else {
                    return;
                };
                let guard = external_launch::OmniGuard {
                    catalog: session.alive.clone(),
                    lease: Arc::new(AtomicBool::new(true)),
                    effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(),
                    revision: issued.revision,
                    native,
                    admission: self.restart_admission.clone(),
                };
                let delivery = Delivery {
                    issued: issued.clone(),
                    receipt: receipt.clone(),
                    generation: self.launcher_results.generation_signal.clone(),
                    epoch: self.search_command_epoch_signal.clone(),
                    handoff: Arc::new(external_launch::EffectGate::default()),
                    gesture: None,
                };
                self.start_checked_browser_switch(
                    issued.action,
                    delivery,
                    guard,
                    issued.query,
                    source,
                    window,
                    cx,
                );
            }
            Ok(Command::BrowserTab(BrowserTabCommand::Cache)) => {
                self.apply_browser_control(&issued, window, cx)
            }
            Ok(Command::BrowserTab(BrowserTabCommand::Clear)) => {
                let weak = cx.entity().downgrade();
                let revision = self.search_catalog.providers.browser_tabs.review_epoch;
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let weak = weak.clone();
                    let issued = issued.clone();
                    alert
                        .title(Label::new("Clear tab cache?"))
                        .description(Label::new(
                            "Remove cached browser tabs. Open tabs will stay open.",
                        ))
                        .confirm()
                        .close_button(true)
                        .keyboard(true)
                        .on_ok(move |_, window, app| {
                            weak.update(app, |root, cx| {
                                if root.search_catalog.providers.browser_tabs.review_epoch
                                    != revision
                                    || !issued.current(root, window, cx)
                                    || root.external_launch.operation_pending()
                                {
                                    return false;
                                }
                                root.search_catalog.providers.browser_tabs.revoke_review();
                                root.apply_browser_control(&issued, window, cx);
                                true
                            })
                            .unwrap_or(false)
                        })
                });
            }
            _ => {}
        }
    }

    fn apply_browser_control(
        &mut self,
        issued: &Issued,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let membership = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        let result = self.search_catalog.providers.browser_tabs.apply_control(
            &issued.signal,
            &issued.query,
            &issued.action,
            membership.as_deref(),
            self.enabled_capabilities.as_ref(),
        );
        let message = match result {
            Some(CacheEffect::Cleared) => "Tab cache cleared",
            Some(CacheEffect::RebuildRequested(_)) => "Tab cache refresh requested",
            None => "Tab cache operation unavailable",
        };
        self.external_notification(
            issued.epoch,
            0,
            message.into(),
            result.is_none(),
            3.0,
            window,
            cx,
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::external_launch::EffectGate;
    use super::{CacheEffect, ForegroundIdentity, ID, Owner, claim_handoff, enabled, plugin_editor};
    use multi_launcher::plugin::Plugin as _;
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, atomic::Ordering};

    #[::core::prelude::v1::test]
    fn context_activate_requires_exact_visible_available_command_and_source() {
        use super::{context_activate_matches, Action, ActionSafety, ActionTarget, ActionSurface, action_ids};
        use multi_launcher::universal_actions::{ActionResolutionContext, ResolvedActionTarget, UniversalActionRegistry};
        let action = Action { label: "Switch to Docs".into(), desc: "https://example.test".into(),
            action: "tab:switch:1_2".into(), args: None };
        let resolved = ResolvedActionTarget { target: ActionTarget::BrowserTab {
            runtime_id: vec![1, 2], url: Some(action.desc.clone()) }, selected_action: action.clone(), custom_action_index: None };
        let choices = UniversalActionRegistry.resolve(&resolved, &ActionResolutionContext::new(ActionSurface::ContextMenu, "tab docs"));
        let activate = choices.iter().find(|item| item.id == action_ids::BROWSER_TAB_ACTIVATE).unwrap();
        assert!(context_activate_matches(activate, &action));
        let mut changed = action.clone(); changed.label.push('!');
        assert!(!context_activate_matches(activate, &changed));
        let mut forged = activate.clone(); forged.safety = ActionSafety::Destructive;
        assert!(!context_activate_matches(&forged, &action));
        forged = activate.clone(); forged.target = ActionTarget::BrowserTab { runtime_id: vec![2, 1], url: None };
        assert!(!context_activate_matches(&forged, &action));
        let copy = choices.iter().find(|item| item.id == action_ids::BROWSER_TAB_COPY_URL).unwrap();
        assert!(!context_activate_matches(copy, &action));
        assert_eq!(super::context_copy_url(copy, &action).as_deref(), Some("https://example.test"));
        assert!(super::context_copy_url(copy, &changed).is_none());
        forged = copy.clone(); forged.target = ActionTarget::BrowserTab { runtime_id: vec![1, 2], url: None };
        assert!(super::context_copy_url(&forged, &action).is_none());
        forged = copy.clone(); forged.safety = ActionSafety::Destructive;
        assert!(super::context_copy_url(&forged, &action).is_none());
    }

    #[::core::prelude::v1::test]
    fn browser_copy_checks_authority_at_fake_writer_boundary() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use std::sync::atomic::AtomicUsize;
        struct Fake(AtomicUsize);
        impl ClipboardBackend for Fake {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { self.0.fetch_add(1, Ordering::Relaxed); Ok(()) }
            fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                self.write_text_if(text, current)
            }
        }
        let backend = Fake(AtomicUsize::new(0));
        assert!(super::external_launch::copy_if_current(&backend, "https://example.test", &|| false).is_err());
        assert_eq!(backend.0.load(Ordering::Relaxed), 0);
        assert!(super::external_launch::copy_if_current(&backend, "https://example.test", &|| true).is_ok());
        assert_eq!(backend.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn foreground_handoff_requires_current_authority_and_exact_identity_once() {
        let window = |thread_id| ForegroundIdentity {
            hwnd: 17,
            process_id: 5,
            thread_id,
        };
        let (issuer, target, replaced) = (window(1), window(2), window(3));
        let claim = |gate: &EffectGate, entered, front, current| {
            claim_handoff(gate, entered, issuer, target, front, || current)
        };
        let gate = EffectGate::default();
        assert!(!claim(&gate, false, Some(issuer), true));
        assert!(!claim(&gate, true, Some(replaced), true));
        assert!(!claim(&gate, true, Some(issuer), false));
        assert!(claim(&gate, true, Some(target), true));
        assert!(!claim(&gate, true, Some(issuer), true));
        let revoked = EffectGate::default();
        assert!(revoked.revoke_pending());
        assert!(!claim(&revoked, true, Some(issuer), true));
    }

    #[test]
    fn passive_metadata_matches_stock_and_policy_reenable_admits_once() {
        let mut owner = Owner::default();
        let commands = owner.commands();
        assert!(owner.session.is_none());
        assert_eq!(owner.capabilities(), ["search"]);
        assert_eq!(owner.query_prefixes(), ["tab"]);
        assert!(owner.search("tab cache").is_empty());
        let first = owner.admit("tab cache", None, None).unwrap();
        let stock = owner.session.as_ref().unwrap().plugin.commands();
        assert_eq!(commands.len(), stock.len());
        for (command, original) in commands.iter().zip(&stock) {
            assert_eq!(command.label, original.label);
            assert_eq!(command.desc, original.desc);
            assert_eq!(command.args, original.args);
        }
        assert_eq!(commands[0], stock[0]);
        assert_eq!(commands[1].action, "query:tab cache");
        assert_eq!(commands[2].action, "query:tab clear");
        owner.configure(Some(&serde_json::json!({"recalc_each_query": true})));
        assert!(first.state.lock().unwrap().closed);
        assert!(owner.needs_resume("tab cache"));
        assert!(!owner.needs_resume("table"));
        let next = owner.admit("tab cache", None, None).unwrap();
        assert!(!owner.needs_resume("tab cache"));
        owner.configure(Some(&serde_json::json!({"recalc_each_query": true})));
        assert!(owner.admit("tab cache", None, None).is_none());
        owner.retire();
        assert!(next.state.lock().unwrap().closed);
        assert!(owner.needs_resume("tab cache"));
        assert!(!owner.take_wake(&next));
        assert!(owner.search("tab cache").is_empty());
    }

    #[::core::prelude::v1::test]
    fn catalog_queries_stage_live_controls_without_dispatching_saved_controls() {
        use super::super::{ActivationSource, InstalledSearchRoute, parse_installed_search_invocation};
        use multi_launcher::commands::{Command, QueryCommand, QueryPolicy, parse_action};

        let mut owner = Owner::default();
        let commands = owner.commands();
        assert!(owner.session.is_none());
        for (catalog, query, raw_action) in [
            (&commands[1], "tab cache", "tab:cache"),
            (&commands[2], "tab clear", "tab:clear"),
        ] {
            assert!(matches!(parse_action(catalog), Ok(Command::Query(QueryCommand::Set { query: staged, argument: None })) if staged == query));
            let invocation = parse_installed_search_invocation(catalog.clone(), ActivationSource::Enter).unwrap();
            let InstalledSearchRoute::QuerySet(outcome) = invocation.route else {
                panic!("catalog control must stage a query");
            };
            assert_eq!(outcome.query, QueryPolicy::Set(query.into()));
            assert!(outcome.search);
            assert!(outcome.activate_first_result.is_none());

            owner.admit(query, None, None);
            owner.project(query, None, None);
            let rows = owner.rows(query, None, None);
            assert_eq!(rows.len(), 1);
            let live = &rows[0].1;
            assert_eq!(live.action, raw_action);
            assert!(owner.current(query, live, None, None));
            assert!(parse_installed_search_invocation(live.clone(), ActivationSource::Enter).is_err());
            assert!(!super::super::is_supported_launcher_search_action(live));
            let session = owner.session.as_ref().unwrap();
            assert!(session.cold_ticket.is_none());
            assert!(session.plugin.tab_publication_ticket().is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn acknowledged_recalculate_preserves_settings_and_retires_only_on_change() {
        let mut owner = Owner::default();
        owner.configure(Some(&serde_json::json!({"recalc_each_query": false, "future": 7})));
        let first = owner.admit("tab clear", None, None).unwrap();
        assert!(!owner.adopt_settings(Some(&serde_json::json!({"recalc_each_query": false, "future": 7}))));
        assert!(!first.state.lock().unwrap().closed);
        assert!(owner.adopt_settings(Some(&serde_json::json!({"recalc_each_query": true, "future": 7}))));
        assert!(first.state.lock().unwrap().closed);
        assert_eq!(owner.settings, Some(serde_json::json!({"recalc_each_query": true, "future": 7})));
        assert!(owner.needs_resume("tab docs"));
    }

    #[::core::prelude::v1::test]
    fn canonical_settings_replace_malformed_cached_configuration() {
        let mut owner = Owner::default();
        owner.configure(Some(&serde_json::json!({"recalc_each_query": "invalid", "old": 1})));
        let signal = owner.admit("tab clear", None, None).unwrap();
        let canonical = serde_json::json!({"recalc_each_query": true, "future": 7});
        assert!(owner.adopt_settings(Some(&canonical)));
        assert_eq!(owner.settings.as_ref(), Some(&canonical));
        assert!(signal.state.lock().unwrap().closed);
        assert!(owner.needs_resume("tab docs"));
    }

    #[test]
    fn unrelated_or_disabled_queries_never_construct_a_worker() {
        let mut owner = Owner::default();
        let denied = HashMap::from([(ID.to_owned(), Vec::new())]);
        for query in ["", "table", "tabs", "tab:cache", "web tab clear"] {
            assert!(owner.admit(query, None, None).is_none());
        }
        assert!(
            owner
                .admit("tab cache", Some(&HashSet::new()), None)
                .is_none()
        );
        assert!(owner.admit("tab clear", None, Some(&denied)).is_none());
        assert!(owner.session.is_none());
    }

    #[test]
    fn passive_controls_reject_forgery_disable_and_retired_wakes() {
        // Reserved control queries and Clear never enter the native enumerator.
        let mut owner = Owner::default();
        let first = owner.admit("TAB clear", None, None).unwrap();
        assert!(owner.admit("tab cache", None, None).is_none());
        let rows = owner.rows("tab clear", None, None);
        assert_eq!(rows.len(), 1);
        let action = &rows[0].1;
        let mut forged = action.clone();
        forged.label.push('!');
        assert_eq!(
            owner.apply_control(&first, "tab clear", &forged, None, None),
            None
        );
        assert_eq!(
            owner.apply_control(&first, "tab cache", action, None, None),
            None
        );
        assert_eq!(
            owner.apply_control(&first, "tab clear", action, None, None),
            Some(CacheEffect::Cleared)
        );
        assert!(!owner.take_wake(&first));
        assert!(owner.rows("tab docs", None, None).is_empty());
        assert!(
            owner
                .admit("tab clear", Some(&HashSet::new()), None)
                .is_none()
        );
        assert!(first.state.lock().unwrap().closed);
        let next = owner.admit("tab clear", None, None).unwrap();
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(!owner.take_wake(&first));
        assert_eq!(
            owner.apply_control(&first, "tab clear", action, None, None),
            None
        );
        assert_eq!(
            owner.apply_control(&next, "tab clear", action, None, None),
            Some(CacheEffect::Cleared)
        );
    }

    #[test]
    fn browser_tabs_membership_retirement_revokes_search_signal_review_and_reenable_uses_new_session() {
        use multi_launcher::settings::PluginMembershipTarget;
        let mut owner = Owner::default();
        let canonical = HashSet::from([ID.to_owned(), "windows".to_owned(), "custom".to_owned()]);
        let pending = plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::BrowserTabs)).unwrap();
        assert!(!enabled(Some(pending.as_ref()), None));
        assert!(pending.contains("windows") && pending.contains("custom"));
        let first = owner.admit("tab clear", Some(&canonical), None).unwrap();
        let action = owner.rows("tab clear", Some(&canonical), None).remove(0).1;
        let alive = owner.session.as_ref().unwrap().alive.clone();
        let review = owner.review_epoch;
        assert!(alive.load(Ordering::Acquire));
        assert!(!owner.take_enabled_wake(&first, Some(pending.as_ref()), None));
        owner.retire();
        assert!(!alive.load(Ordering::Acquire) && first.state.lock().unwrap().closed);
        assert_ne!(owner.review_epoch, review);
        assert!(owner.admit("tab clear", Some(pending.as_ref()), None).is_none());
        assert!(owner.session.is_none() && owner.rows("tab clear", Some(pending.as_ref()), None).is_empty());
        assert!(owner.apply_control(&first, "tab clear", &action, Some(pending.as_ref()), None).is_none());
        owner.retire(); // Known cancellation or re-enable acknowledgement retires again.
        let next = owner.admit("tab clear", Some(&canonical), None).unwrap();
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(!owner.take_enabled_wake(&first, Some(&canonical), None));
        assert!(owner.apply_control(&first, "tab clear", &action, Some(&canonical), None).is_none());
        assert!(owner.current("tab clear", &action, Some(&canonical), None));
        assert_eq!(owner.apply_control(&next, "tab clear", &action, Some(&canonical), None), Some(CacheEffect::Cleared));
    }
}
