//! Saved Layout search and checked Show, Save and Load actions.
#[path = "layout_commands.rs"]
mod layout_commands;
use super::*;
use multi_launcher::{
    actions::{
        tempfiles::{CreateAndOpenOutcome, PublishedReason},
    },
    common::query::{apply_action_filters, split_action_filters},
    plugin::Plugin,
    plugins::layout::{
        LayoutPlugin, LayoutPreviewRow, is_layout_show_query, is_layout_command_query,
        load_layout_preview, load_layout_command,
    },
};
use utility_mount::{MountOwner, MountReceipt};
use multi_launcher::settings::PluginMembershipTarget;

const ID: &str = "layout";

fn layout_query(query: &str) -> bool {
    is_layout_show_query(query) || is_layout_command_query(query)
}

fn enabled(
    membership: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    membership.is_none_or(|set| set.contains(ID))
        && multi_launcher::settings::provider_search_capability_enabled(caps, ID)
}

fn membership_enabled(membership: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::Layout)
        && membership.is_none_or(|set| set.contains(PluginMembershipTarget::Layout.id()))
}

#[derive(Clone, Default)]
pub(super) struct Lifetime {
    owner: MountOwner,
    wake: Arc<HashWakeSignal>,
    closed: Arc<AtomicBool>,
    effect_busy: Arc<AtomicBool>,
}
#[derive(Clone)]
pub(super) struct EffectFlight(Arc<FlightLease>);
struct FlightLease(Arc<AtomicBool>);
impl Drop for FlightLease {
    fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}
impl Lifetime {
    pub(super) fn try_effect_flight(&self) -> Option<EffectFlight> {
        if self.closed.load(Ordering::Acquire)
            || self.effect_busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return None;
        }
        Some(EffectFlight(Arc::new(FlightLease(self.effect_busy.clone()))))
    }
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.owner.retire();
        self.wake.close();
    }
}

#[cfg(test)]
mod layout_effect_flight_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn shared_flight_is_held_until_the_last_terminal_owner_drops() {
        let lifetime = Lifetime::default();
        let search = lifetime.try_effect_flight().unwrap();
        let worker = search.clone();
        assert!(lifetime.try_effect_flight().is_none());
        drop(search);
        assert!(lifetime.try_effect_flight().is_none());
        drop(worker);
        let dashboard = lifetime.try_effect_flight().unwrap();
        assert!(lifetime.try_effect_flight().is_none());
        lifetime.close();
        drop(dashboard);
        assert!(lifetime.try_effect_flight().is_none());
    }
}

#[derive(Clone)]
struct Query {
    raw: String,
    effective: String,
    revision: u64,
    native: Option<NativeWindow>,
    mount: MountReceipt,
}

#[derive(Default)]
pub(super) struct Owner {
    pub(super) lifetime: Lifetime,
    query: Option<Query>,
    queued: bool,
    rows: Vec<LayoutPreviewRow>,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.lifetime.close();
    }
}

impl Owner {
    pub(super) fn retire(&mut self) {
        self.lifetime.owner.retire();
        self.query = None;
        self.queued = false;
        self.rows.clear();
    }
    pub(super) fn revoke_changed_query(&mut self, raw: &str) {
        if self.query.as_ref().is_some_and(|query| query.raw != raw) {
            self.retire();
        }
    }
    fn admit(&mut self, raw: &str, revision: u64, native: Option<NativeWindow>) {
        if self.lifetime.closed.load(Ordering::Acquire) {
            return;
        }
        if self.query.as_ref().is_some_and(|q| {
            q.raw == raw && q.revision == revision && q.native == native && q.mount.is_current()
        }) {
            return;
        }
        self.retire();
        let effective = split_action_filters(raw).0;
        if !layout_query(&effective) {
            return;
        }
        self.query = Some(Query {
            raw: raw.to_owned(),
            effective,
            revision,
            native,
            mount: self.lifetime.owner.attach(),
        });
        self.queued = true;
        self.lifetime.wake.notify();
    }
    fn take_query(&mut self) -> Option<Query> {
        if !std::mem::take(&mut self.queued) {
            return None;
        }
        self.query.clone()
    }
    fn publish(&mut self, request: &Query, mut rows: Vec<LayoutPreviewRow>) -> bool {
        if !request.mount.is_current()
            || !self
                .query
                .as_ref()
                .is_some_and(|q| request.mount.matches(&q.mount))
        {
            return false;
        }
        // A saved name can itself contain a global filter. A completion must
        // round-trip literally or it could target a different saved layout.
        rows.retain(|row| row.receipt.is_some() || row.command.is_some() || literal_suggestion(&row.action));
        self.rows = rows;
        true
    }

