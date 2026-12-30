//! Exact host and operation receipts for the retained Timer/Alarm form.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};

#[derive(Clone)]
pub(super) struct HostReceipt {
    pub mount: utility_mount::MountReceipt,
    pub window: WindowId,
    pub native: Option<NativeWindow>,
    pub popout: bool,
    pub transition: u64,
    pub visibility_revision: u64,
}

impl HostReceipt {
    pub fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.window == other.window
            && self.native == other.native
            && self.popout == other.popout
            && self.transition == other.transition
            && self.visibility_revision == other.visibility_revision
    }
}

#[derive(Clone)]
pub(super) struct OperationReceipt {
    pub host: HostReceipt,
    pub operation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FocusTarget {
    Duration,
    Label,
    Hours,
    Minutes,
    Seconds,
    Host,
    Sound,
    Play,
    Start,
    Cancel,
    Panel,
    Title,
    Resize,
}

impl FocusTarget {
    pub(super) fn in_popout(self) -> Self {
        match self {
            Self::Title | Self::Resize => Self::Panel,
            target => target,
        }
    }
}

/// An arriving host may focus its requested control only while the destination
/// has no newer control focus. The panel itself is a neutral focus owner.
pub(super) fn pending_focus_available<T: PartialEq>(
    current: Option<&T>,
    target: &T,
    panel: &T,
) -> bool {
    current.is_none_or(|current| current == target || current == panel)
}

#[derive(Clone)]
pub(super) struct Inputs {
    pub duration: Entity<InputState>,
    pub label: Entity<InputState>,
    pub hours: Entity<InputState>,
    pub minutes: Entity<InputState>,
    pub seconds: Entity<InputState>,
}

impl Inputs {
    pub(super) fn ordered(&self) -> [Entity<InputState>; 5] {
        [
            self.duration.clone(),
            self.label.clone(),
            self.hours.clone(),
            self.minutes.clone(),
            self.seconds.clone(),
        ]
    }
}

pub(super) struct TransferTicket {
    pub id: u64,
    pub source: HostReceipt,
    pub target_popout: bool,
    pub focus: FocusTarget,
    pub inputs: Inputs,
    pub readonly: [bool; 5],
    pub scroll_offset: Point<Pixels>,
}

struct PreparedPair {
    slot: usize,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    receipt: InputTransferReceipt,
}

struct ValidatedPair {
    slot: usize,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    transfer: ValidatedInputTransfer,
}

pub(super) struct PreparedTransfer {
    pub ticket: u64,
    pub source: HostReceipt,
    pub destination: utility_mount::MountReceipt,
    pub destination_window: AnyWindowHandle,
    pub target_popout: bool,
    pub native: Option<NativeWindow>,
    pub inputs: Inputs,
    pub scroll: ScrollHandle,
    pairs: Vec<PreparedPair>,
    pub subscriptions: (Subscription, Vec<Subscription>),
    preserve_history: bool,
}

pub(super) struct ValidatedTransfer {
    pub inputs: Inputs,
    pub scroll: ScrollHandle,
    pairs: Vec<ValidatedPair>,
    pub subscriptions: (Subscription, Vec<Subscription>),
    preserve_history: bool,
}

pub(super) struct AppliedTransfer {
    pub inputs: Inputs,
    pub scroll: ScrollHandle,
    pub subscriptions: (Subscription, Vec<Subscription>),
}

pub(super) fn prepare_transfer(
    ticket: u64,
    source: HostReceipt,
    destination: utility_mount::MountReceipt,
    destination_window: AnyWindowHandle,
    target_popout: bool,
    native: Option<NativeWindow>,
    source_inputs: Inputs,
    inputs: Inputs,
    scroll: ScrollHandle,
    subscriptions: (Subscription, Vec<Subscription>),
    preserve_history: bool,
    cx: &App,
) -> Result<PreparedTransfer, String> {
    let source_controls = source_inputs.ordered();
    let destination_controls = inputs.ordered();
    if preserve_history && source_controls.iter().zip(&destination_controls).any(|(source, destination)| {
        source.entity_id() == destination.entity_id()
    }) {
        return Err("Timer input controls were reused across host windows.".into());
    }
    let pairs = if preserve_history {
        source_controls.into_iter().zip(destination_controls).enumerate().map(|(slot, (source, destination))| {
            let receipt = source.read(cx).preflight_transfer_to(&destination.read(cx))
                .map_err(input_transfer_error)?;
            Ok(PreparedPair { slot, source, destination, receipt })
        }).collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };
    Ok(PreparedTransfer {
        ticket, source, destination, destination_window, target_popout, native,
        inputs, scroll, pairs, subscriptions, preserve_history,
    })
}

pub(super) fn validate_transfer(
    prepared: PreparedTransfer,
    cx: &App,
) -> Result<ValidatedTransfer, String> {
    if (prepared.preserve_history && prepared.pairs.len() != 5)
        || (!prepared.preserve_history && !prepared.pairs.is_empty())
        || prepared.pairs.iter().enumerate().any(|(slot, pair)| pair.slot != slot)
    {
        return Err("The prepared Timer input inventory is incomplete.".into());
    }
    let PreparedTransfer {
        ticket, destination, inputs, scroll, pairs, subscriptions, preserve_history, ..
    } = prepared;
    if ticket == 0 || !destination.is_current() {
        return Err("Timer editor transfer is no longer current.".into());
    }
    let pairs = pairs.into_iter().map(|pair| {
        let transfer = pair.source.read(cx)
            .validate_transfer_to(&pair.destination.read(cx), pair.receipt)
            .map_err(input_transfer_error)?;
        Ok(ValidatedPair {
            slot: pair.slot,
            source: pair.source,
            destination: pair.destination,
            transfer,
        })
    }).collect::<Result<Vec<_>, String>>()?;
    Ok(ValidatedTransfer {
        inputs, scroll, pairs, subscriptions, preserve_history,
    })
}

pub(super) fn apply_transfer(
    transfer: ValidatedTransfer,
    cx: &mut App,
) -> Result<AppliedTransfer, String> {
    let ValidatedTransfer {
        inputs,
        scroll,
        subscriptions,
        pairs,
        preserve_history,
        ..
    } = transfer;
    if !preserve_history {
        debug_assert!(pairs.is_empty());
        return Ok(AppliedTransfer { inputs, scroll, subscriptions });
    }
    let mut applied = Vec::new();
    for pair in pairs {
        match apply_one(pair, cx) {
            Ok(pair) => applied.push(pair),
            Err((error, source, destination)) => {
                for (slot, source, destination) in applied.into_iter().rev() {
                    if let Err(rollback) = reverse_one(slot, source, destination, cx) {
                        return Err(format!(
                            "{error}; restoring Timer editor state also failed: {rollback}"
                        ));
                    }
                }
                let _ = (source, destination);
                return Err(error);
            }
        }
    }
    debug_assert_eq!(applied.len(), 5);
    Ok(AppliedTransfer { inputs, scroll, subscriptions })
}

fn apply_one(
    pair: ValidatedPair,
    cx: &mut App,
) -> Result<(usize, Entity<InputState>, Entity<InputState>), (String, Entity<InputState>, Entity<InputState>)> {
    let ValidatedPair { slot, source, destination, transfer } = pair;
    let rollback_source = source.clone();
    let rollback_destination = destination.clone();
    let source_update = source.clone();
    let destination_update = destination.clone();
    let result = source_update.update(cx, |source, cx| {
        destination_update.update(cx, |destination, cx| {
            destination.apply_prevalidated_transfer_from(source, transfer, cx)
        })
    }).map_err(input_transfer_error);
    result.map(|()| (slot, rollback_source.clone(), rollback_destination.clone()))
        .map_err(|error| (error, rollback_source, rollback_destination))
}

fn reverse_one(
    _slot: usize,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    cx: &mut App,
) -> Result<(), String> {
    let receipt = destination.read(cx).preflight_transfer_to(&source.read(cx))
        .map_err(input_transfer_error)?;
    let transfer = destination.read(cx)
        .validate_transfer_to(&source.read(cx), receipt)
        .map_err(input_transfer_error)?;
    destination.update(cx, |destination, cx| source.update(cx, |source, cx| {
        source.apply_prevalidated_transfer_from(destination, transfer, cx)
    })).map_err(input_transfer_error)
}

fn input_transfer_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish the active Timer field composition before changing windows.",
        TextareaTransferError::NonPlainTextContent => "A Timer field cannot be moved to the other window.",
        TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
            "A Timer field changed while preparing the other window. Try again."
        }
    }.into()
}

