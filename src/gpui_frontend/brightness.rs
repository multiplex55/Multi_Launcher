//! Attached Brightness controls backed by the shared monitor service.
//!
//! The RootWindow owns service creation, refresh and Set tickets, wakeups,
//! shutdown, and native effects. This presenter keeps the monitor snapshot it
//! displays, per-monitor Level drafts, and exact receipts for user intents.

use super::*;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::brightness_service::{
    BrightnessFailure, BrightnessFailureKind, BrightnessSetAcknowledgement, MonitorInventory,
    MonitorInventoryEntry, MonitorTarget, MonitorUnavailable, PhysicalMonitorIdentity,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use floating_workspace::{FloatingWindowKey, PointerKind};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::{
    commands::SystemCommand, plugin::Plugin, plugins::brightness::BrightnessPlugin,
};
use utility_mount::{MountOwner, MountReceipt};
mod runtime;
use runtime::Delivery;
pub(super) use runtime::Lifetime;

#[derive(Clone)]
pub(in crate::gpui_frontend) struct DashboardReceipt {
    pub(in crate::gpui_frontend) generation: u64,
    pub(in crate::gpui_frontend) targets: Vec<(super::dashboard::SlotIdentity, Arc<std::sync::atomic::AtomicBool>)>,
}
#[derive(Clone)]
pub(in crate::gpui_frontend) struct DashboardBatchReceipt {
    pub slot: super::dashboard::SlotIdentity,
    pub generation: u64,
    pub epoch: u64,
    pub revision: u64,
    pub lease: Arc<std::sync::atomic::AtomicBool>,
    pub authority: Arc<std::sync::atomic::AtomicBool>,
    pub inventory: Arc<MonitorInventory>,
    pub percent: u8,
    pub native_guard: Arc<dyn Fn() -> bool + Send + Sync>,
}
impl DashboardBatchReceipt {
    fn current(&self) -> bool {
        self.percent <= 100 && self.lease.load(std::sync::atomic::Ordering::Acquire)
            && self.authority.load(std::sync::atomic::Ordering::Acquire)
            && self.inventory.has_complete_unique_targets()
            && self.inventory.entries.iter().filter(|entry| entry.target.is_some()).all(|entry|
                entry.unavailable.is_none() && entry.native_range.is_some_and(|range| range.native_for_percent(self.percent).is_ok()))
    }
}
impl DashboardReceipt {
    fn current(&self) -> bool {
        self.targets.iter().any(|(_, lease)| lease.load(std::sync::atomic::Ordering::Acquire))
    }
}

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::Brightness;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 382.,
    height: 290.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 300.,
    height: 208.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::System(SystemCommand::BrightnessDialog))
                | Ok(Command::Query(QueryCommand::Set { .. }))
        )
        && search_providers::search_routed(
            [&BrightnessPlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "brightness" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "brightness" && current_row(query, &result.action, enabled, capabilities)
}

const BODY_ID: &str = "brightness-body";
const REFRESH_ID: &str = "brightness-refresh-monitors";
const CANCEL_ID: &str = "brightness-cancel";
const STATUS_ID: &str = "brightness-status";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BrightnessDraftState {
    pub(super) selected: Option<PhysicalMonitorIdentity>,
    pub(super) levels: HashMap<PhysicalMonitorIdentity, u8>,
}

impl BrightnessDraftState {
    fn acknowledge(&mut self, target: &MonitorTarget, draft_at_submit: u8, readback: u8) {
        if let Some(current) = self.levels.get_mut(&target.identity)
            && *current == draft_at_submit
        {
            *current = readback;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InventoryStamp {
    session: multi_launcher::brightness_service::BrightnessSessionId,
    generation: u64,
}

#[derive(Clone)]
pub(super) struct BrightnessActionReceipt {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
    pub(super) revision: u64,
    inventory: Option<InventoryStamp>,
}

impl BrightnessActionReceipt {
    pub(super) fn matches(&self, other: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&other.mount)
            && self.host == other.host
            && self.revision == other.revision
            && self.inventory == other.inventory
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BrightnessRefreshReason {
    Initial,
    User,
    AfterSet,
}

#[derive(Clone)]
pub(super) enum BrightnessPanelEvent {
    RefreshMonitors {
        receipt: BrightnessActionReceipt,
        reason: BrightnessRefreshReason,
    },
    SetLevel {
        receipt: BrightnessActionReceipt,
        target: MonitorTarget,
        percent: u8,
        draft_at_submit: u8,
    },
    Cancel {
        receipt: BrightnessActionReceipt,
    },
}

#[derive(Clone)]
enum PendingRequest {
    Refresh(BrightnessActionReceipt),
    Set {
        receipt: BrightnessActionReceipt,
        target: MonitorTarget,
        percent: u8,
        draft_at_submit: u8,
    },
}

#[derive(Clone)]
struct PendingCancel {
    revision_before_cancel: u64,
    request_before_cancel: Option<PendingRequest>,
    inventory_fresh_before_cancel: bool,
}

#[derive(Clone)]
struct SliderEdit {
    receipt: BrightnessActionReceipt,
    target: MonitorTarget,
}

struct RowControls {
    select_focus: FocusHandle,
    slider: Entity<SliderState>,
    slider_focus: FocusHandle,
    slider_edit: Rc<RefCell<Option<SliderEdit>>>,
    _slider_subscription: Subscription,
}

pub(super) struct BrightnessPanel {
    root: WeakEntity<RootWindow>,
    waiting: bool,
    draft_revision: u64,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    pub(super) focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    refresh_focus: FocusHandle,
    cancel_focus: FocusHandle,
    draft: BrightnessDraftState,
    inventory: Option<Arc<MonitorInventory>>,
    inventory_fresh: bool,
    pending: Option<PendingRequest>,
    cancel_pending: Option<PendingCancel>,
    revision: u64,
    message: Option<String>,
    retirement_notice: Option<String>,
    row_status: HashMap<PhysicalMonitorIdentity, String>,
    rows: HashMap<PhysicalMonitorIdentity, RowControls>,
}

impl EventEmitter<BrightnessPanelEvent> for BrightnessPanel {}

impl BrightnessPanel {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        mount: utility_mount::MountReceipt,
        draft: BrightnessDraftState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = window.window_handle().window_id();
        Self {
            root,
            waiting: false,
            draft_revision: 0,
            mount,
            host,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            refresh_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            draft,
            inventory: None,
            inventory_fresh: false,
            pending: None,
            cancel_pending: None,
            revision: 0,
            message: None,
            retirement_notice: None,
            row_status: HashMap::new(),
            rows: HashMap::new(),
        }
    }

    pub(super) fn ticket(&self) -> BrightnessActionReceipt {
        BrightnessActionReceipt {
            mount: self.mount.clone(),
            host: self.host,
            revision: self.revision,
            inventory: self.inventory.as_ref().map(|inventory| InventoryStamp {
                session: inventory.session,
                generation: inventory.generation,
            }),
        }
    }

    pub(super) fn accepts(&self, receipt: &BrightnessActionReceipt) -> bool {
        self.ticket().matches(receipt)
    }

    pub(super) fn mount(&self) -> Option<floating_workspace::MountIdentity> {
        self.mount
            .is_current()
            .then(|| floating_workspace::MountIdentity {
                generation: self.mount.generation(),
                session_epoch: self.mount.owner_identity(),
            })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx)
                || self.resize_focus.is_focused(window)
                || self.refresh_focus.is_focused(window)
                || self.cancel_focus.is_focused(window)
                || self.rows.values().any(|row| {
                    row.select_focus.is_focused(window) || row.slider_focus.is_focused(window)
                }))
    }

    pub(super) fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
        {
            self.refresh_focus.focus(window, cx);
        }
    }

    /// RootWindow supplies service results only for the exact current request
    /// receipt. Discovery is never started or polled from this presenter.
    pub(super) fn apply_refresh(
        &mut self,
        receipt: &BrightnessActionReceipt,
        result: Result<MonitorInventory, BrightnessFailure>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt)
            || !matches!(self.pending.as_ref(), Some(PendingRequest::Refresh(pending)) if pending.matches(receipt))
        {
            return false;
        }

        self.pending = None;
        match result {
            Ok(inventory) => {
                let selected_removed = self.accept_inventory(inventory);
                self.message = if selected_removed {
                    Some("The selected monitor is no longer available; choose another row.".into())
                } else if self
                    .inventory
                    .as_ref()
                    .is_some_and(|inventory| inventory.entries.is_empty())
                {
                    Some("No physical monitors were found.".into())
                } else if self.inventory_fresh {
                    None
                } else {
                    Some(
                        "Monitor identities are incomplete; Set is disabled until a complete refresh."
                            .into(),
                    )
                };
            }
            Err(failure) => {
                self.inventory_fresh = false;
                self.message = Some(failure_message(&failure));
            }
        }
        self.advance_revision();
        cx.notify();
        true
    }

    /// The host may deliver an acknowledgement only while both the Set
    /// receipt and its exact target remain current. On success this presenter
    /// requests the stock follow-up readback refresh through the host.
    pub(super) fn apply_set(
        &mut self,
        receipt: &BrightnessActionReceipt,
        result: Result<BrightnessSetAcknowledgement, BrightnessFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt) {
            return false;
        }
        let Some(PendingRequest::Set {
            receipt: pending_receipt,
            target,
            percent,
            draft_at_submit,
        }) = self.pending.clone()
        else {
            return false;
        };
        if !pending_receipt.matches(receipt) {
            return false;
        }

        self.pending = None;
        match result {
            Ok(acknowledgement) => {
                let target_is_current = self.inventory.as_ref().is_some_and(|inventory| {
                    self.inventory_fresh
                        && inventory.session == target.session
                        && inventory.generation == target.generation
                        && inventory.target(target.id) == Some(&target)
                        && acknowledgement.target == target
                        && acknowledgement.requested_percent == percent
                });
                if !target_is_current {
                    self.message = Some(
                        "The monitor list changed before the Set result was accepted; refresh before another Set."
                            .into(),
                    );
                    self.inventory_fresh = false;
                    self.advance_revision();
                    cx.notify();
                    return true;
                }
                self.draft
                    .acknowledge(&target, draft_at_submit, acknowledgement.readback_percent);
                self.row_status.insert(
                    target.identity,
                    format!(
                        "Applied {}; monitor reports {}%.",
                        percent, acknowledgement.readback_percent
                    ),
                );
                self.message = Some("Set confirmed; checking the monitor readback…".into());
                self.advance_revision();
                self.request_refresh(BrightnessRefreshReason::AfterSet, window, cx);
            }
            Err(failure) => {
                self.inventory_fresh = false;
                let message = if failure.set_disposition
                    == Some(multi_launcher::brightness_service::BrightnessSetDisposition::Unknown)
                {
                    unknown_set_failure_message(&failure)
                } else {
                    failure_message(&failure)
                };
                self.row_status.insert(target.identity, message);
                self.advance_revision();
                cx.notify();
            }
        }
        true
    }

    /// Clear a request when the host rejects its intent before asking the
    /// shared service to do work.
    pub(super) fn reject(
        &mut self,
        receipt: &BrightnessActionReceipt,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt) {
            return false;
        }
        if let Some(cancel) = self.cancel_pending.take() {
            self.pending = cancel.request_before_cancel;
            self.revision = cancel.revision_before_cancel;
            self.inventory_fresh = cancel.inventory_fresh_before_cancel;
            self.message = Some(message.into());
            cx.notify();
            return true;
        }
        if let Some(PendingRequest::Set { target, .. }) = self.pending.take() {
            self.row_status.remove(&target.identity);
        }
        self.inventory_fresh = false;
        self.message = Some(message.into());
        self.advance_revision();
        cx.notify();
        true
    }

    pub(super) fn set_retirement_notice(
        &mut self,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.retirement_notice = message;
        cx.notify();
    }

    /// Called once by the host after attaching and subscribing the first mount.
    /// The host still owns the actual asynchronous service request.
    pub(super) fn request_initial_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_refresh(BrightnessRefreshReason::Initial, window, cx);
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.brightness
                    .view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && self
                        .mount()
                        .is_some_and(|id| root.floating_workspace.is_mounted(KEY, id))
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && !root.restart_admission.is_fenced()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn can_edit(&self) -> bool {
        !self.waiting
            && self.cancel_pending.is_none()
            && self.inventory_is_settable()
            && !matches!(self.pending, Some(PendingRequest::Refresh(_)))
    }

    fn is_busy(&self) -> bool {
        self.waiting || self.pending.is_some() || self.cancel_pending.is_some()
    }

    fn inventory_is_settable(&self) -> bool {
        self.inventory_fresh
            && self
                .inventory
                .as_ref()
                .is_some_and(|inventory| inventory.topology_complete)
    }

    fn advance_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn accept_inventory(&mut self, inventory: MonitorInventory) -> bool {
        let previous_selected = self.draft.selected.clone();
        let inventory = Arc::new(inventory);
        self.draft.selected = if let Some(previous_selected) = previous_selected.as_ref() {
            inventory
                .entries
                .iter()
                .find(|entry| {
                    entry.identity.as_ref() == Some(previous_selected)
                        && entry.target.is_some()
                        && entry.native_range.is_some()
                })
                .and_then(|entry| entry.identity.clone())
        } else {
            inventory
                .entries
                .iter()
                .find(|entry| entry.target.is_some() && entry.native_range.is_some())
                .and_then(|entry| entry.identity.clone())
        };
        let selected_removed = previous_selected.is_some() && self.draft.selected.is_none();
        for entry in &inventory.entries {
            if let Some(identity) = entry.identity.as_ref()
                && let Some(percent) = entry.percent
            {
                self.draft.levels.entry(identity.clone()).or_insert(percent);
            }
        }
        self.draft.levels.retain(|identity, _| {
            inventory
                .entries
                .iter()
                .any(|entry| entry.identity.as_ref() == Some(identity))
        });
        // A queued Change from an old snapshot must keep its original slider
        // entity. Clearing controls makes the callback's entity-identity check
        // reject it after this inventory is rendered.
        self.rows.clear();
        self.row_status.clear();
        self.inventory_fresh = inventory.topology_complete;
        self.inventory = Some(inventory);
        selected_removed
    }

    fn can_set_target(&self, target: &MonitorTarget) -> bool {
        self.cancel_pending.is_none()
            && self.pending.is_none()
            && self.inventory_is_settable()
            && self.inventory.as_ref().is_some_and(|inventory| {
                inventory.session == target.session
                    && inventory.generation == target.generation
                    && inventory.topology_complete
                    && inventory.target(target.id) == Some(target)
                    && inventory.entries.iter().any(|entry| {
                        entry.target.as_ref() == Some(target) && entry.native_range.is_some()
                    })
            })
    }

    fn target_for_identity(&self, identity: &PhysicalMonitorIdentity) -> Option<MonitorTarget> {
        self.inventory.as_ref()?.entries.iter().find_map(|entry| {
            (entry.identity.as_ref() == Some(identity) && entry.native_range.is_some())
                .then(|| entry.target.clone())
                .flatten()
        })
    }

    fn select(
        &mut self,
        receipt: &BrightnessActionReceipt,
        identity: &PhysicalMonitorIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt)
            || !self.current(window, cx)
            || self.is_busy()
            || self.target_for_identity(identity).is_none()
        {
            return;
        }
        if self.draft.selected.as_ref() != Some(identity) {
            self.draft.selected = Some(identity.clone());
            self.message = None;
            self.advance_revision();
            cx.notify();
        }
    }

    fn edit_level(
        &mut self,
        receipt: &BrightnessActionReceipt,
        identity: &PhysicalMonitorIdentity,
        target: &MonitorTarget,
        percent: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt)
            || !self.current(window, cx)
            || !self.can_edit()
            || self.target_for_identity(identity).as_ref() != Some(target)
        {
            return;
        }
        self.draft.levels.insert(identity.clone(), percent.min(100));
        self.draft_revision = self.draft_revision.wrapping_add(1);
        cx.notify();
    }

    fn request_refresh(
        &mut self,
        reason: BrightnessRefreshReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mount.is_current()
            || self.host != window.window_handle().window_id()
            || self.is_busy()
            || (reason == BrightnessRefreshReason::User && !self.current(window, cx))
        {
            return;
        }
        self.advance_revision();
        self.inventory_fresh = false;
        if reason != BrightnessRefreshReason::AfterSet {
            self.message = Some("Checking connected monitors…".into());
        }
        let receipt = self.ticket();
        self.pending = Some(PendingRequest::Refresh(receipt.clone()));
        cx.emit(BrightnessPanelEvent::RefreshMonitors { receipt, reason });
        cx.notify();
    }

    fn request_set(
        &mut self,
        receipt: &BrightnessActionReceipt,
        identity: &PhysicalMonitorIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt) || !self.current(window, cx) || self.is_busy() {
            return;
        }
        let Some(target) = self.target_for_identity(identity) else {
            return;
        };
        if !self.can_set_target(&target) {
            self.message = Some("Refresh monitor information before setting a level.".into());
            cx.notify();
            return;
        }
        let percent = self
            .draft
            .levels
            .get(identity)
            .copied()
            .or_else(|| {
                self.inventory
                    .as_ref()?
                    .entries
                    .iter()
                    .find(|entry| entry.identity.as_ref() == Some(identity))
                    .and_then(|entry| entry.percent)
            })
            .unwrap_or(0)
            .min(100);
        self.advance_revision();
        let receipt = self.ticket();
        self.pending = Some(PendingRequest::Set {
            receipt: receipt.clone(),
            target: target.clone(),
            percent,
            draft_at_submit: percent,
        });
        self.row_status
            .insert(target.identity.clone(), format!("Setting to {percent}%…"));
        self.message = None;
        cx.emit(BrightnessPanelEvent::SetLevel {
            receipt,
            target,
            percent,
            draft_at_submit: percent,
        });
        cx.notify();
    }

    fn request_cancel(
        &mut self,
        receipt: &BrightnessActionReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt) || !self.current(window, cx) || self.cancel_pending.is_some() {
            return;
        }
        let rollback = PendingCancel {
            revision_before_cancel: self.revision,
            request_before_cancel: self.pending.clone(),
            inventory_fresh_before_cancel: self.inventory_fresh,
        };
        self.advance_revision();
        let receipt = self.ticket();
        self.cancel_pending = Some(rollback);
        // The host may refuse Cancel before retirement. Keep the exact
        // in-flight request and its prior revision for that rollback.
        cx.emit(BrightnessPanelEvent::Cancel { receipt });
        cx.notify();
    }

    fn row_controls(
        &mut self,
        identity: &PhysicalMonitorIdentity,
        current_percent: u8,
        target: MonitorTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut RowControls {
        let receipt = self.ticket();
        let identity_for_event = identity.clone();
        let row = self.rows.entry(identity.clone()).or_insert_with(|| {
            let interaction = Rc::new(RefCell::new(None::<SliderEdit>));
            let interaction_for_event = interaction.clone();
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(0.0)
                    .max(100.0)
                    .step(1.0)
                    .default_value(f32::from(current_percent))
            });
            let subscription = cx.subscribe_in(
                &slider,
                window,
                move |view, state, event: &SliderEvent, window, cx| {
                    let SliderEvent::Change(SliderValue::Single(value)) = event else {
                        return;
                    };
                    let Some(edit) = interaction_for_event.borrow().clone() else {
                        return;
                    };
                    if !value.is_finite()
                        || !view.accepts(&edit.receipt)
                        || !view.current(window, cx)
                        || !view.can_edit()
                        || view.target_for_identity(&identity_for_event).as_ref()
                            != Some(&edit.target)
                        || view
                            .rows
                            .get(&identity_for_event)
                            .is_none_or(|controls| controls.slider != *state)
                    {
                        return;
                    }
                    let percent = value.round().clamp(0.0, 100.0) as u8;
                    view.edit_level(
                        &edit.receipt,
                        &identity_for_event,
                        &edit.target,
                        percent,
                        window,
                        cx,
                    );
                },
            );
            RowControls {
                select_focus: cx.focus_handle().tab_stop(true),
                slider,
                slider_focus: cx.focus_handle().tab_stop(true),
                slider_edit: interaction,
                _slider_subscription: subscription,
            }
        });
        let value = self
            .draft
            .levels
            .get(identity)
            .copied()
            .unwrap_or(current_percent);
        if row.slider.read(cx).value().end() != f32::from(value) {
            row.slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(value), window, cx);
            });
        }
        *row.slider_edit.borrow_mut() = Some(SliderEdit { receipt, target });
        row
    }
}