    fn row(&self, raw: &str, action: &Action) -> Option<&LayoutPreviewRow> {
        let query = self.query.as_ref()?;
        if query.raw != raw
            || !query.mount.is_current()
            || apply_action_filters(vec![action.clone()], &split_action_filters(raw).1).is_empty()
        {
            return None;
        }
        let row = self.rows.iter().find(|row| row.action == *action)?;
        if layout_commands::Receipt::from_row(row, &query.effective).is_some()
            || (row.receipt.is_none() && row.command.is_none() && literal_suggestion(action)) {
            Some(row)
        } else { None }
    }
    pub(super) fn current(
        &self,
        raw: &str,
        action: &Action,
        membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        enabled(membership, caps) && self.row(raw, action).is_some()
    }
}

fn literal_suggestion(action: &Action) -> bool {
    matches!(parse_action(action),
        Ok(Command::Query(QueryCommand::Set { query, argument: None }))
            if is_layout_show_query(&query) && split_action_filters(&query).0 == query)
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        ID
    }
    fn description(&self) -> &str {
        "Show, save and load window layouts"
    }
    fn query_prefixes(&self) -> &[&str] {
        &["layout"]
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn commands(&self) -> Vec<Action> {
        LayoutPlugin.commands()
    }
    fn search(&self, effective: &str) -> Vec<Action> {
        if self
            .query
            .as_ref()
            .is_some_and(|q| q.mount.is_current() && q.effective == effective)
        {
            self.rows.iter().map(|row| row.action.clone()).collect()
        } else {
            Vec::new()
        }
    }
}

fn activation_allowed(origin: LauncherResultActivationOrigin, source: ActivationSource) -> bool {
    matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    )
}

fn same_published(
    results: &LauncherSearchResults,
    generation: u64,
    index: usize,
    raw: &str,
    action: &Action,
) -> bool {
    results
        .resolve_result(generation, index, raw)
        .is_some_and(|row| {
            row.action == *action
                && matches!(row.origin,LauncherResultOrigin::Provider(name) if name==ID)
        })
}