/// Durable TimerSession work settles against the retained view and issuing
/// operation. Window foreground/liveness is deliberately not part of this
/// predicate: it is only required for optional focus or window effects.
pub(super) fn operation_settlement_current(
    receipt: &OperationReceipt,
    current_mount: &utility_mount::MountReceipt,
    current_operation: u64,
    current_transition: u64,
) -> bool {
    receipt.host.mount.is_current()
        && receipt.host.mount.matches(current_mount)
        && receipt.operation != 0
        && receipt.operation == current_operation
        && receipt.host.transition == current_transition
}

pub(super) fn native_fresh_open_current(
    source: &HostReceipt,
    current: &HostReceipt,
    attempt: u64,
    current_attempt: u64,
    open: bool,
    mount_current: bool,
    busy: bool,
    rehosting: bool,
    recovering: bool,
    closing: bool,
) -> bool {
    source.matches(current)
        && source.popout
        && attempt != 0
        && attempt == current_attempt
        && (!open || mount_current)
        && !busy
        && !rehosting
        && !recovering
        && !closing
}

pub(super) fn positive_dock_ack_current(
    accepted_revision: u64,
    current_revision: u64,
    host_visible: bool,
    launcher_foreground: bool,
) -> bool {
    accepted_revision != 0
        && accepted_revision == current_revision
        && host_visible
        && launcher_foreground
}

