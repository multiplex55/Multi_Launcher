//! One owned generation for launcher and scoped Quick Help polling edges.
use super::*;
use multi_launcher::settings::Settings;
pub(super) use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut;
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcutBridge, PlaybackShortcutGeneration, PlaybackShortcutInstallation,
    PlaybackShortcutNotice, PlaybackShortcutScope, SavedStartClaim,
};
#[cfg(windows)]
use multi_launcher::hotkey::launcher_invocation::{
    InvocationConfig, InvocationRetirement, InvocationStartError, LauncherInvocationService,
    RelatedAction, RelatedBinding,
    PriorityOwner, exclusive_owners, vk_from_key,
};
#[cfg(windows)]
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcutReducer, PlaybackShortcutRoute as NativePlaybackRoute,
};

#[derive(Default)]
pub(super) struct Owner {
    recording_stop_bridge: Arc<multi_launcher::recording::RecordingStopHotkeyBridge>,
    screen_draw_bridge: std::sync::OnceLock<Arc<multi_launcher::screen_draw::ScreenDrawRecoveryBridge>>,
    screen_draw_notice: Mutex<Option<(u64, ScreenDrawNotice)>>,
    #[cfg(windows)]
    observer_routes: Mutex<Option<ObserverRoutes>>,
    #[cfg(windows)]
    stock_notice: Mutex<StockNotices>,
    revision: AtomicU64,
    directory_pending: AtomicU64,
    installed: Mutex<Option<Installed>>,
    playback_candidates: Vec<PlaybackShortcutRoute>,
    playback_edit: std::sync::atomic::AtomicU8,
    #[cfg(windows)]
    combined_playback_edit: Mutex<Option<std::sync::Weak<()>>>,
    #[cfg(windows)]
    passive: Mutex<PassiveObserver>,
    #[cfg(windows)]
    shared_launcher: AtomicBool,
    #[cfg(windows)]
    hook_available: AtomicBool,
    #[cfg(windows)]
    shared_hotkey: Mutex<Option<Hotkey>>,
}

pub(super) enum ScreenDrawNotice {
    Launch,
    Recovery(multi_launcher::screen_draw::ScreenDrawRecoveryIntent),
}

#[cfg(windows)]
#[derive(Clone)]
pub(super) struct ObserverRoutes {
    config: InvocationConfig,
    related: Vec<RelatedBinding>,
    document: Arc<crate::RadialDocument>,
    radial_ready: bool,
}

#[cfg(windows)]
#[derive(Default)]
struct StockNotices {
    quit: Option<u64>,
    stop: Option<(u64, u64)>,
}

#[cfg(windows)]
impl StockNotices {
    fn publish_checked(&mut self, captured: u64, confirmed: Option<u64>, pending: bool, revision: u64, action: RelatedAction) {
        if !pending && confirmed == Some(captured) {
            self.publish(revision, action);
        }
    }

    fn publish(&mut self, revision: u64, action: RelatedAction) {
        match action {
            RelatedAction::Quit => self.quit = Some(revision),
            RelatedAction::RecordingStopGeneration(generation) => {
                if self.stop.is_none_or(|(old_revision, old_generation)|
                    old_revision != revision || generation >= old_generation) {
                    self.stop = Some((revision, generation));
                }
            }
            _ => {}
        }
    }

    fn take(&mut self, revision: u64, quit: bool) -> Option<RelatedAction> {
        if quit {
            self.quit.take().filter(|generation| *generation == revision).map(|_| RelatedAction::Quit)
        } else {
            self.stop.take().filter(|(generation, _)| *generation == revision)
                .map(|(_, recording)| RelatedAction::RecordingStopGeneration(recording))
        }
    }
}

pub(super) type PlaybackShortcutRoute = (PlaybackShortcut, Hotkey);

#[cfg(windows)]
fn stock_related(settings: &Settings, shared: bool) -> Vec<RelatedBinding> {
    let mut related = multi_launcher::screen_draw::ScreenDrawGlobalRoutes::from_settings(settings).bindings();
    if shared && let Some(hotkey) = settings.quit_hotkey() {
        related.push(RelatedBinding { hotkey, action: RelatedAction::Quit });
    }
    if shared && let Some(hotkey) = settings.recording_stop_hotkey.as_deref().and_then(parse_hotkey) {
        related.push(RelatedBinding { hotkey, action: RelatedAction::RecordingStop });
    }
    related
}

#[cfg(windows)]
fn radial_related(settings: &Settings, document: &crate::RadialDocument) -> Vec<RelatedBinding> {
    document.custom_triggers.iter().filter(|trigger| settings.radial.enabled
        && trigger.scope == multi_launcher::radial::model::TriggerScope::Global)
        .filter_map(|trigger| parse_hotkey(&trigger.chord).map(|hotkey| RelatedBinding {
            hotkey, action: RelatedAction::DirectMenu {
                trigger_id: trigger.id.as_str().to_owned(), menu_id: trigger.menu_id.clone(),
            },
        })).collect()
}

#[cfg(windows)]
fn candidate_observer_routes(
    previous: &ObserverRoutes, settings: &Settings, sequences: &[crate::PasteSequenceHotkeyRoute],
    installed: &[multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutRoute],
    shared: bool,
) -> Result<ObserverRoutes, String> {
    let mut next = previous.clone();
    next.related.retain(|binding| !matches!(binding.action, RelatedAction::Quit | RelatedAction::RecordingStop | RelatedAction::RecordingStopGeneration(_) | RelatedAction::ScreenDrawLaunch | RelatedAction::ScreenDrawEmergency));
    next.related.extend(stock_related(settings, shared));
    next.config.hotkey = settings.hotkey();
    // The accepted document owns radial identities. Only installed playback
    // routes reserve keys in the new hook policy.
    let active_sequences = sequences.iter().filter(|route| {
        use multi_launcher::hotkey::launcher_invocation::PasteSequenceHotkeyAction as A;
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut as S;
        let shortcut = match &route.action {
            A::Next => S::Next,
            A::Cancel => S::Cancel,
            A::Start(id) => S::Start(*id),
        };
        installed.iter().any(|installed| installed.shortcut == shortcut && installed.hotkey == route.hotkey)
    }).cloned().collect::<Vec<_>>();
    next.config.item_inputs = if next.radial_ready {
        crate::radial_item_inputs(settings, &next.document, &active_sequences)
    } else { Vec::new() };
    next.config.generation = previous.config.generation.checked_add(1).ok_or("Observer configuration generation exhausted.")?;
    Ok(next)
}

