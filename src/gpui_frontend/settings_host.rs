//! Checked native hosting for the retained typed Settings shell.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};
use multi_launcher::settings::{RememberedPresentation, UtilityToolKey};

pub(super) const UTILITY_KEY: &str = "settings";
const THEME_KEY: &str = "theme-settings";
const THEME_CLIENT: (f32, f32) = (980.0, 700.0);
const THEME_ATTACHED: PreferredWindowSize = PreferredWindowSize { width: 980.0, height: 720.0 };

fn page_key(theme: bool) -> &'static str {
    if theme { THEME_KEY } else { UTILITY_KEY }
}

fn page_factory(theme: bool, settings_height: f32) -> (f32, f32) {
    if theme { THEME_CLIENT } else { (DEFAULT_WIDTH, settings_height) }
}
pub(super) const DEFAULT_WIDTH: f32 = 640.0;
pub(super) const MIN_WIDTH: f32 = 460.0;
pub(super) const MIN_HEIGHT: f32 = 360.0;
const NATIVE_TITLE: &str = "Multi Launcher Settings";

fn settings_initial_height(available_height: f32) -> f32 {
    (available_height * 0.5).clamp(MIN_HEIGHT, 720.0)
}

fn settings_query_parking_allowed<T: PartialEq>(
    outgoing: Option<&T>,
    current: Option<&T>,
    committed: bool,
    blocked: bool,
) -> bool {
    committed && !blocked && outgoing.is_some_and(|owner| current.is_none_or(|focus| focus == owner))
}

fn destination_native_window_current(
    target: Target,
    native: NativeWindow,
    _window: WindowId,
    visibility: &RootVisibility,
    revision: Option<u64>,
) -> bool {
    if !native_window_is_valid(native) {
        return false;
    }
    match target {
        Target::Popout => {
            revision.is_none()
                && native_window_is_visible(native).unwrap_or(false)
                && current_foreground_identity() == Some(native.identity)
        }
        Target::Attached => revision.is_some_and(|revision| {
            json_utility::native_host_current(visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity)
        }),
    }
}