impl Render for BrightnessPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }

        let busy = self.is_busy();
        let receipt = self.ticket();
        let refresh_receipt = receipt.clone();
        let refresh_button = Button::new(REFRESH_ID)
            .label("Refresh monitors")
            .small()
            .compact()
            .tab_stop(true)
            .track_focus(&self.refresh_focus)
            .disabled(busy)
            .on_click(cx.listener(move |panel, _, window, cx| {
                if panel.accepts(&refresh_receipt) {
                    panel.request_refresh(BrightnessRefreshReason::User, window, cx);
                }
            }));

        let cancel_receipt = receipt.clone();
        let cancel_button = Button::new(CANCEL_ID)
            .label("Cancel")
            .small()
            .compact()
            .tab_stop(true)
            .track_focus(&self.cancel_focus)
            .disabled(self.cancel_pending.is_some())
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.request_cancel(&cancel_receipt, window, cx);
            }));

        let mut body = div()
            .id(BODY_ID)
            .role(Role::Group)
            .aria_label("Brightness controls")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_2()
            .overflow_y_scroll()
            .child(
                div()
                    .id("brightness-toolbar")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(refresh_button)
                    .when(busy, |row| {
                        row.child(Label::new("Working…").id("brightness-pending"))
                    })
                    .child(cancel_button),
            );

        if let Some(message) = self.message.as_ref() {
            body = body.child(Label::new(message.clone()).id(STATUS_ID));
        }
        if let Some(notice) = self.retirement_notice.as_ref() {
            body = body.child(
                Label::new(notice.clone())
                    .id("brightness-retirement-notice")
                    .text_color(cx.theme().warning),
            );
        }

        let Some(inventory) = self.inventory.clone() else {
            return body
                .child(Label::new(
                    "Monitor levels are not available until discovery completes.",
                ))
                .into_any_element();
        };
        if inventory.entries.is_empty() {
            return body
                .child(Label::new("No physical monitors were found."))
                .into_any_element();
        }

        let mut duplicate_names = HashMap::<&str, usize>::new();
        for entry in &inventory.entries {
            *duplicate_names
                .entry(entry.display_name.as_str())
                .or_default() += 1;
        }

        for (row_index, entry) in inventory.entries.iter().enumerate() {
            let display = display_name(entry, &duplicate_names);
            let row_id = format!("brightness-monitor-{}-{row_index}", inventory.generation);
            let identity = entry.identity.clone();
            let selected = identity
                .as_ref()
                .is_some_and(|identity| self.draft.selected.as_ref() == Some(identity));
            let selection = if let (Some(identity), Some(target), Some(_range)) =
                (identity.as_ref(), entry.target.as_ref(), entry.native_range)
            {
                let select_receipt = self.ticket();
                let select_identity = identity.clone();
                let select_focus = self
                    .row_controls(
                        identity,
                        entry.percent.unwrap_or(0),
                        target.clone(),
                        window,
                        cx,
                    )
                    .select_focus
                    .clone();
                Some(
                    Button::new(SharedString::from(format!("{row_id}-select")))
                        .label(display.clone())
                        .small()
                        .tab_stop(true)
                        .track_focus(&select_focus)
                        .selected(selected)
                        .disabled(busy)
                        .on_click(cx.listener(move |panel, _, window, cx| {
                            panel.select(&select_receipt, &select_identity, window, cx);
                        })),
                )
            } else {
                None
            };

            let mut row = div()
                .id(SharedString::from(row_id.clone()))
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(4.0));
            if let Some(selection) = selection {
                row = row.child(selection);
            } else {
                row = row.child(Label::new(display.clone()));
            }

            row = row.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new(match entry.percent {
                        Some(percent) => format!("Current: {percent}%"),
                        None => "Current level unavailable".into(),
                    }))
                    .when(!inventory.topology_complete, |row| {
                        row.child(Label::new(
                            "Set disabled: monitor identities are incomplete.",
                        ))
                    }),
            );

            if let (Some(identity), Some(target), Some(_range)) =
                (identity.as_ref(), entry.target.as_ref(), entry.native_range)
            {
                let value = self
                    .draft
                    .levels
                    .get(identity)
                    .copied()
                    .or(entry.percent)
                    .unwrap_or(0);
                let slider_enabled = self.can_edit();
                let target = target.clone();
                let slider_receipt = self.ticket();
                let row_controls = self.row_controls(
                    identity,
                    entry.percent.unwrap_or(value),
                    target.clone(),
                    window,
                    cx,
                );
                let slider = render_slider(
                    &row_controls.slider,
                    &row_controls.slider_focus,
                    "Level",
                    slider_enabled,
                    cx,
                );
                let set_receipt = slider_receipt.clone();
                let set_identity = identity.clone();
                let draft_revision = self.draft_revision;
                let set_enabled = !busy && self.can_set_target(&target);
                row = row.child(
                    div()
                        .id(SharedString::from(format!("{row_id}-level")))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(slider)
                        .child(Label::new(format!("{value}%")))
                        .child(Label::new("Level"))
                        .child(
                            Button::new(SharedString::from(format!("{row_id}-set")))
                                .label("Set")
                                .small()
                                .compact()
                                .tab_stop(true)
                                .disabled(!set_enabled)
                                .on_click(cx.listener(move |panel, _, window, cx| {
                                    if panel.draft_revision == draft_revision {
                                        panel.request_set(&set_receipt, &set_identity, window, cx);
                                    }
                                })),
                        ),
                );
            } else if let Some(reason) = entry.unavailable.as_ref() {
                row = row.child(Label::new(unavailable_message(reason)));
            } else {
                row = row.child(Label::new("No controllable level is available."));
            }

            if let Some(identity) = identity.as_ref()
                && let Some(status) = self.row_status.get(identity)
            {
                row = row.child(
                    Label::new(status.clone()).id(SharedString::from(format!("{row_id}-status"))),
                );
            }
            body = body.child(row);
        }

        body.into_any_element()
    }
}

