use super::*;
use multi_launcher::hotkey::launcher_invocation::{
    exclusive_owners,
    playback_shortcuts::{PlaybackPreparation, PlaybackShortcut, PlaybackShortcutBridge, PlaybackShortcutNotice, PlaybackShortcutScope, PreparationTransition},
};
use multi_launcher::paste_sequence::admission::{PasteFocus, PhysicalPasteAdmission, PhysicalPasteNotice, physical_paste_bridge};
use multi_launcher::paste_sequence::explicit_playback::{
    ExplicitPlayback, ExplicitPlaybackReady, ExplicitPlaybackSnapshot, ExplicitPlaybackStatus,
    ExplicitRunReceipt, ExplicitStart,
};
use std::{cell::RefCell, num::NonZeroUsize, rc::Rc, time::Instant};
#[cfg(windows)]
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{PlaybackShortcutInstallation, RunEditFence};

pub(in crate::gpui_frontend) struct Playback {
    engine: Rc<RefCell<ExplicitPlayback>>,
    snapshot: ExplicitPlaybackSnapshot,
    receipt: Option<ExplicitRunReceipt>,
    generation: u64,
    busy: bool,
    retired: bool,
    queued: EffectQueue,
    shortcut_next_queued: bool,
    preparation: Option<PendingPreparation>,
    preparation_id: u64,
    starting_preparation: Option<StartingPreparation>,
    pending_cancel: Option<ExplicitRunReceipt>,
    route_edit_run: Option<u64>,
    wake: Option<Task<()>>,
    error: Option<&'static str>,
    acknowledged_escape: bool,
}

impl Playback {
    pub(super) fn cancellation_help(&self) -> &'static str {
        let started = matches!(self.snapshot.status, ExplicitPlaybackStatus::Running
            | ExplicitPlaybackStatus::AwaitAdvance | ExplicitPlaybackStatus::AwaitTarget | ExplicitPlaybackStatus::AwaitPaste);
        cancellation_help(started, self.acknowledged_escape)
    }

    pub(in crate::gpui_frontend) fn new(escape_cancel_enabled: bool) -> Self {
        let engine = ExplicitPlayback::default();
        Self {
            snapshot: engine.snapshot(),
            engine: Rc::new(RefCell::new(engine)),
            receipt: None,
            generation: 0,
            busy: false,
            retired: false,
            queued: EffectQueue::default(),
            shortcut_next_queued: false,
            preparation: None,
            preparation_id: 0,
            starting_preparation: None,
            pending_cancel: None,
            route_edit_run: None,
            wake: None,
            error: None,
            acknowledged_escape: escape_cancel_enabled,
        }
    }

    fn escape_preference(&self) -> bool { self.acknowledged_escape }

    fn adopt_escape_preference(&mut self, enabled: bool) {
        self.acknowledged_escape = enabled;
        if !self.retired && let Some(receipt) = &self.receipt {
            receipt.update_escape(enabled);
        }
    }

    pub(in crate::gpui_frontend) fn retire(&mut self, invocation: &invocation::Owner) {
        self.retired = true;
        self.queued.revoke();
        self.shortcut_next_queued = false;
        self.preparation = None;
        self.starting_preparation = None;
        self.route_edit_run = None;
        invocation.publish_playback_scope(None);
        self.wake.take();
        if let Some(receipt) = self.receipt.take() {
            receipt.revoke_input();
            if let Ok(mut engine) = self.engine.try_borrow_mut() {
                engine.cancel(&receipt, Instant::now());
            }
        }
    }

    pub(in crate::gpui_frontend) fn busy(&self) -> bool {
        self.busy
    }

    fn blocks_membership_change(&self) -> bool {
        self.retired || self.busy || self.snapshot.pending || self.queued.0.is_some()
            || self.shortcut_next_queued || self.preparation.is_some()
            || self.starting_preparation.is_some() || self.pending_cancel.is_some()
            || self.route_edit_run.is_some()
    }

    fn can_start(&self) -> bool {
        !self.retired && !self.busy && !self.snapshot.pending
    }

    fn can_start_with(&self, owner: &invocation::Owner) -> bool {
        self.can_start() && !owner.playback_edit_blocked()
    }

    fn can_control(&self, control: Control) -> bool {
        !self.retired && self.receipt.is_some() && match control {
            Control::Next => self.route_edit_run.is_none() && !self.busy && !self.snapshot.pinned_next
                && self.snapshot.status == ExplicitPlaybackStatus::AwaitAdvance,
            Control::Cancel => self.pending_cancel.is_none()
                && matches!(self.snapshot.status, ExplicitPlaybackStatus::Running
                    | ExplicitPlaybackStatus::AwaitAdvance | ExplicitPlaybackStatus::AwaitTarget
                    | ExplicitPlaybackStatus::AwaitPaste),
            Control::Tick => self.route_edit_run.is_none() && !self.busy && self.snapshot.pending,
            Control::Physical => !self.busy && self.snapshot.status == ExplicitPlaybackStatus::AwaitPaste,
        }
    }

    fn shortcut_scope(&self) -> Option<PlaybackShortcutScope> {
        if self.route_edit_run.is_some() || !self.can_control(Control::Cancel) {
            return None;
        }
        let run = self.receipt.as_ref()?.shortcut_run()?;
        Some(PlaybackShortcutScope::Run { run, advance: self.shortcut_advance() })
    }

    fn shortcut_advance(&self) -> Option<u64> {
        if self.snapshot.status != ExplicitPlaybackStatus::AwaitAdvance
            || (self.busy && !self.shortcut_next_queued && !self.snapshot.pinned_next)
        {
            return None;
        }
        // Manual playback advances monotonically within one controller run.
        // A pinned modifier wait retains the same step until settlement.
        let (step, _) = self.snapshot.step?;
        u64::try_from(step).ok()
    }

    pub(super) fn blocks_editor_cancel(&self) -> bool {
        self.busy && !self.can_control(Control::Cancel)
    }

    #[cfg(windows)]
    fn manual_rebind_interval(&self) -> Option<u64> {
        if self.retired || self.busy || !self.snapshot.pending || self.route_edit_run.is_some()
            || self.queued.0.is_some() || self.shortcut_next_queued
            || self.preparation.is_some() || self.starting_preparation.is_some()
            || self.pending_cancel.is_some() || self.snapshot.pinned_next || self.snapshot.pinned_start
        {
            return None;
        }
        // AwaitAdvance only occurs in Manual mode. At this phase the sole
        // unpinned wake is the effect-free timing gate for the next step.
        self.shortcut_advance()
    }
}

fn cancellation_help(started: bool, escape_enabled: bool) -> &'static str {
    if started && escape_enabled {
        "End early with Esc, configured Cancel, or Cancel Run."
    } else if started {
        "End early with configured Cancel or Cancel Run."
    } else {
        "Cancel Run or configured Cancel ends early. Optional Esc cancellation is in Playback Settings."
    }
}

#[cfg(windows)]
pub(in crate::gpui_frontend) struct SettingsPlaybackEdit {
    pub(in crate::gpui_frontend) lease: invocation::PlaybackRouteEdit,
    pub(in crate::gpui_frontend) paused_run: Option<(ExplicitRunReceipt, PlaybackShortcutInstallation)>,
}

pub(in crate::gpui_frontend) struct PasteMembershipEdit {
    #[cfg(windows)]
    edit: SettingsPlaybackEdit,
    #[cfg(windows)]
    work: PasteMembershipWork,
}

pub(in crate::gpui_frontend) type PasteMembershipPublication = (
    Option<multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutInstallation>,
    Option<multi_launcher::paste_sequence::SavedSequenceCatalog>,
);

#[cfg(windows)]
#[derive(Clone)]
pub(in crate::gpui_frontend) struct PasteMembershipWork {
    owner: Arc<invocation::Owner>,
    profile: multi_launcher::platform::app_data::AppDataRoot,
    admission: Arc<RestartAdmission>,
    previous: PlaybackShortcutInstallation,
}

#[cfg(windows)]
impl PasteMembershipEdit {
    pub(in crate::gpui_frontend) fn work(&self) -> PasteMembershipWork { self.work.clone() }
}