async fn retire_settings_window(
    root: &WeakEntity<RootWindow>,
    window: AnyWindowHandle,
    native_window: Option<NativeWindow>,
    cx: &mut AsyncApp,
) {
    let retiring = RetiringHashWindow { window, native_window };
    let id = window.window_id();
    let _ = root.update(cx, |root, _| {
        if !root.settings_host.retiring.iter().any(|item| item.window.window_id() == id) {
            root.settings_host.retiring.push(retiring);
        }
    });
    if remove_and_wait_for_hash_window(cx, retiring).await {
        let _ = root.update(cx, |root, _| {
            root.settings_host.retiring.retain(|item| item.window.window_id() != id);
        });
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Target {
    Attached,
    Popout,
}

#[derive(Clone)]
pub(super) enum PopupEntry {
    Raise,
    ResetNavigation,
    Theme,
    PasteSequences(paste_sequences::PlaybackSettingsOrigin),
    Search(String),
}

/// Orders Settings entry on the UI thread and cancels older native focus work.
#[derive(Default)]
pub(super) struct EntryEpoch(Arc<AtomicU64>);

impl EntryEpoch {
    pub(super) fn current(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub(super) fn advance(&self) {
        self.0.store(self.current().wrapping_add(1).max(1), Ordering::Release);
    }

    pub(super) fn receipt(&self) -> EntryReceipt {
        EntryReceipt { signal: self.0.clone(), issued: self.current() }
    }
}

#[derive(Clone)]
pub(super) struct EntryReceipt {
    signal: Arc<AtomicU64>,
    issued: u64,
}

impl EntryReceipt {
    pub(super) fn is_current(&self) -> bool {
        self.signal.load(Ordering::Acquire) == self.issued
    }
}

struct DeferredSettingsMenuEntry {
    root: WeakEntity<RootWindow>,
    entry: PopupEntry,
    search_epoch: Option<u64>,
    receipt: settings_editor::SettingsShellReceipt,
    root_window: WindowId,
    root_native: NativeWindow,
    visibility_revision: u64,
    entry_epoch: u64,
    focus_epoch: u64,
    search_command_epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeferredMenuEntryDecision {
    WaitForDismissal,
    Route,
    Reject,
}

fn deferred_menu_entry_decision(
    exact_intent_current: bool,
    settings_menu_open: bool,
    another_menu_open: bool,
    popup_context_open: bool,
    active_dialog: bool,
    external_owner_current: bool,
) -> DeferredMenuEntryDecision {
    if !exact_intent_current || another_menu_open || active_dialog {
        DeferredMenuEntryDecision::Reject
    } else if settings_menu_open || popup_context_open {
        DeferredMenuEntryDecision::WaitForDismissal
    } else if external_owner_current {
        DeferredMenuEntryDecision::Route
    } else {
        DeferredMenuEntryDecision::Reject
    }
}

impl DeferredSettingsMenuEntry {
    fn defer(self, window: &mut Window, cx: &mut App) {
        window.defer(cx, move |window, app| {
            let Some(root_entity) = self.root.upgrade() else { return; };
            let decision = root_entity.update(app, |root, cx| {
                let exact_intent_current = root.settings_entry_epoch.current() == self.entry_epoch
                    && root.settings_focus_intent_epoch == self.focus_epoch
                    && root.search_command_epoch == self.search_command_epoch
                    && root.root_window.is_some_and(|current| current.window_id() == self.root_window)
                    && root.native_window == Some(self.root_native)
                    && root.root_visibility.request_revision.load(Ordering::Acquire)
                        == self.visibility_revision
                    && root.root_visibility.active.load(Ordering::Acquire)
                    && root.root_visibility.visible.load(Ordering::Acquire)
                    && current_foreground_identity() == Some(self.root_native.identity)
                    && native_window_is_valid(self.root_native)
                    && root.settings_popup_source_current(&self.receipt, self.receipt.window);
                deferred_menu_entry_decision(
                    exact_intent_current,
                    root.settings_menu_open,
                    root.file_menu_open || root.help_menu_open,
                    context_stack_has_primary(&window.context_stack(), "PopupMenu"),
                    window.has_active_dialog(cx),
                    root.external_owner_is_current(window.focused(cx).as_ref(), window, cx),
                )
            });

            match decision {
                DeferredMenuEntryDecision::WaitForDismissal => self.defer(window, app),
                DeferredMenuEntryDecision::Route => {
                    let _ = root_entity.update(app, |root, cx| {
                        root.request_settings_popup_entry(
                            self.entry,
                            self.search_epoch,
                            window,
                            cx,
                        );
                    });
                }
                DeferredMenuEntryDecision::Reject => {}
            }
        });
    }
}

#[derive(Clone)]
enum ColdDestination {
    General,
    Theme { index: usize, action: Action },
}

fn cold_theme_row_current(destination: &ColdDestination, rows: &[LauncherSearchResult]) -> bool {
    match destination {
        ColdDestination::General => true,
        ColdDestination::Theme { index, action } => rows.get(*index).is_some_and(|row| {
            matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "settings") && row.action == *action
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColdStart { Retire, Wait, Transfer }

fn cold_start(current: bool, busy: bool) -> ColdStart {
    if !current { ColdStart::Retire }
    else if busy { ColdStart::Wait }
    else { ColdStart::Transfer }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemeEpochs {
    entry: u64,
    focus: u64,
    search: Option<u64>,
    results: u64,
    visibility: u64,
}

fn cold_theme_epochs_current(expected: ThemeEpochs, observed: ThemeEpochs, leased: bool) -> bool {
    leased && expected == observed
}

#[derive(Clone)]
pub(super) struct ColdPopoutIntent {
    destination: ColdDestination,
    focus_lease: Arc<AtomicBool>,
    pub receipt: settings_editor::SettingsShellReceipt,
    pub mount: floating_workspace::MountIdentity,
    pub navigation_id: EntityId,
    pub navigation_epoch: u64,
    pub navigation_query: String,
    pub initial_focus: FocusHandle,
    pub search_epoch: Option<u64>,
    pub entry_epoch: u64,
    pub focus_epoch: u64,
    pub root_query: String,
    pub result_generation: u64,
    pub visibility_revision: u64,
}

#[derive(Clone)]
pub(super) struct TransitionReceipt {
    mount: utility_mount::MountReceipt,
    generation: u64,
    source: settings_editor::SettingsShellReceipt,
    source_visibility_revision: u64,
    target: Target,
    live: Arc<AtomicBool>,
}

impl TransitionReceipt {
    fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.generation == other.generation
            && self.source.matches_exact(&other.source)
            && self.source_visibility_revision == other.source_visibility_revision
            && Arc::ptr_eq(&self.live, &other.live)
            && self.target == other.target
    }

    fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire) && self.mount.is_current()
    }
}

pub(super) struct PendingTransition {
    pub receipt: TransitionReceipt,
    cold_theme: Option<ColdPopoutIntent>,
    _cold_theme_focus_guard: Option<Subscription>,
    pub source_controls: Vec<InputControl>,
    pub destination_window: Option<WindowId>,
    pub destination_native: Option<NativeWindow>,
    pub destination_visibility_revision: Option<u64>,
    pub destination_controls: Option<Vec<InputControl>>,
    pub prepared: Option<Vec<PreparedInputPair>>,
    pub candidate: Option<NativeHost>,
}

pub(super) struct NativeHost {
    pub window: AnyWindowHandle,
    pub native: NativeWindow,
    pub view: Entity<SettingsNativeWindow>,
    pub receipt: settings_editor::SettingsShellReceipt,
    pub transition: u64,
    pub liveness: Arc<AtomicBool>,
    pub geometry: Option<utility_host::ShellGeometry>,
    factory_height: f32,
    theme_geometry: bool,
    prior_settings_geometry: Option<NativeWindowGeometry>,
}

impl NativeHost {
    pub(super) fn factory_size(&self) -> (f32, f32) {
        page_factory(self.theme_geometry, self.factory_height)
    }

    fn current(&self, receipt: &settings_editor::SettingsShellReceipt, window: WindowId) -> bool {
        self.receipt.matches_exact(receipt)
            && self.receipt.mount().is_current()
            && self.window.window_id() == window
            && self.receipt.window == window
            && self.native == receipt.native
            && self.liveness.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub(super) struct State {
    attached_theme: bool,
    other_attached_size: Option<PreferredWindowSize>,
    generation: u64,
    pending: Option<PendingTransition>,
    native: Option<NativeHost>,
    recovery: Option<LostNativeRecovery>,
    restart_retirement: Option<settings_editor::SettingsShellReceipt>,
    restart_request_serial: u64,
    restart_request: Option<(SettingsRestartRequest, bool)>,
    cold_popout: Option<ColdPopoutIntent>,
    theme_fallback: Option<ColdPopoutIntent>,
    pub(super) retiring: Vec<RetiringHashWindow>,
    pub(super) paste_focus_return_window: Option<WindowId>,
}

#[derive(Clone)]
pub(super) struct LostNativeRecovery {
    pub lost: settings_editor::SettingsShellReceipt,
    pub attached: settings_editor::SettingsShellReceipt,
}

#[derive(Clone)]
pub(super) struct SettingsRestartRequest {
    serial: u64,
    pub(super) shell: settings_editor::SettingsShellReceipt,
}

impl State {
    // The two pages share one floating mount, but resizing either must leave
    // the other page's preferred size (including automatic height) intact.
    pub(super) fn sync_attached_size(&mut self, theme: bool, workspace: &mut floating_workspace::FloatingWorkspace) {
        if self.attached_theme == theme { return; }
        let key = settings_editor::FLOATING_KEY;
        let old = workspace.has_explicit_size(key).then(|| workspace.preferred_size(key, THEME_ATTACHED));
        workspace.reset_preferred_size(key);
        if let Some(size) = self.other_attached_size.or(theme.then_some(THEME_ATTACHED)) {
            workspace.set_preferred_size(key, size);
        }
        self.other_attached_size = old;
        self.attached_theme = theme;
    }

    pub(super) fn begin_restart_request(&mut self, shell: settings_editor::SettingsShellReceipt) -> SettingsRestartRequest {
        self.restart_request_serial = self.restart_request_serial.wrapping_add(1);
        let request = SettingsRestartRequest { serial: self.restart_request_serial, shell };
        self.restart_request = Some((request.clone(), false));
        request
    }

    pub(super) fn restart_request_current(&self, request: &SettingsRestartRequest, approved: bool) -> bool {
        self.restart_request.as_ref().is_some_and(|(current, confirmed)| {
            *confirmed == approved && current.serial == request.serial && current.shell.matches_exact(&request.shell)
        })
    }

    pub(super) fn approve_restart_request(&mut self, request: &SettingsRestartRequest) {
        if self.restart_request_current(request, false) {
            self.restart_request = Some((request.clone(), true));
        }
    }

    pub(super) fn take_restart_request(&mut self, request: &SettingsRestartRequest, approved: bool) -> bool {
        if !self.restart_request_current(request, approved) {
            return false;
        }
        self.restart_request = None;
        true
    }

    fn restart_dialog_for(&self, shell: &settings_editor::SettingsShellReceipt) -> Option<SettingsRestartRequest> {
        self.restart_request.as_ref().and_then(|(request, approved)| {
            (!approved && request.shell.matches_exact(shell)).then(|| request.clone())
        })
    }

    pub(super) fn accept_restart_retirement(
        &mut self,
        receipt: settings_editor::SettingsShellReceipt,
    ) {
        self.restart_retirement = Some(receipt);
    }

    fn release_restart_retirement(
        &mut self,
        is_live: impl FnOnce(NativeWindow) -> bool,
    ) -> Option<settings_editor::SettingsShellReceipt> {
        self.restart_retirement.take().filter(|receipt| !is_live(receipt.native))
    }

    fn restart_owns_close(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
        window: WindowId,
    ) -> bool {
        receipt.window == window
            && self.restart_retirement.as_ref().is_some_and(|accepted| accepted.matches_exact(receipt))
    }

    pub(super) fn transition_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn begin(
        &mut self,
        source: settings_editor::SettingsShellReceipt,
        target: Target,
        source_controls: Vec<InputControl>,
        source_visibility_revision: u64,
    ) -> Option<TransitionReceipt> {
        if self.pending.is_some() || source.presentation == match target {
            Target::Attached => settings_editor::SettingsPresentation::Attached,
            Target::Popout => settings_editor::SettingsPresentation::Popout,
        } {
            return None;
        }
        let mount = source.mount().clone();
        self.generation = self.generation.wrapping_add(1).max(1);
        let receipt = TransitionReceipt {
            mount,
            generation: self.generation,
            source,
            source_visibility_revision,
            target,
            live: Arc::new(AtomicBool::new(true)),
        };
        self.pending = Some(PendingTransition {
            receipt: receipt.clone(),
            cold_theme: None,
            _cold_theme_focus_guard: None,
            source_controls,
            destination_window: None,
            destination_native: None,
            destination_visibility_revision: None,
            destination_controls: None,
            prepared: None,
            candidate: None,
        });
        Some(receipt)
    }

    pub(super) fn pending_matches(&self, receipt: &TransitionReceipt) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.receipt.matches(receipt))
            && receipt.is_live()
    }

    pub(super) fn native_host_current(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
        window: WindowId,
    ) -> bool {
        self.native
            .as_ref()
            .is_some_and(|host| host.current(receipt, window))
    }

    pub(super) fn begin_lost_native_recovery(
        &mut self,
        lost: settings_editor::SettingsShellReceipt,
        attached: settings_editor::SettingsShellReceipt,
    ) {
        self.recovery = Some(LostNativeRecovery { lost, attached });
    }

    pub(super) fn lost_native_recovery(&self) -> Option<&LostNativeRecovery> {
        self.recovery.as_ref()
    }

    pub(super) fn finish_lost_native_recovery(
        &mut self,
        lost: &settings_editor::SettingsShellReceipt,
        attached: &settings_editor::SettingsShellReceipt,
    ) -> bool {
        if !self.recovery.as_ref().is_some_and(|current| {
            current.lost.matches_exact(lost) && current.attached.matches_exact(attached)
        }) {
            return false;
        }
        self.recovery = None;
        true
    }

    pub(super) fn recovery_pending(&self) -> bool {
        self.recovery.is_some()
    }

    pub(super) fn set_cold_popout(&mut self, intent: ColdPopoutIntent) {
        self.cold_popout = Some(intent);
    }

    pub(super) fn cold_popout(&self) -> Option<&ColdPopoutIntent> {
        self.cold_popout.as_ref()
    }

    pub(super) fn take_cold_popout(&mut self) -> Option<ColdPopoutIntent> {
        self.cold_popout.take()
    }

    pub(super) fn clear_cold_popout(&mut self) {
        self.cold_popout = None;
        self.theme_fallback = None;
    }

    pub(super) fn native_receipt(&self) -> Option<settings_editor::SettingsShellReceipt> {
        self.native.as_ref().map(|host| host.receipt.clone())
    }

    fn native_view_current(
        &self,
        mount: floating_workspace::MountIdentity,
        transition: u64,
        window: WindowId,
    ) -> bool {
        self.native.as_ref().is_some_and(|host| {
            host.receipt.mount().generation() == mount.generation
                && host.receipt.mount().owner_identity() == mount.session_epoch
                && host.receipt.window == window
                && host.transition == transition
                && host.receipt.presentation == settings_editor::SettingsPresentation::Popout
                && host.receipt.mount().is_current()
        }) || self.pending.as_ref().is_some_and(|pending| {
            pending.receipt.generation == transition
                && pending.receipt.mount.generation() == mount.generation
                && pending.receipt.mount.owner_identity() == mount.session_epoch
                && pending.receipt.target == Target::Popout
                && pending.destination_window == Some(window)
                && pending.candidate.as_ref().is_some_and(|host| {
                    host.window.window_id() == window
                        && host.receipt.presentation == settings_editor::SettingsPresentation::Popout
                })
        })
    }

    fn take_native(&mut self, receipt: &settings_editor::SettingsShellReceipt) -> Option<NativeHost> {
        let exact = self
            .native
            .as_ref()
            .is_some_and(|host| host.receipt.matches_exact(receipt));
        let host = exact.then(|| self.native.take()).flatten();
        if let Some(host) = &host {
            host.liveness.store(false, Ordering::Release);
        }
        host
    }

    pub(super) fn utility_destination_current(
        &self,
        mount: &utility_mount::MountReceipt,
        window: WindowId,
        root_window: Option<WindowId>,
        root_native: Option<NativeWindow>,
    ) -> bool {
        root_window == Some(window)
            && root_native.is_some()
            && self.pending.as_ref().is_some_and(|pending| {
                let captured = pending.source_controls.iter().map(|control| control.slot).collect::<Vec<_>>();
                let slots_match = |slots: Vec<InputSlot>| input_slot_contract_matches(&captured, &slots);
                pending.receipt.target == Target::Attached
                    && pending.receipt.mount.matches(mount)
                    && pending.receipt.mount.is_current()
                    && pending.destination_window == Some(window)
                    && pending.destination_native == root_native
                    && pending.destination_controls.as_ref().is_some_and(|controls| {
                        slots_match(controls.iter().map(|control| control.slot).collect())
                    })
                    && pending.prepared.as_ref().is_some_and(|pairs| {
                        slots_match(pairs.iter().map(|pair| pair.slot).collect())
                    })
            })
    }

    fn take_pending(&mut self, receipt: &TransitionReceipt) -> Option<PendingTransition> {
        if self.pending_matches(receipt) {
            self.pending.take()
        } else {
            None
        }
    }

    pub(super) fn abort(&mut self, receipt: &TransitionReceipt) -> Option<PendingTransition> {
        let pending = self.take_pending(receipt)?;
        receipt.live.store(false, Ordering::Release);
        Some(pending)
    }

    pub(super) fn install_native(&mut self, host: NativeHost) {
        self.native = Some(host);
    }

    pub(super) fn take_native_current(
        &mut self,
        receipt: &settings_editor::SettingsShellReceipt,
    ) -> Option<NativeHost> {
        self.take_native(receipt)
    }

    pub(super) fn transition(&self) -> Option<&PendingTransition> {
        self.pending.as_ref()
    }

    pub(super) fn transition_mut(&mut self) -> Option<&mut PendingTransition> {
        self.pending.as_mut()
    }

    pub(super) fn attached_frame_mode(
        &self,
        mount: floating_workspace::MountIdentity,
        editor: &settings_editor::SettingsEditorState,
    ) -> bool {
        if !editor.is_current(mount) {
            return false;
        }
        if let Some(pending) = &self.pending {
            return pending.receipt.mount.generation() == mount.generation
                && pending.receipt.mount.owner_identity() == mount.session_epoch
                && matches!(pending.receipt.target, Target::Attached | Target::Popout);
        }
        if let Some(recovery) = &self.recovery {
            return recovery.attached.mount().generation() == mount.generation
                && recovery.attached.mount().owner_identity() == mount.session_epoch
                && recovery.attached.is_current(editor)
                && recovery.attached.presentation == settings_editor::SettingsPresentation::Attached;
        }
        editor.shell_receipt().is_some_and(|receipt| {
            receipt.presentation == settings_editor::SettingsPresentation::Attached
                && receipt.mount().generation() == mount.generation
                && receipt.mount().owner_identity() == mount.session_epoch
        })
    }

    pub(super) fn native_host_mut(&mut self) -> Option<&mut NativeHost> {
        self.native.as_mut()
    }

    pub(super) fn native_reset_host(&self) -> Option<&NativeHost> {
        (self.pending.is_none() && self.recovery.is_none() && self.restart_retirement.is_none())
            .then_some(self.native.as_ref()).flatten()
    }

    pub(super) fn has_native_window(&self) -> bool {
        self.native.is_some() || !self.retiring.is_empty() || self.recovery.is_some()
    }
}

pub(super) struct SettingsNativeWindow {
    pub root: WeakEntity<RootWindow>,
    pub mount: floating_workspace::MountIdentity,
    pub transition: u64,
    pub native: Option<NativeWindow>,
    pub receipt: Option<settings_editor::SettingsShellReceipt>,
    pub candidate_controls: Vec<InputControl>,
    _window_closed_subscription: Option<Subscription>,
    _jump_subscriptions: Option<(Subscription, Subscription)>,
}

impl SettingsNativeWindow {
    fn retire_jump_if_current(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(receipt) = self.receipt.as_ref() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let window_id = window.window_handle().window_id();
        let retired = root.update(cx, |root, cx| {
            if root.settings_host.native_host_current(receipt, window_id)
                && root.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(receipt))
                && root.retire_settings_jump()
            {
                cx.notify();
                true
            } else {
                false
            }
        });
        if retired {
            cx.notify();
        }
    }
}

impl Render for SettingsNativeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root_weak = self.root.clone();
        let mount = self.mount;
        let transition = self.transition;
        let current_window = window.window_handle().window_id();
        let (palette, metrics) = {
            let theme = appearance::current(cx);
            (theme.palette, theme.metrics)
        };
        let receipt = self.receipt.clone();
        let fallback_focus = cx.focus_handle();
        let theme_page = self.root.upgrade().is_some_and(|root| root.read(cx).settings_editor.showing_theme());
        window.set_window_title(if theme_page { "Theme Settings" } else { NATIVE_TITLE });
        let (content, committed, transitioning, owner_focus, close_focus, jump) = self.root.upgrade().and_then(|root_entity| {
            root_entity.update(cx, |root, cx| {
                if !root.settings_host.native_view_current(
                    mount,
                    transition,
                    current_window,
                ) {
                    return None;
                }
                let transitioning = root.settings_host.transition_pending() || root.settings_footer.busy();
                let panel = root.settings_editor_panel(mount, metrics, palette, cx)?;
                let committed = receipt.as_ref().is_some_and(|receipt| {
                    root.settings_host.native_host_current(receipt, current_window)
                        && root.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(receipt))
                });
                Some((
                    Some(panel.into_any_element()),
                    committed,
                    transitioning,
                    root.settings_owner_focus_handle.clone(),
                    root.settings_close_focus_handle.clone(),
                    root.settings_editor.panel_jump(),
                ))
            })
        }).unwrap_or((None, false, false, fallback_focus.clone(), fallback_focus, None));
        if committed && self._jump_subscriptions.is_none() {
            let blur = cx.on_focus_out(&owner_focus, window, |view, _, window, cx| {
                view.retire_jump_if_current(window, cx);
            });
            let activation = cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    view.retire_jump_if_current(window, cx);
                }
            });
            self._jump_subscriptions = Some((blur, activation));
        }
        let dock_root = root_weak.clone();
        let close_root = root_weak;
        let dock_button = Button::new("settings-native-dock")
            .label("Dock")
            .disabled(content.is_none() || !committed || transitioning || self.native.is_none())
            .on_click(move |_, window, app| {
                let _ = dock_root.update(app, |root, cx| {
                    root.start_settings_dock(window, cx);
                });
            });
        let dock_button = if let Some(jump) = jump.filter(|_| committed && !transitioning && self.native.is_some()) {
            let focus = jump.focus(settings_editor::jump::Role::Dock);
            jump.wrap(dock_button.track_focus(&focus), settings_editor::jump::Role::Dock, focus, cx)
        } else {
            dock_button.into_any_element()
        };
        let close_button = Button::new("settings-native-close")
            .label("Close")
            .disabled(content.is_none() || !committed || transitioning)
            .track_focus(&close_focus)
            .on_click(move |_, window, app| {
                let closed = close_root
                    .update(app, |root, cx| {
                        if root.settings_native_host_is_current(
                            mount,
                            transition,
                            window.window_handle().window_id(),
                            cx,
                        ) {
                            root.cancel_settings_editor(window, cx, false);
                            root.settings_should_remove_native_now(window.window_handle().window_id())
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if closed {
                    window.remove_window();
                }
            });
        div()
            .id("settings-native-shell")
            .role(Role::Group)
            .aria_label(if theme_page { "Theme Settings" } else { "Settings" })
            .track_focus(&owner_focus)
            .key_context("SettingsEditor")
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape"
                    || event.keystroke.modifiers != Modifiers::default()
                    || event.is_held
                {
                    return;
                }
                let (handled, closed_native) = view.root.update(cx, |root, cx| {
                    if root.settings_native_host_is_current(
                        mount,
                        transition,
                        window.window_handle().window_id(),
                        cx,
                    ) {
                        let handled = root.settings_escape(window, cx);
                        (handled, handled && root.settings_should_remove_native_now(window.window_handle().window_id()))
                    } else {
                        (false, false)
                    }
                }).unwrap_or((false, false));
                if handled {
                    window.prevent_default();
                    cx.stop_propagation();
                }
                if closed_native {
                    window.remove_window();
                }
            }))
            .capture_key_up(cx.listener(move |view, event: &KeyUpEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "escape" | "enter") {
                    let _ = view.root.update(cx, |root, root_cx| {
                        if !root.settings_native_host_is_current(
                            mount, transition, window.window_handle().window_id(), root_cx,
                        ) {
                            return;
                        }
                        if key == "escape" {
                            root.pane_escape_latched = false;
                        } else {
                            root.pane_enter_latched = false;
                            if let Some(navigation) = root.settings_navigation.clone() {
                                navigation.update(root_cx, |navigation, _| navigation.release_enter());
                            }
                        }
                    });
                }
            }))
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .gap_2()
            .p(px(metrics.window_padding))
            .child(
                div()
                    .id("settings-native-titlebar")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(if theme_page { "Theme Settings" } else { "Settings" })
                        .text_size(px(metrics.heading_text_size)))
                    .child(dock_button)
                    .child(close_button),
            )
            .child(content.unwrap_or_else(|| {
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(Label::new("Preparing Settings window…"))
                    .into_any_element()
            }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InputSlot {
    Navigation,
    Search(u8),
    ActionsDuration,
    ActionsTimerRate,
    ClipboardTemplateFilter,
    ClipboardPipelineFilter,
    ClipboardManagementSort,
    LauncherHotkey,
    ScreenshotDirectory,
    ColorPickerChannel(u8),
    VirtualNetwork(u8),
    ThemeHex,
    ThemeName,
    DashboardPath,
    DashboardLocation,
    StopwatchRefresh,
    FileSearch(settings_file_search::Control),
    FileSearchRow(settings_file_search::Control, u64),
}

#[derive(Clone)]
pub(super) struct InputControl {
    pub slot: InputSlot,
    pub input: Entity<InputState>,
    pub readonly: bool,
}

fn preserve_readonly_policy(
    destination: &mut [InputControl],
    source: &[(InputSlot, bool)],
) -> bool {
    if !input_slot_contract_matches(
        &source.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
        &destination.iter().map(|control| control.slot).collect::<Vec<_>>(),
    ) {
        return false;
    }
    for (control, (_, readonly)) in destination.iter_mut().zip(source) {
        control.readonly = *readonly;
    }
    true
}

pub(super) struct PreparedInputPair {
    slot: InputSlot,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    receipt: InputTransferReceipt,
}

pub(super) struct ValidatedInputPair {
    slot: InputSlot,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    transfer: ValidatedInputTransfer,
}

const AFTER_SEARCH: usize = 1 + settings_search::SEARCH_INPUT_COUNT;
const FILE_SEARCH_START: usize = AFTER_SEARCH + 22;

fn fixed_slots() -> [InputSlot; FILE_SEARCH_START + settings_file_search::INPUTS.len()] {
    let remaining: [InputSlot; FILE_SEARCH_START - AFTER_SEARCH] = [
        InputSlot::ActionsDuration,
        InputSlot::ActionsTimerRate,
        InputSlot::ClipboardTemplateFilter,
        InputSlot::ClipboardPipelineFilter,
        InputSlot::ClipboardManagementSort,
        InputSlot::LauncherHotkey,
        InputSlot::ScreenshotDirectory,
        InputSlot::ColorPickerChannel(0),
        InputSlot::ColorPickerChannel(1),
        InputSlot::ColorPickerChannel(2),
        InputSlot::ColorPickerChannel(3),
        InputSlot::VirtualNetwork(0), InputSlot::VirtualNetwork(1), InputSlot::VirtualNetwork(2),
        InputSlot::VirtualNetwork(3), InputSlot::VirtualNetwork(4), InputSlot::VirtualNetwork(5),
        InputSlot::ThemeHex, InputSlot::ThemeName,
        InputSlot::DashboardPath, InputSlot::DashboardLocation,
        InputSlot::StopwatchRefresh,
    ];
    std::array::from_fn(|index| match index {
        0 => InputSlot::Navigation,
        i if i < AFTER_SEARCH => InputSlot::Search((i - 1) as u8),
        i if i < FILE_SEARCH_START => remaining[i - AFTER_SEARCH],
        i => InputSlot::FileSearch(settings_file_search::INPUTS[i - FILE_SEARCH_START]),
    })
}

pub(super) fn input_slot_contract_matches(
    source: &[InputSlot],
    destination: &[InputSlot],
) -> bool {
    let fixed = fixed_slots();
    if source != destination || !source.starts_with(&fixed) { return false; }
    // Within each collection IDs are allocated in insertion order, not
    // renumbered on removal. A suffix may skip IDs, but never repeat them.
    let mut previous = None;
    for &slot in &source[fixed.len()..] {
        let InputSlot::FileSearchRow(field, id) = slot else { return false; };
        let Some(group) = settings_file_search::LISTS.iter().position(|list| *list == field) else { return false; };
        if id == 0 || previous.is_some_and(|key| key >= (group, id)) { return false; }
        previous = Some((group, id));
    }
    true
}

fn same_controls(left: &[InputControl], right: &[InputControl]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| {
        a.slot == b.slot && a.input.entity_id() == b.input.entity_id()
    })
}

pub(super) fn prepare_input_transfer(
    source: Vec<InputControl>,
    destination: Vec<InputControl>,
    cx: &App,
) -> Result<Vec<PreparedInputPair>, String> {
    if !input_slot_contract_matches(
        &source.iter().map(|control| control.slot).collect::<Vec<_>>(),
        &destination.iter().map(|control| control.slot).collect::<Vec<_>>(),
    ) || source
        .iter()
        .zip(&destination)
        .any(|(source, destination)| source.input.entity_id() == destination.input.entity_id())
    {
        return Err("Settings input controls changed while preparing the native host.".into());
    }
    source
        .into_iter()
        .zip(destination)
        .map(|(source, destination)| {
            let receipt = source
                .input
                .read(cx)
                .preflight_transfer_to(&destination.input.read(cx))
                .map_err(settings_input_transfer_error)?;
            Ok(PreparedInputPair {
                slot: source.slot,
                source: source.input,
                destination: destination.input,
                receipt,
            })
        })
        .collect()
}

pub(super) fn validate_input_transfer(
    prepared: Vec<PreparedInputPair>,
    cx: &App,
) -> Result<Vec<ValidatedInputPair>, String> {
    prepared
        .into_iter()
        .map(|pair| {
            let transfer = pair
                .source
                .read(cx)
                .validate_transfer_to(&pair.destination.read(cx), pair.receipt)
                .map_err(settings_input_transfer_error)?;
            Ok(ValidatedInputPair {
                slot: pair.slot,
                source: pair.source,
                destination: pair.destination,
                transfer,
            })
        })
        .collect()
}

pub(super) fn apply_input_transfer(
    validated: Vec<ValidatedInputPair>,
    cx: &mut App,
) -> Result<(), String> {
    let mut applied = Vec::new();
    for pair in validated {
        match apply_one_input(pair, cx) {
            Ok(pair) => applied.push(pair),
            Err((error, source, destination)) => {
                for (slot, source, destination) in applied.into_iter().rev() {
                    if let Err(rollback) = reverse_one_input(slot, source, destination, cx) {
                        return Err(format!(
                            "{error}; restoring Settings input history also failed: {rollback}"
                        ));
                    }
                }
                let _ = (source, destination);
                return Err(error);
            }
        }
    }
    Ok(())
}

fn apply_one_input(
    pair: ValidatedInputPair,
    cx: &mut App,
) -> Result<(InputSlot, Entity<InputState>, Entity<InputState>), (String, Entity<InputState>, Entity<InputState>)> {
    let ValidatedInputPair {
        slot,
        source,
        destination,
        transfer,
    } = pair;
    let rollback_source = source.clone();
    let rollback_destination = destination.clone();
    let source_update = source.clone();
    let destination_update = destination.clone();
    let result = source_update
        .update(cx, |source, cx| {
            destination_update.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, transfer, cx)
            })
        })
        .map_err(settings_input_transfer_error);
    result
        .map(|()| (slot, rollback_source.clone(), rollback_destination.clone()))
        .map_err(|error| (error, rollback_source, rollback_destination))
}