#[cfg(windows)]
pub(super) struct PlaybackRouteEdit {
    owner: Arc<Owner>,
    uncertain: bool,
}

#[cfg(windows)]
impl PlaybackRouteEdit {
    pub(super) fn mark_uncertain(&mut self) { self.uncertain = true; }

    /// Bind a main-route transaction to this specific idle edit lease. A later
    /// holder of the playback lock must not authorize an earlier queued request.
    pub(super) fn combined_authority(&mut self) -> Result<Arc<()>, String> {
        let mut slot = self.owner.combined_playback_edit.lock()
            .map_err(|_| "Playback edit ownership is unavailable.")?;
        if self.uncertain || slot.is_some() {
            return Err("Playback edit ownership changed.".into());
        }
        let key = Arc::new(());
        *slot = Some(Arc::downgrade(&key));
        Ok(key)
    }
}

#[cfg(windows)]
impl Drop for PlaybackRouteEdit {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.owner.combined_playback_edit.lock() {
            *slot = None;
        }
        self.owner.playback_edit.store(if self.uncertain { 2 } else { 0 }, Ordering::Release);
    }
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
    pub stock: StockTriggers,
}

#[derive(Clone, Default)]
pub(super) struct StockTriggers {
    pub quit: Option<Arc<HotkeyTrigger>>,
    pub recording_stop: Option<Arc<HotkeyTrigger>>,
    shared: bool,
}

impl StockTriggers {
    pub(super) fn polling(&self) -> Vec<Arc<HotkeyTrigger>> {
        if self.shared { return Vec::new(); }
        self.all()
    }
    fn all(&self) -> Vec<Arc<HotkeyTrigger>> {
        self.quit.iter().chain(self.recording_stop.iter()).cloned().collect()
    }
    fn claim_if_idle(&self, claim: impl FnOnce() -> Option<u64>) -> Result<Option<u64>, String> {
        let quit = |claim: &mut dyn FnMut() -> Option<u64>| -> Result<Option<u64>, String> {
            match &self.quit {
                Some(trigger) => trigger.with_publication_guard(|pending| if pending { None } else { claim() }),
                None => Ok(claim()),
            }
        };
        let mut claim = Some(claim);
        let mut run = || claim.take().and_then(|claim| claim());
        match &self.recording_stop {
            Some(trigger) => trigger.with_publication_guard(|pending| {
                if pending { Ok(None) } else { quit(&mut run) }
            })?,
            None => quit(&mut run),
        }
    }
}

#[derive(Clone)]
pub(super) struct Turn {
    owner: Arc<Owner>,
    revision: u64,
    draining_for: Option<u64>,
    launcher: Arc<HotkeyTrigger>,
    quick_help: Option<Arc<HotkeyTrigger>>,
    stock_quit: Option<Arc<HotkeyTrigger>>,
    recording_stop: Option<Arc<HotkeyTrigger>>,
}

impl Owner {
    pub(super) fn install_screen_draw_bridge(&self, bridge: Arc<multi_launcher::screen_draw::ScreenDrawRecoveryBridge>) {
        let _ = self.screen_draw_bridge.set(bridge);
    }

    #[cfg(windows)]
    pub(super) fn publish_screen_draw_notice(&self, notice: &mut multi_launcher::hotkey::launcher_invocation::ServiceNotice) {
        let Some(bridge) = self.screen_draw_bridge.get() else { return; };
        let Ok(installed) = self.installed.lock() else { return; };
        let Some(active) = installed.as_ref() else { return; };
        let confirmed = self.observer_routes.lock().ok()
            .and_then(|routes| routes.as_ref().map(|routes| routes.config.generation));
        let valid = notice.related_generation.is_some() && notice.related_generation == confirmed;
        let event = if let Some(intent) = notice.take_screen_draw_recovery(bridge) {
            if intent.kind == multi_launcher::screen_draw::ScreenDrawRecoveryKind::Emergency {
                if let Err(error) = bridge.emergency_pause(intent) { tracing::warn!(%error, "Screen Draw emergency pause failed"); }
            }
            ScreenDrawNotice::Recovery(intent)
        } else if valid && self.directory_pending().is_none() && matches!(notice.action, Some(RelatedAction::ScreenDrawLaunch)) {
            ScreenDrawNotice::Launch
        } else { return; };
        if let Ok(mut slot) = self.screen_draw_notice.lock() { *slot = Some((active.revision, event)); }
    }
    #[cfg(windows)]
    pub(super) fn begin_radial_handoff(
        &self, settings: &Settings, document: Arc<crate::RadialDocument>,
        sequences: &[crate::PasteSequenceHotkeyRoute], ready: bool,
    ) -> Result<(multi_launcher::hotkey::launcher_invocation::RouteHandoff, ObserverRoutes, ObserverRoutes), String> {
        let routes = self.observer_routes.lock().map_err(|_| "Observer route owner lock poisoned.")?;
        let previous = routes.as_ref().ok_or("Observer routes unavailable.")?;
        let generation = previous.config.generation.checked_add(1).ok_or("Observer configuration generation exhausted.")?;
        let installed = self.playback_installation().map(|(_, installation)| installation.routes).unwrap_or_default();
        let active = sequences.iter().filter(|route| {
            use multi_launcher::hotkey::launcher_invocation::PasteSequenceHotkeyAction as A;
            use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut as S;
            let shortcut = match &route.action { A::Next => S::Next, A::Cancel => S::Cancel, A::Start(id) => S::Start(*id) };
            installed.iter().any(|installed| installed.shortcut == shortcut && installed.hotkey == route.hotkey)
        }).cloned().collect::<Vec<_>>();
        let shared = ready && settings.radial.enabled && settings.radial.shared_tap_hold;
        let config = if ready && settings.radial.enabled {
            crate::radial_invocation_config(settings, &document, shared, generation, &active)
        } else { crate::inert_invocation_config(settings, &document, generation) };
        let mut next = previous.clone();
        next.config = config;
        next.document = document;
        next.radial_ready = ready && settings.radial.enabled;
        // Keep independently owned related routes while replacing the stock shared bindings.
        next.related.retain(|binding| !matches!(binding.action, RelatedAction::Quit | RelatedAction::RecordingStop | RelatedAction::RecordingStopGeneration(_) | RelatedAction::DirectMenu { .. } | RelatedAction::ScreenDrawLaunch | RelatedAction::ScreenDrawEmergency));
        next.related.extend(stock_related(settings, shared));
        if next.radial_ready { next.related.extend(radial_related(settings, &next.document)); }
        let receipt = self.with_service(|service| service.begin_route_handoff(
            next.config.clone(), next.related.clone(), multi_launcher::radial::invocation::LifecycleCancellation::SettingsReload,
        )).ok_or("Observer unavailable.")??;
        Ok((receipt, previous.clone(), next))
    }