#[cfg(test)]
mod tests {
    use super::{
        FocusTarget, HostReceipt, OperationReceipt, native_fresh_open_current, operation_settlement_current,
        positive_dock_ack_current,
    };
    use crate::gpui_frontend::utility_mount::MountOwner;
    use gpui_kit::WindowId;

    #[test]
    fn timer_pending_focus_does_not_replace_a_newer_control() {
        assert!(super::pending_focus_available(None, &1, &2));
        assert!(super::pending_focus_available(Some(&1), &1, &2));
        assert!(super::pending_focus_available(Some(&2), &1, &2));
        assert!(!super::pending_focus_available(Some(&3), &1, &2));
    }

    #[test]
    fn timer_popout_preserves_authoring_focus_and_drops_docked_frame_focus() {
        for target in [
            FocusTarget::Duration, FocusTarget::Label, FocusTarget::Hours,
            FocusTarget::Minutes, FocusTarget::Seconds, FocusTarget::Host,
            FocusTarget::Sound, FocusTarget::Play, FocusTarget::Start,
            FocusTarget::Cancel, FocusTarget::Panel,
        ] {
            assert_eq!(target.in_popout(), target);
        }
        assert_eq!(FocusTarget::Title.in_popout(), FocusTarget::Panel);
        assert_eq!(FocusTarget::Resize.in_popout(), FocusTarget::Panel);
    }

    #[test]
    fn timer_work_settles_for_exact_retained_mount_after_host_loss_or_deactivation() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let native = super::NativeWindow {
            identity: super::ForegroundIdentity {
                hwnd: 0x1234,
                process_id: 10,
                thread_id: 11,
            },
        };
        let receipt = OperationReceipt {
            host: HostReceipt {
                mount: mount.clone(),
                window: WindowId::from(23),
                native: Some(native),
                popout: true,
                transition: 4,
                visibility_revision: 2,
            },
            operation: 9,
        };

        // Visibility and native HWND state are optional presentation effects;
        // settlement keeps the successful TimerSession result in its owner.
        assert!(operation_settlement_current(&receipt, &mount, 9, 4));
        let replaced_host = HostReceipt { window: WindowId::from(24), ..receipt.host.clone() };
        assert!(!receipt.host.matches(&replaced_host));
        assert!(!operation_settlement_current(&receipt, &mount, 8, 4));
        assert!(!operation_settlement_current(&receipt, &mount, 9, 5));

        let replacement = owner.attach();
        assert!(!operation_settlement_current(&receipt, &replacement, 9, 4));
    }

    #[test]
    fn timer_native_open_requires_exact_live_popup_and_latest_attempt() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let host = HostReceipt {
            mount: mount.clone(),
            window: WindowId::from(23),
            native: Some(super::NativeWindow {
                identity: super::ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 },
            }),
            popout: true,
            transition: 4,
            visibility_revision: 7,
        };
        assert!(native_fresh_open_current(&host, &host, 11, 11, true, true, false, false, false, false));
        assert!(!native_fresh_open_current(&host, &host, 10, 11, true, true, false, false, false, false));
        let moved = HostReceipt { transition: 5, ..host.clone() };
        assert!(!native_fresh_open_current(&host, &moved, 11, 11, true, true, false, false, false, false));
        assert!(!native_fresh_open_current(&host, &host, 11, 11, true, true, false, false, false, true));
        assert!(!native_fresh_open_current(&host, &host, 11, 11, true, true, false, true, false, false));
        owner.retire();
        assert!(!native_fresh_open_current(&host, &host, 11, 11, true, false, false, false, false, false));
    }

    #[test]
    fn timer_dock_requires_the_exact_positive_visible_foreground_revision() {
        assert!(positive_dock_ack_current(8, 8, true, true));
        assert!(!positive_dock_ack_current(0, 8, true, true));
        assert!(!positive_dock_ack_current(7, 8, true, true));
        assert!(!positive_dock_ack_current(8, 9, true, true));
        assert!(!positive_dock_ack_current(8, 8, false, true));
        assert!(!positive_dock_ack_current(8, 8, true, false));
    }
}
