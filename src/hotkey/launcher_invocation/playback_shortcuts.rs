//! Scoped Next and Cancel admission for the shared Windows keyboard observer.
use super::{InputProvenance, KeyEvent, KeyTransition, chord_is_down, vk_from_key};
use crate::hotkey::{Hotkey, validation::hotkeys_can_cofire};
use crate::paste_sequence::SequenceId;
use crate::paste_sequence::admission::PasteFocus;
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackShortcut {
    Next,
    Cancel,
    Start(SequenceId),
}

#[derive(Clone, Copy)]
pub(super) enum ShortcutAdmission {
    None,
    CancelOnly,
    All,
}

impl ShortcutAdmission {
    fn allows(self, shortcut: PlaybackShortcut) -> bool {
        match self {
            Self::None => false,
            Self::CancelOnly => shortcut == PlaybackShortcut::Cancel,
            Self::All => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutRoute {
    pub shortcut: PlaybackShortcut,
    pub hotkey: Hotkey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutGeneration {
    pub observer: u64,
    pub routes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutInstallation {
    pub generation: PlaybackShortcutGeneration,
    pub routes: Vec<PlaybackShortcutRoute>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutReplacementId(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutReplacementReceipt {
    pub request: PlaybackShortcutReplacementId,
    pub previous: PlaybackShortcutInstallation,
    pub installed: PlaybackShortcutInstallation,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlaybackShortcutReplacementError {
    Rejected {
        installed: PlaybackShortcutInstallation,
        reason: String,
    },
    Unavailable(String),
}

type ReplacementResult =
    Result<PlaybackShortcutReplacementReceipt, PlaybackShortcutReplacementError>;

/// The observer has swapped its reducer and drained previously owned releases
/// only when the exact completion receipt is adopted through this ticket.
pub struct PlaybackShortcutReplacementTicket {
    bridge: Arc<PlaybackShortcutBridge>,
    request: PlaybackShortcutReplacementId,
    reply: mpsc::Receiver<ReplacementResult>,
    terminal: bool,
}

impl PlaybackShortcutReplacementTicket {
    pub fn request(&self) -> PlaybackShortcutReplacementId {
        self.request
    }

    pub fn try_complete(
        &mut self,
    ) -> Option<Result<PlaybackShortcutReplacementReceipt, PlaybackShortcutReplacementError>> {
        if self.terminal {
            return None;
        }
        let result = match self.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(PlaybackShortcutReplacementError::Unavailable(
                    "Playback shortcut completion receipt was lost.".into(),
                ))
            }
        };
        #[cfg(all(windows, not(test)))]
        let result = result.and_then(|receipt| {
            let observer =
                crate::paste_sequence::admission::physical_paste_bridge().live_observer_epoch();
            if observer == Some(receipt.installed.generation.observer) {
                Ok(receipt)
            } else {
                Err(PlaybackShortcutReplacementError::Unavailable(
                    "The playback observer retired before acknowledgement.".into(),
                ))
            }
        });
        self.terminal = true;
        Some(self.bridge.adopt_replacement(self.request, result))
    }
}

impl Drop for PlaybackShortcutReplacementTicket {
    fn drop(&mut self) {
        if !self.terminal {
            self.bridge.abandon_replacement(self.request);
        }
    }
}

#[derive(PartialEq, Eq)]
enum ReplacementPhase {
    WaitingForRelease,
    Installed,
    Lost,
}

struct Replacement {
    receipt: PlaybackShortcutReplacementReceipt,
    phase: ReplacementPhase,
}

pub(super) struct PreparedPlaybackShortcutReplacement {
    pub(super) receipt: PlaybackShortcutReplacementReceipt,
    pub(super) reducer: PlaybackShortcutReducer,
    pub(super) reply: mpsc::SyncSender<ReplacementResult>,
}

/// Each AwaitAdvance interval needs a fresh identity, even within one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackShortcutScope {
    Idle,
    Run { run: u64, advance: Option<u64> },
    Preparation(PlaybackPreparation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackPreparation {
    pub id: u64,
    pub focus: PasteFocus,
}

impl PlaybackShortcutScope {
    pub fn run(self) -> Option<u64> {
        match self {
            Self::Run { run, .. } => Some(run),
            Self::Idle | Self::Preparation(_) => None,
        }
    }

    fn same_subject(self, other: Self) -> bool {
        self == other || self.run().is_some_and(|run| other.run() == Some(run))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationTransition {
    Advanced,
    Cancelled,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEditFence {
    Fenced,
    Cancelled,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutNotice {
    pub generation: PlaybackShortcutGeneration,
    pub scope: PlaybackShortcutScope,
    pub shortcut: PlaybackShortcut,
    pub focus: PasteFocus,
    edge: u64,
}

/// Exact installed saved binding and physical foreground at the accepted edge.
/// The frontend still validates both against canonical state before effects.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SavedStartClaim {
    id: SequenceId,
    hotkey: Hotkey,
    focus: PasteFocus,
    generation: PlaybackShortcutGeneration,
    edge: u64,
}

impl std::fmt::Debug for SavedStartClaim {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SavedStartClaim")
            .field("id", &self.id).field("hotkey", &self.hotkey)
            .field("focus", &self.focus).field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl SavedStartClaim {
    pub fn id(self) -> SequenceId { self.id }
    pub fn hotkey(self) -> Hotkey { self.hotkey }
    pub fn focus(self) -> PasteFocus { self.focus }
    pub fn generation(self) -> PlaybackShortcutGeneration { self.generation }
}

#[cfg(test)]
pub(crate) fn saved_start_test_claims(
    id: SequenceId, hotkey: Hotkey, focus: PasteFocus, generation: PlaybackShortcutGeneration,
) -> [SavedStartClaim; 2] {
    let (wake, _wake_receiver) = mpsc::channel();
    let bridge = PlaybackShortcutBridge::new(wake);
    let shortcut = PlaybackShortcut::Start(id);
    bridge.acknowledge_startup(PlaybackShortcutInstallation {
        generation, routes: vec![PlaybackShortcutRoute { shortcut, hotkey }],
    });
    [(); 2].map(|_| {
        bridge.publish_scope(generation, Some(PlaybackShortcutScope::Idle));
        assert!(bridge.admit(generation, shortcut, focus));
        let notice = bridge.take_current().unwrap();
        bridge.claim_saved_start(notice, focus, std::process::id()).unwrap()
    })
}

#[derive(Default)]
struct Admission {
    installed: Option<PlaybackShortcutInstallation>,
    replacement: Option<Replacement>,
    last_replacement: u64,
    scope: Option<PlaybackShortcutScope>,
    last_edge: u64,
    next_edge: Option<u64>,
    cancel_edge: Option<u64>,
    start_edge: Option<u64>,
    pending: Option<PlaybackShortcutNotice>,
}

/// One exact pending notice. Hook publication uses a nonblocking lock and a
/// failed wake leaves both the notice and key cycle unclaimed.
pub struct PlaybackShortcutBridge {
    state: Mutex<Admission>,
    wake: mpsc::Sender<()>,
}

impl PlaybackShortcutBridge {
    pub fn new(wake: mpsc::Sender<()>) -> Self {
        Self {
            state: Mutex::new(Admission::default()),
            wake,
        }
    }

    #[cfg(test)]
    pub(crate) fn acknowledge(&self, generation: PlaybackShortcutGeneration) {
        if let Ok(mut state) = self.state.lock()
            && state.generation() != Some(generation)
        {
            state.disarm();
            state.installed = Some(PlaybackShortcutInstallation {
                generation,
                routes: Vec::new(),
            });
        }
    }

    pub(super) fn acknowledge_startup(&self, installation: PlaybackShortcutInstallation) {
        if let Ok(mut state) = self.state.lock()
            && state.installed.is_none()
            && state.replacement.is_none()
        {
            state.installed = Some(installation);
        }
    }

    pub fn installation(&self) -> Option<PlaybackShortcutInstallation> {
        self.state.lock().ok()?.installed.clone()
    }

    pub fn replacement_fenced(&self) -> bool {
        self.state
            .lock()
            .map_or(true, |state| state.replacement.is_some())
    }

    pub(super) fn rejection(&self, reason: String) -> PlaybackShortcutReplacementError {
        match self.installation() {
            Some(installed) => PlaybackShortcutReplacementError::Rejected { installed, reason },
            None => PlaybackShortcutReplacementError::Unavailable(reason),
        }
    }

    pub(super) fn prepare_replacement(
        self: &Arc<Self>,
        expected: &PlaybackShortcutInstallation,
        routes: Vec<PlaybackShortcutRoute>,
    ) -> Result<
        (
            PreparedPlaybackShortcutReplacement,
            PlaybackShortcutReplacementTicket,
        ),
        PlaybackShortcutReplacementError,
    > {
        let reducer = PlaybackShortcutReducer::new(routes.clone(), |_| false)
            .map_err(|reason| self.rejection(reason.into()))?;
        let mut state = self.state.lock().map_err(|_| {
            PlaybackShortcutReplacementError::Unavailable(
                "Playback shortcut route state is unavailable.".into(),
            )
        })?;
        let Some(current) = state.installed.as_ref() else {
            return Err(PlaybackShortcutReplacementError::Unavailable(
                "Playback shortcut replacement is pending or unavailable.".into(),
            ));
        };
        if current != expected {
            return Err(PlaybackShortcutReplacementError::Rejected {
                installed: current.clone(),
                reason: "The playback shortcut installation changed.".into(),
            });
        }
        let Some((request, routes_generation)) = state
            .last_replacement
            .checked_add(1)
            .zip(expected.generation.routes.checked_add(1))
        else {
            return Err(PlaybackShortcutReplacementError::Rejected {
                installed: current.clone(),
                reason: "Playback shortcut generation exhausted.".into(),
            });
        };
        let request = PlaybackShortcutReplacementId(request);
        let receipt = PlaybackShortcutReplacementReceipt {
            request,
            previous: expected.clone(),
            installed: PlaybackShortcutInstallation {
                generation: PlaybackShortcutGeneration {
                    observer: expected.generation.observer,
                    routes: routes_generation,
                },
                routes,
            },
        };
        state.last_replacement = request.0;
        state.disarm();
        state.replacement = Some(Replacement {
            receipt: receipt.clone(),
            phase: ReplacementPhase::WaitingForRelease,
        });
        let (reply, receiver) = mpsc::sync_channel(1);
        Ok((
            PreparedPlaybackShortcutReplacement {
                receipt,
                reducer,
                reply,
            },
            PlaybackShortcutReplacementTicket {
                bridge: Arc::clone(self),
                request,
                reply: receiver,
                terminal: false,
            },
        ))
    }

    pub(super) fn stage_replacement(
        &self,
        receipt: &PlaybackShortcutReplacementReceipt,
        install: impl FnOnce(),
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let Some(replacement) = state.replacement.as_mut().filter(|replacement| {
            replacement.receipt == *receipt
                && replacement.phase == ReplacementPhase::WaitingForRelease
        }) else {
            return false;
        };
        install();
        replacement.phase = ReplacementPhase::Installed;
        true
    }

    fn adopt_replacement(
        &self,
        request: PlaybackShortcutReplacementId,
        result: ReplacementResult,
    ) -> ReplacementResult {
        let Ok(mut state) = self.state.lock() else {
            return Err(PlaybackShortcutReplacementError::Unavailable(
                "Playback shortcut route state is unavailable.".into(),
            ));
        };
        if let Ok(receipt) = &result
            && receipt.request == request
            && state.replacement.as_ref().is_some_and(|replacement| {
                replacement.receipt == *receipt && replacement.phase == ReplacementPhase::Installed
            })
        {
            state.installed = Some(receipt.installed.clone());
            state.replacement = None;
            return result;
        }
        if let Some(replacement) = state
            .replacement
            .as_mut()
            .filter(|replacement| replacement.receipt.request == request)
        {
            replacement.phase = ReplacementPhase::Lost;
        }
        if let Err(error @ PlaybackShortcutReplacementError::Unavailable(_)) = result {
            return Err(error);
        }
        Err(PlaybackShortcutReplacementError::Unavailable(
            "Playback shortcut installation was not acknowledged.".into(),
        ))
    }

    fn abandon_replacement(&self, request: PlaybackShortcutReplacementId) {
        if let Ok(mut state) = self.state.lock()
            && let Some(replacement) = state
                .replacement
                .as_mut()
                .filter(|replacement| replacement.receipt.request == request)
        {
            replacement.phase = ReplacementPhase::Lost;
        }
    }

    pub fn generation(&self) -> Option<PlaybackShortcutGeneration> {
        self.state.lock().ok()?.generation()
    }

    pub(crate) fn cancel_admitted(&self, generation: PlaybackShortcutGeneration, run: u64) -> bool {
        self.state.lock().is_ok_and(|state| {
            state.generation() == Some(generation)
                && state.scope.and_then(PlaybackShortcutScope::run) == Some(run)
                && state.cancel_edge.is_some()
        })
    }

    #[cfg(test)]
    pub(crate) fn admit_test_cancel(
        &self,
        generation: PlaybackShortcutGeneration,
        focus: PasteFocus,
    ) -> bool {
        self.admit(generation, PlaybackShortcut::Cancel, focus)
    }

    pub fn invalidate(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.disarm();
            if let Some(replacement) = &mut state.replacement {
                replacement.phase = ReplacementPhase::Lost;
            }
        }
    }

    pub fn publish_scope(
        &self,
        generation: PlaybackShortcutGeneration,
        scope: Option<PlaybackShortcutScope>,
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.generation() != Some(generation) || state.scope == scope {
            return;
        }
        state.set_scope(scope);
    }

    /// Move or promote one preparation without racing its exact accepted
    /// cancellation. Cancelled leaves no scope and transfers the disposition
    /// to the caller, which must stop the precise pending operation.
    pub fn transition_preparation(
        &self,
        generation: PlaybackShortcutGeneration,
        current: PlaybackPreparation,
        next: Option<PlaybackPreparation>,
    ) -> PreparationTransition {
        let Ok(mut state) = self.state.lock() else {
            return PreparationTransition::Stale;
        };
        if state.generation() != Some(generation)
            || state.scope != Some(PlaybackShortcutScope::Preparation(current))
        {
            return PreparationTransition::Stale;
        }
        if state.cancel_edge.is_some() {
            state.set_scope(None);
            return PreparationTransition::Cancelled;
        }
        state.set_scope(next.map(PlaybackShortcutScope::Preparation));
        PreparationTransition::Advanced
    }

    /// Retire the exact Manual interval for a route edit, or hand its already
    /// admitted Cancel to the caller. Dequeuing an edge does not release it.
    pub fn fence_run_for_edit(
        &self,
        generation: PlaybackShortcutGeneration,
        run: u64,
        advance: u64,
    ) -> RunEditFence {
        let Ok(mut state) = self.state.lock() else {
            return RunEditFence::Stale;
        };
        if state.generation() != Some(generation)
            || state.scope != Some(PlaybackShortcutScope::Run { run, advance: Some(advance) })
        {
            return RunEditFence::Stale;
        }
        let cancelled = state.cancel_edge.is_some();
        state.set_scope(None);
        if cancelled { RunEditFence::Cancelled } else { RunEditFence::Fenced }
    }

    pub fn take_current(&self) -> Option<PlaybackShortcutNotice> {
        let mut state = self.state.lock().ok()?;
        state.pending.take().filter(|notice| state.current(*notice))
    }

    /// Give a queued effect's cancellation precedence without taking a Next
    /// notice or a cancellation for a different run.
    pub fn take_cancel_for_run(&self, run: u64) -> Option<PlaybackShortcutNotice> {
        let mut state = self.state.lock().ok()?;
        let notice = state.pending?;
        if notice.shortcut != PlaybackShortcut::Cancel
            || notice.scope.run() != Some(run)
            || !state.current(notice)
        {
            return None;
        }
        state.pending.take()
    }

    pub fn is_current(&self, notice: PlaybackShortcutNotice) -> bool {
        self.state.lock().is_ok_and(|state| state.current(notice))
    }

    /// Take the exact idle admission once. A changed foreground cannot turn
    /// this edge into a new invocation. Existing key release ownership stays
    /// on the hook reducer even after the idle scope is retired.
    pub fn claim_saved_start(
        &self,
        notice: PlaybackShortcutNotice,
        foreground: PasteFocus,
        own_process: u32,
    ) -> Option<SavedStartClaim> {
        let mut state = self.state.lock().ok()?;
        let PlaybackShortcut::Start(id) = notice.shortcut else {
            return None;
        };
        if !state.current(notice) {
            return None;
        }
        if foreground != notice.focus || !foreground.eligible(own_process) {
            state.start_edge = None;
            if state.pending == Some(notice) {
                state.pending = None;
            }
            return None;
        }
        let hotkey = state
            .installed
            .as_ref()?
            .routes
            .iter()
            .find(|route| route.shortcut == notice.shortcut)?
            .hotkey;
        state.set_scope(None);
        Some(SavedStartClaim {
            id,
            hotkey,
            focus: foreground,
            generation: notice.generation,
            edge: notice.edge,
        })
    }

    /// Refusal leaves the current interval or run eligible for a fresh edge.
    /// An old receipt cannot release an already replaced admission.
    pub fn refuse(&self, notice: PlaybackShortcutNotice) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.current(notice) {
            return false;
        }
        match notice.shortcut {
            PlaybackShortcut::Next => state.next_edge = None,
            PlaybackShortcut::Cancel => state.cancel_edge = None,
            PlaybackShortcut::Start(_) => state.start_edge = None,
        }
        if state.pending == Some(notice) {
            state.pending = None;
        }
        true
    }

    fn admit(
        &self,
        generation: PlaybackShortcutGeneration,
        shortcut: PlaybackShortcut,
        focus: PasteFocus,
    ) -> bool {
        let Ok(mut state) = self.state.try_lock() else {
            return false;
        };
        let Some(scope) = state
            .scope
            .filter(|_| state.generation() == Some(generation))
        else {
            return false;
        };
        use PlaybackShortcut::{Cancel, Next, Start};
        use PlaybackShortcutScope::{Idle, Preparation, Run};
        let eligible = match (shortcut, scope) {
            (Start(_), Idle) => {
                state.start_edge.is_none()
                    && state.installed.as_ref().is_some_and(|installation| {
                        installation
                            .routes
                            .iter()
                            .any(|route| route.shortcut == shortcut)
                    })
            }
            (Cancel, Preparation(preparation)) => {
                preparation.focus == focus && state.cancel_edge.is_none()
            }
            (Cancel, Run { .. }) => state.cancel_edge.is_none(),
            (
                Next,
                Run {
                    advance: Some(_), ..
                },
            ) => {
                state.cancel_edge.is_none() && state.next_edge.is_none() && state.pending.is_none()
            }
            _ => false,
        };
        if !eligible {
            return false;
        }
        let Some(edge) = state.last_edge.checked_add(1) else {
            return false;
        };
        // Wake while holding the slot lock so the consumer cannot observe an
        // empty slot between the wake and publication.
        if self.wake.send(()).is_err() {
            return false;
        }
        let notice = PlaybackShortcutNotice {
            generation,
            scope,
            shortcut,
            focus,
            edge,
        };
        state.last_edge = edge;
        state.pending = Some(notice);
        match shortcut {
            PlaybackShortcut::Next => state.next_edge = Some(edge),
            PlaybackShortcut::Cancel => {
                // A superseded Next must never resume after a refused Cancel.
                state.next_edge = None;
                state.cancel_edge = Some(edge);
            }
            PlaybackShortcut::Start(_) => state.start_edge = Some(edge),
        }
        true
    }
}

impl Admission {
    fn generation(&self) -> Option<PlaybackShortcutGeneration> {
        self.installed
            .as_ref()
            .map(|installation| installation.generation)
    }

    fn disarm(&mut self) {
        self.installed = None;
        self.scope = None;
        self.next_edge = None;
        self.cancel_edge = None;
        self.start_edge = None;
        self.pending = None;
    }

    fn set_scope(&mut self, scope: Option<PlaybackShortcutScope>) {
        if self.scope == scope {
            return;
        }
        if !self
            .scope
            .zip(scope)
            .is_some_and(|(old, new)| old.same_subject(new))
        {
            self.cancel_edge = None;
        }
        self.next_edge = None;
        self.start_edge = None;
        self.scope = scope;
        if self.pending.is_some_and(|notice| !self.current(notice)) {
            self.pending = None;
        }
    }

    fn current(&self, notice: PlaybackShortcutNotice) -> bool {
        self.generation() == Some(notice.generation)
            && self.scope.is_some_and(|scope| {
                scope.same_subject(notice.scope)
                    && match notice.shortcut {
                        PlaybackShortcut::Next => {
                            self.next_edge == Some(notice.edge) && scope == notice.scope
                        }
                        PlaybackShortcut::Cancel => self.cancel_edge == Some(notice.edge),
                        PlaybackShortcut::Start(_) => {
                            scope == PlaybackShortcutScope::Idle
                                && self.start_edge == Some(notice.edge)
                        }
                    }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOCUS: PasteFocus = PasteFocus {
        hwnd: 42,
        process_id: 7,
        thread_id: 8,
    };
    const GENERATION: PlaybackShortcutGeneration = PlaybackShortcutGeneration {
        observer: 1,
        routes: 2,
    };
    const SCOPE: PlaybackShortcutScope = PlaybackShortcutScope::Run {
        run: 3,
        advance: Some(4),
    };
    const NEXT: u32 = 0x7C;
    const CANCEL: u32 = 0x7D;
    const CTRL: u32 = 0xA2;

    fn route(shortcut: PlaybackShortcut, chord: &str) -> PlaybackShortcutRoute {
        PlaybackShortcutRoute {
            shortcut,
            hotkey: crate::hotkey::parse_hotkey(chord).unwrap(),
        }
    }

    fn reducer(held: impl Fn(u32) -> bool) -> PlaybackShortcutReducer {
        PlaybackShortcutReducer::new(
            vec![
                route(PlaybackShortcut::Next, "Ctrl+F13"),
                route(PlaybackShortcut::Cancel, "F14"),
            ],
            held,
        )
        .ok()
        .unwrap()
    }

    fn key(vk: u32, transition: KeyTransition) -> KeyEvent {
        KeyEvent {
            vk,
            transition,
            at: 0,
            provenance: InputProvenance::Physical,
        }
    }

    fn physical(
        reducer: &mut PlaybackShortcutReducer,
        bridge: &PlaybackShortcutBridge,
        vk: u32,
        transition: KeyTransition,
    ) -> bool {
        reducer.process(
            key(vk, transition),
            Some(FOCUS),
            5,
            ShortcutAdmission::All,
            GENERATION,
            bridge,
        )
    }

    #[test]
    fn playback_route_edit_cancel_wins_even_after_notice_is_dequeued() {
        use KeyTransition::{Down, Up};
        for dequeued in [false, true] {
            let (wake, _receiver) = mpsc::channel();
            let bridge = PlaybackShortcutBridge::new(wake);
            let mut reducer = reducer(|_| false);
            bridge.acknowledge(GENERATION);
            bridge.publish_scope(GENERATION, Some(SCOPE));
            assert!(physical(&mut reducer, &bridge, CANCEL, Down));
            let notice = dequeued.then(|| bridge.take_current().unwrap());
            assert_eq!(bridge.fence_run_for_edit(GENERATION, 3, 5), RunEditFence::Stale);
            assert_eq!(bridge.fence_run_for_edit(GENERATION, 3, 4), RunEditFence::Cancelled);
            assert!(notice.is_none_or(|notice| !bridge.is_current(notice)));
            assert!(bridge.take_current().is_none());
            assert!(physical(&mut reducer, &bridge, CANCEL, Up));
            assert!(!physical(&mut reducer, &bridge, CANCEL, Down));
        }
    }

    #[test]
    fn playback_route_edit_fences_pending_next_without_abandoning_release() {
        use KeyTransition::{Down, Up};
        let (wake, _receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        let mut reducer = reducer(|_| false);
        bridge.acknowledge(GENERATION);
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut reducer, &bridge, CTRL, Down));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        let next = bridge.take_current().unwrap();
        assert_eq!(bridge.fence_run_for_edit(GENERATION, 3, 4), RunEditFence::Fenced);
        assert!(!bridge.is_current(next));
        assert!(physical(&mut reducer, &bridge, NEXT, Up));
        assert!(!physical(&mut reducer, &bridge, CTRL, Up));
        assert!(!physical(&mut reducer, &bridge, CANCEL, Down));
    }

    #[test]
    fn playback_shortcut_holds_owned_release_through_revocation_and_modifier_churn() {
        use KeyTransition::{Down, Up};
        let (wake, receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        let mut reducer = reducer(|vk| vk == NEXT || vk == CTRL);
        bridge.acknowledge(GENERATION);
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut reducer, &bridge, CTRL, Down));
        assert!(!physical(&mut reducer, &bridge, NEXT, Down));
        assert!(!physical(&mut reducer, &bridge, NEXT, Up));
        assert!(!physical(&mut reducer, &bridge, NEXT, Down));
        assert!(!physical(&mut reducer, &bridge, CTRL, Up));
        assert!(!physical(&mut reducer, &bridge, CTRL, Down));
        assert!(!physical(&mut reducer, &bridge, NEXT, Down));
        assert!(!physical(&mut reducer, &bridge, NEXT, Up));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        assert!(receiver.try_recv().is_ok());
        let notice = bridge.take_current().unwrap();
        assert_eq!(notice.focus, FOCUS);
        assert_eq!(notice.scope, SCOPE);
        assert!(bridge.is_current(notice));

        bridge.invalidate();
        assert!(!bridge.is_current(notice));
        assert!(!physical(&mut reducer, &bridge, CTRL, Up));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        let fake_up = KeyEvent {
            provenance: InputProvenance::SelfInjected,
            ..key(NEXT, Up)
        };
        assert!(!reducer.process(
            fake_up,
            Some(FOCUS),
            5,
            ShortcutAdmission::All,
            GENERATION,
            &bridge
        ));
        assert!(reducer.has_owned_cycle());
        assert!(physical(&mut reducer, &bridge, NEXT, Up));
        assert!(!reducer.has_owned_cycle());
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn playback_shortcut_fails_open_when_unscoped_exclusive_injected_or_wake_unavailable() {
        use KeyTransition::{Down, Up};
        let (wake, receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        let mut reducer = reducer(|_| false);
        bridge.acknowledge(GENERATION);
        assert!(!physical(&mut reducer, &bridge, CANCEL, Down));
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut reducer, &bridge, CANCEL, Down));
        assert!(!physical(&mut reducer, &bridge, CANCEL, Up));

        assert!(!reducer.process(
            key(CANCEL, Down),
            Some(FOCUS),
            5,
            ShortcutAdmission::None,
            GENERATION,
            &bridge
        ));
        assert!(!physical(&mut reducer, &bridge, CANCEL, Up));
        for provenance in [
            InputProvenance::SelfInjected,
            InputProvenance::ExternalInjected,
        ] {
            let injected = KeyEvent {
                provenance,
                ..key(CANCEL, Down)
            };
            assert!(!reducer.process(
                injected,
                Some(FOCUS),
                5,
                ShortcutAdmission::All,
                GENERATION,
                &bridge
            ));
            assert!(!reducer.process(
                KeyEvent {
                    transition: Up,
                    ..injected
                },
                Some(FOCUS),
                5,
                ShortcutAdmission::All,
                GENERATION,
                &bridge
            ));
        }
        assert!(!reducer.process(
            key(CANCEL, Down),
            None,
            5,
            ShortcutAdmission::All,
            GENERATION,
            &bridge
        ));
        assert!(!physical(&mut reducer, &bridge, CANCEL, Up));
        assert!(receiver.try_recv().is_err());
        drop(receiver);
        assert!(!physical(&mut reducer, &bridge, CANCEL, Down));
        assert!(!reducer.has_owned_cycle());
        assert!(bridge.take_current().is_none());
    }

    #[test]
    fn playback_shortcut_notices_fence_advance_intervals_and_cancel_only_the_exact_run() {
        use KeyTransition::{Down, Up};
        let (wake, receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        let mut reducer = reducer(|_| false);
        bridge.acknowledge(GENERATION);
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut reducer, &bridge, CTRL, Down));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        assert!(bridge.take_cancel_for_run(SCOPE.run().unwrap()).is_none());
        let next = bridge.take_current().unwrap();
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Run {
                run: SCOPE.run().unwrap(),
                advance: None,
            }),
        );
        assert!(!bridge.is_current(next));
        assert!(physical(&mut reducer, &bridge, CANCEL, Down));
        assert!(
            bridge
                .take_cancel_for_run(SCOPE.run().unwrap() + 1)
                .is_none()
        );
        let cancel = bridge.take_cancel_for_run(SCOPE.run().unwrap()).unwrap();
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Run {
                run: SCOPE.run().unwrap(),
                advance: Some(5),
            }),
        );
        assert!(bridge.is_current(cancel));
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Run {
                run: 6,
                advance: Some(7),
            }),
        );
        assert!(!bridge.is_current(cancel));
        assert!(physical(&mut reducer, &bridge, CANCEL, Up));
        assert!(physical(&mut reducer, &bridge, NEXT, Up));
        assert_eq!(receiver.try_iter().count(), 2);
    }

    #[test]
    fn playback_shortcut_rejects_cofiring_ctrl_v_routes() {
        for chord in ["V", "Ctrl+V", "Ctrl+Shift+V"] {
            assert!(
                PlaybackShortcutReducer::new(vec![route(PlaybackShortcut::Next, chord)], |_| false)
                    .is_err()
            );
        }
    }

    #[test]
    fn preparation_cancel_requires_its_exact_foreground_and_cannot_alias_a_run() {
        let (wake, receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        bridge.acknowledge(GENERATION);
        let preparation = PlaybackPreparation {
            id: SCOPE.run().unwrap(),
            focus: FOCUS,
        };
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Preparation(preparation)),
        );
        for focus in [
            PasteFocus { hwnd: 43, ..FOCUS },
            PasteFocus {
                process_id: 9,
                ..FOCUS
            },
            PasteFocus {
                thread_id: 10,
                ..FOCUS
            },
        ] {
            assert!(!bridge.admit(GENERATION, PlaybackShortcut::Cancel, focus));
        }
        assert!(!bridge.admit(GENERATION, PlaybackShortcut::Next, FOCUS));
        assert!(bridge.admit(GENERATION, PlaybackShortcut::Cancel, FOCUS));
        assert!(!bridge.cancel_admitted(GENERATION, preparation.id));
        let notice = bridge.take_current().unwrap();
        assert!(bridge.is_current(notice));
        assert_eq!(
            bridge.transition_preparation(GENERATION, preparation, None),
            PreparationTransition::Cancelled
        );
        assert!(!bridge.is_current(notice));
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!bridge.cancel_admitted(GENERATION, preparation.id));
        assert_eq!(receiver.try_iter().count(), 1);
    }

    #[test]
    fn preparation_promotion_consumes_an_admitted_cancel_or_atomically_retires_scope() {
        let (wake, _receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        bridge.acknowledge(GENERATION);
        let original = PlaybackPreparation {
            id: 31,
            focus: FOCUS,
        };
        let moved = PlaybackPreparation {
            focus: PasteFocus { hwnd: 43, ..FOCUS },
            ..original
        };
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Preparation(original)),
        );
        assert_eq!(
            bridge.transition_preparation(GENERATION, original, Some(moved)),
            PreparationTransition::Advanced
        );
        assert!(!bridge.admit(GENERATION, PlaybackShortcut::Cancel, FOCUS));
        let stale_observer = PlaybackShortcutGeneration {
            observer: GENERATION.observer + 1,
            ..GENERATION
        };
        assert_eq!(
            bridge.transition_preparation(stale_observer, moved, None),
            PreparationTransition::Stale
        );
        assert_eq!(
            bridge.transition_preparation(GENERATION, original, None),
            PreparationTransition::Stale
        );
        assert!(bridge.admit(GENERATION, PlaybackShortcut::Cancel, moved.focus));
        assert_eq!(
            bridge.transition_preparation(GENERATION, moved, None),
            PreparationTransition::Cancelled
        );
        assert!(bridge.take_current().is_none());
        assert!(!bridge.admit(GENERATION, PlaybackShortcut::Cancel, moved.focus));

        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Preparation(original)),
        );
        assert_eq!(
            bridge.transition_preparation(GENERATION, original, None),
            PreparationTransition::Advanced
        );
        assert!(!bridge.admit(GENERATION, PlaybackShortcut::Cancel, original.focus));
    }

    #[test]
    fn preparation_terminal_completion_resolves_cancel_after_nonterminal_check() {
        let (wake, _receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        bridge.acknowledge(GENERATION);
        let preparation = PlaybackPreparation {
            id: 32,
            focus: FOCUS,
        };
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope::Preparation(preparation)),
        );
        assert_eq!(
            bridge.transition_preparation(GENERATION, preparation, Some(preparation)),
            PreparationTransition::Advanced
        );
        assert!(bridge.admit(GENERATION, PlaybackShortcut::Cancel, preparation.focus));

        // Terminal Preview and a refused Start both close the exact scope,
        // even if they no longer have authority to use its foreground.
        let different_foreground = PasteFocus { hwnd: 43, ..FOCUS };
        assert!(!bridge.admit(GENERATION, PlaybackShortcut::Cancel, different_foreground));
        assert_eq!(
            bridge.transition_preparation(GENERATION, preparation, None),
            PreparationTransition::Cancelled
        );
        assert!(bridge.take_current().is_none());
        assert_eq!(
            bridge.transition_preparation(GENERATION, preparation, None),
            PreparationTransition::Stale
        );
    }

    #[test]
    fn saved_start_admits_one_exact_idle_edge_and_retains_its_release() {
        use KeyTransition::{Down, Repeat, Up};
        let id = SequenceId::from_raw(17).unwrap();
        let shortcut = PlaybackShortcut::Start(id);
        let route = route(shortcut, "F13");
        let (mut hook, _, wake) = replacement_hook(vec![route]);
        hook.bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        assert!(!physical(&mut hook.reducer, &hook.bridge, NEXT, Up));

        hook.bridge
            .publish_scope(GENERATION, Some(PlaybackShortcutScope::Idle));
        assert!(!hook.reducer.process(
            key(NEXT, Down),
            Some(FOCUS),
            FOCUS.process_id,
            ShortcutAdmission::All,
            GENERATION,
            &hook.bridge
        ));
        assert!(!physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        let notice = hook.bridge.take_current().unwrap();
        assert_eq!(notice.shortcut, shortcut);
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Repeat));
        assert!(hook.bridge.take_current().is_none());
        let claim = hook.bridge.claim_saved_start(notice, FOCUS, 5).unwrap();
        assert_eq!(
            claim,
            SavedStartClaim {
                id,
                hotkey: route.hotkey,
                focus: FOCUS,
                generation: GENERATION,
                edge: notice.edge,
            }
        );
        assert!(hook.bridge.claim_saved_start(notice, FOCUS, 5).is_none());
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
        assert!(!physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        assert_eq!(wake.try_iter().count(), 1);
    }

    #[test]
    fn saved_start_claims_distinguish_identical_routes_and_targets_by_physical_edge() {
        use KeyTransition::{Down, Up};
        let id = SequenceId::from_raw(17).unwrap();
        let route = route(PlaybackShortcut::Start(id), "F13");
        let (mut hook, _, wake) = replacement_hook(vec![route]);
        let claims = [(); 2].map(|_| {
            hook.bridge.publish_scope(GENERATION, Some(PlaybackShortcutScope::Idle));
            assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
            let notice = hook.bridge.take_current().unwrap();
            let claim = hook.bridge.claim_saved_start(notice, FOCUS, 5).unwrap();
            assert_eq!(claim.edge, notice.edge);
            assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
            claim
        });
        assert_eq!(claims[0].id(), claims[1].id());
        assert_eq!(claims[0].hotkey(), claims[1].hotkey());
        assert_eq!(claims[0].focus(), claims[1].focus());
        assert_eq!(claims[0].generation(), claims[1].generation());
        assert_ne!(claims[0], claims[1]);
        assert_eq!(wake.try_iter().count(), 2);
    }

    #[test]
    fn saved_start_rejects_changed_foreground_and_retired_notice_permanently() {
        use KeyTransition::{Down, Up};
        let id = SequenceId::from_raw(17).unwrap();
        let (mut hook, installation, _wake) =
            replacement_hook(vec![route(PlaybackShortcut::Start(id), "F13")]);
        hook.bridge
            .publish_scope(GENERATION, Some(PlaybackShortcutScope::Idle));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        let first = hook.bridge.take_current().unwrap();
        let moved = PasteFocus {
            thread_id: FOCUS.thread_id + 1,
            ..FOCUS
        };
        assert!(hook.bridge.claim_saved_start(first, moved, 5).is_none());
        assert!(hook.bridge.claim_saved_start(first, FOCUS, 5).is_none());
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        let second = hook.bridge.take_current().unwrap();
        let generation = PlaybackShortcutGeneration {
            observer: GENERATION.observer + 1,
            ..GENERATION
        };
        hook.bridge.invalidate();
        hook.bridge
            .acknowledge_startup(PlaybackShortcutInstallation {
                generation,
                ..installation
            });
        hook.bridge
            .publish_scope(generation, Some(PlaybackShortcutScope::Idle));
        assert!(hook.bridge.claim_saved_start(second, FOCUS, 5).is_none());
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
    }

    #[test]
    fn playback_shortcut_refusal_rearms_only_the_exact_released_edge() {
        use KeyTransition::{Down, Up};
        let (wake, receiver) = mpsc::channel();
        let bridge = PlaybackShortcutBridge::new(wake);
        let mut reducer = reducer(|_| false);
        bridge.acknowledge(GENERATION);
        bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut reducer, &bridge, CTRL, Down));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        let refused_next = bridge.take_current().unwrap();
        assert!(bridge.refuse(refused_next));
        assert!(!bridge.is_current(refused_next));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        assert!(bridge.take_current().is_none());
        assert!(physical(&mut reducer, &bridge, NEXT, Up));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        let replacement_next = bridge.take_current().unwrap();
        assert!(!bridge.refuse(refused_next));
        assert!(bridge.is_current(replacement_next));

        assert!(physical(&mut reducer, &bridge, CANCEL, Down));
        let refused_cancel = bridge.take_current().unwrap();
        assert!(!bridge.is_current(replacement_next));
        assert!(bridge.refuse(refused_cancel));
        assert!(!bridge.is_current(replacement_next));
        assert!(physical(&mut reducer, &bridge, NEXT, Up));
        assert!(physical(&mut reducer, &bridge, NEXT, Down));
        assert_eq!(
            bridge.take_current().unwrap().shortcut,
            PlaybackShortcut::Next
        );
        assert_eq!(receiver.try_iter().count(), 4);
    }

    #[test]
    fn playback_shortcut_native_reload_and_orderly_stop_drain_the_accepted_release() {
        use super::super::{LifecycleCancellation, PlaybackShortcutHook};
        use KeyTransition::{Down, Up};
        use std::sync::Arc;

        for reason in [
            LifecycleCancellation::SettingsReload,
            LifecycleCancellation::Shutdown,
        ] {
            let (wake, receiver) = mpsc::channel();
            let mut hook = PlaybackShortcutHook {
                reducer: reducer(|_| false),
                bridge: Arc::new(PlaybackShortcutBridge::new(wake)),
                generation: GENERATION,
                replacement: None,
            };
            hook.bridge.acknowledge(hook.generation);
            hook.bridge.publish_scope(hook.generation, Some(SCOPE));
            assert!(physical(&mut hook.reducer, &hook.bridge, CANCEL, Down));
            let notice = hook.bridge.take_current().unwrap();
            hook.retire(reason, |_| {
                panic!("continuous lifecycle must not sample a new baseline")
            });
            assert!(!hook.bridge.is_current(notice));
            assert!(hook.reducer.has_owned_cycle());
            assert!(physical(&mut hook.reducer, &hook.bridge, CANCEL, Down));
            assert!(physical(&mut hook.reducer, &hook.bridge, CANCEL, Up));
            assert!(!hook.reducer.has_owned_cycle());
            assert!(!physical(&mut hook.reducer, &hook.bridge, CANCEL, Down));
            assert_eq!(receiver.try_iter().count(), 1);
        }
    }

    #[test]
    fn playback_shortcut_cancel_can_own_a_distinct_key_while_physical_v_drains() {
        use super::super::{PlaybackShortcutHook, process_playback_input};
        use crate::paste_sequence::admission::{PasteAdmissionBridge, PhysicalPasteReducer};
        use KeyTransition::{Down, Repeat, Up};
        use std::sync::Arc;

        const V: u32 = 0x56;
        let (wake, receiver) = mpsc::channel();
        let paste = Arc::new(PasteAdmissionBridge::default());
        paste.install_wake(wake.clone());
        paste.allow_test_routes();
        paste.observer_live(true);
        paste.publish(4, Some(7), true);
        let mut physical = PhysicalPasteReducer::new([false; 9]);
        let mut shortcut = PlaybackShortcutHook {
            reducer: reducer(|_| false),
            bridge: Arc::new(PlaybackShortcutBridge::new(wake)),
            generation: GENERATION,
            replacement: None,
        };
        shortcut.bridge.acknowledge(GENERATION);
        shortcut.bridge.publish_scope(GENERATION, Some(SCOPE));
        let handle = |physical: &mut PhysicalPasteReducer,
                      shortcut: &mut PlaybackShortcutHook,
                      vk,
                      transition,
                      allowed| {
            process_playback_input(
                physical,
                &paste,
                Some(shortcut),
                key(vk, transition),
                Some(FOCUS),
                5,
                allowed,
            )
        };

        assert!(!handle(&mut physical, &mut shortcut, CTRL, Down, true));
        assert!(handle(&mut physical, &mut shortcut, V, Down, true));
        assert!(physical.has_owned_cycle());
        assert!(!handle(&mut physical, &mut shortcut, NEXT, Down, true));
        assert!(shortcut.bridge.take_current().is_none());
        assert!(handle(&mut physical, &mut shortcut, CANCEL, Down, true));
        assert_eq!(
            shortcut.bridge.take_current().unwrap().shortcut,
            PlaybackShortcut::Cancel
        );
        assert!(shortcut.reducer.has_owned_cycle());
        assert!(physical.has_owned_cycle());

        paste.invalidate();
        shortcut.bridge.invalidate();
        assert!(handle(&mut physical, &mut shortcut, V, Repeat, false));
        assert!(handle(&mut physical, &mut shortcut, CANCEL, Repeat, false));
        assert!(handle(&mut physical, &mut shortcut, V, Up, false));
        assert!(!physical.has_owned_cycle());
        assert!(shortcut.reducer.has_owned_cycle());
        assert!(handle(&mut physical, &mut shortcut, CANCEL, Up, false));
        assert!(!shortcut.reducer.has_owned_cycle());
        assert!(!handle(&mut physical, &mut shortcut, NEXT, Up, true));
        assert!(!handle(&mut physical, &mut shortcut, CTRL, Up, true));
        assert_eq!(receiver.try_iter().count(), 2);
    }

    fn replacement_hook(
        routes: Vec<PlaybackShortcutRoute>,
    ) -> (
        super::super::PlaybackShortcutHook,
        PlaybackShortcutInstallation,
        mpsc::Receiver<()>,
    ) {
        let (wake, receiver) = mpsc::channel();
        let bridge = Arc::new(PlaybackShortcutBridge::new(wake));
        let installation = PlaybackShortcutInstallation {
            generation: GENERATION,
            routes,
        };
        let reducer = PlaybackShortcutReducer::new(installation.routes.clone(), |_| false)
            .ok()
            .unwrap();
        bridge.acknowledge_startup(installation.clone());
        (
            super::super::PlaybackShortcutHook {
                reducer,
                bridge,
                generation: GENERATION,
                replacement: None,
            },
            installation,
            receiver,
        )
    }

    #[test]
    fn playback_shortcut_stock_reload_and_restore_keep_exact_routes_after_drain() {
        use super::super::{PendingRouteHandoffs, RouteHandoff};
        use KeyTransition::{Down, Up};

        for routes in [vec![], vec![route(PlaybackShortcut::Cancel, "F14")]] {
            let (mut hook, mut previous, _wake) = replacement_hook(routes.clone());
            for _ in 0..2 {
                let old = previous.generation;
                hook.bridge.publish_scope(old, Some(SCOPE));
                let held = hook.reducer.process(
                    key(CANCEL, Down), Some(FOCUS), 5, ShortcutAdmission::All, old, &hook.bridge,
                );
                assert_eq!(held, !routes.is_empty());
                let notice = hook.bridge.take_current();
                let (reload, ticket) = hook.bridge.prepare_replacement(&previous, routes.clone()).unwrap();
                assert!(hook.bridge.installation().is_none());
                hook.stage_route_reload(reload, Some(old.observer)).unwrap();
                let (policy, policy_applied) = mpsc::sync_channel(1);
                let (drain, completion) = mpsc::sync_channel(1);
                let handoff = RouteHandoff {
                    policy_applied,
                    completion,
                    playback: Some(std::cell::RefCell::new(ticket)),
                };
                let mut pending = PendingRouteHandoffs::default();
                pending.applied(hook.reducer.has_owned_cycle(), policy, drain);
                assert_eq!(handoff.try_policy_applied(), Some(Ok(())));
                assert!(hook.bridge.installation().is_none());
                if held {
                    assert!(handoff.try_complete().is_none());
                    assert!(!hook.bridge.is_current(notice.unwrap()));
                }
                assert_eq!(hook.reducer.process(
                    key(CANCEL, Up), Some(FOCUS), 5, ShortcutAdmission::All, hook.generation, &hook.bridge,
                ), held);
                assert_eq!(pending.acknowledge_if_drained(hook.reducer.has_owned_cycle()), held);
                assert_eq!(handoff.try_complete(), Some(Ok(())));
                previous = hook.bridge.installation().unwrap();
                assert_eq!(previous.routes, routes);
                assert_eq!(previous.generation, hook.generation);
                assert_eq!(hook.generation.routes, old.routes + 1);
                assert_eq!(hook.generation.observer, old.observer);
                assert!(!hook.bridge.replacement_fenced());
                hook.bridge.publish_scope(old, Some(SCOPE));
                assert!(!hook.bridge.admit(hook.generation, PlaybackShortcut::Cancel, FOCUS));
            }
        }
    }

    #[test]
    fn playback_shortcut_stock_reload_rejects_drift_and_lost_acknowledgement() {
        for case in 0..4 {
            let (mut hook, previous, _wake) = replacement_hook(vec![]);
            let desired = if case == 0 {
                vec![route(PlaybackShortcut::Cancel, "F14")]
            } else {
                vec![]
            };
            let (reload, mut ticket) = hook.bridge.prepare_replacement(&previous, desired).unwrap();
            let observer = (case != 1).then_some(GENERATION.observer);
            let staged = hook.stage_route_reload(reload, observer);
            assert_eq!(staged.is_ok(), case >= 2);
            if case == 3 {
                drop(ticket);
            } else {
                if case == 2 {
                    hook.bridge.invalidate();
                }
                assert!(matches!(ticket.try_complete(), Some(Err(_))));
            }
            assert!(hook.bridge.installation().is_none());
            assert!(hook.bridge.replacement_fenced());
        }
    }

    #[test]
    fn playback_shortcut_replacement_installs_from_empty_only_after_exact_receipt() {
        let (mut hook, empty, _wake) = replacement_hook(Vec::new());
        let routes = vec![route(PlaybackShortcut::Cancel, "F14")];
        let (prepared, mut ticket) = hook
            .bridge
            .prepare_replacement(&empty, routes.clone())
            .ok()
            .unwrap();
        assert!(hook.bridge.installation().is_none());
        assert!(hook.bridge.replacement_fenced());
        assert!(
            hook.bridge
                .prepare_replacement(&empty, routes.clone())
                .is_err()
        );
        assert!(hook.queue_replacement(prepared));
        assert!(hook.settle_replacement(false, Some(GENERATION.observer), |_| false));
        assert!(
            hook.bridge.installation().is_none(),
            "staged native routes remain disarmed"
        );
        let receipt = ticket.try_complete().unwrap().unwrap();
        assert_eq!(receipt.request, ticket.request());
        assert_eq!(receipt.previous, empty);
        assert_eq!(receipt.installed.routes, routes);
        assert_eq!(receipt.installed.generation.routes, GENERATION.routes + 1);
        assert_eq!(hook.bridge.installation(), Some(receipt.installed));
        assert!(!hook.bridge.replacement_fenced());
    }

    #[test]
    fn playback_shortcut_replacement_drains_owned_release_and_samples_new_held_primary() {
        use KeyTransition::{Down, Repeat, Up};
        let old_routes = vec![route(PlaybackShortcut::Next, "Ctrl+F13")];
        let (mut hook, old, wake) = replacement_hook(old_routes);
        hook.bridge.publish_scope(GENERATION, Some(SCOPE));
        assert!(!physical(&mut hook.reducer, &hook.bridge, CTRL, Down));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Down));
        let old_notice = hook.bridge.take_current().unwrap();

        let routes = vec![route(PlaybackShortcut::Cancel, "F14")];
        let (prepared, mut ticket) = hook.bridge.prepare_replacement(&old, routes).ok().unwrap();
        assert!(hook.queue_replacement(prepared));
        assert!(
            !hook.settle_replacement(true, Some(GENERATION.observer), |_| panic!(
                "old key is still owned"
            ))
        );
        assert!(ticket.try_complete().is_none());
        assert!(!hook.bridge.is_current(old_notice));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Repeat));
        assert!(physical(&mut hook.reducer, &hook.bridge, NEXT, Up));
        assert!(hook.settle_replacement(false, Some(GENERATION.observer), |vk| vk == CANCEL));
        let generation = ticket.try_complete().unwrap().unwrap().installed.generation;
        hook.bridge.publish_scope(generation, Some(SCOPE));
        let mut key_edge = |transition| {
            hook.reducer.process(
                key(CANCEL, transition),
                Some(FOCUS),
                5,
                ShortcutAdmission::All,
                generation,
                &hook.bridge,
            )
        };
        assert!(
            !key_edge(Down),
            "held-at-install primary cannot be admitted"
        );
        assert!(!key_edge(Up));
        assert!(key_edge(Down));
        assert_eq!(hook.bridge.take_current().unwrap().generation, generation);
        assert_eq!(wake.try_iter().count(), 2);
    }

    #[test]
    fn playback_shortcut_replacement_rejection_and_inverse_preserve_exact_authority() {
        let (mut hook, old, _wake) = replacement_hook(Vec::new());
        let invalid = vec![route(PlaybackShortcut::Next, "V")];
        let Err(PlaybackShortcutReplacementError::Rejected { installed, .. }) =
            hook.bridge.prepare_replacement(&old, invalid)
        else {
            panic!("invalid routes must reject with the installed prior")
        };
        assert_eq!(installed, old);
        let mut stale = old.clone();
        stale.generation.observer += 1;
        let Err(PlaybackShortcutReplacementError::Rejected { installed, .. }) =
            hook.bridge.prepare_replacement(&stale, Vec::new())
        else {
            panic!("a stale expected observer must not fence the current installation")
        };
        assert_eq!(installed, old);
        assert_eq!(hook.bridge.installation(), Some(old.clone()));

        let routes = vec![route(PlaybackShortcut::Cancel, "F14")];
        let (prepare, mut ticket) = hook.bridge.prepare_replacement(&old, routes).ok().unwrap();
        assert!(hook.queue_replacement(prepare));
        assert!(hook.settle_replacement(false, Some(GENERATION.observer), |_| false));
        let installed = ticket.try_complete().unwrap().unwrap().installed;
        let (inverse, mut inverse_ticket) = hook
            .bridge
            .prepare_replacement(&installed, old.routes)
            .ok()
            .unwrap();
        assert_ne!(ticket.request(), inverse_ticket.request());
        assert!(hook.queue_replacement(inverse));
        assert!(hook.settle_replacement(false, Some(GENERATION.observer), |_| false));
        let restored = inverse_ticket.try_complete().unwrap().unwrap().installed;
        assert!(restored.routes.is_empty());
        assert_eq!(restored.generation.routes, GENERATION.routes + 2);
        assert_eq!(hook.bridge.installation(), Some(restored));
    }

    #[test]
    fn playback_shortcut_replacement_lost_receipt_or_observer_stays_disarmed() {
        let routes = vec![route(PlaybackShortcut::Cancel, "F14")];
        for lose_observer in [false, true] {
            let (mut hook, old, _wake) = replacement_hook(Vec::new());
            let (prepared, mut ticket) = hook
                .bridge
                .prepare_replacement(&old, routes.clone())
                .ok()
                .unwrap();
            assert!(hook.queue_replacement(prepared));
            if lose_observer {
                assert!(hook.settle_replacement(false, None, |_| panic!(
                    "stale observer cannot sample keys"
                )));
                assert!(matches!(
                    ticket.try_complete(),
                    Some(Err(PlaybackShortcutReplacementError::Unavailable(_)))
                ));
                assert_eq!(hook.generation, old.generation);
            } else {
                assert!(hook.settle_replacement(false, Some(GENERATION.observer), |_| false));
                drop(ticket);
                assert_ne!(
                    hook.generation, old.generation,
                    "even a staged install requires receipt adoption"
                );
            }
            assert!(hook.bridge.installation().is_none());
            assert!(hook.bridge.replacement_fenced());
            assert!(
                hook.bridge
                    .prepare_replacement(&old, routes.clone())
                    .is_err()
            );
        }
    }
}

