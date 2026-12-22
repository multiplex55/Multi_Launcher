//! Retained Browser Tabs owner. Only explicit query admission or Rebuild may
//! start discovery. Repaint, result validation and worker wakes are passive.

use super::*;
use multi_launcher::actions::Action;
use multi_launcher::commands::{BrowserTabCommand, Command, parse_action};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::browser_tabs::{BrowserTabReceipt, BrowserTabsPlugin, SelectionError};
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
                alive: Arc::new(AtomicBool::new(true)),
            }
        });
        if !is_control(term) {
            // Never attach an old query's rows or ticket to a wake. The same
            // provider owns all filtering, refresh coalescing and cancellation.
            let _ = session.plugin.search_tabs(&effective);
        }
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
            session.projected = session.plugin.checked_tab_rows(term);
        }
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
        // Passive stock completion. Cache management and Switch must originate
        // from live Search rows and cannot be dispatched from a saved command.
        vec![Action {
            label: "tab".into(),
            desc: "Browser tabs".into(),
            action: "query:tab ".into(),
            args: None,
        }]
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
            && self.issued.action == request.action
            && self.issued.source == request.source
            && self.issued.query == request.query
            && self.receipt.is_current()
    }

    pub(super) fn live(&self, guard: &external_launch::OmniGuard) -> bool {
        self.signals_current() && guard.receipt_current() && self.receipt.is_current()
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
                guard
                    .effect_gate
                    .claim(|| valid_request && self.signals_current() && guard.current())
            },
            || {
                claim_handoff(
                    &self.handoff,
                    guard.effect_gate.is_entered(),
                    issuer,
                    self.target(),
                    current_foreground_identity(),
                    || self.signals_current() && guard.receipt_current(),
                )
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
                            || !root.search_catalog.providers.browser_tabs.take_enabled_wake(&signal,
                                effective.as_deref(), root.enabled_capabilities.as_ref())
                        {
                            return;
                        }
                        let query = root.query.read(cx).value().to_string();
                        let (effective, _) =
                            multi_launcher::common::query::split_action_filters(&query);
                        if filter(&effective).is_some_and(|term| !is_control(term)) {
                            root.refresh_launcher_results_with_viewport(query, false, cx);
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
        assert_eq!(
            commands,
            owner.session.as_ref().unwrap().plugin.commands()[..1]
        );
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