#[cfg(windows)]
impl PasteMembershipWork {
    pub(in crate::gpui_frontend) fn save(
        &self, path: &str, baseline: &multi_launcher::settings::PluginMembershipSnapshot,
        request: multi_launcher::settings::PluginMembershipRequest,
        token: &multi_launcher::settings::SettingsBooleanSaveToken, current: &dyn Fn() -> bool,
    ) -> (Result<multi_launcher::settings::PluginMembershipAcknowledgement, multi_launcher::settings::PluginMembershipError>,
        PasteMembershipPublication) {
        let load = || SequenceStore::new(self.profile.path().join(PASTE_SEQUENCES_FILE))
            .load().map(|snapshot| snapshot.saved_sequence_catalog());
        let catalog = if request.enabled {
            match load() {
                Ok(catalog) => Some(catalog),
                Err(error) => return (Err(multi_launcher::settings::PluginMembershipError::Store(error.to_string())),
                    (Some(self.previous.clone()), None)),
            }
        } else { None };
        let (result, installation) = invocation_reconfigure::save_paste_membership(
            &self.owner, &self.profile, path, baseline, request, &self.previous, token, &self.admission, current);
        if result.is_ok() && let Some(expected) = &catalog
            && !load().is_ok_and(|observed| observed == *expected)
        {
            return (Err(multi_launcher::settings::PluginMembershipError::CommittedUnverified(
                "The saved sequence catalog changed during membership installation.".into())), (None, None));
        }
        (result, (installation, catalog))
    }
}

#[derive(Clone)]
struct PendingPreparation {
    token: Arc<()>,
    scope: PlaybackPreparation,
    host: AnyWindowHandle,
    native: NativeWindow,
    owner: PreparationOwner,
}

struct StartingPreparation {
    token: Arc<()>,
    cancelled: bool,
}

#[derive(Clone)]
enum PreparationOwner {
    Named,
    Editor { entity: EntityId, mount: utility_mount::MountReceipt },
}

impl PendingPreparation {
    fn matches_host(&self, window: &Window) -> bool {
        window.window_handle() == self.host && native_window_is_valid(self.native)
    }
}

fn verify_saved_start_target(
    admitted: bool,
    original: NativeWindow,
    prompt_host: Option<NativeWindow>,
    mut foreground: impl FnMut() -> Option<ForegroundIdentity>,
    handback: impl FnOnce(NativeWindow) -> bool,
) -> bool {
    if !admitted { return false; }
    if let Some(host) = prompt_host
        && (foreground() != Some(host.identity) || !handback(original))
    {
        return false;
    }
    foreground() == Some(original.identity)
}

#[derive(Default)]
struct EffectQueue(Option<Arc<()>>);

impl EffectQueue {
    fn reserve(&mut self) -> Arc<()> {
        let lease = Arc::new(());
        self.0 = Some(lease.clone());
        lease
    }

    fn claim(&mut self, lease: &Arc<()>) -> bool {
        if self.0.as_ref().is_some_and(|current| Arc::ptr_eq(current, lease)) {
            self.0.take();
            true
        } else {
            false
        }
    }

    fn revoke(&mut self) -> bool {
        self.0.take().is_some()
    }
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Next,
    Cancel,
    Tick,
    Physical,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct HideRequest {
    pub(in crate::gpui_frontend) revision: u64,
    pub(in crate::gpui_frontend) was_visible: bool,
    pub(in crate::gpui_frontend) root: NativeWindow,
    pub(in crate::gpui_frontend) source: NativeWindow,
    pub(in crate::gpui_frontend) popup: Option<NativeWindow>,
    receipt: ExplicitRunReceipt,
    authority: HideAuthority,
}

#[derive(Clone)]
enum HideAuthority {
    Editor { identity: Arc<()>, current: EntityId, mount: utility_mount::MountReceipt, host: WindowId },
    Named(Arc<()>),
}

#[derive(Clone)]
enum StartAuthority {
    Editor {
        identity: Arc<()>, editor: WeakEntity<PasteSequencesView>, current: EntityId,
        mount: utility_mount::MountReceipt, host: WindowId,
        autostart: Option<(preview::PrepareIntent, AnyWindowHandle)>,
        preparation: Option<Arc<()>>,
    },
    Named(named_run::Host),
}

impl StartAuthority {
    fn preparation_token(&self) -> Option<Arc<()>> {
        match self {
            Self::Editor { preparation, .. } => preparation.clone(),
            Self::Named(host) => Some(host.token()),
        }
    }
}

impl HideRequest {
    pub(in crate::gpui_frontend) fn edge_current(
        &self, revision: u64, visible: bool, newer_pending: bool,
    ) -> bool {
        hide_edge_current(self.revision, self.was_visible, revision, visible, newer_pending)
            && match &self.authority {
                HideAuthority::Editor { mount, .. } => mount.is_current(),
                HideAuthority::Named(_) => true,
            }
    }

    pub(in crate::gpui_frontend) fn foreground_current(&self) -> bool {
        native_window_is_valid(self.root)
            && native_window_is_valid(self.source)
            && current_foreground_identity() == Some(self.source.identity)
    }
}

fn hide_edge_current(
    requested: u64, was_visible: bool, current: u64, visible: bool, superseded: bool,
) -> bool {
    requested == current && was_visible == visible && !superseded
}

fn supported(mode: PlaybackMode) -> bool {
    !matches!(mode, PlaybackMode::PasteToAdvance) || cfg!(windows)
}

pub(super) fn same_ready(preview: &preview::DraftPreview, expected: &Arc<()>) -> bool {
    matches!(preview, preview::DraftPreview::Ready { identity, .. } if Arc::ptr_eq(identity, expected))
}

impl PasteSequencesView {
    pub(super) fn register_editor_preparation(&mut self, token: Arc<()>, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(native) = self.native.filter(|native| native_window_is_valid(*native)) else { return true; };
        let entity = cx.entity_id();
        let mount = self.receipt();
        let host = window.window_handle();
        if self.root.update(cx, |root, _| {
            root.register_preparation(token.clone(), host, native, PreparationOwner::Editor { entity, mount }, None)
        }).unwrap_or(false) {
            self.preparation = Some(token);
            true
        } else {
            false
        }
    }

    pub(super) fn defer_retire_preparation(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.preparation.take() {
            let root = self.root.clone();
            cx.defer(move |app| { let _ = root.update(app, |root, _| root.retire_preparation(&token)); });
        }
    }

    pub(super) fn finish_editor_preparation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(token) = self.preparation.clone() else { return false; };
        let cancelled = self.root.update(cx, |root, _| root.finish_preparation(&token))
            .is_ok_and(|outcome| outcome == PreparationTransition::Cancelled);
        if cancelled {
            self.cancel_editor_preparation(&token, window, cx);
        } else {
            self.preparation = None;
        }
        cancelled
    }

    pub(super) fn preparation_was_cancelled(&mut self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.root.update(cx, |root, _| root.preparation_cancelled(token)).unwrap_or(false) {
            self.cancel_editor_preparation(token, window, cx);
            true
        } else {
            false
        }
    }

    fn cancel_editor_preparation(&mut self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.preparation.as_ref().is_some_and(|current| Arc::ptr_eq(current, token)) {
            return false;
        }
        self.preparation = None;
        if self.prompt.as_ref().is_some_and(|prompt| Arc::ptr_eq(&prompt.token, token)) {
            self.dismiss_prompt(window, cx);
        }
        self.preview.clear();
        self.status = Some("Preparation cancelled.".into());
        cx.notify();
        true
    }

    pub(super) fn playback_generation(&self, cx: &App) -> Option<u64> {
        self.root.upgrade().map(|root| root.read(cx).paste_playback.generation)
    }

    pub(super) fn ready_run_generation(&self, cx: &App) -> Option<u64> {
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        (root.native_window.is_some() && !root.restart_admission.is_fenced() && !root.named_preparation_active()
            && root.can_start_named_paste()).then_some(root.paste_playback.generation)
    }