    #[cfg(windows)]
    pub(super) fn radial_route_receipt(routes: &ObserverRoutes) -> (u64, Vec<multi_launcher::radial::item_input::ItemInputBinding>) {
        (routes.config.generation, routes.config.item_inputs.clone())
    }

    #[cfg(windows)]
    pub(super) fn accepted_radial_receipt(&self) -> Option<(
        u64, Arc<crate::RadialDocument>, Vec<multi_launcher::radial::item_input::ItemInputBinding>, Vec<RelatedBinding>,
    )> {
        let routes = self.live_observer_routes()?;
        if !routes.radial_ready { return None; }
        let direct = routes.related.iter().filter(|binding| matches!(binding.action, RelatedAction::DirectMenu { .. })).cloned().collect();
        Some((routes.config.generation, routes.document.clone(), routes.config.item_inputs.clone(), direct))
    }

    #[cfg(windows)]
    pub(super) fn accepted_screen_draw_receipts(
        &self, settings: &Settings, source_revision: u64,
    ) -> Vec<multi_launcher::hotkey::directory::AppliedRouteReceipt> {
        let Some(routes) = self.live_observer_routes() else { return Vec::new(); };
        multi_launcher::screen_draw::ScreenDrawGlobalRoutes::from_settings(settings)
            .applied_receipts(&routes.related, source_revision, routes.config.generation)
    }

    #[cfg(windows)]
    fn live_observer_routes(&self) -> Option<ObserverRoutes> {
        if self.directory_pending().is_some() { return None; }
        // Do not hold the route lock across the worker lock. Native notice
        // delivery can already hold the worker lock while reading routes.
        let routes = self.observer_routes.lock().ok()?.as_ref()?.clone();
        let live = self.with_service(LauncherInvocationService::is_running).unwrap_or(false);
        if !live || self.directory_pending().is_some() { return None; }
        let current = self.observer_routes.lock().ok()?;
        if current.as_ref().is_none_or(|current| current.config.generation != routes.config.generation)
            || self.directory_pending().is_some() { return None; }
        Some(routes)
    }

