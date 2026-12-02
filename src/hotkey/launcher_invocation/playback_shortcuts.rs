//! Scoped Next and Cancel admission for the shared Windows keyboard observer.
use super::{InputProvenance, KeyEvent, KeyTransition, chord_is_down, vk_from_key};
use crate::hotkey::{Hotkey, validation::hotkeys_can_cofire};
use crate::paste_sequence::admission::PasteFocus;
use std::sync::{Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackShortcut {
    Next,
    Cancel,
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

/// Each AwaitAdvance interval needs a fresh identity, even within one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutScope {
    pub run: u64,
    pub advance: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackShortcutNotice {
    pub generation: PlaybackShortcutGeneration,
    pub scope: PlaybackShortcutScope,
    pub shortcut: PlaybackShortcut,
    pub focus: PasteFocus,
}

#[derive(Default)]
struct Admission {
    generation: Option<PlaybackShortcutGeneration>,
    scope: Option<PlaybackShortcutScope>,
    next_admitted: bool,
    cancel_admitted: bool,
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

    pub fn acknowledge(&self, generation: PlaybackShortcutGeneration) {
        if let Ok(mut state) = self.state.lock()
            && state.generation != Some(generation)
        {
            *state = Admission {
                generation: Some(generation),
                ..Admission::default()
            };
        }
    }

    pub fn invalidate(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = Admission::default();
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
        if state.generation != Some(generation) || state.scope == scope {
            return;
        }
        if state.scope.map(|scope| scope.run) != scope.map(|scope| scope.run) {
            state.cancel_admitted = false;
        }
        state.next_admitted = false;
        state.scope = scope;
        // A Next edge belongs to the old AwaitAdvance interval. Cancel only
        // needs the exact run and remains valid as that interval changes.
        if state.pending.is_some_and(|notice| !state.current(notice)) {
            state.pending = None;
        }
    }

    pub fn take_current(&self) -> Option<PlaybackShortcutNotice> {
        let mut state = self.state.lock().ok()?;
        state.pending.take().filter(|notice| state.current(*notice))
    }

    pub fn is_current(&self, notice: PlaybackShortcutNotice) -> bool {
        self.state.lock().is_ok_and(|state| state.current(notice))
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
        let Some(scope) = state.scope.filter(|_| state.generation == Some(generation)) else {
            return false;
        };
        if state.cancel_admitted
            || (shortcut == PlaybackShortcut::Next
                && (scope.advance.is_none() || state.next_admitted || state.pending.is_some()))
        {
            return false;
        }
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
        };
        state.pending = Some(notice);
        match shortcut {
            PlaybackShortcut::Next => state.next_admitted = true,
            PlaybackShortcut::Cancel => state.cancel_admitted = true,
        }
        true
    }
}

impl Admission {
    fn current(&self, notice: PlaybackShortcutNotice) -> bool {
        self.generation == Some(notice.generation)
            && self.scope.is_some_and(|scope| {
                scope.run == notice.scope.run
                    && match notice.shortcut {
                        PlaybackShortcut::Next => {
                            self.next_admitted && !self.cancel_admitted && scope == notice.scope
                        }
                        PlaybackShortcut::Cancel => self.cancel_admitted,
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
    const SCOPE: PlaybackShortcutScope = PlaybackShortcutScope {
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
            true,
            GENERATION,
            bridge,
        )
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
        assert!(!reducer.process(fake_up, Some(FOCUS), 5, true, GENERATION, &bridge));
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
            false,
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
            assert!(!reducer.process(injected, Some(FOCUS), 5, true, GENERATION, &bridge));
            assert!(!reducer.process(
                KeyEvent {
                    transition: Up,
                    ..injected
                },
                Some(FOCUS),
                5,
                true,
                GENERATION,
                &bridge
            ));
        }
        assert!(!reducer.process(key(CANCEL, Down), None, 5, true, GENERATION, &bridge));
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
        let next = bridge.take_current().unwrap();
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope {
                advance: None,
                ..SCOPE
            }),
        );
        assert!(!bridge.is_current(next));
        assert!(physical(&mut reducer, &bridge, CANCEL, Down));
        let cancel = bridge.take_current().unwrap();
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope {
                advance: Some(5),
                ..SCOPE
            }),
        );
        assert!(bridge.is_current(cancel));
        bridge.publish_scope(
            GENERATION,
            Some(PlaybackShortcutScope {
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

    pub fn process(
        &mut self,
        event: KeyEvent,
        focus: Option<PasteFocus>,
        own_process: u32,
        allowed: bool,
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
        if !allowed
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