impl RootWindow {
    pub(super) fn layout_direct_current(&self, raw: &str, action: &Action) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            && self.search_catalog.providers.layout.current(raw, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn layout_membership_blocked(&self) -> bool {
        self.layout_preview_pending.is_some() || self.external_launch.auxiliary_effect_pending()
    }

    fn layout_revision(&self, raw: &str, cx: &App) -> Option<u64> {
        if self.restart_admission.is_fenced()
            || !membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            || !enabled(
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            )
            || self.query.read(cx).value().as_str() != raw
            || !layout_query(&split_action_filters(raw).0)
        {
            return None;
        }
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        json_utility::native_host_current(
            &self.root_visibility,
            revision,
            self.native_window,
            false,
        )
        .then_some(revision)
    }

    pub(super) fn project_layout_preview(&mut self, raw: &str, cx: &App) {
        if let Some(revision) = self.layout_revision(raw, cx) {
            self.search_catalog
                .providers
                .layout
                .admit(raw, revision, self.native_window);
        } else if self.search_catalog.providers.layout.query.is_some() {
            self.search_catalog.providers.layout.retire();
        }
    }

    pub(super) fn resume_layout_preview(&mut self, cx: &mut Context<Self>) {
        let raw = self.query.read(cx).value().to_string();
        let Some(revision) = self.layout_revision(&raw, cx) else {
            return;
        };
        if !self
            .search_catalog
            .providers
            .layout
            .query
            .as_ref()
            .is_some_and(|q| q.raw == raw && q.revision == revision && q.mount.is_current())
        {
            self.refresh_launcher_results_with_viewport(raw, false, cx);
            cx.notify();
        }
    }

    fn layout_request_current(&self, query: &Query, cx: &App) -> bool {
        query.mount.is_current()
            && self.layout_revision(&query.raw, cx) == Some(query.revision)
            && self.launcher_results.query == query.raw
            && self.native_window == query.native
            && self
                .search_catalog
                .providers
                .layout
                .query
                .as_ref()
                .is_some_and(|q| q.mount.matches(&query.mount))
    }

    fn layout_host_current(
        &self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.root_window
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.floating_workspace_host_is_current()
            && checked_native_window(window).ok().flatten() == self.native_window
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && !self.dashboard_body_owned(cx)
            && focus.is_focused(window)
            && self.external_owner_is_current(Some(focus), window, cx)
    }

    pub(super) fn activate_layout_preview(
        &mut self,
        generation: u64,
        index: usize,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        query: String,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_layout_action(generation, index, source, origin, query, action, false, window, cx);
    }

    fn activate_layout_action(
        &mut self, generation: u64, index: usize, source: ActivationSource,
        origin: LauncherResultActivationOrigin, query: String, action: Action, confirmed: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(focus) = window.focused(cx) else {
            return;
        };
        if !activation_allowed(origin, source)
            || self.external_launch.operation_pending()
            || !self.layout_host_current(&focus, window, cx)
            || !same_published(&self.launcher_results, generation, index, &query, &action)
        {
            return;
        }
        let owner = &self.search_catalog.providers.layout;
        let Some(scope) = owner
            .query
            .clone()
            .filter(|q| self.layout_request_current(q, cx))
        else {
            return;
        };
        let Some(row) = owner.row(&query, &action) else {
            return;
        };
        let Some(receipt) = layout_commands::Receipt::from_row(row, &scope.effective) else {
            let Some(permit) = self.restart_admission.admit() else { return; };
            if let Ok(InstalledSearchInvocation {
                route: InstalledSearchRoute::QuerySet(outcome),
                ..
            }) = parse_installed_search_invocation(action, source)
            {
                self.claim_search_command_epoch();
                self.launcher_search_error = self
                    .apply_query_set_outcome(outcome, permit, window, cx)
                    .err();
                cx.notify();
            }
            return;
        };
        if receipt.removes_layout() && self.require_confirm_destructive && !confirmed {
            self.review_layout_remove(generation, index, source, origin, query, action, window, cx);
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(native) = scope.native else {
            return;
        };
        let Some(flight) = self.search_catalog.providers.layout.lifetime.try_effect_flight() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        if !self
            .external_launch
            .begin_auxiliary_effect(lease.clone(), false)
        {
            return;
        }
        let epoch = self.claim_search_command_epoch();
        let blur = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        });
        let inactive = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        });
        let authority = Authority {
            guard: external_launch::OmniGuard {
                native,
                revision: scope.revision,
                visibility: self.root_visibility.clone(),
                admission: self.restart_admission.clone(),
                effect_gate: Arc::new(external_launch::EffectGate::default()),
                lease,
                catalog: Arc::new(AtomicBool::new(true)),
            },
            mount: scope.mount.clone(),
            generation,
            generation_signal: self.launcher_results.generation_signal.clone(),
            epoch,
            epoch_signal: self.search_command_epoch_signal.clone(),
        };
        self.layout_preview_pending = Some(Pending {
            scope,
            focus,
            host: window.window_handle(),
            receipt,
            action,
            source,
            settings: self.external_launch_preferences.clone(),
            index,
            authority,
            _permit: permit,
            _flight: flight,
            _focus_guard: Subscription::join(blur, activation),
        });
        self.search_catalog.providers.layout.lifetime.wake.notify();
    }

    fn review_layout_remove(&mut self, generation: u64, index: usize, source: ActivationSource,
        origin: LauncherResultActivationOrigin, query: String, action: Action,
        window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle();
        let owner = cx.focus_handle();
        let first = std::cell::Cell::new(true);
        let live = Arc::new(AtomicBool::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                live.load(Ordering::Acquire) && !root.restart_admission.is_fenced()
                    && root.search_catalog.providers.layout.query.as_ref().is_some_and(|q| root.layout_request_current(q, cx))
                    && same_published(&root.launcher_results, generation, index, &query, &action)
            });
            let cancel_live = live.clone();
            let confirm_live = live.clone();
            let escape_live = live.clone();
            let accept = root.clone();
            let selected_query = query.clone();
            let selected_action = action.clone();
            let key_owner = owner.clone();
            dialog.title("Remove layout?").keyboard(false).close_button(false).overlay_closable(false)
                .child(div().flex().flex_col().gap_2().track_focus(&owner)
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if !key_owner.contains_focused(window, cx) || event.keystroke.modifiers != Modifiers::default() { return; }
                        if event.keystroke.key == "escape" || event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            window.prevent_default(); cx.stop_propagation();
                            if event.keystroke.key == "escape" && !event.is_held && escape_live.swap(false, Ordering::AcqRel) {
                                window.close_dialog(cx);
                            }
                        }
                    })
                    .child(Label::new(format!("{}?", action.label)))
                    .child(div().flex().gap_2()
                        .child(Button::new("layout-remove-cancel").label("Cancel").track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| {
                                if cancel_live.swap(false, Ordering::AcqRel) { window.close_dialog(cx); }
                            }))
                        .child(Button::new("layout-remove-confirm").label("Remove").danger().disabled(!valid)
                            .on_click(move |_, window, cx| {
                                let _ = accept.update(cx, |root, cx| {
                                    let current = !root.restart_admission.is_fenced() && window.is_window_active()
                                        && root.search_catalog.providers.layout.query.as_ref().is_some_and(|q| root.layout_request_current(q, cx))
                                        && same_published(&root.launcher_results, generation, index, &selected_query, &selected_action);
                                    if !current || !confirm_live.swap(false, Ordering::AcqRel) { return; }
                                    window.close_dialog(cx);
                                    let weak = cx.entity().downgrade();
                                    let query = selected_query.clone(); let action = selected_action.clone();
                                    window.defer(cx, move |window, cx| {
                                        let _ = weak.update(cx, |root, cx| root.activate_layout_action(
                                            generation, index, source, origin, query, action, true, window, cx));
                                    });
                                });
                            }))))
        });
    }

    fn layout_entry_current(
        &self,
        pending: &Pending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        pending.authority.current()
            && self.layout_request_current(&pending.scope, cx)
            && same_published(
                &self.launcher_results,
                pending.authority.generation,
                pending.index,
                &pending.scope.raw,
                &pending.action,
            )
            && self
                .search_catalog
                .providers
                .layout
                .row(&pending.scope.raw, &pending.action)
                .is_some()
            && pending
                .receipt
                .matches(&pending.scope.effective, &pending.action)
            && self.layout_host_current(&pending.focus, window, cx)
    }
}