    pub(super) fn playback_controls(&self, cx: &App) -> (bool, bool, bool, bool, String) {
        let Some(root) = self.root.upgrade() else {
            return (false, false, false, false, self.preview.run_status().into());
        };
        let state = root.read(cx);
        let runtime = &state.paste_playback;
        if self.preview.was_cancelled() && runtime.can_start() {
            return (false, false, false, false, self.preview.run_status().into());
        }
        let ready = match &self.preview {
            preview::DraftPreview::Ready { content, .. } => content.playback.as_ref(),
            _ => None,
        };
        let can_start = state.native_window.is_some() && state.can_start_named_paste()
            && ready.is_some_and(|run| supported(run.mode()));
        let status = match runtime.snapshot.status {
            ExplicitPlaybackStatus::Idle => self.preview.run_status().into(),
            ExplicitPlaybackStatus::Completed | ExplicitPlaybackStatus::Cancelled
                | ExplicitPlaybackStatus::Failed(_) if ready.is_some() && !runtime.snapshot.pending =>
                self.preview.run_status().into(),
            ExplicitPlaybackStatus::Running => "Run status: Running".into(),
            ExplicitPlaybackStatus::AwaitAdvance => "Run status: Waiting for Next".into(),
            ExplicitPlaybackStatus::AwaitPaste => "Run status: Press Ctrl+V in the destination, then release V".into(),
            ExplicitPlaybackStatus::AwaitTarget => "Run status: Waiting for an eligible foreground application".into(),
            ExplicitPlaybackStatus::Cancelled => "Run status: Cancelled".into(),
            ExplicitPlaybackStatus::Completed => "Run status: Completed".into(),
            ExplicitPlaybackStatus::Failed(error) => format!("Run status: {error}"),
        };
        let mut status: String = status;
        if ready.is_some_and(|run| run.mode() == PlaybackMode::PasteToAdvance) && !runtime.snapshot.pending {
            status.push_str(" · ");
            if let Some(reason) = physical_paste_bridge().route_availability().reason() {
                status.push_str(&reason);
            } else {
                status.push_str("Press Ctrl+V once per step and release V between steps");
            }
        }
        if let Some((step, count)) = runtime.snapshot.step {
            status.push_str(&format!(" · Step {step} of {count}"));
        }
        if let Some(error) = runtime.error {
            status.push_str(&format!(" · {error}"));
        }
        (
            can_start,
            runtime.can_control(Control::Next),
            runtime.can_control(Control::Cancel),
            ready.is_some() && runtime.can_start(),
            status,
        )
    }

    pub(super) fn cancel_ready_playback(
        &mut self,
        identity: &Arc<()>,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft_blocked() || self.suspended
            || self.editor_host != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_dialog(cx)
            || !self.owns_focus(window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let host = self.host.window_id();
        let native = if self.popout {
            state.paste_sequences_popup.as_ref()
                .filter(|popup| popup.window.window_id() == host && popup.native == self.native)
                .and_then(|popup| popup.native)
        } else {
            state.native_window.filter(|_| {
                state.root_window.is_some_and(|root| root.window_id() == host)
                    && state.floating_workspace.mounted_identity(FLOATING_KEY)
                        .is_some_and(|mount| self.floating_mount_is_current(mount))
            })
        };
        if !state.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
            || state.paste_playback.generation != generation
            || !state.paste_playback.can_start()
            || !native.is_some_and(|native| native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity))
        {
            return;
        }
        self.reconcile_preview(cx);
        if self.preview.cancel_ready(identity) {
            self.defer_retire_preparation(cx);
            self.clear_autostart_retry();
            cx.notify();
        }
    }

    pub(super) fn start_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_playback(None, window, cx);
    }

    pub(super) fn request_playback(
        &mut self, intent: Option<preview::PrepareIntent>, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.draft_blocked() || intent.is_some() && !self.owns_focus(window, cx) {
            return false;
        }
        self.reconcile_preview(cx);
        let mount = self.receipt();
        let Some(source) = self.native.filter(|source| native_window_is_valid(*source)
            && current_foreground_identity() == Some(source.identity)) else { return false; };
        let preview::DraftPreview::Ready { content, identity, .. } = &mut self.preview else { return false; };
        if !content.playback.as_ref().is_some_and(|run| supported(run.mode())) {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let host = window.window_handle();
        let autostart = intent.map(|intent| (intent, host));
        let editor = cx.weak_entity();
        let current = cx.entity().entity_id();
        let preparation = intent.and(self.preparation.clone());
        let ready = content.playback.take().expect("checked Ready token");
        if let Some(ready) = root.update(cx, |root, cx| {
            root.start_explicit_paste(ready, StartAuthority::Editor { identity: identity.clone(), editor, current, mount, host: host.window_id(), autostart, preparation }, source, cx)
        }) {
            content.playback = Some(ready);
            false
        } else {
            if intent.is_none() { self.clear_autostart_retry(); }
            true
        }
    }

    pub(super) fn control_playback(&self, control: Control, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        let source = if matches!(control, Control::Next) {
            let Some(source) = self.native.filter(|source| native_window_is_valid(*source)
                && current_foreground_identity() == Some(source.identity)) else { return; };
            Some((source, self.receipt(), self.host.window_id()))
        } else {
            None
        };
        let current = cx.entity().entity_id();
        root.update(cx, |root, cx| {
            if root.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == current) {
                root.control_explicit_paste(control, source, cx);
            }
        });
    }
}

