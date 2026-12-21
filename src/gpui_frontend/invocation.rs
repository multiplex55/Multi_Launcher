//! One owned generation for launcher and scoped Quick Help polling edges.
use super::*;
pub(super) use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut;
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcutBridge, PlaybackShortcutGeneration, PlaybackShortcutInstallation,
    PlaybackShortcutNotice, PlaybackShortcutScope, SavedStartClaim,
};
#[cfg(windows)]
use multi_launcher::hotkey::launcher_invocation::{
    InvocationConfig, InvocationRetirement, InvocationStartError, LauncherInvocationService,
    PriorityOwner, exclusive_owners,
};
#[cfg(windows)]
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcutReducer, PlaybackShortcutRoute as NativePlaybackRoute,
};

#[derive(Default)]
pub(super) struct Owner {
    revision: AtomicU64,
    directory_pending: AtomicU64,
    installed: Mutex<Option<Installed>>,
    playback_candidates: Vec<PlaybackShortcutRoute>,
    playback_edit: std::sync::atomic::AtomicU8,
    #[cfg(windows)]
    passive: Mutex<PassiveObserver>,
    #[cfg(windows)]
    shared_launcher: AtomicBool,
    #[cfg(windows)]
    shared_hotkey: Mutex<Option<Hotkey>>,
}

pub(super) type PlaybackShortcutRoute = (PlaybackShortcut, Hotkey);

#[cfg(windows)]
pub(super) struct PlaybackRouteEdit {
    owner: Arc<Owner>,
    uncertain: bool,
}

#[cfg(windows)]
impl PlaybackRouteEdit {
    pub(super) fn mark_uncertain(&mut self) { self.uncertain = true; }
}

#[cfg(windows)]
impl Drop for PlaybackRouteEdit {
    fn drop(&mut self) { self.owner.playback_edit.store(if self.uncertain { 2 } else { 0 }, Ordering::Release); }
}

const STARTUP_PLAYBACK_ROUTES: u64 = 1;

#[cfg(windows)]
#[derive(Default)]
enum PassiveObserver {
    #[default]
    Absent,
    Live(LauncherInvocationService),
    StartupRetiring {
        message: String,
        retirement: InvocationRetirement,
    },
}

pub(super) struct Installed {
    pub revision: u64,
    pub listener: HotkeyListener,
    pub launcher: Arc<HotkeyTrigger>,
    pub quick_help: Option<Arc<HotkeyTrigger>>,
}

#[derive(Clone)]
pub(super) struct Turn {
    owner: Arc<Owner>,
    revision: u64,
    launcher: Arc<HotkeyTrigger>,
    quick_help: Option<Arc<HotkeyTrigger>>,
}

impl Owner {
    pub(super) fn directory_pending(&self) -> Option<u64> {
        match self.directory_pending.load(Ordering::Acquire) {
            0 => None,
            generation => Some(generation),
        }
    }

    pub(super) fn mark_directory_pending(&self, generation: u64) {
        self.directory_pending.store(generation, Ordering::Release);
    }