    #[cfg(windows)]
    pub(super) fn switch_radial_listener(&self, settings: &Settings, shared: bool, wake: Sender<()>) -> Result<(), String> {
        let old_shared = self.shared_launcher();
        let (revision, launcher, help, old_stock) = {
            let installed = self.installed.lock().map_err(|_| "Hotkey owner unavailable.")?;
            let active = installed.as_ref().ok_or("Hotkey listener unavailable.")?;
            (active.revision, active.launcher.clone(), active.quick_help.clone(), active.stock.clone())
        };
        let prepare = |shared, stock: StockTriggers| -> Result<Installed, String> {
            let mut triggers = self.launcher_polling_for(shared, &launcher);
            triggers.extend(help.iter().cloned());
            triggers.extend(stock.polling());
            let listener = HotkeyTrigger::prepare_listener(triggers, "gpui-radial-listener", wake.clone())?;
            Ok(Installed { revision, listener, launcher: launcher.clone(), quick_help: help.clone(), stock })
        };
        let mut stock = self.stock_triggers(settings);
        stock.shared = shared;
        let mut candidate = Some(prepare(shared, stock)?);
        let mut fallback = Some(prepare(old_shared, old_stock)?);
        let result = self.replace(revision, &mut candidate, &mut fallback, |next| Some(next()))
            .map_err(|(_, error)| error)?;
        if result.is_none() { return Err("A shortcut is pending during Radial listener replacement.".into()); }
        self.shared_launcher.store(shared, Ordering::Release);
        *self.shared_hotkey.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = shared.then_some(launcher.hotkey());
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn retire_radial_observer(&self, turn: &Turn, wake: Sender<()>) -> Result<(), String> {
        self.stop_passive()?;
        let current = turn.owner.turn().ok_or("Hotkey listener unavailable.")?;
        self.restore_polling(&current, wake)
    }
    pub(super) fn matches_shortcut_at(&self, generation: u64, snapshot: &multi_launcher::settings::ShortcutEditSnapshot) -> bool {
        use multi_launcher::settings::{ShortcutEditSnapshot, StockShortcut};
        let Ok(installed) = self.installed.lock() else { return false; };
        let Some(active) = installed.as_ref() else { return false; };
        if active.revision != generation || self.revision.load(Ordering::Acquire) != generation { return false; }
        match snapshot {
            ShortcutEditSnapshot::Launcher(snapshot) =>
                parse_hotkey(snapshot.value.as_deref().unwrap_or("F2")) == Some(active.launcher.hotkey()),
            ShortcutEditSnapshot::Stock(snapshot) => {
                let trigger = match snapshot.shortcut {
                    StockShortcut::Quit => active.stock.quit.as_ref(),
                    StockShortcut::QuickHelp => active.quick_help.as_ref(),
                    StockShortcut::RecordingStop => active.stock.recording_stop.as_ref(),
                };
                match snapshot.value.as_deref() {
                    Some(value) => parse_hotkey(value).is_some_and(|key| trigger.is_some_and(|trigger| trigger.hotkey() == key)),
                    None => trigger.is_none(),
                }
            }
        }
    }
    pub(super) fn recording_stop_bridge(&self) -> Arc<multi_launcher::recording::RecordingStopHotkeyBridge> {
        self.recording_stop_bridge.clone()
    }

    pub(super) fn stock_triggers(&self, settings: &Settings) -> StockTriggers {
        #[cfg(windows)]
        let shared = self.shared_launcher();
        #[cfg(not(windows))]
        let shared = false;
        StockTriggers {
            quit: settings.quit_hotkey().map(|hotkey| Arc::new(HotkeyTrigger::new(hotkey))),
            recording_stop: settings.recording_stop_hotkey.as_deref().and_then(parse_hotkey).map(|hotkey|
                Arc::new(HotkeyTrigger::new_recording_stop(hotkey, self.recording_stop_bridge()))),
            shared,
        }
    }

    #[cfg(windows)]
    #[cfg(windows)]
    pub(super) fn accepted_document(&self) -> Option<Arc<crate::RadialDocument>> {
        self.observer_routes.lock().ok()?.as_ref().map(|routes| routes.document.clone())
    }

    #[cfg(windows)]
    pub(super) fn begin_stock_handoff(
        &self, settings: &Settings, sequences: &[crate::PasteSequenceHotkeyRoute],
        playback_target: Option<&[NativePlaybackRoute]>,
    ) -> Result<Option<(multi_launcher::hotkey::launcher_invocation::RouteHandoff, ObserverRoutes, ObserverRoutes)>, String> {
        let routes = self.observer_routes.lock().map_err(|_| "Observer route owner lock poisoned.")?;
        let previous = routes.as_ref().ok_or("Observer routes unavailable.")?;
        let installed = self.playback_installation().map(|(_, installation)| installation.routes).unwrap_or_default();
        let next = candidate_observer_routes(previous, settings, sequences,
            playback_target.unwrap_or(&installed), self.shared_launcher())?;
        let handoff = self.with_service(|service| service.begin_route_handoff(
            next.config.clone(), next.related.clone(), multi_launcher::radial::invocation::LifecycleCancellation::SettingsReload,
        )).ok_or("Observer unavailable.")??;
        Ok(Some((handoff, previous.clone(), next)))
    }

    #[cfg(windows)]
    pub(super) fn begin_related_restore(&self, routes: &ObserverRoutes)
        -> Result<(multi_launcher::hotkey::launcher_invocation::RouteHandoff, ObserverRoutes), String>
    {
        let generation = self.observer_routes.lock().map_err(|_| "Observer route owner lock poisoned.")?
            .as_ref().ok_or("Observer routes unavailable.")?.config.generation;
        let mut restored = routes.clone();
        restored.config.generation = generation.checked_add(1).ok_or("Observer configuration generation exhausted.")?;
        let receipt = self.with_service(|service| service.begin_route_handoff(
            restored.config.clone(), restored.related.clone(), multi_launcher::radial::invocation::LifecycleCancellation::SettingsReload,
        )).ok_or("Observer unavailable.")??;
        Ok((receipt, restored))
    }

    #[cfg(windows)]
    pub(super) fn confirm_related(&self, confirmed: ObserverRoutes) {
        if let Ok(mut routes) = self.observer_routes.lock() {
            *routes = Some(confirmed);
        }
    }

    #[cfg(windows)]
    pub(super) fn publish_stock_notice(&self, generation: u64, action: RelatedAction) {
        if !matches!(action, RelatedAction::Quit | RelatedAction::RecordingStopGeneration(_)) { return; }
        let Ok(installed) = self.installed.lock() else { return; };
        let Some(active) = installed.as_ref() else { return; };
        let confirmed = self.observer_routes.lock().ok()
            .and_then(|routes| routes.as_ref().map(|routes| routes.config.generation));
        let pending = self.directory_pending().is_some();
        if let Ok(mut notice) = self.stock_notice.lock() {
            notice.publish_checked(generation, confirmed, pending, active.revision, action);
        }
    }

    #[cfg(windows)]
    fn take_stock_notice(&self, revision: u64, quit: bool) -> Option<RelatedAction> {
        let mut notice = self.stock_notice.lock().ok()?;
        if self.revision.load(Ordering::Acquire) != revision { return None; }
        notice.take(revision, quit)
    }
    pub(super) fn directory_pending(&self) -> Option<u64> {
        match self.directory_pending.load(Ordering::Acquire) {
            0 => None,
            generation => Some(generation),
        }
    }

    pub(super) fn mark_directory_pending(&self, generation: u64) -> bool {
        generation != 0 && generation != u64::MAX &&
            self.directory_pending.compare_exchange(0, generation, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    pub(super) fn clear_directory_pending(&self, generation: u64) {
        let _ = self.directory_pending.compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire);
    }
    pub(super) fn playback_edit_blocked(&self) -> bool { self.playback_edit.load(Ordering::Acquire) != 0 }

    #[cfg(windows)]
    pub(super) fn owns_combined_playback_edit(&self, key: &Arc<()>) -> bool {
        self.combined_playback_edit.lock().is_ok_and(|slot| {
            slot.as_ref().and_then(std::sync::Weak::upgrade).is_some_and(|live| Arc::ptr_eq(&live, key))
                && self.playback_edit.load(Ordering::Acquire) == 1
        })
    }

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
    pub(super) fn start_observer(
        &self, config: InvocationConfig, settings: &Settings, document: Arc<crate::RadialDocument>,
        radial_ready: bool, wake: Sender<()>,
    ) -> Result<(), String> {
        let shared_launcher = config.launcher_enabled;
        let shared_hotkey = config.hotkey;
        let mut passive = self.passive.lock().map_err(|_| "Passive invocation owner lock poisoned.".to_owned())?;
        if !matches!(*passive, PassiveObserver::Absent) {
            return Err("Passive invocation observer is already installed.".into());
        }
        let bridge = multi_launcher::paste_sequence::admission::physical_paste_bridge();
        bridge.suspend_route_policy();
        bridge.invalidate();
        let screen_draw = self.screen_draw_bridge.get().cloned();
        let owner = Arc::new(move || {
            if let Some(lifetime) = screen_draw.as_ref().and_then(|bridge| bridge.active_lifetime()) {
                PriorityOwner::ScreenDrawRecovery(lifetime)
            } else if exclusive_owners() == 0 {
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
        let mut related = stock_related(settings, shared_launcher);
        if radial_ready { related.extend(radial_related(settings, &document)); }
        let saved = ObserverRoutes { config: config.clone(), related: related.clone(), document, radial_ready };
        let playback = PlaybackShortcutReducer::new(routes.clone(), |_| false)
            .is_ok().then_some((routes, STARTUP_PLAYBACK_ROUTES));
        let result = LauncherInvocationService::start_gpui_checked(
            config, related, owner, wake, self.recording_stop_bridge(), playback,
        );
        match result {
            Ok(service) => *passive = PassiveObserver::Live(service),
            Err(InvocationStartError::Unavailable(message)) => return Err(message),
            Err(InvocationStartError::RetirementPending { message, retirement }) => {
                *passive = PassiveObserver::StartupRetiring { message: message.clone(), retirement };
                return Err(message);
            }
        }
        self.shared_launcher.store(shared_launcher, Ordering::Release);
        *self.observer_routes.lock().map_err(|_| "Observer route owner lock poisoned.")? = Some(saved);
        self.hook_available.store(true, Ordering::Release);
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
        self.launcher_polling_for(self.shared_launcher(), launcher)
    }

    #[cfg(windows)]
    fn launcher_polling_for(&self, shared: bool, launcher: &Arc<HotkeyTrigger>) -> Vec<Arc<HotkeyTrigger>> {
        if shared || (self.hook_available.load(Ordering::Acquire) && vk_from_key(launcher.hotkey().key).is_some()) {
            Vec::new()
        } else {
            vec![launcher.clone()]
        }
    }

    #[cfg(windows)]
    pub(super) fn restore_polling(&self, turn: &Turn, wake: Sender<()>) -> Result<(), String> {
        // A failed hook cannot certify any cached radial or Screen Draw route,
        // including when the launcher was already using the polling fallback.
        *self.observer_routes.lock().map_err(|_| "Observer route owner unavailable.")? = None;
        let mut installed = self.installed.lock().map_err(|_| "Hotkey owner lock poisoned.")?;
        self.hook_available.store(false, Ordering::Release);
        let active = installed.as_mut().filter(|active| active.revision == turn.revision && turn.current())
            .ok_or("Launcher shortcut generation changed during hook retirement.")?;
        if !active.stock.shared && active.listener.triggers().iter().any(|t| Arc::ptr_eq(t, &active.launcher)) {
            return Ok(());
        }
        let mut triggers = vec![active.launcher.clone()];
        triggers.extend(active.quick_help.iter().cloned());
        triggers.extend(active.stock.all());
        let fallback = HotkeyTrigger::prepare_listener(triggers, "gpui-hook-fallback", wake)?;
        active.listener.stop_checked()?;
        active.listener = fallback;
        active.stock.shared = false;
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
    pub fn install(&self, listener: HotkeyListener, launcher: Arc<HotkeyTrigger>, quick_help: Option<Arc<HotkeyTrigger>>, stock: StockTriggers) -> Result<(), String> {
        let mut installed = self.installed.lock().map_err(|_| "hotkey owner lock poisoned".to_owned())?;
        if installed.is_some() { return Err("hotkey owner already installed".into()); }
        let revision = self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        listener.activate();
        *installed = Some(Installed { revision, listener, launcher, quick_help, stock });
        Ok(())
    }

    pub fn turn(self: &Arc<Self>) -> Option<Turn> {
        let installed = self.installed.lock().ok()?;
        let state = installed.as_ref()?;
        Some(Turn { owner: self.clone(), revision: state.revision, draining_for: None, launcher: state.launcher.clone(), quick_help: state.quick_help.clone(),
            stock_quit: state.stock.quit.clone(), recording_stop: state.stock.recording_stop.clone() })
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
            self.hook_available.store(false, Ordering::Release);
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
        if (!active.listener.is_active() && !active.listener.triggers().is_empty())
            || self.revision.load(Ordering::Acquire) != active.revision {
            return None;
        }
        let mut polling = Vec::new();
        polling.extend(active.quick_help.as_ref().map(|trigger| trigger.hotkey()));
        polling.extend(active.stock.polling().iter().map(|trigger| trigger.hotkey()));
        let shared = if self.shared_launcher() {
            self.with_service(|_| self.shared_hotkey.lock().ok().and_then(|value| *value)).flatten()
        } else {
            // The directory groups ordinary launcher edges under legacy triggers
            // regardless of whether the live hook or its polling fallback owns them.
            if active.listener.triggers().iter().any(|t| Arc::ptr_eq(t, &active.launcher))
                || (self.hook_available.load(Ordering::Acquire) && self.with_service(|_| ()).is_some())
            {
                polling.push(active.launcher.hotkey());
            }
            None
        };
        Some((active.revision, shared, polling))
    }

    #[cfg(windows)]
    pub(super) fn directory_related(&self) -> Vec<RelatedBinding> {
        let Ok(installed) = self.installed.lock() else { return Vec::new(); };
        if installed.as_ref().is_none_or(|active| self.revision.load(Ordering::Acquire) != active.revision)
            || !self.shared_launcher() || self.directory_pending().is_some() { return Vec::new(); }
        self.observer_routes.lock().ok().and_then(|routes| routes.as_ref().map(|routes| routes.related.clone()))
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub(super) fn directory_recording_stop(&self) -> Option<Hotkey> {
        let installed = self.installed.lock().ok()?;
        let active = installed.as_ref()?;
        if self.shared_launcher() || self.revision.load(Ordering::Acquire) != active.revision
            || !active.listener.is_active() { return None; }
        active.stock.recording_stop.as_ref().map(|trigger| trigger.hotkey())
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
                    if launcher_pending || help_pending { Ok(None) }
                    else { active.stock.claim_if_idle(|| claim_current(&replace_generation)) }
                })
            } else if launcher_pending { Ok(Ok(None)) }
            else { Ok(active.stock.claim_if_idle(|| claim_current(&replace_generation))) }
        }).map_err(|error| (false, error))?
            .map_err(|error| (false, error))?
            .map_err(|error| (false, error))?;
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

/// Keep only odd press counts for each route seen during a handoff. The
/// directory fence wakes the UI on release, including rollback and cancel.
#[cfg(windows)]
#[derive(Default)]
pub(super) struct PendingLauncherToggles(std::collections::HashSet<u64>);

#[cfg(windows)]
impl PendingLauncherToggles {
    pub(super) fn record(&mut self, generation: u64) {
        if !self.0.insert(generation) {
            self.0.remove(&generation);
        }
    }

    pub(super) fn settle(&mut self, turn: &Turn, blocked: bool) -> bool {
        if blocked {
            self.0.clear();
            return false;
        }
        if !turn.admitted() {
            return false;
        }
        // Only the generation confirmed by Apply or restoration may publish.
        self.0.drain().any(|generation| turn.publish_ordinary_toggle(generation))
    }
}

pub(super) struct RadialFence {
    owner: Arc<Owner>,
    wake: Sender<()>,
}

impl Drop for RadialFence {
    fn drop(&mut self) {
        self.owner.clear_directory_pending(u64::MAX);
        let _ = self.wake.send(());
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
    pub(super) fn take_screen_draw(&self) -> Option<ScreenDrawNotice> {
        if !self.current() { return None; }
        let mut slot = self.owner.screen_draw_notice.lock().ok()?;
        let (revision, notice) = slot.take()?;
        if revision != self.revision || !self.current() { return None; }
        if matches!(notice, ScreenDrawNotice::Launch) && !self.admitted() { return None; }
        Some(notice)
    }
    pub(super) fn reserve_radial_fence(&self, wake: Sender<()>) -> Option<RadialFence> {
        if !self.current() || self.owner.directory_pending.compare_exchange(
            0, u64::MAX, Ordering::AcqRel, Ordering::Acquire,
        ).is_err() { return None; }
        let fence = RadialFence { owner: self.owner.clone(), wake };
        self.current().then_some(fence)
    }
    fn admitted(&self) -> bool { self.current() && self.owner.directory_pending().is_none() }
    #[cfg(test)]
    pub(super) fn test_owner(&self) -> Arc<Owner> { self.owner.clone() }
    // Prepare reserves the directory until Apply or Cancel finishes. Only the
    // coordinator settling that replacement may drain the still-installed
    // listener. Other consumers and shared observer notices stay fenced.
    pub(super) fn drain_installed_for(&mut self, owner: &Arc<Owner>, generation: u64, restoring: bool) {
        // A failed stop installs the fallback at the newly claimed revision
        // before the shared observer's asynchronous restoration can finish.
        let expected = self.revision.checked_add(1) == Some(generation)
            || (restoring && self.revision == generation);
        if Arc::ptr_eq(&self.owner, owner) && generation != u64::MAX
            && expected
            && owner.directory_pending() == Some(generation) && self.current()
        {
            self.draining_for = Some(generation);
        }
    }
    fn polling_admitted(&self) -> bool {
        self.current() && self.owner.directory_pending().is_none_or(|generation| {
            self.draining_for == Some(generation)
        })
    }
    pub(super) fn matches_shortcut(&self, snapshot: &multi_launcher::settings::ShortcutEditSnapshot) -> bool {
        self.admitted() && self.owner.matches_shortcut_at(self.revision, snapshot) && self.admitted()
    }
    pub(super) fn take_quit(&self) -> bool {
        #[cfg(windows)]
        if self.admitted() && matches!(self.owner.take_stock_notice(self.revision, true), Some(RelatedAction::Quit)) {
            return self.current();
        }
        self.polling_admitted() && self.stock_quit.as_ref().is_some_and(|trigger| trigger.take()) && self.polling_admitted()
    }

    pub(super) fn take_recording_stop(&self) -> Option<u64> {
        if !self.polling_admitted() { return None; }
        #[cfg(windows)]
        if self.admitted() && let Some(RelatedAction::RecordingStopGeneration(generation)) = self.owner.take_stock_notice(self.revision, false) {
            return self.current().then_some(generation);
        }
        let generation = self.recording_stop.as_ref()?.take_recording_stop_generation()?;
        self.polling_admitted().then_some(generation)
    }
    #[cfg(windows)]
    fn publish_ordinary_toggle(&self, generation: u64) -> bool {
        if !self.admitted() || self.owner.shared_launcher()
            || !self.owner.hook_available.load(Ordering::Acquire) { return false; }
        let current = self.owner.observer_routes.lock().ok().is_some_and(|routes| {
            routes.as_ref().is_some_and(|routes| {
                !routes.config.launcher_enabled && routes.config.generation == generation
                    && routes.config.hotkey == self.launcher.hotkey()
            })
        });
        if current && let Ok(mut pending) = self.launcher.open.lock() && self.admitted() {
            // Each full press toggles, even if multiple presses precede one UI turn.
            *pending = !*pending;
            return true;
        }
        false
    }
    #[cfg(windows)]
    pub(super) fn publish_tap(&self) {
        if let Ok(mut pending) = self.launcher.open.lock() && self.admitted() {
            *pending = true;
        }
    }
    pub fn generation(&self) -> u64 { self.revision }
    pub fn hotkey(&self) -> Option<Hotkey> { self.current().then(|| self.launcher.hotkey()) }
    pub fn current(&self) -> bool { self.owner.revision.load(Ordering::Acquire) == self.revision }
    pub fn pending(&self) -> bool {
        if !self.polling_admitted() { return true; }
        self.launcher.open.lock().map(|pending| *pending || !self.polling_admitted()).unwrap_or(true)
    }
    pub fn help_pending(&self) -> bool {
        if !self.polling_admitted() { return true; }
        self.quick_help.as_ref().is_some_and(|trigger| trigger.with_publication_guard(|pending| pending || !self.polling_admitted()).unwrap_or(true))
    }
    pub fn take(&self) -> bool { self.polling_admitted() && self.launcher.take() && self.polling_admitted() }
    pub fn quick_help(&self) -> Option<Option<u64>> {
        if !self.polling_admitted() { return None; }
        let stamp = self.quick_help.as_ref()?.take_scoped_stamp();
        if self.polling_admitted() { stamp } else { None }
    }
    pub fn clear_quick_help(&self) {
        if self.current() && let Some(trigger) = &self.quick_help { trigger.clear_pending(); }
    }
    pub fn rollback(&self, visibility: &RootVisibility, revision: u64) -> bool {
        if !self.polling_admitted() { return false; }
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
    (Turn { owner, revision: 1, draining_for: None, launcher: trigger.clone(), quick_help: None,
        stock_quit: None, recording_stop: None }, trigger)
}

#[cfg(test)]
mod tests {
    use super::{Owner, Turn, retire_workers};
    use multi_launcher::hotkey::{parse_hotkey, runtime::HotkeyTrigger};
    use std::sync::{Arc, atomic::Ordering};

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn settings_footer_route_playback_authority_expires_with_its_own_lease() {
        let owner = Arc::new(Owner::default());
        let mut lease = owner.claim_playback_edit().unwrap();
        let key = lease.combined_authority().unwrap();
        assert!(owner.owns_combined_playback_edit(&key));
        assert!(!owner.owns_combined_playback_edit(&Arc::new(())));
        assert!(lease.combined_authority().is_err());
        assert!(owner.claim_playback_edit().is_none());
        drop(lease);
        assert!(!owner.owns_combined_playback_edit(&key));
        let mut next = owner.claim_playback_edit().unwrap();
        let fresh = next.combined_authority().unwrap();
        assert!(!owner.owns_combined_playback_edit(&key));
        assert!(owner.owns_combined_playback_edit(&fresh));
        next.mark_uncertain();
        drop(next);
        assert!(!owner.owns_combined_playback_edit(&fresh));
        assert!(owner.claim_playback_edit().is_none());
    }

    #[::core::prelude::v1::test]
    fn prepared_polling_drain_preserves_real_edges_and_excludes_other_owners() {
        use multi_launcher::hotkey::{EventType::KeyPress, Key, process_test_events};
        let (mut turn, launcher) = super::test_turn();
        let owner = turn.owner.clone();
        let help = Arc::new(HotkeyTrigger::new_scoped(parse_hotkey("F4").unwrap(), || Some(17)));
        let quit = Arc::new(HotkeyTrigger::new(parse_hotkey("F6").unwrap()));
        turn.quick_help = Some(help.clone());
        turn.stock_quit = Some(quit.clone());
        assert!(owner.mark_directory_pending(2));
        let ordinary = turn.clone();
        turn.drain_installed_for(&Arc::new(Owner::default()), 2, false);
        assert!(turn.pending());
        turn.drain_installed_for(&owner, 3, false);
        assert!(turn.pending());
        turn.drain_installed_for(&owner, 2, false);
        assert!(!turn.pending() && !turn.help_pending());
        assert!(!turn.admitted() && ordinary.pending() && ordinary.help_pending());
        process_test_events(&[launcher.clone(), help, quit], &[
            KeyPress(Key::F2), KeyPress(Key::F4), KeyPress(Key::F6),
        ]);
        assert!(turn.pending() && turn.help_pending());
        assert!(!ordinary.take() && !ordinary.take_quit() && ordinary.quick_help().is_none());
        assert!(turn.take() && turn.take_quit());
        assert_eq!(turn.quick_help(), Some(Some(17)));
        assert!(!turn.pending() && !turn.help_pending() && !turn.take_quit());
        owner.clear_directory_pending(2);
        let fence = turn.reserve_radial_fence(std::sync::mpsc::channel().0).unwrap();
        turn.drain_installed_for(&owner, u64::MAX, true);
        assert!(turn.pending() && turn.help_pending());
        drop(fence);
        owner.revision.store(2, Ordering::Release);
        *launcher.open.lock().unwrap() = true;
        assert!(turn.pending() && !turn.take() && *launcher.open.lock().unwrap());
    }

    #[test]
    fn prepared_polling_drain_allows_same_generation_only_for_fallback_restoration() {
        let (mut turn, trigger) = super::test_turn();
        let owner = turn.owner.clone();
        assert!(owner.mark_directory_pending(turn.generation()));
        turn.drain_installed_for(&owner, 1, false);
        assert!(turn.pending() && turn.help_pending());
        turn.drain_installed_for(&owner, 1, true);
        assert!(!turn.pending() && !turn.help_pending());
        *trigger.open.lock().unwrap() = true;
        assert!(turn.pending() && turn.take() && !turn.pending());
        assert!(!turn.admitted());
        owner.clear_directory_pending(1);
        assert!(owner.mark_directory_pending(2));
        assert!(turn.pending() && turn.help_pending());
    }

    #[::core::prelude::v1::test]
    fn radial_fence_excludes_shortcut_replacement_and_releases_only_its_owner() {
        let (turn, _) = super::test_turn();
        let (wake, receiver) = std::sync::mpsc::channel();
        let fence = turn.reserve_radial_fence(wake).expect("current turn reserves fence");
        assert!(!turn.owner.mark_directory_pending(2));
        assert!(turn.reserve_radial_fence(std::sync::mpsc::channel().0).is_none());
        assert!(!turn.admitted());
        drop(fence);
        assert!(receiver.try_recv().is_ok());
        assert!(turn.owner.mark_directory_pending(2));
        turn.owner.clear_directory_pending(3);
        assert_eq!(turn.owner.directory_pending(), Some(2));
        turn.owner.clear_directory_pending(2);
        turn.owner.revision.store(2, Ordering::Release);
        assert!(turn.reserve_radial_fence(std::sync::mpsc::channel().0).is_none());
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn ordinary_launcher_waits_for_fence_and_only_publishes_confirmed_route() {
        let (turn, trigger) = super::test_turn();
        let owner = &turn.owner;
        let settings = multi_launcher::settings::Settings::default();
        let document = Arc::new(crate::RadialDocument::starter());
        let mut config = crate::inert_invocation_config(&settings, &document, 7);
        config.hotkey = trigger.hotkey();
        owner.hook_available.store(true, Ordering::Release);
        owner.confirm_related(super::ObserverRoutes {
            config, related: Vec::new(), document, radial_ready: false,
        });
        let mut notices = super::PendingLauncherToggles::default();
        assert!(owner.mark_directory_pending(2));
        notices.record(7);
        notices.record(8);
        assert!(!notices.settle(&turn, false));
        assert!(!trigger.take());
        owner.observer_routes.lock().unwrap().as_mut().unwrap().config.generation = 8;
        owner.revision.store(2, Ordering::Release);
        owner.clear_directory_pending(2);
        let mut next = turn.clone();
        next.revision = 2;
        assert!(notices.settle(&next, false));
        assert!(next.take());
        assert!(!notices.settle(&next, false));

        assert!(owner.mark_directory_pending(3));
        notices.record(9);
        assert!(!notices.settle(&next, false));
        // Rollback restores the old key with a fresh generation.
        owner.observer_routes.lock().unwrap().as_mut().unwrap().config.generation = 10;
        owner.clear_directory_pending(3);
        assert!(!notices.settle(&next, false));
        notices.record(10);
        notices.record(10);
        assert!(!notices.settle(&next, false));
        assert!(!next.take());
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn ordinary_launcher_install_does_not_require_a_polling_worker() {
        let owner = Arc::new(Owner::default());
        let launcher = Arc::new(HotkeyTrigger::new(parse_hotkey("Ctrl+Alt+Shift+N").unwrap()));
        owner.hook_available.store(true, Ordering::Release);
        let triggers = owner.polling_triggers(&launcher);
        assert!(triggers.is_empty());
        let listener = HotkeyTrigger::prepare_listener(
            triggers, "ordinary-launcher-empty", std::sync::mpsc::channel().0,
        ).unwrap();
        owner.install(listener, launcher.clone(), None, super::StockTriggers::default()).unwrap();
        let turn = owner.turn().unwrap();
        assert_eq!(owner.active_routes(), Some((turn.generation(), launcher.hotkey(), None)));
        // No service in this fixture, so the directory cannot certify a live hook.
        assert_eq!(owner.directory_routes(), Some((turn.generation(), None, Vec::new())));
        owner.hook_available.store(false, Ordering::Release);
        assert_eq!(owner.polling_triggers(&launcher).len(), 1);
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn ordinary_launcher_preserves_toggle_parity_and_rejects_stale_observer_edges() {
        let (turn, trigger) = super::test_turn();
        let settings = multi_launcher::settings::Settings::default();
        let document = Arc::new(crate::RadialDocument::starter());
        let mut config = crate::inert_invocation_config(&settings, &document, 7);
        assert_eq!(config.hotkey, settings.hotkey());
        config.hotkey = trigger.hotkey();
        *turn.owner.observer_routes.lock().unwrap() = Some(super::ObserverRoutes {
            config, related: Vec::new(), document, radial_ready: false,
        });
        assert!(!turn.publish_ordinary_toggle(7));
        turn.owner.hook_available.store(true, Ordering::Release);
        assert!(turn.owner.polling_triggers(&trigger).is_empty());
        assert!(!turn.owner.shared_launcher());
        assert!(!turn.publish_ordinary_toggle(6));
        assert!(turn.publish_ordinary_toggle(7));
        assert!(turn.publish_ordinary_toggle(7));
        assert!(!turn.take());
        assert!(turn.publish_ordinary_toggle(7));
        assert!(turn.take());
        turn.owner.directory_pending.store(2, Ordering::Release);
        assert!(!turn.publish_ordinary_toggle(7));
        turn.owner.directory_pending.store(0, Ordering::Release);
        turn.owner.revision.fetch_add(1, Ordering::AcqRel);
        assert!(!turn.publish_ordinary_toggle(7));
        assert!(!trigger.take());
    }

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
        let turn = Turn { owner: owner.clone(), revision: 1, draining_for: None, launcher: launcher.clone(), quick_help: None,
            stock_quit: None, recording_stop: None };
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

    #[cfg(windows)]
    #[test]
    fn shared_stock_notices_preserve_quit_and_latest_recording_generation() {
        use multi_launcher::hotkey::launcher_invocation::RelatedAction;
        let mut notices = super::StockNotices::default();
        notices.publish(4, RelatedAction::RecordingStopGeneration(10));
        notices.publish(4, RelatedAction::Quit);
        notices.publish(4, RelatedAction::RecordingStopGeneration(12));
        notices.publish(4, RelatedAction::RecordingStopGeneration(11));
        assert_eq!(notices.take(4, true), Some(RelatedAction::Quit));
        assert_eq!(notices.take(4, false), Some(RelatedAction::RecordingStopGeneration(12)));
        notices.publish(4, RelatedAction::Quit);
        notices.publish(4, RelatedAction::RecordingStopGeneration(13));
        assert_eq!(notices.take(5, false), None);
        assert_eq!(notices.take(5, true), None);
    }

    #[cfg(windows)]
    #[test]
    fn queued_stock_notice_cannot_cross_update_or_rollback_generation() {
        use multi_launcher::hotkey::launcher_invocation::RelatedAction;
        let mut notices = super::StockNotices::default();
        // Generation 1 was captured before an update, 2 during the update,
        // and 3 is the restored configuration with a fresh generation.
        notices.publish_checked(1, Some(2), false, 8, RelatedAction::Quit);
        notices.publish_checked(2, Some(3), false, 8, RelatedAction::RecordingStopGeneration(14));
        notices.publish_checked(3, Some(3), true, 8, RelatedAction::Quit);
        assert_eq!(notices.take(8, true), None);
        assert_eq!(notices.take(8, false), None);
        notices.publish_checked(3, Some(3), false, 8, RelatedAction::RecordingStopGeneration(15));
        assert_eq!(notices.take(8, false), Some(RelatedAction::RecordingStopGeneration(15)));
    }

    #[cfg(windows)]
    #[test]
    fn cached_routes_without_live_observer_cannot_issue_receipts() {
        let owner = super::Owner::default();
        let settings = multi_launcher::settings::Settings::default();
        let document = Arc::new(crate::RadialDocument::starter());
        let config = crate::radial_invocation_config(&settings, &document, false, 7, &[]);
        *owner.observer_routes.lock().unwrap() = Some(super::ObserverRoutes {
            config, related: super::stock_related(&settings, true), document, radial_ready: true,
        });
        assert!(owner.accepted_radial_receipt().is_none());
        assert!(owner.accepted_screen_draw_receipts(&settings, 1).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn observer_candidate_recompiles_accepted_radial_inputs_against_installed_routes() {
        use multi_launcher::radial::{item_input::ItemInputTrigger, model::{
            ClickGesture, ItemShortcut, ShortcutId, TriggerScope,
        }};
        use multi_launcher::hotkey::launcher_invocation::{
            PasteSequenceHotkeyAction as Action,
            playback_shortcuts::{PlaybackShortcut, PlaybackShortcutRoute},
        };
        let mut document = crate::RadialDocument::starter();
        let cell = &mut document.menus[0].rings[0].cells[0];
        for (id, chord) in [("quit-fixture", "Ctrl+K"), ("playback-fixture", "Ctrl+L"), ("inactive-fixture", "Ctrl+J")] {
            cell.shortcuts.push(ItemShortcut { id: ShortcutId::new(id), chord: chord.into(),
                gesture: ClickGesture::Primary, scope: TriggerScope::Global });
        }
        let mut settings = multi_launcher::settings::Settings::default();
        settings.radial.enabled = true;
        settings.radial.global_item_inputs = true;
        let document = Arc::new(document);
        let config = crate::radial_invocation_config(&settings, &document, false, 1, &[]);
        let previous = super::ObserverRoutes { config, related: Vec::new(), document, radial_ready: true };
        settings.quit_hotkey = Some("Ctrl+K".into());
        let sequences = [
            crate::PasteSequenceHotkeyRoute { hotkey: parse_hotkey("Ctrl+L").unwrap(), chord: "Ctrl+L".into(), action: Action::Next },
            crate::PasteSequenceHotkeyRoute { hotkey: parse_hotkey("Ctrl+J").unwrap(), chord: "Ctrl+J".into(), action: Action::Cancel },
        ];
        let installed = [PlaybackShortcutRoute { shortcut: PlaybackShortcut::Next, hotkey: sequences[0].hotkey }];
        let next = super::candidate_observer_routes(&previous, &settings, &sequences, &installed, false).unwrap();
        let has = |routes: &super::ObserverRoutes, chord: &str| routes.config.item_inputs.iter()
            .any(|binding| binding.trigger == ItemInputTrigger::Shortcut(parse_hotkey(chord).unwrap()));
        assert!(has(&previous, "Ctrl+K"));
        assert!(!has(&next, "Ctrl+K"));
        assert!(!has(&next, "Ctrl+L"));
        assert!(has(&next, "Ctrl+J"));
        assert_eq!(previous.config.generation, 1);
        assert_eq!(next.config.generation, 2);
    }
}
