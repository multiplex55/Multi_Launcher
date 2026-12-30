//! Complete, timestamped lifecycle adapter for the launcher chord.
//! The pure adapter is also the synchronous decision core used by the native hook.
use super::{Hotkey, Key};
use crate::radial::acceptance_trace::{
    self, Event, HookDeadlineEdge, HookPriorityOwner, PrimaryTransition,
};
pub use crate::radial::invocation::InputProvenance;
use crate::radial::invocation::{
    ContextToken, InvocationEvent, InvocationIntent, InvocationReducer, LifecycleCancellation,
    RadialLifecycle, SettingsGeneration, Timestamp,
};
use crate::radial::model::{InteractionMode, InvocationId, MenuId, SessionId};
use std::sync::atomic::{AtomicU32, Ordering};

pub mod playback_shortcuts;

pub const MULTI_LAUNCHER_INJECT_TAG: usize = 0x004D_4C49_4E4A; // "MLINJ"

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ExclusiveOwner {
    ScreenDraw = 1,
    VisualSelection = 2,
    MacroPlayback = 4,
    MacroRecorder = 8,
    CoordinatePick = 16,
    RadialDesignerPreview = 32,
}

static EXCLUSIVE_OWNERS: AtomicU32 = AtomicU32::new(0);
static COORDINATE_PICK_OWNER_LEASES: std::sync::OnceLock<std::sync::Mutex<usize>> =
    std::sync::OnceLock::new();
static EXCLUSIVE_WAKE: std::sync::OnceLock<std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>> =
    std::sync::OnceLock::new();

pub fn install_exclusive_wake(wake: std::sync::mpsc::Sender<()>) {
    if let Ok(mut slot) = EXCLUSIVE_WAKE.get_or_init(Default::default).lock() {
        *slot = Some(wake);
    }
}

pub fn set_exclusive_owner(owner: ExclusiveOwner, active: bool) {
    let previous = if active {
        EXCLUSIVE_OWNERS.fetch_or(owner as u32, Ordering::AcqRel)
    } else {
        EXCLUSIVE_OWNERS.fetch_and(!(owner as u32), Ordering::AcqRel)
    };
    let current = exclusive_owner_transition(previous, owner, active);
    if current != previous
        && let Ok(slot) = EXCLUSIVE_WAKE.get_or_init(Default::default).lock()
        && let Some(wake) = slot.as_ref()
    {
        let _ = wake.send(());
    }
}

fn exclusive_owner_transition(previous: u32, owner: ExclusiveOwner, active: bool) -> u32 {
    if active {
        previous | owner as u32
    } else {
        previous & !(owner as u32)
    }
}

pub fn exclusive_owners() -> u32 {
    EXCLUSIVE_OWNERS.load(Ordering::Acquire)
}

/// Keeps native launcher hotkeys owned by the active coordinate-capture worker.
/// The lease lives on that worker so shutdown and failure release it only after
/// its native hooks and suppression resources have been torn down.
pub(crate) struct CoordinatePickOwnerLease;

impl CoordinatePickOwnerLease {
    pub(crate) fn acquire() -> Self {
        let mut leases = COORDINATE_PICK_OWNER_LEASES
            .get_or_init(|| std::sync::Mutex::new(0))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *leases == 0 {
            set_exclusive_owner(ExclusiveOwner::CoordinatePick, true);
        }
        *leases = leases.saturating_add(1);
        Self
    }
}

impl Drop for CoordinatePickOwnerLease {
    fn drop(&mut self) {
        let mut leases = COORDINATE_PICK_OWNER_LEASES
            .get_or_init(|| std::sync::Mutex::new(0))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *leases = leases.saturating_sub(1);
        if *leases == 0 {
            set_exclusive_owner(ExclusiveOwner::CoordinatePick, false);
        }
    }
}