const MODIFIERS: [u32; 8] = [0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5];
const UNQUALIFIED_MODIFIERS: [u32; 3] = [0x10, 0x11, 0x12];

/// Hook-thread state. A sampled, already held key is untrusted until release.
pub struct PlaybackShortcutReducer {
    routes: Vec<PlaybackShortcutRoute>,
    physical: [bool; 256],
    untrusted: [bool; 256],
    injected: [bool; 256],
    owned: [bool; 256],
}

impl PlaybackShortcutReducer {
    pub(super) fn routes(&self) -> &[PlaybackShortcutRoute] {
        &self.routes
    }

    /// Sample only installed chord primaries and modifiers. This baseline
    /// blocks held keys and cannot itself admit any shortcut.
    pub fn new(
        routes: Vec<PlaybackShortcutRoute>,
        held: impl Fn(u32) -> bool,
    ) -> Result<Self, &'static str> {
        let mut untrusted = [false; 256];
        for vk in MODIFIERS {
            untrusted[vk as usize] = held(vk);
        }
        let paste = crate::hotkey::parse_hotkey("Ctrl+V").expect("fixed paste chord");
        for (index, route) in routes.iter().enumerate() {
            let Some(vk) = vk_from_key(route.hotkey.key) else {
                return Err("Unsupported playback shortcut key");
            };
            if hotkeys_can_cofire(route.hotkey, paste)
                || routes[..index].iter().any(|previous| {
                    previous.shortcut == route.shortcut
                        || hotkeys_can_cofire(previous.hotkey, route.hotkey)
                })
            {
                return Err("Overlapping playback shortcuts");
            }
            untrusted[vk as usize] = held(vk);
        }
        Ok(Self {
            routes,
            physical: [false; 256],
            untrusted,
            injected: [false; 256],
            owned: [false; 256],
        })
    }

    pub fn has_owned_cycle(&self) -> bool {
        self.owned.iter().any(|owned| *owned)
    }

    /// Reset after the observer loses input continuity. Use a fresh trusted
    /// baseline before admitting new edges. A continuous reload must instead
    /// keep this reducer alive so matching releases remain owned.
    pub fn rebase_after_discontinuity(&mut self, held: impl Fn(u32) -> bool) {
        self.physical.fill(false);
        self.injected.fill(false);
        self.owned.fill(false);
        for vk in MODIFIERS {
            self.untrusted[vk as usize] = held(vk);
        }
        for route in &self.routes {
            if let Some(vk) = vk_from_key(route.hotkey.key) {
                self.untrusted[vk as usize] = held(vk);
            }
        }
    }

    pub(super) fn process(
        &mut self,
        event: KeyEvent,
        focus: Option<PasteFocus>,
        own_process: u32,
        admission: ShortcutAdmission,
        generation: PlaybackShortcutGeneration,
        bridge: &PlaybackShortcutBridge,
    ) -> bool {
        let index = event.vk as usize;
        if index >= self.physical.len() {
            return false;
        }
        let released = event.transition == KeyTransition::Up;
        if event.provenance != InputProvenance::Physical {
            self.injected[index] = !released;
            return false;
        }
        if released {
            self.physical[index] = false;
            self.untrusted[index] = false;
            return std::mem::take(&mut self.owned[index]);
        }
        let was_down = std::mem::replace(&mut self.physical[index], true);
        if self.owned[index] {
            return true;
        }
        if matches!(admission, ShortcutAdmission::None)
            || event.transition != KeyTransition::Down
            || was_down
            || self.untrusted[index]
            || self.injected[index]
            || MODIFIERS.iter().any(|&vk| {
                let index = vk as usize;
                self.untrusted[index] || self.injected[index]
            })
            || UNQUALIFIED_MODIFIERS.iter().any(|&vk| {
                let index = vk as usize;
                self.physical[index] || self.injected[index]
            })
        {
            return false;
        }
        let Some(route) = self.routes.iter().find(|route| {
            vk_from_key(route.hotkey.key) == Some(event.vk)
                && chord_is_down(|vk| self.physical[vk as usize], &route.hotkey)
        }) else {
            return false;
        };
        if !admission.allows(route.shortcut) {
            return false;
        }
        let Some(focus) = focus.filter(|focus| {
            focus.hwnd != 0
                && focus.process_id != 0
                && focus.thread_id != 0
                && (route.shortcut == PlaybackShortcut::Cancel || focus.eligible(own_process))
        }) else {
            return false;
        };
        if !bridge.admit(generation, route.shortcut, focus) {
            return false;
        }
        self.owned[index] = true;
        true
    }
}