pub(super) struct Pending {
    scope: Query,
    focus: FocusHandle,
    host: AnyWindowHandle,
    receipt: layout_commands::Receipt,
    action: Action,
    source: ActivationSource,
    settings: ExternalLaunchPreferences,
    index: usize,
    authority: Authority,
    _permit: EffectPermit,
    _flight: EffectFlight,
    _focus_guard: Subscription,
}

#[derive(Clone)]
struct Authority {
    guard: external_launch::OmniGuard,
    mount: MountReceipt,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    epoch: u64,
    epoch_signal: Arc<AtomicU64>,
}
impl Authority {
    fn current(&self) -> bool {
        self.mount.is_current()
            && self.generation_signal.load(Ordering::Acquire) == self.generation
            && self.epoch_signal.load(Ordering::Acquire) == self.epoch
            && self.guard.current()
    }
}

fn claim_once(
    gate: &external_launch::EffectGate,
    admission: &RestartAdmission,
    current: bool,
) -> bool {
    current
        && admission
            .claim_if_unfenced(|| gate.claim(|| true))
            .unwrap_or(false)
}

fn outcome_message(result: anyhow::Result<CreateAndOpenOutcome>) -> Option<String> {
    match result {
        Ok(CreateAndOpenOutcome::Opened(_)) => None,
        Ok(CreateAndOpenOutcome::Published { path, reason }) => {
            let detail = match reason {
                PublishedReason::Superseded => "the request was superseded",
                PublishedReason::Changed => "the preview changed before opening",
                PublishedReason::OpenFailed => "the associated application could not open it",
            };
            Some(format!(
                "Layout preview saved at {} but {detail}.",
                path.display()
            ))
        }
        Err(error) => Some(format!("Could not show the saved layout: {error}")),
    }
}