    pub(super) fn clear_directory_pending(&self, generation: u64) {
        let _ = self.directory_pending.compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire);
    }
    pub(super) fn playback_edit_blocked(&self) -> bool { self.playback_edit.load(Ordering::Acquire) != 0 }

    #[cfg(windows)]
    pub(super) fn reserve_playback_edit(self: &Arc<Self>) -> Option<PlaybackRouteEdit> {
        let edit = self.claim_playback_edit()?;
        self.publish_playback_scope(None);
        Some(edit)
    }

    #[cfg(windows)]
    fn claim_playback_edit(self: &Arc<Self>) -> Option<PlaybackRouteEdit> {
        self.playback_edit.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).ok()?;
        Some(PlaybackRouteEdit { owner: self.clone(), uncertain: false })
    }

    #[cfg(windows)]
    pub(super) fn reserve_running_playback_edit(
        self: &Arc<Self>,
        run: u64,
        advance: u64,
    ) -> Result<(PlaybackRouteEdit, PlaybackShortcutInstallation), multi_launcher::hotkey::launcher_invocation::playback_shortcuts::RunEditFence> {
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::RunEditFence;
        let edit = self.claim_playback_edit().ok_or(RunEditFence::Stale)?;
        let (bridge, installed) = self.playback_installation().ok_or(RunEditFence::Stale)?;
        match bridge.fence_run_for_edit(installed.generation, run, advance) {
            RunEditFence::Fenced => Ok((edit, installed)),
            refused => Err(refused),
        }
    }

    #[cfg(windows)]
    pub(super) fn begin_playback_edit_replacement(
        &self, expected: &PlaybackShortcutInstallation, routes: Vec<NativePlaybackRoute>,
    ) -> Result<multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutReplacementTicket,
        multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutReplacementError> {
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutReplacementError::Unavailable;
        let passive = self.passive.lock().map_err(|_| Unavailable("Playback observer state is unavailable.".into()))?;
        let PassiveObserver::Live(service) = &*passive else { return Err(Unavailable("Playback observer is unavailable.".into())); };
        service.begin_playback_replacement(expected, routes)
    }
    pub(super) fn with_playback_candidates(playback_candidates: Vec<PlaybackShortcutRoute>) -> Self {
        Self { playback_candidates, ..Self::default() }
    }

    pub(super) fn playback_candidate(&self, shortcut: PlaybackShortcut) -> Option<Hotkey> {
        self.playback_candidates.iter().find_map(|(candidate, hotkey)| (*candidate == shortcut).then_some(*hotkey))
    }

    pub(super) fn playback_binding(&self, shortcut: PlaybackShortcut) -> (Option<Hotkey>, bool) {
        if let Some((_, installation)) = self.playback_installation() {
            let installed = installation.routes.iter().find(|route| route.shortcut == shortcut)
                .map(|route| route.hotkey);
            return (installed, installed.is_some());
        }
        (self.playback_candidate(shortcut), false)
    }

    pub(super) fn playback_observer(&self) -> Option<(Arc<PlaybackShortcutBridge>, PlaybackShortcutGeneration)> {
        let (bridge, installation) = self.playback_installation()?;
        Some((bridge, installation.generation))
    }

    pub(super) fn playback_installation(&self) -> Option<(Arc<PlaybackShortcutBridge>, PlaybackShortcutInstallation)> {
        #[cfg(windows)]
        {
            let passive = self.passive.lock().ok()?;
            let PassiveObserver::Live(service) = &*passive else { return None; };
            let bridge = service.playback_shortcuts()?;
            let installation = bridge.installation()?;
            let observer = multi_launcher::paste_sequence::admission::physical_paste_bridge().live_observer_epoch()?;
            (installation.generation.observer == observer).then_some((bridge, installation))
        }
        #[cfg(not(windows))]
        None
    }

    pub(super) fn publish_playback_scope(&self, scope: Option<PlaybackShortcutScope>) {
        if let Some((bridge, generation)) = self.playback_observer() {
            bridge.publish_scope(generation, scope);
        }
    }

    pub(super) fn take_playback_notice(&self) -> Option<(PlaybackShortcutNotice, Arc<PlaybackShortcutBridge>)> {
        let (bridge, _) = self.playback_observer()?;
        let notice = bridge.take_current()?;
        Some((notice, bridge))
    }

    pub(super) fn installed_saved_starts(&self) -> usize {
        self.playback_installation().map_or(0, |(_, installed)| installed.routes.iter()
            .filter(|route| matches!(route.shortcut, PlaybackShortcut::Start(_))).count())
    }

    pub(super) fn saved_start_current(&self, claim: SavedStartClaim, bridge: &Arc<PlaybackShortcutBridge>) -> bool {
        !self.playback_edit_blocked() && self.playback_installation().is_some_and(|(current, installed)|
            Arc::ptr_eq(&current, bridge) && installed.generation == claim.generation()
                && installed.routes.iter().any(|route| route.shortcut == PlaybackShortcut::Start(claim.id())
                    && route.hotkey == claim.hotkey()))
    }

    pub(super) fn take_playback_cancel(&self, run: u64) -> Option<(PlaybackShortcutNotice, Arc<PlaybackShortcutBridge>)> {
        let (bridge, _) = self.playback_observer()?;
        let notice = bridge.take_cancel_for_run(run)?;
        Some((notice, bridge))
    }

    #[cfg(windows)]
    pub(super) fn playback_route_conflicts(&self, launcher: Hotkey) -> bool {
        self.playback_installation().is_some_and(|(_, installation)| {
            installation.routes.iter().any(|route| crate::hotkeys_can_cofire(route.hotkey, launcher))
        })
    }

    #[cfg(windows)]
    pub(super) fn playback_replacement_fenced(&self) -> bool {
        let Ok(passive) = self.passive.lock() else { return true; };
        passive_playback_replacement_fenced(&passive)
    }

    #[cfg(windows)]
    pub(super) fn start_observer(&self, config: InvocationConfig, wake: Sender<()>) -> Result<(), String> {
        let shared_launcher = config.launcher_enabled;
        let shared_hotkey = config.hotkey;
        let mut passive = self.passive.lock().map_err(|_| "Passive invocation owner lock poisoned.".to_owned())?;
        if !matches!(*passive, PassiveObserver::Absent) {
            return Err("Passive invocation observer is already installed.".into());
        }
        let bridge = multi_launcher::paste_sequence::admission::physical_paste_bridge();
        bridge.suspend_route_policy();
        bridge.invalidate();
        let owner = Arc::new(|| {
            if exclusive_owners() == 0 {
                PriorityOwner::Launcher
            } else {
                PriorityOwner::ExclusiveTool
            }
        });
        let routes: Vec<_> = self.playback_candidates.iter().map(|&(shortcut, hotkey)| {
            NativePlaybackRoute { shortcut, hotkey }
        }).collect();
        // If the optional route set cannot be prepared, no worker was started
        // and ordinary passive observation is still safe to install.
        let result = if PlaybackShortcutReducer::new(routes.clone(), |_| false).is_ok() {
            LauncherInvocationService::start_with_playback_checked(
                config, owner, wake, routes, STARTUP_PLAYBACK_ROUTES,
            )
        } else {
            LauncherInvocationService::start_checked(config, Vec::new(), owner, wake)
        };
        match result {
            Ok(service) => *passive = PassiveObserver::Live(service),
            Err(InvocationStartError::Unavailable(message)) => return Err(message),
            Err(InvocationStartError::RetirementPending { message, retirement }) => {
                *passive = PassiveObserver::StartupRetiring { message: message.clone(), retirement };
                return Err(message);
            }
        }
        self.shared_launcher.store(shared_launcher, Ordering::Release);
        if let Ok(mut installed) = self.shared_hotkey.lock() {
            *installed = shared_launcher.then_some(shared_hotkey);
        }
        tracing::info!(shared_launcher, "GPUI invocation observer ready");
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn shared_launcher(&self) -> bool {
        self.shared_launcher.load(Ordering::Acquire)
    }

    #[cfg(windows)]
    pub(super) fn polling_triggers(&self, launcher: &Arc<HotkeyTrigger>) -> Vec<Arc<HotkeyTrigger>> {
        if self.shared_launcher() { Vec::new() } else { vec![launcher.clone()] }
    }

    #[cfg(windows)]
    pub(super) fn restore_polling(&self, turn: &Turn, wake: Sender<()>) -> Result<(), String> {
        let mut installed = self.installed.lock().map_err(|_| "Hotkey owner lock poisoned.")?;
        if !self.shared_launcher() { return Ok(()); }
        let active = installed.as_mut().filter(|active| active.revision == turn.revision && turn.current())
            .ok_or("Launcher shortcut generation changed during hook retirement.")?;
        let mut triggers = vec![active.launcher.clone()];
        triggers.extend(active.quick_help.iter().cloned());
        let fallback = HotkeyTrigger::prepare_listener(triggers, "gpui-hook-fallback", wake)?;
        active.listener.stop_checked()?;
        active.listener = fallback;
        self.shared_launcher.store(false, Ordering::Release);
        active.listener.activate();
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn with_service<T>(&self, run: impl FnOnce(&LauncherInvocationService) -> T) -> Option<T> {
        let passive = self.passive.lock().ok()?;
        let PassiveObserver::Live(service) = &*passive else { return None; };
        Some(run(service))
    }

    pub fn with_generation<T>(&self, generation: u64, claim: impl FnOnce(Hotkey) -> T) -> Option<T> {
        let installed = self.installed.lock().ok()?;
        let active = installed.as_ref()?;
        if active.revision != generation || self.revision.load(Ordering::Acquire) != generation { return None; }
        Some(claim(active.launcher.hotkey()))
    }
    pub fn install(&self, listener: HotkeyListener, launcher: Arc<HotkeyTrigger>, quick_help: Option<Arc<HotkeyTrigger>>) -> Result<(), String> {
        let mut installed = self.installed.lock().map_err(|_| "hotkey owner lock poisoned".to_owned())?;
        if installed.is_some() { return Err("hotkey owner already installed".into()); }
        let revision = self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        listener.activate();
        *installed = Some(Installed { revision, listener, launcher, quick_help });
        Ok(())
    }

    pub fn turn(self: &Arc<Self>) -> Option<Turn> {
        let installed = self.installed.lock().ok()?;
        let state = installed.as_ref()?;
        Some(Turn { owner: self.clone(), revision: state.revision, launcher: state.launcher.clone(), quick_help: state.quick_help.clone() })
    }

    pub fn stop_checked(&self) -> Result<(), String> {
        retire_workers(|| self.stop_passive(), || self.stop_polling())
    }

    fn stop_passive(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            let previous = {
                let mut passive = self.passive.lock()
                    .map_err(|_| "Passive invocation owner lock poisoned.".to_owned())?;
                match &*passive {
                    PassiveObserver::Absent => return Ok(()),
                    PassiveObserver::StartupRetiring { message, retirement }
                        if !retirement.retired() => return Err(message.clone()),
                    _ => std::mem::take(&mut *passive),
                }
            };
            if let PassiveObserver::Live(mut service) = previous {
                service.stop_checked()?;
            }
            self.shared_launcher.store(false, Ordering::Release);
            tracing::info!("GPUI passive invocation observer retired");
        }
        Ok(())
    }

    fn stop_polling(&self) -> Result<(), String> {
        let mut state = self.installed.lock().map_err(|_| "hotkey owner lock poisoned".to_owned())?;
        self.revision.fetch_add(1, Ordering::AcqRel);
        if let Some(mut installed) = state.take() {
            #[cfg(windows)]
            multi_launcher::paste_sequence::admission::physical_paste_bridge().invalidate_route_policy();
            installed.listener.stop_checked()?;
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn acknowledge_physical_paste_policy(
        &self,
        expected: (u64, Hotkey, Option<Hotkey>),
        observer_epoch: u64,
        policy: &multi_launcher::paste_sequence::admission::PhysicalPastePolicy,
        admission: &RestartAdmission,
    ) -> bool {
        let Ok(installed) = self.installed.lock() else { return false; };
        let Some(active) = installed.as_ref() else { return false; };
        let current = (active.revision, active.launcher.hotkey(), active.quick_help.as_ref().map(|trigger| trigger.hotkey()));
        if current != expected || self.revision.load(Ordering::Acquire) != active.revision {
            return false;
        }
        let Ok(passive) = self.passive.lock() else { return false; };
        matches!(*passive, PassiveObserver::Live(_)) && !passive_playback_replacement_fenced(&passive)
            && admission.claim_if_unfenced(|| {
            multi_launcher::paste_sequence::admission::physical_paste_bridge()
                .acknowledge_observed_route_policy(policy, observer_epoch)
        }).unwrap_or(false)
    }

    #[cfg(windows)]
    pub(super) fn active_routes(&self) -> Option<(u64, Hotkey, Option<Hotkey>)> {
        let installed = self.installed.lock().ok()?;
        let active = installed.as_ref()?;
        Some((active.revision, active.launcher.hotkey(), active.quick_help.as_ref().map(|trigger| trigger.hotkey())))
    }

    #[cfg(windows)]
    pub(super) fn directory_routes(&self) -> Option<(u64, Option<Hotkey>, Vec<Hotkey>)> {
        let installed = self.installed.lock().ok()?;
        let active = installed.as_ref()?;
        if !active.listener.is_active() || self.revision.load(Ordering::Acquire) != active.revision {
            return None;
        }
        let mut polling = Vec::new();
        polling.extend(active.quick_help.as_ref().map(|trigger| trigger.hotkey()));
        let shared = if self.shared_launcher() {
            self.with_service(|_| self.shared_hotkey.lock().ok().and_then(|value| *value)).flatten()
        } else {
            polling.push(active.launcher.hotkey());
            None
        };
        Some((active.revision, shared, polling))
    }

    #[cfg(windows)]
    pub(super) fn replace(&self, expected: u64, candidate: &mut Option<Installed>, fallback: &mut Option<Installed>, claim_current: impl FnOnce(&dyn Fn() -> u64) -> Option<u64>) -> Result<Option<u64>, (bool, String)> {
        let mut installed = self.installed.lock().map_err(|_| (false, "hotkey owner lock poisoned".to_owned()))?;
        if installed.as_ref().is_none_or(|active| active.revision != expected) { return Err((false, "hotkey generation changed".into())); }
        let active = installed.as_ref().ok_or_else(|| (false, "hotkey owner unavailable".to_owned()))?;
        if self.playback_replacement_fenced() {
            return Err((false, "playback shortcut replacement has not settled".into()));
        }
        if candidate.as_ref().is_some_and(|candidate| self.playback_route_conflicts(candidate.launcher.hotkey())) {
            return Err((false, "launcher shortcut conflicts with an active Paste Sequence shortcut".into()));
        }
        let replace_generation = || {
            multi_launcher::paste_sequence::admission::physical_paste_bridge().invalidate_route_policy();
            self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
        };
        let claim = active.launcher.with_publication_guard(|launcher_pending| {
            if let Some(help) = &active.quick_help {
                help.with_publication_guard(|help_pending| {
                    if launcher_pending || help_pending { None } else { claim_current(&replace_generation) }
                })
            } else if launcher_pending { Ok(None) }
            else { Ok(claim_current(&replace_generation)) }
        }).map_err(|error| (false, error))?.map_err(|error| (false, error))?;
        let Some(next) = claim else { return Ok(None); };
        let mut previous = installed.take().ok_or_else(|| (false, "hotkey owner unavailable".to_owned()))?;
        let mut candidate = candidate.take().ok_or_else(|| (false, "prepared hotkey listener unavailable".to_owned()))?;
        let mut fallback = fallback.take().ok_or_else(|| (false, "fallback hotkey listener unavailable".to_owned()))?;
        if let Err(error) = previous.listener.stop_checked() {
            fallback.revision = next;
            fallback.listener.activate();
            *installed = Some(fallback);
            return Err((true, format!("old polling listener failed to stop: {error}")));
        }
        candidate.revision = next;
        candidate.listener.activate();
        *installed = Some(candidate);
        Ok(Some(next))
    }
}

#[cfg(windows)]
fn passive_playback_replacement_fenced(passive: &PassiveObserver) -> bool {
    match passive {
        PassiveObserver::Live(service) => service.playback_shortcuts().is_some_and(|bridge| bridge.replacement_fenced()),
        _ => false,
    }
}

fn retire_workers(
    passive: impl FnOnce() -> Result<(), String>,
    polling: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let passive = passive();
    let polling = polling();
    match (passive, polling) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(format!("Passive invocation observer: {error}")),
        (Ok(()), Err(error)) => Err(format!("Polling hotkey listener: {error}")),
        (Err(passive), Err(polling)) => Err(format!(
            "Passive invocation observer: {passive}. Polling hotkey listener: {polling}"
        )),
    }
}

impl Turn {
    #[cfg(windows)]
    pub(super) fn publish_tap(&self) {
        if let Ok(mut pending) = self.launcher.open.lock() && self.current() {
            *pending = true;
        }
    }
    pub fn generation(&self) -> u64 { self.revision }
    pub fn hotkey(&self) -> Option<Hotkey> { self.current().then(|| self.launcher.hotkey()) }
    pub fn current(&self) -> bool { self.owner.revision.load(Ordering::Acquire) == self.revision }
    pub fn pending(&self) -> bool {
        if !self.current() { return true; }
        self.launcher.open.lock().map(|pending| *pending || !self.current()).unwrap_or(true)
    }
    pub fn help_pending(&self) -> bool {
        if !self.current() { return true; }
        self.quick_help.as_ref().is_some_and(|trigger| trigger.with_publication_guard(|pending| pending || !self.current()).unwrap_or(true))
    }
    pub fn take(&self) -> bool { self.current() && self.launcher.take() && self.current() }
    pub fn quick_help(&self) -> Option<Option<u64>> {
        if !self.current() { return None; }
        let stamp = self.quick_help.as_ref()?.take_scoped_stamp();
        if self.current() { stamp } else { None }
    }
    pub fn clear_quick_help(&self) {
        if self.current() && let Some(trigger) = &self.quick_help { trigger.clear_pending(); }
    }
    pub fn rollback(&self, visibility: &RootVisibility, revision: u64) -> bool {
        if !self.current() { return false; }
        if let Ok(pending) = self.launcher.open.lock() {
            if !*pending && self.current() && visibility.is_current(revision, true) {
                visibility.revert_if_current(revision, true);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
pub(super) fn test_turn() -> (Turn, Arc<HotkeyTrigger>) {
    let owner = Arc::new(Owner::default());
    owner.revision.store(1, Ordering::Release);
    let trigger = Arc::new(HotkeyTrigger::new(multi_launcher::hotkey::parse_hotkey("F2").unwrap()));
    (Turn { owner, revision: 1, launcher: trigger.clone(), quick_help: None }, trigger)
}

#[cfg(test)]
mod tests {
    use super::{Owner, Turn, retire_workers};
    use multi_launcher::hotkey::{parse_hotkey, runtime::HotkeyTrigger};
    use std::sync::{Arc, atomic::Ordering};

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn shared_launcher_excludes_polling_and_retired_taps_cannot_publish() {
        let (turn, trigger) = super::test_turn();
        assert_eq!(turn.owner.polling_triggers(&trigger).len(), 1);
        turn.owner.shared_launcher.store(true, Ordering::Release);
        assert!(turn.owner.polling_triggers(&trigger).is_empty());
        turn.publish_tap();
        assert!(turn.take());
        turn.owner.revision.fetch_add(1, Ordering::AcqRel);
        turn.publish_tap();
        assert!(!trigger.take());
    }

    #[test]
    fn passive_invocation_shutdown_drains_both_workers_and_preserves_failures() {
        let seen = std::cell::RefCell::new(Vec::new());
        let error = retire_workers(
            || {
                seen.borrow_mut().push("passive");
                Err("observer timeout".into())
            },
            || {
                seen.borrow_mut().push("polling");
                Err("polling timeout".into())
            },
        ).unwrap_err();
        assert_eq!(*seen.borrow(), ["passive", "polling"]);
        assert_eq!(
            error,
            "Passive invocation observer: observer timeout. Polling hotkey listener: polling timeout"
        );
        let owner = Owner::default();
        assert!(owner.stop_checked().is_ok());
        assert!(owner.stop_checked().is_ok());
    }

    #[test]
    fn current_turn_observes_pending_without_consuming_and_retired_turn_cannot_take() {
        let owner = Arc::new(Owner::default());
        owner.revision.store(1, Ordering::Release);
        let launcher = Arc::new(HotkeyTrigger::new(parse_hotkey("F2").unwrap()));
        let turn = Turn { owner: owner.clone(), revision: 1, launcher: launcher.clone(), quick_help: None };
        assert!(!turn.pending());
        *launcher.open.lock().unwrap() = true;
        assert!(turn.pending());
        assert!(turn.pending());
        assert!(turn.take());
        *launcher.open.lock().unwrap() = true;
        owner.revision.fetch_add(1, Ordering::AcqRel);
        assert!(!turn.take());
        assert!(*launcher.open.lock().unwrap());
    }
}