fn reverse_one_input(
    _slot: InputSlot,
    source: Entity<InputState>,
    destination: Entity<InputState>,
    cx: &mut App,
) -> Result<(), String> {
    let receipt = destination
        .read(cx)
        .preflight_transfer_to(&source.read(cx))
        .map_err(settings_input_transfer_error)?;
    let transfer = destination
        .read(cx)
        .validate_transfer_to(&source.read(cx), receipt)
        .map_err(settings_input_transfer_error)?;
    destination
        .update(cx, |destination, cx| {
            source.update(cx, |source, cx| {
                source.apply_prevalidated_transfer_from(destination, transfer, cx)
            })
        })
        .map_err(settings_input_transfer_error)
}

fn settings_input_transfer_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish the active text composition before changing Settings windows."
        }
        TextareaTransferError::NonPlainTextContent => {
            "A protected Settings field cannot move between windows."
        }
        TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
            "A Settings field changed while preparing the other window. Try again."
        }
    }.into()
}

impl RootWindow {
    pub(super) fn settings_should_remove_native_now(&self, window: WindowId) -> bool {
        !self.settings_editor.open && self.settings_host.paste_focus_return_window != Some(window)
    }

    pub(super) fn settings_restart_dialog_active(&self, window: WindowId) -> bool {
        self.settings_editor.shell_receipt().is_some_and(|shell| {
            shell.window == window && self.settings_host.restart_dialog_for(&shell).is_some()
        })
    }

    pub(super) fn settings_restart_source_current(
        &self,
        shell: &settings_editor::SettingsShellReceipt,
        window: &Window,
        cx: &App,
    ) -> bool {
        window.is_window_active()
            && shell.window == window.window_handle().window_id()
            && checked_native_window(window).ok().flatten() == Some(shell.native)
            && self.settings_restart_shell_current(shell, cx)
    }