impl RootWindow {
    pub(super) fn start_layout_watch(&self, cx: &mut Context<Self>) -> gpui::Task<()> {
        let lifetime = self.search_catalog.providers.layout.lifetime.clone();
        let visibility = self.root_visibility.clone();
        let restart = self.restart_admission.clone();
        cx.spawn(async move |root, cx| {
            while lifetime.wake.wait().await {
                let Ok(pending) = root.update(cx, |root, _| root.layout_preview_pending.take())
                else {
                    break;
                };
                if let Some(pending) = pending {
                    let Some(entity) = root.upgrade() else { break };
                    let valid =
                        update_kit_window_content(pending.host, &entity, cx, |root, window, cx| {
                            root.layout_entry_current(&pending, window, cx)
                        })
                        .unwrap_or(false);
                    let result = if valid {
                        let receipt = pending.receipt.clone();
                        let authority = pending.authority.clone();
                        let action = pending.action.clone();
                        let query = pending.scope.raw.clone();
                        let effective = pending.scope.effective.clone();
                        let source = pending.source;
                        let settings = pending.settings.clone();
                        let signal = Arc::new(HashWakeSignal::default());
                        let request = signal.clone();
                        let (reply, answer) = std::sync::mpsc::sync_channel(1);
                        let worker = cx.background_executor().spawn(async move {
                            let asked = AtomicBool::new(false);
                            receipt.execute(
                                || authority.current(),
                                || {
                                    if asked.swap(true, Ordering::AcqRel) || !authority.current() {
                                        return false;
                                    }
                                    request.notify();
                                    answer.recv_timeout(Duration::from_secs(5)) == Ok(true)
                                        && authority.guard.effect_gate.is_entered()
                                        && authority.current()
                                },
                                &query, &effective, &action, source,
                                multi_launcher::commands::LauncherRunPreferences {
                                    clear_query_after_run: settings.clear_query_after_run,
                                    hide_after_run: settings.hide_after_run,
                                    refocus: true,
                                },
                                settings.history_limit,
                            )
                        });
                        // The worker never touches GPUI. The final association
                        // claim runs in the exact host callback. Only the worker
                        // may wait for the one-shot reply, never the UI thread.
                        let mut worker = std::pin::pin!(worker);
                        let mut request = std::pin::pin!(signal.wait());
                        let complete = std::future::poll_fn(|cx| {
                            if let Poll::Ready(result) = worker.as_mut().poll(cx) {
                                return Poll::Ready(Some(result));
                            }
                            request.as_mut().poll(cx).map(|_| None)
                        })
                        .await;
                        if let Some(result) = complete {
                            Some(result)
                        } else {
                            let allowed = update_kit_window_content(
                                pending.host,
                                &entity,
                                cx,
                                |root, window, cx| {
                                    let current = root.layout_entry_current(&pending, window, cx);
                                    claim_once(
                                        &pending.authority.guard.effect_gate,
                                        &root.restart_admission,
                                        current,
                                    )
                                },
                            )
                            .unwrap_or(false);
                            let _ = reply.try_send(allowed);
                            Some(worker.await)
                        }
                    } else {
                        None
                    };
                    let _ = root.update(cx, |root, _| {
                        root.external_launch.finish_auxiliary_effect(&pending.authority.guard.lease);
                    });
                    let Some(entity) = root.upgrade() else { break };
                    let _ = update_kit_window_content(pending.host, &entity, cx, |root, window, cx| {
                        if let Some(result) = result {
                            let message = match result {
                                Ok(layout_commands::Outcome::Preview(outcome)) => outcome_message(Ok(outcome)),
                                Ok(layout_commands::Outcome::Command(outcome)) => {
                                    if root.layout_request_current(&pending.scope, cx)
                                        && same_published(&root.launcher_results, pending.authority.generation,
                                            pending.index, &pending.scope.raw, &pending.action)
                                    {
                                        let mut replaced = false;
                                        if let QueryPolicy::Set(query) = &outcome.query {
                                            if root.query.read(cx).value().as_str() != query {
                                                root.set_launcher_query_and_local_focus(query.clone(), outcome.focus, window, cx);
                                                replaced = true;
                                            }
                                        }
                                        if !replaced && (outcome.search || outcome.invalidate_results) {
                                            let query = root.query.read(cx).value().to_string();
                                            root.refresh_launcher_results_with_viewport(query, false, cx);
                                        }
                                        if outcome.visibility == VisibilityPolicy::Hide {
                                            root.root_visibility.request_external_hide(pending.scope.revision);
                                        }
                                        if outcome.focus && !replaced { root.query.focus_handle(cx).focus(window, cx); }
                                    }
                                    None
                                },
                                Err(error) => Some(format!("Could not complete the layout action: {error}")),
                            };
                            if root.layout_request_current(&pending.scope, cx)
                                && same_published(
                                    &root.launcher_results,
                                    pending.authority.generation,
                                    pending.index,
                                    &pending.scope.raw,
                                    &pending.action,
                                )
                            {
                                root.launcher_search_error = message;
                                cx.notify();
                            } else if let Some(message) = message {
                                tracing::warn!(%message,"A retired Layout preview finished");
                            }
                        }
                    });
                }
                let Ok(query) = root.update(cx, |root, cx| {
                    root.search_catalog
                        .providers
                        .layout
                        .take_query()
                        .filter(|q| root.layout_request_current(q, cx))
                }) else {
                    break;
                };
                let Some(query) = query else { continue };
                let read = query.clone();
                let visibility = visibility.clone();
                let restart = restart.clone();
                let rows = cx
                    .background_executor()
                    .spawn(async move {
                        if restart.is_fenced()
                            || !json_utility::native_host_current(
                                &visibility,
                                read.revision,
                                read.native,
                                false,
                            )
                            || !read.mount.is_current()
                        {
                            return None;
                        }
                        Some(if is_layout_command_query(&read.effective) {
                            load_layout_command(&read.effective)
                        } else {
                            load_layout_preview(&read.effective)
                        })
                    })
                    .await;
                if let Some(rows) = rows {
                    let _ = root.update(cx, |root, cx| {
                        if !root.layout_request_current(&query, cx) {
                            return;
                        }
                        match rows {
                            Ok(rows) => {
                                if !root.search_catalog.providers.layout.publish(&query, rows) {
                                    return;
                                }
                                root.refresh_launcher_results_with_viewport(query.raw, false, cx);
                            }
                            Err(error) => {
                                root.launcher_search_error =
                                    Some(format!("Could not read saved layouts: {error}"))
                            }
                        }
                        cx.notify();
                    });
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActivationSource, CreateAndOpenOutcome, HashMap, HashSet,
        LauncherResultActivationOrigin as Origin, LauncherSearchResults, LayoutPreviewRow, Owner,
        PublishedReason, ResolvedQueryResultsLayout, RestartAdmission, activation_allowed,
        claim_once, outcome_message, same_published,
    };
    use crate::gpui_frontend::{
        external_launch::EffectGate, provider_action_is_publishable, search_providers,
        tests::completion_catalog,
    };
    use multi_launcher::plugins::layout::load_layout_preview_in;
    fn fixture(query: &str) -> Vec<LayoutPreviewRow> {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layouts.json");
        let data = serde_json::json!({"version":1,"layouts":[{"name":"Work","windows":[
            {"matcher":{"title":"First"},"group":"Main","placement":{"rect":[0.1,0.2,0.3,0.4]}},
            {"matcher":{"title":"Second"},"group":"Side","placement":{"rect":[0.5,0.2,0.3,0.4]}}
        ]}]});
        std::fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
        load_layout_preview_in(query, &path).unwrap()
    }
    fn project(owner: &mut Owner, raw: &str) {
        owner.admit(raw, 1, None);
        let request = owner.take_query().unwrap();
        assert!(owner.publish(&request, fixture(&request.effective)));
    }
    #[::core::prelude::v1::test]
    fn membership_retires_direct_mount_without_closing_shared_dashboard_flight() {
        use super::{membership_enabled, PluginMembershipTarget};
        let members = HashSet::from(["layout".to_owned(), "layouts".to_owned()]);
        assert!(membership_enabled(Some(&members), None));
        assert!(!membership_enabled(Some(&members), Some(PluginMembershipTarget::Layout)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::Layout)));
        assert!(membership_enabled(Some(&members), Some(PluginMembershipTarget::System)));
        let mut owner = Owner::default();
        owner.admit("layout show Work", 1, None);
        let old = owner.take_query().unwrap();
        let rows = fixture(&old.effective);
        assert!(owner.publish(&old, rows.clone()));
        let action = rows[0].action.clone();
        assert!(owner.current("layout show Work", &action, Some(&members), None));
        let dashboard_flight = owner.lifetime.try_effect_flight().unwrap();
        owner.retire();
        assert!(!old.mount.is_current());
        assert!(!owner.publish(&old, rows.clone()));
        assert!(!owner.current("layout show Work", &action, Some(&members), None));
        assert!(owner.lifetime.try_effect_flight().is_none());
        drop(dashboard_flight);
        assert!(owner.lifetime.try_effect_flight().is_some());
        owner.admit("layout show Work", 1, None);
        let fresh = owner.take_query().unwrap();
        assert!(owner.publish(&fresh, rows));
        assert!(!old.mount.is_current());
        assert!(owner.current("layout show Work", &action, Some(&members), None));
        let denied = HashMap::from([("layout".to_owned(), Vec::new())]);
        assert!(!owner.current("layout show Work", &action, Some(&members), Some(&denied)));
    }
    #[test]
    fn layout_same_wire_windows_bind_full_published_row_generation_and_index() {
        let enabled = HashSet::from(["layout".to_owned()]);
        let mut catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        let raw = "layout show Work !id:unrelated";
        project(&mut catalog.providers.layout, raw);
        let rows =
            search_providers::search_routed(catalog.providers.plugins(), raw, Some(&enabled), None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1.action, rows[1].1.action);
        assert!(rows[0].1.label.contains("First"));
        assert!(rows[1].1.label.contains("Second"));
        for (_, action) in &rows {
            assert!(provider_action_is_publishable(
                &catalog.providers,
                "layout",
                raw,
                action,
                Some(&enabled),
                None
            ));
        }
        let mut forged = rows[1].1.clone();
        forged.label = String::from("Window 1");
        assert!(
            !catalog
                .providers
                .layout
                .current(raw, &forged, Some(&enabled), None)
        );
        let first = rows[0].1.clone();
        let second = rows[1].1.clone();
        let composed = catalog.compose(raw, rows, false);
        assert_eq!(composed.len(), 2);
        let mut results = LauncherSearchResults::default();
        results.replace(
            raw.into(),
            composed,
            ResolvedQueryResultsLayout::default(),
            0,
        );
        assert!(same_published(&results, results.generation, 0, raw, &first));
        assert!(!same_published(
            &results,
            results.generation,
            1,
            raw,
            &first
        ));
        assert!(same_published(
            &results,
            results.generation,
            1,
            raw,
            &second
        ));
        assert!(!same_published(
            &results,
            results.generation + 1,
            1,
            raw,
            &second
        ));
        assert!(activation_allowed(
            Origin::DeferredSearchEnter,
            ActivationSource::Enter
        ));
        assert!(activation_allowed(
            Origin::ResultWidget,
            ActivationSource::Click
        ));
        assert!(!activation_allowed(
            Origin::DeferredGesture,
            ActivationSource::Gesture
        ));
    }

    #[test]
    fn layout_suggestions_are_query_only_and_group_filter_keeps_only_its_receipt() {
        let mut owner = Owner::default();
        let partial = "layout show Wo";
        project(&mut owner, partial);
        let suggestion = &owner.rows[0].action;
        assert_eq!(suggestion.action, "query:layout show Work");
        assert!(owner.row(partial, suggestion).unwrap().receipt.is_none());
        let only = "layout show Work --only Side";
        project(&mut owner, only);
        assert_eq!(owner.rows.len(), 1);
        let action = &owner.rows[0].action;
        assert!(action.label.contains("Second"));
        assert!(owner.row(only, action).unwrap().receipt.is_some());
        assert!(!owner.current(only, action, Some(&HashSet::new()), None));
        let caps = HashMap::from([("layout".to_owned(), Vec::new())]);
        assert!(!owner.current(only, action, None, Some(&caps)));
        project(&mut owner, "layout show Work !id:layout:show:Work");
        assert!(!owner.current(
            "layout show Work !id:layout:show:Work",
            &owner.rows[0].action,
            None,
            None
        ));
        for invalid in [
            "layout save",
            "layout load --no-launch",
            "layout rm",
            "layout edit extra",
            "layout show Work --dry-run",
            "layout show Work --only",
        ] {
            owner.admit(invalid, 2, None);
            assert!(owner.take_query().is_none(), "{invalid}");
        }
    }

    #[test]
    fn named_save_and_load_publish_only_their_checked_command_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        std::fs::write(&path, br#"{"version":1,"layouts":[{"name":"Work"}]}"#).unwrap();
        let mut owner = Owner::default();
        for query in ["layout save Work --only-active-monitor", "layout load Work --no-launch"] {
            owner.admit(query, 1, None);
            let request = owner.take_query().unwrap();
            let rows = multi_launcher::plugins::layout::load_layout_command_in(&request.effective, &path).unwrap();
            assert!(owner.publish(&request, rows));
            let action = &owner.rows[0].action;
            let row = owner.row(query, action).unwrap();
            assert!(row.receipt.is_none());
            assert!(row.command.as_ref().unwrap().matches(query, action));
            assert!(owner.row("layout show Work", action).is_none());
        }
    }

    #[test]
    fn layout_completion_cannot_retarget_saved_filter_text_to_another_layout() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layouts.json");
        std::fs::write(
            &path,
            br#"{"version":1,"layouts":[{"name":"Desk"},{"name":"Desk !id:unrelated"}]}"#,
        )
        .unwrap();
        let raw = "layout show De !id:unrelated";
        let mut owner = Owner::default();
        owner.admit(raw, 1, None);
        let request = owner.take_query().unwrap();
        let rows = load_layout_preview_in(&request.effective, &path).unwrap();
        assert_eq!(rows.len(), 2);
        let unsafe_row = rows[1].clone();
        assert!(owner.publish(&request, rows));
        assert_eq!(owner.rows.len(), 1);
        assert_eq!(owner.rows[0].action.action, "query:layout show Desk");
        assert!(owner.row(raw, &owner.rows[0].action).is_some());
        owner.rows.push(unsafe_row.clone());
        assert!(owner.row(raw, &unsafe_row.action).is_none());
    }

    #[test]
    fn layout_revoked_load_and_stale_viewer_never_reacquire_after_reopen() {
        let mut owner = Owner::default();
        owner.admit("layout show Work", 1, None);
        let read = owner.take_query().unwrap();
        let rows = fixture(&read.effective);
        owner.retire();
        owner.admit("layout show Work", 1, None);
        assert!(!owner.publish(&read, rows));
        assert!(!read.mount.is_current());
        owner.lifetime.close();
        assert!(!owner.query.as_ref().unwrap().mount.is_current());
    }

    #[test]
    fn layout_fake_viewer_requires_one_current_claim_and_reports_retained_output() {
        let admission = RestartAdmission::default();
        let gate = EffectGate::default();
        let opens = std::cell::Cell::new(0);
        let run = |current| {
            if claim_once(&gate, &admission, current) {
                opens.set(opens.get() + 1)
            }
        };
        run(false);
        assert_eq!(opens.get(), 0);
        run(true);
        run(true);
        assert_eq!(opens.get(), 1);
        admission.fence();
        assert!(!claim_once(&EffectGate::default(), &admission, true));
        let message = outcome_message(Ok(CreateAndOpenOutcome::Published {
            path: "preview.txt".into(),
            reason: PublishedReason::OpenFailed,
        }))
        .unwrap();
        assert!(message.contains("preview.txt"));
        assert!(outcome_message(Ok(CreateAndOpenOutcome::Opened("preview.txt".into()))).is_none());
    }
}