fn render_slider(
    state: &Entity<SliderState>,
    focus: &FocusHandle,
    name: &str,
    enabled: bool,
    cx: &mut Context<BrightnessPanel>,
) -> AnyElement {
    let progress = gpui::relative(state.read(cx).percentage().end);
    let palette = appearance::current(cx).palette;
    let fill = appearance::to_hsla(palette.control_fill);
    let hover_fill = appearance::to_hsla(palette.control_hover_fill);
    let outline = appearance::to_hsla(palette.primary_text);
    Slider::new(state)
        .track_focus(focus)
        .accessibility_label(format!("{name} slider"))
        .disabled(!enabled)
        .w(px(125.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .child(
            SliderTrack::new(state)
                .disabled(!enabled)
                .w_full()
                .h(px(24.0))
                .flex()
                .items_center()
                .child(
                    SliderIndicator::new(state)
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .bg(fill)
                        .rounded(px(4.0))
                        .child(
                            SliderThumb::new(state)
                                .absolute()
                                .left(progress)
                                .top(px(-7.0))
                                .ml(px(-8.0))
                                .w(px(16.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(outline)
                                .bg(fill)
                                .hover(move |style| style.bg(hover_fill)),
                        ),
                ),
        )
        .into_any_element()
}

fn display_name(entry: &MonitorInventoryEntry, duplicate_names: &HashMap<&str, usize>) -> String {
    if duplicate_names
        .get(entry.display_name.as_str())
        .is_some_and(|count| *count > 1)
        && let Some(identity) = entry.identity.as_ref()
    {
        format!(
            "{} · Display {} · Monitor {}",
            entry.display_name,
            identity.logical_index.saturating_add(1),
            identity.physical_index.saturating_add(1)
        )
    } else {
        entry.display_name.clone()
    }
}

pub(super) struct Host {
    owner: MountOwner,
    lifetime: Lifetime,
    driver: Option<gpui::Task<()>>,
    subscription: Option<Subscription>,
    pub(super) view: Option<Entity<BrightnessPanel>>,
    notice: Option<String>,
    dashboard_active: bool,
    queued_pane: Option<QueuedPaneRefresh>,
    inventory_cache: Option<(std::time::Instant, MonitorInventory)>,
    authoritative_inventory: Option<MonitorInventory>,
    batch_guard: Option<Subscription>,
    batch_authority: Option<Arc<std::sync::atomic::AtomicBool>>,
    batch_notice: Option<String>,
}

struct QueuedPaneRefresh {
    receipt: BrightnessActionReceipt,
    focus: FocusHandle,
    current: Arc<std::sync::atomic::AtomicBool>,
    _guard: Subscription,
    permit: EffectPermit,
}

impl Host {
    pub(super) fn new(lifetime: Lifetime) -> Self {
        Self {
            owner: MountOwner::default(),
            lifetime,
            driver: None,
            subscription: None,
            view: None,
            notice: None,
            dashboard_active: false,
            queued_pane: None,
            inventory_cache: None,
            authoritative_inventory: None,
            batch_guard: None,
            batch_authority: None,
            batch_notice: None,
        }
    }
    pub(super) fn active(&self) -> bool {
        self.lifetime.active()
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
        self.subscription = None;
        self.view = None;
        self.dashboard_active = false;
        self.queued_pane = None;
        self.inventory_cache = None;
        self.authoritative_inventory = None;
        self.revoke_batch();
        self.lifetime.request_shutdown();
    }
    fn retire_pane(&mut self) {
        self.owner.retire();
        self.lifetime.cancel_pane();
        self.subscription = None;
        self.view = None;
        self.queued_pane = None;
        if !self.dashboard_active { self.lifetime.request_shutdown(); }
    }
    pub(in crate::gpui_frontend) fn set_dashboard_active(&mut self, active: bool) {
        if !active { self.revoke_batch(); }
        if self.dashboard_active && !active { self.lifetime.cancel_dashboard(); }
        self.dashboard_active = active;
        if !active && self.view.is_none() { self.lifetime.request_shutdown(); }
    }
    pub(in crate::gpui_frontend) fn dashboard_start(&self) { self.lifetime.start(); }
    pub(in crate::gpui_frontend) fn dashboard_refresh(&mut self, request: DashboardReceipt, permit: EffectPermit) -> Result<(), String> {
        self.invalidate_inventory();
        self.lifetime.submit_dashboard(request, permit)
    }
    pub(in crate::gpui_frontend) fn dashboard_idle(&self) -> bool { self.queued_pane.is_none() && self.lifetime.idle() }
    pub(in crate::gpui_frontend) fn revoke_batch(&mut self) {
        if let Some(authority) = &self.batch_authority {
            authority.store(false, std::sync::atomic::Ordering::Release);
            self.lifetime.cancel_dashboard();
        }
    }
    pub(in crate::gpui_frontend) fn start_batch(&mut self, receipt: DashboardBatchReceipt, guard: Subscription, permit: EffectPermit) -> Result<(), String> {
        self.inventory_cache = None;
        if !self.inventory_is_authoritative(&receipt.inventory) { return Err("The monitor inventory changed. Refresh before setting brightness.".into()); }
        let authority = receipt.authority.clone();
        self.lifetime.submit_batch(receipt, permit)?;
        self.batch_authority = Some(authority);
        self.batch_guard = Some(guard);
        self.batch_notice = None;
        Ok(())
    }
    pub(in crate::gpui_frontend) fn batch_notice(&self) -> Option<&str> { self.batch_notice.as_deref() }
    pub(in crate::gpui_frontend) fn inventory_is_authoritative(&self, inventory: &MonitorInventory) -> bool {
        self.authoritative_inventory.as_ref() == Some(inventory)
    }
    fn invalidate_inventory(&mut self) {
        self.inventory_cache = None;
        self.authoritative_inventory = None;
    }
    pub(in crate::gpui_frontend) fn recent_inventory(&self) -> Option<MonitorInventory> {
        self.inventory_cache.as_ref().filter(|(at, _)| self.dashboard_idle() && at.elapsed() < Duration::from_secs(1))
            .map(|(_, inventory)| inventory.clone())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.lifetime.request_shutdown();
        self.lifetime.wake.close();
    }
}

impl PendingRequest {
    fn queueable_refresh(&self) -> Option<BrightnessActionReceipt> {
        match self {
            Self::Refresh(receipt) if receipt.mount.is_current() => Some(receipt.clone()),
            _ => None,
        }
    }
    fn is_current(&self) -> bool {
        self.receipt().mount.is_current()
            && match self {
                Self::Refresh(_) => true,
                Self::Set {
                    receipt,
                    target,
                    percent,
                    draft_at_submit,
                } => {
                    *percent <= 100
                        && *draft_at_submit == *percent
                        && receipt.inventory
                            == Some(InventoryStamp {
                                session: target.session,
                                generation: target.generation,
                            })
                }
            }
    }
    fn receipt(&self) -> &BrightnessActionReceipt {
        match self {
            Self::Refresh(receipt) | Self::Set { receipt, .. } => receipt,
        }
    }
    fn matches_event(&self, event: &BrightnessPanelEvent) -> bool {
        match (self, event) {
            (Self::Refresh(saved), BrightnessPanelEvent::RefreshMonitors { receipt, .. }) => {
                saved.matches(receipt)
            }
            (
                Self::Set {
                    receipt: saved,
                    target: expected,
                    percent: level,
                    draft_at_submit: draft,
                },
                BrightnessPanelEvent::SetLevel {
                    receipt,
                    target,
                    percent,
                    draft_at_submit,
                },
            ) => {
                saved.matches(receipt)
                    && target == expected
                    && level == percent
                    && draft == draft_at_submit
                    && self.is_current()
            }
            _ => false,
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn ensure_brightness_driver(&mut self, cx: &mut Context<Self>) {
        if self.brightness.driver.is_some() {
            return;
        }
        let Some(host) = self.root_window else {
            return;
        };
        let lifetime = self.brightness.lifetime.clone();
        self.brightness.driver = Some(cx.spawn(async move |root, cx| {
            while lifetime.wake.wait().await {
                let delivery = lifetime.poll();
                match delivery {
                    Delivery::Waiting => continue,
                    Delivery::JoinAgain => {
                        // The terminal callback runs just before the thread
                        // returns. Only this join race needs a short retry.
                        cx.background_executor()
                            .timer(Duration::from_millis(1))
                            .await;
                        lifetime.wake.notify();
                    }
                    result => {
                        let Some(root) = root.upgrade() else { break };
                        let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.accept_brightness(result, window, cx);
                            root.resume_queued_brightness(window, cx);
                            root.dashboard_tick(cx);
                        });
                    }
                }
            }
        }));
    }

    fn start_brightness_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.brightness.view.as_ref() else {
            return;
        };
        if self.restart_admission.is_fenced()
            || !view
                .read(cx)
                .mount()
                .is_some_and(|id| self.floating_workspace.is_mounted(KEY, id))
        {
            return;
        }
        let ready = self.brightness.lifetime.start() || self.brightness.lifetime.ready();
        let notice = self.brightness.notice.take();
        view.update(cx, |panel, cx| {
            panel.waiting = !ready;
            panel.set_retirement_notice(notice, cx);
            if ready {
                panel.request_initial_refresh(window, cx);
            } else {
                panel.message =
                    Some("Waiting for the previous monitor session to finish cleanup.".into());
            }
        });
    }

    fn brightness_event(
        &mut self,
        view: &Entity<BrightnessPanel>,
        event: &BrightnessPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receipt = match event {
            BrightnessPanelEvent::Cancel { receipt }
            | BrightnessPanelEvent::RefreshMonitors { receipt, .. }
            | BrightnessPanelEvent::SetLevel { receipt, .. } => receipt,
        };
        let panel = view.read(cx);
        if self.brightness.view.as_ref() != Some(view) || !panel.accepts(receipt) {
            return;
        }
        let user = !matches!(
            event,
            BrightnessPanelEvent::RefreshMonitors {
                reason: BrightnessRefreshReason::Initial | BrightnessRefreshReason::AfterSet,
                ..
            }
        );
        let valid = receipt.host == window.window_handle().window_id()
            && self
                .root_window
                .is_some_and(|host| host.window_id() == receipt.host)
            && panel
                .mount()
                .is_some_and(|id| self.floating_workspace.is_mounted(KEY, id))
            && (!user
                || (self.floating_workspace.focused_window() == Some(KEY)
                    && self.floating_workspace_host_is_current()
                    && panel.owns_focus(window, cx)
                    && window.is_window_active()
                    && !window.has_active_prompt()
                    && !window.has_active_dialog(cx)
                    && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)));
        let panel = view.read(cx);
        if matches!(event, BrightnessPanelEvent::Cancel { .. }) {
            if !(valid
                && panel.cancel_pending.is_some()
                && self.close_brightness(&receipt.mount, window, cx))
            {
                view.update(cx, |panel, cx| {
                    panel.reject(receipt, "Activate Brightness and try again.", cx)
                });
            }
            return;
        }
        let request = panel
            .pending
            .clone()
            .filter(|pending| pending.matches_event(event));
        let allowed = valid
            && self
                .enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains("brightness"))
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "brightness")
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "brightness",
            );
        let result = if allowed
            && let Some(request) = request
            && let Some(permit) = self.restart_admission.admit()
        {
            self.brightness.invalidate_inventory();
            if self.brightness.lifetime.idle() {
                self.brightness.lifetime.submit(request, permit)
            } else if self.brightness.lifetime.ready() && self.brightness.queued_pane.is_none()
                && let Some(refresh_receipt) = request.queueable_refresh()
                && let Some(focus) = window.focused(cx)
                && window.is_window_active() && panel.owns_focus(window, cx)
                && self.floating_workspace.focused_window() == Some(KEY)
                && self.floating_workspace_host_is_current()
                && !window.has_active_prompt() && !window.has_active_dialog(cx)
                && self.external_owner_is_current(Some(&focus), window, cx)
            {
                let current = Arc::new(std::sync::atomic::AtomicBool::new(true));
                let blur = current.clone();
                let inactive = current.clone();
                let guard = Subscription::join(
                    cx.on_blur(&focus, window, move |_, _, _| blur.store(false, std::sync::atomic::Ordering::Release)),
                    cx.observe_window_activation(window, move |_, window, _| {
                        if !window.is_window_active() { inactive.store(false, std::sync::atomic::Ordering::Release); }
                    }),
                );
                self.brightness.queued_pane = Some(QueuedPaneRefresh {
                    receipt: refresh_receipt, focus, current, _guard: guard, permit,
                });
                Ok(())
            } else { Err("The monitor service is busy. Refresh and try again.".into()) }
        } else {
            Err(
                "The monitor request is no longer available. Refresh monitors and try again."
                    .to_owned(),
            )
        };
        if let Err(message) = result {
            view.update(cx, |panel, cx| panel.reject(receipt, message, cx));
        }
    }

    fn resume_queued_brightness(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.brightness.lifetime.idle() { return; }
        if let Some(QueuedPaneRefresh { receipt, focus, current: lease, _guard, permit }) = self.brightness.queued_pane.take() {
            let Some(view) = self.brightness.view.clone() else { return; };
            let panel = view.read(cx);
            let current = lease.load(std::sync::atomic::Ordering::Acquire) && panel.accepts(&receipt)
                && matches!(panel.pending.as_ref(), Some(PendingRequest::Refresh(saved)) if saved.matches(&receipt))
                && receipt.host == window.window_handle().window_id()
                && self.root_window.is_some_and(|host| host.window_id() == receipt.host)
                && panel.mount().is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
                && self.floating_workspace.focused_window() == Some(KEY)
                && self.floating_workspace_host_is_current()
                && window.is_window_active() && focus.is_focused(window) && panel.owns_focus(window, cx)
                && !window.has_active_prompt() && !window.has_active_dialog(cx)
                && self.external_owner_is_current(Some(&focus), window, cx)
                && !self.restart_admission.is_fenced()
                && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("brightness"))
                && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "brightness")
                && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "brightness");
            if !current {
                view.update(cx, |panel, cx| { panel.reject(&receipt, "The queued refresh is no longer current. Refresh monitors again.", cx); });
                return;
            }
            self.brightness.invalidate_inventory();
            if let Err(error) = self.brightness.lifetime.submit(PendingRequest::Refresh(receipt.clone()), permit) {
                view.update(cx, |panel, cx| { panel.reject(&receipt, error, cx); });
            }
        }
    }

    fn accept_brightness(
        &mut self,
        delivery: Delivery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use multi_launcher::brightness_service::BrightnessCompletion;
        match &delivery {
            Delivery::Completed(_, BrightnessCompletion::Refreshed(Ok(inventory)), _)
            | Delivery::DashboardCompleted(_, BrightnessCompletion::Refreshed(Ok(inventory)), _) => {
                self.brightness.inventory_cache = Some((std::time::Instant::now(), inventory.clone()));
                self.brightness.authoritative_inventory = Some(inventory.clone());
            }
            Delivery::Completed(_, _, _) | Delivery::DashboardCompleted(_, _, _) | Delivery::Retired(_) => {
                self.brightness.invalidate_inventory();
            }
            _ => {}
        }
        match delivery {
            Delivery::BatchContinue => {
                self.brightness.authoritative_inventory = self.brightness.lifetime.batch_inventory();
                let allowed = self.brightness.lifetime.batch_receipt().is_some_and(|receipt|
                    self.dashboard_brightness_batch_current(&receipt, window, cx));
                let next = self.brightness.lifetime.advance_batch(allowed);
                if !matches!(next, Delivery::Waiting) { self.accept_brightness(next, window, cx); }
            }
            Delivery::BatchCompleted(report, _permit) => {
                self.brightness.batch_authority = None;
                self.brightness.batch_guard = None;
                self.brightness.inventory_cache = None;
                self.brightness.authoritative_inventory = report.inventory.clone();
                let detail = report.message.as_deref().unwrap_or("Brightness change completed.");
                let notice = format!("{detail} {} completed, {} unknown, {} unattempted.",
                    report.completed, report.unknown, report.unattempted);
                tracing::info!(%notice, slot = ?report.receipt.slot, "Dashboard brightness batch settled");
                self.brightness.batch_notice = Some(notice);
                if let Some(view) = &self.brightness.view {
                    view.update(cx, |panel, cx| {
                        panel.inventory_fresh = false;
                        if !panel.is_busy() { panel.advance_revision(); }
                        cx.notify();
                    });
                }
                self.retire_dashboard_brightness_bases();
                cx.notify();
            }
            Delivery::DashboardCompleted(receipt, result, _permit) => {
                // Refresh advances the service generation. Rebind an idle pane
                // to the same inventory so its old targets cannot be reused.
                if let multi_launcher::brightness_service::BrightnessCompletion::Refreshed(Ok(inventory)) = &result
                    && let Some(view) = &self.brightness.view
                    && !view.read(cx).is_busy()
                {
                    view.update(cx, |panel, cx| {
                        panel.accept_inventory(inventory.clone());
                        panel.advance_revision();
                        cx.notify();
                    });
                }
                self.accept_dashboard_brightness(receipt, result, cx);
            }
            Delivery::Retired(notice) => {
                if let Some(notice) = notice {
                    tracing::warn!(%notice,"Brightness session cleanup");
                    if notice.starts_with("Brightness change retired.") {
                        self.brightness.batch_notice = Some(notice);
                        self.brightness.batch_authority = None;
                        self.brightness.batch_guard = None;
                        self.brightness.invalidate_inventory();
                        self.retire_dashboard_brightness_bases();
                    } else {
                        self.brightness.notice = Some(notice);
                    }
                }
                self.start_brightness_session(window, cx);
            }
            Delivery::Completed(request, result, _permit) => {
                let Some(view) = &self.brightness.view else {
                    return;
                };
                let receipt = request.receipt();
                if !view.read(cx).accepts(receipt)
                    || receipt.host != window.window_handle().window_id()
                    || !view
                        .read(cx)
                        .mount()
                        .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
                {
                    return;
                }
                view.update(cx, |panel, cx| match (&request, result) {
                    (PendingRequest::Refresh(_), BrightnessCompletion::Refreshed(result)) => {
                        panel.apply_refresh(receipt, result, cx)
                    }
                    (PendingRequest::Set { .. }, BrightnessCompletion::Set(result)) => {
                        panel.apply_set(receipt, result, window, cx)
                    }
                    (
                        _,
                        BrightnessCompletion::Cancelled | BrightnessCompletion::Superseded { .. },
                    ) => panel.reject(
                        receipt,
                        "The monitor request was cancelled or superseded.",
                        cx,
                    ),
                    _ => panel.reject(receipt, "Unexpected response from the monitor service.", cx),
                });
            }
            _ => {}
        }
    }
}