    pub(super) fn settings_restart_shell_current(
        &self,
        shell: &settings_editor::SettingsShellReceipt,
        cx: &App,
    ) -> bool {
        self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(shell))
            && native_window_is_valid(shell.native)
            && current_foreground_identity() == Some(shell.native.identity)
            && self.settings_shell_host_current(shell, shell.window, cx)
    }

    pub(super) fn cancel_settings_restart_dialog(&mut self, request: &SettingsRestartRequest, cx: &mut Context<Self>) -> bool {
        if !self.settings_host.take_restart_request(request, false) {
            return false;
        }
        self.restart_admission.cancel_confirmation();
        cx.notify();
        true
    }

    pub(super) fn abort_settings_restart_retirement(&mut self, cx: &mut Context<Self>) {
        if let Some(receipt) = self.settings_host.release_restart_retirement(native_window_is_valid)
            && self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(&receipt))
        {
            self.settings_native_window_closed(&receipt, receipt.window, cx);
        }
    }

    pub(super) fn settings_restart_window_retired(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
    ) -> bool {
        self.settings_host.restart_owns_close(receipt, receipt.window)
            && self.settings_host.native_host_current(receipt, receipt.window)
            && self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(receipt))
            && !native_window_is_valid(receipt.native)
    }

    pub(super) fn settings_restart_window(
        &self,
    ) -> Result<Option<(AnyWindowHandle, settings_editor::SettingsShellReceipt)>, &'static str> {
        if self.settings_host.transition_pending()
            || self.settings_host.recovery_pending()
            || self.settings_host.cold_popout().is_some()
            || !self.settings_host.retiring.is_empty()
        {
            return Err("Wait for the Settings window transition or retirement to finish before restarting.");
        }
        let stale = "The Settings window has no current checked native host. Close or Dock Settings and retry the egui restart.";
        let receipt = self.settings_editor.shell_receipt();
        let Some(host) = self.settings_host.native.as_ref() else {
            if receipt.is_some_and(|receipt| {
                receipt.presentation == settings_editor::SettingsPresentation::Popout
            }) {
                return Err(stale);
            }
            return Ok(None);
        };
        let receipt = receipt.ok_or(stale)?;
        if !self.settings_editor.open
            || receipt.presentation != settings_editor::SettingsPresentation::Popout
            || !receipt.is_current(&self.settings_editor)
            || !host.current(&receipt, host.window.window_id())
            || !native_window_is_valid(receipt.native)
        {
            return Err(stale);
        }
        Ok(Some((host.window, receipt)))
    }

    pub(super) fn settings_popup_content_owns_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.settings_owner_focus_handle.contains_focused(window, cx)
            || self.settings_close_focus_handle.is_focused(window)
            || self.settings_resize_focus_handle.is_focused(window)
            || self.settings_navigation.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_search.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_actions.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_stopwatch.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_diff.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_calculator.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_history.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_mkmacro.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_shell.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_browser_tabs.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_omni.as_ref().is_some_and(|view| view.read(cx).owns_focus(window))
            || self.settings_screenshot.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_file_search.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || [&self.settings_virtual_desktop, &self.settings_network].into_iter()
                .any(|view| view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)))
            || self.settings_color_picker.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            || self.settings_theme.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx))
    }

    pub(super) fn native_settings_source_window(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
    ) -> Option<AnyWindowHandle> {
        let host = self.settings_host.native.as_ref()?;
        host.receipt.matches_exact(receipt).then_some(host.window)
    }

    pub(super) fn dashboard_settings_origin_current(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
        window: &Window,
        cx: &App,
    ) -> bool {
        let id = window.window_handle().window_id();
        receipt.presentation == settings_editor::SettingsPresentation::Popout
            && self.settings_shell_host_current(receipt, id, cx)
            && !self.settings_transition_busy(cx)
            && current_foreground_identity() == Some(receipt.native.identity)
    }

    #[cfg(windows)]
    pub(super) fn start_settings_dashboard_from_popup(
        &mut self,
        popup_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(receipt) = self.settings_editor.shell_receipt() else { return; };
        if !popup_window.is_window_active()
            || popup_window.has_active_dialog(cx)
            || !self.dashboard_settings_origin_current(&receipt, popup_window, cx)
        {
            self.settings_editor.status = Some("Finish the current Settings operation before customizing the Dashboard.".into());
            cx.notify();
            return;
        }
        self.open_dashboard_editor_from_native_settings(receipt, cx);
    }

    fn settings_popup_source_current(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
        popup_window: WindowId,
    ) -> bool {
        receipt.presentation == settings_editor::SettingsPresentation::Popout
            && receipt.window == popup_window
            && self.settings_editor.open
            && self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(receipt))
            && self.settings_host.native_host_current(receipt, popup_window)
            && self.settings_host.native.as_ref().is_some_and(|host| {
                host.window.window_id() == popup_window && host.native == receipt.native
            })
            && native_window_is_valid(receipt.native)
    }

    fn settings_popup_reentry_current(
        &self,
        receipt: &settings_editor::SettingsShellReceipt,
        root_window: WindowId,
        popup_window: WindowId,
        root_native: NativeWindow,
        visibility_revision: u64,
        entry_epoch: u64,
        search_epoch: Option<u64>,
        require_launcher_foreground: bool,
    ) -> bool {
        let foreground = if require_launcher_foreground {
            Some(root_native.identity)
        } else {
            Some(receipt.native.identity)
        };
        self.root_window.is_some_and(|current| current.window_id() == root_window)
            && self.native_window == Some(root_native)
            && self.root_visibility.active.load(Ordering::Acquire)
            && self.root_visibility.visible.load(Ordering::Acquire)
            && self.root_visibility.request_revision.load(Ordering::Acquire) == visibility_revision
            && self.settings_entry_epoch.current() == entry_epoch
            && search_epoch.is_none_or(|attempt| self.search_command_epoch == attempt)
            && !self.restart_admission.is_fenced()
            && self.settings_popup_source_current(receipt, popup_window)
            && current_foreground_identity() == foreground
    }

    pub(super) fn request_settings_popup_entry(
        &mut self,
        entry: PopupEntry,
        search_epoch: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(receipt) = self.settings_editor.shell_receipt() else { return; };
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else { return; };
        let root_window_id = window.window_handle().window_id();
        let popup_window = receipt.window;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let contexts = window.context_stack();
        let menu_origin = search_epoch.is_none()
            && self.settings_menu_open
            && self.root_menu_action_routed_focus
            && context_stack_has_primary(&contexts, "PopupMenu");
        if menu_origin {
            self.settings_entry_epoch.advance();
            DeferredSettingsMenuEntry {
                root: cx.entity().downgrade(),
                entry,
                search_epoch,
                receipt,
                root_window: root_window_id,
                root_native,
                visibility_revision: revision,
                entry_epoch: self.settings_entry_epoch.current(),
                focus_epoch: self.settings_focus_intent_epoch,
                search_command_epoch: self.search_command_epoch,
            }
            .defer(window, cx);
            return;
        }
        if !self.settings_popup_source_current(&receipt, popup_window)
            || self.root_window.is_none_or(|current| current.window_id() != root_window_id)
            || root_window_id != root_window.window_id()
            || self.native_window != Some(root_native)
            || !self.root_visibility.active.load(Ordering::Acquire)
            || !self.root_visibility.visible.load(Ordering::Acquire)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(root_native), false)
            || current_foreground_identity() != Some(root_native.identity)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || search_epoch.is_some_and(|attempt| self.search_command_epoch != attempt)
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.settings_entry_epoch.advance();
        let entry_epoch = self.settings_entry_epoch.current();
        let popup = self.settings_host.native.as_ref().map(|host| {
            (host.window, host.view.clone(), host.native)
        });
        let Some((popup_handle, popup_view, popup_native)) = popup else { return; };
        if popup_native != receipt.native || popup_handle.window_id() != popup_window { return; }
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let source_current = root.update(cx, |root, _| {
                root.settings_popup_reentry_current(
                    &receipt,
                    root_window_id,
                    popup_window,
                    root_native,
                    revision,
                    entry_epoch,
                    search_epoch,
                    true,
                )
            }).unwrap_or(false);
            if !source_current
                || !json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                || current_foreground_identity() != Some(root_native.identity)
                || !native_window_is_valid(popup_native)
            {
                return;
            }
            if set_native_window_visible(popup_native, true).is_err()
                || current_foreground_identity() != Some(root_native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(root_native), false)
            {
                return;
            }
            let source_current_after_show = root.update(cx, |root, _| {
                root.settings_popup_reentry_current(
                    &receipt,
                    root_window_id,
                    popup_window,
                    root_native,
                    revision,
                    entry_epoch,
                    search_epoch,
                    true,
                )
            }).unwrap_or(false);
            if !source_current_after_show
                || current_foreground_identity() != Some(root_native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                || !native_window_is_valid(popup_native)
                || activate_native_window(popup_native).is_err()
                || current_foreground_identity() != Some(popup_native.identity)
            {
                return;
            }
            let popup_window_id = popup_window;
            let _ = update_kit_window_content(
                popup_handle,
                &popup_view,
                cx,
                |_, popup_window, app| {
                    if popup_window.window_handle().window_id() != popup_window_id
                        || current_foreground_identity() != Some(popup_native.identity)
                        || !native_window_is_valid(popup_native)
                    {
                        return;
                    }
                    let Some(root_entity) = root.upgrade() else { return; };
                    let navigation = root_entity.update(app, |root, cx| {
                        if !root.settings_popup_reentry_current(
                            &receipt,
                            root_window_id,
                            popup_window_id,
                            root_native,
                            revision,
                            entry_epoch,
                            search_epoch,
                            false,
                        ) {
                            return None;
                        }
                        if !matches!(&entry, PopupEntry::Theme) {
                            root.return_to_general_settings(popup_window, cx);
                        }
                        if matches!(&entry, PopupEntry::ResetNavigation | PopupEntry::Search(_)) {
                            root.settings_panel_scroll.set_offset(point(px(0.0), px(0.0)));
                        }
                        root.settings_navigation.clone()
                    });
                    if let Some(navigation) = navigation {
                        match entry {
                            PopupEntry::Raise => {
                                let root = root_entity.read(app);
                                let owns_focus = settings_editor::owns_focus(
                                    &root.settings_owner_focus_handle,
                                    &root.settings_close_focus_handle,
                                    &root.settings_resize_focus_handle,
                                    popup_window,
                                    app,
                                );
                                if !owns_focus {
                                    navigation.update(app, |view, cx| view.focus_filter(popup_window, cx));
                                }
                            }
                            PopupEntry::ResetNavigation => navigation.update(app, |view, cx| {
                                view.reset(popup_window, cx);
                                view.focus_filter(popup_window, cx);
                            }),
                            PopupEntry::Theme => {
                                root_entity.update(app, |root, cx| {
                                    root.open_settings_theme_section(popup_window, cx);
                                });
                            }
                            PopupEntry::PasteSequences(origin) => {
                                if origin.current(root_entity.read(app), app) {
                                    navigation.update(app, |view, cx| view.focus_filter(popup_window, cx));
                                    root_entity.update(app, |root, cx| {
                                        root.paste_settings_return = Some(origin);
                                        root.open_settings_playback_section(popup_window, cx);
                                    });
                                }
                            }
                            PopupEntry::Search(query) => navigation.update(app, |view, cx| view.set_query(query, popup_window, cx)),
                        }
                    }
                },
            );
            let _ = root.update(cx, |root, cx| {
                    if root.settings_popup_reentry_current(
                    &receipt,
                    root_window_id,
                    popup_window_id,
                    root_native,
                    revision,
                    entry_epoch,
                    search_epoch,
                    false,
                    ) {
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn schedule_remembered_settings_popout(
        &mut self,
        search_epoch: Option<u64>,
        expected_navigation_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.schedule_settings_cold_destination(search_epoch, expected_navigation_query, ColdDestination::General, window, cx);
    }

    fn settings_presentation_key(&self) -> &'static str {
        page_key(self.settings_editor.showing_theme() && self.settings_theme.as_ref()
            .is_some_and(|theme| self.standalone_theme == Some(theme.entity_id())))
    }

    pub(super) fn schedule_theme_settings_popout(
        &mut self,
        search_epoch: u64,
        index: usize,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.schedule_settings_cold_destination(Some(search_epoch), None,
            ColdDestination::Theme { index, action }, window, cx)
    }

    fn schedule_settings_cold_destination(
        &mut self,
        search_epoch: Option<u64>,
        expected_navigation_query: Option<String>,
        destination: ColdDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(key) = UtilityToolKey::parse(self.settings_presentation_key()) else { return false; };
        if self.utility_presentations.preference(key) != Some(RememberedPresentation::Popout) {
            return false;
        }
        let Some(receipt) = self.settings_editor.shell_receipt() else { return false; };
        let Some(mount) = self.settings_editor.mount_identity() else { return false; };
        let Some(navigation) = self.settings_navigation.as_ref() else { return false; };
        if receipt.presentation != settings_editor::SettingsPresentation::Attached { return false; }
        let (navigation_epoch, navigation_query) = navigation.read(cx).query_snapshot(cx);
        let expected_navigation_query = expected_navigation_query.unwrap_or(navigation_query);
        self.settings_host.set_cold_popout(ColdPopoutIntent {
            destination,
            focus_lease: Arc::new(AtomicBool::new(true)),
            receipt,
            mount,
            navigation_id: navigation.entity_id(),
            navigation_epoch,
            navigation_query: expected_navigation_query,
            initial_focus: if self.settings_editor.showing_theme() {
                let Some(theme) = self.settings_theme.as_ref() else { return false; };
                theme.read(cx).editor_focus()
            } else { navigation.read(cx).filter_focus_handle(cx) },
            search_epoch,
            entry_epoch: self.settings_entry_epoch.current(),
            focus_epoch: self.settings_focus_intent_epoch,
            root_query: self.query.read(cx).value().to_string(),
            result_generation: self.launcher_results.generation,
            visibility_revision: self.root_visibility.request_revision.load(Ordering::Acquire),
        });
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let Some(root) = weak.upgrade() else { return; };
            let _ = root.update(app, |root, cx| root.try_start_settings_cold_popout(window, cx));
        });
        true
    }

    pub(super) fn try_start_settings_cold_popout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(intent) = self.settings_host.theme_fallback.clone() {
            if !self.cold_theme_basis_current(&intent, cx)
                || !self.settings_editor.shell_receipt().is_some_and(|shell| shell.matches_exact(&intent.receipt)) {
                self.settings_host.theme_fallback = None;
            } else if window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
                self.settings_host.theme_fallback = None;
                if intent.initial_focus.is_focused(window) {
                    self.open_settings_theme_section(window, cx);
                }
            }
        }
        let Some(intent) = self.settings_host.cold_popout().cloned() else { return; };
        let current = self.settings_remembered_popout_intent_current(&intent, window, cx);
        let busy = self.settings_transition_busy(cx) || window.has_active_dialog(cx) || window.has_active_prompt();
        match cold_start(current, busy) {
            ColdStart::Retire => { self.settings_host.clear_cold_popout(); return; }
            ColdStart::Wait => return,
            ColdStart::Transfer => {},
        }
        self.settings_host.take_cold_popout();
        let theme = matches!(&intent.destination, ColdDestination::Theme { .. }).then_some(intent);
        self.start_settings_popout_with_theme(theme.clone(), window, cx);
        if let Some(intent) = theme {
            if !self.settings_host.transition_pending() && self.cold_theme_basis_current(&intent, cx) {
                self.open_settings_theme_section(window, cx);
            }
        }
    }

    fn cold_theme_basis_current(&self, intent: &ColdPopoutIntent, cx: &App) -> bool {
        let ColdDestination::Theme { action, .. } = &intent.destination else { return true; };
        let expected = ThemeEpochs { entry: intent.entry_epoch, focus: intent.focus_epoch,
            search: intent.search_epoch, results: intent.result_generation, visibility: intent.visibility_revision };
        let observed = ThemeEpochs { entry: self.settings_entry_epoch.current(), focus: self.settings_focus_intent_epoch,
            search: Some(self.search_command_epoch), results: self.launcher_results.generation,
            visibility: self.root_visibility.request_revision.load(Ordering::Acquire) };
        !self.restart_admission.is_fenced()
            && cold_theme_epochs_current(expected, observed, intent.focus_lease.load(Ordering::Acquire))
            && self.query.read(cx).value().as_str() == intent.root_query
            && self.settings_navigation.as_ref().is_some_and(|navigation| navigation.entity_id() == intent.navigation_id
                && navigation.read(cx).query_snapshot(cx) == (intent.navigation_epoch, intent.navigation_query.clone()))
            && cold_theme_row_current(&intent.destination, &self.launcher_results.actions)
            && theme_provider_row_is_current(&intent.root_query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    fn settings_remembered_popout_intent_current(
        &self,
        intent: &ColdPopoutIntent,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(navigation) = self.settings_navigation.as_ref() else { return false; };
        let (current_navigation_epoch, current_navigation_query) = navigation.read(cx).query_snapshot(cx);
        let Ok(key) = UtilityToolKey::parse(self.settings_presentation_key()) else { return false; };
        self.settings_editor.is_current(intent.mount)
            && intent.receipt.presentation == settings_editor::SettingsPresentation::Attached
            && self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(&intent.receipt))
            && self.settings_shell_host_current(&intent.receipt, window.window_handle().window_id(), cx)
            && self.root_window.is_some_and(|root| root.window_id() == window.window_handle().window_id())
            && self.root_visibility.request_revision.load(Ordering::Acquire) == intent.visibility_revision
            && self.root_visibility.visible.load(Ordering::Acquire)
            && self.root_visibility.active.load(Ordering::Acquire)
            && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && self.settings_navigation.as_ref().is_some_and(|current| current.entity_id() == intent.navigation_id)
            && current_navigation_epoch == intent.navigation_epoch
            && current_navigation_query == intent.navigation_query
            && self.settings_entry_epoch.current() == intent.entry_epoch
            && self.settings_focus_intent_epoch == intent.focus_epoch
            && intent.search_epoch.is_none_or(|attempt| self.search_command_epoch == attempt)
            && self.query.read(cx).value().as_str() == intent.root_query
            && self.launcher_results.generation == intent.result_generation
            && self.cold_theme_basis_current(intent, cx)
            && intent.initial_focus.is_focused(window)
            && self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
    }

    pub(super) fn settings_transition_source_current(
        &self,
        receipt: &TransitionReceipt,
        source_window: WindowId,
        cx: &App,
    ) -> bool {
        if !self.settings_host.pending_matches(receipt)
            || !self.settings_editor.open
            || !self.settings_editor.shell_receipt().is_some_and(|current| {
                current.mount().matches(&receipt.mount) && current.matches_exact(&receipt.source)
            })
            || receipt.source.window != source_window
            || !native_window_is_valid(receipt.source.native)
            || self.settings_host.transition().and_then(|pending| pending.cold_theme.as_ref())
                .is_some_and(|intent| !self.cold_theme_basis_current(intent, cx))
        {
            return false;
        }
        match receipt.target {
            Target::Popout => {
                self.root_window.is_some_and(|window| window.window_id() == source_window)
                    && self.native_window == Some(receipt.source.native)
                    && self.root_visibility.active.load(Ordering::Acquire)
                    && self.root_visibility.visible.load(Ordering::Acquire)
                    && self.root_visibility.request_revision.load(Ordering::Acquire)
                        == receipt.source_visibility_revision
                    && self.settings_editor.mount_identity().is_some_and(|mount| {
                        self.floating_workspace.is_mounted(settings_editor::FLOATING_KEY, mount)
                            && !self.settings_mount_suspended_by_dashboard(mount, cx)
                    })
            }
            Target::Attached => self
                .settings_host
                .native_host_current(&receipt.source, source_window),
        }
    }

    pub(super) fn start_settings_popout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_settings_popout_with_theme(None, window, cx);
    }

    fn start_settings_popout_with_theme(
        &mut self,
        cold_theme: Option<ColdPopoutIntent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(windows) {
            self.settings_editor.status = Some("Native Settings windows are available on Windows only.".into());
            cx.notify();
            return;
        }
        let Some(source) = self.settings_editor.shell_receipt() else {
            return;
        };
        let source_window = window.window_handle().window_id();
        if source.presentation != settings_editor::SettingsPresentation::Attached
            || !self.settings_editor.open
            || !self.settings_shell_host_current(&source, source_window, cx)
            || !window.is_window_active()
            || current_foreground_identity() != Some(source.native.identity)
        {
            self.settings_editor.status = Some("Settings changed hosts; open the current Settings window before moving it.".into());
            cx.notify();
            return;
        }
        if self.settings_transition_busy(cx) {
            self.settings_editor.status = Some("Wait for Settings operations to finish before moving the window.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            self.settings_editor.status = Some("Settings cannot move while GPUI is closing.".into());
            cx.notify();
            return;
        };
        let Some(source_controls) = self.settings_transfer_controls(cx) else {
            self.settings_editor.status = Some("Settings controls are not ready to move.".into());
            cx.notify();
            return;
        };
        if let Err(error) = self.settings_transfer_preflight_source(&source_controls, cx) {
            self.settings_editor.status = Some(error);
            cx.notify();
            return;
        }
        let focus = self.settings_transfer_focus(&source_controls, window, cx);
        let launcher = window.window_handle();
        let launcher_view = cx.entity().clone();
        let outgoing_focus = window.focused(cx).filter(|_| {
            self.paste_settings_return.is_none() && self.settings_popup_content_owns_focus(window, cx)
        });
        let Some(receipt) = self.settings_host.begin(
            source.clone(),
            Target::Popout,
            source_controls.clone(),
            self.root_visibility.request_revision.load(Ordering::Acquire),
        ) else {
            return;
        };
        if let Some(intent) = &cold_theme {
            let lease = intent.focus_lease.clone();
            let native = source.native;
            let guard = cx.on_blur(&intent.initial_focus, window, move |_, window, _| {
                // Activation of the prepared popup intentionally blurs the source.
                if window.is_window_active() && current_foreground_identity() == Some(native.identity) {
                    lease.store(false, Ordering::Release);
                }
            });
            if let Some(pending) = self.settings_host.transition_mut() {
                pending.cold_theme = Some(intent.clone());
                pending._cold_theme_focus_guard = Some(guard);
            }
        }
        self.set_settings_transfer_controls_readonly(&source_controls, true, cx);
        self.settings_editor.status = Some("Preparing Settings window…".into());
        let Some(mount) = self.settings_editor.mount_identity() else {
            self.abort_settings_transition(&receipt, "Settings mount expired before the window was prepared.".into(), cx);
            return;
        };
        let root = cx.entity().downgrade();
        let restart_admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let theme_geometry = self.settings_editor.showing_theme() || cold_theme.is_some();
        let geometry_key = UtilityToolKey::parse(page_key(theme_geometry)).ok();
        let geometry = geometry_key.and_then(|key| {
            let mut store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        });
        let sequence = self.hash_geometry_sequence.clone();
        let wake = self.hash_wake_signal.clone();
        let dimensions = window.viewport_size();
        let initial_height = settings_initial_height(dimensions.height.as_f32());
        let initial_client = page_factory(theme_geometry, initial_height);
        let title = NATIVE_TITLE.to_owned();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                size(px(initial_client.0), px(initial_client.1)),
                cx,
            )),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            show: false,
            focus: false,
            ..Default::default()
        };
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let open_root = root.clone();
            let open_receipt = receipt.clone();
            let opened = cx.update(|app| {
                gpui_kit::open_window(options, app, move |window, app| {
                    let native = checked_native_window(window).ok().flatten();
                    let candidate_controls = open_root.upgrade().and_then(|root_entity| {
                        root_entity.update(app, |root, cx| {
                            if !root.settings_transition_source_current(
                                &open_receipt,
                                source_window,
                                cx,
                            ) || current_foreground_identity()
                                != Some(open_receipt.source.native.identity)
                            {
                                return None;
                            }
                            root.stage_settings_transfer_controls(window, cx)
                        })
                    }).unwrap_or_default();
                    let native_receipt = native.map(|native| {
                        settings_editor::SettingsShellReceipt::candidate(
                            &open_receipt.source,
                            window.window_handle().window_id(),
                            native,
                            settings_editor::SettingsPresentation::Popout,
                        )
                    });
                    let window_id = window.window_handle().window_id();
                    let close_root = open_root.clone();
                    let close_receipt = native_receipt.clone();
                    window.on_window_should_close(app, move |window, app| {
                        let Some(host_receipt) = close_receipt.as_ref() else { return false; };
                        close_root
                            .update(app, |root, cx| {
                                if root.settings_host.native_host_current(
                                    host_receipt,
                                    window.window_handle().window_id(),
                                ) {
                                    if let Some(request) = root.settings_host.restart_dialog_for(host_receipt) {
                                        root.cancel_settings_restart_dialog(&request, cx);
                                        window.close_dialog(cx);
                                        return false;
                                    }
                                    root.cancel_settings_editor(window, cx, false);
                                    root.settings_should_remove_native_now(window.window_handle().window_id())
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false)
                    });
                    let closed_root = open_root.clone();
                    let closed_receipt = native_receipt.clone();
                    let closed_subscription = app.on_window_closed(move |app, closed| {
                        if closed != window_id { return; }
                        if let Some(host_receipt) = closed_receipt.as_ref() {
                            let _ = closed_root.update(app, |root, cx| {
                                root.settings_native_window_closed(host_receipt, closed, cx);
                            });
                        } else {
                            let _ = closed_root.update(app, |root, _| {
                                root.settings_host.retiring.retain(|item| item.window.window_id() != closed);
                            });
                        }
                    });
                    app.new(|_| SettingsNativeWindow {
                        root: open_root,
                        mount,
                        transition: open_receipt.generation,
                        native,
                        receipt: native_receipt.clone(),
                        candidate_controls,
                        _window_closed_subscription: Some(closed_subscription),
                        _jump_subscriptions: None,
                    })
                })
            });
            let (candidate_window, candidate_view) = match opened {
                Ok(opened) => opened,
                Err(error) => {
                    let _ = root.update(cx, |root, cx| {
                        root.abort_settings_transition(
                            &receipt,
                            format!("Could not create the Settings window: {error}"),
                            cx,
                        );
                    });
                    return;
                }
            };
            let native = cx.update(|app| candidate_view.read(app).native);
            let controls = cx.update(|app| candidate_view.read(app).candidate_controls.clone());
            let Some(native) = native else {
                let _ = root.update(cx, |root, cx| {
                    root.abort_settings_transition(
                        &receipt,
                        "Windows did not provide a valid Settings host handle.".into(),
                        cx,
                    );
                });
                retire_settings_window(&root, candidate_window, None, cx).await;
                return;
            };
            if controls.is_empty() {
                let failure = "Settings could not prepare all destination inputs.";
                let _ = root.update(cx, |root, cx| {
                    root.abort_settings_transition(&receipt, failure.into(), cx)
                });
                retire_settings_window(&root, candidate_window, Some(native), cx).await;
                return;
            }
            let candidate_receipt = settings_editor::SettingsShellReceipt::candidate(
                &receipt.source,
                candidate_window.window_id(),
                native,
                settings_editor::SettingsPresentation::Popout,
            );
            let host = NativeHost {
                window: candidate_window,
                native,
                view: candidate_view.clone(),
                receipt: candidate_receipt.clone(),
                transition: receipt.generation,
                liveness: Arc::new(AtomicBool::new(true)),
                geometry: None,
                factory_height: initial_height,
                theme_geometry,
                prior_settings_geometry: None,
            };
            let prepared = root.update(cx, |root, cx| {
                if !root.settings_transition_source_current(&receipt, source_window, cx)
                    || root.restart_admission.is_fenced()
                {
                    return Err("Settings changed while its native window was being prepared.".to_owned());
                }
                let source_controls = root.settings_transfer_controls(cx)
                    .ok_or_else(|| "Settings input controls closed during preparation.".to_owned())?;
                if root.settings_host.transition().is_none_or(|pending| !same_controls(&pending.source_controls, &source_controls)) {
                    return Err("Settings source inputs changed while preparing the native window.".to_owned());
                }
                let prepared = prepare_input_transfer(source_controls, controls.clone(), cx)?;
                let pending = root.settings_host.transition_mut()
                    .filter(|pending| pending.receipt.matches(&receipt))
                    .ok_or_else(|| "Settings native transition was superseded.".to_owned())?;
                pending.destination_window = Some(candidate_window.window_id());
                pending.destination_native = Some(native);
                pending.destination_controls = Some(controls.clone());
                pending.prepared = Some(prepared);
                pending.candidate = Some(host);
                Ok::<(), String>(())
            }).unwrap_or_else(|_| Err("Launcher closed while preparing the Settings host.".to_owned()));
            if let Err(error) = prepared {
                let _ = root.update(cx, |root, cx| {
                    root.abort_settings_transition(&receipt, error, cx);
                });
                retire_settings_window(&root, candidate_window, Some(native), cx).await;
                return;
            }
            if geometry_key.is_some() && let Some(target) = checked_geometry_target(native) {
                // Showing the HWND directly bypasses GPUI's queued hidden-window bounds.
                let geometry = geometry.or_else(|| {
                    native_window_metrics(target, 1.0).ok().flatten().and_then(|metrics| {
                        utility_host::default_popup_geometry(metrics, initial_client)
                    })
                });
                if let Err(error) = restore_native_window_geometry(
                    target,
                    geometry,
                    (MIN_WIDTH as i32, MIN_HEIGHT as i32),
                    1.0,
                ) {
                    tracing::warn!(%error, "could not restore Settings native geometry");
                }
            }
            let shown = root.update(cx, |root, cx| {
                root.settings_transition_source_current(&receipt, source_window, cx)
                    && current_foreground_identity() == Some(receipt.source.native.identity)
                    && !root.restart_admission.is_fenced()
            }).unwrap_or(false)
                && native_window_is_valid(native)
                && set_native_window_visible(native, true).is_ok();
            let source_native = receipt.source.native;
            let source_still_current = root.update(cx, |root, cx| {
                root.settings_transition_source_current(&receipt, source_window, cx)
                    && root.root_visibility.request_revision.load(Ordering::Acquire)
                        == receipt.source_visibility_revision
                    && current_foreground_identity() == Some(source_native.identity)
                    && !root.restart_admission.is_fenced()
            }).unwrap_or(false);
            let activated = shown && source_still_current && receipt.is_live()
                && !restart_admission.is_fenced()
                && visibility.request_revision.load(Ordering::Acquire) == receipt.source_visibility_revision
                && native_window_is_valid(source_native)
                && current_foreground_identity() == Some(source_native.identity)
                && match activate_native_window(native) {
                    Ok(()) => native_window_is_valid(native)
                        && native_window_is_visible(native).unwrap_or(false)
                        && current_foreground_identity() == Some(native.identity),
                    Err(error) => {
                        tracing::warn!(%error, "could not activate the prepared Settings window");
                        false
                    }
                };
            if !activated {
                tracing::debug!(shown, source_still_current, "prepared Settings window did not acquire foreground");
                let _ = root.update(cx, |root, cx| {
                    root.abort_settings_transition(
                        &receipt,
                        "Settings could not activate its prepared native window; the attached editor is still available.".into(),
                        cx,
                    );
                });
                retire_settings_window(&root, candidate_window, Some(native), cx).await;
                if current_foreground_identity() == Some(receipt.source.native.identity) {
                    let _ = activate_native_window(receipt.source.native);
                }
                return;
            }
            let geometry = geometry_key
                .and_then(|key| {
                    utility_host::ShellGeometry::attach(
                        native,
                        key,
                        candidate_receipt.mount().clone(),
                        sequence,
                        wake,
                    )
                    .map_err(|error| tracing::warn!(%error, "could not observe Settings native geometry"))
                    .ok()
                });
            let committed = update_kit_window_content(launcher, &launcher_view, cx, |root, window, cx| {
                if !root.settings_transition_source_current(&receipt, source_window, cx)
                    || !native_window_is_valid(native)
                    || current_foreground_identity() != Some(native.identity)
                    || !native_window_is_visible(native).unwrap_or(false)
                    || root.restart_admission.is_fenced()
                {
                    return Err("Settings host changed before the native window could commit.".to_owned());
                }
                let result = root.commit_settings_host_transition(
                    &receipt,
                    candidate_window,
                    candidate_window.window_id(),
                    native,
                    controls.clone(),
                    Some(candidate_receipt.clone()),
                    geometry,
                    cx,
                );
                // The outgoing filter or button otherwise remains the inactive
                // launcher's focus target after its Settings subtree unmounts.
                // Change only GPUI's local handle, never the foreground window.
                let blocked = root.paste_settings_return.is_some()
                    || window.has_active_prompt()
                    || !root.gesture_query_destination_available(window, cx)
                    || current_foreground_identity() != Some(native.identity);
                #[cfg(windows)]
                let blocked = blocked || root.root_visibility.has_current_visibility_request();
                if settings_query_parking_allowed(
                    outgoing_focus.as_ref(), window.focused(cx).as_ref(), result.is_ok(), blocked,
                ) {
                    root.query.focus_handle(cx).focus(window, cx);
                }
                result
            }).unwrap_or_else(|_| Err("Launcher closed before Settings could commit its native host.".to_owned()));
            if committed.is_err() {
                let _ = root.update(cx, |root, cx| {
                    root.abort_settings_transition(
                        &receipt,
                        "Settings native transition failed its final host check; the source editor remains available.".into(),
                        cx,
                    );
                });
                retire_settings_window(&root, candidate_window, Some(native), cx).await;
                if current_foreground_identity() == Some(receipt.source.native.identity)
                    && native_window_is_valid(receipt.source.native)
                {
                    let _ = activate_native_window(receipt.source.native);
                }
                return;
            }
            let root_for_focus = root.clone();
            let _ = update_kit_window_content(
                candidate_window,
                &candidate_view,
                cx,
                |_, window, app| {
                    if current_foreground_identity() == Some(native.identity)
                        && native_window_is_valid(native)
                        && let Some(root) = root_for_focus.upgrade()
                    {
                        let _ = root.update(app, |root, cx| {
                            if root.settings_native_host_is_current(
                                mount,
                                receipt.generation,
                                window.window_handle().window_id(),
                                cx,
                            ) && current_foreground_identity() == Some(native.identity)
                            {
                                if let Some(intent) = &cold_theme {
                                    if root.cold_theme_basis_current(intent, cx) {
                                        root.open_settings_theme_section(window, cx);
                                    }
                                } else if let Some(controls) = root.settings_transfer_controls(cx) {
                                    root.focus_settings_transfer_control(&controls, focus, window, cx);
                                }
                            }
                        });
                    }
                },
            );
            let _ = root.update(cx, |root, cx| {
                if root.settings_native_host_is_current(mount, receipt.generation, candidate_window.window_id(), cx) {
                    // A cold Theme request can expire during the transfer. In
                    // that case the committed popup still shows general Settings.
                    root.sync_settings_page_geometry(cx);
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn settings_attached_frame_mode(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.settings_host
            .attached_frame_mode(mount, &self.settings_editor)
    }

    pub(super) fn abort_settings_transition(
        &mut self,
        receipt: &TransitionReceipt,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.settings_host.abort(receipt) else {
            return;
        };
        self.restore_settings_transfer_controls_readonly(&pending.source_controls, cx);
        if let Some(intent) = pending.cold_theme {
            if self.cold_theme_basis_current(&intent, cx)
                && self.settings_editor.shell_receipt().is_some_and(|shell| shell.matches_exact(&intent.receipt)) {
                self.settings_host.theme_fallback = Some(intent);
            }
        }
        if pending.receipt.target == Target::Attached {
            self.floating_workspace.unmount(settings_editor::FLOATING_KEY);
        }
        self.settings_editor.status = Some(message);
        cx.notify();
    }

    pub(super) fn commit_settings_host_transition(
        &mut self,
        receipt: &TransitionReceipt,
        destination_window: AnyWindowHandle,
        destination_id: WindowId,
        destination_native: NativeWindow,
        controls: Vec<InputControl>,
        destination_receipt: Option<settings_editor::SettingsShellReceipt>,
        geometry: Option<utility_host::ShellGeometry>,
        cx: &mut Context<Self>,
    ) -> Result<Option<NativeHost>, String> {
        let Some(pending) = self.settings_host.transition() else {
            return Err("Settings transition was already retired.".into());
        };
        let source_controls_current = self.settings_transfer_controls(cx)
            .is_some_and(|controls| same_controls(&controls, &pending.source_controls));
        if !pending.receipt.matches(receipt)
            || !receipt.is_live()
            || !self.settings_editor.is_current(floating_workspace::MountIdentity {
                generation: receipt.mount.generation(),
                session_epoch: receipt.mount.owner_identity(),
            })
            || self.settings_operations_busy(cx)
            || !source_controls_current
            || !self.settings_transition_source_current(receipt, receipt.source.window, cx)
            || pending.destination_window != Some(destination_id)
            || pending.destination_native != Some(destination_native)
            || pending.destination_controls.as_ref().is_none_or(|staged| !same_controls(staged, &controls))
            || pending.prepared.as_ref().is_none_or(|pairs| {
                pairs.len() != controls.len() || pairs.len() != pending.source_controls.len()
                    || pairs.iter().zip(&pending.source_controls).zip(&controls).any(|((pair, source), destination)| {
                        pair.slot != source.slot || pair.slot != destination.slot
                            || pair.source.entity_id() != source.input.entity_id()
                            || pair.destination.entity_id() != destination.input.entity_id()
                    })
            })
            || self.settings_editor.mount_identity() != Some(floating_workspace::MountIdentity {
                generation: receipt.mount.generation(),
                session_epoch: receipt.mount.owner_identity(),
            })
            || !self.settings_transfer_install_owners_current(&controls, cx)
            || !destination_native_window_current(
                receipt.target,
                destination_native,
                destination_id,
                &self.root_visibility,
                pending.destination_visibility_revision,
            )
        {
            return Err("Settings destination changed before input state could commit.".into());
        }
        let readonly_policy = pending
            .source_controls
            .iter()
            .map(|control| (control.slot, control.readonly))
            .collect::<Vec<_>>();
        match receipt.target {
            Target::Popout => {
                let candidate_receipt = destination_receipt.as_ref().ok_or_else(|| {
                    "Settings popout receipt was not prepared.".to_owned()
                })?;
                if candidate_receipt.window != destination_id
                    || candidate_receipt.native != destination_native
                    || candidate_receipt.presentation != settings_editor::SettingsPresentation::Popout
                    || candidate_receipt.mount().generation() != receipt.mount.generation()
                    || candidate_receipt.mount().owner_identity() != receipt.mount.owner_identity()
                    || !native_window_is_visible(destination_native).unwrap_or(false)
                    || current_foreground_identity() != Some(destination_native.identity)
                    || pending.candidate.as_ref().is_none_or(|candidate| {
                        candidate.window.window_id() != destination_id
                            || candidate.native != destination_native
                            || !candidate.receipt.matches_exact(candidate_receipt)
                    })
                {
                    return Err("Settings popout no longer owns the exact destination window.".into());
                }
            }
            Target::Attached => {
                if self.root_window.is_none_or(|window| window.window_id() != destination_id)
                    || destination_native != self.native_window.ok_or_else(|| "Launcher native window is unavailable.".to_owned())?
                    || !self.floating_workspace.is_mounted(
                        settings_editor::FLOATING_KEY,
                        floating_workspace::MountIdentity {
                            generation: receipt.mount.generation(),
                            session_epoch: receipt.mount.owner_identity(),
                        },
                    )
                    || !pending.destination_visibility_revision.is_some_and(|revision| {
                        json_utility::native_host_current(&self.root_visibility, revision, Some(destination_native), false)
                            && current_foreground_identity() == Some(destination_native.identity)
                    })
                {
                    return Err("Launcher did not positively accept the Settings Dock destination.".into());
                }
            }
        }
        let mut controls = controls;
        if !preserve_readonly_policy(&mut controls, &readonly_policy) {
            return Err("Settings input read-only policy changed before commit.".into());
        }
        let prepared = self.settings_host.transition_mut()
            .filter(|pending| pending.receipt.matches(receipt))
            .and_then(|pending| pending.prepared.take())
            .ok_or_else(|| "Settings input transfer was not fully prepared.".to_owned())?;
        let validated = validate_input_transfer(prepared, cx)?;
        apply_input_transfer(validated, cx)?;
        self.install_settings_transfer_controls(&controls, destination_window, cx)?;

        let pending = self.settings_host.take_pending(receipt)
            .ok_or_else(|| "Settings transition changed after its controls transferred.".to_owned())?;
        let mount = floating_workspace::MountIdentity {
            generation: receipt.mount.generation(),
            session_epoch: receipt.mount.owner_identity(),
        };
        let retired = match receipt.target {
            Target::Popout => {
                let mut candidate = pending.candidate.ok_or_else(|| {
                    "Prepared Settings native window disappeared before commit.".to_owned()
                })?;
                candidate.geometry = geometry;
                #[cfg(windows)]
                self.watch_utility_level(candidate.window, Some(candidate.native), |root, id, native, _| {
                    root.settings_host.native.as_ref().is_some_and(|host|
                        host.native == native && host.current(&host.receipt, id))
                }, cx);
                self.settings_host.install_native(candidate);
                self.floating_workspace.unmount(settings_editor::FLOATING_KEY);
                None
            }
            Target::Attached => {
                self.drain_settings_native_geometry(cx, true);
                let old = self.settings_host.take_native_current(&receipt.source);
                #[cfg(windows)]
                self.queue_window_level(cx);
                self.floating_workspace.mount(settings_editor::FLOATING_KEY, mount);
                old
            }
        };
        self.settings_editor
            .replace_host(destination_id, destination_native, match receipt.target {
                Target::Attached => settings_editor::SettingsPresentation::Attached,
                Target::Popout => settings_editor::SettingsPresentation::Popout,
            })
            .ok_or_else(|| "Settings session closed during native commit.".to_owned())?;
        if receipt.target == Target::Attached {
            self.settings_host.retiring.extend(retired.as_ref().map(|host| {
                RetiringHashWindow {
                    window: host.window,
                    native_window: Some(host.native),
                }
            }));
        }
        receipt.live.store(false, Ordering::Release);
        self.remember_host_presentation(
            self.settings_presentation_key(),
            match receipt.target {
                Target::Attached => RememberedPresentation::Docked,
                Target::Popout => RememberedPresentation::Popout,
            },
            cx,
        );
        self.settings_editor.status = None;
        cx.notify();
        Ok(retired)
    }

    pub(super) fn start_settings_dock(
        &mut self,
        popup_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.settings_editor.shell_receipt() else { return; };
        let popup_id = popup_window.window_handle().window_id();
        if source.presentation != settings_editor::SettingsPresentation::Popout
            || !self.settings_editor.open
            || !self.settings_host.native_host_current(&source, popup_id)
            || !popup_window.is_window_active()
            || popup_window.has_active_dialog(cx)
            || current_foreground_identity() != Some(source.native.identity)
        {
            self.settings_editor.status = Some("Settings host changed; reopen its current window before docking.".into());
            cx.notify();
            return;
        }
        if self.settings_transition_busy(cx) {
            self.settings_editor.status = Some("Wait for Settings operations to finish before docking.".into());
            cx.notify();
            return;
        }
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else {
            self.settings_editor.status = Some("The launcher window is unavailable for docking Settings.".into());
            cx.notify();
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            self.settings_editor.status = Some("Settings cannot change windows while GPUI is closing.".into());
            cx.notify();
            return;
        };
        let Some(source_controls) = self.settings_transfer_controls(cx) else {
            self.settings_editor.status = Some("Settings controls are not ready to dock.".into());
            cx.notify();
            return;
        };
        if let Err(error) = self.settings_transfer_preflight_source(&source_controls, cx) {
            self.settings_editor.status = Some(error);
            cx.notify();
            return;
        }
        let focus = self.settings_transfer_focus(&source_controls, popup_window, cx);
        let source_visibility_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let Some(receipt) = self.settings_host.begin(
            source.clone(),
            Target::Attached,
            source_controls.clone(),
            source_visibility_revision,
        ) else { return; };
        self.set_settings_transfer_controls_readonly(&source_controls, true, cx);
        let mount = floating_workspace::MountIdentity {
            generation: receipt.mount.generation(),
            session_epoch: receipt.mount.owner_identity(),
        };
        self.floating_workspace.mount(settings_editor::FLOATING_KEY, mount);
        self.settings_editor.status = Some("Preparing Settings for the launcher…".into());
        let root = cx.entity().downgrade();
        let root_view = cx.entity().clone();
        let visibility = self.root_visibility.clone();
        let root_window_id = root_window.window_id();
        let source_native = source.native;
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let staged = update_kit_window_content(root_window, &root_view, cx, |root, window, cx| {
                if window.window_handle().window_id() != root_window_id
                    || root.root_window.is_none_or(|handle| handle.window_id() != root_window_id)
                    || root.native_window != Some(root_native)
                    || !root.settings_editor.is_current(mount)
                    || !root.floating_workspace.is_mounted(settings_editor::FLOATING_KEY, mount)
                    || !root.settings_transition_source_current(&receipt, popup_id, cx)
                    || root.restart_admission.is_fenced()
                {
                    return Err("Settings Dock destination changed during preparation.".to_owned());
                }
                let destination_controls = root.stage_settings_transfer_controls(window, cx)
                    .ok_or_else(|| "Could not prepare all launcher-bound Settings inputs.".to_owned())?;
                root.set_settings_transfer_controls_readonly(&destination_controls, true, cx);
                let current_sources = root.settings_transfer_controls(cx)
                    .ok_or_else(|| "Settings source inputs disappeared during Dock.".to_owned())?;
                let expected_sources = root.settings_host.transition()
                    .filter(|pending| pending.receipt.matches(&receipt))
                    .map(|pending| pending.source_controls.clone())
                    .ok_or_else(|| "Settings Dock request was superseded.".to_owned())?;
                if !same_controls(&current_sources, &expected_sources) {
                    return Err("Settings source inputs changed while Dock was being prepared.".to_owned());
                }
                let prepared = prepare_input_transfer(current_sources, destination_controls.clone(), cx)?;
                let pending = root.settings_host.transition_mut()
                    .filter(|pending| pending.receipt.matches(&receipt))
                    .ok_or_else(|| "Settings Dock request was superseded.".to_owned())?;
                pending.destination_window = Some(root_window_id);
                pending.destination_native = Some(root_native);
                pending.destination_controls = Some(destination_controls);
                pending.prepared = Some(prepared);
                Ok::<(), String>(())
            }).unwrap_or_else(|_| Err("The launcher window closed while Settings was preparing to dock.".to_owned()));
            if let Err(error) = staged {
                let _ = root.update(cx, |root, cx| root.abort_settings_transition(&receipt, error, cx));
                return;
            }
            let gesture = hash_dock::Gesture {
                source: source_native,
                foreground_authorized: true,
                visibility_revision: receipt.source_visibility_revision,
            };
            let Some((ack, accepted_revision)) = visibility.request_utility_visible(
                utility_mount::UtilityKind::Settings,
                gesture,
                receipt.mount.clone(),
            ) else {
                let _ = root.update(cx, |root, cx| root.abort_settings_transition(
                    &receipt,
                    "The launcher visibility owner could not accept the Settings Dock request.".into(),
                    cx,
                ));
                return;
            };
            let _ = ack.wait().await;
            let revision = accepted_revision.load(Ordering::Acquire);
            let reveal_current = revision != 0
                && json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                && current_foreground_identity() == Some(root_native.identity)
                && native_window_is_valid(source_native)
                && update_kit_window_content(root_window, &root_view, cx, |root, window, cx| {
                    window.window_handle().window_id() == root_window_id
                        && window.is_window_active()
                        && !window.has_active_dialog(cx)
                        && current_foreground_identity() == Some(root_native.identity)
                        && root.root_window.is_some_and(|handle| handle.window_id() == root_window_id)
                        && root.native_window == Some(root_native)
                        && root.settings_dock_destination_current(&receipt.mount, root_window_id, cx)
                        && root.settings_owner_focus_handle.is_focused(window)
                        && root.floating_workspace.focused_window() == Some(settings_editor::FLOATING_KEY)
                        && root.settings_host.transition_mut()
                            .filter(|pending| pending.receipt.matches(&receipt))
                            .is_some_and(|pending| {
                                pending.destination_visibility_revision = Some(revision);
                                true
                            })
                }).unwrap_or(false);
            if !reveal_current {
                let _ = root.update(cx, |root, cx| root.abort_settings_transition(
                    &receipt,
                    "The launcher did not positively reveal Settings; its native window remains available.".into(),
                    cx,
                ));
                if native_window_is_valid(source_native)
                    && current_foreground_identity() == Some(root_native.identity)
                {
                    let _ = activate_native_window(source_native);
                }
                return;
            }
            let committed = update_kit_window_content(root_window, &root_view, cx, |root, window, cx| {
                if window.window_handle().window_id() != root_window_id
                    || !window.is_window_active()
                    || current_foreground_identity() != Some(root_native.identity)
                    || !json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                    || !root.settings_dock_destination_current(&receipt.mount, root_window_id, cx)
                {
                    return Err("The positive Settings Dock receipt was superseded.".to_owned());
                }
                let controls = root.settings_host.transition()
                    .and_then(|pending| pending.destination_controls.clone())
                    .ok_or_else(|| "Prepared launcher-bound Settings controls disappeared.".to_owned())?;
                let retired = root.commit_settings_host_transition(
                    &receipt,
                    root_window,
                    root_window_id,
                    root_native,
                    controls,
                    None,
                    None,
                    cx,
                )?;
                if root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(root_native), false)
                    && root.floating_workspace.focused_window() == Some(settings_editor::FLOATING_KEY)
                {
                    if let Some(controls) = root.settings_transfer_controls(cx) {
                        root.focus_settings_transfer_control(&controls, focus, window, cx);
                    }
                }
                Ok::<Option<NativeHost>, String>(retired)
            }).unwrap_or_else(|_| Err("The launcher closed before Settings could commit its Dock.".to_owned()));
            let retired = match committed {
                Ok(retired) => retired,
                Err(error) => {
                    let _ = root.update(cx, |root, cx| root.abort_settings_transition(&receipt, error, cx));
                    if native_window_is_valid(source_native)
                        && current_foreground_identity() == Some(root_native.identity)
                    {
                        let _ = activate_native_window(source_native);
                    }
                    return;
                }
            };
            if let Some(old_host) = retired {
                let retiring = RetiringHashWindow {
                    window: old_host.window,
                    native_window: Some(old_host.native),
                };
                if remove_and_wait_for_hash_window(cx, retiring).await {
                    let id = retiring.window.window_id();
                    let _ = root.update(cx, |root, _| root.settings_host.retiring.retain(|item| item.window.window_id() != id));
                }
            }
            let _ = root.update(cx, |_, cx| cx.notify());
        }).detach();
        cx.notify();
    }
    pub(super) fn settings_native_host_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
        transition: u64,
        window: WindowId,
        _cx: &App,
    ) -> bool {
        let Some(receipt) = self.settings_editor.shell_receipt() else { return false; };
        receipt.window == window
            && receipt.presentation == settings_editor::SettingsPresentation::Popout
            && receipt.mount().generation() == mount.generation
            && receipt.mount().owner_identity() == mount.session_epoch
            && self.settings_host.native_host_current(&receipt, window)
            && self.settings_host.native.as_ref().is_some_and(|host| host.transition == transition)
    }

    pub(super) fn settings_native_window_closed(
        &mut self,
        receipt: &settings_editor::SettingsShellReceipt,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        if self.settings_host.paste_focus_return_window == Some(window) {
            self.settings_host.paste_focus_return_window = None;
        }
        self.settings_host.retiring.retain(|retiring| retiring.window.window_id() != window);
        if receipt.window == window && let Some(request) = self.settings_host.restart_dialog_for(receipt) {
            self.cancel_settings_restart_dialog(&request, cx);
        }
        if self.settings_host.restart_owns_close(receipt, window) {
            // Keep ownership available for ordinary loss recovery if teardown fails.
            return;
        }
        let staged_candidate = self.settings_host.transition().is_some_and(|pending| {
            pending.receipt.mount.matches(receipt.mount())
                && pending.candidate.as_ref().is_some_and(|candidate| {
                    candidate.window.window_id() == window
                        && candidate.receipt.matches_exact(receipt)
                })
        });
        if staged_candidate {
            if let Some(transition) = self.settings_host.transition().map(|pending| pending.receipt.clone()) {
                self.abort_settings_transition(
                    &transition,
                    "The prepared Settings window closed before its host change committed.".into(),
                    cx,
                );
            }
            cx.notify();
            return;
        }
        let lost_source_transition = self.settings_host.transition().is_some_and(|pending| {
            pending.receipt.target == Target::Attached
                && pending.receipt.source.matches_exact(receipt)
                && pending.receipt.source.window == window
        });
        if lost_source_transition {
            if let Some(transition) = self.settings_host.transition().map(|pending| pending.receipt.clone()) {
                self.abort_settings_transition(
                    &transition,
                    "The Settings native source closed while Dock was preparing; its editor state remains retained.".into(),
                    cx,
                );
            }
        }
        if self.settings_host.native_host_current(receipt, window) {
            self.drain_settings_native_geometry(cx, true);
            self.settings_host.take_native_current(receipt);
            self.settings_host.clear_cold_popout();
            self.settings_entry_epoch.advance();
            self.settings_focus_intent_epoch = self.settings_focus_intent_epoch.wrapping_add(1);
            if self.settings_editor.open {
                let attached = self.root_window.zip(self.native_window).and_then(|(root, native)| {
                    self.settings_editor.replace_host(
                        root.window_id(),
                        native,
                        settings_editor::SettingsPresentation::Attached,
                    )
                });
                if let Some(attached) = attached {
                    self.floating_workspace.mount_preserving_focus(
                        settings_editor::FLOATING_KEY,
                        floating_workspace::MountIdentity {
                            generation: attached.mount().generation(),
                            session_epoch: attached.mount().owner_identity(),
                        },
                    );
                    self.settings_host.begin_lost_native_recovery(receipt.clone(), attached);
                    self.settings_editor.status = Some(
                        "The Settings window closed unexpectedly. Its retained draft is being restored in the launcher.".into(),
                    );
                } else {
                    self.settings_editor.status = Some(
                        "The Settings window closed unexpectedly. Its draft remains retained; the launcher window is unavailable for recovery.".into(),
                    );
                }
            }
        }
        cx.notify();
    }

    pub(super) fn recover_lost_settings_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(recovery) = self.settings_host.lost_native_recovery().cloned() else { return; };
        let attached_mount = floating_workspace::MountIdentity {
            generation: recovery.attached.mount().generation(),
            session_epoch: recovery.attached.mount().owner_identity(),
        };
        if !self.settings_editor.is_current(attached_mount)
            || !self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(&recovery.attached))
            || self.root_window.is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || self.native_window != Some(recovery.attached.native)
            || self.settings_operations_busy(cx)
        {
            return;
        }
        let Some(source_controls) = self.settings_transfer_controls(cx) else { return; };
        let Some(mut destination_controls) = self.stage_settings_transfer_controls(window, cx) else { return; };
        let readonly = source_controls
            .iter()
            .map(|control| (control.slot, control.readonly))
            .collect::<Vec<_>>();
        if !preserve_readonly_policy(&mut destination_controls, &readonly)
            || !self.settings_transfer_install_owners_current(&destination_controls, cx)
        {
            self.settings_editor.status = Some("Could not restore the Settings input inventory after its native window closed.".into());
            cx.notify();
            return;
        }
        self.set_settings_transfer_controls_readonly(&destination_controls, true, cx);
        let moved = prepare_input_transfer(source_controls.clone(), destination_controls.clone(), cx)
            .and_then(|prepared| validate_input_transfer(prepared, cx))
            .and_then(|validated| apply_input_transfer(validated, cx));
        let fallback_message = moved.as_ref().err().map(|error| {
            format!("The Settings draft text was restored, but caret, selection, scroll, and undo history could not be moved ({error}).")
        });
        if let Err(error) = self.install_settings_transfer_controls(
            &destination_controls,
            window.window_handle(),
            cx,
        ) {
            if moved.is_ok() {
                let rollback = prepare_input_transfer(destination_controls.clone(), source_controls.clone(), cx)
                    .and_then(|prepared| validate_input_transfer(prepared, cx))
                    .and_then(|validated| apply_input_transfer(validated, cx));
                self.restore_settings_transfer_controls_readonly(&source_controls, cx);
                if let Err(rollback_error) = rollback {
                    self.settings_editor.status = Some(format!(
                        "Settings control installation and history rollback failed ({error}; {rollback_error}). The text draft remains retained."
                    ));
                    cx.notify();
                    return;
                }
            }
            self.settings_editor.status = Some(format!("Could not install launcher-bound Settings controls: {error}"));
            cx.notify();
            return;
        }
        let finished = self.settings_host.finish_lost_native_recovery(&recovery.lost, &recovery.attached);
        if finished {
            self.settings_editor.status = fallback_message.or_else(|| Some("Settings draft and editor state were restored in the launcher.".into()));
            cx.notify();
        }
    }

    pub(super) fn settings_dock_destination_current(
        &self,
        mount: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.settings_host.utility_destination_current(
            mount,
            window,
            self.root_window.map(|handle| handle.window_id()),
            self.native_window,
        ) && self.settings_host.transition().is_some_and(|pending| {
            self.settings_transfer_controls(cx).is_some_and(|current| same_controls(&current, &pending.source_controls))
        }) && self.settings_editor.mount_identity().is_some_and(|identity| {
            self.floating_workspace
                .is_mounted(settings_editor::FLOATING_KEY, identity)
                && !self.settings_mount_suspended_by_dashboard(identity, cx)
        })
    }

    /// An already-open popup keeps its HWND across page changes. Retire the old
    /// observer before moving it so the programmatic resize cannot become a
    /// user preference on either page.
    pub(super) fn sync_settings_page_geometry(&mut self, cx: &mut Context<Self>) {
        let theme = self.settings_editor.showing_theme();
        let Some(host) = self.settings_host.native_reset_host() else { return; };
        if host.theme_geometry == theme { return; }
        let receipt = host.receipt.clone();
        let native = host.native;
        let Some(target) = checked_geometry_target(native) else { return; };
        let Ok(key) = UtilityToolKey::parse(page_key(theme)) else { return; };
        // SetWindowPos can dispatch WM_DPICHANGED. Do not hold an App or
        // RootWindow borrow during the checked native move.
        cx.spawn(async move |root, cx| {
            let Some((client, saved)) = root.update(cx, |root, cx| {
                let host = root.settings_host.native_reset_host()?;
                if !host.current(&receipt, receipt.window) || host.theme_geometry == theme
                    || root.settings_editor.showing_theme() != theme || root.restart_admission.is_fenced()
                { return None; }
                let client = page_factory(theme, host.factory_height);
                let previous = host.prior_settings_geometry;
                root.drain_settings_native_geometry(cx, true);
                let mut store = root.utility_size_store.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                store.track_key(key);
                let saved = if theme { store.effective_native_geometry(key) }
                    else { previous.or_else(|| store.effective_native_geometry(key)) };
                Some((client, saved))
            }).ok().flatten() else { return; };
            let metrics = native_window_metrics(target, 1.0).ok().flatten();
            let prior = metrics.and_then(|metrics| utility_host::default_popup_geometry(metrics, (
                metrics.client_width as f32 / metrics.scale_factor,
                metrics.client_height as f32 / metrics.scale_factor,
            )));
            let geometry = saved.or_else(|| metrics.and_then(|metrics| utility_host::default_popup_geometry(metrics, client)));
            if let Err(error) = restore_native_window_geometry(
                target, geometry, (MIN_WIDTH as i32, MIN_HEIGHT as i32), 1.0,
            ) {
                tracing::warn!(%error, "could not resize Settings for the current page");
            }
            let _ = root.update(cx, |root, cx| {
                let Some(host) = root.settings_host.native_host_mut() else { return; };
                if !host.current(&receipt, receipt.window) { return; }
                host.theme_geometry = theme;
                host.prior_settings_geometry = if theme { prior } else { None };
                host.geometry = utility_host::ShellGeometry::attach(
                    native, key, receipt.mount().clone(), root.hash_geometry_sequence.clone(),
                    root.hash_wake_signal.clone(),
                ).map_err(|error| tracing::warn!(%error, "could not observe Settings page geometry")).ok();
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn drain_settings_native_geometry(
        &mut self,
        cx: &mut Context<Self>,
        detach: bool,
    ) {
        let (receipt, native, client, theme, sample, pending_reset) = {
            let Some(host) = self.settings_host.native_host_mut() else { return; };
            let receipt = host.receipt.clone();
            let sample = host.geometry.as_ref().and_then(utility_host::ShellGeometry::take);
            let pending_reset = if detach { None } else {
                host.geometry.as_mut().and_then(utility_host::ShellGeometry::take_ready_reset)
            };
            if detach {
                drop(host.geometry.take());
            }
            (receipt, host.native, host.factory_size(), host.theme_geometry, sample, pending_reset)
        };
        let Ok(key) = UtilityToolKey::parse(page_key(theme)) else { return; };
        if let Some((sample, factory)) = sample {
            let mut store = self.utility_size_store.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                utility_host::reset_factory_outer_size(native, client)
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            let result = store.observe_native_geometry(key, sample, factory);
            drop(store);
            match result {
                Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
                Err(error) => {
                    tracing::warn!(%error, "could not save Settings native geometry");
                    if self.settings_editor.open && self.settings_editor.shell_receipt().is_some_and(|current| current.matches_exact(&receipt)) {
                        self.settings_editor.status = Some(format!("Could not save Settings window geometry: {error}"));
                    }
                }
                _ => {}
            }
        }
        if let Some(revision) = pending_reset {
            self.schedule_dedicated_native_reset(utility_host::DedicatedResetHost::Settings, revision, cx);
        }
    }

    pub(super) fn settings_transfer_controls(&self, cx: &App) -> Option<Vec<InputControl>> {
        let mut controls = Vec::with_capacity(fixed_slots().len());
        controls.push(
            self.settings_navigation
                .as_ref()?
                .read(cx)
                .native_transfer_control(cx),
        );
        controls.extend(
            self.settings_search
                .as_ref()?
                .read(cx)
                .native_transfer_controls(cx),
        );
        controls.extend(
            self.settings_actions
                .as_ref()?
                .read(cx)
                .native_transfer_controls(cx),
        );
        controls.push(
            self.settings_hotkey
                .as_ref()?
                .read(cx)
                .native_transfer_control(cx),
        );
        controls.push(
            self.settings_screenshot
                .as_ref()?
                .read(cx)
                .native_transfer_control(cx),
        );
        controls.extend(
            self.settings_color_picker
                .as_ref()?
                .read(cx)
                .native_transfer_controls(cx),
        );
        controls.extend(self.settings_virtual_desktop.as_ref()?.read(cx).transfer_controls(cx));
    controls.extend(self.settings_network.as_ref()?.read(cx).transfer_controls(cx));
        controls.extend(self.settings_theme.as_ref()?.read(cx).transfer_controls(cx));
        controls.extend(self.settings_dashboard.as_ref()?.read(cx).native_transfer_controls(cx));
        controls.push(self.settings_stopwatch.as_ref()?.read(cx).native_transfer_control(cx));
        controls.extend(self.settings_file_search.as_ref()?.read(cx).transfer_controls(cx));
        Some(controls)
    }

    pub(super) fn stage_settings_transfer_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<InputControl>> {
        let mut controls = Vec::with_capacity(fixed_slots().len());
        let navigation = self.settings_navigation.clone()?;
        controls.push(navigation.update(cx, |view, cx| {
            view.stage_native_transfer_control(window, cx)
        }));
        let search = self.settings_search.clone()?;
        controls.extend(search.update(cx, |view, cx| {
            view.stage_native_transfer_controls(window, cx)
        }));
        let actions = self.settings_actions.clone()?;
        controls.extend(actions.update(cx, |view, cx| {
            view.stage_native_transfer_controls(window, cx)
        }));
        let hotkey = self.settings_hotkey.clone()?;
        controls.push(hotkey.update(cx, |view, cx| {
            view.stage_native_transfer_control(window, cx)
        }));
        let screenshot = self.settings_screenshot.clone()?;
        controls.push(screenshot.update(cx, |view, cx| {
            view.stage_native_transfer_control(window, cx)
        }));
        let color_picker = self.settings_color_picker.clone()?;
        controls.extend(color_picker.update(cx, |view, cx| {
            view.stage_native_transfer_controls(window, cx)
        }));
        controls.extend(self.settings_virtual_desktop.clone()?.update(cx, |view, cx| view.stage_controls(window, cx)));
        controls.extend(self.settings_network.clone()?.update(cx, |view, cx| view.stage_controls(window, cx)));
        controls.extend(self.settings_theme.clone()?.update(cx, |view, cx| view.stage_controls(window, cx)));
        controls.extend(self.settings_dashboard.clone()?.update(cx, |view, cx| view.stage_native_transfer_controls(window, cx)));
        controls.push(self.settings_stopwatch.clone()?.update(cx, |view, cx| view.stage_native_transfer_control(window, cx)));
        controls.extend(self.settings_file_search.clone()?.update(cx, |view, cx| view.stage_controls(window, cx)));
        Some(controls)
    }

    pub(super) fn set_settings_transfer_controls_readonly(
        &self,
        controls: &[InputControl],
        readonly: bool,
        cx: &mut Context<Self>,
    ) {
        for control in controls {
            control
                .input
                .update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
    }

    pub(super) fn restore_settings_transfer_controls_readonly(
        &self,
        controls: &[InputControl],
        cx: &mut Context<Self>,
    ) {
        for control in controls {
            control.input.update(cx, |input, cx| {
                input.set_readonly(control.readonly, cx)
            });
        }
    }

    pub(super) fn settings_transfer_focus(
        &self,
        controls: &[InputControl],
        window: &Window,
        cx: &App,
    ) -> InputSlot {
        controls
            .iter()
            .find(|control| control.input.focus_handle(cx).is_focused(window))
            .map(|control| control.slot)
            .unwrap_or(InputSlot::Navigation)
    }

    pub(super) fn focus_settings_transfer_control(
        &self,
        controls: &[InputControl],
        slot: InputSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.settings_editor.showing_theme() && !matches!(slot, InputSlot::ThemeHex | InputSlot::ThemeName) {
            let Some(theme) = self.settings_theme.as_ref() else { return false; };
            let focus = theme.read(cx).editor_focus();
            focus.focus(window, cx);
            return focus.is_focused(window);
        }
        let Some(control) = controls.iter().find(|control| control.slot == slot) else {
            return false;
        };
        control.input.focus_handle(cx).focus(window, cx);
        control.input.focus_handle(cx).is_focused(window)
    }

    fn settings_transfer_preflight_source(
        &self,
        controls: &[InputControl],
        cx: &App,
    ) -> Result<(), String> {
        if !self.settings_transfer_install_owners_current(controls, cx) {
            return Err("Settings editor controls changed before the host transition.".into());
        }
        for control in controls {
            let state = control.input.read(cx);
            let _ = state
                .preflight_transfer_to(&state)
                .map_err(settings_input_transfer_error)?;
        }
        Ok(())
    }

    pub(super) fn settings_dashboard_action_available(&self, cx: &App) -> bool {
        !self.settings_transition_busy(cx) && !self.restart_admission.is_fenced()
    }

    pub(super) fn settings_transition_busy(&self, cx: &App) -> bool {
        self.settings_host.transition_pending()
            || self.settings_host.recovery_pending()
            || self.settings_host.restart_request.as_ref().is_some_and(|(_, approved)| !approved)
            || self.settings_operations_busy(cx)
    }

    fn settings_operations_busy(&self, cx: &App) -> bool {
        self.settings_footer.busy()
            || self.settings_search.as_ref().is_none_or(|view| view.read(cx).busy())
            || self.settings_actions.as_ref().is_none_or(|view| view.read(cx).busy())
            || self.settings_hotkey.as_ref().is_none_or(|view| view.read(cx).busy())
            || self.settings_omni.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_screenshot.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_color_picker.as_ref().is_some_and(|view| view.read(cx).busy())
            || [&self.settings_virtual_desktop, &self.settings_network].into_iter().any(|v| v.as_ref().is_some_and(|v| v.read(cx).busy()))
            || self.settings_calculator.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_stopwatch.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_diff.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_dashboard.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_history.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_mkmacro.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_browser_tabs.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_shell.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_theme.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_radial.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_file_search.as_ref().is_some_and(|view| view.read(cx).busy())
    }

    pub(super) fn install_settings_transfer_controls(
        &mut self,
        controls: &[InputControl],
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.settings_transfer_install_owners_current(controls, cx) {
            return Err("The Settings native input inventory changed before commit.".into());
        }
        let navigation = controls[0].input.clone();
        let search = std::array::from_fn(|index| controls[index + 1].input.clone());
        let (actions, remaining) = controls[AFTER_SEARCH..FILE_SEARCH_START].split_at(5);
        let actions = std::array::from_fn(|index| actions[index].input.clone());
        let hotkey = remaining[0].input.clone();
        let screenshot = remaining[1].input.clone();
        let color_picker_controls = &remaining[2..6];
        let dashboard = &remaining[14..16];
        let stopwatch = remaining[16].input.clone();
        let stopwatch_owner = self.settings_stopwatch.clone().ok_or_else(|| "Stopwatch Settings closed before input commit.".to_owned())?;
        let file_search_owner = self.settings_file_search.clone().ok_or_else(|| "File Search Settings closed before input commit.".to_owned())?;
        let navigation_owner = self.settings_navigation.clone().ok_or_else(|| "Settings navigation closed before input commit.".to_owned())?;
        let search_owner = self.settings_search.clone().ok_or_else(|| "Search settings closed before input commit.".to_owned())?;
        let actions_owner = self.settings_actions.clone().ok_or_else(|| "Actions settings closed before input commit.".to_owned())?;
        let hotkey_owner = self.settings_hotkey.clone().ok_or_else(|| "Launcher hotkey settings closed before input commit.".to_owned())?;
        let screenshot_owner = self.settings_screenshot.clone().ok_or_else(|| "Screenshot Settings closed before input commit.".to_owned())?;
        let dashboard_owner = self.settings_dashboard.clone().ok_or_else(|| "Dashboard Settings closed before input commit.".to_owned())?;
        let color_picker_owner = self.settings_color_picker.clone().ok_or_else(|| "Color Picker Settings closed before input commit.".to_owned())?;
        navigation_owner.update(cx, |view, cx| view.install_native_transfer_control(navigation, cx));
        search_owner.update(cx, |view, cx| view.install_native_transfer_controls(search, cx));
        actions_owner.update(cx, |view, cx| view.install_native_transfer_controls(actions, window, cx));
        hotkey_owner.update(cx, |view, cx| view.install_native_transfer_control(hotkey, window, cx));
        screenshot_owner.update(cx, |view, cx| view.install_native_transfer_control(screenshot, cx));
        color_picker_owner.update(cx, |view, _| view.install_native_transfer_controls(color_picker_controls))?;
        self.settings_virtual_desktop.clone().ok_or_else(|| "Virtual Desktop Settings closed before input commit.".to_owned())?.update(cx, |view, cx| view.install_controls(&remaining[6..11], cx));
        self.settings_network.clone().ok_or_else(|| "Network Settings closed before input commit.".to_owned())?.update(cx, |view, cx| view.install_controls(&remaining[11..12], cx));
        self.settings_theme.clone().ok_or_else(|| "Theme Settings closed before input commit.".to_owned())?
            .update(cx, |view, cx| view.install_controls(&remaining[12..14], cx));
        dashboard_owner.update(cx, |view, cx| view.install_native_transfer_controls(dashboard, cx));
        stopwatch_owner.update(cx, |view, cx| view.install_native_transfer_control(stopwatch, window, cx));
        file_search_owner.update(cx, |view, cx| view.install_controls(&controls[FILE_SEARCH_START..], cx));
        self.restore_settings_transfer_controls_readonly(controls, cx);
        Ok(())
    }

    fn settings_transfer_install_owners_current(&self, controls: &[InputControl], cx: &App) -> bool {
        let slots = controls.iter().map(|control| control.slot).collect::<Vec<_>>();
        input_slot_contract_matches(&slots, &slots)
            && self.settings_navigation.is_some()
            && self.settings_search.is_some()
            && self.settings_actions.is_some()
            && self.settings_hotkey.is_some()
            && self.settings_screenshot.is_some()
            && self.settings_color_picker.is_some()
            && self.settings_virtual_desktop.is_some() && self.settings_network.is_some()
            && self.settings_theme.is_some()
            && self.settings_dashboard.is_some()
            && self.settings_stopwatch.is_some()
            && self.settings_file_search.as_ref().is_some_and(|section| section.read(cx).manifest_matches(&slots[FILE_SEARCH_START..]))
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn settings_query_parking_requires_committed_owned_transfer_and_no_blocker() {
        use super::settings_query_parking_allowed as park;
        let filter = Some(&1);
        let popout_button = Some(&2);
        for outgoing in [filter, popout_button] {
            assert!(park(outgoing, outgoing, true, false));
            assert!(park(outgoing, None, true, false));
            assert!(!park(outgoing, Some(&3), true, false));
            assert!(!park(outgoing, outgoing, false, false));
            assert!(!park(outgoing, outgoing, true, true));
        }
        assert!(!park(None, filter, true, false));
        assert!(!park::<u8>(None, None, true, false));
    }

    #[::core::prelude::v1::test]
    fn theme_host_geometry_separates_native_sizes_and_preference_keys() {
        use super::{page_factory, page_key, UtilityToolKey};
        assert_eq!(page_factory(false, 460.0), (640.0, 460.0));
        assert_eq!(page_factory(true, 460.0), (980.0, 700.0));
        let general = UtilityToolKey::parse(page_key(false)).unwrap();
        let theme = UtilityToolKey::parse(page_key(true)).unwrap();
        assert_eq!(general.as_str(), "settings");
        assert_eq!(theme.as_str(), "theme-settings");
    }

    #[::core::prelude::v1::test]
    fn theme_host_geometry_keeps_both_attached_preferences_across_dock_and_return() {
        use super::{floating_workspace, settings_editor, PreferredWindowSize, State, THEME_ATTACHED};
        let mut host = State::default();
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let key = settings_editor::FLOATING_KEY;
        let mount = floating_workspace::MountIdentity { generation: 1, session_epoch: 1 };
        workspace.mount(key, mount);
        let general = PreferredWindowSize { width: 680.0, height: 510.0 };
        let manual = PreferredWindowSize { width: 901.0, height: 659.0 };
        host.sync_attached_size(true, &mut workspace);
        assert_eq!(workspace.preferred_size(key, general), THEME_ATTACHED);
        workspace.set_preferred_size(key, manual);
        workspace.unmount(key);
        workspace.mount(key, mount);
        host.sync_attached_size(true, &mut workspace);
        assert_eq!(workspace.preferred_size(key, general), manual);
        host.sync_attached_size(false, &mut workspace);
        assert!(!workspace.has_explicit_size(key));
        workspace.set_preferred_size(key, general);
        host.sync_attached_size(true, &mut workspace);
        assert_eq!(workspace.preferred_size(key, THEME_ATTACHED), manual);
        host.sync_attached_size(false, &mut workspace);
        assert_eq!(workspace.preferred_size(key, THEME_ATTACHED), general);
    }

    #[::core::prelude::v1::test]
    fn native_settings_factory_height_uses_the_source_viewport_bounds() {
        use super::{settings_initial_height, DEFAULT_WIDTH, MIN_HEIGHT};
        assert_eq!(settings_initial_height(500.0), MIN_HEIGHT);
        assert_eq!(settings_initial_height(1200.0), 600.0);
        assert_eq!(settings_initial_height(2400.0), 720.0);
        assert_eq!(DEFAULT_WIDTH, 640.0);
    }

    use super::{
        DeferredMenuEntryDecision, State, Target, deferred_menu_entry_decision,
        fixed_slots, input_slot_contract_matches, InputSlot, settings_file_search,
    };
    use crate::gpui_frontend::{
        ForegroundIdentity, NativeWindow, WindowId,
        settings_editor::{SettingsEditorState, SettingsPresentation, SettingsShellReceipt},
    };

    #[test]
    fn cold_theme_transfer_waits_for_blockers_and_retires_stale_intents() {
        use super::{cold_start, ColdStart};
        assert_eq!(cold_start(true, true), ColdStart::Wait);
        assert_eq!(cold_start(true, false), ColdStart::Transfer);
        assert_eq!(cold_start(false, true), ColdStart::Retire);
        assert_eq!(cold_start(false, false), ColdStart::Retire);
    }

    #[test]
    fn cold_theme_epoch_receipt_rejects_each_superseding_intent() {
        use super::{cold_theme_epochs_current, ThemeEpochs};
        let current = ThemeEpochs { entry: 1, focus: 2, search: Some(3), results: 4, visibility: 5 };
        assert!(cold_theme_epochs_current(current, current, true));
        assert!(!cold_theme_epochs_current(current, current, false));
        for stale in [ThemeEpochs { entry: 8, ..current }, ThemeEpochs { focus: 8, ..current },
            ThemeEpochs { search: Some(8), ..current }, ThemeEpochs { results: 8, ..current },
            ThemeEpochs { visibility: 8, ..current }] {
            assert!(!cold_theme_epochs_current(current, stale, true));
        }
    }

    #[test]
    fn cold_theme_requires_exact_provider_row_and_index() {
        use super::{Action, LauncherSearchResult, LauncherResultOrigin, ColdDestination, cold_theme_row_current};
        let action = Action { label: "Theme Settings".into(), desc: "Settings".into(), action: "theme:dialog".into(), args: None };
        let destination = ColdDestination::Theme { index: 0, action: action.clone() };
        let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("settings".into()), display_label: None, hide_description: false };
        assert!(cold_theme_row_current(&destination, std::slice::from_ref(&row)));
        assert!(!cold_theme_row_current(&destination, &[]));
        let mut changed = row.clone();
        changed.action.label.push('!');
        assert!(!cold_theme_row_current(&destination, std::slice::from_ref(&changed)));
        let mut wrong_provider = row.clone();
        wrong_provider.origin = LauncherResultOrigin::Provider("other".into());
        assert!(!cold_theme_row_current(&destination, std::slice::from_ref(&wrong_provider)));
        assert!(!cold_theme_row_current(&destination, &[wrong_provider, row]));
        assert!(cold_theme_row_current(&ColdDestination::General, &[]));
    }

    #[test]
    fn settings_transfer_inventory_includes_ordered_file_search_controls() {
        let slots = fixed_slots();
        assert_eq!(slots.len(), 47);
        for index in 0..16 {
            assert_eq!(slots[index + 1], InputSlot::Search(index as u8));
        }
        assert_eq!(&slots[17..24], &[InputSlot::ActionsDuration, InputSlot::ActionsTimerRate,
            InputSlot::ClipboardTemplateFilter, InputSlot::ClipboardPipelineFilter, InputSlot::ClipboardManagementSort,
            InputSlot::LauncherHotkey, InputSlot::ScreenshotDirectory]);
        assert_eq!(&slots[24..28], &(0..4).map(InputSlot::ColorPickerChannel).collect::<Vec<_>>());
        assert_eq!(&slots[28..34], &(0..6).map(InputSlot::VirtualNetwork).collect::<Vec<_>>());
        assert_eq!(&slots[34..36], &[InputSlot::ThemeHex, InputSlot::ThemeName]);
        assert_eq!(&slots[36..38], &[InputSlot::DashboardPath, InputSlot::DashboardLocation]);
        assert_eq!(slots[38], InputSlot::StopwatchRefresh);
        assert_eq!(&slots[39..], &settings_file_search::INPUTS.map(InputSlot::FileSearch));
        let mut missing_stopwatch = slots.to_vec();
        missing_stopwatch.remove(38);
        assert!(!input_slot_contract_matches(&missing_stopwatch, &missing_stopwatch));
        assert!(input_slot_contract_matches(&slots, &slots));

        let mut wrong_order = slots;
        wrong_order.swap(0, 1);
        assert!(!input_slot_contract_matches(&slots, &wrong_order));
        assert!(!input_slot_contract_matches(&slots[..10], &slots));
    }

    #[test]
    fn clipboard_modify_management_transfer_rejects_swapped_or_missing_editors() {
        let slots = fixed_slots();
        for field in [InputSlot::ClipboardTemplateFilter, InputSlot::ClipboardPipelineFilter,
            InputSlot::ClipboardManagementSort]
        {
            let index = slots.iter().position(|slot| *slot == field).unwrap();
            let mut incomplete = slots.to_vec();
            incomplete.remove(index);
            assert!(!input_slot_contract_matches(&incomplete, &incomplete));
            let mut reordered = slots;
            reordered.swap(index, index + 1);
            assert!(!input_slot_contract_matches(&slots, &reordered));
            assert!(!input_slot_contract_matches(&reordered, &reordered));
        }
    }

    #[test]
    fn settings_transfer_rejects_missing_stale_duplicate_or_reordered_file_search_rows() {
        use settings_file_search::Control::*;
        use InputSlot::FileSearchRow as Row;
        let mut captured = fixed_slots().to_vec();
        captured.extend([Row(Roots, 1), Row(Roots, 3), Row(Exclusions, 1),
            Row(EditorArgs, 4), Row(TerminalArgs, 2)]);
        assert!(input_slot_contract_matches(&captured, &captured));
        assert!(!input_slot_contract_matches(&captured, &captured[..captured.len() - 1]));
        let mut changed = captured.clone();
        *changed.last_mut().unwrap() = Row(TerminalArgs, 3);
        assert!(!input_slot_contract_matches(&captured, &changed));
        let first = fixed_slots().len();
        changed = captured.clone();
        changed.swap(first, first + 1);
        assert!(!input_slot_contract_matches(&captured, &changed));
        assert!(!input_slot_contract_matches(&changed, &changed));
        changed[first] = changed[first + 1];
        assert!(!input_slot_contract_matches(&changed, &changed));
        changed[first] = Row(Ripgrep, 1);
        assert!(!input_slot_contract_matches(&changed, &changed));
    }

    #[test]
    fn deferred_native_menu_entry_waits_for_dismissal_and_rejects_stale_intents() {
        assert_eq!(
            deferred_menu_entry_decision(true, true, false, true, false, false),
            DeferredMenuEntryDecision::WaitForDismissal,
        );
        assert_eq!(
            deferred_menu_entry_decision(true, false, false, true, false, false),
            DeferredMenuEntryDecision::WaitForDismissal,
        );
        assert_eq!(
            deferred_menu_entry_decision(false, false, false, false, false, true),
            DeferredMenuEntryDecision::Reject,
        );
        assert_eq!(
            deferred_menu_entry_decision(true, false, true, false, false, true),
            DeferredMenuEntryDecision::Reject,
        );
        assert_eq!(
            deferred_menu_entry_decision(true, false, false, false, true, true),
            DeferredMenuEntryDecision::Reject,
        );
        assert_eq!(
            deferred_menu_entry_decision(true, false, false, false, false, true),
            DeferredMenuEntryDecision::Route,
        );
        assert_eq!(
            deferred_menu_entry_decision(true, false, false, false, false, false),
            DeferredMenuEntryDecision::Reject,
        );
    }

    #[test]
    fn stale_host_transition_cannot_abort_a_newer_attempt() {
        let mut editor = SettingsEditorState::default();
        editor.attach(
            WindowId::from(31),
            NativeWindow {
                identity: ForegroundIdentity {
                    hwnd: 32,
                    process_id: 33,
                    thread_id: 34,
                },
            },
        );
        let source = editor.shell_receipt().expect("attached source receipt");
        let mut state = State::default();
        let first = state
            .begin(source.clone(), Target::Popout, Vec::new(), 7)
            .expect("first Pop Out attempt");
        assert!(state.pending_matches(&first));
        assert!(state.abort(&first).is_some());
        assert!(!first.is_live());

        let second = state
            .begin(source, Target::Popout, Vec::new(), 8)
            .expect("replacement Pop Out attempt");
        assert_ne!(first.generation, second.generation);
        assert!(state.abort(&first).is_none());
        assert!(state.pending_matches(&second));
    }

    #[test]
    fn settings_restart_approval_and_cancellation_require_exact_current_request() {
        let mut editor = SettingsEditorState::default();
        editor.attach(
            WindowId::from(41),
            NativeWindow {
                identity: ForegroundIdentity { hwnd: 42, process_id: 43, thread_id: 44 },
            },
        );
        let shell = editor.shell_receipt().expect("attached receipt");
        let mut state = State::default();
        let cancelled = state.begin_restart_request(shell.clone());
        assert!(state.restart_dialog_for(&shell).is_some());
        assert!(state.take_restart_request(&cancelled, false));
        let fresh = state.begin_restart_request(shell.clone());
        assert!(!state.take_restart_request(&cancelled, false));
        let wrong_host = super::SettingsRestartRequest {
            serial: fresh.serial,
            shell: SettingsShellReceipt::candidate(&shell, WindowId::from(44), shell.native(), SettingsPresentation::Popout),
        };
        assert!(!state.take_restart_request(&wrong_host, false));
        state.approve_restart_request(&wrong_host);
        assert!(state.restart_request_current(&fresh, false));
        state.approve_restart_request(&fresh);
        assert!(state.restart_dialog_for(&shell).is_none());
        assert!(!state.take_restart_request(&fresh, false));
        assert!(state.take_restart_request(&fresh, true));
        assert!(!state.take_restart_request(&fresh, true));
        let old_worker = state.begin_restart_request(shell.clone());
        state.approve_restart_request(&old_worker);
        let newer = state.begin_restart_request(shell);
        state.approve_restart_request(&newer);
        assert!(!state.take_restart_request(&old_worker, true));
        assert!(state.take_restart_request(&newer, true));
    }

    #[test]
    fn restart_close_authority_requires_the_admitted_shell_and_window() {
        let mut editor = SettingsEditorState::default();
        editor.attach(
            WindowId::from(41),
            NativeWindow {
                identity: ForegroundIdentity { hwnd: 42, process_id: 43, thread_id: 44 },
            },
        );
        let attached = editor.shell_receipt().expect("attached receipt");
        let admitted = SettingsShellReceipt::candidate(
            &attached, WindowId::from(45), attached.native(), SettingsPresentation::Popout,
        );
        let unrelated = SettingsShellReceipt::candidate(
            &admitted, WindowId::from(46), admitted.native(), SettingsPresentation::Popout,
        );
        let replacement = SettingsShellReceipt::candidate(
            &admitted,
            admitted.window,
            NativeWindow {
                identity: ForegroundIdentity { hwnd: 51, process_id: 43, thread_id: 44 },
            },
            SettingsPresentation::Popout,
        );
        let mut state = State::default();
        assert!(!state.restart_owns_close(&admitted, admitted.window));
        state.accept_restart_retirement(admitted.clone());
        assert!(state.restart_owns_close(&admitted, admitted.window));
        assert!(!state.restart_owns_close(&admitted, unrelated.window));
        assert!(!state.restart_owns_close(&unrelated, unrelated.window));
        assert!(!state.restart_owns_close(&replacement, admitted.window));
        assert!(state.release_restart_retirement(|_| true).is_none());
        assert!(!state.restart_owns_close(&admitted, admitted.window));
        state.accept_restart_retirement(admitted.clone());
        let lost = state.release_restart_retirement(|native| {
            assert!(native == admitted.native());
            false
        }).expect("lost admitted receipt for ordinary recovery");
        assert!(lost.matches_exact(&admitted));
        assert!(!state.restart_owns_close(&lost, lost.window));
    }

    #[test]
    fn lost_popup_recovery_requires_the_exact_lost_and_attached_receipts() {
        let mut editor = SettingsEditorState::default();
        editor.attach(
            WindowId::from(41),
            NativeWindow {
                identity: ForegroundIdentity {
                    hwnd: 42,
                    process_id: 43,
                    thread_id: 44,
                },
            },
        );
        let lost = editor
            .replace_host(
                WindowId::from(45),
                NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: 46,
                        process_id: 47,
                        thread_id: 48,
                    },
                },
                SettingsPresentation::Popout,
            )
            .expect("popup receipt");
        let recovered = editor
            .replace_host(
                WindowId::from(41),
                NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: 42,
                        process_id: 43,
                        thread_id: 44,
                    },
                },
                SettingsPresentation::Attached,
            )
            .expect("recovered attached receipt");
        let mut state = State::default();
        state.begin_lost_native_recovery(lost.clone(), recovered.clone());
        let stale_lost = crate::gpui_frontend::settings_editor::SettingsShellReceipt::candidate(
            &lost,
            WindowId::from(49),
            lost.native(),
            SettingsPresentation::Popout,
        );
        let stale_attached = crate::gpui_frontend::settings_editor::SettingsShellReceipt::candidate(
            &recovered,
            WindowId::from(50),
            recovered.native(),
            SettingsPresentation::Attached,
        );

        assert!(!state.finish_lost_native_recovery(&stale_lost, &recovered));
        assert!(state.recovery_pending());
        assert!(!state.finish_lost_native_recovery(&lost, &stale_attached));
        assert!(state.recovery_pending());
        assert!(state.finish_lost_native_recovery(&lost, &recovered));
        assert!(!state.recovery_pending());
    }
}