impl RootWindow {
    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn reserve_paste_membership_edit(
        &mut self, cx: &mut Context<Self>,
    ) -> Result<PasteMembershipEdit, String> {
        let editor_blocked = self.paste_sequences.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            let saved = view.draft.source.id.and_then(|id| view.snapshot.as_ref()
                .and_then(|snapshot| snapshot.sequence(id))).map(SequenceDraft::from_sequence)
                .unwrap_or_else(|| SequenceDraft::new("New sequence", vec![]));
            view.open || view.suspended || view.rehosting || view.busy() || view.transfer.is_some()
                || view.preparation.is_some() || view.picker.is_some() || view.prompt.is_some()
                || view.remove_confirmation.is_some() || view.preview.preparing()
                || view.draft.compose(cx).map_or(true, |draft| draft != saved)
        });
        if editor_blocked || self.paste_sequences_popup.is_some() || !self.paste_sequences_retiring.is_empty()
            || self.named_paste.as_ref().is_some_and(named_run::NamedRun::blocks_membership_change)
            || self.paste_playback.blocks_membership_change()
            || self.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).busy())
            || !self.can_start_named_paste()
        {
            return Err("Close Paste Sequences and wait for its operations before changing membership.".into());
        }
        let (_, previous) = self.invocation.playback_installation()
            .ok_or_else(|| "The playback shortcut observer is unavailable.".to_owned())?;
        let lease = self.invocation.reserve_playback_edit()
            .ok_or_else(|| "The playback shortcut owner is busy.".to_owned())?;
        let work = PasteMembershipWork {
            owner: self.invocation.clone(), profile: self.app_data_root.clone(),
            admission: self.restart_admission.clone(), previous,
        };
        Ok(PasteMembershipEdit { edit: SettingsPlaybackEdit { lease, paused_run: None }, work })
    }

    #[cfg(not(windows))]
    pub(in crate::gpui_frontend) fn reserve_paste_membership_edit(
        &mut self, _cx: &mut Context<Self>,
    ) -> Result<PasteMembershipEdit, String> {
        Err("The playback shortcut observer is unavailable.".into())
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn finish_paste_membership_edit(
        &mut self, mut edit: PasteMembershipEdit, installation: Option<&PlaybackShortcutInstallation>,
        cx: &mut Context<Self>,
    ) -> bool {
        if installation.is_none() { edit.edit.lease.mark_uncertain(); }
        let adopted = self.finish_paste_settings_edit(edit.edit, installation, cx) && installation.is_some();
        if !adopted { physical_paste_bridge().begin_source_publication(); }
        adopted
    }

    fn register_preparation(&mut self, token: Arc<()>, host: AnyWindowHandle, native: NativeWindow, owner: PreparationOwner, origin: Option<PasteFocus>) -> bool {
        if self.paste_playback.preparation.is_some() {
            return false;
        }
        let Some(id) = self.paste_playback.preparation_id.checked_add(1) else { return false; };
        self.paste_playback.preparation_id = id;
        let scope = PlaybackPreparation {
            id,
            focus: origin.unwrap_or(PasteFocus {
                hwnd: native.identity.hwnd as isize,
                process_id: native.identity.process_id,
                thread_id: native.identity.thread_id,
            }),
        };
        self.paste_playback.preparation = Some(PendingPreparation { token, scope, host, native, owner });
        self.sync_playback_shortcut_scope();
        true
    }

    pub(super) fn register_named_preparation(&mut self, token: Arc<()>, host: AnyWindowHandle, native: NativeWindow) -> bool {
        self.register_preparation(token, host, native, PreparationOwner::Named, None)
    }

    pub(super) fn register_cold_preparation(&mut self, token: Arc<()>, host: AnyWindowHandle, native: NativeWindow, origin: PasteFocus) -> bool {
        self.register_preparation(token, host, native, PreparationOwner::Named, Some(origin))
    }

    pub(super) fn move_named_preparation(&mut self, token: &Arc<()>, host: AnyWindowHandle, native: NativeWindow) -> bool {
        let Some(current) = self.paste_playback.preparation.as_ref().filter(|p| Arc::ptr_eq(&p.token, token)) else { return true; };
        let next = PlaybackPreparation {
            id: current.scope.id,
            focus: PasteFocus { hwnd: native.identity.hwnd as isize, process_id: native.identity.process_id, thread_id: native.identity.thread_id },
        };
        let result = self.invocation.playback_observer().map(|(bridge, generation)|
            bridge.transition_preparation(generation, current.scope, Some(next)));
        if result == Some(PreparationTransition::Cancelled) {
            self.retire_preparation(token);
            return false;
        }
        if let Some(current) = &mut self.paste_playback.preparation {
            current.scope = next;
            current.host = host;
            current.native = native;
        }
        self.sync_playback_shortcut_scope();
        true
    }

    pub(super) fn retire_preparation(&mut self, token: &Arc<()>) {
        self.finish_preparation(token);
    }

    fn clear_preparation(&mut self, token: &Arc<()>) {
        if self.paste_playback.preparation.as_ref().is_some_and(|p| Arc::ptr_eq(&p.token, token)) {
            self.paste_playback.preparation = None;
            self.sync_playback_shortcut_scope();
        }
    }

    fn record_cancelled_preparation(&mut self, token: &Arc<()>) {
        if let Some(starting) = self.paste_playback.starting_preparation.as_mut()
            .filter(|starting| Arc::ptr_eq(&starting.token, token))
        {
            starting.cancelled = true;
        }
    }

    pub(super) fn preparation_cancelled(&mut self, token: &Arc<()>) -> bool {
        let Some(current) = self.paste_playback.preparation.as_ref().filter(|p| Arc::ptr_eq(&p.token, token)) else { return false; };
        let cancelled = self.invocation.playback_observer().is_some_and(|(bridge, generation)|
            bridge.transition_preparation(generation, current.scope, Some(current.scope)) == PreparationTransition::Cancelled);
        if cancelled {
            self.record_cancelled_preparation(token);
            self.clear_preparation(token);
        }
        cancelled
    }

    pub(super) fn finish_preparation(&mut self, token: &Arc<()>) -> PreparationTransition {
        let Some(current) = self.paste_playback.preparation.as_ref().filter(|p| Arc::ptr_eq(&p.token, token)) else {
            if self.paste_playback.starting_preparation.as_ref().is_some_and(|starting|
                starting.cancelled && Arc::ptr_eq(&starting.token, token))
            {
                return PreparationTransition::Cancelled;
            }
            return PreparationTransition::Stale;
        };
        let cancelled = self.invocation.playback_observer().is_some_and(|(bridge, generation)|
            bridge.transition_preparation(generation, current.scope, None) == PreparationTransition::Cancelled);
        self.clear_preparation(token);
        if cancelled {
            self.record_cancelled_preparation(token);
            PreparationTransition::Cancelled
        } else {
            PreparationTransition::Advanced
        }
    }

    pub(in crate::gpui_frontend) fn preparation_cancel_window(&self, scope: PlaybackPreparation) -> Option<AnyWindowHandle> {
        self.paste_playback.preparation.as_ref().filter(|p| p.scope == scope).map(|p| p.host)
    }

    pub(in crate::gpui_frontend) fn dispatch_preparation_cancel(
        &mut self, notice: PlaybackShortcutNotice, bridge: &PlaybackShortcutBridge, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let PlaybackShortcutScope::Preparation(scope) = notice.scope else { return false; };
        if !self.playback_shortcut_owner_current() || notice.shortcut != PlaybackShortcut::Cancel
            || !bridge.is_current(notice) || notice.focus != scope.focus
        {
            return false;
        }
        let Some(preparation) = self.paste_playback.preparation.clone().filter(|p| p.scope == scope && p.matches_host(window)) else { return false; };
        let cancelled = match &preparation.owner {
            PreparationOwner::Named => self.cancel_named_preparation(&preparation.token, window, cx),
            PreparationOwner::Editor { entity, mount } => self.paste_sequences.as_ref().filter(|view| view.entity_id() == *entity).is_some_and(|view| {
                view.update(cx, |view, cx| {
                    view.live(mount, window) && view.native == Some(preparation.native)
                        && view.cancel_editor_preparation(&preparation.token, window, cx)
                })
            }),
        };
        if cancelled {
            self.record_cancelled_preparation(&preparation.token);
            self.retire_preparation(&preparation.token);
        }
        cancelled
    }

    pub(in crate::gpui_frontend) fn paste_escape_preference(&self) -> bool {
        self.paste_playback.escape_preference()
    }

    pub(in crate::gpui_frontend) fn apply_paste_escape_preference(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.paste_playback.adopt_escape_preference(enabled);
        self.refresh_explicit_paste(cx);
    }

    pub(in crate::gpui_frontend) fn paste_hide_current(&self, request: &HideRequest, cx: &App) -> bool {
        if self.native_window != Some(request.root)
            || self.restart_admission.is_fenced()
            || self.paste_playback.retired
            || self.paste_playback.receipt.as_ref() != Some(&request.receipt)
            || !request.receipt.input_lease_current()
            || !self.paste_playback.can_control(Control::Cancel)
        {
            return false;
        }
        let HideAuthority::Editor { current, host, mount, identity } = &request.authority else {
            return matches!(&request.authority, HideAuthority::Named(token) if self.named_hide_current(token, request.source, cx));
        };
        if self.paste_sequences_popup.as_ref().and_then(|popup| popup.native) != request.popup { return false; }
        self.paste_sequences.as_ref().is_some_and(|editor| {
            let view = editor.read(cx);
            editor.entity_id() == *current
                && view.mounted(*host, request.popup.is_some())
                && view.mount.matches(mount)
                && view.native == Some(request.source)
                && !view.rehosting
                && !view.draft_blocked()
                && same_ready(&view.preview, identity)
        })
    }

    pub(in crate::gpui_frontend) fn settle_paste_hide(
        &mut self, request: &HideRequest, cx: &mut Context<Self>,
    ) -> bool {
        if !self.paste_hide_current(request, cx) {
            return false;
        }
        if matches!(&request.authority, HideAuthority::Named(_)) { return true; }
        let Some(editor) = self.paste_sequences.clone() else { return false; };
        editor.update(cx, |view, cx| {
            view.open = false;
            view.suspended = true;
            cx.notify();
        });
        cx.notify();
        true
    }

    pub(in crate::gpui_frontend) fn playback_shortcut_owner_current(&self) -> bool {
        !self.restart_admission.is_fenced()
            && !self.invocation.playback_edit_blocked()
            && !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == PROVIDER)
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains(PROVIDER))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), PROVIDER)
    }

    pub(in crate::gpui_frontend) fn sync_playback_shortcut_scope(&self) {
        let scope = if self.playback_shortcut_owner_current() {
            self.paste_playback.shortcut_scope().or_else(|| {
                self.paste_playback.preparation.as_ref().map(|p| PlaybackShortcutScope::Preparation(p.scope))
            }).or_else(|| self.can_admit_saved_start().then_some(PlaybackShortcutScope::Idle))
        } else {
            if let Some(named) = &self.named_paste { named.revoke_cold(); }
            None
        };
        self.invocation.publish_playback_scope(scope);
    }

    fn refresh_explicit_paste(&self, cx: &mut Context<Self>) {
        self.sync_playback_shortcut_scope();
        if let Some(view) = &self.paste_sequences {
            // The caller can already hold the editor entity during admission.
            let view = view.clone();
            cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
        }
        cx.notify();
    }

    pub(super) fn can_start_named_paste(&self) -> bool {
        self.paste_playback.can_start_with(&self.invocation)
    }

    pub(super) fn can_admit_saved_start(&self) -> bool {
        self.playback_shortcut_owner_current() && self.can_start_named_paste()
            && !self.named_preparation_active() && self.paste_playback.preparation.is_none()
            && self.native_window.is_some_and(native_window_is_valid)
            && self.invocation.installed_saved_starts() != 0
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn reserve_paste_settings_edit(
        &mut self, cx: &mut Context<Self>,
    ) -> Result<SettingsPlaybackEdit, RunEditFence> {
        if self.can_start_named_paste() {
            let lease = self.reserve_paste_shortcut_edit_for(cx, None).ok_or(RunEditFence::Stale)?;
            return Ok(SettingsPlaybackEdit { lease, paused_run: None });
        }
        if !self.paste_shortcut_edit_available(cx, None) {
            return Err(RunEditFence::Stale);
        }
        let advance = self.paste_playback.manual_rebind_interval().ok_or(RunEditFence::Stale)?;
        let receipt = self.paste_playback.receipt.clone().ok_or(RunEditFence::Stale)?;
        if !receipt.input_lease_current() {
            return Err(RunEditFence::Stale);
        }
        let run = receipt.shortcut_run().ok_or(RunEditFence::Stale)?;
        let (lease, prior) = match self.invocation.reserve_running_playback_edit(run, advance) {
            Ok(fenced) => fenced,
            Err(RunEditFence::Cancelled) => {
                self.control_explicit_paste(Control::Cancel, None, cx);
                return Err(RunEditFence::Cancelled);
            }
            Err(stale) => return Err(stale),
        };
        self.paste_playback.route_edit_run = Some(run);
        self.paste_playback.wake.take();
        self.refresh_explicit_paste(cx);
        Ok(SettingsPlaybackEdit { lease, paused_run: Some((receipt, prior)) })
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn finish_paste_settings_edit(
        &mut self, mut edit: SettingsPlaybackEdit,
        expected: Option<&PlaybackShortcutInstallation>,
        cx: &mut Context<Self>,
    ) -> bool {
        let expected_active = edit.paused_run.is_some();
        let acknowledged = expected.and_then(|expected| {
            self.invocation.playback_installation().filter(|(_, installed)| installed == expected)
        });
        if (expected.is_some() || expected_active) && acknowledged.is_none() {
            edit.lease.mark_uncertain();
        }
        if let Some((receipt, _)) = edit.paused_run
            && self.paste_playback.route_edit_run == receipt.shortcut_run()
            && self.paste_playback.receipt.as_ref() == Some(&receipt)
            && !self.paste_playback.retired
            && self.paste_playback.snapshot.status == ExplicitPlaybackStatus::AwaitAdvance
            && receipt.input_lease_current()
            && let Some((bridge, installed)) = &acknowledged
        {
            self.paste_playback.engine.borrow_mut()
                .bind_shortcut_cancel(&receipt, installed.generation, bridge.clone());
            self.paste_playback.route_edit_run = None;
            self.schedule_explicit_paste(cx);
        }
        drop(edit.lease);
        self.refresh_explicit_paste(cx);
        acknowledged.is_some() || (expected.is_none() && !expected_active)
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn reserve_paste_shortcut_edit_for(&self, cx: &App, initiating_editor: Option<EntityId>) -> Option<invocation::PlaybackRouteEdit> {
        if !self.can_start_named_paste() || !self.paste_shortcut_edit_available(cx, initiating_editor) {
            return None;
        }
        self.invocation.reserve_playback_edit()
    }

    #[cfg(windows)]
    fn paste_shortcut_edit_available(&self, cx: &App, initiating_editor: Option<EntityId>) -> bool {
        self.playback_shortcut_owner_current()
            && !self.named_preparation_active()
            && !self.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).busy())
            && !self.paste_sequences.as_ref().filter(|editor| Some(editor.entity_id()) != initiating_editor).is_some_and(|editor| {
                let editor = editor.read(cx);
                editor.preview.preparing() || editor.prompt.is_some()
            })
    }

    pub(super) fn start_named_paste(&mut self, ready: ExplicitPlaybackReady, host: named_run::Host, cx: &mut Context<Self>) -> bool {
        let native = host.native;
        self.start_explicit_paste(ready, StartAuthority::Named(host), native, cx).is_none()
    }

    fn start_explicit_paste(
        &mut self,
        ready: ExplicitPlaybackReady,
        authority: StartAuthority,
        source: NativeWindow,
        cx: &mut Context<Self>,
    ) -> Option<ExplicitPlaybackReady> {
        let Some(native) = self.native_window.filter(|native| native_window_is_valid(*native)) else {
            return Some(ready);
        };
        let Some(hwnd) = NonZeroUsize::new(native.identity.hwnd) else { return Some(ready); };
        if !self.can_start_named_paste()
            || match &authority {
                StartAuthority::Editor { current, .. } => self.named_preparation_active()
                    || !self.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == *current),
                StartAuthority::Named(host) => !self.named_host_current(host, cx),
            }
        {
            return Some(ready);
        }
        let Some(permit) = self.restart_admission.admit() else { return Some(ready); };
        self.paste_playback.busy = true;
        let preparation = authority.preparation_token();
        self.paste_playback.starting_preparation = preparation.clone().map(|token|
            StartingPreparation { token, cancelled: false });
        self.paste_playback.error = None;
        self.paste_playback.wake.take();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let settings_path = self.settings_path.clone();
        let cold = match &authority { StartAuthority::Named(host) => host.cold.clone(), _ => None };
        let cold_validation = cold.clone().map(|cold| (cold, self.app_data_root.clone()));
        let owner = self.invocation.clone();
        let admission = self.restart_admission.clone();
        #[cfg(windows)]
        let policy_sources = (self.invocation.clone(), self.app_data_root.clone(), self.restart_admission.clone());
        let physical = ready.mode() == PlaybackMode::PasteToAdvance;
        let engine = self.paste_playback.engine.clone();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let (keep, policy, binding_current) = cx.background_executor().spawn(async move {
                let keep = multi_launcher::settings::Settings::load(&settings_path)
                    .map(|settings| settings.paste_sequence.keep_dialog_visible_during_playback);
                #[cfg(windows)]
                let policy = if physical && keep.is_ok() {
                    let (owner, root, admission) = policy_sources;
                    invocation_reconfigure::settle_passive_policy(&owner, &root, &settings_path, &admission)
                } else { None };
                #[cfg(not(windows))]
                let policy = None;
                let binding_current = cold_validation.is_none_or(|(cold, profile)| cold.snapshot_current(&profile));
                (keep, policy, binding_current)
            }).await;
            let focus_current = match &authority {
                StartAuthority::Editor { editor, autostart, .. } => autostart.is_none_or(|(_, host)| {
                    host.update(cx, |_, window, app| {
                        !window.has_active_dialog(app)
                            && editor.upgrade().is_some_and(|editor| editor.read(app).owns_focus(window, app))
                    }).unwrap_or(false)
                }),
                StartAuthority::Named(host) => host.window.update(cx, |_, window, app| {
                    !window.has_active_dialog(app) && (host.cold.is_some() && !host.prompted
                        || host.focus.is_focused(window))
                }).unwrap_or(false),
            };
            let mut cancelled_preparation = false;
            let escape = root.update(cx, |root, cx| {
                if let Some(token) = &preparation {
                    match root.finish_preparation(token) {
                        PreparationTransition::Advanced => {}
                        PreparationTransition::Cancelled => {
                            cancelled_preparation = true;
                            return None;
                        }
                        PreparationTransition::Stale => return None,
                    }
                }
                let live = focus_current && binding_current && root.native_window == Some(native)
                    && !root.paste_playback.retired
                    && !root.invocation.playback_edit_blocked()
                    && !root.restart_admission.is_fenced()
                    && root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && match &authority {
                        StartAuthority::Editor { identity, editor, current, mount, host, .. } => {
                            root.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == *current)
                                && editor.upgrade().is_some_and(|editor| {
                                    let view = editor.read(cx);
                                    view.mounted(*host, view.popout) && view.mount.matches(mount)
                                        && same_ready(&view.preview, identity)
                                        && !view.rehosting && !view.draft_blocked()
                                })
                        }
                        StartAuthority::Named(host) => root.named_work_current(host, cx)
                            && keep.as_ref().is_ok_and(|keep| *keep == host.keep),
                    };
                live.then(|| root.paste_playback.escape_preference())
            }).ok().flatten();
            let target_current = if let (Some(cold), StartAuthority::Named(host)) = (&cold, &authority) {
                let original = cold.target();
                let target_current = cold.current(&owner, &admission)
                    && native_window_is_valid(original)
                    && (!host.prompted || native_window_is_visible(host.native).is_ok_and(|visible| visible))
                    && verify_saved_start_target(escape.is_some(), original, host.prompted.then_some(host.native),
                        current_foreground_identity, |target| activate_native_window(target).is_ok());
                cold.restore_temporary_reveal();
                target_current && cold.current(&owner, &admission)
                    && native_window_is_valid(original)
                    && current_foreground_identity() == Some(original.identity)
            } else {
                native_window_is_valid(source) && current_foreground_identity() == Some(source.identity)
            };
            let escape = escape.filter(|_| target_current && native_window_is_valid(native));
            let outcome = if let Some(escape) = escape.filter(|_| keep.is_ok()) {
                if let Some(cold) = cold.clone() {
                    engine.borrow_mut().start_from_saved_shortcut(
                        ready, cold.claim, cold.bridge.clone(), Instant::now() + Duration::from_secs(30),
                        hwnd, policy, escape, move || cold.current(&owner, &admission),
                    )
                } else if !physical {
                    engine.borrow_mut().start(ready, hwnd, escape)
                } else if let Some(policy) = policy {
                    engine.borrow_mut().start_observed_paste(ready, hwnd, policy, escape)
                } else {
                    ExplicitStart::Rejected { ready, message: "Ctrl+V shortcut ownership is unavailable for playback." }
                }
            } else {
                ExplicitStart::Rejected {
                    ready,
                    message: if keep.is_err() { "Playback Settings could not be read." }
                    else { "The Paste Sequences editor changed before Start." },
                }
            };
            let snapshot = engine.borrow().snapshot();
            let _ = root.update(cx, |root, cx| {
                if let Some(token) = &preparation {
                    if root.paste_playback.starting_preparation.as_ref().is_some_and(|starting| Arc::ptr_eq(&starting.token, token)) {
                        root.paste_playback.starting_preparation = None;
                    }
                    if let StartAuthority::Editor { editor, .. } = &authority {
                        let _ = editor.update(cx, |view, cx| {
                            if view.preparation.as_ref().is_some_and(|current| Arc::ptr_eq(current, token)) {
                                view.preparation = None;
                                if cancelled_preparation {
                                    view.preview.clear();
                                    view.status = Some("Preparation cancelled.".into());
                                }
                                cx.notify();
                            }
                        });
                    } else if cancelled_preparation && let StartAuthority::Named(host) = &authority {
                        root.named_start_refused(host, "Cancelled", cx);
                    }
                }
                let mut hide = None;
                root.paste_playback.busy = false;
                if root.paste_playback.retired {
                    if let ExplicitStart::Accepted { receipt, .. } = outcome {
                        engine.borrow_mut().cancel(&receipt, Instant::now());
                    }
                    return;
                }
                root.paste_playback.snapshot = snapshot;
                match outcome {
                    ExplicitStart::Accepted { receipt, first_effect } => {
                        match &authority {
                            StartAuthority::Editor { .. } => { root.named_paste = None; }
                            StartAuthority::Named(host) => {
                                root.accept_named_playback(host, &receipt);
                                if let Err(error) = first_effect {
                                    root.publish_named_runtime_error(&receipt, error, cx);
                                }
                            }
                        }
                        root.paste_playback.receipt = Some(receipt.clone());
                        if let Some((bridge, generation)) = root.invocation.playback_observer() {
                            engine.borrow_mut().bind_shortcut_cancel(&receipt, generation, bridge);
                        }
                        root.paste_playback.generation = root.paste_playback.generation.wrapping_add(1);
                        if cold.is_none() && first_effect.is_ok() && matches!(keep, Ok(false)) {
                            hide = Some(HideRequest {
                                revision,
                                was_visible: root.root_visibility.visible.load(Ordering::Acquire),
                                root: native,
                                source,
                                popup: matches!(&authority, StartAuthority::Editor { .. }).then(|| root.paste_sequences_popup.as_ref().and_then(|popup| popup.native)).flatten(),
                                receipt,
                                authority: match &authority {
                                    StartAuthority::Editor { identity, current, mount, host, .. } => HideAuthority::Editor {
                                        identity: identity.clone(), current: *current, mount: mount.clone(), host: *host,
                                    },
                                    StartAuthority::Named(host) => HideAuthority::Named(host.token()),
                                },
                            });
                        }
                    }
                    ExplicitStart::Rejected { ready, message } => {
                        if !cancelled_preparation {
                            root.paste_playback.error = Some(message);
                        }
                        if !cancelled_preparation && let StartAuthority::Editor { editor, identity, autostart, .. } = &authority {
                        let _ = editor.update(cx, |view, cx| {
                            if view.open && same_ready(&view.preview, &identity) {
                                if let preview::DraftPreview::Ready { content, .. } = &mut view.preview {
                                    if content.playback.is_none() {
                                        content.playback = Some(ready);
                                        if let Some((intent, _)) = autostart {
                                            view.note_autostart_refused(*intent);
                                        }
                                    }
                                }
                                cx.notify();
                            }
                        });
                        } else if !cancelled_preparation && let StartAuthority::Named(host) = &authority {
                            root.named_start_refused(host, message, cx);
                        }
                    }
                    ExplicitStart::Failed(error) => {
                        root.paste_playback.error = Some(error);
                        if let StartAuthority::Named(host) = &authority {
                            root.named_start_refused(host, error, cx);
                        }
                    }
                }
                root.refresh_explicit_paste(cx);
                root.schedule_explicit_paste(cx);
                if let Some(hide) = hide.filter(|hide| root.paste_hide_current(hide, cx)
                    && hide.foreground_current())
                {
                    root.root_visibility.queue_visible(RootVisibilityRequest::HideAfterPaste(hide));
                }
            });
        }).detach();
        None
    }

    fn control_explicit_paste(
        &mut self,
        control: Control,
        source: Option<(NativeWindow, utility_mount::MountReceipt, WindowId)>,
        cx: &mut Context<Self>,
    ) {
        self.queue_explicit_paste(control, source, None, None, cx);
    }

    pub(in crate::gpui_frontend) fn dispatch_playback_shortcut(
        &mut self, notice: PlaybackShortcutNotice, bridge: Arc<PlaybackShortcutBridge>,
        cx: &mut Context<Self>,
    ) {
        let scope = self.paste_playback.shortcut_scope();
        let same_run = scope.is_some_and(|current| current.run() == notice.scope.run());
        let accepted = self.playback_shortcut_owner_current()
            && bridge.is_current(notice) && same_run
            && match notice.shortcut {
                PlaybackShortcut::Next => exclusive_owners() == 0 && scope == Some(notice.scope)
                    && self.queue_explicit_paste(Control::Next, None, None, Some((notice, bridge.clone())), cx),
                PlaybackShortcut::Cancel => self.queue_explicit_paste(Control::Cancel, None, None, None, cx),
                PlaybackShortcut::Start(_) => false,
            };
        if !accepted {
            bridge.refuse(notice);
        }
    }

    pub(in crate::gpui_frontend) fn dispatch_physical_paste_notice(
        &mut self, owner: u64, notice: PhysicalPasteNotice, cx: &mut Context<Self>,
    ) -> bool {
        use PhysicalPasteNotice::{Busy, Cancel, Failed, Paste};
        let identity = match &notice {
            Paste(admission) => (admission.owner, admission.generation),
            Busy { owner, generation } | Cancel { owner, generation } | Failed { owner, generation, .. } => (*owner, *generation),
        };
        let requires_physical = matches!(&notice, Paste(_) | Busy { .. });
        if owner != identity.0 || self.paste_playback.retired || !self.paste_playback.receipt.as_ref()
            .is_some_and(|receipt| if requires_physical { receipt.owns_physical_notice(identity.0, identity.1) }
                else { receipt.owns_input_notice(identity.0, identity.1) })
        {
            return false;
        }
        match notice {
            Paste(admission) => self.queue_explicit_paste(Control::Physical, None, Some(admission), None, cx),
            Busy { .. } => {
                self.paste_playback.error = Some("The previous paste is still settling. Release V and retry.");
                self.refresh_explicit_paste(cx);
                true
            }
            Cancel { .. } => self.queue_explicit_paste(Control::Cancel, None, None, None, cx),
            Failed { reason, .. } => {
                if let Some(receipt) = self.paste_playback.receipt.clone() {
                    self.publish_named_runtime_error(&receipt, reason, cx);
                }
                let _ = self.queue_explicit_paste(Control::Cancel, None, None, None, cx);
                self.paste_playback.error = Some(reason);
                self.refresh_explicit_paste(cx);
                true
            }
        }
    }

    fn queue_explicit_paste(
        &mut self,
        control: Control,
        source: Option<(NativeWindow, utility_mount::MountReceipt, WindowId)>,
        physical: Option<PhysicalPasteAdmission>,
        shortcut: Option<(PlaybackShortcutNotice, Arc<PlaybackShortcutBridge>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.paste_playback.can_control(control) {
            return false;
        }
        let Some(receipt) = self.paste_playback.receipt.clone() else { return false; };
        if matches!(control, Control::Cancel) {
            self.paste_playback.route_edit_run = None;
            self.paste_playback.wake.take();
            receipt.revoke_input();
            if self.paste_playback.queued.revoke() {
                self.paste_playback.busy = false;
            }
            self.paste_playback.shortcut_next_queued = false;
            let snapshot = self.paste_playback.engine.try_borrow_mut().ok().map(|mut engine| {
                engine.cancel(&receipt, Instant::now());
                engine.snapshot()
            });
            let Some(snapshot) = snapshot else {
                self.paste_playback.pending_cancel = Some(receipt);
                self.refresh_explicit_paste(cx);
                return true;
            };
            self.paste_playback.snapshot = snapshot;
            self.paste_playback.error = None;
            self.refresh_explicit_paste(cx);
            self.schedule_explicit_paste(cx);
            return true;
        }
        let Some(native) = self.native_window else { return false; };
        let Some(hwnd) = NonZeroUsize::new(native.identity.hwnd) else { return false; };
        let Some(permit) = self.restart_admission.admit() else { return false; };
        self.paste_playback.busy = true;
        self.paste_playback.shortcut_next_queued = shortcut.is_some();
        self.sync_playback_shortcut_scope();
        let lease = self.paste_playback.queued.reserve();
        self.paste_playback.wake.take();
        self.paste_playback.error = None;
        let engine = self.paste_playback.engine.clone();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let admission = root.update(cx, |root, cx| {
                // The pending cancel can precede this task even when the
                // observer wake has not had its turn on the application queue.
                if let Some((notice, bridge)) = receipt.shortcut_run()
                    .and_then(|run| root.invocation.take_playback_cancel(run))
                {
                    root.dispatch_playback_shortcut(notice, bridge, cx);
                }
                if !root.paste_playback.queued.claim(&lease) {
                    return None;
                }
                let live = root.native_window == Some(native)
                    && !root.paste_playback.retired
                    && root.paste_playback.receipt.as_ref() == Some(&receipt)
                    && !root.restart_admission.is_fenced();
                let source_current = source.as_ref().is_none_or(|(source, mount, host)| {
                    root.paste_sequences.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        view.mounted(*host, view.popout) && view.mount.matches(mount)
                            && view.native == Some(*source) && !view.rehosting
                            && !view.draft_blocked()
                    })
                });
                let shortcut_current = shortcut.as_ref().is_none_or(|(notice, bridge)| {
                    root.playback_shortcut_owner_current() && bridge.is_current(*notice)
                });
                Some((live, source_current, shortcut_current))
            }).ok().flatten();
            let Some((live, source_current, shortcut_current)) = admission else {
                if let Some((notice, bridge)) = shortcut { bridge.refuse(notice); }
                return;
            };
            let live = live && native_window_is_valid(native);
            let source_current = source_current && source.as_ref().is_none_or(|(source, _, _)| {
                native_window_is_valid(*source) && current_foreground_identity() == Some(source.identity)
            });
            let error = if live && source_current && shortcut_current {
                let mut engine = engine.borrow_mut();
                match control {
                    Control::Next => match shortcut {
                        Some((notice, bridge)) => engine.next_from_shortcut(&receipt, notice, bridge, hwnd).err(),
                        None => engine.next(&receipt, hwnd).err(),
                    },
                    Control::Tick => {
                        engine.tick(&receipt, hwnd);
                        engine.take_pinned_next_refusal(&receipt)
                    }
                    Control::Physical => {
                        let error = physical.and_then(|admission| engine.physical_paste(&receipt, admission, hwnd).err());
                        if error.is_some() {
                            receipt.revoke_input();
                            engine.cancel(&receipt, Instant::now());
                        }
                        error
                    }
                    Control::Cancel => unreachable!(),
                }
            } else if live {
                if let Some((notice, bridge)) = shortcut {
                    bridge.refuse(notice);
                    Some("The playback shortcut is no longer current.")
                } else {
                    Some("The editor lost focus before Next.")
                }
            } else {
                if let Some((notice, bridge)) = shortcut { bridge.refuse(notice); }
                let mut engine = engine.borrow_mut();
                engine.cancel(&receipt, Instant::now());
                // Cancellation and terminal cleanup never use the native platform.
                engine.tick(&receipt, hwnd);
                Some("The launcher window is unavailable for playback.")
            };
            let _ = root.update(cx, |root, cx| {
                let mut engine = engine.borrow_mut();
                let cancellation_pending = root.paste_playback.pending_cancel.as_ref() == Some(&receipt);
                if cancellation_pending || root.paste_playback.retired {
                    root.paste_playback.pending_cancel = None;
                    engine.cancel(&receipt, Instant::now());
                }
                root.paste_playback.snapshot = engine.snapshot();
                drop(engine);
                root.paste_playback.busy = false;
                root.paste_playback.shortcut_next_queued = false;
                root.paste_playback.error = if cancellation_pending {
                    root.paste_playback.error.or(error)
                } else if root.paste_playback.snapshot.status == ExplicitPlaybackStatus::Cancelled {
                    None
                } else {
                    error
                };
                let runtime_failure = match root.paste_playback.snapshot.status {
                    ExplicitPlaybackStatus::Failed(error) => Some(error),
                    _ => root.paste_playback.error,
                };
                if let Some(error) = runtime_failure {
                    root.publish_named_runtime_error(&receipt, error, cx);
                }
                root.refresh_explicit_paste(cx);
                if !root.paste_playback.retired { root.schedule_explicit_paste(cx); }
            });
        }).detach();
        true
    }

    fn schedule_explicit_paste(&mut self, cx: &mut Context<Self>) {
        self.paste_playback.wake.take();
        if self.paste_playback.route_edit_run.is_some() { return; }
        let Some(receipt) = self.paste_playback.receipt.clone() else { return; };
        let Some(delay) = self.paste_playback.engine.borrow().next_wake_after(&receipt, Instant::now())
        else { return; };
        self.paste_playback.wake = Some(cx.spawn(async move |root, cx| {
            cx.background_executor().timer(delay).await;
            let _ = root.update(cx, |root, cx| {
                if root.paste_playback.receipt.as_ref() == Some(&receipt) {
                    if let Some(wake) = root.paste_playback.wake.take() { wake.detach(); }
                    root.control_explicit_paste(Control::Tick, None, cx);
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{hide_edge_current, supported, Control, EffectQueue, Playback, settings_actions};
    use multi_launcher::paste_sequence::PlaybackMode;
    use multi_launcher::paste_sequence::explicit_playback::ExplicitPlaybackStatus;

    #[test]
    fn cancellation_help_tracks_the_active_escape_preference() {
        use super::cancellation_help;
        assert!(cancellation_help(false, false).contains("Playback Settings"));
        assert!(cancellation_help(false, true).contains("Playback Settings"));
        assert!(cancellation_help(true, false).contains("configured Cancel or Cancel Run"));
        assert!(!cancellation_help(true, false).contains("Esc"));
        assert!(cancellation_help(true, true).contains("Esc, configured Cancel, or Cancel Run"));
    }

    #[test]
    fn saved_start_handback_requires_exact_host_and_checks_actual_original_once() {
        use super::{ForegroundIdentity, NativeWindow, verify_saved_start_target};
        use std::cell::Cell;

        let original = NativeWindow { identity: ForegroundIdentity { hwnd: 100, process_id: 2, thread_id: 3 } };
        let host = NativeWindow { identity: ForegroundIdentity { hwnd: 200, process_id: 4, thread_id: 5 } };
        let reparented = ForegroundIdentity { thread_id: 6, ..original.identity };
        let foreground = Cell::new(Some(original.identity));
        assert!(verify_saved_start_target(true, original, None, || foreground.get(), |_| panic!("prompt-free Start must not activate")));
        assert!(!verify_saved_start_target(true, original, Some(host), || foreground.get(), |_| panic!("a stale host must not activate")));

        let attempts = Cell::new(0);
        foreground.set(Some(host.identity));
        assert!(!verify_saved_start_target(false, original, Some(host), || foreground.get(), |_| panic!("Cancel must settle before handback")));
        assert!(!verify_saved_start_target(true, original, Some(host), || foreground.get(), |target| {
            assert_eq!(target, original);
            attempts.set(attempts.get() + 1);
            foreground.set(Some(reparented));
            true
        }));
        assert_eq!(attempts.get(), 1);

        foreground.set(Some(host.identity));
        assert!(verify_saved_start_target(true, original, Some(host), || foreground.get(), |target| {
            foreground.set(Some(target.identity));
            true
        }));
    }

    #[test]
    #[cfg(windows)]
    fn playback_route_edit_reservation_fences_start_until_settled_or_reconciled() {
        let owner = std::sync::Arc::new(super::invocation::Owner::default());
        let playback = Playback::new(true);
        assert!(playback.can_start_with(&owner));
        let lease = owner.reserve_playback_edit().unwrap();
        assert!(!playback.can_start_with(&owner));
        assert!(owner.reserve_playback_edit().is_none());
        drop(lease);
        assert!(playback.can_start_with(&owner));
        let mut uncertain = owner.reserve_playback_edit().unwrap();
        uncertain.mark_uncertain();
        drop(uncertain);
        assert!(!playback.can_start_with(&owner));
    }

    #[test]
    fn paste_runtime_start_uses_acknowledged_escape_even_after_persistence() {
        use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue, Settings};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"paste_sequence":{"escape_cancel_enabled":true,"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let startup = Settings::read_current(&path).unwrap();
        let mut playback = Playback::new(startup.paste_sequence.escape_cancel_enabled);
        let changes = [ScopedSettingChange {
            field: ScopedSetting::PasteSequencesEscapeCancelEnabled,
            baseline: ScopedSettingValue::Bool(true),
            desired: ScopedSettingValue::Bool(false),
        }];
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(!Settings::read_current(path).unwrap().paste_sequence.escape_cancel_enabled);
        assert!(playback.escape_preference());
        playback.adopt_escape_preference(settings_actions::acknowledged_escape_preference(&changes, &ack).unwrap());
        assert!(!playback.escape_preference());
    }

    #[test]
    fn paste_runtime_controls_distinguish_unsupported_and_retired_states() {
        assert!(supported(PlaybackMode::Automatic));
        assert!(supported(PlaybackMode::ManualAdvance));
        assert_eq!(supported(PlaybackMode::PasteToAdvance), cfg!(windows));

        let mut playback = Playback::new(false);
        assert!(playback.can_start());
        playback.snapshot.status = ExplicitPlaybackStatus::Completed;
        playback.snapshot.pending = true;
        assert!(!playback.can_start());
        assert!(!playback.can_control(Control::Next));
        playback.snapshot.pending = false;
        assert!(playback.can_start());
        playback.retire(&super::invocation::Owner::default());
        assert!(!playback.can_start());
    }

    #[test]
    #[cfg(windows)]
    fn paste_runtime_settings_rebind_requires_an_unpinned_manual_interval() {
        let mut playback = Playback::new(false);
        playback.snapshot.status = ExplicitPlaybackStatus::AwaitAdvance;
        playback.snapshot.step = Some((2, 4));
        playback.snapshot.pending = true;
        assert_eq!(playback.manual_rebind_interval(), Some(2));
        let effect = playback.queued.reserve();
        assert_eq!(playback.manual_rebind_interval(), None);
        assert!(playback.queued.claim(&effect));
        playback.snapshot.pinned_next = true;
        assert_eq!(playback.manual_rebind_interval(), None);
        playback.snapshot.pinned_next = false;
        playback.route_edit_run = Some(5);
        assert_eq!(playback.manual_rebind_interval(), None);
        playback.route_edit_run = None;
        playback.snapshot.status = ExplicitPlaybackStatus::AwaitPaste;
        assert_eq!(playback.manual_rebind_interval(), None);
        playback.snapshot.status = ExplicitPlaybackStatus::Cancelled;
        assert_eq!(playback.manual_rebind_interval(), None);
    }

    #[test]
    fn paste_runtime_shortcut_keeps_exact_advance_interval_until_pinned_settlement() {
        let mut playback = Playback::new(false);
        playback.snapshot.status = ExplicitPlaybackStatus::AwaitAdvance;
        playback.snapshot.step = Some((2, 4));
        assert_eq!(playback.shortcut_advance(), Some(2));
        playback.busy = true;
        assert_eq!(playback.shortcut_advance(), None, "queued ordinary Next fences the observer");
        playback.shortcut_next_queued = true;
        assert_eq!(playback.shortcut_advance(), Some(2));

        playback.shortcut_next_queued = false;
        playback.snapshot.pinned_next = true;
        assert_eq!(playback.shortcut_advance(), Some(2), "pinned timer keeps its admitted edge");
        playback.snapshot.pinned_next = false;
        playback.busy = false;
        assert_eq!(playback.shortcut_advance(), Some(2), "refused edge preserves the step");
        playback.snapshot.step = Some((3, 4));
        assert_eq!(playback.shortcut_advance(), Some(3), "successful edge retires the prior interval");
        playback.snapshot.status = ExplicitPlaybackStatus::Completed;
        assert_eq!(playback.shortcut_advance(), None);
    }

    #[test]
    fn paste_runtime_cancel_revokes_queued_tick_before_effect() {
        let mut queue = EffectQueue::default();
        let queued_tick = queue.reserve();
        assert!(queue.revoke());
        assert!(!queue.claim(&queued_tick));
        let replacement = queue.reserve();
        assert!(!queue.claim(&queued_tick));
        assert!(queue.claim(&replacement));
        assert!(!queue.claim(&replacement));
    }

    #[test]
    fn paste_runtime_suspend_requires_current_visibility_edge() {
        assert!(hide_edge_current(7, true, 7, true, false));
        assert!(hide_edge_current(7, false, 7, false, false));
        assert!(!hide_edge_current(7, true, 8, true, false));
        assert!(!hide_edge_current(7, true, 7, false, false));
        assert!(!hide_edge_current(7, true, 7, true, true));
    }
}