pub fn classify_provenance(injected: bool, extra_info: usize) -> InputProvenance {
    let owned = extra_info == MULTI_LAUNCHER_INJECT_TAG
        || extra_info == crate::mkmacro::input::MKMACRO_EXTRA_INFO
        || extra_info == crate::mouse_gestures::service::MG_INJECT_TAG;
    if injected && owned {
        InputProvenance::SelfInjected
    } else if injected {
        InputProvenance::ExternalInjected
    } else {
        InputProvenance::Physical
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyTransition {
    Down,
    Repeat,
    Up,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub vk: u32,
    pub transition: KeyTransition,
    pub at: Timestamp,
    pub provenance: InputProvenance,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriorityOwner {
    Launcher,
    ScreenDrawRecovery(crate::screen_draw::ScreenDrawRecoveryLifetime),
    ExclusiveTool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelatedAction {
    Quit,
    Help,
    RecordingStop,
    RecordingStopGeneration(u64),
    ScreenDrawLaunch,
    ScreenDrawEmergency,
    DirectMenu { trigger_id: String, menu_id: MenuId },
    PasteSequence(PasteSequenceHotkeyAction),
}

/// A payload-free command produced by a main-owned Paste Sequence shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteSequenceHotkeyAction {
    Start(crate::paste_sequence::SequenceId),
    Next,
    Cancel,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedBinding {
    pub hotkey: Hotkey,
    pub action: RelatedAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DirectCycleOwnership {
    id: InvocationId,
    primary_key: u32,
    provenance: InputProvenance,
}
impl DirectCycleOwnership {
    fn matches_release(self, event: KeyEvent) -> bool {
        event.transition == KeyTransition::Up
            && event.vk == self.primary_key
            && event.provenance == self.provenance
    }
}

#[derive(Clone, Debug)]
pub struct InvocationConfig {
    pub launcher_enabled: bool,
    pub hotkey: Hotkey,
    pub threshold_ms: u64,
    pub generation: SettingsGeneration,
    pub context_token: ContextToken,
    pub menu_id: MenuId,
    pub interaction: InteractionMode,
    pub accept_external_injected: bool,
    pub item_inputs: Vec<crate::radial::item_input::ItemInputBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterOutcome {
    pub consume: bool,
    pub recovery: Option<crate::screen_draw::ScreenDrawRecoveryAdmission>,
    pub intents: Vec<InvocationIntent>,
}
impl AdapterOutcome {
    fn pass() -> Self {
        Self {
            consume: false,
            recovery: None,
            intents: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookDisposition {
    Consume,
    Forward,
}

fn with_hook_state<T, R>(
    state_lock: &std::sync::Mutex<Option<T>>,
    process: impl FnOnce(&mut T) -> HookDisposition,
    forward: impl FnOnce() -> R,
    consume: impl FnOnce() -> R,
) -> R {
    let disposition = match state_lock.lock() {
        Ok(mut guard) => guard
            .as_mut()
            .map(process)
            .unwrap_or(HookDisposition::Forward),
        Err(_) => HookDisposition::Forward,
    };

    match disposition {
        HookDisposition::Forward => forward(),
        HookDisposition::Consume => consume(),
    }
}

#[cfg(test)]
mod hook_forwarding_tests {
    use super::{HookDisposition, with_hook_state};
    use std::cell::Cell;
    use std::sync::Mutex;

    #[test]
    fn forwarding_callback_can_reacquire_state_lock() {
        let state = Mutex::new(Some(7));
        let forwarded = Cell::new(0);
        let consumed = Cell::new(0);

        let result = with_hook_state(
            &state,
            |_| HookDisposition::Forward,
            || {
                assert!(state.try_lock().is_ok());
                forwarded.set(forwarded.get() + 1);
                13
            },
            || {
                consumed.set(consumed.get() + 1);
                0
            },
        );

        assert_eq!(result, 13);
        assert_eq!(forwarded.get(), 1);
        assert_eq!(consumed.get(), 0);
    }

    #[test]
    fn consumed_callback_never_forwards_and_runs_after_state_unlock() {
        let state = Mutex::new(Some(7));
        let forwarded = Cell::new(0);

        let result = with_hook_state(
            &state,
            |state| {
                *state = 9;
                HookDisposition::Consume
            },
            || {
                forwarded.set(forwarded.get() + 1);
                0
            },
            || {
                let guard = state
                    .try_lock()
                    .expect("state lock released before consume");
                assert_eq!(*guard, Some(9));
                1
            },
        );

        assert_eq!(result, 1);
        assert_eq!(forwarded.get(), 0);
    }
}

#[derive(Default, Clone, Copy, Debug)]
struct Modifiers {
    ctrl_left: bool,
    ctrl_right: bool,
    shift_left: bool,
    shift_right: bool,
    alt_left: bool,
    alt_right: bool,
    win_left: bool,
    win_right: bool,
}
impl Modifiers {
    fn update(&mut self, vk: u32, down: bool) -> bool {
        let slot = match vk {
            0xA2 => &mut self.ctrl_left,
            0xA3 => &mut self.ctrl_right,
            0xA0 => &mut self.shift_left,
            0xA1 => &mut self.shift_right,
            0xA4 => &mut self.alt_left,
            0xA5 => &mut self.alt_right,
            0x5B => &mut self.win_left,
            0x5C => &mut self.win_right,
            _ => return false,
        };
        *slot = down;
        true
    }
    fn matches(self, h: &Hotkey) -> bool {
        let any = self.ctrl_left
            || self.ctrl_right
            || self.shift_left
            || self.shift_right
            || self.alt_left
            || self.alt_right
            || self.win_left
            || self.win_right;
        if h.key == Key::CapsLock && !h.ctrl && !h.shift && !h.alt && !h.alt_gr && !h.win {
            return !any;
        }
        (!h.ctrl || self.ctrl_left || self.ctrl_right)
            && (!h.shift || self.shift_left || self.shift_right)
            && (!h.alt || self.alt_left || self.alt_right)
            && (!h.alt_gr || self.alt_right)
            && (!h.win || self.win_left || self.win_right)
    }
}

pub struct LauncherInvocationAdapter {
    config: InvocationConfig,
    // Only GPUI replaces the ordinary polling route. Other consumers may
    // install this same observer for unrelated shortcuts alone.
    gpui_launcher: bool,
    ordinary_primary: Option<(u32, InputProvenance)>,
    reducer: InvocationReducer,
    modifiers: Modifiers,
    next_id: u64,
    next_recovery_serial: u64,
    owned: Option<InvocationId>,
    owned_primary: Option<u32>,
    owned_provenance: Option<InputProvenance>,
    owned_primary_down_suppressed: bool,
    candidate_primary_down: Option<InputProvenance>,
    recovery_primary: Option<RecoveryOwnership>,
    exclusive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RecoveryOwnership {
    primary: u32,
    provenance: InputProvenance,
    down_suppressed: bool,
}
impl LauncherInvocationAdapter {
    fn validate_config(config: &InvocationConfig) -> Result<(), String> {
        if config.launcher_enabled {
            vk_from_key(config.hotkey.key).ok_or_else(|| {
                "configured launcher primary key is unsupported by native adapter".to_string()
            })?;
        }
        Ok(())
    }

    pub fn new(config: InvocationConfig) -> Result<Self, String> {
        Self::validate_config(&config)?;
        Ok(Self {
            config,
            gpui_launcher: false,
            ordinary_primary: None,
            reducer: InvocationReducer::default(),
            modifiers: Modifiers::default(),
            next_id: 1,
            next_recovery_serial: 1,
            owned: None,
            owned_primary: None,
            owned_provenance: None,
            owned_primary_down_suppressed: false,
            candidate_primary_down: None,
            recovery_primary: None,
            exclusive: false,
        })
    }
    pub fn config(&self) -> &InvocationConfig {
        &self.config
    }
    pub fn radial_lifecycle(&self) -> &RadialLifecycle {
        self.reducer.radial_lifecycle()
    }
    pub fn feedback(&mut self, event: InvocationEvent) -> Vec<InvocationIntent> {
        self.reducer.reduce(event)
    }
    fn navigation_modifiers(&self) -> crate::radial::session::NavigationModifiers {
        crate::radial::session::NavigationModifiers {
            control: self.modifiers.ctrl_left || self.modifiers.ctrl_right,
            shift: self.modifiers.shift_left || self.modifiers.shift_right,
            alt: self.modifiers.alt_left || self.modifiers.alt_right,
            alt_gr: self.modifiers.alt_right && self.modifiers.ctrl_left,
        }
    }
    fn has_owned_cycle(&self) -> bool {
        self.owned.is_some() || self.recovery_primary.is_some() || self.ordinary_primary.is_some()
    }
    fn is_exclusive(&self) -> bool {
        self.exclusive
    }
    pub fn reload(
        &mut self,
        config: InvocationConfig,
        reason: LifecycleCancellation,
    ) -> Result<Vec<InvocationIntent>, String> {
        Self::validate_config(&config)?;
        let intents = self.cancel_lifecycle(reason);
        self.config = config;
        Ok(intents)
    }
    pub fn set_exclusive(&mut self, active: bool) -> Vec<InvocationIntent> {
        self.exclusive = active;
        self.reducer
            .reduce(InvocationEvent::ExclusiveToolChanged { active })
    }
    pub fn cancel_lifecycle(&mut self, reason: LifecycleCancellation) -> Vec<InvocationIntent> {
        self.candidate_primary_down = None;
        let drain_release = reason.preserves_input_continuity() && self.owned.is_some();
        let intents = self.reducer.reduce(InvocationEvent::CancelLifecycle {
            reason,
            primary_still_down: drain_release,
        });
        if !reason.preserves_input_continuity() {
            self.owned = None;
            self.owned_primary = None;
            self.owned_provenance = None;
            self.owned_primary_down_suppressed = false;
            self.recovery_primary = None;
            self.ordinary_primary = None;
            self.modifiers = Modifiers::default();
        }
        intents
    }
    pub fn dismiss_active(&mut self) -> Vec<InvocationIntent> {
        if matches!(
            self.reducer.state(),
            crate::radial::invocation::InvocationState::RadialActive { .. }
        ) {
            self.reducer.reduce(InvocationEvent::CancelLifecycle {
                reason: LifecycleCancellation::SessionReplaced,
                primary_still_down: self.owned.is_some(),
            })
        } else {
            Vec::new()
        }
    }
    /// Retire the reducer's current radial lifecycle for a session-scoped
    /// close request.  This is separate from the native Escape ownership so a
    /// pending preparation can be cancelled even though it has no session id,
    /// and a pending physical close cannot later issue a duplicate close.
    pub fn request_radial_close(&mut self) -> Vec<InvocationIntent> {
        let Some(id) = self.reducer.radial_lifecycle().invocation_id() else {
            return Vec::new();
        };
        let session_id = self.reducer.radial_lifecycle().session_id();
        let was_active = matches!(
            self.reducer.radial_lifecycle(),
            RadialLifecycle::Active { .. }
        );
        let mut intents = self
            .reducer
            .reduce(InvocationEvent::RadialCloseRequested { id, session_id });
        if was_active && let Some(session_id) = self.reducer.radial_lifecycle().session_id() {
            intents.push(InvocationIntent::CloseRadial {
                session_id: Some(session_id),
            });
        }
        intents
    }
    fn preempt(&mut self) -> Vec<InvocationIntent> {
        self.reducer.reduce(InvocationEvent::CancelLifecycle {
            reason: LifecycleCancellation::PriorityPreempted,
            primary_still_down: self.owned.is_some(),
        })
    }
    pub fn deadline(
        &mut self,
        id: InvocationId,
        at: Timestamp,
        generation: SettingsGeneration,
    ) -> Vec<InvocationIntent> {
        self.reducer
            .reduce(InvocationEvent::Deadline { id, at, generation })
    }
    pub fn process(&mut self, event: KeyEvent, owner: PriorityOwner) -> AdapterOutcome {
        // An accepted ordinary press outlives its chord and configuration.
        // Never charge a release from another input source to that press.
        if self.ordinary_primary == Some((event.vk, event.provenance)) {
            if event.transition == KeyTransition::Up {
                self.ordinary_primary = None;
            }
            return AdapterOutcome { consume: true, ..AdapterOutcome::pass() };
        }
        if event.provenance == InputProvenance::SelfInjected
            || (event.provenance == InputProvenance::ExternalInjected
                && !self.config.accept_external_injected)
        {
            return AdapterOutcome::pass();
        }
        if let Some(ownership) = self
            .recovery_primary
            .filter(|ownership| ownership.primary == event.vk)
        {
            if event.provenance != ownership.provenance {
                return AdapterOutcome::pass();
            }
            if event.transition == KeyTransition::Up {
                self.recovery_primary = None;
                self.candidate_primary_down = None;
            }
            return AdapterOutcome {
                consume: ownership.down_suppressed,
                recovery: None,
                intents: Vec::new(),
            };
        }
        let configured_primary = self
            .owned_primary
            .or_else(|| vk_from_key(self.config.hotkey.key));
        if configured_primary == Some(event.vk)
            && let Some(transition) = acceptance_trace_primary_transition(event.transition)
        {
            acceptance_trace::emit(Event::InvocationPrimary {
                transition,
                provenance: event.provenance,
                modifiers_match: self.modifiers.matches(&self.config.hotkey),
                invocation_id: self.owned.map_or(self.next_id, |id| id.0),
                generation: self.config.generation,
            });
        }
        if self.owned.is_some() && self.owned_primary == Some(event.vk) {
            return if self.owned_provenance == Some(event.provenance) {
                self.process_owned_primary(event)
            } else {
                AdapterOutcome::pass()
            };
        }
        if !self.config.launcher_enabled {
            if self.gpui_launcher {
                return self.process_ordinary(event, owner);
            }
            return AdapterOutcome::pass();
        }
        let primary = vk_from_key(self.config.hotkey.key).expect("validated adapter key");
        if event.vk == primary {
            self.candidate_primary_down = match event.transition {
                KeyTransition::Up => None,
                KeyTransition::Down | KeyTransition::Repeat => Some(event.provenance),
            };
        }
        let down = event.transition != KeyTransition::Up;
        if self.modifiers.update(event.vk, down) {
            if let Some(id) = self.owned {
                let intents = self
                    .reducer
                    .reduce(InvocationEvent::ModifierChanged { id, at: event.at });
                return AdapterOutcome {
                    consume: false,
                    recovery: None,
                    intents,
                };
            }
            if let Some(provenance) = self.candidate_primary_down
                && self.modifiers.matches(&self.config.hotkey)
            {
                let mut outcome = self.claim(event.at, primary, provenance, owner, false);
                // The modifier down was already delivered to the foreground app.
                outcome.consume = false;
                return outcome;
            }
            return AdapterOutcome::pass();
        }
        if event.vk != primary {
            return AdapterOutcome::pass();
        }
        match event.transition {
            KeyTransition::Up => AdapterOutcome::pass(),
            KeyTransition::Down | KeyTransition::Repeat => {
                if !self.modifiers.matches(&self.config.hotkey) {
                    return AdapterOutcome::pass();
                }
                self.claim(event.at, event.vk, event.provenance, owner, true)
            }
        }
    }

    fn process_ordinary(&mut self, event: KeyEvent, owner: PriorityOwner) -> AdapterOutcome {
        // A modifier completing an already-typed key, or a repeat of that
        // key, must never steal the rest of an ordinary typing cycle.
        if self.modifiers.update(event.vk, event.transition != KeyTransition::Up)
            || event.transition != KeyTransition::Down
            || self.has_owned_cycle()
            || vk_from_key(self.config.hotkey.key) != Some(event.vk)
            || !self.modifiers.matches(&self.config.hotkey)
        {
            return AdapterOutcome::pass();
        }
        if matches!(owner, PriorityOwner::ScreenDrawRecovery(_)) {
            return self.claim(event.at, event.vk, event.provenance, owner, true);
        }
        if owner != PriorityOwner::Launcher || self.exclusive {
            return AdapterOutcome::pass();
        }
        self.ordinary_primary = Some((event.vk, event.provenance));
        let id = InvocationId(self.next_id);
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        AdapterOutcome {
            consume: true,
            recovery: None,
            intents: vec![InvocationIntent::ToggleLegacyLauncher { id }],
        }
    }

    fn claim(
        &mut self,
        at: Timestamp,
        primary: u32,
        provenance: InputProvenance,
        owner: PriorityOwner,
        primary_down_suppressed: bool,
    ) -> AdapterOutcome {
        // A recovery owns the entire primary cycle, including modifier changes.
        // Modifier bookkeeping still runs in `process`, but it cannot replace
        // the admission or start a launcher deadline before the matching Up.
        if self.recovery_primary.is_some() {
            return AdapterOutcome::pass();
        }
        if let PriorityOwner::ScreenDrawRecovery(lifetime) = owner {
            let Some(admission) = self.admit_screen_draw_recovery(
                crate::screen_draw::ScreenDrawRecoveryKind::LauncherToggle,
                lifetime,
            ) else {
                return AdapterOutcome::pass();
            };
            self.recovery_primary = Some(RecoveryOwnership {
                primary,
                provenance,
                down_suppressed: primary_down_suppressed,
            });
            return AdapterOutcome {
                consume: primary_down_suppressed,
                recovery: Some(admission),
                intents: vec![],
            };
        }
        if owner == PriorityOwner::ExclusiveTool || self.exclusive {
            return AdapterOutcome::pass();
        }
        let id = InvocationId(self.next_id);
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        self.owned = Some(id);
        self.owned_primary = Some(primary);
        self.owned_provenance = Some(provenance);
        self.owned_primary_down_suppressed = primary_down_suppressed;
        AdapterOutcome {
            consume: true,
            recovery: None,
            intents: self.reducer.reduce_with_provenance(
                InvocationEvent::ChordPressed {
                    id,
                    primary_key: primary,
                    at,
                    threshold_ms: self.config.threshold_ms,
                    generation: self.config.generation,
                    context_token: id.0,
                    menu_id: self.config.menu_id.clone(),
                    interaction: self.config.interaction,
                    repeat: false,
                },
                provenance,
            ),
        }
    }

    fn admit_screen_draw_recovery(
        &mut self,
        kind: crate::screen_draw::ScreenDrawRecoveryKind,
        lifetime: crate::screen_draw::ScreenDrawRecoveryLifetime,
    ) -> Option<crate::screen_draw::ScreenDrawRecoveryAdmission> {
        let next = self.next_recovery_serial.checked_add(1)?;
        let admission = crate::screen_draw::ScreenDrawRecoveryAdmission {
            serial: self.next_recovery_serial,
            lifetime,
            kind,
        };
        self.next_recovery_serial = next;
        Some(admission)
    }

    fn admit_related_screen_draw_emergency(
        &mut self,
        action: &RelatedAction,
        owner: PriorityOwner,
    ) -> Option<crate::screen_draw::ScreenDrawRecoveryAdmission> {
        if matches!(action, RelatedAction::ScreenDrawEmergency)
            && let PriorityOwner::ScreenDrawRecovery(lifetime) = owner
        {
            self.admit_screen_draw_recovery(
                crate::screen_draw::ScreenDrawRecoveryKind::Emergency,
                lifetime,
            )
        } else {
            None
        }
    }

    fn process_owned_primary(&mut self, event: KeyEvent) -> AdapterOutcome {
        let id = self.owned.expect("owned primary has invocation");
        if self.owned_provenance != Some(event.provenance) {
            return AdapterOutcome::pass();
        }
        if event.transition == KeyTransition::Up {
            let consume = self.owned_primary_down_suppressed;
            self.owned = None;
            self.owned_primary = None;
            self.owned_provenance = None;
            self.owned_primary_down_suppressed = false;
            self.candidate_primary_down = None;
            let intents = self
                .reducer
                .reduce(InvocationEvent::PrimaryReleased { id, at: event.at });
            if intents.iter().any(|intent| {
                matches!(
                    intent,
                    crate::radial::invocation::InvocationIntent::ToggleLegacyLauncher { .. }
                )
            }) {
                acceptance_trace::emit(Event::ShortTap {
                    invocation_id: id.0,
                    terminal: true,
                });
            }
            return AdapterOutcome {
                consume,
                recovery: None,
                intents,
            };
        }
        AdapterOutcome {
            consume: true,
            recovery: None,
            intents: self.reducer.reduce_with_provenance(
                InvocationEvent::ChordPressed {
                    id,
                    primary_key: event.vk,
                    at: event.at,
                    threshold_ms: self.config.threshold_ms,
                    generation: self.config.generation,
                    context_token: id.0,
                    menu_id: self.config.menu_id.clone(),
                    interaction: self.config.interaction,
                    repeat: true,
                },
                event.provenance,
            ),
        }
    }
}

fn acceptance_trace_primary_transition(transition: KeyTransition) -> Option<PrimaryTransition> {
    match transition {
        KeyTransition::Down => Some(PrimaryTransition::Press),
        KeyTransition::Up => Some(PrimaryTransition::Release),
        KeyTransition::Repeat => None,
    }
}

pub fn vk_from_key(key: Key) -> Option<u32> {
    use Key::*;
    Some(match key {
        F1 => 0x70,
        F2 => 0x71,
        F3 => 0x72,
        F4 => 0x73,
        F5 => 0x74,
        F6 => 0x75,
        F7 => 0x76,
        F8 => 0x77,
        F9 => 0x78,
        F10 => 0x79,
        F11 => 0x7A,
        F12 => 0x7B,
        F13 => 0x7C,
        F14 => 0x7D,
        F15 => 0x7E,
        F16 => 0x7F,
        F17 => 0x80,
        F18 => 0x81,
        F19 => 0x82,
        F20 => 0x83,
        F21 => 0x84,
        F22 => 0x85,
        F23 => 0x86,
        F24 => 0x87,
        KeyA => 0x41,
        KeyB => 0x42,
        KeyC => 0x43,
        KeyD => 0x44,
        KeyE => 0x45,
        KeyF => 0x46,
        KeyG => 0x47,
        KeyH => 0x48,
        KeyI => 0x49,
        KeyJ => 0x4A,
        KeyK => 0x4B,
        KeyL => 0x4C,
        KeyM => 0x4D,
        KeyN => 0x4E,
        KeyO => 0x4F,
        KeyP => 0x50,
        KeyQ => 0x51,
        KeyR => 0x52,
        KeyS => 0x53,
        KeyT => 0x54,
        KeyU => 0x55,
        KeyV => 0x56,
        KeyW => 0x57,
        KeyX => 0x58,
        KeyY => 0x59,
        KeyZ => 0x5A,
        Num0 => 0x30,
        Num1 => 0x31,
        Num2 => 0x32,
        Num3 => 0x33,
        Num4 => 0x34,
        Num5 => 0x35,
        Num6 => 0x36,
        Num7 => 0x37,
        Num8 => 0x38,
        Num9 => 0x39,
        Escape => 0x1B,
        Space => 0x20,
        Return => 0x0D,
        Tab => 0x09,
        Backspace => 0x08,
        Delete => 0x2E,
        Home => 0x24,
        End => 0x23,
        PageUp => 0x21,
        PageDown => 0x22,
        LeftArrow => 0x25,
        RightArrow => 0x27,
        UpArrow => 0x26,
        DownArrow => 0x28,
        CapsLock => 0x14,
        _ => return None,
    })
}

fn related_binding_eligible(down: &std::collections::HashSet<u32>, hotkey: &Hotkey) -> bool {
    chord_is_down(|vk| down.contains(&vk), hotkey)
}

fn chord_is_down(down: impl Fn(u32) -> bool, hotkey: &Hotkey) -> bool {
    let Some(primary) = vk_from_key(hotkey.key) else {
        return false;
    };
    if !down(primary) {
        return false;
    }
    let ctrl = down(0xA2) || down(0xA3);
    let shift = down(0xA0) || down(0xA1);
    let alt = down(0xA4) || down(0xA5);
    let win = down(0x5B) || down(0x5C);
    if hotkey.key == Key::CapsLock
        && !hotkey.ctrl
        && !hotkey.shift
        && !hotkey.alt
        && !hotkey.alt_gr
        && !hotkey.win
    {
        return !ctrl && !shift && !alt && !win;
    }
    (!hotkey.ctrl || ctrl)
        && (!hotkey.shift || shift)
        && (!hotkey.alt || alt)
        && (!hotkey.alt_gr || down(0xA5))
        && (!hotkey.win || win)
}

fn related_priority(action: &RelatedAction) -> u8 {
    match action {
        RelatedAction::ScreenDrawEmergency => 0,
        RelatedAction::RecordingStop | RelatedAction::RecordingStopGeneration(_) => 1,
        RelatedAction::Quit => 1,
        RelatedAction::ScreenDrawLaunch => 2,
        RelatedAction::Help => 3,
        RelatedAction::DirectMenu { .. } => 4,
        RelatedAction::PasteSequence(_) => 5,
    }
}

fn related_allowed(owner: PriorityOwner, action: &RelatedAction) -> bool {
    owner == PriorityOwner::Launcher
        || matches!(
            action,
            RelatedAction::Quit | RelatedAction::ScreenDrawEmergency
        )
}

fn observe_related_hotkey_edges(
    related: &mut [(RelatedBinding, bool)],
    down: &std::collections::HashSet<u32>,
    owner: PriorityOwner,
    recording_stop_bridge: Option<&crate::recording::RecordingStopHotkeyBridge>,
) -> (Option<(u8, RelatedAction, u32)>, Option<u64>) {
    let mut selected: Option<(u8, RelatedAction, u32)> = None;
    let mut recording_stop_edge = false;
    for (binding, latched) in related {
        let eligible = related_binding_eligible(down, &binding.hotkey);
        if eligible && !*latched {
            if matches!(binding.action, RelatedAction::RecordingStop) {
                recording_stop_edge = true;
            } else {
                let priority = related_priority(&binding.action);
                if selected.as_ref().is_none_or(|(p, _, _)| priority < *p)
                    && let Some(primary) = vk_from_key(binding.hotkey.key)
                {
                    selected = Some((priority, binding.action.clone(), primary));
                }
            }
        }
        *latched = eligible;
    }
    let recording_stop_generation = (recording_stop_edge && owner == PriorityOwner::Launcher)
        .then(|| recording_stop_bridge.and_then(|bridge| bridge.capture_stoppable_generation()))
        .flatten();
    (selected, recording_stop_generation)
}

fn retire_recording_stop_key_after_escape_route(
    related: &mut [(RelatedBinding, bool)],
    down: &mut std::collections::HashSet<u32>,
    event: KeyEvent,
    accept_external_injected: bool,
) -> bool {
    if event.transition != KeyTransition::Up
        || event.provenance == InputProvenance::SelfInjected
        || (event.provenance == InputProvenance::ExternalInjected && !accept_external_injected)
    {
        return false;
    }
    let mut recorder_primary = false;
    for (binding, latched) in related {
        if matches!(binding.action, RelatedAction::RecordingStop)
            && vk_from_key(binding.hotkey.key) == Some(event.vk)
        {
            *latched = false;
            recorder_primary = true;
        }
    }
    if recorder_primary {
        down.remove(&event.vk);
    }
    recorder_primary
}

fn command_generation_is_valid(sequence: u64, invalid_through: u64) -> bool {
    sequence > invalid_through
}

const POWER_BROADCAST_MESSAGE: u32 = 0x0218;
const SESSION_CHANGE_MESSAGE: u32 = 0x02B1;
const POWER_SUSPEND_EVENT: usize = 4;
const SESSION_LOCK_EVENT: usize = 7;

fn lifecycle_cancellation_for_message(
    message: u32,
    parameter: usize,
) -> Option<LifecycleCancellation> {
    match (message, parameter) {
        (POWER_BROADCAST_MESSAGE, POWER_SUSPEND_EVENT) => Some(LifecycleCancellation::Suspend),
        (SESSION_CHANGE_MESSAGE, SESSION_LOCK_EVENT) => Some(LifecycleCancellation::SessionLock),
        _ => None,
    }
}

#[derive(Default)]
struct EscapeOwnership {
    active_session: Option<(InvocationId, crate::radial::model::SessionId)>,
    owned_provenance: Option<InputProvenance>,
    owned_vk: Option<u32>,
}

impl EscapeOwnership {
    fn active_invocation(&self) -> Option<InvocationId> {
        self.active_session.as_ref().map(|(id, _)| *id)
    }

    fn cancel_session(&mut self) {
        // Retain an already claimed navigation/Escape key until its matching
        // release, but stop accepting any new session-scoped input.
        self.active_session = None;
    }

    fn abandon_owned_cycle(&mut self) {
        self.owned_provenance = None;
        self.owned_vk = None;
    }

    fn claim_without_session(&mut self, event: KeyEvent, accept_external_injected: bool) -> bool {
        if self.owned_provenance.is_some()
            || event.transition != KeyTransition::Down
            || event.provenance == InputProvenance::SelfInjected
            || (event.provenance == InputProvenance::ExternalInjected && !accept_external_injected)
        {
            return false;
        }
        self.owned_provenance = Some(event.provenance);
        self.owned_vk = Some(event.vk);
        true
    }

    fn feedback_correlated(&mut self, event: &InvocationEvent, lifecycle: &RadialLifecycle) {
        let current_id = lifecycle.invocation_id();
        match event {
            InvocationEvent::ExternalSessionAdmitted { id, .. } if current_id == Some(*id) => {
                // A replacement invalidates any native Escape lease from the
                // previous lifecycle while the new external session is still
                // preparing.  The matching Opened event installs ownership
                // again with the new session id.
                self.active_session = None;
            }
            InvocationEvent::RadialSessionOpened { id, session_id }
            | InvocationEvent::ExternalSessionOpened { id, session_id, .. }
                if matches!(
                    lifecycle,
                    RadialLifecycle::Active {
                        id: current,
                        session_id: current_session,
                        ..
                    } if current == id && current_session == session_id
                ) =>
            {
                self.active_session = Some((*id, session_id.clone()));
            }
            InvocationEvent::RadialSessionOpened { id, .. }
            | InvocationEvent::ExternalSessionOpened { id, .. }
            | InvocationEvent::ExternalSessionAdmitted { id, .. }
            | InvocationEvent::RadialSessionClosed { id }
            | InvocationEvent::RadialClosedForAction { id }
                if current_id != Some(*id)
                    && self
                        .active_session
                        .as_ref()
                        .is_some_and(|(active, _)| active == id) =>
            {
                // A stale lifecycle event may retire only its own Escape
                // ownership; it cannot install or clear ownership for the
                // newer lifecycle represented by the reducer.
                self.active_session = None;
            }
            InvocationEvent::RadialSessionClosed { id }
            | InvocationEvent::RadialClosedForAction { id }
                if current_id.is_none()
                    && self
                        .active_session
                        .as_ref()
                        .is_some_and(|(active, _)| active == id) =>
            {
                self.active_session = None;
            }
            _ => {}
        }
    }

    fn process_with_navigation(
        &mut self,
        event: KeyEvent,
        accept_external_injected: bool,
        modifiers: crate::radial::session::NavigationModifiers,
        allow_navigation: bool,
    ) -> Option<AdapterOutcome> {
        let navigation = match event.vk {
            0x25 | 0x26 => Some(crate::radial::session::NavigationCommand::Previous),
            0x27 | 0x28 => Some(crate::radial::session::NavigationCommand::Next),
            0x0D => Some(crate::radial::session::NavigationCommand::ActivatePrimary),
            0x08 => Some(crate::radial::session::NavigationCommand::Back),
            0x21 => Some(crate::radial::session::NavigationCommand::PreviousPage),
            0x22 => Some(crate::radial::session::NavigationCommand::NextPage),
            _ => None,
        };
        if event.vk != 0x1B && navigation.is_none() {
            return None;
        }
        if let Some(owned) = self.owned_provenance {
            if event.provenance != owned || self.owned_vk != Some(event.vk) {
                return Some(AdapterOutcome::pass());
            }
            if event.transition == KeyTransition::Up {
                self.owned_provenance = None;
                self.owned_vk = None;
            }
            return Some(AdapterOutcome {
                consume: true,
                recovery: None,
                intents: Vec::new(),
            });
        }
        if navigation.is_some() && !allow_navigation {
            return None;
        }
        if event.provenance == InputProvenance::SelfInjected
            || (event.provenance == InputProvenance::ExternalInjected && !accept_external_injected)
            || event.transition != KeyTransition::Down
        {
            return Some(AdapterOutcome::pass());
        }
        let (_, session_id) = self.active_session.clone()?;
        self.owned_provenance = Some(event.provenance);
        self.owned_vk = Some(event.vk);
        let intents = if let Some(command) = navigation {
            vec![InvocationIntent::Navigate {
                session_id,
                command,
                modifiers,
            }]
        } else {
            vec![InvocationIntent::CloseRadial {
                session_id: Some(session_id),
            }]
        };
        Some(AdapterOutcome {
            consume: true,
            recovery: None,
            intents,
        })
    }

    #[cfg(test)]
    fn process(
        &mut self,
        event: KeyEvent,
        accept_external_injected: bool,
        modifiers: crate::radial::session::NavigationModifiers,
    ) -> Option<AdapterOutcome> {
        self.process_with_navigation(event, accept_external_injected, modifiers, true)
    }
}

/// Apply the hook's Escape ownership boundary to one key transition.  Keeping
/// this routing seam outside the Windows callback lets tests exercise the same
/// opening/no-session path that native input uses, including release draining.
fn route_escape_event(
    escape: &mut EscapeOwnership,
    adapter: &mut LauncherInvocationAdapter,
    event: KeyEvent,
    accept_external_injected: bool,
    modifiers: crate::radial::session::NavigationModifiers,
    allow_navigation: bool,
) -> Option<AdapterOutcome> {
    let accepted_escape = event.vk == 0x1B
        && event.transition == KeyTransition::Down
        && event.provenance != InputProvenance::SelfInjected
        && (event.provenance != InputProvenance::ExternalInjected || accept_external_injected);
    let mut out = escape.process_with_navigation(
        event,
        accept_external_injected,
        modifiers,
        allow_navigation,
    );
    if accepted_escape {
        let lifecycle_intents = adapter.request_radial_close();
        if !lifecycle_intents.is_empty() {
            let mut routed = out.take().unwrap_or_else(AdapterOutcome::pass);
            if !routed.consume {
                routed.consume = escape.claim_without_session(event, accept_external_injected);
            }
            for intent in lifecycle_intents {
                if !routed.intents.contains(&intent) {
                    routed.intents.push(intent);
                }
            }
            out = Some(routed);
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct ServiceNotice {
    /// Generation of a related edge or an immediate GPUI launcher press.
    /// Shared tap/hold intents are correlated by the radial reducer instead.
    pub related_generation: Option<u64>,
    pub recovery: Option<crate::screen_draw::ScreenDrawRecoveryAdmission>,
    pub intents: Vec<InvocationIntent>,
    pub error: Option<String>,
    pub action: Option<RelatedAction>,
    pub cancellation: Option<LifecycleCancellation>,
}

impl ServiceNotice {
    /// Main consumes this admission once; its hook-captured lifetime is never
    /// replaced by the session currently active when the notice is dequeued.
    pub fn take_screen_draw_recovery(
        &mut self,
        bridge: &crate::screen_draw::ScreenDrawRecoveryBridge,
    ) -> Option<crate::screen_draw::ScreenDrawRecoveryIntent> {
        self.recovery
            .take()
            .and_then(|admission| bridge.admit(admission.kind, Some(admission)))
    }
}

impl From<AdapterOutcome> for ServiceNotice {
    fn from(outcome: AdapterOutcome) -> Self {
        Self {
            related_generation: None,
            recovery: outcome.recovery,
            intents: outcome.intents,
            error: None,
            action: None,
            cancellation: None,
        }
    }
}

/// Completion of an input-route transition. Success is published only after
/// the hook applied the new admission policy and any previously claimed key
/// cycle has reached its matching release.
pub struct RouteHandoff {
    policy_applied: std::sync::mpsc::Receiver<Result<(), String>>,
    completion: std::sync::mpsc::Receiver<Result<(), String>>,
    playback: Option<std::cell::RefCell<playback_shortcuts::PlaybackShortcutReplacementTicket>>,
}

impl RouteHandoff {
    /// Confirms the new policy is installed even when an already-owned key
    /// cycle still needs its matching release before the route is drained.
    pub fn try_policy_applied(&self) -> Option<Result<(), String>> {
        match self.policy_applied.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                "launcher route policy channel closed before acknowledgement".into(),
            )),
        }
    }

    /// Confirms policy installation and release of any previously-owned key
    /// cycle. Legacy admission must wait for this acknowledgement.
    pub fn try_complete(&self) -> Option<Result<(), String>> {
        match self.completion.try_recv() {
            Ok(Ok(())) => {
                let Some(ticket) = &self.playback else { return Some(Ok(())); };
                // The hook stages its exact reducer before acknowledging the
                // policy. Only the drained receipt may reopen playback.
                Some(match ticket.borrow_mut().try_complete() {
                    Some(Ok(_)) => Ok(()),
                    _ => Err("Playback shortcut reload was not acknowledged.".into()),
                })
            }
            Ok(Err(error)) => Some(Err(error)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                "launcher route handoff channel closed before acknowledgement".into(),
            )),
        }
    }
}

#[derive(Default)]
struct StartupCancellation {
    cancelled: std::sync::atomic::AtomicBool,
    worker_thread_id: std::sync::atomic::AtomicU32,
}

impl StartupCancellation {
    fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }
}

fn cancellable_startup_install<T, E>(
    control: &StartupCancellation,
    install: impl FnOnce() -> Result<T, E>,
    cleanup: impl FnOnce(T),
) -> Result<Option<T>, E> {
    if control.is_cancelled() {
        return Ok(None);
    }
    let installed = install()?;
    if control.is_cancelled() {
        cleanup(installed);
        Ok(None)
    } else {
        Ok(Some(installed))
    }
}

#[derive(Default)]
struct PendingRouteHandoffs {
    acknowledgements: Vec<std::sync::mpsc::SyncSender<Result<(), String>>>,
}

impl PendingRouteHandoffs {
    fn applied(
        &mut self,
        owned_cycle: bool,
        policy_acknowledgement: std::sync::mpsc::SyncSender<Result<(), String>>,
        acknowledgement: std::sync::mpsc::SyncSender<Result<(), String>>,
    ) {
        let _ = policy_acknowledgement.send(Ok(()));
        if owned_cycle {
            self.acknowledgements.push(acknowledgement);
        } else {
            let _ = acknowledgement.send(Ok(()));
        }
    }

    fn acknowledge_if_drained(&mut self, owned_cycle: bool) -> bool {
        if owned_cycle || self.acknowledgements.is_empty() {
            return false;
        }
        for acknowledgement in self.acknowledgements.drain(..) {
            let _ = acknowledgement.send(Ok(()));
        }
        true
    }
}

fn publish_route_handoff_before_wake(
    pending: &mut PendingRouteHandoffs,
    owned_cycle: bool,
    policy_acknowledgement: std::sync::mpsc::SyncSender<Result<(), String>>,
    acknowledgement: std::sync::mpsc::SyncSender<Result<(), String>>,
    wake: &std::sync::mpsc::Sender<()>,
) {
    pending.applied(owned_cycle, policy_acknowledgement, acknowledgement);
    let _ = wake.send(());
}

/// Owner of the one low-level launcher route. Ordinary hotkeys remain on the
/// legacy listener. The observer is also retained for Paste Sequence sessions
/// when radial menus are disabled.
pub struct LauncherInvocationService {
    notices: std::sync::mpsc::Receiver<ServiceNotice>,
    playback_shortcuts: Option<std::sync::Arc<playback_shortcuts::PlaybackShortcutBridge>>,
    #[cfg(all(windows, not(test)))]
    commands: std::sync::mpsc::Sender<(u64, ServiceCommand)>,
    #[cfg(all(windows, not(test)))]
    thread_id: u32,
    #[cfg(all(windows, not(test)))]
    join: Option<std::thread::JoinHandle<()>>,
    #[cfg(all(windows, not(test)))]
    reap_permit: Option<crate::thread_reaper::ReapPermit>,
    #[cfg(all(windows, not(test)))]
    stopped: std::sync::mpsc::Receiver<()>,
    #[cfg(all(windows, not(test)))]
    command_sequence: std::sync::atomic::AtomicU64,
    #[cfg(all(windows, not(test)))]
    invalid_commands: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(all(windows, not(test)))]
    lifecycle: std::sync::Arc<std::sync::atomic::AtomicU8>,
}

struct PlaybackShortcutHook {
    reducer: playback_shortcuts::PlaybackShortcutReducer,
    bridge: std::sync::Arc<playback_shortcuts::PlaybackShortcutBridge>,
    generation: playback_shortcuts::PlaybackShortcutGeneration,
    replacement: Option<playback_shortcuts::PreparedPlaybackShortcutReplacement>,
}

#[cfg(any(all(windows, not(test)), test))]
impl PlaybackShortcutHook {
    fn stage_route_reload(
        &mut self,
        reload: playback_shortcuts::PreparedPlaybackShortcutReplacement,
        observer: Option<u64>,
    ) -> Result<(), String> {
        let playback_shortcuts::PreparedPlaybackShortcutReplacement { receipt, reply, .. } = reload;
        let bridge = self.bridge.clone();
        // Routes are unchanged. Preserve held keys and accepted releases in
        // this reducer while retiring scopes and notices from its old revision.
        if self.replacement.is_some()
            || observer != Some(self.generation.observer)
            || self.generation != receipt.previous.generation
            || self.reducer.routes() != receipt.previous.routes.as_slice()
            || receipt.installed.routes != receipt.previous.routes
            || !bridge.stage_replacement(&receipt, || self.generation = receipt.installed.generation)
        {
            return Err("The playback shortcut installation changed during reload.".into());
        }
        reply.send(Ok(receipt)).map_err(|_| "The playback reload receipt was abandoned.".into())
    }

    fn retire(&mut self, reason: LifecycleCancellation, held: impl Fn(u32) -> bool) {
        self.bridge.invalidate();
        if let Some(replacement) = self.replacement.take() {
            Self::reject_retired_replacement(replacement);
        }
        // An orderly stop still lets this observer drain accepted releases.
        if reason != LifecycleCancellation::Shutdown && !reason.preserves_input_continuity() {
            self.reducer.rebase_after_discontinuity(held);
        }
    }

    fn queue_replacement(&mut self, replacement: playback_shortcuts::PreparedPlaybackShortcutReplacement) -> bool {
        if self.generation != replacement.receipt.previous.generation || self.replacement.is_some() {
            Self::reject_retired_replacement(replacement);
            return false;
        }
        self.replacement = Some(replacement);
        true
    }

    fn reject_retired_replacement(replacement: playback_shortcuts::PreparedPlaybackShortcutReplacement) {
        let _ = replacement.reply.send(Err(playback_shortcuts::PlaybackShortcutReplacementError::Unavailable(
            "The playback shortcut observer changed during replacement.".into(),
        )));
    }

    fn settle_replacement(&mut self, owned: bool, observer: Option<u64>, held: impl Fn(u32) -> bool) -> bool {
        if owned {
            return false;
        }
        let Some(replacement) = self.replacement.take() else { return false; };
        if observer != Some(replacement.receipt.previous.generation.observer) {
            Self::reject_retired_replacement(replacement);
            return true;
        }
        let playback_shortcuts::PreparedPlaybackShortcutReplacement { receipt, mut reducer, reply } = replacement;
        reducer.rebase_after_discontinuity(held);
        let generation = receipt.installed.generation;
        let bridge = self.bridge.clone();
        let staged = bridge.stage_replacement(&receipt, || {
            self.reducer = reducer;
            self.generation = generation;
        });
        let result = if staged { Ok(receipt) }
            else { Err(playback_shortcuts::PlaybackShortcutReplacementError::Unavailable(
                "Playback shortcut replacement lost its exact request.".into(),
            )) };
        let _ = reply.send(result);
        true
    }
}

#[cfg(any(all(windows, not(test)), test))]
fn process_playback_input(
    physical: &mut crate::paste_sequence::admission::PhysicalPasteReducer,
    physical_bridge: &std::sync::Arc<crate::paste_sequence::admission::PasteAdmissionBridge>,
    shortcut: Option<&mut PlaybackShortcutHook>,
    event: KeyEvent,
    foreground: Option<crate::paste_sequence::admission::PasteFocus>,
    own_process: u32,
    eligible_owner: bool,
) -> bool {
    use playback_shortcuts::ShortcutAdmission;

    let shortcut_owned = shortcut.as_ref().is_some_and(|hook| hook.reducer.has_owned_cycle());
    let paste_consumed = physical.process(
        event, foreground, own_process, eligible_owner && !shortcut_owned, physical_bridge,
    );
    let admission = if !eligible_owner || paste_consumed {
        ShortcutAdmission::None
    } else if physical.has_owned_cycle() {
        // A distinct Cancel is still meaningful while a paste key drains.
        ShortcutAdmission::CancelOnly
    } else {
        ShortcutAdmission::All
    };
    let shortcut_consumed = shortcut.is_some_and(|hook| {
        hook.reducer.process(
            event, foreground, own_process, admission, hook.generation, &hook.bridge,
        )
    });
    paste_consumed || shortcut_consumed
}

#[cfg(all(windows, not(test)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum ServiceLifecycle {
    Running = 0,
    Stopping = 1,
    Stopped = 2,
}

#[cfg(all(windows, not(test)))]
impl ServiceLifecycle {
    fn load(value: &std::sync::atomic::AtomicU8) -> Self {
        match value.load(std::sync::atomic::Ordering::Acquire) {
            0 => Self::Running,
            1 => Self::Stopping,
            _ => Self::Stopped,
        }
    }
}

#[cfg(all(windows, not(test)))]
enum ServiceCommand {
    Feedback(InvocationEvent),
    Reload(
        InvocationConfig,
        Vec<RelatedBinding>,
        LifecycleCancellation,
        Option<playback_shortcuts::PreparedPlaybackShortcutReplacement>,
        std::sync::mpsc::SyncSender<Result<(), String>>,
        std::sync::mpsc::SyncSender<Result<(), String>>,
    ),
    ReplacePlayback(playback_shortcuts::PreparedPlaybackShortcutReplacement),
    Cancel(LifecycleCancellation),
    Exclusive(bool),
    ActiveMenu(Option<(SessionId, MenuId)>),
    Shutdown,
}

pub enum InvocationStartError {
    Unavailable(String),
    RetirementPending {
        message: String,
        retirement: InvocationRetirement,
    },
}

impl InvocationStartError {
    fn into_message(self) -> String {
        match self {
            Self::Unavailable(message) | Self::RetirementPending { message, .. } => message,
        }
    }
}

/// Proof tied to the exact worker transferred during failed startup.
pub struct InvocationRetirement(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl InvocationRetirement {
    pub fn retired(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    #[cfg(any(windows, test))]
    fn transfer(
        permit: crate::thread_reaper::ReapPermit,
        worker: std::thread::JoinHandle<()>,
    ) -> (Self, Result<(), crate::thread_reaper::ReapError>) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let retired = Arc::new(AtomicBool::new(false));
        let completed = Arc::clone(&retired);
        let transfer = permit.reap_with_callback(worker, move |_| {
            completed.store(true, Ordering::Release);
        });
        (Self(retired), transfer)
    }
}

impl LauncherInvocationService {
    /// Nonblocking health check for receipts owned by the live hook worker.
    pub fn is_running(&self) -> bool {
        #[cfg(all(windows, not(test)))]
        {
            ServiceLifecycle::load(&self.lifecycle) == ServiceLifecycle::Running
                && self.join.as_ref().is_some_and(|worker| !worker.is_finished())
        }
        #[cfg(any(not(windows), test))]
        { false }
    }
    pub fn start(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
    ) -> Result<Self, String> {
        Self::start_checked(config, related, owner, wake).map_err(InvocationStartError::into_message)
    }

    pub fn start_checked(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
    ) -> Result<Self, InvocationStartError> {
        Self::start_inner(config, related, owner, wake, None, None, false)
    }

    /// Start the existing passive observer with startup-validated playback
    /// controls. Playback routes are never added to the stock related list.
    pub fn start_playback_observer_checked(
        config: InvocationConfig,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        routes: Vec<playback_shortcuts::PlaybackShortcutRoute>,
        route_generation: u64,
    ) -> Result<Self, InvocationStartError> {
        if config.launcher_enabled || !config.item_inputs.is_empty() {
            return Err(InvocationStartError::Unavailable(
                "Playback shortcuts require a passive invocation observer.".into(),
            ));
        }
        Self::start_with_playback_checked(config, owner, wake, routes, route_generation)
    }

    /// Share the invocation hook with playback routes reserved by the frontend.
    pub fn start_with_playback_checked(
        config: InvocationConfig,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        routes: Vec<playback_shortcuts::PlaybackShortcutRoute>,
        route_generation: u64,
    ) -> Result<Self, InvocationStartError> {
        Self::start_with_stock_and_playback_checked(config, Vec::new(), owner, wake, None, routes, route_generation)
    }

    pub fn start_with_stock_and_playback_checked(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        recording_stop_bridge: Option<std::sync::Arc<crate::recording::RecordingStopHotkeyBridge>>,
        routes: Vec<playback_shortcuts::PlaybackShortcutRoute>,
        route_generation: u64,
    ) -> Result<Self, InvocationStartError> {
        let hook = Self::playback_hook(&wake, routes, route_generation)?;
        Self::start_inner(config, related, owner, wake, recording_stop_bridge, Some(hook), false)
    }

    /// GPUI also owns ordinary launcher presses when shared tap/hold is off.
    pub fn start_gpui_checked(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        recording_stop_bridge: std::sync::Arc<crate::recording::RecordingStopHotkeyBridge>,
        playback: Option<(Vec<playback_shortcuts::PlaybackShortcutRoute>, u64)>,
    ) -> Result<Self, InvocationStartError> {
        let hook = playback
            .map(|(routes, generation)| Self::playback_hook(&wake, routes, generation))
            .transpose()?;
        Self::start_inner(config, related, owner, wake, Some(recording_stop_bridge), hook, true)
    }

    fn playback_hook(
        wake: &std::sync::mpsc::Sender<()>,
        routes: Vec<playback_shortcuts::PlaybackShortcutRoute>,
        route_generation: u64,
    ) -> Result<PlaybackShortcutHook, InvocationStartError> {
        let reducer = playback_shortcuts::PlaybackShortcutReducer::new(routes, |_| false)
            .map_err(|error| InvocationStartError::Unavailable(error.into()))?;
        let bridge = std::sync::Arc::new(playback_shortcuts::PlaybackShortcutBridge::new(
            wake.clone(),
        ));
        let hook = PlaybackShortcutHook {
            reducer,
            bridge,
            generation: playback_shortcuts::PlaybackShortcutGeneration {
                observer: 0,
                routes: route_generation,
            },
            replacement: None,
        };
        Ok(hook)
    }

    pub fn start_with_stock_checked(
        config: InvocationConfig, related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        recording_stop_bridge: std::sync::Arc<crate::recording::RecordingStopHotkeyBridge>,
    ) -> Result<Self, InvocationStartError> {
        Self::start_inner(config, related, owner, wake, Some(recording_stop_bridge), None, false)
    }

    pub fn playback_shortcuts(&self) -> Option<std::sync::Arc<playback_shortcuts::PlaybackShortcutBridge>> {
        self.playback_shortcuts.clone()
    }

    /// Start an exact playback-only handoff on the existing observer. The
    /// candidate must already have passed the frontend's canonical reservations.
    pub fn begin_playback_replacement(
        &self,
        expected: &playback_shortcuts::PlaybackShortcutInstallation,
        routes: Vec<playback_shortcuts::PlaybackShortcutRoute>,
    ) -> Result<playback_shortcuts::PlaybackShortcutReplacementTicket, playback_shortcuts::PlaybackShortcutReplacementError> {
        use playback_shortcuts::PlaybackShortcutReplacementError::Unavailable;
        #[cfg(all(windows, not(test)))]
        {
            let bridge = self.playback_shortcuts().ok_or_else(|| Unavailable(
                "The observer does not own playback shortcut routes.".into(),
            ))?;
            let physical = crate::paste_sequence::admission::physical_paste_bridge();
            let observer = physical.live_observer_epoch();
            if observer != Some(expected.generation.observer) {
                let reason = "The expected playback observer changed.".to_owned();
                if bridge.installation().is_some_and(|installed| Some(installed.generation.observer) == observer) {
                    return Err(bridge.rejection(reason));
                }
                bridge.invalidate();
                return Err(Unavailable(reason));
            }
            let (replacement, ticket) = bridge.prepare_replacement(expected, routes)?;
            physical.invalidate_route_policy();
            self.send_command(ServiceCommand::ReplacePlayback(replacement)).map_err(Unavailable)?;
            Ok(ticket)
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (expected, routes);
            Err(Unavailable("Playback shortcut replacement requires the Windows native backend.".into()))
        }
    }

    pub fn start_with_recording_stop_bridge(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        bridge: std::sync::Arc<crate::recording::RecordingStopHotkeyBridge>,
    ) -> Result<Self, String> {
        Self::start_inner(config, related, owner, wake, Some(bridge), None, false)
            .map_err(InvocationStartError::into_message)
    }

    fn start_inner(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: std::sync::Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: std::sync::mpsc::Sender<()>,
        recording_stop_bridge: Option<std::sync::Arc<crate::recording::RecordingStopHotkeyBridge>>,
        playback_shortcuts: Option<PlaybackShortcutHook>,
        gpui_launcher: bool,
    ) -> Result<Self, InvocationStartError> {
        crate::paste_sequence::admission::physical_paste_bridge().install_wake(wake.clone());
        #[cfg(all(windows, not(test)))]
        {
            native_service::start(
                config, related, owner, wake, recording_stop_bridge, playback_shortcuts, gpui_launcher,
            )
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (config, related, owner, wake, recording_stop_bridge, playback_shortcuts, gpui_launcher);
            Err(InvocationStartError::Unavailable(
                "shared launcher invocation requires the Windows native backend".into(),
            ))
        }
    }
    pub fn try_recv(&self) -> Option<ServiceNotice> {
        self.notices.try_recv().ok()
    }
    pub fn feedback(&self, event: InvocationEvent) -> Result<(), String> {
        #[cfg(all(windows, not(test)))]
        {
            self.send_command(ServiceCommand::Feedback(event))
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = event;
            Ok(())
        }
    }
    pub fn begin_route_handoff(
        &self,
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        reason: LifecycleCancellation,
    ) -> Result<RouteHandoff, String> {
        crate::paste_sequence::admission::physical_paste_bridge().suspend_route_policy();
        let (policy_acknowledge, policy_applied) = std::sync::mpsc::sync_channel(1);
        let (acknowledge, completion) = std::sync::mpsc::sync_channel(1);
        #[cfg(all(windows, not(test)))]
        {
            let (reload, playback) = match self.playback_shortcuts() {
                Some(bridge) if reason.preserves_input_continuity() => {
                    LauncherInvocationAdapter::validate_config(&config)?;
                    let current = bridge.installation().ok_or("Playback shortcut routes are unavailable.")?;
                    let (reload, ticket) = bridge.prepare_replacement(&current, current.routes.clone())
                        .map_err(|_| "Could not fence playback shortcuts for reload.")?;
                    (Some(reload), Some(std::cell::RefCell::new(ticket)))
                }
                bridge => {
                    if let Some(bridge) = bridge { bridge.invalidate(); }
                    (None, None)
                }
            };
            self.send_command(ServiceCommand::Reload(
                config,
                related,
                reason,
                reload,
                policy_acknowledge,
                acknowledge,
            ))?;
            Ok(RouteHandoff {
                policy_applied,
                completion,
                playback,
            })
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (config, related, reason);
            let _ = policy_acknowledge.send(Ok(()));
            let _ = acknowledge.send(Ok(()));
            Ok(RouteHandoff {
                policy_applied,
                completion,
                playback: None,
            })
        }
    }
    pub fn cancel_lifecycle(&self, reason: LifecycleCancellation) -> Result<(), String> {
        #[cfg(all(windows, not(test)))]
        {
            self.send_command(ServiceCommand::Cancel(reason))
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = reason;
            Ok(())
        }
    }
    pub fn set_exclusive(&self, active: bool) -> Result<(), String> {
        #[cfg(all(windows, not(test)))]
        {
            self.send_command(ServiceCommand::Exclusive(active))
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = active;
            Ok(())
        }
    }
    pub fn set_active_menu(&self, active: Option<(SessionId, MenuId)>) -> Result<(), String> {
        #[cfg(all(windows, not(test)))]
        {
            self.send_command(ServiceCommand::ActiveMenu(active))
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = active;
            Ok(())
        }
    }
    #[cfg(all(windows, not(test)))]
    fn send_command(&self, command: ServiceCommand) -> Result<(), String> {
        if ServiceLifecycle::load(&self.lifecycle) != ServiceLifecycle::Running {
            return Err("launcher invocation service is stopping".into());
        }
        self.send_command_internal(command)
    }
    #[cfg(all(windows, not(test)))]
    fn send_command_internal(&self, command: ServiceCommand) -> Result<(), String> {
        let generation = self
            .command_sequence
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        self.commands
            .send((generation, command))
            .map_err(|_| "launcher invocation command channel closed".to_string())?;
        let result = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                native_service::WM_SERVICE_COMMAND,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            )
        }
        .map_err(|e| format!("failed to wake launcher invocation service: {e}"));
        if result.is_err() {
            self.invalid_commands
                .fetch_max(generation, std::sync::atomic::Ordering::AcqRel);
        }
        result
    }
    pub fn stop(&mut self) {
        if let Err(error) = self.stop_checked() {
            eprintln!("launcher invocation cleanup degraded: {error}");
        }
    }

    pub fn stop_checked(&mut self) -> Result<(), String> {
        if let Some(bridge) = self.playback_shortcuts() {
            bridge.invalidate();
        }
        crate::paste_sequence::admission::physical_paste_bridge().observer_live(false);
        #[cfg(all(windows, not(test)))]
        {
            if self.join.is_none() {
                return Ok(());
            }
            let mut failures = Vec::new();
            if ServiceLifecycle::load(&self.lifecycle) == ServiceLifecycle::Running {
                self.lifecycle.store(
                    ServiceLifecycle::Stopping as u8,
                    std::sync::atomic::Ordering::Release,
                );
                if let Err(error) = self.send_command_internal(ServiceCommand::Shutdown) {
                    failures.push(format!("shutdown command failed: {error}"));
                }
            }
            let stopped = self
                .stopped
                .recv_timeout(std::time::Duration::from_millis(1500))
                .is_ok();
            if let Some(j) = self.join.take() {
                if stopped || j.is_finished() {
                    if j.join().is_err() {
                        failures.push("launcher invocation worker panicked".to_owned());
                    }
                    self.reap_permit.take();
                } else {
                    if let Err(error) = self
                        .reap_permit
                        .take()
                        .expect("live invocation service owns a reaper permit")
                        .reap(j)
                    {
                        failures.push(format!("launcher invocation reaper failed: {error}"));
                    }
                    failures.push("launcher invocation worker missed its shutdown deadline".into());
                }
            }
            if failures.is_empty() {
                Ok(())
            } else {
                Err(failures.join("; "))
            }
        }
        #[cfg(any(not(windows), test))]
        {
            Ok(())
        }
    }
}
impl Drop for LauncherInvocationService {
    fn drop(&mut self) {
        self.stop()
    }
}

fn early_timer_rearm_delay_ms(deadline_ms: u64, now_ms: u64) -> Option<u32> {
    let remaining = deadline_ms.checked_sub(now_ms)?;
    (remaining > 0).then(|| remaining.min(u64::from(u32::MAX)) as u32)
}

#[cfg(all(windows, not(test)))]
mod native_service {
    use super::*;
    use crate::radial::acceptance_trace::HookDesktop;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::time::Instant;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    };
    use windows::Win32::System::StationsAndDesktops::{
        GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{PCWSTR, w};
    pub(super) const WM_SERVICE_COMMAND: u32 = WM_APP + 0x53;
    pub(super) const WM_HOOK_PUMP_PROBE: u32 = WM_APP + 0x54;
    const WM_PLAYBACK_RELEASE_DRAINED: u32 = WM_APP + 0x55;
    const LIFECYCLE_WINDOW_CLASS: PCWSTR = w!("MultiLauncherInvocationLifecycle");

    unsafe extern "system" fn lifecycle_window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(reason) = lifecycle_cancellation_for_message(message, wparam.0) {
            publish_lifecycle_cancellation(reason);
            return LRESULT(1);
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    unsafe extern "system" fn desktop_switch_callback(
        _: HWINEVENTHOOK,
        _: u32,
        _: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        publish_lifecycle_cancellation(LifecycleCancellation::DesktopUnavailable);
    }

    struct LifecycleWindow(HWND);

    impl Drop for LifecycleWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    struct SessionNotification(HWND);

    impl Drop for SessionNotification {
        fn drop(&mut self) {
            let _ = unsafe { WTSUnRegisterSessionNotification(self.0) };
        }
    }

    struct DesktopNotification(HWINEVENTHOOK);

    impl Drop for DesktopNotification {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }

    struct KeyboardHook(windows::Win32::UI::WindowsAndMessaging::HHOOK);

    impl Drop for KeyboardHook {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWindowsHookEx(self.0) };
        }
    }

    struct LifecycleSignals {
        // Field order is teardown order: stop callbacks, unregister the session
        // subscription, then retire the window that receives lifecycle messages.
        _desktop: DesktopNotification,
        _session: SessionNotification,
        _window: LifecycleWindow,
    }

    struct ServiceTimer {
        timer_id: usize,
        deadline_ms: u64,
    }

    impl ServiceTimer {
        fn cancel(mut self, expected_live: bool, context: &'static str) {
            kill_timer(self.timer_id, expected_live, context);
            self.timer_id = 0;
        }
    }

    impl Drop for ServiceTimer {
        fn drop(&mut self) {
            if self.timer_id != 0 {
                kill_timer(self.timer_id, true, "service timer guard drop");
                self.timer_id = 0;
            }
        }
    }

    struct HookCallbackTiming {
        started: Instant,
        primary: bool,
        down: bool,
        injected: bool,
    }

    impl HookCallbackTiming {
        fn new(transition: KeyTransition, injected: bool) -> Self {
            Self {
                started: Instant::now(),
                primary: false,
                down: transition != KeyTransition::Up,
                injected,
            }
        }
    }

    impl Drop for HookCallbackTiming {
        fn drop(&mut self) {
            acceptance_trace::emit(Event::HookCallback {
                primary: self.primary,
                down: self.down,
                injected: self.injected,
                elapsed_us: self.started.elapsed().as_micros().min(u64::MAX as u128) as u64,
            });
        }
    }

    impl LifecycleSignals {
        fn install() -> Result<Self, String> {
            static CLASS_REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
            let module =
                unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }
                    .map_err(|error| format!("lifecycle module handle unavailable: {error}"))?;
            let instance: HINSTANCE = module.into();
            CLASS_REGISTERED
                .get_or_init(|| {
                    let class = WNDCLASSW {
                        hInstance: instance,
                        lpszClassName: LIFECYCLE_WINDOW_CLASS,
                        lpfnWndProc: Some(lifecycle_window_proc),
                        ..Default::default()
                    };
                    if unsafe { RegisterClassW(&class) } == 0 {
                        Err(format!(
                            "failed to register invocation lifecycle window: {}",
                            windows::core::Error::from_win32()
                        ))
                    } else {
                        Ok(())
                    }
                })
                .clone()?;
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    LIFECYCLE_WINDOW_CLASS,
                    w!(""),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    instance,
                    None,
                )
            }
            .map_err(|error| format!("failed to create invocation lifecycle window: {error}"))?;
            let window = LifecycleWindow(hwnd);
            if let Err(error) =
                unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            {
                return Err(format!(
                    "failed to register invocation session notifications: {error}"
                ));
            }
            let session = SessionNotification(hwnd);
            let desktop_hook = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_DESKTOPSWITCH,
                    EVENT_SYSTEM_DESKTOPSWITCH,
                    None,
                    Some(desktop_switch_callback),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if desktop_hook.0.is_null() {
                return Err(format!(
                    "failed to register invocation desktop notifications: {}",
                    windows::core::Error::from_win32()
                ));
            }
            Ok(Self {
                _desktop: DesktopNotification(desktop_hook),
                _session: session,
                _window: window,
            })
        }
    }
    struct State {
        physical_paste: crate::paste_sequence::admission::PhysicalPasteReducer,
        playback_shortcuts: Option<PlaybackShortcutHook>,
        playback_release_sample_pending: bool,
        adapter: LauncherInvocationAdapter,
        owner: Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        recording_stop_bridge: Option<Arc<crate::recording::RecordingStopHotkeyBridge>>,
        notices: mpsc::Sender<ServiceNotice>,
        wake: mpsc::Sender<()>,
        epoch: Instant,
        primary_down: bool,
        timers: HashMap<InvocationId, ServiceTimer>,
        related: Vec<(RelatedBinding, bool)>,
        down: std::collections::HashSet<u32>,
        commands: mpsc::Receiver<(u64, ServiceCommand)>,
        invalid_commands: Arc<std::sync::atomic::AtomicU64>,
        shutdown_requested: bool,
        escape: EscapeOwnership,
        pending_handoffs: PendingRouteHandoffs,
        next_direct_id: u64,
        direct_owned: Option<DirectCycleOwnership>,
        item_owned: Option<DirectCycleOwnership>,
        item_primary_suppressed: bool,
        item_inputs: Vec<crate::radial::item_input::ItemInputBinding>,
        item_recognizer: crate::radial::item_input::ItemInputRecognizer,
        active_frame: Option<(SessionId, MenuId)>,
        session_epoch: u64,
    }
    static STATE: OnceLock<Mutex<Option<State>>> = OnceLock::new();
    fn publish_lifecycle_cancellation(reason: LifecycleCancellation) {
        let Some(lock) = STATE.get() else { return };
        let Ok(mut guard) = lock.lock() else { return };
        let Some(state) = guard.as_mut() else { return };
        let intents = cancel_lifecycle(state, reason);
        let _ = state.notices.send(ServiceNotice {
            related_generation: None,
            recovery: None,
            intents,
            error: None,
            action: None,
            cancellation: Some(reason),
        });
        acknowledge_handoffs_if_drained(state);
        let _ = state.wake.send(());
    }
    fn publish(state: &State, out: AdapterOutcome) {
        if out.recovery.is_some() || !out.intents.is_empty() {
            let mut notice = ServiceNotice::from(out);
            if state.adapter.ordinary_primary.is_some()
                && matches!(notice.intents.as_slice(), [InvocationIntent::ToggleLegacyLauncher { .. }])
            {
                notice.related_generation = Some(state.adapter.config().generation);
            }
            let _ = state.notices.send(notice);
            let _ = state.wake.send(());
        }
    }
    fn has_owned_input(state: &State) -> bool {
        state.physical_paste.has_owned_cycle()
            || has_owned_playback_shortcut(state)
            || state.adapter.has_owned_cycle()
            || state.escape.owned_provenance.is_some()
            || state.direct_owned.is_some()
            || state.item_owned.is_some()
    }
    fn has_owned_playback_shortcut(state: &State) -> bool {
        state
            .playback_shortcuts
            .as_ref()
            .is_some_and(|hook| hook.reducer.has_owned_cycle())
    }
    fn key_held(vk: u32) -> bool {
        // This sample only blocks already-held keys at baseline. Dispatch
        // comes exclusively from classified low-level hook edges.
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) < 0 }
    }
    fn cancel_lifecycle(state: &mut State, reason: LifecycleCancellation) -> Vec<InvocationIntent> {
        if let Some(hook) = &mut state.playback_shortcuts {
            hook.retire(reason, key_held);
        }
        cancel_other_inputs(state, reason)
    }
    fn cancel_other_inputs(state: &mut State, reason: LifecycleCancellation) -> Vec<InvocationIntent> {
        crate::paste_sequence::admission::physical_paste_bridge().invalidate();
        state
            .physical_paste
            .invalidate(reason.preserves_input_continuity());
        let mut intents = state.adapter.cancel_lifecycle(reason);
        for id in [
            state.escape.active_invocation(),
            state.direct_owned.map(|owned| owned.id),
            state.item_owned.map(|owned| owned.id),
        ]
        .into_iter()
        .flatten()
        {
            if !intents.iter().any(|intent| {
                matches!(intent, InvocationIntent::CancelRadialLifecycle { id: current, .. } if *current == id)
            }) {
                intents.push(InvocationIntent::CancelRadialLifecycle { id, reason });
            }
        }
        state.escape.cancel_session();
        if !reason.preserves_input_continuity() {
            state.escape.abandon_owned_cycle();
            state.direct_owned = None;
            state.item_owned = None;
            state.item_primary_suppressed = false;
            state.primary_down = false;
        }
        state.active_frame = None;
        state.session_epoch = state.session_epoch.wrapping_add(1);
        state.item_recognizer.clear();
        state.down.clear();
        for (_, latched) in &mut state.related {
            *latched = false;
        }
        let _ = update_timers(state, &intents);
        // A reducer owns at most one deadline, but drain defensively so an old
        // generation can never survive a lifecycle boundary.
        for (_, timer) in state.timers.drain() {
            timer.cancel(true, "lifecycle cancellation");
        }
        intents
    }
    unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code < 0 {
            return unsafe { CallNextHookEx(None, code, w, l) };
        };
        let data = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let transition = match w.0 as u32 {
            WM_KEYUP | WM_SYSKEYUP => KeyTransition::Up,
            WM_KEYDOWN | WM_SYSKEYDOWN => KeyTransition::Down,
            _ => return unsafe { CallNextHookEx(None, code, w, l) },
        };
        let injected = data.flags.contains(LLKHF_INJECTED);
        let mut callback_timing = HookCallbackTiming::new(transition, injected);
        if data.vkCode == 0x7A || data.vkCode == 0x87 {
            acceptance_trace::emit(Event::HookObserved {
                vk: data.vkCode,
                down: transition == KeyTransition::Down,
                injected: data.flags.contains(LLKHF_INJECTED),
            });
        }
        let Some(lock) = STATE.get() else {
            return unsafe { CallNextHookEx(None, code, w, l) };
        };
        with_hook_state(
            lock,
            |state| {
                let primary = vk_from_key(state.adapter.config().hotkey.key);
                callback_timing.primary = Some(data.vkCode) == primary;
                let transition = if Some(data.vkCode) == primary
                    && transition == KeyTransition::Down
                    && state.primary_down
                {
                    KeyTransition::Repeat
                } else {
                    transition
                };
                let provenance = classify_provenance(injected, data.dwExtraInfo);
                if Some(data.vkCode) == primary && (!state.adapter.gpui_launcher
                    || (provenance != InputProvenance::SelfInjected
                        && (provenance != InputProvenance::ExternalInjected
                            || state.adapter.config().accept_external_injected))) {
                    state.primary_down = transition != KeyTransition::Up
                }
                let key_event = KeyEvent {
                    vk: data.vkCode,
                    transition,
                    at: state.epoch.elapsed().as_millis() as u64,
                    provenance,
                };
                let foreground = crate::paste_sequence::admission::foreground_focus();
                let playback_allowed = !state.shutdown_requested
                    && state.active_frame.is_none()
                    && !state.adapter.has_owned_cycle()
                    && state.direct_owned.is_none()
                    && state.item_owned.is_none()
                    && state.escape.owned_provenance.is_none()
                    && matches!((state.owner)(), PriorityOwner::Launcher);
                if process_playback_input(
                    &mut state.physical_paste,
                    crate::paste_sequence::admission::physical_paste_bridge(),
                    state.playback_shortcuts.as_mut(),
                    key_event,
                    foreground,
                    std::process::id(),
                    playback_allowed,
                ) {
                    acknowledge_handoffs_if_drained(state);
                    if state.shutdown_requested && !has_owned_input(state) {
                        unsafe { PostQuitMessage(0) };
                    }
                    return HookDisposition::Consume;
                }
                if state.adapter.ordinary_primary == Some((key_event.vk, provenance)) {
                    let _ = state.adapter.process(key_event, PriorityOwner::ExclusiveTool);
                    acknowledge_handoffs_if_drained(state);
                    if state.shutdown_requested && !has_owned_input(state) {
                        unsafe { PostQuitMessage(0) };
                    }
                    return HookDisposition::Consume;
                }
                if Some(data.vkCode) == primary
                    && let Some(transition) = acceptance_trace_primary_transition(transition)
                {
                    acceptance_trace::emit(Event::HookPrimary {
                        transition,
                        provenance,
                        foreground_owner: acceptance_trace::foreground_owner(),
                    });
                }
                let at = state.epoch.elapsed().as_millis() as u64;
                if state.item_owned.is_some() {
                    state.item_recognizer.observe_owned_cycle_event(KeyEvent {
                        vk: data.vkCode,
                        transition,
                        at,
                        provenance,
                    });
                }
                if state.item_owned.is_some_and(|owned| {
                    owned.primary_key == data.vkCode
                        && owned.provenance == provenance
                        && transition != KeyTransition::Up
                }) {
                    return if state.item_primary_suppressed {
                        HookDisposition::Consume
                    } else {
                        HookDisposition::Forward
                    };
                }
                if transition == KeyTransition::Up
                    && state.direct_owned.is_some_and(|owned| {
                        owned.matches_release(KeyEvent {
                            vk: data.vkCode,
                            transition,
                            at,
                            provenance,
                        })
                    })
                {
                    let id = state
                        .direct_owned
                        .take()
                        .expect("matched direct ownership")
                        .id;
                    let _ = state.notices.send(ServiceNotice {
                        related_generation: None,
                        recovery: None,
                        intents: vec![InvocationIntent::TriggerReleased { id }],
                        error: None,
                        action: None,
                        cancellation: None,
                    });
                    let _ = state.wake.send(());
                }
                if transition == KeyTransition::Up
                    && state.item_owned.is_some_and(|owned| {
                        owned.matches_release(KeyEvent {
                            vk: data.vkCode,
                            transition,
                            at,
                            provenance,
                        })
                    })
                {
                    let id = state.item_owned.take().expect("matched item ownership").id;
                    let consume = std::mem::take(&mut state.item_primary_suppressed);
                    let _ = state.notices.send(ServiceNotice {
                        related_generation: None,
                        recovery: None,
                        intents: vec![InvocationIntent::TriggerReleased { id }],
                        error: None,
                        action: None,
                        cancellation: None,
                    });
                    let _ = state.wake.send(());
                    acknowledge_handoffs_if_drained(state);
                    if state.shutdown_requested && !has_owned_input(state) {
                        unsafe { PostQuitMessage(0) };
                    }
                    return if consume {
                        HookDisposition::Consume
                    } else {
                        HookDisposition::Forward
                    };
                }
                let key_event = KeyEvent {
                    vk: data.vkCode,
                    transition,
                    at,
                    provenance,
                };
                let accept_external_injected = state.adapter.config().accept_external_injected;
                let allow_navigation = state.active_frame.is_some();
                let navigation_modifiers = state.adapter.navigation_modifiers();
                if let Some(out) = route_escape_event(
                    &mut state.escape,
                    &mut state.adapter,
                    key_event,
                    accept_external_injected,
                    navigation_modifiers,
                    allow_navigation,
                ) {
                    let _ = retire_recording_stop_key_after_escape_route(
                        &mut state.related,
                        &mut state.down,
                        key_event,
                        accept_external_injected,
                    );
                    let consume = out.consume;
                    publish(state, out);
                    if consume {
                        return HookDisposition::Consume;
                    }
                    return HookDisposition::Forward;
                }
                if state.shutdown_requested {
                    let out = state.adapter.process(
                        KeyEvent {
                            vk: data.vkCode,
                            transition,
                            at,
                            provenance,
                        },
                        PriorityOwner::ExclusiveTool,
                    );
                    let consume = out.consume;
                    publish(state, out);
                    acknowledge_handoffs_if_drained(state);
                    if !has_owned_input(state) {
                        unsafe { PostQuitMessage(0) };
                    }
                    return if consume {
                        HookDisposition::Consume
                    } else {
                        HookDisposition::Forward
                    };
                }
                let current_owner = (state.owner)();
                let mut related_preempted = false;
                if provenance != InputProvenance::SelfInjected
                    && (provenance != InputProvenance::ExternalInjected
                        || state.adapter.config().accept_external_injected)
                {
                    if transition == KeyTransition::Up {
                        state.down.remove(&data.vkCode);
                    } else {
                        state.down.insert(data.vkCode);
                    }
                    let (selected, recording_stop_generation) = observe_related_hotkey_edges(
                        &mut state.related,
                        &state.down,
                        current_owner,
                        state.recording_stop_bridge.as_deref(),
                    );
                    if let Some(generation) = recording_stop_generation {
                        let _ = state.notices.send(ServiceNotice {
                            related_generation: Some(state.adapter.config().generation),
                            recovery: None,
                            intents: Vec::new(),
                            error: None,
                            action: Some(RelatedAction::RecordingStopGeneration(generation)),
                            cancellation: None,
                        });
                        let _ = state.wake.send(());
                    }
                    if let Some((_, action, related_primary)) =
                        selected.filter(|(_, action, _)| related_allowed(current_owner, action))
                    {
                        let mut intents = state.adapter.preempt();
                        let mut published_action = Some(action.clone());
                        let recovery = if matches!(action, RelatedAction::ScreenDrawEmergency) {
                            // This hook already made the physical priority decision.
                            // Do not reduce its lifetime to a later legacy boolean.
                            published_action = None;
                            state
                                .adapter
                                .admit_related_screen_draw_emergency(&action, current_owner)
                        } else {
                            None
                        };
                        if let RelatedAction::DirectMenu { menu_id, .. } = &action {
                            let id = InvocationId(state.next_direct_id);
                            state.next_direct_id =
                                state.next_direct_id.checked_add(1).unwrap_or(1_000_000);
                            state.direct_owned = Some(DirectCycleOwnership {
                                id,
                                primary_key: related_primary,
                                provenance,
                            });
                            intents.push(InvocationIntent::ToggleDirectMenu {
                                id,
                                menu_id: menu_id.clone(),
                                primary_key: related_primary,
                                provenance,
                                trigger_still_down: true,
                            });
                            published_action = None;
                        }
                        let _ = update_timers(state, &intents);
                        let _ = state.notices.send(ServiceNotice {
                            related_generation: Some(state.adapter.config().generation),
                            recovery,
                            intents,
                            error: None,
                            action: published_action,
                            cancellation: None,
                        });
                        let _ = state.wake.send(());
                        related_preempted = true;
                    }
                }
                let owner = if related_preempted {
                    PriorityOwner::ExclusiveTool
                } else {
                    current_owner
                };
                state.item_recognizer.transition(
                    unsafe { GetForegroundWindow() }.0 as isize,
                    state.session_epoch,
                    owner != PriorityOwner::Launcher,
                );
                if !related_preempted
                    && owner == PriorityOwner::Launcher
                    && state.item_owned.is_none()
                    && let Some(matched) = state.item_recognizer.process(
                        &state.item_inputs,
                        state.active_frame.as_ref().map(|(_, menu)| menu),
                        KeyEvent {
                            vk: data.vkCode,
                            transition,
                            at,
                            provenance,
                        },
                    )
                {
                    let id = InvocationId(state.next_direct_id);
                    state.next_direct_id = state.next_direct_id.checked_add(1).unwrap_or(1_000_000);
                    let trigger_still_down = matched.primary_key.is_some();
                    if let Some(primary_key) = matched.primary_key {
                        state.item_owned = Some(DirectCycleOwnership {
                            id,
                            primary_key,
                            provenance: matched.provenance,
                        });
                        state.item_primary_suppressed = matched.consume_current;
                    }
                    let source = match matched.binding.trigger {
                        crate::radial::item_input::ItemInputTrigger::Shortcut(_) => {
                            crate::commands::ActivationSource::RadialShortcut
                        }
                        crate::radial::item_input::ItemInputTrigger::Hotstring { .. } => {
                            crate::commands::ActivationSource::RadialHotstring
                        }
                    };
                    let consume = matched.consume_current;
                    let _ = state.notices.send(ServiceNotice {
                        related_generation: None,
                        recovery: None,
                        intents: vec![InvocationIntent::ActivateItem {
                            id,
                            menu_id: matched.binding.menu_id,
                            cell_id: matched.binding.cell_id,
                            gesture: matched.binding.gesture,
                            scope: matched.binding.scope,
                            source,
                            trigger_still_down,
                        }],
                        error: None,
                        action: None,
                        cancellation: None,
                    });
                    let _ = state.wake.send(());
                    if consume {
                        return HookDisposition::Consume;
                    }
                }
                let out = state.adapter.process(
                    KeyEvent {
                        vk: data.vkCode,
                        transition,
                        at,
                        provenance,
                    },
                    owner,
                );
                if state.adapter.ordinary_primary == Some((data.vkCode, provenance)) {
                    // This primary cannot also complete a later related chord.
                    state.down.remove(&data.vkCode);
                }
                if callback_timing.primary
                    && let Some(primary_transition) =
                        acceptance_trace_primary_transition(transition)
                {
                    let deadline_scheduled = out
                        .intents
                        .iter()
                        .any(|intent| matches!(intent, InvocationIntent::ScheduleDeadline { .. }));
                    let radial_intent = out.intents.iter().any(|intent| {
                        matches!(
                            intent,
                            InvocationIntent::OpenRadial { .. }
                                | InvocationIntent::CloseRadial { .. }
                        )
                    });
                    acceptance_trace::emit(Event::HookAdmission {
                        transition: primary_transition,
                        provenance,
                        owner: match current_owner {
                            PriorityOwner::Launcher => HookPriorityOwner::Launcher,
                            PriorityOwner::ScreenDrawRecovery(_) => {
                                HookPriorityOwner::ScreenDrawRecovery
                            }
                            PriorityOwner::ExclusiveTool => HookPriorityOwner::ExclusiveTool,
                        },
                        global_exclusive_owners: super::exclusive_owners(),
                        adapter_exclusive: state.adapter.is_exclusive(),
                        recovery: out.recovery.is_some(),
                        deadline_scheduled,
                        radial_intent,
                    });
                }
                let timer_error = update_timers(state, &out.intents);
                if let Some(error) = timer_error {
                    state.shutdown_requested = true;
                    let cancel = cancel_lifecycle(state, LifecycleCancellation::HookFailure);
                    let _ = state.notices.send(ServiceNotice {
                        related_generation: None,
                        recovery: None,
                        intents: cancel,
                        error: Some(error),
                        action: None,
                        cancellation: Some(LifecycleCancellation::HookFailure),
                    });
                    let _ = state.wake.send(());
                    unsafe { PostQuitMessage(0) };
                }
                let consume = out.consume;
                publish(state, out);
                acknowledge_handoffs_if_drained(state);
                if state.shutdown_requested && !has_owned_input(state) {
                    unsafe { PostQuitMessage(0) };
                }
                if consume {
                    HookDisposition::Consume
                } else {
                    HookDisposition::Forward
                }
            },
            || unsafe { CallNextHookEx(None, code, w, l) },
            || LRESULT(1),
        )
    }
    fn update_timers(state: &mut State, intents: &[InvocationIntent]) -> Option<String> {
        for intent in intents {
            match *intent {
                InvocationIntent::ScheduleDeadline { id, at, .. } => {
                    if let Some(timer) = state.timers.remove(&id) {
                        timer.cancel(true, "deadline replacement");
                    }
                    let delay = at
                        .saturating_sub(state.epoch.elapsed().as_millis() as u64)
                        .clamp(1, u32::MAX as u64) as u32;
                    let timer = unsafe { SetTimer(None, 0, delay, None) };
                    if timer == 0 {
                        return Some(format!("failed to schedule radial deadline for {}", id.0));
                    }
                    state.timers.insert(
                        id,
                        ServiceTimer {
                            timer_id: timer,
                            deadline_ms: at,
                        },
                    );
                    acceptance_trace::emit(Event::HookDeadline {
                        edge: HookDeadlineEdge::Scheduled,
                        invocation_id: id.0,
                        timer_id: timer as u64,
                        delay_ms: delay as u64,
                        radial_intent: false,
                        global_exclusive_owners: super::exclusive_owners(),
                    });
                }
                InvocationIntent::CancelDeadline { id } => {
                    if let Some(timer) = state.timers.remove(&id) {
                        let timer_id = timer.timer_id as u64;
                        timer.cancel(true, "deadline cancellation");
                        acceptance_trace::emit(Event::HookDeadline {
                            edge: HookDeadlineEdge::Cancelled,
                            invocation_id: id.0,
                            timer_id,
                            delay_ms: 0,
                            radial_intent: false,
                            global_exclusive_owners: super::exclusive_owners(),
                        });
                    }
                }
                _ => {}
            }
        }
        None
    }
    fn kill_timer(timer: usize, expected_live: bool, context: &'static str) {
        if let Err(error) = unsafe { KillTimer(None, timer) } {
            if expected_live {
                tracing::warn!(timer, %error, context, "failed to cancel launcher timer");
            } else {
                tracing::debug!(timer, %error, context, "launcher timer was already absent");
            }
        }
    }
    fn acknowledge_handoffs_if_drained(state: &mut State) {
        if has_owned_input(state) {
            return;
        }
        if state.pending_handoffs.acknowledge_if_drained(false) {
            let _ = state.wake.send(());
        }
        let Some(hook) = &mut state.playback_shortcuts else { return; };
        if hook.replacement.is_none() || state.playback_release_sample_pending {
            return;
        }
        // This can run inside the keyboard callback, before Win32 reflects
        // its just-observed Up in GetAsyncKeyState. Sample on the next pump.
        let posted = unsafe {
            PostThreadMessageW(GetCurrentThreadId(), WM_PLAYBACK_RELEASE_DRAINED, WPARAM(0), LPARAM(0))
        };
        if posted.is_ok() {
            state.playback_release_sample_pending = true;
        } else if let Some(replacement) = hook.replacement.take() {
            PlaybackShortcutHook::reject_retired_replacement(replacement);
            let _ = state.wake.send(());
        }
    }

    fn settle_playback_handoff(state: &mut State) {
        let owned = has_owned_input(state);
        let observer = crate::paste_sequence::admission::physical_paste_bridge().live_observer_epoch();
        if state.playback_shortcuts.as_mut()
            .is_some_and(|hook| hook.settle_replacement(owned, observer, key_held))
        {
            let _ = state.wake.send(());
        }
    }
    pub fn start(
        config: InvocationConfig,
        related: Vec<RelatedBinding>,
        owner: Arc<dyn Fn() -> PriorityOwner + Send + Sync>,
        wake: mpsc::Sender<()>,
        recording_stop_bridge: Option<Arc<crate::recording::RecordingStopHotkeyBridge>>,
        playback_shortcuts: Option<PlaybackShortcutHook>,
        gpui_launcher: bool,
    ) -> Result<LauncherInvocationService, InvocationStartError> {
        let playback_bridge = playback_shortcuts
            .as_ref()
            .map(|hook| Arc::clone(&hook.bridge));
        let (tx, notices) = mpsc::channel();
        let (commands, command_rx) = mpsc::channel();
        let invalid_commands = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let worker_invalid_commands = Arc::clone(&invalid_commands);
        let (setup_tx, setup_rx) = mpsc::sync_channel(1);
        let (stopped_tx, stopped) = mpsc::sync_channel(1);
        let lifecycle = Arc::new(std::sync::atomic::AtomicU8::new(
            ServiceLifecycle::Running as u8,
        ));
        let worker_lifecycle = Arc::clone(&lifecycle);
        let startup = Arc::new(StartupCancellation::default());
        let worker_startup = Arc::clone(&startup);
        let reap_permit = crate::thread_reaper::reserve().map_err(|error| {
            InvocationStartError::Unavailable(format!("failed to reserve invocation worker: {error}"))
        })?;
        let completion_notifier = reap_permit.completion_notifier();
        let join = std::thread::Builder::new()
            .name("launcher-invocation-hook".into())
            .spawn(move || {
                let _completion_notifier = completion_notifier;
                struct StoppedOnDrop {
                    stopped: Option<mpsc::SyncSender<()>>,
                    lifecycle: Arc<std::sync::atomic::AtomicU8>,
                }
                impl Drop for StoppedOnDrop {
                    fn drop(&mut self) {
                        self.lifecycle.store(
                            ServiceLifecycle::Stopped as u8,
                            std::sync::atomic::Ordering::Release,
                        );
                        if let Some(stopped) = self.stopped.take() {
                            let _ = stopped.send(());
                        }
                    }
                }
                let _stopped = StoppedOnDrop {
                    stopped: Some(stopped_tx),
                    lifecycle: worker_lifecycle,
                };
                let id = unsafe { GetCurrentThreadId() };
                worker_startup
                    .worker_thread_id
                    .store(id, std::sync::atomic::Ordering::Release);
                let mut queue_probe = MSG::default();
                let _ = unsafe { PeekMessageW(&mut queue_probe, None, 0, 0, PM_NOREMOVE) };
                if worker_startup.is_cancelled() {
                    return;
                }
                let lock = STATE.get_or_init(|| Mutex::new(None));
                let primary_vk = {
                    let Ok(mut slot) = lock.lock() else {
                        let _ = setup_tx.send(Err("launcher hook state poisoned".into()));
                        return;
                    };
                    if slot.is_some() {
                        let _ = setup_tx.send(Err("launcher hook already active".into()));
                        return;
                    }
                    let item_inputs = config.item_inputs.clone();
                    let primary_vk = vk_from_key(config.hotkey.key).unwrap_or_default();
                    let mut adapter = match LauncherInvocationAdapter::new(config) {
                        Ok(a) => a,
                        Err(e) => {
                            let _ = setup_tx.send(Err(e));
                            return;
                        }
                    };
                    adapter.gpui_launcher = gpui_launcher;
                    *slot = Some(State {
                        physical_paste: crate::paste_sequence::admission::PhysicalPasteReducer::with_escape_baseline(
                            crate::paste_sequence::admission::physical_baseline(),
                            crate::paste_sequence::admission::escape_baseline(),
                        ),
                        playback_shortcuts,
                        playback_release_sample_pending: false,
                        adapter,
                        owner,
                        recording_stop_bridge,
                        notices: tx,
                        wake,
                        epoch: Instant::now(),
                        primary_down: false,
                        timers: HashMap::new(),
                        related: related.into_iter().map(|v| (v, false)).collect(),
                        down: std::collections::HashSet::new(),
                        commands: command_rx,
                        invalid_commands: worker_invalid_commands,
                        shutdown_requested: false,
                        escape: EscapeOwnership::default(),
                        pending_handoffs: PendingRouteHandoffs::default(),
                        next_direct_id: 1_000_000,
                        direct_owned: None,
                        item_owned: None,
                        item_primary_suppressed: false,
                        item_inputs,
                        item_recognizer: Default::default(),
                        active_frame: None,
                        session_epoch: 0,
                    });
                    primary_vk
                };
                if worker_startup.is_cancelled() {
                    if let Ok(mut slot) = lock.lock() {
                        *slot = None;
                    }
                    return;
                }
                let lifecycle_signals = match LifecycleSignals::install() {
                    Ok(signals) => signals,
                    Err(error) => {
                        if let Ok(mut slot) = lock.lock() {
                            *slot = None;
                        }
                        let _ = setup_tx.send(Err(error));
                        return;
                    }
                };
                let hook_module = match unsafe { GetModuleHandleW(None) } {
                    Ok(module) => module,
                    Err(error) => {
                        if let Ok(mut slot) = lock.lock() {
                            *slot = None;
                        }
                        let _ = setup_tx
                            .send(Err(format!("launcher hook module lookup failed: {error}")));
                        return;
                    }
                };
                let hook = match cancellable_startup_install(
                    &worker_startup,
                    || unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hook_module, 0) },
                    |hook| {
                        let _ = unsafe { UnhookWindowsHookEx(hook) };
                    },
                ) {
                    Ok(Some(h)) => h,
                    Ok(None) => {
                        if let Ok(mut s) = lock.lock() {
                            *s = None
                        }
                        return;
                    }
                    Err(e) => {
                        if let Ok(mut s) = lock.lock() {
                            *s = None
                        }
                        let _ = setup_tx.send(Err(format!("launcher hook install failed: {e}")));
                        return;
                    }
                };
                let _hook = KeyboardHook(hook);
                // Rebase only after installation: keys pressed during window/
                // hook setup must not masquerade as a clean physical baseline.
                if let Ok(mut slot) = lock.lock()
                    && let Some(state) = slot.as_mut()
                {
                    if gpui_launcher {
                        state.primary_down = vk_from_key(state.adapter.config.hotkey.key).is_some_and(key_held);
                        for vk in [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C] {
                            state.adapter.modifiers.update(vk, key_held(vk));
                        }
                    }
                    state.physical_paste =
                        crate::paste_sequence::admission::PhysicalPasteReducer::with_escape_baseline(
                            crate::paste_sequence::admission::physical_baseline(),
                            crate::paste_sequence::admission::escape_baseline(),
                        );
                }
                let paste_bridge = crate::paste_sequence::admission::physical_paste_bridge();
                paste_bridge.observer_live(true);
                if let Ok(mut slot) = lock.lock()
                    && let Some(hook) = slot
                        .as_mut()
                        .and_then(|state| state.playback_shortcuts.as_mut())
                    && let Some(epoch) = paste_bridge.live_observer_epoch()
                {
                    hook.reducer.rebase_after_discontinuity(key_held);
                    hook.generation.observer = epoch;
                    hook.bridge.acknowledge_startup(playback_shortcuts::PlaybackShortcutInstallation {
                        generation: hook.generation,
                        routes: hook.reducer.routes().to_vec(),
                    });
                }
                acceptance_trace::emit(Event::HookServiceReady {
                    thread_id: id,
                    desktop: hook_thread_desktop(),
                    primary_vk,
                });
                let _ = setup_tx.send(Ok(id));
                let mut msg = MSG::default();
                let message_result = loop {
                    let result = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
                    if result <= 0 {
                        break result;
                    }
                    if msg.message == WM_HOOK_PUMP_PROBE {
                        acceptance_trace::emit(Event::HookPumpProbe {
                            probe_id: msg.wParam.0 as u64,
                        });
                    } else if msg.message == WM_PLAYBACK_RELEASE_DRAINED {
                        if let Ok(mut slot) = lock.lock()
                            && let Some(state) = slot.as_mut()
                        {
                            state.playback_release_sample_pending = false;
                            settle_playback_handoff(state);
                        }
                    } else if msg.message == WM_SERVICE_COMMAND {
                        if let Ok(mut s) = lock.lock()
                            && let Some(state) = s.as_mut()
                        {
                            while let Ok((generation, command)) = state.commands.try_recv() {
                                if !command_generation_is_valid(
                                    generation,
                                    state
                                        .invalid_commands
                                        .load(std::sync::atomic::Ordering::Acquire),
                                ) {
                                    continue;
                                }
                                match command {
                                    ServiceCommand::Feedback(event) => {
                                        let intents = state.adapter.feedback(event.clone());
                                        state.escape.feedback_correlated(
                                            &event,
                                            state.adapter.radial_lifecycle(),
                                        );
                                        let _ = update_timers(state, &intents);
                                        let _ = state.notices.send(ServiceNotice {
                                            related_generation: None,
                                            recovery: None,
                                            intents,
                                            error: None,
                                            action: None,
                                            cancellation: None,
                                        });
                                        let _ = state.wake.send(());
                                    }
                                    ServiceCommand::Reload(
                                        config,
                                        related,
                                        reason,
                                        reload,
                                        policy_acknowledgement,
                                        acknowledgement,
                                    ) => {
                                        let item_inputs = config.item_inputs.clone();
                                        let applied = LauncherInvocationAdapter::validate_config(&config).and_then(|()| {
                                            if let Some(reload) = reload {
                                                let hook = state.playback_shortcuts.as_mut()
                                                    .ok_or("The playback shortcut observer retired during reload.")?;
                                                hook.stage_route_reload(reload, crate::paste_sequence::admission::physical_paste_bridge().live_observer_epoch())?;
                                                Ok(cancel_other_inputs(state, reason))
                                            } else {
                                                Ok(cancel_lifecycle(state, reason))
                                            }
                                        });
                                        match applied {
                                            Ok(intents) => {
                                                if state.adapter.gpui_launcher && state.adapter.config.hotkey.key != config.hotkey.key {
                                                    state.primary_down = vk_from_key(config.hotkey.key).is_some_and(key_held);
                                                }
                                                state.adapter.config = config;
                                                state.related = related
                                                    .into_iter()
                                                    .map(|binding| (binding, false))
                                                    .collect();
                                                state.down.clear();
                                                state.item_inputs = item_inputs;
                                                state.item_recognizer.clear();
                                                let _ = update_timers(state, &intents);
                                                let _ = state.notices.send(ServiceNotice {
                                                    related_generation: None,
                                                    recovery: None,
                                                    intents,
                                                    error: None,
                                                    action: None,
                                                    cancellation: Some(reason),
                                                });
                                                let owned_cycle = has_owned_input(state);
                                                let wake = state.wake.clone();
                                                publish_route_handoff_before_wake(
                                                    &mut state.pending_handoffs,
                                                    owned_cycle,
                                                    policy_acknowledgement,
                                                    acknowledgement,
                                                    &wake,
                                                );
                                            }
                                            Err(error) => {
                                                let _ =
                                                    policy_acknowledgement.send(Err(error.clone()));
                                                let _ = acknowledgement.send(Err(error.clone()));
                                                let _ = state.notices.send(ServiceNotice {
                                                    related_generation: None,
                                                    recovery: None,
                                                    intents: vec![],
                                                    error: Some(error),
                                                    action: None,
                                                    cancellation: None,
                                                });
                                                let _ = state.wake.send(());
                                            }
                                        }
                                    }
                                    ServiceCommand::Cancel(reason) => {
                                        let intents = cancel_lifecycle(state, reason);
                                        let _ = state.notices.send(ServiceNotice {
                                            related_generation: None,
                                            recovery: None,
                                            intents,
                                            error: None,
                                            action: None,
                                            cancellation: Some(reason),
                                        });
                                        let _ = state.wake.send(());
                                        acknowledge_handoffs_if_drained(state);
                                    }
                                    ServiceCommand::ReplacePlayback(replacement) => {
                                        if let Some(hook) = &mut state.playback_shortcuts {
                                            if hook.queue_replacement(replacement) {
                                                settle_playback_handoff(state);
                                            } else {
                                                let _ = state.wake.send(());
                                            }
                                        } else {
                                            PlaybackShortcutHook::reject_retired_replacement(replacement);
                                            let _ = state.wake.send(());
                                        }
                                    }
                                    ServiceCommand::Exclusive(active) => {
                                        if active {
                                            state.item_recognizer.clear();
                                        }
                                        let intents = state.adapter.set_exclusive(active);
                                        let _ = update_timers(state, &intents);
                                        let _ = state.notices.send(ServiceNotice {
                                            related_generation: None,
                                            recovery: None,
                                            intents,
                                            error: None,
                                            action: None,
                                            cancellation: None,
                                        });
                                        let _ = state.wake.send(());
                                    }
                                    ServiceCommand::ActiveMenu(active) => {
                                        if state.active_frame != active {
                                            if active.is_some() {
                                                crate::paste_sequence::admission::physical_paste_bridge().invalidate();
                                            }
                                            state.active_frame = active;
                                            state.session_epoch =
                                                state.session_epoch.wrapping_add(1);
                                            state.item_recognizer.clear();
                                        }
                                    }
                                    ServiceCommand::Shutdown => {
                                        state.shutdown_requested = true;
                                        let intents = cancel_lifecycle(
                                            state,
                                            LifecycleCancellation::Shutdown,
                                        );
                                        let _ = state.notices.send(ServiceNotice {
                                            related_generation: None,
                                            recovery: None,
                                            intents,
                                            error: None,
                                            action: None,
                                            cancellation: Some(LifecycleCancellation::Shutdown),
                                        });
                                        let _ = state.wake.send(());
                                        if !has_owned_input(state) {
                                            unsafe { PostQuitMessage(0) }
                                        }
                                    }
                                }
                            }
                        }
                    } else if msg.message == WM_TIMER {
                        if let Ok(mut s) = lock.lock()
                            && let Some(state) = s.as_mut()
                        {
                            let timer = msg.wParam.0;
                            if let Some(id) = state
                                .timers
                                .iter()
                                .find_map(|(id, actual)| (actual.timer_id == timer).then_some(*id))
                            {
                                let at = state.epoch.elapsed().as_millis() as u64;
                                let deadline_ms = state
                                    .timers
                                    .get(&id)
                                    .map(|timer| timer.deadline_ms)
                                    .unwrap_or(at);
                                if let Some(delay_ms) =
                                    super::early_timer_rearm_delay_ms(deadline_ms, at)
                                {
                                    if let Some(timer) = state.timers.remove(&id) {
                                        timer.cancel(false, "early deadline timer rearm");
                                    }
                                    let rearmed = unsafe { SetTimer(None, 0, delay_ms, None) };
                                    if rearmed == 0 {
                                        let error = format!(
                                            "failed to re-arm early radial deadline for {}",
                                            id.0
                                        );
                                        state.shutdown_requested = true;
                                        let intents = cancel_lifecycle(
                                            state,
                                            LifecycleCancellation::HookFailure,
                                        );
                                        let _ = state.notices.send(ServiceNotice {
                                            related_generation: None,
                                            recovery: None,
                                            intents,
                                            error: Some(error),
                                            action: None,
                                            cancellation: Some(LifecycleCancellation::HookFailure),
                                        });
                                        let _ = state.wake.send(());
                                        unsafe { PostQuitMessage(0) };
                                        continue;
                                    }
                                    state.timers.insert(
                                        id,
                                        ServiceTimer {
                                            timer_id: rearmed,
                                            deadline_ms,
                                        },
                                    );
                                    acceptance_trace::emit(Event::HookDeadline {
                                        edge: HookDeadlineEdge::RearmedEarly,
                                        invocation_id: id.0,
                                        timer_id: rearmed as u64,
                                        delay_ms: u64::from(delay_ms),
                                        radial_intent: false,
                                        global_exclusive_owners: super::exclusive_owners(),
                                    });
                                    continue;
                                }
                                if let Some(timer) = state.timers.remove(&id) {
                                    timer.cancel(false, "one-shot timer fire");
                                }
                                let generation = state.adapter.config().generation;
                                let intents = state.adapter.deadline(id, at, generation);
                                acceptance_trace::emit(Event::HookDeadline {
                                    edge: HookDeadlineEdge::Fired,
                                    invocation_id: id.0,
                                    timer_id: timer as u64,
                                    delay_ms: 0,
                                    radial_intent: intents.iter().any(|intent| {
                                        matches!(
                                            intent,
                                            InvocationIntent::OpenRadial { .. }
                                                | InvocationIntent::CloseRadial { .. }
                                        )
                                    }),
                                    global_exclusive_owners: super::exclusive_owners(),
                                });
                                let _ = state.notices.send(ServiceNotice {
                                    related_generation: None,
                                    recovery: None,
                                    intents,
                                    error: None,
                                    action: None,
                                    cancellation: None,
                                });
                                let _ = state.wake.send(());
                            }
                        }
                    } else if let Some(reason) =
                        lifecycle_cancellation_for_message(msg.message, msg.wParam.0)
                    {
                        publish_lifecycle_cancellation(reason);
                    } else {
                        let _ = unsafe { TranslateMessage(&msg) };
                        unsafe { DispatchMessageW(&msg) };
                    }
                };
                let (shutdown_requested, primary_down, owned_input, pending_deadlines) = lock
                    .lock()
                    .ok()
                    .and_then(|slot| {
                        slot.as_ref().map(|state| {
                            (
                                state.shutdown_requested,
                                state.primary_down,
                                has_owned_input(state),
                                state.timers.len(),
                            )
                        })
                    })
                    .unwrap_or_default();
                acceptance_trace::emit(Event::HookServiceExit {
                    message_result,
                    shutdown_requested,
                    primary_down,
                    owned_input,
                    pending_deadlines,
                });
                let unexpected_exit = lock
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().map(|state| !state.shutdown_requested))
                    .unwrap_or(false);
                if unexpected_exit {
                    publish_lifecycle_cancellation(LifecycleCancellation::HookFailure);
                }
                drop(_hook);
                crate::paste_sequence::admission::physical_paste_bridge().observer_live(false);
                drop(lifecycle_signals);
                if let Ok(mut s) = lock.lock() {
                    if let Some(state) = s.as_mut() {
                        for (_, timer) in state.timers.drain() {
                            timer.cancel(true, "service teardown");
                        }
                    }
                    *s = None
                }
            })
            .map_err(|e| InvocationStartError::Unavailable(e.to_string()))?;
        match setup_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Ok(thread_id)) => Ok(LauncherInvocationService {
                notices,
                playback_shortcuts: playback_bridge,
                commands,
                thread_id,
                join: Some(join),
                reap_permit: Some(reap_permit),
                stopped,
                command_sequence: std::sync::atomic::AtomicU64::new(0),
                invalid_commands,
                lifecycle,
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(InvocationStartError::Unavailable(e))
            }
            Err(_) => {
                startup.cancel();
                let thread_id = startup
                    .worker_thread_id
                    .load(std::sync::atomic::Ordering::Acquire);
                if thread_id != 0 {
                    let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
                }
                let cleaned = stopped
                    .recv_timeout(std::time::Duration::from_millis(1500))
                    .is_ok();
                let (retirement, transfer) = InvocationRetirement::transfer(reap_permit, join);
                let message = if cleaned {
                    "launcher hook readiness timed out and was cancelled".to_string()
                } else {
                    "launcher hook readiness timed out; cancellation is still draining".to_string()
                };
                Err(InvocationStartError::RetirementPending {
                    message: transfer.err().map_or(message.clone(), |error| format!("{message}; {error}")),
                    retirement,
                })
            }
        }
    }

    fn hook_thread_desktop() -> HookDesktop {
        let thread_id = unsafe { GetCurrentThreadId() };
        let Ok(desktop) = (unsafe { GetThreadDesktop(thread_id) }) else {
            return HookDesktop::Unknown;
        };
        let mut name = [0u16; 64];
        let mut needed = 0u32;
        if unsafe {
            GetUserObjectInformationW(
                windows::Win32::Foundation::HANDLE(desktop.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                std::mem::size_of_val(&name) as u32,
                Some(&mut needed),
            )
        }
        .is_err()
        {
            return HookDesktop::Unknown;
        }
        let length = name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len());
        if String::from_utf16_lossy(&name[..length]).eq_ignore_ascii_case("Default") {
            HookDesktop::Default
        } else {
            HookDesktop::Other
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn invocation_startup_retirement_requires_exact_worker_join() {
        use std::sync::{Arc, mpsc};
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let (finish, wait_to_finish) = mpsc::channel();
        let permit = crate::thread_reaper::reserve().unwrap();
        let completion = permit.completion_notifier();
        let worker = std::thread::spawn(move || {
            let _completion = completion;
            wait_to_finish.recv().unwrap();
        });
        let (retirement, transfer) = InvocationRetirement::transfer(permit, worker);
        transfer.unwrap();
        assert!(!retirement.retired());
        finish.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !retirement.retired() {
            assert!(Instant::now() < deadline, "startup worker was not joined");
            std::thread::yield_now();
        }
        assert!(retirement.retired());
        let unproven = InvocationRetirement(Arc::new(AtomicBool::new(false)));
        assert!(!unproven.retired());
    }

    fn recovery_owner() -> super::PriorityOwner {
        let bridge = crate::screen_draw::ScreenDrawRecoveryBridge::default();
        bridge.stage_start();
        let lifetime = bridge.active_lifetime().unwrap();
        bridge.set_active(false);
        super::PriorityOwner::ScreenDrawRecovery(lifetime)
    }

    use super::*;

    #[test]
    fn early_native_deadline_timer_rearms_for_exact_remaining_time() {
        assert_eq!(early_timer_rearm_delay_ms(350, 345), Some(5));
        assert_eq!(early_timer_rearm_delay_ms(350, 349), Some(1));
        assert_eq!(early_timer_rearm_delay_ms(350, 350), None);
        assert_eq!(early_timer_rearm_delay_ms(350, 351), None);
        assert_eq!(
            early_timer_rearm_delay_ms(u64::from(u32::MAX) + 20, 0),
            Some(u32::MAX)
        );
    }

    fn cfg() -> InvocationConfig {
        InvocationConfig {
            launcher_enabled: true,
            hotkey: super::super::parse_hotkey("Shift+Alt+Win+End").unwrap(),
            threshold_ms: 350,
            generation: 4,
            context_token: 9,
            menu_id: MenuId::new("starter"),
            interaction: InteractionMode::StickyClick,
            accept_external_injected: true,
            item_inputs: Vec::new(),
        }
    }
    fn e(vk: u32, t: KeyTransition, at: u64) -> KeyEvent {
        KeyEvent {
            vk,
            transition: t,
            at,
            provenance: InputProvenance::Physical,
        }
    }

    fn external_e(vk: u32, t: KeyTransition, at: u64) -> KeyEvent {
        KeyEvent {
            vk,
            transition: t,
            at,
            provenance: InputProvenance::ExternalInjected,
        }
    }

    #[test]
    fn gpui_ordinary_launcher_owns_one_press_through_modifier_release_and_reload() {
        let mut config = cfg();
        config.launcher_enabled = false;
        config.hotkey = super::super::parse_hotkey("Ctrl+Alt+Shift+N").unwrap();
        let mut adapter = LauncherInvocationAdapter::new(config.clone()).unwrap();
        adapter.gpui_launcher = true;
        let owner = PriorityOwner::Launcher;
        for vk in [0xA2, 0xA4, 0xA0] {
            assert_eq!(adapter.process(e(vk, KeyTransition::Down, 0), owner), AdapterOutcome::pass());
        }
        let first = adapter.process(e(0x4E, KeyTransition::Down, 1), owner);
        assert!(first.consume);
        assert!(matches!(first.intents.as_slice(), [InvocationIntent::ToggleLegacyLauncher { .. }]));
        for vk in [0xA4, 0xA0, 0xA2] {
            assert_eq!(adapter.process(e(vk, KeyTransition::Up, 2), owner), AdapterOutcome::pass());
            let repeat = adapter.process(e(0x4E, KeyTransition::Repeat, 3), owner);
            assert!(repeat.consume && repeat.intents.is_empty());
        }
        assert_eq!(adapter.process(external_e(0x4E, KeyTransition::Up, 4), owner), AdapterOutcome::pass());
        config.hotkey = super::super::parse_hotkey("F2").unwrap();
        config.generation += 1;
        adapter.reload(config, LifecycleCancellation::SettingsReload).unwrap();
        assert!(adapter.has_owned_cycle());
        for transition in [KeyTransition::Repeat, KeyTransition::Up] {
            let out = adapter.process(e(0x4E, transition, 5), PriorityOwner::ExclusiveTool);
            assert!(out.consume && out.intents.is_empty());
        }
        assert!(!adapter.has_owned_cycle());
        assert_eq!(adapter.process(e(0x4E, KeyTransition::Down, 6), owner), AdapterOutcome::pass());
        assert!(adapter.process(e(0x71, KeyTransition::Down, 7), owner).consume);
    }

    #[test]
    fn gpui_ordinary_launcher_never_steals_typing_or_passive_observer_edges() {
        let mut config = cfg();
        config.launcher_enabled = false;
        config.hotkey = super::super::parse_hotkey("Ctrl+Alt+Shift+N").unwrap();
        for gpui in [false, true] {
            let mut adapter = LauncherInvocationAdapter::new(config.clone()).unwrap();
            adapter.gpui_launcher = gpui;
            let owner = PriorityOwner::Launcher;
            for vk in [0x4E, 0xA2, 0xA4, 0xA0] {
                assert_eq!(adapter.process(e(vk, KeyTransition::Down, 0), owner), AdapterOutcome::pass());
            }
            for transition in [KeyTransition::Repeat, KeyTransition::Up] {
                assert_eq!(adapter.process(e(0x4E, transition, 1), owner), AdapterOutcome::pass());
            }
            let mut injected = e(0x4E, KeyTransition::Down, 2);
            injected.provenance = InputProvenance::SelfInjected;
            assert_eq!(adapter.process(injected, owner), AdapterOutcome::pass());
            assert_eq!(adapter.process(e(0x4E, KeyTransition::Down, 3), PriorityOwner::ExclusiveTool), AdapterOutcome::pass());
            assert_eq!(adapter.process(e(0x4E, KeyTransition::Up, 4), owner), AdapterOutcome::pass());
            assert_eq!(adapter.process(e(0x4E, KeyTransition::Down, 5), owner).consume, gpui);
            assert_eq!(adapter.process(e(0x4E, KeyTransition::Up, 6), owner).consume, gpui);
            for vk in [0xA0, 0xA4, 0xA2] {
                adapter.process(e(vk, KeyTransition::Up, 7), owner);
            }
            assert_eq!(adapter.process(e(0x4E, KeyTransition::Down, 8), owner), AdapterOutcome::pass());
        }
    }

    #[test]
    fn acceptance_trace_omits_primary_repeat_edges() {
        assert_eq!(
            acceptance_trace_primary_transition(KeyTransition::Down),
            Some(PrimaryTransition::Press)
        );
        assert_eq!(
            acceptance_trace_primary_transition(KeyTransition::Up),
            Some(PrimaryTransition::Release)
        );
        assert_eq!(
            acceptance_trace_primary_transition(KeyTransition::Repeat),
            None
        );
    }

    fn active_lifecycle(id: InvocationId, session_id: SessionId) -> RadialLifecycle {
        RadialLifecycle::Active {
            id,
            menu_id: MenuId::new("starter"),
            context_token: id.0,
            interaction: InteractionMode::StickyClick,
            session_id,
            trigger_still_down: false,
        }
    }
    #[test]
    fn complex_chord_owns_primary_down_repeat_and_release_not_modifiers() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            assert!(
                !a.process(e(vk, KeyTransition::Down, 1), PriorityOwner::Launcher)
                    .consume
            )
        }
        let d = a.process(e(0x23, KeyTransition::Down, 2), PriorityOwner::Launcher);
        assert!(
            d.consume
                && matches!(
                    d.intents.as_slice(),
                    [InvocationIntent::ScheduleDeadline { .. }]
                )
        );
        assert!(
            a.process(e(0x23, KeyTransition::Repeat, 3), PriorityOwner::Launcher)
                .consume
        );
        assert!(
            !a.process(e(0xA4, KeyTransition::Up, 4), PriorityOwner::Launcher)
                .consume
        );
        assert!(
            a.process(e(0x23, KeyTransition::Up, 5), PriorityOwner::Launcher)
                .consume
        )
    }
    #[test]
    fn tap_and_hold_are_timestamped_once() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            a.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = a.process(e(0x23, KeyTransition::Down, 10), PriorityOwner::Launcher);
        let id = match down.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => panic!(),
        };
        assert!(matches!(
            a.process(e(0x23, KeyTransition::Up, 359), PriorityOwner::Launcher)
                .intents
                .as_slice(),
            [
                InvocationIntent::CancelDeadline { .. },
                InvocationIntent::ToggleLegacyLauncher { .. }
            ]
        ));
        let d = a.process(e(0x23, KeyTransition::Down, 500), PriorityOwner::Launcher);
        let id2 = match d.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => panic!(),
        };
        assert_ne!(id, id2);
        assert!(matches!(
            a.deadline(id2, 850, 4).as_slice(),
            [InvocationIntent::OpenRadial { .. }]
        ));
    }

    #[test]
    fn exact_shift_alt_win_end_chord_uses_fake_time_for_tap_and_hold() {
        for provenance in [InputProvenance::Physical, InputProvenance::ExternalInjected] {
            let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
            let event = |vk, transition, at| KeyEvent {
                vk,
                transition,
                at,
                provenance,
            };
            let modifiers = [0xA0, 0xA4, 0x5B]; // Shift, Alt, Windows.

            for (index, vk) in modifiers.iter().copied().enumerate() {
                assert!(
                    !adapter
                        .process(
                            event(vk, KeyTransition::Down, index as u64),
                            PriorityOwner::Launcher,
                        )
                        .consume
                );
            }
            let down_at = modifiers.len() as u64;
            let tap_down = adapter.process(
                event(0x23, KeyTransition::Down, down_at), // End.
                PriorityOwner::Launcher,
            );
            let tap_id = match tap_down.intents.as_slice() {
                [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
                other => panic!("unexpected exact-chord tap intents: {other:?}"),
            };
            let repeat = adapter.process(
                event(0x23, KeyTransition::Repeat, down_at + 1),
                PriorityOwner::Launcher,
            );
            assert!(repeat.consume && repeat.intents.is_empty());

            let threshold = adapter.config().threshold_ms;
            let tap_release_at = down_at + threshold - 1;
            let tap_release = adapter.process(
                event(0x23, KeyTransition::Up, tap_release_at),
                PriorityOwner::Launcher,
            );
            assert!(matches!(
                tap_release.intents.as_slice(),
                [InvocationIntent::CancelDeadline { id: cancelled }, InvocationIntent::ToggleLegacyLauncher { id: toggled }]
                    if *cancelled == tap_id && *toggled == tap_id
            ));
            for (index, vk) in modifiers.iter().copied().rev().enumerate() {
                let release = adapter.process(
                    event(vk, KeyTransition::Up, tap_release_at + index as u64 + 1),
                    PriorityOwner::Launcher,
                );
                assert!(!release.consume && release.intents.is_empty());
            }
            assert!(!adapter.has_owned_cycle());

            // A full release immediately admits a new exact chord cycle. At
            // the configured deadline, the held End key produces one radial
            // open and its later release cannot turn into a grid tap.
            let hold_start = tap_release_at + 10;
            for (index, vk) in modifiers.iter().copied().enumerate() {
                adapter.process(
                    event(vk, KeyTransition::Down, hold_start + index as u64),
                    PriorityOwner::Launcher,
                );
            }
            let hold_down_at = hold_start + modifiers.len() as u64;
            let hold_down = adapter.process(
                event(0x23, KeyTransition::Down, hold_down_at),
                PriorityOwner::Launcher,
            );
            let hold_id = match hold_down.intents.as_slice() {
                [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
                other => panic!("unexpected exact-chord hold intents: {other:?}"),
            };
            let hold = adapter.deadline(hold_id, hold_down_at + threshold, 4);
            assert!(matches!(
                hold.as_slice(),
                [InvocationIntent::OpenRadial { id, .. }] if *id == hold_id
            ));
            adapter.feedback(InvocationEvent::RadialSessionOpened {
                id: hold_id,
                session_id: SessionId::new("acceptance-session"),
            });
            let hold_release = adapter.process(
                event(0x23, KeyTransition::Up, hold_down_at + threshold + 1),
                PriorityOwner::Launcher,
            );
            assert!(matches!(
                hold_release.intents.as_slice(),
                [InvocationIntent::TriggerReleased { id }] if *id == hold_id
            ));
            assert!(
                !hold_release
                    .intents
                    .iter()
                    .any(|intent| matches!(intent, InvocationIntent::ToggleLegacyLauncher { .. }))
            );
            for (index, vk) in modifiers.iter().copied().rev().enumerate() {
                adapter.process(
                    event(
                        vk,
                        KeyTransition::Up,
                        hold_down_at + threshold + index as u64 + 2,
                    ),
                    PriorityOwner::Launcher,
                );
            }
            assert!(!adapter.has_owned_cycle());
        }
    }
    #[test]
    fn delayed_release_to_select_cancels_without_opening_a_late_surface() {
        let mut config = cfg();
        config.interaction = InteractionMode::ReleaseToSelect;
        let mut adapter = LauncherInvocationAdapter::new(config).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match down.intents.as_slice() {
            [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
            _ => unreachable!(),
        };
        let release = adapter.process(e(0x23, KeyTransition::Up, 900), PriorityOwner::Launcher);
        assert!(release.consume);
        assert!(matches!(
            release.intents.as_slice(),
            [
                InvocationIntent::CancelDeadline { id: cancelled },
                InvocationIntent::HoldCancelledBeforePresentation { id: cancelled_hold }
            ] if *cancelled == id && *cancelled_hold == id
        ));
        assert!(matches!(
            adapter.radial_lifecycle(),
            RadialLifecycle::Closed
        ));
    }
    #[test]
    fn consecutive_shared_holds_receive_unique_correlated_context_tokens() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let first = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let first_id = match first.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => panic!(),
        };
        let first_token = match adapter.deadline(first_id, 351, 4).as_slice() {
            [InvocationIntent::OpenRadial { context_token, .. }] => *context_token,
            _ => panic!(),
        };
        let first_session = SessionId::new("first-session");
        adapter.feedback(InvocationEvent::RadialSessionOpened {
            id: first_id,
            session_id: first_session.clone(),
        });
        adapter.process(e(0x23, KeyTransition::Up, 400), PriorityOwner::Launcher);
        assert!(matches!(
            adapter.request_radial_close().as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &first_session
        ));
        adapter.feedback(InvocationEvent::RadialSessionClosed { id: first_id });
        let second = adapter.process(e(0x23, KeyTransition::Down, 500), PriorityOwner::Launcher);
        let second_id = match second.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => panic!(),
        };
        let second_token = match adapter.deadline(second_id, 850, 4).as_slice() {
            [InvocationIntent::OpenRadial { context_token, .. }] => *context_token,
            _ => panic!(),
        };
        assert_eq!(first_token, first_id.0);
        assert_eq!(second_token, second_id.0);
        assert_ne!(first_token, second_token);
    }
    #[test]
    fn reload_invalidates_old_generation_and_drains_release() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            a.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let d = a.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match d.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => panic!(),
        };
        let mut c = cfg();
        c.generation = 5;
        assert!(matches!(
            a.reload(c, LifecycleCancellation::SettingsReload)
                .unwrap()
                .as_slice(),
            [InvocationIntent::CancelDeadline { .. }]
        ));
        assert!(a.deadline(id, 351, 4).is_empty());
        assert!(
            a.process(e(0x23, KeyTransition::Up, 4), PriorityOwner::Launcher)
                .consume
        )
    }
    #[test]
    fn disabling_admission_on_reload_retains_the_consumed_release() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher)
                .consume
        );
        let mut disabled = cfg();
        disabled.launcher_enabled = false;
        disabled.generation += 1;
        adapter
            .reload(disabled, LifecycleCancellation::FeatureDisabled)
            .unwrap();
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 3), PriorityOwner::Launcher)
                .consume
        );
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Down, 4), PriorityOwner::Launcher)
                .consume
        );
    }
    #[test]
    fn direct_only_mode_never_claims_the_legacy_launcher_chord() {
        let mut config = cfg();
        config.launcher_enabled = false;
        let mut adapter = LauncherInvocationAdapter::new(config).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            assert!(
                !adapter
                    .process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher)
                    .consume
            );
        }
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher)
                .consume
        );
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Up, 2), PriorityOwner::Launcher)
                .consume
        );
    }
    #[test]
    fn admitted_recovery_notice_keeps_its_identity_without_allocating_a_launcher_invocation() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut admissions = Vec::new();
        for cycle in 0..2 {
            let down = adapter.process(
                e(0x23, KeyTransition::Down, cycle * 10 + 1),
                recovery_owner(),
            );
            assert!(down.consume && down.intents.is_empty());
            let notice = ServiceNotice::from(down);
            admissions.push(notice.recovery.unwrap());
            assert!(notice.intents.is_empty() && notice.action.is_none() && notice.error.is_none());
            let repeat = adapter.process(
                e(0x23, KeyTransition::Repeat, cycle * 10 + 2),
                recovery_owner(),
            );
            assert!(repeat.consume && repeat.recovery.is_none());
            let up = adapter.process(e(0x23, KeyTransition::Up, cycle * 10 + 3), recovery_owner());
            assert!(up.consume && up.recovery.is_none());
        }
        assert_eq!(
            admissions
                .iter()
                .map(|admission| admission.serial)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        let normal = adapter.process(e(0x23, KeyTransition::Down, 30), PriorityOwner::Launcher);
        assert!(normal.recovery.is_none());
        assert!(matches!(
            normal.intents.as_slice(),
            [InvocationIntent::ScheduleDeadline {
                id: InvocationId(1),
                ..
            }]
        ));
    }

    #[test]
    fn recovery_admission_serial_exhaustion_refuses_without_claiming_the_primary_cycle() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        adapter.next_recovery_serial = u64::MAX;
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let out = adapter.process(e(0x23, KeyTransition::Down, 1), recovery_owner());
        assert!(!out.consume && out.recovery.is_none() && out.intents.is_empty());
        assert!(!adapter.has_owned_cycle());
    }

    #[test]
    fn related_emergency_notice_retains_hook_lifetime_and_cannot_be_promoted_to_a_replacement() {
        let bridge = crate::screen_draw::ScreenDrawRecoveryBridge::default();
        bridge.stage_start();
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let first_owner = PriorityOwner::ScreenDrawRecovery(bridge.active_lifetime().unwrap());
        let admission = adapter
            .admit_related_screen_draw_emergency(&RelatedAction::ScreenDrawEmergency, first_owner)
            .unwrap();
        assert_eq!(
            admission.kind,
            crate::screen_draw::ScreenDrawRecoveryKind::Emergency
        );
        let mut queued = ServiceNotice {
            related_generation: None,
            recovery: Some(admission),
            intents: Vec::new(),
            error: None,
            action: None,
            cancellation: None,
        };
        bridge.replace_active_session();
        assert!(queued.take_screen_draw_recovery(&bridge).is_none());
        assert!(queued.recovery.is_none());
        assert!(queued.take_screen_draw_recovery(&bridge).is_none());
        let fresh_owner = PriorityOwner::ScreenDrawRecovery(bridge.active_lifetime().unwrap());
        let fresh = adapter
            .admit_related_screen_draw_emergency(&RelatedAction::ScreenDrawEmergency, fresh_owner)
            .unwrap();
        queued.recovery = Some(fresh);
        let intent = queued.take_screen_draw_recovery(&bridge).unwrap();
        assert_eq!(intent.admission, Some(fresh));
        assert_eq!(
            intent.kind,
            crate::screen_draw::ScreenDrawRecoveryKind::Emergency
        );
        assert!(fresh.serial > admission.serial);
        assert_eq!(
            adapter.next_id, 1,
            "emergencies do not consume launcher InvocationId"
        );
        for owner in [PriorityOwner::Launcher, PriorityOwner::ExclusiveTool] {
            assert!(
                adapter
                    .admit_related_screen_draw_emergency(&RelatedAction::ScreenDrawEmergency, owner)
                    .is_none()
            );
        }
        assert!(
            adapter
                .admit_related_screen_draw_emergency(&RelatedAction::ScreenDrawLaunch, fresh_owner)
                .is_none()
        );
        bridge.set_active(false);
    }

    #[test]
    fn provenance_and_screen_draw_priority_are_explicit() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            a.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut own = e(0x23, KeyTransition::Down, 1);
        own.provenance = InputProvenance::SelfInjected;
        assert!(!a.process(own, PriorityOwner::Launcher).consume);
        let recovery = a.process(e(0x23, KeyTransition::Down, 2), recovery_owner());
        assert!(recovery.recovery.is_some() && recovery.consume && recovery.intents.is_empty());
        let mut external = e(0x23, KeyTransition::Down, 3);
        external.provenance = InputProvenance::ExternalInjected;
        assert!(
            !a.process(external, PriorityOwner::Launcher).consume,
            "a different provenance cannot enter the physical recovery cycle"
        )
    }
    #[test]
    fn screen_draw_recovery_is_one_shot_and_drains_each_accepted_cycle() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let first = adapter.process(e(0x23, KeyTransition::Down, 1), recovery_owner());
        assert!(first.recovery.is_some() && first.consume);
        let mut external_up = e(0x23, KeyTransition::Up, 2);
        external_up.provenance = InputProvenance::ExternalInjected;
        let unrelated_up = adapter.process(external_up, recovery_owner());
        assert!(!unrelated_up.recovery.is_some() && !unrelated_up.consume);
        let mut external_repeat = e(0x23, KeyTransition::Repeat, 3);
        external_repeat.provenance = InputProvenance::ExternalInjected;
        let unrelated_repeat = adapter.process(external_repeat, recovery_owner());
        assert!(!unrelated_repeat.recovery.is_some() && !unrelated_repeat.consume);
        let repeat = adapter.process(e(0x23, KeyTransition::Repeat, 4), recovery_owner());
        assert!(!repeat.recovery.is_some() && repeat.consume);
        let release = adapter.process(e(0x23, KeyTransition::Up, 5), recovery_owner());
        assert!(!release.recovery.is_some() && release.consume);
        let second = adapter.process(e(0x23, KeyTransition::Down, 6), recovery_owner());
        assert!(second.recovery.is_some() && second.consume);
        assert_eq!(first.recovery.unwrap().serial, 1);
        assert_eq!(second.recovery.unwrap().serial, 2);
        assert_ne!(first.recovery, second.recovery);

        let mut self_injected = e(0x23, KeyTransition::Down, 7);
        self_injected.provenance = InputProvenance::SelfInjected;
        let mut provenance_adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            provenance_adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let ignored = provenance_adapter.process(self_injected, recovery_owner());
        assert!(!ignored.recovery.is_some() && !ignored.consume);

        let mut rejected_config = cfg();
        rejected_config.accept_external_injected = false;
        let mut rejected_external = LauncherInvocationAdapter::new(rejected_config).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            rejected_external.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut external = e(0x23, KeyTransition::Down, 8);
        external.provenance = InputProvenance::ExternalInjected;
        let ignored = rejected_external.process(external, recovery_owner());
        assert!(!ignored.recovery.is_some() && !ignored.consume);

        let mut externally_owned = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            externally_owned.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut external_down = e(0x23, KeyTransition::Down, 9);
        external_down.provenance = InputProvenance::ExternalInjected;
        assert!(
            externally_owned
                .process(external_down, recovery_owner())
                .recovery
                .is_some()
        );
        for transition in [KeyTransition::Repeat, KeyTransition::Up] {
            let physical = externally_owned.process(e(0x23, transition, 10), recovery_owner());
            assert!(!physical.recovery.is_some() && !physical.consume);
        }
        let mut external_up = e(0x23, KeyTransition::Up, 11);
        external_up.provenance = InputProvenance::ExternalInjected;
        assert!(
            externally_owned
                .process(external_up, recovery_owner())
                .consume
        );
    }
    #[test]
    fn recovery_modifier_repeats_and_represses_cannot_replace_the_held_cycle() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let owner = recovery_owner();
        for vk in [0xA0, 0xA4, 0x5B] {
            assert_eq!(
                adapter.process(e(vk, KeyTransition::Down, 0), owner),
                AdapterOutcome::pass()
            );
        }
        let first = adapter
            .process(e(0x23, KeyTransition::Down, 1), owner)
            .recovery
            .unwrap();
        let held = adapter.recovery_primary.unwrap();
        let next_id = adapter.next_id;
        for vk in [0xA0, 0xA4, 0x5B] {
            for transition in [
                KeyTransition::Down,
                KeyTransition::Repeat,
                KeyTransition::Up,
                KeyTransition::Down,
            ] {
                assert_eq!(
                    adapter.process(e(vk, transition, 2), owner),
                    AdapterOutcome::pass()
                );
                assert_eq!(adapter.recovery_primary, Some(held));
                assert!(adapter.owned.is_none());
                assert_eq!(adapter.next_id, next_id);
                assert_eq!(adapter.next_recovery_serial, first.serial + 1);
            }
        }
        assert!(adapter.modifiers.matches(&adapter.config.hotkey));
        // The shared claim boundary also refuses a different priority owner.
        assert_eq!(
            adapter.claim(
                3,
                0x23,
                InputProvenance::Physical,
                PriorityOwner::Launcher,
                true
            ),
            AdapterOutcome::pass()
        );
        let up = adapter.process(e(0x23, KeyTransition::Up, 4), owner);
        assert!(up.consume && up.recovery.is_none() && up.intents.is_empty());
        assert!(adapter.recovery_primary.is_none());
        let second = adapter.process(e(0x23, KeyTransition::Down, 5), owner);
        assert!(second.consume && second.intents.is_empty());
        assert_eq!(second.recovery.unwrap().serial, first.serial + 1);
    }

    #[test]
    fn recovery_cross_provenance_modifiers_keep_original_release_ownership() {
        for (primary_provenance, modifier_provenance) in [
            (InputProvenance::Physical, InputProvenance::ExternalInjected),
            (InputProvenance::ExternalInjected, InputProvenance::Physical),
        ] {
            let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
            let owner = recovery_owner();
            for vk in [0xA0, 0xA4, 0x5B] {
                adapter.process(e(vk, KeyTransition::Down, 0), owner);
            }
            let mut primary = e(0x23, KeyTransition::Down, 1);
            primary.provenance = primary_provenance;
            let first = adapter.process(primary, owner).recovery.unwrap();
            let held = adapter.recovery_primary;
            for transition in [
                KeyTransition::Up,
                KeyTransition::Down,
                KeyTransition::Repeat,
            ] {
                let mut modifier = e(0xA4, transition, 2);
                modifier.provenance = modifier_provenance;
                assert_eq!(adapter.process(modifier, owner), AdapterOutcome::pass());
                assert_eq!(adapter.modifiers.alt_left, transition != KeyTransition::Up);
                assert_eq!(adapter.recovery_primary, held);
            }
            let mut wrong_up = e(0x23, KeyTransition::Up, 3);
            wrong_up.provenance = modifier_provenance;
            assert_eq!(adapter.process(wrong_up, owner), AdapterOutcome::pass());
            assert_eq!(adapter.recovery_primary, held);
            primary.transition = KeyTransition::Up;
            assert!(adapter.process(primary, owner).consume);
            primary.transition = KeyTransition::Down;
            assert_eq!(
                adapter.process(primary, owner).recovery.unwrap().serial,
                first.serial + 1
            );
        }
    }

    #[test]
    fn primary_first_recovery_keeps_forwarded_release_after_modifier_completion() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let owner = recovery_owner();
        assert_eq!(
            adapter.process(e(0x23, KeyTransition::Down, 0), owner),
            AdapterOutcome::pass()
        );
        for vk in [0xA0, 0xA4] {
            assert_eq!(
                adapter.process(e(vk, KeyTransition::Down, 1), owner),
                AdapterOutcome::pass()
            );
        }
        let admitted = adapter.process(e(0x5B, KeyTransition::Down, 2), owner);
        assert!(!admitted.consume && admitted.intents.is_empty());
        let first = admitted.recovery.unwrap();
        assert!(!adapter.recovery_primary.unwrap().down_suppressed);
        for vk in [0xA0, 0xA4, 0x5B, 0x23] {
            let repeated = adapter.process(e(vk, KeyTransition::Repeat, 3), owner);
            assert_eq!(repeated, AdapterOutcome::pass());
        }
        assert_eq!(
            adapter.process(e(0x23, KeyTransition::Up, 4), owner),
            AdapterOutcome::pass()
        );
        let next = adapter.process(e(0x23, KeyTransition::Down, 5), owner);
        assert!(next.consume && next.intents.is_empty());
        assert_eq!(next.recovery.unwrap().serial, first.serial + 1);
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 6), owner)
                .consume
        );
    }

    #[test]
    fn recovery_held_cycle_survives_continuous_reload_and_ignores_excluded_modifier_edges() {
        let mut config = cfg();
        config.accept_external_injected = false;
        let mut adapter = LauncherInvocationAdapter::new(config.clone()).unwrap();
        let owner = recovery_owner();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), owner);
        }
        let first = adapter
            .process(e(0x23, KeyTransition::Down, 1), owner)
            .recovery
            .unwrap();
        let held = adapter.recovery_primary;
        for provenance in [
            InputProvenance::SelfInjected,
            InputProvenance::ExternalInjected,
        ] {
            let mut modifier = e(0xA4, KeyTransition::Up, 2);
            modifier.provenance = provenance;
            assert_eq!(adapter.process(modifier, owner), AdapterOutcome::pass());
            assert!(adapter.modifiers.alt_left);
        }
        config.generation += 1;
        assert!(
            adapter
                .reload(config, LifecycleCancellation::SettingsReload)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.recovery_primary, held);
        assert_eq!(
            adapter.process(e(0xA4, KeyTransition::Repeat, 3), PriorityOwner::Launcher),
            AdapterOutcome::pass()
        );
        assert_eq!(adapter.next_recovery_serial, first.serial + 1);
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 4), owner)
                .consume
        );
        let later_owner = recovery_owner();
        let later = adapter
            .process(e(0x23, KeyTransition::Down, 5), later_owner)
            .recovery
            .unwrap();
        assert_eq!(later.serial, first.serial + 1);
        let PriorityOwner::ScreenDrawRecovery(lifetime) = later_owner else {
            unreachable!()
        };
        assert_eq!(later.lifetime, lifetime);
        adapter.cancel_lifecycle(LifecycleCancellation::HookFailure);
        assert!(adapter.recovery_primary.is_none() && adapter.candidate_primary_down.is_none());
    }

    #[test]
    fn route_handoff_waits_for_old_release_and_new_admission_is_unambiguous() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher)
                .consume
        );
        let mut direct_only = cfg();
        direct_only.launcher_enabled = false;
        adapter
            .reload(direct_only, LifecycleCancellation::SettingsReload)
            .unwrap();
        assert!(
            adapter.has_owned_cycle(),
            "legacy route must still be deferred"
        );
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 3), PriorityOwner::Launcher)
                .consume
        );
        assert!(
            !adapter.has_owned_cycle(),
            "handoff can now be acknowledged"
        );
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Down, 4), PriorityOwner::Launcher)
                .consume,
            "a fresh chord belongs only to the newly admitted legacy route"
        );

        adapter
            .reload(cfg(), LifecycleCancellation::SettingsReload)
            .unwrap();
        assert!(!adapter.has_owned_cycle());
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Down, 6), PriorityOwner::Launcher)
                .consume,
            "after legacy retirement a fresh chord belongs only to the hook"
        );
    }
    #[test]
    fn route_handoff_ack_is_withheld_until_claimed_cycle_drains() {
        let mut pending = PendingRouteHandoffs::default();
        let (policy_acknowledge, policy_applied) = std::sync::mpsc::sync_channel(1);
        let (acknowledge, completion) = std::sync::mpsc::sync_channel(1);
        let (wake, woke) = std::sync::mpsc::channel();
        publish_route_handoff_before_wake(
            &mut pending,
            true,
            policy_acknowledge,
            acknowledge,
            &wake,
        );
        assert_eq!(woke.try_recv(), Ok(()));
        assert!(matches!(policy_applied.try_recv(), Ok(Ok(()))));
        assert!(matches!(
            completion.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        assert!(!pending.acknowledge_if_drained(true));
        assert!(pending.acknowledge_if_drained(false));
        assert!(matches!(completion.try_recv(), Ok(Ok(()))));
    }
    #[test]
    fn delayed_start_cancellation_clears_ownership_and_allows_restart() {
        use std::sync::atomic::AtomicBool;
        let active = std::sync::Arc::new(AtomicBool::new(false));
        let cancellation = std::sync::Arc::new(StartupCancellation::default());
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (resume_tx, resume_rx) = std::sync::mpsc::sync_channel(1);
        let install_active = std::sync::Arc::clone(&active);
        let cleanup_active = std::sync::Arc::clone(&active);
        let worker_cancel = std::sync::Arc::clone(&cancellation);
        let delayed = std::thread::spawn(move || {
            cancellable_startup_install(
                &worker_cancel,
                || {
                    entered_tx.send(()).unwrap();
                    resume_rx.recv().unwrap();
                    install_active.store(true, std::sync::atomic::Ordering::Release);
                    Ok::<_, ()>(())
                },
                |_| cleanup_active.store(false, std::sync::atomic::Ordering::Release),
            )
            .unwrap()
        });
        entered_rx.recv().unwrap();
        cancellation.cancel();
        resume_tx.send(()).unwrap();
        assert!(delayed.join().unwrap().is_none());
        assert!(!active.load(std::sync::atomic::Ordering::Acquire));

        let restart = StartupCancellation::default();
        let installed = cancellable_startup_install(
            &restart,
            || {
                active.store(true, std::sync::atomic::Ordering::Release);
                Ok::<_, ()>(())
            },
            |_| active.store(false, std::sync::atomic::Ordering::Release),
        )
        .unwrap();
        assert!(installed.is_some());
        assert!(active.load(std::sync::atomic::Ordering::Acquire));
        active.store(false, std::sync::atomic::Ordering::Release);
    }
    #[test]
    fn modifier_repeat_does_not_leave_a_phantom_modifier_after_release() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        a.process(e(0xA0, KeyTransition::Down, 0), PriorityOwner::Launcher);
        a.process(e(0xA0, KeyTransition::Repeat, 1), PriorityOwner::Launcher);
        a.process(e(0xA0, KeyTransition::Up, 2), PriorityOwner::Launcher);
        for vk in [0xA4, 0x5B] {
            a.process(e(vk, KeyTransition::Down, 3), PriorityOwner::Launcher);
        }
        assert!(
            !a.process(e(0x23, KeyTransition::Down, 4), PriorityOwner::Launcher)
                .consume
        );
    }
    #[test]
    fn exclusive_tool_cancels_pending_deadline() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            a.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        a.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        assert!(matches!(
            a.set_exclusive(true).as_slice(),
            [InvocationIntent::CancelDeadline { .. }]
        ));
    }
    #[test]
    fn primary_first_becomes_eligible_on_last_modifier_without_consuming_it() {
        let mut a = LauncherInvocationAdapter::new(cfg()).unwrap();
        assert!(
            !a.process(e(0x23, KeyTransition::Down, 0), PriorityOwner::Launcher)
                .consume
        );
        a.process(e(0xA0, KeyTransition::Down, 1), PriorityOwner::Launcher);
        a.process(e(0xA4, KeyTransition::Down, 2), PriorityOwner::Launcher);
        let outcome = a.process(e(0x5B, KeyTransition::Down, 3), PriorityOwner::Launcher);
        assert!(!outcome.consume);
        assert!(matches!(
            outcome.intents.as_slice(),
            [InvocationIntent::ScheduleDeadline { .. }]
        ));
        assert!(
            !a.process(e(0x23, KeyTransition::Up, 4), PriorityOwner::Launcher)
                .consume,
            "a primary down delivered before the modifiers requires a delivered up"
        );
    }
    #[test]
    fn bare_caps_lock_is_exact_and_altgr_is_right_alt_only() {
        let caps = super::super::parse_hotkey("CapsLock").unwrap();
        let mut down = std::collections::HashSet::from([0x14]);
        assert!(related_binding_eligible(&down, &caps));
        down.insert(0xA0);
        assert!(!related_binding_eligible(&down, &caps));
        let altgr = super::super::parse_hotkey("AltGr+End").unwrap();
        let mut right = std::collections::HashSet::from([0xA5, 0x23]);
        assert!(related_binding_eligible(&right, &altgr));
        right.remove(&0xA5);
        right.insert(0xA4);
        assert!(!related_binding_eligible(&right, &altgr));
    }
    #[test]
    fn every_owned_injection_tag_is_self_and_unknown_injection_is_external() {
        assert_eq!(
            classify_provenance(true, MULTI_LAUNCHER_INJECT_TAG),
            InputProvenance::SelfInjected
        );
        assert_eq!(
            classify_provenance(true, crate::mkmacro::input::MKMACRO_EXTRA_INFO),
            InputProvenance::SelfInjected
        );
        assert_eq!(
            classify_provenance(true, crate::mouse_gestures::service::MG_INJECT_TAG),
            InputProvenance::SelfInjected
        );
        assert_eq!(
            classify_provenance(true, 0xCAFE),
            InputProvenance::ExternalInjected
        );
    }
    #[test]
    fn failed_wake_invalidates_that_command_but_not_a_later_generation() {
        assert!(!command_generation_is_valid(8, 8));
        assert!(!command_generation_is_valid(7, 8));
        assert!(command_generation_is_valid(9, 8));
    }
    #[test]
    fn native_lifecycle_messages_map_without_touching_the_desktop() {
        assert_eq!(
            lifecycle_cancellation_for_message(POWER_BROADCAST_MESSAGE, POWER_SUSPEND_EVENT),
            Some(LifecycleCancellation::Suspend)
        );
        assert_eq!(
            lifecycle_cancellation_for_message(SESSION_CHANGE_MESSAGE, SESSION_LOCK_EVENT),
            Some(LifecycleCancellation::SessionLock)
        );
        assert_eq!(
            lifecycle_cancellation_for_message(POWER_BROADCAST_MESSAGE, 7),
            None
        );
        assert_eq!(lifecycle_cancellation_for_message(0, 0), None);
    }
    #[test]
    fn exclusive_owner_events_preserve_independent_lifecycles() {
        let owners = exclusive_owner_transition(0, ExclusiveOwner::MacroPlayback, true);
        let owners = exclusive_owner_transition(owners, ExclusiveOwner::VisualSelection, true);
        let owners = exclusive_owner_transition(owners, ExclusiveOwner::MacroPlayback, false);
        assert_eq!(owners, ExclusiveOwner::VisualSelection as u32);

        let owners = exclusive_owner_transition(owners, ExclusiveOwner::VisualSelection, false);
        let owners = exclusive_owner_transition(owners, ExclusiveOwner::CoordinatePick, true);
        assert_eq!(owners, ExclusiveOwner::CoordinatePick as u32);
        let owner = if owners != 0 {
            PriorityOwner::ExclusiveTool
        } else {
            PriorityOwner::Launcher
        };
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for (at, vk) in [0xA0, 0xA4, 0x5B].into_iter().enumerate() {
            let outcome = adapter.process(e(vk, KeyTransition::Down, at as u64), owner);
            assert!(outcome.intents.is_empty());
        }
        let direct_chord = adapter.process(e(0x23, KeyTransition::Down, 4), owner);
        assert!(!direct_chord.consume);
        assert!(direct_chord.intents.is_empty());

        let owners = exclusive_owner_transition(owners, ExclusiveOwner::CoordinatePick, false);
        assert_eq!(owners, 0);
    }
    #[test]
    fn higher_priority_action_cancels_pending_and_owned_release_is_drained_once() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        assert!(matches!(
            adapter.preempt().as_slice(),
            [InvocationIntent::CancelDeadline { .. }]
        ));
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 2), PriorityOwner::ExclusiveTool)
                .consume
        );
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Up, 3), PriorityOwner::ExclusiveTool)
                .consume
        );
    }
    #[test]
    fn escape_only_dismisses_an_active_radial() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        assert!(adapter.dismiss_active().is_empty());
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match down.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        adapter.deadline(id, 351, 4);
        assert!(matches!(
            adapter.dismiss_active().as_slice(),
            [InvocationIntent::CancelRadialLifecycle { .. }]
        ));
    }
    #[test]
    fn escape_provenance_and_down_repeat_up_are_balanced() {
        let mut escape = EscapeOwnership::default();
        let session_id = SessionId::new("active");
        escape.feedback_correlated(
            &InvocationEvent::RadialSessionOpened {
                id: InvocationId(7),
                session_id: session_id.clone(),
            },
            &active_lifecycle(InvocationId(7), session_id.clone()),
        );
        let mut own = e(0x1B, KeyTransition::Down, 1);
        own.provenance = InputProvenance::SelfInjected;
        assert!(
            !escape
                .process(own, true, Default::default())
                .unwrap()
                .consume
        );

        let down = escape
            .process(e(0x1B, KeyTransition::Down, 2), true, Default::default())
            .unwrap();
        assert!(down.consume);
        assert!(matches!(
            down.intents.as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(_)
            }]
        ));
        assert!(
            escape
                .process(e(0x1B, KeyTransition::Repeat, 3), true, Default::default())
                .unwrap()
                .consume
        );
        escape.feedback_correlated(
            &InvocationEvent::RadialSessionClosed {
                id: InvocationId(7),
            },
            &RadialLifecycle::Closed,
        );
        assert!(
            escape
                .process(e(0x1B, KeyTransition::Up, 4), true, Default::default())
                .unwrap()
                .consume
        );
        assert!(
            !escape
                .process(e(0x1B, KeyTransition::Up, 5), true, Default::default())
                .unwrap()
                .consume
        );
    }

    #[test]
    fn owned_navigation_key_is_correlated_and_balanced() {
        let mut ownership = EscapeOwnership::default();
        let session_id = crate::radial::model::SessionId::new("active");
        ownership.feedback_correlated(
            &InvocationEvent::RadialSessionOpened {
                id: InvocationId(8),
                session_id: session_id.clone(),
            },
            &active_lifecycle(InvocationId(8), session_id.clone()),
        );
        let down = ownership
            .process(
                e(0x27, KeyTransition::Down, 1),
                true,
                crate::radial::session::NavigationModifiers {
                    control: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(down.consume);
        assert!(matches!(
            down.intents.as_slice(),
            [InvocationIntent::Navigate {
                session_id: actual,
                command: crate::radial::session::NavigationCommand::Next,
                modifiers: crate::radial::session::NavigationModifiers { control: true, .. },
            }] if *actual == session_id
        ));
        assert!(
            ownership
                .process(e(0x27, KeyTransition::Repeat, 2), true, Default::default())
                .unwrap()
                .consume
        );
        assert!(
            ownership
                .process(e(0x27, KeyTransition::Up, 3), true, Default::default())
                .unwrap()
                .consume
        );
    }
    #[test]
    fn related_action_priorities_are_authoritative_and_direct_ids_are_retained() {
        assert!(
            related_priority(&RelatedAction::ScreenDrawEmergency)
                < related_priority(&RelatedAction::Quit)
        );
        assert!(
            related_priority(&RelatedAction::Quit)
                < related_priority(&RelatedAction::ScreenDrawLaunch)
        );
        let action = RelatedAction::DirectMenu {
            trigger_id: "tools-trigger".into(),
            menu_id: MenuId::new("tools"),
        };
        assert!(matches!(
            action,
            RelatedAction::DirectMenu { ref trigger_id, ref menu_id }
                if trigger_id == "tools-trigger" && menu_id.as_str() == "tools"
        ));
        assert!(!related_allowed(PriorityOwner::ExclusiveTool, &action));
        assert!(related_allowed(
            PriorityOwner::ExclusiveTool,
            &RelatedAction::Quit
        ));
    }

    #[test]
    fn recording_stop_shared_edge_freezes_generation_without_stealing_help_edge() {
        use std::sync::atomic::{AtomicU64, Ordering};

        let projection = std::sync::Arc::new(AtomicU64::new(0));
        let bridge = crate::recording::RecordingStopHotkeyBridge::default();
        bridge.attach_projection_for_test(&projection);
        let mut related = vec![
            (
                RelatedBinding {
                    hotkey: super::super::parse_hotkey("Ctrl+B").unwrap(),
                    action: RelatedAction::RecordingStop,
                },
                false,
            ),
            (
                RelatedBinding {
                    hotkey: super::super::parse_hotkey("Ctrl+A").unwrap(),
                    action: RelatedAction::Help,
                },
                false,
            ),
        ];
        let mut down = std::collections::HashSet::from([
            vk_from_key(Key::KeyA).unwrap(),
            vk_from_key(Key::KeyB).unwrap(),
        ]);
        let (selected, generation) = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        assert!(selected.is_none());
        assert!(generation.is_none());

        // While idle, the recorder edge is still latched but cannot enter
        // selected-action competition or steal the simultaneous Help edge.
        down.insert(0xA2);
        let (selected, generation) = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        assert!(matches!(
            selected,
            Some((_, RelatedAction::Help, primary)) if primary == vk_from_key(Key::KeyA).unwrap()
        ));
        assert_eq!(generation, None);

        // A session that starts while the chord remains held does not turn
        // the idle edge into a new action. Only a release and fresh edge can
        // capture the then-current generation.
        projection.store(41, Ordering::Release);
        let (selected, generation) = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        assert!(selected.is_none());
        assert_eq!(generation, None);
        down.remove(&0xA2);
        let _ = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        down.insert(0xA2);
        let (selected, generation) = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        assert!(matches!(
            selected,
            Some((_, RelatedAction::Help, primary)) if primary == vk_from_key(Key::KeyA).unwrap()
        ));
        assert_eq!(generation, Some(41));

        // The queued value remains the edge's generation after a later session
        // becomes current; consumers never resample from the bridge.
        projection.store(42, Ordering::Release);
        assert_eq!(generation, Some(41));
        let (selected, generation) = observe_related_hotkey_edges(
            &mut related,
            &down,
            PriorityOwner::Launcher,
            Some(&bridge),
        );
        assert!(selected.is_none());
        assert_eq!(generation, None);
    }

    #[test]
    fn consumed_navigation_release_retires_recording_stop_primary_from_related_state() {
        let mut related = vec![(
            RelatedBinding {
                hotkey: super::super::parse_hotkey("Ctrl+Enter").unwrap(),
                action: RelatedAction::RecordingStop,
            },
            false,
        )];
        let primary = vk_from_key(Key::Return).unwrap();
        let mut down = std::collections::HashSet::from([primary]);
        let (selected, generation) =
            observe_related_hotkey_edges(&mut related, &down, PriorityOwner::Launcher, None);
        assert!(selected.is_none());
        assert!(generation.is_none());

        // The radial Escape/navigation boundary handles Return's release
        // before ordinary related-key bookkeeping sees it.
        let mut escape = EscapeOwnership {
            active_session: Some((InvocationId(901), SessionId::new("navigation-release"))),
            ..Default::default()
        };
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let release = KeyEvent {
            vk: primary,
            transition: KeyTransition::Up,
            at: 2,
            provenance: InputProvenance::Physical,
        };
        assert!(
            route_escape_event(
                &mut escape,
                &mut adapter,
                release,
                true,
                Default::default(),
                true,
            )
            .is_some()
        );
        assert!(retire_recording_stop_key_after_escape_route(
            &mut related,
            &mut down,
            release,
            true,
        ));
        assert!(!down.contains(&primary));

        escape.cancel_session();
        down.insert(0xA2);
        let (selected, generation) =
            observe_related_hotkey_edges(&mut related, &down, PriorityOwner::Launcher, None);
        assert!(selected.is_none());
        assert!(generation.is_none());
    }

    #[test]
    fn direct_release_acknowledgement_requires_matching_key_and_provenance() {
        let owned = DirectCycleOwnership {
            id: InvocationId(41),
            primary_key: 0x54,
            provenance: InputProvenance::Physical,
        };
        let event = |vk, provenance| KeyEvent {
            vk,
            transition: KeyTransition::Up,
            at: 9,
            provenance,
        };
        assert!(!owned.matches_release(event(0x54, InputProvenance::ExternalInjected)));
        assert!(!owned.matches_release(event(0x55, InputProvenance::Physical)));
        assert!(owned.matches_release(event(0x54, InputProvenance::Physical)));
    }

    #[test]
    fn left_and_right_modifier_matrix_and_altgr_are_tracked_independently() {
        for modifiers in [
            [0xA0, 0xA4, 0x5B],
            [0xA1, 0xA4, 0x5C],
            [0xA0, 0xA5, 0x5C],
            [0xA1, 0xA5, 0x5B],
        ] {
            let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
            for vk in modifiers {
                let outcome =
                    adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
                assert!(
                    !outcome.consume,
                    "external modifier down must remain unclaimed"
                );
            }
            let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
            assert!(down.consume);
            for vk in modifiers {
                assert!(
                    !adapter
                        .process(e(vk, KeyTransition::Up, 2), PriorityOwner::Launcher)
                        .consume,
                    "delivered modifier cycles cannot be stranded"
                );
            }
            assert!(
                adapter
                    .process(e(0x23, KeyTransition::Up, 3), PriorityOwner::Launcher)
                    .consume
            );
        }

        let mut altgr_config = cfg();
        altgr_config.hotkey = super::super::parse_hotkey("AltGr+End").unwrap();
        for (alt, accepted) in [(0xA4, false), (0xA5, true)] {
            let mut adapter = LauncherInvocationAdapter::new(altgr_config.clone()).unwrap();
            adapter.process(e(alt, KeyTransition::Down, 0), PriorityOwner::Launcher);
            assert_eq!(
                adapter
                    .process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher)
                    .consume,
                accepted
            );
        }
    }

    #[test]
    fn invocation_chord_modifiers_never_become_action_modifier_intents() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            assert!(
                adapter
                    .process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher)
                    .intents
                    .is_empty()
            );
        }
        let pressed = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match pressed.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        assert!(matches!(
            adapter.deadline(id, 351, 4).as_slice(),
            [InvocationIntent::OpenRadial { .. }]
        ));
        for vk in [0xA0, 0xA4, 0x5B] {
            let released = adapter.process(e(vk, KeyTransition::Up, 352), PriorityOwner::Launcher);
            assert!(!released.consume && released.intents.is_empty());
        }
    }

    #[test]
    fn dismiss_press_and_release_are_one_drained_cycle_without_legacy_toggle() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let opened = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let open_id = match opened.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        adapter.deadline(open_id, 351, 4);
        adapter.feedback(InvocationEvent::RadialSessionOpened {
            id: open_id,
            session_id: SessionId::new("dismiss-session"),
        });
        adapter.process(e(0x23, KeyTransition::Up, 352), PriorityOwner::Launcher);

        let dismiss = adapter.process(e(0x23, KeyTransition::Down, 400), PriorityOwner::Launcher);
        assert!(dismiss.consume);
        assert!(matches!(
            dismiss.intents.as_slice(),
            [InvocationIntent::ScheduleDeadline { .. }]
        ));
        let dismiss_id = match dismiss.intents.as_slice() {
            [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
            _ => unreachable!(),
        };
        let close = adapter.deadline(dismiss_id, 751, 4);
        assert!(matches!(
            close.as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(_)
            }]
        ));
        let release = adapter.process(e(0x23, KeyTransition::Up, 752), PriorityOwner::Launcher);
        assert!(release.consume);
        assert!(release.intents.is_empty());
        assert!(!adapter.has_owned_cycle());
        assert!(
            !adapter
                .process(e(0x23, KeyTransition::Up, 402), PriorityOwner::Launcher)
                .consume
        );
    }

    #[test]
    fn post_action_trigger_release_acknowledges_once_and_never_reopens() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let pressed = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match pressed.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        adapter.deadline(id, 351, 4);
        adapter.feedback(InvocationEvent::RadialClosedForAction { id });
        let released = adapter.process(e(0x23, KeyTransition::Up, 352), PriorityOwner::Launcher);
        assert!(released.consume);
        assert!(matches!(
            released.intents.as_slice(),
            [InvocationIntent::TriggerReleased { id: actual }] if *actual == id
        ));
        let duplicate = adapter.process(e(0x23, KeyTransition::Up, 353), PriorityOwner::Launcher);
        assert!(!duplicate.consume && duplicate.intents.is_empty());
    }

    #[test]
    fn supported_external_injection_invokes_but_owned_injection_never_recurses() {
        let mut external = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            external.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut external_down = e(0x23, KeyTransition::Down, 1);
        external_down.provenance = InputProvenance::ExternalInjected;
        let accepted = external.process(external_down, PriorityOwner::Launcher);
        assert!(accepted.consume);
        assert!(matches!(
            accepted.intents.as_slice(),
            [InvocationIntent::ScheduleDeadline { .. }]
        ));

        let mut owned = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            owned.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let mut owned_down = e(0x23, KeyTransition::Down, 1);
        owned_down.provenance = InputProvenance::SelfInjected;
        let rejected = owned.process(owned_down, PriorityOwner::Launcher);
        assert!(!rejected.consume && rejected.intents.is_empty());
    }

    #[test]
    fn owned_primary_release_requires_matching_provenance() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        assert!(down.consume);

        let mut mismatched_up = e(0x23, KeyTransition::Up, 2);
        mismatched_up.provenance = InputProvenance::ExternalInjected;
        let ignored = adapter.process(mismatched_up, PriorityOwner::Launcher);
        assert!(!ignored.consume && ignored.intents.is_empty());

        let release = adapter.process(e(0x23, KeyTransition::Up, 3), PriorityOwner::Launcher);
        assert!(release.consume);
        assert!(!adapter.has_owned_cycle());
    }

    #[test]
    fn escape_request_cancels_opening_without_allowing_a_late_open() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match down.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        assert!(matches!(
            adapter.deadline(id, 351, 4).as_slice(),
            [InvocationIntent::OpenRadial { .. }]
        ));
        assert!(matches!(
            adapter.request_radial_close().as_slice(),
            [InvocationIntent::CancelRadialLifecycle {
                id: actual,
                reason: LifecycleCancellation::SessionReplaced
            }] if *actual == id
        ));
        adapter.process(e(0x23, KeyTransition::Up, 352), PriorityOwner::Launcher);
        assert!(adapter.request_radial_close().is_empty());
    }

    #[test]
    fn escape_request_closes_the_current_session_once() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
        let id = match down.intents[0] {
            InvocationIntent::ScheduleDeadline { id, .. } => id,
            _ => unreachable!(),
        };
        adapter.deadline(id, 351, 4);
        let session_id = SessionId::new("escape-active");
        adapter.feedback(InvocationEvent::RadialSessionOpened {
            id,
            session_id: session_id.clone(),
        });
        let intents = adapter.request_radial_close();
        assert!(matches!(
            intents.as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &session_id
        ));
        assert!(adapter.request_radial_close().is_empty());
    }

    #[test]
    fn external_session_feedback_is_owned_by_shared_close_and_escape_routes() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let external_id = InvocationId(1 << 63);
        let session_id = SessionId::new("external-session");
        assert!(
            adapter
                .feedback(InvocationEvent::ExternalSessionAdmitted {
                    id: external_id,
                    menu_id: MenuId::new("starter"),
                    context_token: external_id.0,
                    interaction: InteractionMode::StickyClick,
                })
                .is_empty()
        );
        assert!(
            adapter
                .feedback(InvocationEvent::ExternalSessionOpened {
                    id: external_id,
                    session_id: session_id.clone(),
                    menu_id: MenuId::new("starter"),
                    context_token: external_id.0,
                    interaction: InteractionMode::StickyClick,
                })
                .is_empty()
        );
        assert!(matches!(
            adapter.radial_lifecycle(),
            RadialLifecycle::Active {
                id,
                session_id: actual,
                ..
            } if *id == external_id && actual == &session_id
        ));

        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 1), PriorityOwner::Launcher);
        }
        let shared = adapter.process(e(0x23, KeyTransition::Down, 2), PriorityOwner::Launcher);
        assert!(shared.consume);
        let shared_id = match shared.intents.as_slice() {
            [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
            _ => unreachable!(),
        };
        assert!(matches!(
            adapter.deadline(shared_id, 352, 4).as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &session_id
        ));
        adapter.process(e(0x23, KeyTransition::Up, 3), PriorityOwner::Launcher);
        adapter.feedback(InvocationEvent::RadialSessionClosed { id: external_id });

        let second_external_id = InvocationId((1 << 63) + 1);
        let second_session_id = SessionId::new("external-session-2");
        adapter.feedback(InvocationEvent::ExternalSessionAdmitted {
            id: second_external_id,
            menu_id: MenuId::new("starter"),
            context_token: second_external_id.0,
            interaction: InteractionMode::StickyClick,
        });
        adapter.feedback(InvocationEvent::ExternalSessionOpened {
            id: second_external_id,
            session_id: second_session_id.clone(),
            menu_id: MenuId::new("starter"),
            context_token: second_external_id.0,
            interaction: InteractionMode::StickyClick,
        });
        let mut escape = EscapeOwnership::default();
        let down = route_escape_event(
            &mut escape,
            &mut adapter,
            KeyEvent {
                vk: 0x1B,
                transition: KeyTransition::Down,
                at: 4,
                provenance: InputProvenance::Physical,
            },
            true,
            Default::default(),
            false,
        )
        .expect("active external session owns Escape");
        assert!(down.consume);
        assert!(matches!(
            down.intents.as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &second_session_id
        ));
        let up = route_escape_event(
            &mut escape,
            &mut adapter,
            KeyEvent {
                vk: 0x1B,
                transition: KeyTransition::Up,
                at: 5,
                provenance: InputProvenance::Physical,
            },
            true,
            Default::default(),
            false,
        )
        .expect("Escape release drains ownership");
        assert!(up.consume && up.intents.is_empty());
    }

    #[test]
    fn external_replacement_retargets_shared_hold_and_escape_to_new_session() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let old_id = InvocationId(8_100);
        let old_session = SessionId::new("replacement-old");
        adapter.feedback(InvocationEvent::ExternalSessionAdmitted {
            id: old_id,
            menu_id: MenuId::new("starter"),
            context_token: old_id.0,
            interaction: InteractionMode::StickyClick,
        });
        adapter.feedback(InvocationEvent::ExternalSessionOpened {
            id: old_id,
            session_id: old_session,
            menu_id: MenuId::new("starter"),
            context_token: old_id.0,
            interaction: InteractionMode::StickyClick,
        });

        let new_id = InvocationId(8_101);
        let new_session = SessionId::new("replacement-new");
        adapter.feedback(InvocationEvent::ExternalSessionAdmitted {
            id: new_id,
            menu_id: MenuId::new("replacement"),
            context_token: new_id.0,
            interaction: InteractionMode::StickyClick,
        });
        assert!(
            matches!(adapter.radial_lifecycle(), RadialLifecycle::Opening { id, .. } if *id == new_id)
        );
        adapter.feedback(InvocationEvent::ExternalSessionOpened {
            id: new_id,
            session_id: new_session.clone(),
            menu_id: MenuId::new("replacement"),
            context_token: new_id.0,
            interaction: InteractionMode::StickyClick,
        });

        // A late close from the replaced session cannot clear the new Escape
        // lease. Exercise the same correlated feedback boundary as the hook.
        let mut escape = EscapeOwnership::default();
        escape.feedback_correlated(
            &InvocationEvent::ExternalSessionOpened {
                id: new_id,
                session_id: new_session.clone(),
                menu_id: MenuId::new("replacement"),
                context_token: new_id.0,
                interaction: InteractionMode::StickyClick,
            },
            adapter.radial_lifecycle(),
        );
        escape.feedback_correlated(
            &InvocationEvent::RadialSessionClosed { id: old_id },
            adapter.radial_lifecycle(),
        );
        let down = route_escape_event(
            &mut escape,
            &mut adapter,
            KeyEvent {
                vk: 0x1B,
                transition: KeyTransition::Down,
                at: 20,
                provenance: InputProvenance::Physical,
            },
            true,
            Default::default(),
            false,
        )
        .expect("replacement lifecycle owns Escape");
        assert!(matches!(
            down.intents.as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &new_session
        ));
        let up = route_escape_event(
            &mut escape,
            &mut adapter,
            KeyEvent {
                vk: 0x1B,
                transition: KeyTransition::Up,
                at: 21,
                provenance: InputProvenance::Physical,
            },
            true,
            Default::default(),
            false,
        )
        .expect("matching Escape release is consumed");
        assert!(up.consume);
    }

    #[test]
    fn shared_hold_after_external_replacement_closes_only_new_session() {
        let mut adapter = LauncherInvocationAdapter::new(cfg()).unwrap();
        let old_id = InvocationId(8_200);
        adapter.feedback(InvocationEvent::ExternalSessionAdmitted {
            id: old_id,
            menu_id: MenuId::new("starter"),
            context_token: old_id.0,
            interaction: InteractionMode::StickyClick,
        });
        adapter.feedback(InvocationEvent::ExternalSessionOpened {
            id: old_id,
            session_id: SessionId::new("old-replaced-session"),
            menu_id: MenuId::new("starter"),
            context_token: old_id.0,
            interaction: InteractionMode::StickyClick,
        });

        let new_id = InvocationId(8_201);
        let new_session = SessionId::new("new-replaced-session");
        adapter.feedback(InvocationEvent::ExternalSessionAdmitted {
            id: new_id,
            menu_id: MenuId::new("replacement"),
            context_token: new_id.0,
            interaction: InteractionMode::StickyClick,
        });
        adapter.feedback(InvocationEvent::ExternalSessionOpened {
            id: new_id,
            session_id: new_session.clone(),
            menu_id: MenuId::new("replacement"),
            context_token: new_id.0,
            interaction: InteractionMode::StickyClick,
        });

        for vk in [0xA0, 0xA4, 0x5B] {
            adapter.process(e(vk, KeyTransition::Down, 1), PriorityOwner::Launcher);
        }
        let down = adapter.process(e(0x23, KeyTransition::Down, 2), PriorityOwner::Launcher);
        let cycle = match down.intents.as_slice() {
            [InvocationIntent::ScheduleDeadline { id, .. }] => *id,
            _ => unreachable!(),
        };
        assert!(matches!(
            adapter.deadline(cycle, 352, 4).as_slice(),
            [InvocationIntent::CloseRadial {
                session_id: Some(actual)
            }] if actual == &new_session
        ));
        assert!(
            adapter
                .process(e(0x23, KeyTransition::Up, 353), PriorityOwner::Launcher)
                .consume
        );
    }

    #[test]
    fn lifecycle_matrix_cancels_pending_and_active_without_legacy_fallback() {
        let reasons = [
            LifecycleCancellation::SettingsReload,
            LifecycleCancellation::FeatureDisabled,
            LifecycleCancellation::HostFailure,
            LifecycleCancellation::HookFailure,
            LifecycleCancellation::Shutdown,
            LifecycleCancellation::Suspend,
            LifecycleCancellation::SessionLock,
            LifecycleCancellation::DesktopUnavailable,
        ];
        for reason in reasons {
            let mut pending = LauncherInvocationAdapter::new(cfg()).unwrap();
            for vk in [0xA0, 0xA4, 0x5B] {
                pending.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
            }
            let start = pending.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
            let id = match start.intents[0] {
                InvocationIntent::ScheduleDeadline { id, .. } => id,
                _ => unreachable!(),
            };
            let cancellation = pending.cancel_lifecycle(reason);
            assert!(matches!(
                cancellation.as_slice(),
                [InvocationIntent::CancelDeadline { id: cancelled }] if *cancelled == id
            ));
            assert!(
                !cancellation
                    .iter()
                    .any(|intent| matches!(intent, InvocationIntent::ToggleLegacyLauncher { .. }))
            );
            assert!(pending.deadline(id, 351, 4).is_empty());
            assert_eq!(
                pending
                    .process(e(0x23, KeyTransition::Up, 352), PriorityOwner::Launcher)
                    .consume,
                reason.preserves_input_continuity()
            );
            assert!(!pending.has_owned_cycle());
            if !reason.preserves_input_continuity() {
                assert!(
                    !pending
                        .process(e(0x23, KeyTransition::Down, 353), PriorityOwner::Launcher)
                        .consume,
                    "lost input continuity must not retain phantom modifiers"
                );
            }

            let mut active = LauncherInvocationAdapter::new(cfg()).unwrap();
            for vk in [0xA0, 0xA4, 0x5B] {
                active.process(e(vk, KeyTransition::Down, 0), PriorityOwner::Launcher);
            }
            let start = active.process(e(0x23, KeyTransition::Down, 1), PriorityOwner::Launcher);
            let active_id = match start.intents[0] {
                InvocationIntent::ScheduleDeadline { id, .. } => id,
                _ => unreachable!(),
            };
            active.deadline(active_id, 351, 4);
            assert!(active.cancel_lifecycle(reason).iter().any(|intent| matches!(
                intent,
                InvocationIntent::CancelRadialLifecycle { reason: actual, .. } if *actual == reason
            )));
            let release = active.process(e(0x23, KeyTransition::Up, 352), PriorityOwner::Launcher);
            assert_eq!(release.consume, reason.preserves_input_continuity());
            assert!(release.intents.is_empty());
            assert!(!active.has_owned_cycle());
        }
    }
}