impl RootWindow {
    pub(super) fn open_brightness(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let fresh = self.brightness.view.is_none();
        self.launcher_search_error = None;
        let view = if let Some(view) = &self.brightness.view {
            view.clone()
        } else {
            let receipt = self.brightness.owner.attach();
            let root = cx.weak_entity();
            let view = cx.new(|cx| {
                BrightnessPanel::new(root, receipt, BrightnessDraftState::default(), window, cx)
            });
            self.brightness.subscription = Some(cx.subscribe_in(
                &view,
                window,
                |root, view, event: &BrightnessPanelEvent, window, cx| {
                    root.brightness_event(view, event, window, cx);
                },
            ));
            self.brightness.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace
                .mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        self.floating_workspace.raise(KEY);
        if fresh {
            self.ensure_brightness_driver(cx);
            self.start_brightness_session(window, cx);
        }
        view.update(cx, |view, cx| view.focus_start(window, cx));
        cx.notify();
    }

    pub(super) fn focus_brightness(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.brightness.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_brightness(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.brightness.view.as_ref() else {
            return false;
        };
        let presenter = view.read(cx);

        if !receipt.is_current()
            || !presenter.mount.matches(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.brightness.retire_pane();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_brightness_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.brightness.view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_brightness(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.brightness.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Brightness";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("brightness-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("brightness-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("brightness-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_brightness(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("brightness-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("BrightnessResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "brightness-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("BrightnessPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

fn unavailable_message(reason: &MonitorUnavailable) -> String {
    match reason {
        MonitorUnavailable::NoPhysicalMonitors => "No physical monitors on this display.".into(),
        MonitorUnavailable::EnumerationFailed { .. } => "Could not enumerate this display.".into(),
        MonitorUnavailable::PhysicalEnumerationFailed { .. } => {
            "Could not enumerate physical monitors for this display.".into()
        }
        MonitorUnavailable::ReadFailed { .. } => "Could not read this monitor's level.".into(),
        MonitorUnavailable::InvalidNativeRange => {
            "The monitor returned an invalid level range.".into()
        }
        MonitorUnavailable::IdentityUnavailable => {
            "This monitor could not be identified safely.".into()
        }
    }
}

pub(in crate::gpui_frontend) fn failure_message(failure: &BrightnessFailure) -> String {
    match failure.kind {
        BrightnessFailureKind::Unsupported => {
            "The monitor does not support brightness control.".into()
        }
        BrightnessFailureKind::NativeFailure => "The monitor operation failed.".into(),
        BrightnessFailureKind::HandleCleanupFailure
        | BrightnessFailureKind::HelperCleanupFailure => {
            "Monitor cleanup failed; refresh before another Set.".into()
        }
        BrightnessFailureKind::InvalidRange => {
            "The monitor returned an invalid brightness range.".into()
        }
        BrightnessFailureKind::StaleTarget => {
            "The monitor list changed; refresh before setting a level.".into()
        }
        BrightnessFailureKind::SetOutcomeUnknown => {
            "Set outcome is unknown; refresh before another Set.".into()
        }
        BrightnessFailureKind::ProtocolFailure => {
            "The monitor helper returned an invalid response.".into()
        }
        BrightnessFailureKind::HelperStartFailure => {
            "The monitor helper could not be started.".into()
        }
        BrightnessFailureKind::HelperTimeout => "The monitor helper timed out.".into(),
        BrightnessFailureKind::Superseded => "The monitor request was superseded.".into(),
        BrightnessFailureKind::Cancelled => "The monitor request was cancelled.".into(),
        BrightnessFailureKind::ServiceShutdown => "The monitor service is shutting down.".into(),
    }
}

fn unknown_set_failure_message(failure: &BrightnessFailure) -> String {
    let mut message = format!(
        "{} Set outcome is unknown; refresh before another Set.",
        failure_message(failure)
    );
    if let Some(cause) = failure.set_cause.as_ref() {
        message.push_str(" Reported cause: ");
        message.push_str(failure_kind_label(cause.kind));
        if let Some(operation) = cause.operation {
            message.push_str(" during ");
            message.push_str(operation_label(operation));
        }
        if let Some(code) = cause.native_code {
            message.push_str(&format!(" (native code {code})"));
        }
        message.push('.');
    }
    if let Some(cleanup) = failure.process_cleanup {
        message.push_str(" Cleanup status: ");
        message.push_str(cleanup_label(cleanup));
        message.push('.');
    }
    message
}

fn operation_label(
    operation: multi_launcher::brightness_service::BrightnessOperation,
) -> &'static str {
    use multi_launcher::brightness_service::BrightnessOperation;
    match operation {
        BrightnessOperation::EnumerateLogical => "logical display enumeration",
        BrightnessOperation::GetPhysicalCount | BrightnessOperation::GetPhysicalMonitors => {
            "physical monitor enumeration"
        }
        BrightnessOperation::ReadBrightness => "brightness readback",
        BrightnessOperation::SetBrightness => "brightness Set",
        BrightnessOperation::DestroyPhysicalMonitors => "monitor cleanup",
        BrightnessOperation::VerifyHelperExit => "helper exit verification",
    }
}

fn cleanup_label(
    cleanup: multi_launcher::brightness_service::HelperCleanupDisposition,
) -> &'static str {
    use multi_launcher::brightness_service::HelperCleanupDisposition;
    match cleanup {
        HelperCleanupDisposition::NormalExitVerified => "normal exit verified",
        HelperCleanupDisposition::ProcessExitVerified => "process exit verified",
        HelperCleanupDisposition::ForcedTerminationExitVerified => "forced termination verified",
        HelperCleanupDisposition::ExitUnverified => "exit unverified",
    }
}

fn failure_kind_label(kind: BrightnessFailureKind) -> &'static str {
    match kind {
        BrightnessFailureKind::Unsupported => "unsupported control",
        BrightnessFailureKind::NativeFailure => "a monitor operation failure",
        BrightnessFailureKind::HandleCleanupFailure
        | BrightnessFailureKind::HelperCleanupFailure => "a cleanup failure",
        BrightnessFailureKind::InvalidRange => "an invalid monitor range",
        BrightnessFailureKind::StaleTarget => "a stale monitor target",
        BrightnessFailureKind::SetOutcomeUnknown => "an unknown Set result",
        BrightnessFailureKind::ProtocolFailure => "invalid helper response",
        BrightnessFailureKind::HelperStartFailure => "a helper startup failure",
        BrightnessFailureKind::HelperTimeout => "a helper timeout",
        BrightnessFailureKind::Superseded => "a superseded request",
        BrightnessFailureKind::Cancelled => "a cancelled request",
        BrightnessFailureKind::ServiceShutdown => "service shutdown",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn quick_tool_click_uses_the_current_brightness_opener() {
        use super::super::{ActivationSource, LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult};
        use super::{BrightnessPlugin, Plugin, current_activation};
        use std::collections::{HashMap, HashSet};
        let enabled = HashSet::from(["brightness".into()]);
        let result = LauncherSearchResult { action: BrightnessPlugin.search("bright").remove(0),
            origin: LauncherResultOrigin::Provider("brightness".into()), display_label: None, hide_description: false };
        let click = |result: &LauncherSearchResult, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
            current_activation(LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click, "bright", result, enabled, caps)
        };
        assert!(click(&result, Some(&enabled), None));
        assert!(!click(&result, Some(&HashSet::new()), None));
        let disabled = HashMap::from([("brightness".into(), Vec::new())]);
        assert!(!click(&result, Some(&enabled), Some(&disabled)));
        let mut saved = result.clone();
        saved.origin = LauncherResultOrigin::Saved;
        assert!(!click(&saved, Some(&enabled), None));
    }
}
