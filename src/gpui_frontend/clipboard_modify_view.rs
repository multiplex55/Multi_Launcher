//! Retained first Clipboard Modify workflow using the shared engine and service.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::clipboard_modify::{
    catalog::{self, ArgumentRequirements},
    clipboard::{CheckedClipboardEffect, CheckedClipboardOutcome, ClipboardReview},
    coordinator::{PreviewCoordinator, PreviewState},
    model::{ClipboardModifierCatalog, OperationId, StageArguments, StageSpec},
    parser::ClipboardModifyIntent,
    runtime::{self, ClipboardModifyRuntime},
};
use std::time::Duration;
#[path = "clipboard_modify_manage.rs"]
mod manage;
#[path = "clipboard_modify_host.rs"]
mod host;
#[path = "clipboard_modify_pipelines.rs"]
mod pipelines;
#[path = "clipboard_modify_preview.rs"]
mod preview_editor;
#[path = "clipboard_modify_sections.rs"]
mod sections;
#[path = "clipboard_modify_transfer.rs"]
mod transfer;
use multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload as Section;
fn redacted_read_error(
    error: multi_launcher::clipboard_modify::clipboard::ClipboardError,
) -> String {
    use multi_launcher::clipboard_modify::clipboard::ClipboardError;
    match error {
        ClipboardError::NonText => "Clipboard does not contain text.",
        ClipboardError::ProtectedItem => "This clipboard item was copied privately.",
        ClipboardError::TimedOut => "The clipboard did not respond in time.",
        ClipboardError::Busy(_) | ClipboardError::Transient(_) => {
            "The clipboard is busy. Try again."
        }
        ClipboardError::InvalidContent(_) => "Clipboard text is invalid.",
        _ => "Could not read clipboard text.",
    }
    .into()
}
pub(super) const BLOCK_WAIT: &str = "Wait for Clipboard Modify to finish or cancel its review.";
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 900.0,
    height: 640.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.0,
    height: 360.0,
};

pub(super) fn floating_key_for_receipt(
    receipt: &utility_mount::MountReceipt,
) -> floating_workspace::FloatingWindowKey {
    floating_workspace::FloatingWindowKey::ClipboardModify(
        floating_workspace::ClipboardModifyWindowId(
            receipt.owner_identity(),
            receipt.generation(),
        ),
    )
}
fn refresh_catalog_search(view: &ClipboardModifyView, cx: &mut Context<ClipboardModifyView>) {
    let _ = view.root.update(cx, |root, cx| {
        let query = root.query.read(cx).value().to_string();
        if clipboard_modify_startup::is_clipboard_modify_search(&query) {
            root.refresh_launcher_results_with_viewport(query, false, cx);
            cx.notify();
        }
    });
}
pub(super) const LAUNCHER_EFFECT_WAIT: &str = "Wait for the Clipboard Modify operation to finish.";
const LARGE_SOURCE: usize = 5 * 1024 * 1024;
const EFFECT_WAIT: &str = "Wait for the Clipboard Modify operation to finish.";
#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectKind {
    Apply,
    ApplyClose,
    Copy,
}
fn section_allows_effect(section: Section, kind: EffectKind) -> bool {
    match section {
        Section::Modify => true,
        Section::Templates | Section::SavedPipelines => kind == EffectKind::Apply,
        _ => false,
    }
}
fn section_has_preview_wrap_control(section: Section) -> bool {
    matches!(section, Section::Modify | Section::Templates | Section::SavedPipelines)
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct EffectReceipt {
    source: u64,
    stages: u64,
    preview: multi_launcher::clipboard_modify::coordinator::OperationId,
    section_revision: u64,
}
struct Review {
    id: u64,
    effect: EffectKind,
    receipt: EffectReceipt,
    review: Arc<ClipboardReview>,
}
fn held_activation(held: bool, modifiers: Modifiers, key: &str) -> bool {
    held && modifiers == Modifiers::default() && matches!(key, "enter" | "space")
}
fn picker_escape_target(
    section: Section,
    picker: Option<u64>,
    key: &str,
    modifiers: Modifiers,
) -> Option<u64> {
    (section == Section::Modify && key == "escape" && modifiers == Modifiers::default())
        .then_some(picker)
        .flatten()
}
fn current_completion(pending: Option<u64>, serial: u64) -> bool {
    pending == Some(serial)
}
fn rehost_idle(open: bool, rehosting: bool, reading: bool, effect: bool, management: bool, same_mode: bool) -> bool {
    open && !rehosting && !reading && !effect && !management && !same_mode
}
fn configuration_reload_blocked(rehosting: bool, effect: bool, review: bool, management: bool, pipeline_review: bool) -> bool {
    rehosting || effect || review || management || pipeline_review
}
fn queued_read_can_start(queued: Option<bool>, reading: bool, runtime_ready: bool) -> bool {
    queued.is_some() && !reading && runtime_ready
}

// Existing native windows take the activation path before this decision.
// A native Settings parent can promote a docked document without rereading it.
fn clipboard_open_plan(
    was_open: bool,
    parent: Option<settings_editor::SettingsPresentation>,
    remembered_popout: bool,
) -> ClipboardOpenPlan {
    let popout = parent == Some(settings_editor::SettingsPresentation::Popout) || remembered_popout;
    let initial_read = if was_open {
        None
    } else if parent.is_some() && popout {
        Some(InitialReadPoint::TransferCommitted)
    } else {
        Some(InitialReadPoint::Open)
    };
    ClipboardOpenPlan { initial_read, popout }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InitialReadPoint { Open, TransferCommitted }

struct ClipboardOpenPlan {
    initial_read: Option<InitialReadPoint>,
    popout: bool,
}

impl ClipboardOpenPlan {
    // A Settings transfer has no read authority until its editor commits.
    // An explicit pending reload always wins over the implicit first read.
    fn settle_read(&self, queued: &mut Option<bool>, point: InitialReadPoint) {
        if self.initial_read == Some(point) && queued.is_none() {
            *queued = Some(true);
        }
    }
}

struct SettingsTransfer {
    origin: settings_actions::ClipboardOpenOrigin,
    plan: ClipboardOpenPlan,
}
fn dock_reveal_is_current(
    expected: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    popout: bool,
) -> bool {
    !popout && expected.is_current() && expected.matches(mounted)
}
fn floating_content_reveal_is_current(
    expected: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    popout: bool,
    frame_raised: bool,
) -> bool {
    frame_raised && dock_reveal_is_current(expected, mounted, popout)
}

fn transfer_source_host_current(
    root: &RootWindow,
    pending: &transfer::PendingTransfer,
) -> bool {
    if pending.source_popout {
        root.clipboard_modify_popup.as_ref().is_some_and(|popup| {
            popup.window.window_id() == pending.source_window
                && popup.native == pending.source_native
                && pending
                    .source_native
                    .is_none_or(native_window_is_valid)
        })
    } else {
        root.root_window.is_some_and(|window| window.window_id() == pending.source_window)
            && root.native_window == pending.source_native
    }
}
fn review_content_reveal_is_current(
    expected: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    popout: bool,
    rehosting: bool,
    expected_review_id: u64,
    current_review_id: Option<u64>,
    expected_visibility_revision: u64,
    current_visibility_revision: u64,
    expected_cancel_focus_is_focused: bool,
    current_cancel_focus_is_focused: bool,
    frame_raised: bool,
) -> bool {
    frame_raised
        && review_reveal_authority_is_current(
            expected,
            mounted,
            popout,
            rehosting,
            expected_review_id,
            current_review_id,
            expected_visibility_revision,
            current_visibility_revision,
            expected_cancel_focus_is_focused,
            current_cancel_focus_is_focused,
        )
}
fn review_reveal_authority_is_current(
    expected: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    popout: bool,
    rehosting: bool,
    expected_review_id: u64,
    current_review_id: Option<u64>,
    expected_visibility_revision: u64,
    current_visibility_revision: u64,
    expected_cancel_focus_is_focused: bool,
    current_cancel_focus_is_focused: bool,
) -> bool {
    dock_reveal_is_current(expected, mounted, popout)
        && !rehosting
        && current_review_id == Some(expected_review_id)
        && current_visibility_revision == expected_visibility_revision
        && expected_cancel_focus_is_focused
        && current_cancel_focus_is_focused
}
fn pump_is_current(
    epoch: u64,
    live_epoch: u64,
    open: bool,
    receipt: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
) -> bool {
    epoch == live_epoch && open && receipt.is_current() && receipt.matches(mounted)
}
fn consent_is_current(expected: u64, current: u64, bytes: usize) -> bool {
    expected == current && bytes > LARGE_SOURCE
}
fn read_result_current(
    open: bool,
    receipt: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    request: u64,
    current_request: u64,
    source: u64,
    current_source: u64,
) -> bool {
    open && receipt.is_current()
        && receipt.matches(mounted)
        && request == current_request
        && source == current_source
}
enum ReadWork {
    NotStarted,
    Attempted(Result<String, String>),
}
fn deferred_read_after_worker(
    initial: bool,
    not_started: bool,
    exact: bool,
    queued: Option<bool>,
) -> Option<bool> {
    if !not_started || !exact {
        return None;
    }
    if initial && queued != Some(false) {
        Some(true)
    } else if !initial && queued.is_none() {
        Some(false)
    } else {
        None
    }
}
fn effective_read_intent(initial: bool, queued: Option<bool>) -> bool {
    initial && queued != Some(false)
}
fn begin_read_intent(initial: bool, queued: &mut Option<bool>) -> bool {
    let effective = effective_read_intent(initial, *queued);
    *queued = None;
    effective
}
pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|enabled| enabled.contains("clipboard_modify"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "clipboard_modify")
        && multi_launcher::plugins::clipboard_modify::bare_modify_opener(query).as_ref()
            == Some(action)
        && matches!(
            parse_action(action),
            Ok(Command::ClipboardModify(multi_launcher::commands::ClipboardModifyCommand::Open { section: multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::Modify | multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::Templates | multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::SavedPipelines | multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::ManageTemplates | multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::ManagePipelines | multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload::Help }))
        )
}

/// Admit only a stock section opener from the actual first published result.
fn gesture_open_section(
    query: &str, row: &LauncherSearchResult, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<Section> {
    if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard_modify")
        || !current_provider(query, &row.action, enabled, caps) { return None; }
    match parse_action(&row.action).ok()? {
        Command::ClipboardModify(multi_launcher::commands::ClipboardModifyCommand::Open { section }) => Some(section),
        _ => None,
    }
}

fn gesture_open_published_section(
    results: &LauncherSearchResults, query: &str, effective: &str, action: &Action, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<Section> {
    let row = results.resolve_result(generation, 0, query)?;
    if row.action != *action { return None; }
    gesture_open_section(effective, &row, enabled, caps)
}

fn gesture_popup_target_current(
    issued: &utility_mount::MountReceipt, mounted: &utility_mount::MountReceipt,
    activation_current: bool, target: ForegroundIdentity, foreground: Option<ForegroundIdentity>, active: bool, modal: bool, prompt: bool,
) -> bool {
    issued.is_current() && issued.matches(mounted) && activation_current
        && foreground == Some(target) && active && !modal && !prompt
}

fn provisional_reopen_can_restore<T: PartialEq>(issued: T, current: Option<T>, popup_present: bool, retired_mount: bool) -> bool {
    current == Some(issued) && !popup_present && retired_mount
}

fn unstarted_gesture_owned(
    issued: &utility_mount::MountReceipt, mounted: &utility_mount::MountReceipt,
    attempt: &Arc<()>, current_attempt: Option<&Arc<()>>, rehosting: bool, popout: bool, transfer_started: bool,
) -> bool {
    issued.is_current() && issued.matches(mounted) && current_attempt.is_some_and(|current| Arc::ptr_eq(attempt, current))
        && rehosting && !popout && !transfer_started
}

#[derive(Clone)]
struct GestureOpen {
    receipt: gesture_query::GestureClipboardReceipt,
    native: NativeWindow,
    revision: u64,
    section: Section,
    query: String,
    action: Action,
    attempt: Arc<()>,
}

struct ProvisionalGestureOpen {
    owner: EntityId,
    previous: Option<Entity<ClipboardModifyView>>,
    origin: GestureOpen,
    host: AnyWindowHandle,
    focus: FocusHandle,
}

impl GestureOpen {
    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.receipt.current() && root.native_window == Some(self.native)
            && !root.restart_admission.is_fenced() && root.root_visibility.is_current(self.revision, true)
            && root.query.read(cx).value().as_str() == self.query
            && root.clipboard_gesture_open_current(&self.query, &self.action, root.launcher_results.generation, cx) == Some(self.section)
            && {
                #[cfg(windows)]
                { !root.root_visibility.has_current_visibility_request() }
                #[cfg(not(windows))]
                { false }
            }
    }
}

impl RootWindow {
    pub(super) fn clipboard_gesture_open_current(
        &self, query: &str, action: &Action, generation: u64, cx: &App,
    ) -> Option<Section> {
        if self.plugin_membership_uncertain
            || self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::ClipboardModify)
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
        let effective = if self.clipboard_modify_startup.runtime.is_some() {
            let (raw, effective, issued, catalog) = self.clipboard_modify_startup.published.as_ref()?;
            if raw != query || *issued != generation || !search_providers::clipboard_catalog_is_current(
                &self.search_catalog.providers.clipboard_modify_catalog(), catalog,
            ) { return None; }
            effective.as_str()
        } else { query };
        gesture_open_published_section(&self.launcher_results, query, effective, action, generation,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}
pub(super) fn current_undo_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|enabled| enabled.contains("clipboard_modify"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "clipboard_modify")
        && multi_launcher::plugins::clipboard_modify::bare_undo_action(query).as_ref()
            == Some(action)
        && matches!(
            parse_action(action),
            Ok(Command::ClipboardModify(
                multi_launcher::commands::ClipboardModifyCommand::Undo { .. }
            ))
        )
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RestartDraft {
    source: String,
    stages: Vec<StageSpec>,
    templates: Option<manage::DraftSnapshot>,
    pipelines: Option<pipelines::DraftSnapshot>,
}
struct StageEditor {
    id: u64,
    spec: StageSpec,
    operation_focus: FocusHandle,
    prefix: Entity<TextareaState>,
    suffix: Entity<TextareaState>,
    name: Entity<TextareaState>,
    language: Entity<TextareaState>,
    separator: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}
#[derive(Clone, Copy)]
enum Arg {
    Prefix,
    Suffix,
    Name,
    Language,
    Separator,
}
#[derive(Clone, Copy)]
enum StageOwner {
    Modify,
    Pipeline(u64),
}
fn stage_receipt_current(
    owner: StageOwner,
    section: Section,
    expected_revision: u64,
    current_revision: u64,
    mounted: bool,
) -> bool {
    mounted
        && current_revision == expected_revision
        && section
            == match owner {
                StageOwner::Modify => Section::Modify,
                StageOwner::Pipeline(_) => Section::ManagePipelines,
            }
}
pub(super) struct ClipboardModifyView {
    pub open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    settings_transfer: Option<SettingsTransfer>,
    gesture_open: Option<GestureOpen>,
    provisional_gesture_open: Option<ProvisionalGestureOpen>,
    floating_dock_staged: bool,
    rehost_readonly: bool,
    pending_dock_reveal: Option<utility_mount::MountReceipt>,
    dock_reveal_scheduled: Option<utility_mount::MountReceipt>,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) host: AnyWindowHandle,
    native: Option<NativeWindow>,
    activation_revision: Arc<AtomicU64>,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pending_editor_transfer: Option<transfer::PendingTransfer>,
    lost_source_recovery_failed: bool,
    editor_transfer_serial: u64,
    transition_focus_hint: Option<transfer::HostFocus>,
    post_transition_focus: Option<transfer::HostFocus>,
    recovery_focus_target: Option<transfer::HostFocus>,
    floating_workspace_key: floating_workspace::FloatingWindowKey,
    floating_body_scroll: ScrollHandle,
    popout_body_scroll: ScrollHandle,
    floating_resize_focus: FocusHandle,
    focus: FocusHandle,
    review_focus: FocusHandle,
    review_cancel_focus: FocusHandle,
    apply_focus: FocusHandle,
    apply_close_focus: FocusHandle,
    copy_focus: FocusHandle,
    effect_epoch: Arc<AtomicU64>,
    effect_pending: Option<u64>,
    effect_serial: u64,
    review: Option<Review>,
    review_serial: u64,
    source: Entity<TextareaState>,
    reset_source: String,
    source_revision: u64,
    read_revision: u64,
    read_authority: Arc<AtomicU64>,
    reading: bool,
    initial_read_started: bool,
    active_read: Option<u64>,
    queued_read: Option<bool>,
    resolved: bool,
    reset_resolved: bool,
    stages: Vec<StageEditor>,
    next_stage: u64,
    selected_stage_operation: OperationId,
    picker: Option<u64>,
    stage_revision: u64,
    section: Section,
    section_revision: u64,
    sections: sections::SectionState,
    management: manage::Management,
    pipelines: pipelines::PipelineManagement,
    catalog: Option<Arc<ClipboardModifierCatalog>>,
    runtime: Option<ClipboardModifyRuntime>,
    preview: PreviewCoordinator,
    preview_editor: Option<preview_editor::Editor>,
    pumping: bool,
    pump_epoch: u64,
    wrap: bool,
    large_allowed: bool,
    catalog_feedback: Option<String>,
    feedback: Option<String>,
    _source_sub: Subscription,
}
impl ClipboardModifyView {
    pub(super) fn configuration_reload_blocked(&self) -> bool {
        configuration_reload_blocked(self.rehosting, self.effect_pending.is_some(), self.review.is_some(),
            self.management.pending.is_some(), self.pipelines.review.is_some())
    }
    pub(super) fn adopt_configuration_reload(&mut self, catalog: Arc<ClipboardModifierCatalog>, cx: &mut Context<Self>) {
        if self.runtime.as_ref().is_none_or(|runtime| !clipboard_modify_startup::catalog_is_current(runtime, &catalog)) { return; }
        self.catalog = Some(catalog);
        self.catalog_feedback = None;
        self.sections.template = None;
        self.sections.pipeline = None;
        self.preview.cancel_and_invalidate();
        cx.notify();
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn floating_workspace_key(&self) -> floating_workspace::FloatingWindowKey {
        self.floating_workspace_key
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }
    fn active_body_scroll_handle(&self) -> ScrollHandle {
        if self.popout {
            self.popout_body_scroll.clone()
        } else {
            self.floating_body_scroll.clone()
        }
    }
    pub(super) fn floating_resize_focus_handle(&self) -> FocusHandle {
        self.floating_resize_focus.clone()
    }
    pub(super) fn floating_resize_handle_is_focused(&self, window: &Window) -> bool {
        self.floating_resize_focus.is_focused(window)
    }
    pub(super) fn focus_floating_resize_handle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.floating_resize_focus.focus(window, cx);
    }
    pub(super) fn attached_floating_mount_is_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open
            && !self.popout
            && (!self.rehosting || self.floating_dock_staged)
            && receipt.is_current()
            && receipt.matches(&self.mount)
            && self.floating_workspace_key == key
            && key == floating_key_for_receipt(receipt)
            && mount == self.floating_mount_identity()
    }
    pub(super) fn set_floating_workspace_key(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        key: floating_workspace::FloatingWindowKey,
    ) -> bool {
        if !receipt.is_current()
            || !receipt.matches(&self.mount)
            || key != floating_key_for_receipt(receipt)
        {
            return false;
        }
        self.floating_workspace_key = key;
        true
    }
    pub(super) fn can_render_attached_floating(&self) -> bool {
        self.open && !self.popout && (!self.rehosting || self.floating_dock_staged)
    }
    pub(super) fn set_hosted_popout(&mut self, value: bool) {
        if self.rehosting && self.popout && !value {
            self.floating_dock_staged = true;
        } else if value {
            self.floating_dock_staged = false;
        }
        self.popout = value;
    }
    pub(super) fn settings_origin(&self) -> Option<&settings_actions::ClipboardOpenOrigin> {
        self.settings_transfer.as_ref().map(|transfer| &transfer.origin)
    }
    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.provisional_gesture_open.as_ref().is_none_or(|provisional|
            root.clipboard_modify_view.as_ref().is_some_and(|view| view.entity_id() == provisional.owner))
            && self.gesture_open.as_ref().is_none_or(|origin| origin.current(root, cx))
    }
    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }
    pub(super) fn gesture_open_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && (!self.has_gesture_open()
            || (!modal && self.rehosting && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())))
    }
    pub(super) fn set_hosted_rehosting(&mut self, value: bool) {
        self.rehosting = value;
        if !value {
            self.settings_transfer = None;
            if !self.popout {
                if self.gesture_open.is_some() { self.queued_read = None; }
                self.gesture_open = None;
            }
            self.floating_dock_staged = false;
            if self.pending_editor_transfer.is_none() {
                self.transition_focus_hint = None;
            }
        }
    }
    fn adopt_provisional_as_docked(&mut self, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        if self.provisional_gesture_open.is_none() || !self.rehosting
            || !self.is_mounted_in(window.window_handle().window_id(), false) { return; }
        // A newer open owns the docked view. Revoke the old native handoff's mount.
        self.replace_mount(window.window_handle(), native, window, cx);
        self.provisional_gesture_open = None;
        self.gesture_open = None;
        self.set_hosted_rehosting(false);
        self.rehost_readonly = false;
        self.sync_editor_readonly(cx);
    }
    pub(super) fn settle_provisional_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(provisional) = self.provisional_gesture_open.take() else { return; };
        if self.popout { return; }
        // A cold gesture uses a separate view until the native handoff succeeds.
        // Retire only that candidate and restore the previous closed view if still owned.
        self.shutdown_host();
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if !provisional_reopen_can_restore(provisional.owner,
                    root.clipboard_modify_view.as_ref().map(|view| view.entity_id()),
                    root.clipboard_modify_popup.is_some(),
                    root.clipboard_modify_view.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        !view.open && !retired.is_current() && retired.matches(&view.mount)
                    })) { return; }
                root.clipboard_modify_view = provisional.previous;
                if provisional.origin.current(root, cx)
                    && root.root_window.is_some_and(|host| host.window_id() == provisional.host.window_id())
                    && root.native_window == Some(provisional.origin.native)
                    && current_foreground_identity() == Some(provisional.origin.native.identity)
                {
                    let _ = provisional.host.update(cx, |_, window, app| {
                        if window.is_window_active() && !window.has_active_dialog(app) && !window.has_active_prompt()
                            && provisional.focus.is_focused(window)
                            && root.external_owner_is_current(Some(&provisional.focus), window, app) {
                            root.query.focus_handle(app).focus(window, app);
                        }
                    });
                }
                cx.notify();
            });
        }).detach();
    }

    fn cancel_unstarted_gesture_rehost(
        &mut self, mount: &utility_mount::MountReceipt, attempt: &Arc<()>, cx: &mut Context<Self>,
    ) -> Option<transfer::HostFocus> {
        if !unstarted_gesture_owned(mount, &self.mount, attempt, self.gesture_open.as_ref().map(|open| &open.attempt),
            self.rehosting, self.popout, self.pending_editor_transfer.is_some()) { return None; }
        if self.provisional_gesture_open.is_some() {
            self.rehosting = false;
            self.settle_provisional_gesture_open(cx);
            return None;
        }
        // A live editor's open plan never queues an initial read. Keep any
        // independently queued reload and preserve the existing controls.
        let focus = self.transition_focus_hint.take();
        self.gesture_open = None;
        self.rehosting = false;
        self.rehost_readonly = false;
        self.floating_dock_staged = false;
        self.sync_editor_readonly(cx);
        cx.notify();
        focus
    }
    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || !self.mount.is_current() { return; }
        if !self.rehosting && self.popout && self.gesture_open.is_some() {
            if !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
                || host::HostAuthority::capture(self, window, cx).is_none() { return; }
            let Some(origin) = self.gesture_open.take() else { return; };
            if !self.root.upgrade().is_some_and(|root| origin.current(root.read(cx), cx)) { return; }
            self.select_section(origin.section, window, cx);
            self.wake_pending_read(window, cx);
        }
        self.sync_editor_readonly(cx);
        if self.pipelines.review.is_some() {
            self.post_transition_focus = None;
            self.recovery_focus_target = None;
            self.pipelines.focus_review(window, cx);
        } else if self.review.is_some() {
            self.post_transition_focus = None;
            self.recovery_focus_target = None;
            self.review_cancel_focus.focus(window, cx);
        } else if let Some(target) = self.post_transition_focus.take()
            && transfer::focus_target(self, target, window, cx)
        {
            return;
        } else if let Some(target) = self.recovery_focus_target.take()
            && transfer::focus_target(self, target, window, cx)
        {
            return;
        } else {
            self.focus_section(window, cx);
        }
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        let selected = if self.pipelines.review.is_some() {
            self.pipelines.review_cancel_is_focused(window)
        } else if self.review.is_some() {
            self.review_cancel_focus.is_focused(window)
        } else {
            match self.section {
                Section::Modify => self.source.focus_handle(cx).is_focused(window),
                Section::Templates => self.sections.template_filter.focus_handle(cx).is_focused(window),
                Section::SavedPipelines => self.sections.pipeline_filter.focus_handle(cx).is_focused(window),
                Section::Help => self.sections.help_filter.focus_handle(cx).is_focused(window),
                Section::ManageTemplates | Section::ManagePipelines => self.focus.is_focused(window),
            }
        };
        selected
            || self.focus.is_focused(window)
            || self.focus.contains_focused(window, cx)
            || self.floating_resize_focus.is_focused(window)
    }
    pub(super) fn after_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || host::HostAuthority::capture(self, window, cx).is_none() {
            return;
        }
        if self.recovery_focus_target.is_none() {
            self.focus_host(window, cx);
        }
        self.wake_pending_read(window, cx);
        if !self.rehosting {
            self.floating_dock_staged = false;
        }
    }
    pub(super) fn wake_pending_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wake_dock_reveal(window, cx);
        if !window.is_window_active() || self.rehosting || host::HostAuthority::capture(self, window, cx).is_none() {
            return;
        }
        if self.runtime.is_none() {
            let ready = self.root.upgrade().and_then(|root| {
                let root = root.read(cx);
                root.clipboard_modify_startup.runtime.clone()
                    .map(|runtime| (runtime, root.clipboard_modify_startup.diagnostic.clone()))
            });
            if let Some((runtime, diagnostic)) = ready {
                self.install_startup(runtime, diagnostic, window, cx);
            }
        }
        if queued_read_can_start(self.queued_read, self.reading, self.runtime.is_some()) {
            if let Some(initial) = self.queued_read.take() {
                self.read_source(initial, window, cx);
            }
        }
    }
    fn queue_dock_reveal(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.popout {
            self.pending_dock_reveal = Some(self.mount.clone());
            self.wake_dock_reveal(window, cx);
        }
    }
    fn wake_dock_reveal(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(receipt) = self.pending_dock_reveal.as_ref() else { return; };
        if !dock_reveal_is_current(receipt, &self.mount, self.popout) {
            self.pending_dock_reveal = None;
            return;
        }
        if !window.is_window_active()
            || host::HostAuthority::capture(self, window, cx).is_none()
            || self
                .dock_reveal_scheduled
                .as_ref()
                .is_some_and(|scheduled| scheduled.matches(receipt))
        {
            return;
        }
        let receipt = receipt.clone();
        let id = window.window_handle().window_id();
        let root = self.root.clone();
        let weak = cx.entity().downgrade();
        self.dock_reveal_scheduled = Some(receipt.clone());
        window.defer(cx, move |window, app| {
            let raised = root
                .update(app, |root, cx| {
                    root.raise_clipboard_modify_workspace_for_receipt(&receipt, id, window, cx)
                })
                .unwrap_or(false);
            let _ = weak.update(app, |view, cx| {
                if !receipt.is_current() || !receipt.matches(&view.mount) {
                    return;
                }
                if view
                    .dock_reveal_scheduled
                    .as_ref()
                    .is_some_and(|scheduled| scheduled.matches(&receipt))
                {
                    view.dock_reveal_scheduled = None;
                }
                if floating_content_reveal_is_current(&receipt, &view.mount, view.popout, raised) {
                    view.active_body_scroll_handle().scroll_to_top_of_item(0);
                    view.pending_dock_reveal = None;
                    cx.notify();
                }
            });
        });
    }
    fn schedule_review_workspace_reveal(
        &self,
        review_id: u64,
        visibility_revision: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.popout
            || self.rehosting
            || !self.review.as_ref().is_some_and(|review| review.id == review_id)
            || !window.is_window_active()
            || !host::HostAuthority::capture(self, window, cx)
                .is_some_and(|authority| authority.visibility_revision() == visibility_revision)
            || !self.review_cancel_focus.is_focused(window)
        {
            return;
        }
        let receipt = self.mount.clone();
        let expected_cancel_focus = self.review_cancel_focus.clone();
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let visibility = root_entity.read(cx).root_visibility.clone();
        if visibility.request_revision.load(Ordering::Acquire) != visibility_revision {
            return;
        }
        let id = window.window_handle().window_id();
        let root = self.root.clone();
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let eligible = weak
                .update(app, |view, _| {
                    review_reveal_authority_is_current(
                        &receipt,
                        &view.mount,
                        view.popout,
                        view.rehosting,
                        review_id,
                        view.review.as_ref().map(|review| review.id),
                        visibility_revision,
                        visibility.request_revision.load(Ordering::Acquire),
                        expected_cancel_focus.is_focused(window),
                        view.review_cancel_focus.is_focused(window),
                    )
                })
                .unwrap_or(false);
            if !eligible {
                return;
            }
            let raised = root
                .update(app, |root, cx| {
                    root.raise_clipboard_modify_workspace_for_review(
                        &receipt,
                        visibility_revision,
                        id,
                        cx,
                    )
                })
                .unwrap_or(false);
            if raised {
                let _ = weak.update(app, |view, cx| {
                    if review_content_reveal_is_current(
                        &receipt,
                        &view.mount,
                        view.popout,
                        view.rehosting,
                        review_id,
                        view.review.as_ref().map(|review| review.id),
                        visibility_revision,
                        visibility.request_revision.load(Ordering::Acquire),
                        expected_cancel_focus.is_focused(window),
                        view.review_cancel_focus.is_focused(window),
                        raised,
                    )
                    {
                        view.active_body_scroll_handle().scroll_to_top_of_item(0);
                        cx.notify();
                    }
                });
            }
        });
    }
    fn request_rehost(&mut self, popout: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pumping || self.preview.is_active() {
            self.feedback = Some("Wait for the current Clipboard Modify preview before changing windows.".into());
            cx.notify();
            return false;
        }
        if !rehost_idle(self.open, self.rehosting, self.reading, self.effect_pending.is_some(), self.management.pending.is_some(), self.popout == popout) || window.has_active_dialog(cx)
            || !window.is_window_active() || host::HostAuthority::capture(self, window, cx).is_none() {
            if self.effect_pending.is_some() || self.management.pending.is_some() || self.reading {
                self.feedback = Some("Wait for the current Clipboard Modify operation to finish before changing windows.".into());
                cx.notify();
            }
            return false;
        }
        if let Err(error) = transfer::source_eligibility(self, cx) {
            self.feedback = Some(error);
            cx.notify();
            return false;
        }
        let Some(native) = self.native else { return false; };
        let Some(root) = self.root.upgrade() else { return false; };
        let visibility_revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = Some(hash_dock::Gesture { source: native, foreground_authorized: true, visibility_revision });
        let receipt = self.mount.clone();
        self.stage_rehost(window, cx);
        let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_clipboard_modify_rehost(popout, gesture, receipt, cx)); }).detach();
        true
    }
    fn stage_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transition_focus_hint = transfer::focused_target(self, window, cx);
        self.rehosting = true;
        self.floating_dock_staged = false;
        self.pending_dock_reveal = None;
        self.dock_reveal_scheduled = None;
        self.rehost_readonly = true;
        self.sync_editor_readonly(cx);
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.focus.focus(window, cx);
        cx.notify();
    }
    pub(super) fn shutdown_host(&mut self) {
        self.open = false;
        self.settings_transfer = None;
        self.gesture_open = None;
        self.pending_editor_transfer = None;
        self.lost_source_recovery_failed = false;
        self.transition_focus_hint = None;
        self.post_transition_focus = None;
        self.recovery_focus_target = None;
        self.pending_dock_reveal = None;
        self.dock_reveal_scheduled = None;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.owner.retire();
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_authority.fetch_add(1, Ordering::AcqRel);
        self.effect_epoch.fetch_add(1, Ordering::AcqRel);
        self.queued_read = None;
        self.initial_read_started = false;
        self.resolved = false;
        self.reset_resolved = false;
        self.reset_source.clear();
        self.stages.clear();
        self.management.clear();
        self.pipelines.clear();
        self.review = None;
        self.picker = None;
        self.large_allowed = false;
        self.feedback = None;
        self.preview.cancel_and_invalidate();
        self.pump_epoch = self.pump_epoch.wrapping_add(1);
        self.pumping = false;
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount.is_current() && self.host.window_id() == id
    }
    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.source.read(cx).value().to_string();
        let stages: Vec<_> = self.stages.iter().map(|stage| (stage.id, stage.spec.clone())).collect();
        if let Some(pending) = self.pending_editor_transfer.as_ref() {
            let target_popout = if host.window_id() == pending.source_window {
                Some(pending.source_popout)
            } else if pending.destination_window.is_none_or(|id| id == host.window_id()) {
                Some(pending.target_popout)
            } else {
                None
            };
            if let Some(target_popout) = target_popout {
                transfer::stage_outer_scroll(
                    if target_popout {
                        &self.popout_body_scroll
                    } else {
                        &self.floating_body_scroll
                    },
                    pending.outer_scroll_offset,
                );
            }
        }
        let was_pumping = self.pumping;
        self.pump_epoch = self.pump_epoch.wrapping_add(1);
        self.pumping = false;
        self.mount = self.owner.attach();
        self.dock_reveal_scheduled = None;
        self.host = host;
        self.native = native;
        self.floating_resize_focus = cx.focus_handle();
        self.focus = cx.focus_handle();
        self.review_focus = cx.focus_handle();
        self.review_cancel_focus = cx.focus_handle();
        self.apply_focus = cx.focus_handle();
        self.apply_close_focus = cx.focus_handle();
        self.copy_focus = cx.focus_handle();
        self.source = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).placeholder("Source text"));
        self.source.update(cx, |input, cx| input.set_value(source, window, cx));
        self._source_sub = Self::subscribe_source(&self.source, self.mount.clone(), self.section_revision, cx);
        self.stages = stages.into_iter().map(|(id, spec)| self.build_stage_for(StageOwner::Modify, id, spec, window, cx)).collect();
        self.sections.remount(window, cx);
        manage::remount(self, window, cx);
        pipelines::remount(self, window, cx);
        self.sync_editor_readonly(cx);
        if self.provisional_gesture_open.is_none() { self.focus.focus(window, cx); }
        if was_pumping { self.pump(cx); }
        cx.notify();
    }

    pub(super) fn begin_editor_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
        target_popout: bool,
    ) -> Result<Option<u64>, String> {
        if self.pending_editor_transfer.is_some()
            || !transfer::transition_admitted(
                source.is_current() && source.matches(&self.mount),
                self.rehosting && self.popout != target_popout,
                self.effect_pending.is_some() || self.reading || self.management.pending.is_some(),
                self.pumping || self.preview.is_active(),
            )
        {
            return Err("Clipboard Modify is busy or its source host changed before the editor transfer began.".into());
        }
        self.editor_transfer_serial = self.editor_transfer_serial.wrapping_add(1).max(1);
        let ticket = self.editor_transfer_serial;
        self.pending_editor_transfer = Some(transfer::PendingTransfer {
            ticket,
            source_mount: source.clone(),
            source_window: self.host.window_id(),
            source_native: self.native,
            source_popout: self.popout,
            target_popout,
            outer_scroll_offset: self.active_body_scroll_handle().offset(),
            source: transfer::controls(self),
            destination_mount: None,
            destination_window: None,
            prepared: None,
            focus: self.transition_focus_hint.take(),
        });
        self.lost_source_recovery_failed = false;
        Ok(Some(ticket))
    }

    pub(super) fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        let Some(pending) = self.pending_editor_transfer.as_ref() else {
            return Err("Clipboard Modify's editor transfer was superseded before destination preparation.".into());
        };
        let source_host_current = self.root.upgrade().is_some_and(|root| {
            transfer_source_host_current(root.read(cx), pending)
        });
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || pending.source_window == window.window_handle().window_id()
            || pending.source_popout == target_popout
            || !source_host_current
            || pending.target_popout != target_popout
            || !destination.is_current()
            || !destination.matches(&self.mount)
            || window.window_handle().window_id() != self.host.window_id()
            || self.popout != target_popout
            || self.native != native
            || !self.rehosting
            || pending.destination_mount.is_some()
        {
            return Err("Clipboard Modify's source, destination, or transition changed during editor preparation.".into());
        }
        let prepared = transfer::prepare(&pending.source, &transfer::controls(self), cx)?;
        let Some(pending) = self.pending_editor_transfer.as_mut() else {
            return Err("Clipboard Modify's editor transfer was superseded during preparation.".into());
        };
        pending.destination_mount = Some(destination.clone());
        pending.destination_window = Some(window.window_handle().window_id());
        pending.prepared = Some(prepared);
        Ok(())
    }

    pub(super) fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        let Some(pending) = self.pending_editor_transfer.as_ref() else {
            return Err("Clipboard Modify's editor transfer no longer has its source controls.".into());
        };
        let root = self.root.upgrade().ok_or_else(|| "The launcher window is unavailable.".to_owned())?;
        let root = root.read(cx);
        let current_revision = root.root_visibility.request_revision.load(Ordering::Acquire);
        let source_host_current = transfer_source_host_current(&root, pending);
        let visible_foreground = native.is_some_and(|native| {
            let exact_native_foreground = current_foreground_identity() == Some(native.identity);
            native_window_is_valid(native)
                && transfer::destination_activation_current(
                    target_popout,
                    exact_native_foreground,
                    window.is_window_active(),
                )
                && (if target_popout {
                    root.clipboard_modify_popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == window.window_handle().window_id()
                            && popup.native == Some(native)
                    })
                } else {
                    root.root_window.is_some_and(|root_window| {
                        root_window.window_id() == window.window_handle().window_id()
                    }) && root.native_window == Some(native)
                })
                && json_utility::native_host_current(
                    &root.root_visibility,
                    current_revision,
                    Some(native),
                    target_popout,
                )
        });
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || pending.source_popout == target_popout
            || !source_host_current
            || pending.source_window == window.window_handle().window_id()
            || pending.target_popout != target_popout
            || pending.destination_window != Some(window.window_handle().window_id())
            || pending.destination_mount.as_ref().is_none_or(|expected| !expected.matches(destination))
            || !destination.is_current()
            || !destination.matches(&self.mount)
            || self.host.window_id() != window.window_handle().window_id()
            || self.popout != target_popout
            || self.native != native
            || !self.rehosting
            || !visible_foreground
            || self.settings_origin().is_some_and(|origin| !origin.retained(root, cx))
        {
            return Err("Clipboard Modify's destination is not the exact visible, foreground host for this editor transfer.".into());
        }
        let prepared = self
            .pending_editor_transfer
            .as_mut()
            .and_then(|pending| pending.prepared.take())
            .ok_or_else(|| {
                "Clipboard Modify's native editor transfer was not completely prepared."
                    .to_owned()
            })?;
        let validated = transfer::validate(prepared, cx)?;
        transfer::apply(validated, cx)?;
        let Some(pending) = self.pending_editor_transfer.take() else {
            return Err("Clipboard Modify's editor transfer was superseded after validation.".into());
        };
        self.post_transition_focus = pending.focus;
        self.recovery_focus_target = None;
        if let Some(transfer) = &self.settings_transfer {
            transfer.plan.settle_read(&mut self.queued_read, InitialReadPoint::TransferCommitted);
        }
        Ok(())
    }

    pub(super) fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        let (source_controls, focus) = {
            let Some(pending) = self.pending_editor_transfer.as_ref() else {
                return Err("Clipboard Modify's retained source editors are unavailable for rollback.".into());
            };
            let source_host_current = self.root.upgrade().is_some_and(|root| {
                transfer_source_host_current(root.read(cx), pending)
            });
            if !transfer::rollback_authorized(
                pending.ticket == ticket,
                pending.source_mount.matches(source),
                source_host_current,
                pending.source_window == window.window_handle().window_id(),
                restored.is_current(),
                restored.matches(&self.mount)
                    && self.host.window_id() == window.window_handle().window_id(),
                self.popout == pending.source_popout,
            ) {
                return Err("Clipboard Modify's exact original host could not be restored after the transition.".into());
            }
            (pending.source.clone(), pending.focus)
        };
        transfer::restore_controls(self, &source_controls, cx)?;
        self.pending_editor_transfer = None;
        self.lost_source_recovery_failed = false;
        self.post_transition_focus = focus;
        self.recovery_focus_target = None;
        self.sync_editor_readonly(cx);
        self.feedback = Some("Clipboard Modify kept its original editor state because the new host could not be accepted.".into());
        cx.notify();
        Ok(())
    }

    pub(super) fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        source_host_lost: bool,
        source_native: Option<NativeWindow>,
        destination_native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(ticket) = ticket else { return Ok(false); };
        let source_is_gone = source_native
            .map(|native| !native_window_is_valid(native))
            .unwrap_or(!cfg!(windows));
        let root_current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.root_window.is_some_and(|root_window| {
                root_window.window_id() == window.window_handle().window_id()
            }) && root.native_window == destination_native
                && root.clipboard_modify_popup.is_none()
                && root.clipboard_modify_view.as_ref().is_some_and(|view| {
                    view.entity_id() == cx.entity().entity_id()
                })
                && !root.restart_admission.is_fenced()
                && destination_native
                    .map(native_window_is_valid)
                    .unwrap_or(!cfg!(windows))
        });
        let Some(pending) = self.pending_editor_transfer.take() else {
            return self.defer_lost_source_recovery(
                "Clipboard Modify has no retained editor transfer to recover.",
                cx,
            );
        };
        let authorized = {
            let authorized = transfer::lost_source_recovery_authorized(
                pending.ticket == ticket,
                pending.source_mount.matches(source),
                source_host_lost && source_is_gone,
                pending.source_native == source_native,
                pending.destination_window.is_none_or(|id| {
                    id == window.window_handle().window_id()
                }),
                destination.is_current() && destination.matches(&self.mount),
                !self.popout
                    && self.native == destination_native
                    && self.host.window_id() == window.window_handle().window_id()
                    && root_current,
                self.rehosting && pending.source_popout && !pending.target_popout,
            );
            authorized
        };
        if !authorized {
            self.pending_editor_transfer = Some(pending);
            return self.defer_lost_source_recovery(
                "Clipboard Modify could not verify the exact attached destination for its retained editor state.",
                cx,
            );
        }
        let source_controls = pending.source.clone();
        let focus = pending.focus;
        let prepared = transfer::prepare(&source_controls, &transfer::controls(self), cx)
            .and_then(|pairs| transfer::validate(pairs, cx))
            .and_then(|pairs| transfer::apply(pairs, cx));
        if let Err(error) = prepared {
            self.pending_editor_transfer = Some(pending);
            return self.defer_lost_source_recovery(&error, cx);
        }
        drop(pending);
        self.post_transition_focus = None;
        self.recovery_focus_target = focus;
        self.pending_editor_transfer = None;
        self.lost_source_recovery_failed = false;
        self.settings_transfer = None;
        self.rehosting = false;
        self.floating_dock_staged = false;
        self.rehost_readonly = false;
        self.sync_editor_readonly(cx);
        self.feedback = Some(
            "Clipboard Modify restored its retained editor state to the launcher after the original window closed.".into(),
        );
        cx.notify();
        Ok(true)
    }

    fn defer_lost_source_recovery<T>(
        &mut self,
        error: &str,
        cx: &mut Context<Self>,
    ) -> Result<T, String> {
        self.lost_source_recovery_failed = true;
        self.feedback = Some(format!(
            "Clipboard Modify kept the original editor state for retry: {error}"
        ));
        cx.notify();
        Err(error.to_owned())
    }

    fn retry_lost_source_editor_transfer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_editor_transfer.as_ref() else { return; };
        let ticket = pending.ticket;
        let source = pending.source_mount.clone();
        let source_native = pending.source_native;
        let destination = self.mount.clone();
        let native = self.native;
        let _ = self.recover_lost_source_editor_transfer(
            Some(ticket),
            &source,
            &destination,
            true,
            source_native,
            native,
            window,
            cx,
        );
    }

    pub(super) fn cancel_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) -> bool {
        let Some(ticket) = ticket else { return true; };
        let Some(pending) = self.pending_editor_transfer.as_ref() else { return false; };
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || !source.is_current()
            || !source.matches(&self.mount)
        {
            return false;
        }
        let Some(pending) = self.pending_editor_transfer.take() else { return false; };
        self.lost_source_recovery_failed = false;
        self.post_transition_focus = pending.focus;
        self.recovery_focus_target = None;
        true
    }

    pub(super) fn set_transfer_feedback(&mut self, message: String, cx: &mut Context<Self>) {
        self.feedback = Some(message);
        cx.notify();
    }
    fn defer_initial_read(&mut self, cx: &mut Context<Self>) {
        if !self.open || !self.mount.is_current() || self.initial_read_started {
            return;
        }
        if self.queued_read.is_none() {
            self.queued_read = Some(true);
        }
        self.feedback =
            Some("Clipboard was not loaded; activate this window and reopen the section.".into());
        cx.notify();
    }
    fn defer_explicit_read(&mut self, cx: &mut Context<Self>) {
        if !self.open || !self.mount.is_current() {
            return;
        }
        self.queued_read = Some(false);
        self.feedback = Some(
            "Clipboard reload is waiting; activate this window and reopen the section.".into(),
        );
        cx.notify();
    }
    pub(super) fn startup_failed(&mut self, cx: &mut Context<Self>) {
        self.queued_read = None;
        self.feedback = Some("Clipboard Modify could not be initialized.".into());
        cx.notify();
    }
    pub(super) fn startup_delivery_failed(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.feedback =
                Some("Clipboard Modify is ready; reopen the section to continue.".into());
        }
        cx.notify();
    }
    pub(super) fn install_startup(
        &mut self,
        runtime: ClipboardModifyRuntime,
        diagnostic: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.runtime.is_some() {
            return;
        }
        self.catalog = Some(runtime.catalog_snapshot());
        self.runtime = Some(runtime);
        self.catalog_feedback = diagnostic;
        if self.feedback.as_deref() == Some("Loading Clipboard Modify settings…") {
            self.feedback = None;
        }
        if self.open {
            if self.section == Section::ManageTemplates {
                manage::ensure_templates(self, window, cx);
            }
            if self.section == Section::ManagePipelines {
                pipelines::ensure(self, window, cx);
            }
            if self.resolved {
                self.schedule(cx);
            }
            if !self.rehosting { if let Some(initial) = self.queued_read.take() {
                let receipt = self.mount.clone();
                let source_revision = self.source_revision;
                let weak = cx.entity().downgrade();
                window.defer(cx, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if !view.open
                            || !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || view.source_revision != source_revision
                        {
                            return;
                        }
                        if !window.is_window_active() {
                            if initial {
                                view.defer_initial_read(cx);
                            } else {
                                view.defer_explicit_read(cx);
                            }
                            return;
                        }
                        view.read_source(initial, window, cx);
                    });
                });
            } }
        }
        cx.notify();
    }
    fn subscribe_source(
        source: &Entity<TextareaState>,
        receipt: utility_mount::MountReceipt,
        section_revision: u64,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(
            source,
            move |view: &mut Self, input: Entity<TextareaState>, event: &InputEvent, cx| {
                if receipt.is_current()
                    && receipt.matches(&view.mount)
                    && view.open
                    && view.section == Section::Modify
                    && view.section_revision == section_revision
                    && input.entity_id() == view.source.entity_id()
                    && matches!(event, InputEvent::Change)
                {
                    view.retire_effect_for_edit(cx);
                    view.source_revision = view.source_revision.wrapping_add(1);
                    view.read_revision = view.read_revision.wrapping_add(1);
                    view.read_authority.fetch_add(1, Ordering::AcqRel);
                    view.queued_read = None;
                    view.resolved = true;
                    view.large_allowed = false;
                    view.schedule(cx);
                }
            },
        )
    }
    fn subscribe_stage(
        owner: StageOwner,
        id: u64,
        inputs: [&Entity<TextareaState>; 5],
        receipt: utility_mount::MountReceipt,
        section_revision: u64,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        inputs
            .into_iter()
            .zip([
                Arg::Prefix,
                Arg::Suffix,
                Arg::Name,
                Arg::Language,
                Arg::Separator,
            ])
            .map(|(input, arg)| {
                let receipt = receipt.clone();
                cx.subscribe(
                    input,
                    move |view: &mut Self, input: Entity<TextareaState>, event: &InputEvent, cx| {
                        if !view.open
                            || !stage_receipt_current(
                                owner,
                                view.section,
                                section_revision,
                                view.section_revision,
                                receipt.is_current() && receipt.matches(&view.mount),
                            )
                            || !matches!(event, InputEvent::Change)
                        {
                            return;
                        }
                        let value = input.read(cx).value().to_string();
                        let stage = match owner {
                            StageOwner::Modify => view.stages.iter().find(|stage| stage.id == id),
                            StageOwner::Pipeline(row) => view.pipelines.stage(row, id),
                        };
                        let Some(stage) = stage else {
                            return;
                        };
                        let current = match arg {
                            Arg::Prefix => &stage.prefix,
                            Arg::Suffix => &stage.suffix,
                            Arg::Name => &stage.name,
                            Arg::Language => &stage.language,
                            Arg::Separator => &stage.separator,
                        };
                        if current.entity_id() != input.entity_id() {
                            return;
                        }
                        view.retire_effect_for_edit(cx);
                        let stage = match owner {
                            StageOwner::Modify => {
                                view.stages.iter_mut().find(|stage| stage.id == id)
                            }
                            StageOwner::Pipeline(row) => view.pipelines.stage_mut(row, id),
                        };
                        let Some(stage) = stage else {
                            return;
                        };
                        let arguments = &mut stage.spec.arguments;
                        let field = match arg {
                            Arg::Prefix => &mut arguments.prefix,
                            Arg::Suffix => &mut arguments.suffix,
                            Arg::Name => &mut arguments.name,
                            Arg::Language => &mut arguments.language,
                            Arg::Separator => &mut arguments.separator,
                        };
                        *field = Some(value);
                        match owner {
                            StageOwner::Modify => view.changed(cx),
                            StageOwner::Pipeline(_) => {
                                view.management.authority.fetch_add(1, Ordering::AcqRel);
                                view.pipelines.changed();
                                view.preview.cancel_and_invalidate();
                                cx.notify();
                            }
                        }
                    },
                )
            })
            .collect()
    }
    pub(super) fn retire_read_for_effect(&mut self) {
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_authority.fetch_add(1, Ordering::AcqRel);
        self.queued_read = None;
    }
    pub(super) fn launcher_effect_settled(&mut self, cx: &mut Context<Self>) {
        if self.feedback.as_deref() == Some(LAUNCHER_EFFECT_WAIT) {
            self.feedback = None;
        }
        cx.notify();
    }
    fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>, native: Option<NativeWindow>, admission: Arc<RestartAdmission>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let floating_workspace_key = floating_key_for_receipt(&mount);
        let source = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 14)
                .placeholder("Source text")
        });
        let source_sub = Self::subscribe_source(&source, mount.clone(), 0, cx);
        Self {
            open: false,
            popout: false,
            rehosting: false,
            settings_transfer: None,
            gesture_open: None,
            provisional_gesture_open: None,
            floating_dock_staged: false,
            rehost_readonly: false,
            pending_dock_reveal: None,
            dock_reveal_scheduled: None,
            presentation_error: None,
            geometry_error: None,
            host: window.window_handle(),
            native,
            activation_revision: Arc::new(AtomicU64::new(0)),
            root,
            admission,
            owner,
            mount,
            pending_editor_transfer: None,
            lost_source_recovery_failed: false,
            editor_transfer_serial: 0,
            transition_focus_hint: None,
            post_transition_focus: None,
            recovery_focus_target: None,
            floating_workspace_key,
            floating_body_scroll: ScrollHandle::new(),
            popout_body_scroll: ScrollHandle::new(),
            floating_resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            review_focus: cx.focus_handle(),
            review_cancel_focus: cx.focus_handle(),
            apply_focus: cx.focus_handle(),
            apply_close_focus: cx.focus_handle(),
            copy_focus: cx.focus_handle(),
            effect_epoch: Arc::new(AtomicU64::new(0)),
            effect_pending: None,
            effect_serial: 0,
            review: None,
            review_serial: 0,
            source,
            reset_source: String::new(),
            source_revision: 0,
            read_revision: 0,
            read_authority: Arc::new(AtomicU64::new(0)),
            reading: false,
            initial_read_started: false,
            active_read: None,
            queued_read: None,
            resolved: false,
            reset_resolved: false,
            stages: Vec::new(),
            next_stage: 0,
            selected_stage_operation: OperationId::Uppercase,
            picker: None,
            stage_revision: 0,
            section: Section::Modify,
            section_revision: 0,
            sections: sections::SectionState::new(window, cx),
            management: manage::Management::default(),
            pipelines: pipelines::PipelineManagement::new(cx),
            catalog: None,
            runtime: None,
            preview: PreviewCoordinator::default(),
            preview_editor: None,
            pumping: false,
            pump_epoch: 0,
            wrap: true,
            large_allowed: false,
            catalog_feedback: None,
            feedback: None,
            _source_sub: source_sub,
        }
    }
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            if self.pipelines.review.is_some() {
                self.pipelines.focus_review(window, cx);
            } else if self.review.is_some() && self.effect_pending.is_none() {
                self.review_cancel_focus.focus(window, cx);
            } else if self.effect_pending.is_some() {
                self.focus.focus(window, cx);
            } else {
                self.focus_section(window, cx);
            }
            return;
        }
        if !self.mount.is_current() {
            self.mount = self.owner.attach();
            self.floating_workspace_key = floating_key_for_receipt(&self.mount);
            let source = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 14)
                    .placeholder("Source text")
            });
            self._source_sub =
                Self::subscribe_source(&source, self.mount.clone(), self.section_revision, cx);
            self.source = source;
            self.focus = cx.focus_handle();
            self.review_focus = cx.focus_handle();
            self.review_cancel_focus = cx.focus_handle();
            self.apply_focus = cx.focus_handle();
            self.apply_close_focus = cx.focus_handle();
            self.copy_focus = cx.focus_handle();
            self.floating_resize_focus = cx.focus_handle();
        }
        self.open = true;
        self.sync_editor_readonly(cx);
        self.focus_section(window, cx);
    }
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if !self.resolved {
            self.preview.cancel_and_invalidate();
            cx.notify();
            return;
        }
        let text = self.source.read(cx).value().to_string();
        let Some(catalog) = self.catalog.clone() else {
            self.preview.cancel_and_invalidate();
            cx.notify();
            return;
        };
        if text.len() > LARGE_SOURCE && !self.large_allowed {
            self.preview.cancel_and_invalidate();
            cx.notify();
            return;
        }
        let intent = match self.section {
            Section::Modify => Some(ClipboardModifyIntent::Stages(
                self.stages.iter().map(|stage| stage.spec.clone()).collect(),
            )),
            Section::Templates => self
                .sections
                .template
                .as_ref()
                .map(|name| ClipboardModifyIntent::ApplyTemplate { name: name.clone() }),
            Section::SavedPipelines => self
                .sections
                .pipeline
                .as_ref()
                .map(|name| ClipboardModifyIntent::ApplySavedPipeline { name: name.clone() }),
            _ => None,
        };
        let Some(intent) = intent else {
            self.preview.cancel_and_invalidate();
            cx.notify();
            return;
        };
        self.preview.request(text, intent, catalog);
        self.pump(cx);
        cx.notify();
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.stage_revision = self.stage_revision.wrapping_add(1);
        self.schedule(cx);
    }
    fn pump(&mut self, cx: &mut Context<Self>) {
        if self.pumping {
            return;
        }
        self.pumping = true;
        self.pump_epoch = self.pump_epoch.wrapping_add(1);
        let epoch = self.pump_epoch;
        let receipt = self.mount.clone();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let more = view
                    .update(cx, |view, cx| {
                        if !pump_is_current(
                            epoch,
                            view.pump_epoch,
                            view.open,
                            &receipt,
                            &view.mount,
                        ) {
                            return false;
                        }
                        view.preview.tick();
                        let more = view.preview.is_active();
                        if !more {
                            view.pumping = false;
                        }
                        cx.notify();
                        more
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }
    fn read_source(&mut self, initial: bool, window: &mut Window, cx: &mut Context<Self>) {
        let initial = effective_read_intent(initial, self.queued_read);
        if !self.open || (initial && self.initial_read_started) || !self.mount.is_current() {
            return;
        }
        if self.blocked() || window.has_active_dialog(cx) || !window.is_window_active() {
            if initial {
                self.defer_initial_read(cx);
            } else {
                self.defer_explicit_read(cx);
            }
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root_state = root.read(cx);
        if root_state.external_launch.clipboard_effect_pending() {
            if initial {
                self.defer_initial_read(cx);
            } else {
                self.defer_explicit_read(cx);
            }
            self.feedback = Some(LAUNCHER_EFFECT_WAIT.into());
            cx.notify();
            return;
        }
        if self.runtime.is_none() {
            if root_state.clipboard_modify_startup.pending {
                if initial {
                    if self.queued_read.is_none() {
                        self.queued_read = Some(true);
                    }
                } else {
                    self.queued_read = Some(false);
                }
                self.feedback = Some("Loading Clipboard Modify settings…".into());
            } else {
                self.feedback = Some("Clipboard Modify could not be initialized.".into());
            }
            cx.notify();
            return;
        }
        if !root_state
            .clipboard_modify_view
            .as_ref()
            .is_some_and(|current| current.entity_id() == cx.entity().entity_id())
        {
            return;
        }
        let Some(host_authority) = host::HostAuthority::capture(self, window, cx) else {
            if initial {
                self.defer_initial_read(cx);
            } else {
                self.defer_explicit_read(cx);
            }
            return;
        };
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_authority.fetch_add(1, Ordering::AcqRel);
        if self.reading {
            if initial {
                if self.queued_read.is_none() {
                    self.queued_read = Some(true);
                }
            } else {
                self.queued_read = Some(false);
            }
            return;
        }
        let admission = root_state.restart_admission.clone();
        let Some(permit) = admission.admit() else {
            if initial {
                self.defer_initial_read(cx);
            } else {
                self.defer_explicit_read(cx);
            }
            return;
        };
        let initial = begin_read_intent(initial, &mut self.queued_read);
        self.initial_read_started = true;
        let mount = self.mount.clone();
        let request = self.read_revision;
        let read_authority = self.read_authority.clone();
        let expected_authority = read_authority.load(Ordering::Acquire);
        let source_revision = self.source_revision;
        let publication_host = host_authority.clone();
        let worker_host = host_authority.clone();
        self.reading = true;
        self.active_read = Some(request);
        self.feedback = None;
        let task = cx.background_executor().spawn(async move {
            let result = if read_authority.load(Ordering::Acquire) == expected_authority
                && worker_host.current()
            {
                ReadWork::Attempted(
                    runtime::clipboard_service()
                        .read_text_for_modify_once()
                        .map_err(redacted_read_error),
                )
            } else {
                ReadWork::NotStarted
            };
            result
        });
        let host = host_authority.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let not_started = matches!(&result, ReadWork::NotStarted);
            let Some(view) = weak.upgrade() else {
                return;
            };
            let delivery_mount = mount.clone();
            let result_update = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.active_read != Some(request) {
                    return;
                }
                view.active_read = None;
                view.reading = false;
                view.clear_block_wait(cx);
                let exact = read_result_current(
                    view.open,
                    &delivery_mount,
                    &view.mount,
                    request,
                    view.read_revision,
                    source_revision,
                    view.source_revision,
                );
                let rearmed =
                    deferred_read_after_worker(initial, not_started, exact, view.queued_read);
                if let Some(initial) = rearmed {
                    if initial {
                        view.initial_read_started = false;
                        view.defer_initial_read(cx);
                    } else {
                        view.defer_explicit_read(cx);
                    }
                }
                let current = exact && window.is_window_active() && publication_host.current();
                if current {
                    match result {
                        ReadWork::NotStarted => {}
                        ReadWork::Attempted(Ok(text)) => {
                            view.reset_source = text.clone();
                            view.reset_resolved = true;
                            view.resolved = true;
                            view.large_allowed = false;
                            view.source_revision = view.source_revision.wrapping_add(1);
                            view.source
                                .update(cx, |input, cx| input.set_value(text, window, cx));
                            if initial {
                                if view.section == Section::Modify {
                                    view.preview.cancel_and_invalidate();
                                    cx.notify();
                                } else {
                                    view.schedule(cx);
                                }
                            } else {
                                view.schedule(cx);
                            }
                        }
                        ReadWork::Attempted(Err(error)) => {
                            view.feedback = Some(error);
                            cx.notify();
                        }
                    }
                }
                if rearmed.is_none() {
                    if let Some(next_initial) = view.queued_read.take() {
                        if view.open {
                            view.read_source(next_initial, window, cx);
                        }
                    }
                }
                cx.notify();
            });
            if result_update.is_err() {
                let _ = view.update(cx, |view, cx| {
                    if view.active_read == Some(request) {
                        view.active_read = None;
                        view.reading = false;
                        view.clear_block_wait(cx);
                        let exact = read_result_current(
                            view.open,
                            &mount,
                            &view.mount,
                            request,
                            view.read_revision,
                            source_revision,
                            view.source_revision,
                        );
                        if let Some(initial) = deferred_read_after_worker(
                            initial,
                            not_started,
                            exact,
                            view.queued_read,
                        ) {
                            if initial {
                                view.initial_read_started = false;
                                view.defer_initial_read(cx);
                            } else {
                                view.defer_explicit_read(cx);
                            }
                        } else if view.open {
                            view.feedback = Some("Clipboard read could not be delivered.".into());
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
    fn add_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let op = self.selected_stage_operation;
        if !catalog::operation_by_id(op).is_some_and(|info| info.pipeline_available) {
            return;
        }
        self.next_stage = self.next_stage.wrapping_add(1);
        let id = self.next_stage;
        let stage = self.build_stage(id, op, window, cx);
        self.stages.push(stage);
        self.changed(cx);
    }
    fn build_stage(
        &self,
        id: u64,
        op: OperationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StageEditor {
        self.build_stage_for(
            StageOwner::Modify,
            id,
            StageSpec {
                operation: op,
                arguments: StageArguments::default(),
            },
            window,
            cx,
        )
    }
    fn build_stage_for(
        &self,
        owner: StageOwner,
        id: u64,
        spec: StageSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StageEditor {
        let prefix = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Prefix")
        });
        let suffix = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Suffix")
        });
        let name = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Name")
        });
        let language = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Language")
        });
        let separator = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Separator")
        });
        for (input, value) in [
            (&prefix, &spec.arguments.prefix),
            (&suffix, &spec.arguments.suffix),
            (&name, &spec.arguments.name),
            (&language, &spec.arguments.language),
            (&separator, &spec.arguments.separator),
        ] {
            input.update(cx, |input, cx| {
                input.set_value(value.clone().unwrap_or_default(), window, cx)
            });
        }
        let inputs = [&prefix, &suffix, &name, &language, &separator];
        let subs = Self::subscribe_stage(
            owner,
            id,
            inputs,
            self.mount.clone(),
            self.section_revision,
            cx,
        );
        StageEditor {
            id,
            spec,
            operation_focus: cx.focus_handle(),
            prefix,
            suffix,
            name,
            language,
            separator,
            _subscriptions: subs,
        }
    }
    fn clear_block_wait(&self, cx: &mut Context<Self>) {
        self.sync_editor_readonly(cx);
        if self.blocks_close() {
            return;
        }
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(BLOCK_WAIT) {
                root.restart_status = None;
                cx.notify();
            }
        });
    }
    pub(super) fn blocks_close(&self) -> bool {
        self.effect_pending.is_some()
            || self.review.is_some()
            || self.management.pending.is_some()
            || self.pipelines.review.is_some()
    }
    fn blocked(&self) -> bool {
        self.rehosting || self.effect_pending.is_some()
            || self.review.is_some()
            || self.management.pending.is_some()
            || self.pipelines.review.is_some()
    }
    fn sync_editor_readonly(&self, cx: &mut Context<Self>) {
        let readonly = self.blocked();
        let modify_readonly = readonly || self.section != Section::Modify;
        self.source
            .update(cx, |input, cx| input.set_readonly(modify_readonly, cx));
        for input in [
            &self.sections.template_filter,
            &self.sections.pipeline_filter,
            &self.sections.help_filter,
        ] {
            input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
        for stage in &self.stages {
            for input in [
                &stage.prefix,
                &stage.suffix,
                &stage.name,
                &stage.language,
                &stage.separator,
            ] {
                input.update(cx, |input, cx| input.set_readonly(modify_readonly, cx));
            }
        }
        self.management.set_readonly(
            self.blocked() || self.section != Section::ManageTemplates,
            cx,
        );
        self.pipelines.set_readonly(
            self.blocked() || self.section != Section::ManagePipelines,
            cx,
        );
    }
    fn retire_effect_for_edit(&mut self, cx: &mut Context<Self>) {
        self.effect_epoch.fetch_add(1, Ordering::AcqRel);
        if self.review.take().is_some() {
            self.review_serial = self.review_serial.wrapping_add(1);
            if self.effect_pending.is_none() {
                cx.spawn(async move |weak, cx| {
                    let _ = weak.update(cx, |view, cx| view.clear_block_wait(cx));
                })
                .detach();
            }
        }
    }
    fn effect_receipt(&self) -> Option<EffectReceipt> {
        match self.preview.state() {
            PreviewState::Completed { id, .. } if self.resolved => Some(EffectReceipt {
                source: self.source_revision,
                stages: self.stage_revision,
                preview: *id,
                section_revision: self.section_revision,
            }),
            _ => None,
        }
    }
    fn effect(
        &mut self,
        kind: EffectKind,
        expected: EffectReceipt,
        review_id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.effect_with_selection(kind, expected, review_id, None, window, cx);
    }

    fn effect_with_selection(
        &mut self,
        kind: EffectKind,
        expected: EffectReceipt,
        review_id: Option<u64>,
        selection: Option<preview_editor::Selection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection_copy = kind == EffectKind::Copy && selection.is_some();
        let pipeline_selection = selection_copy && self.section == Section::ManagePipelines;
        if !self.open
            || !(section_allows_effect(self.section, kind) || pipeline_selection)
            || !(sections::selection_visible(self, cx) || pipeline_selection)
            || self.effect_pending.is_some()
            || self.picker.is_some()
            || self.effect_receipt() != Some(expected)
            || !self.mount.is_current()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !window.is_window_active()
        {
            return;
        }
        // The visible projection can be truncated. Selection copies are always
        // resolved against that exact projection, while Copy Result and Apply
        // continue to use the complete output.
        let output = match selection.as_ref() {
            Some(selection) if selection_copy && review_id.is_none() => {
                let Some(output) = preview_editor::selected_text(self, selection, cx) else {
                    return;
                };
                output
            }
            Some(_) => return,
            None => {
                let Some(output) = self.preview.full_output() else { return; };
                output.to_owned()
            }
        };
        let review = match (review_id, &self.review) {
            (None, None) => None,
            (Some(id), Some(review))
                if review.id == id && review.effect == kind && review.receipt == expected =>
            {
                Some(review.review.clone())
            }
            _ => return,
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root_state = root.read(cx);
        if root_state.external_launch.clipboard_effect_pending() {
            return;
        }
        let Some(host_authority) = host::HostAuthority::capture(self, window, cx) else {
            return;
        };
        let native = host_authority.native;
        let host = host_authority.host;
        let admission = root_state.restart_admission.clone();
        let Some(permit) = admission.admit() else {
            return;
        };
        let ack_host = host_authority.clone();
        let baseline = self.reset_source.clone();
        // A concurrently admitted Reload must not publish over this action.
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_authority.fetch_add(1, Ordering::AcqRel);
        self.queued_read = None;
        self.effect_serial = self.effect_serial.wrapping_add(1);
        let serial = self.effect_serial;
        self.effect_pending = Some(serial);
        self.feedback = None;
        self.sync_editor_readonly(cx);
        if !selection_copy {
            self.focus.focus(window, cx);
        }
        let receipt = self.mount.clone();
        let worker_host = host_authority;
        let epoch = self.effect_epoch.clone();
        let expected_epoch = epoch.load(Ordering::Acquire);
        let task = cx.background_executor().spawn(async move {
            let current = || {
                epoch.load(Ordering::Acquire) == expected_epoch && worker_host.current()
            };
            let effect = match &review {
                Some(review) => CheckedClipboardEffect::ReviewedOverwrite { review },
                None if kind == EffectKind::Copy => CheckedClipboardEffect::CopyResult,
                None => CheckedClipboardEffect::Apply {
                    baseline: &baseline,
                },
            };
            runtime::clipboard_service().commit_dialog_checked(
                effect,
                &output,
                "Clipboard Modify",
                &current,
            )
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let apply = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !current_completion(view.effect_pending, serial) {
                    return;
                }
                let owns_focus =
                    view.focus.is_focused(window) || view.focus.contains_focused(window, cx);
                view.effect_pending = None;
                view.clear_block_wait(cx);
                if !receipt.is_current()
                    || !receipt.matches(&view.mount)
                    || view.effect_receipt() != Some(expected)
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(CheckedClipboardOutcome::Written) => {
                        view.review = None;
                        view.feedback = Some("Clipboard updated.".into());
                        if kind == EffectKind::ApplyClose
                            && window.is_window_active()
                            && current_foreground_identity() == Some(native.identity)
                            && ack_host.current_for(view, window, cx)
                            && !window.has_active_dialog(cx)
                        {
                            view.close(window, cx);
                        }
                    }
                    Ok(CheckedClipboardOutcome::ReviewRequired(review)) => {
                        if !window.is_window_active()
                            || current_foreground_identity() != Some(native.identity)
                            || !ack_host.current_for(view, window, cx)
                            || window.has_active_dialog(cx)
                        {
                            view.review = None;
                            view.clear_block_wait(cx);
                            view.feedback = Some("Clipboard review expired. Try again.".into());
                            cx.notify();
                            return;
                        }
                        view.review_serial = view.review_serial.wrapping_add(1);
                        view.review = Some(Review {
                            id: view.review_serial,
                            effect: kind,
                            receipt: expected,
                            review: Arc::new(review),
                        });
                        if owns_focus
                            && window.is_window_active()
                            && current_foreground_identity() == Some(native.identity)
                            && !window.has_active_dialog(cx)
                        {
                            view.review_cancel_focus.focus(window, cx);
                        }
                    }
                    Ok(CheckedClipboardOutcome::Superseded) => {
                        view.feedback =
                            Some("Clipboard operation was superseded. Try again.".into())
                    }
                    Err(error) => view.feedback = Some(redacted_read_error(error)),
                }
                view.clear_block_wait(cx);
                if view.open
                    && owns_focus
                    && window.is_window_active()
                    && current_foreground_identity() == Some(native.identity)
                    && ack_host.current_for(view, window, cx)
                    && !window.has_active_dialog(cx)
                {
                    if view.review.is_some() {
                        view.review_cancel_focus.focus(window, cx);
                        if !view.popout
                            && let Some(review_id) = view.review.as_ref().map(|review| review.id)
                        {
                            view.schedule_review_workspace_reveal(
                                review_id,
                                ack_host.visibility_revision(),
                                window,
                                cx,
                            );
                        }
                    } else if !selection_copy {
                        view.focus_section(window, cx);
                    }
                }
                cx.notify();
            });
            if apply.is_err() {
                let _ = view.update(cx, |view, cx| {
                    if view.effect_pending == Some(serial) {
                        view.effect_pending = None;
                        view.clear_block_wait(cx);
                        view.feedback = Some("Clipboard operation could not be delivered.".into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn restart_draft(&self, cx: &App) -> Option<RestartDraft> {
        if !self.open {
            return None;
        }
        let source = self.source.read(cx).value().to_string();
        let templates = self.management.restart_draft(cx);
        let pipelines = self.pipelines.restart_draft(cx);
        (!source.is_empty()
            || !self.stages.is_empty()
            || templates.is_some()
            || pipelines.is_some())
        .then(|| RestartDraft {
            source,
            stages: self.stages.iter().map(|stage| stage.spec.clone()).collect(),
            templates,
            pipelines,
        })
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.blocked() || self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            return;
        }
        let popout = self.popout;
        let workspace_key = self.floating_workspace_key;
        let root = self.root.clone();
        self.pending_dock_reveal = None;
        self.dock_reveal_scheduled = None;
        if popout { let _ = self.root.update(cx, |root, cx| root.drain_clipboard_modify_geometry(cx, true)); }
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let owns_focus = self.contains_focus(window, cx);
        self.open = false;
        self.gesture_open = None;
        self.initial_read_started = false;
        self.owner.retire();
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_authority.fetch_add(1, Ordering::AcqRel);
        self.queued_read = None;
        self.resolved = false;
        self.reset_resolved = false;
        self.reset_source.clear();
        self.stages.clear();
        self.management.clear();
        self.pipelines.clear();
        self.picker = None;
        self.large_allowed = false;
        self.feedback = None;
        self.source
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.preview.cancel_and_invalidate();
        self.preview_editor = None;
        self.pump_epoch = self.pump_epoch.wrapping_add(1);
        self.pumping = false;
        self.pending_editor_transfer = None;
        self.lost_source_recovery_failed = false;
        self.transition_focus_hint = None;
        self.post_transition_focus = None;
        self.recovery_focus_target = None;
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                root.retire_clipboard_modify_workspace_key(workspace_key, cx);
                if !popout
                    && owns_focus
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && root
                        .native_window
                        .is_some_and(|native| current_foreground_identity() == Some(native.identity))
                {
                    root.query.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            });
        });
        if popout { window.remove_window(); cx.notify(); return; }
        cx.notify();
    }
    fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        if self.section != section {
            self.section = section;
            self.section_revision = self.section_revision.wrapping_add(1);
            self.picker = None;
            if section == Section::Modify {
                self._source_sub = Self::subscribe_source(
                    &self.source,
                    self.mount.clone(),
                    self.section_revision,
                    cx,
                );
                for stage in &mut self.stages {
                    stage._subscriptions = Self::subscribe_stage(
                        StageOwner::Modify,
                        stage.id,
                        [
                            &stage.prefix,
                            &stage.suffix,
                            &stage.name,
                            &stage.language,
                            &stage.separator,
                        ],
                        self.mount.clone(),
                        self.section_revision,
                        cx,
                    );
                }
            }
            self.sync_editor_readonly(cx);
            self.schedule(cx);
        }
        if section == Section::ManageTemplates {
            manage::ensure_templates(self, window, cx);
            self.sync_editor_readonly(cx);
        }
        if section == Section::ManagePipelines {
            pipelines::ensure(self, window, cx);
            self.sync_editor_readonly(cx);
        }
        self.focus_section(window, cx);
        cx.notify();
    }
    fn focus_section(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Modify => self.source.focus_handle(cx).focus(window, cx),
            Section::Templates => self
                .sections
                .template_filter
                .focus_handle(cx)
                .focus(window, cx),
            Section::SavedPipelines => self
                .sections
                .pipeline_filter
                .focus_handle(cx)
                .focus(window, cx),
            Section::Help => self.sections.help_filter.focus_handle(cx).focus(window, cx),
            Section::ManageTemplates | Section::ManagePipelines => self.focus.focus(window, cx),
        }
    }
}
pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<ClipboardModifyView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> AnyElement {
    AttachedFrame { root, view, key, mount, metrics, palette }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<ClipboardModifyView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, ref key, ref mount, metrics, palette, .. } = self;
        if !root.floating_workspace_mount_is_current(*key, *mount, cx) {
            return None;
        }
        let window_key = *key;
        let mount_identity = *mount;
        let available = root
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
        let fitted = root.floating_workspace.fitted_rect(
            *key,
            root.floating_workspace.preferred_size(
                *key,
                clipboard_modify_view::FLOATING_DEFAULT_SIZE,
            ),
            available,
        )?;
        let resize_focus = view.read(cx).floating_resize_focus_handle();
        let Some(title_capture) = root.floating_workspace.reserve_capture(
            window_key,
            mount_identity,
            floating_workspace::PointerKind::Move,
        ) else {
            return None;
        };
        let title_payload = FloatingWorkspacePointerPayload {
            capture: title_capture,
            resize: None,
            geometry: fitted,
        };
        let title_mouse_down = title_payload.clone();
        let title_drag = title_payload;
        let Some(resize_capture) = root.floating_workspace.reserve_capture(
            window_key,
            mount_identity,
            floating_workspace::PointerKind::Resize,
        ) else {
            return None;
        };
        let resize_payload = FloatingWorkspacePointerPayload {
            capture: resize_capture,
            resize: None,
            geometry: fitted,
        };
        let resize_mouse_down = resize_payload.clone();
        let resize_drag = resize_payload;
        let title_bar = div()
            .id("clipboard-modify-floating-titlebar")
            .role(Role::Group)
            .aria_label("Clipboard Modify title bar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(36.0))
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.primary_text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &title_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
            .child(Label::new("Clipboard Modify").text_size(px(metrics.heading_text_size)));
        let resize_handle = div()
            .id("clipboard-modify-floating-resize-handle")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Clipboard Modify window")
            .key_context("ClipboardModifyWindow")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &resize_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        window_key,
                        mount_identity,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
        let focused = view.read(cx).contains_focus(window, cx)
            || resize_focus.is_focused(window);
        Some(
            floating_workspace::floating_frame(
                SharedString::from("clipboard-modify-floating-frame"),
                "Clipboard Modify floating window",
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title_bar,
                div()
                    .id("clipboard-modify-floating-content")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(view.clone())
                    .child(resize_handle),
            )
            .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
                root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
            }))
            .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
                root.capture_root_pointer_down(cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_utility_preserving_child_focus(
                        window_key,
                        mount_identity,
                        window,
                        cx,
                    );
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        window_key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element(),
        )
    }
}

impl ClipboardModifyView {
    #[inline(never)]
    fn render_stage_row(
        &self,
        index: usize,
        stage: &StageEditor,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        section_revision: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = stage.id;
        let info = catalog::operation_by_id(stage.spec.operation);
        let label = info.map_or("Unknown operation", |info| info.label);
        let choose = mount.clone();
        let up = mount.clone();
        let down = mount.clone();
        let remove = mount.clone();
        let mut row = div()
            .id(SharedString::from(format!("cm-stage-{id}")))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Label::new(format!("{}: {label}", index + 1)))
                    .child(
                        Button::new(SharedString::from(format!("cm-change-{id}")))
                            .label("Change operation")
                            .track_focus(&stage.operation_focus)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if choose.is_current()
                                    && choose.matches(&view.mount)
                                    && view.stage_revision == revision
                                {
                                    view.picker = if view.picker == Some(id) {
                                        None
                                    } else {
                                        Some(id)
                                    };
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cm-up-{id}")))
                            .label("Move up")
                            .disabled(index == 0)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if up.is_current()
                                    && up.matches(&view.mount)
                                    && view.stage_revision == revision
                                {
                                    if let Some(index) =
                                        view.stages.iter().position(|stage| stage.id == id)
                                    {
                                        if index > 0 {
                                            view.stages.swap(index, index - 1);
                                            view.changed(cx);
                                        }
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cm-down-{id}")))
                            .label("Move down")
                            .disabled(index + 1 == self.stages.len())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if down.is_current()
                                    && down.matches(&view.mount)
                                    && view.stage_revision == revision
                                {
                                    if let Some(index) =
                                        view.stages.iter().position(|stage| stage.id == id)
                                    {
                                        if index + 1 < view.stages.len() {
                                            view.stages.swap(index, index + 1);
                                            view.changed(cx);
                                        }
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cm-remove-{id}")))
                            .label("Remove stage")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if remove.is_current()
                                    && remove.matches(&view.mount)
                                    && view.stage_revision == revision
                                {
                                    if let Some(index) =
                                        view.stages.iter().position(|stage| stage.id == id)
                                    {
                                        view.stages.remove(index);
                                        view.picker = None;
                                        view.changed(cx);
                                    }
                                }
                            })),
                    ),
            );
        if let Some(info) = info {
            row = match info.argument_requirements {
                ArgumentRequirements::CustomWrap => row
                    .child(Textarea::new(&stage.prefix).aria_label("Prefix"))
                    .child(Textarea::new(&stage.suffix).aria_label("Suffix")),
                ArgumentRequirements::NamedWrap | ArgumentRequirements::Template => {
                    row.child(Textarea::new(&stage.name).aria_label("Template or wrapper"))
                }
                ArgumentRequirements::CodeBlock => {
                    row.child(Textarea::new(&stage.language).aria_label("Language"))
                }
                ArgumentRequirements::OptionalSeparator => {
                    let receipt = mount.clone();
                    let present = stage.spec.arguments.separator.is_some();
                    let row =
                        row.child(
                            Button::new(SharedString::from(format!(
                                "cm-separator-presence-{id}"
                            )))
                            .label(if present {
                                "Use default separator"
                            } else {
                                "Set separator"
                            })
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if !receipt.is_current()
                                    || !receipt.matches(&view.mount)
                                    || view.stage_revision != revision
                                {
                                    return;
                                }
                                let Some(stage) =
                                    view.stages.iter_mut().find(|stage| stage.id == id)
                                else {
                                    return;
                                };
                                stage.spec.arguments.separator =
                                    if present { None } else { Some(String::new()) };
                                stage.separator.update(cx, |input, cx| {
                                    input.set_value("", window, cx)
                                });
                                view.changed(cx);
                            })),
                        );
                    if present {
                        row.child(Textarea::new(&stage.separator).aria_label("Separator"))
                    } else {
                        row
                    }
                }
                ArgumentRequirements::RequiredSeparator => {
                    row.child(Textarea::new(&stage.separator).aria_label("Separator"))
                }
                ArgumentRequirements::None => row,
            };
        }
        if self.picker == Some(id) {
            let mut list = div()
                .id(SharedString::from(format!("cm-operations-{id}")))
                .flex()
                .flex_wrap()
                .gap_1()
                .max_h(px(170.))
                .overflow_y_scroll();
            for operation in catalog::operations()
                .iter()
                .filter(|op| op.pipeline_available)
            {
                let receipt = mount.clone();
                let op = operation.id;
                list = list.child(
                    Button::new(SharedString::from(format!("cm-operation-{id}-{op:?}")))
                        .label(operation.label)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.blocked()
                                || view.section != Section::Modify
                                || view.section_revision != section_revision
                            {
                                return;
                            }
                            if !receipt.is_current()
                                || !receipt.matches(&view.mount)
                                || view.stage_revision != revision
                                || view.picker != Some(id)
                            {
                                return;
                            }
                            let Some(index) =
                                view.stages.iter().position(|stage| stage.id == id)
                            else {
                                return;
                            };
                            if view.stages[index].spec.operation == op {
                                view.picker = None;
                                cx.notify();
                                return;
                            }
                            let stage = view.build_stage(id, op, window, cx);
                            view.stages[index] = stage;
                            view.picker = None;
                            view.changed(cx);
                        })),
                );
            }
            row = row.child(list);
        }
        row
    }

    #[inline(never)]
    fn render_section(
        &mut self,
        mut panel: Stateful<Div>,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        section_revision: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.section == Section::Modify {
            panel = panel.child(Label::new("Stages"));
            for (index, stage) in self.stages.iter().enumerate() {
                panel = panel.child(ClipboardModifyStageRow {
                    view: cx.entity(),
                    mount: mount.clone(),
                    index,
                    id: stage.id,
                    revision,
                    section_revision,
                });
            }
            let allow = mount.clone();
            let consent_revision = self.source_revision;
            if self.section != Section::Help
                && self.source.read(cx).value().len() > LARGE_SOURCE
                && !self.large_allowed
            {
                panel = panel
                    .child(Label::new("Source exceeds 5 MiB. Preview may take longer."))
                    .child(
                        Button::new("cm-allow-large")
                            .label("Preview large source")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.blocked()
                                    || view.section != Section::Modify
                                    || view.section_revision != section_revision
                                {
                                    return;
                                }
                                if allow.is_current()
                                    && allow.matches(&view.mount)
                                    && consent_is_current(
                                        consent_revision,
                                        view.source_revision,
                                        view.source.read(cx).value().len(),
                                    )
                                {
                                    view.large_allowed = true;
                                    view.schedule(cx);
                                }
                            })),
                    );
            }
        } else if self.section == Section::ManageTemplates {
            panel = manage::render_templates(self, panel, cx);
        } else if self.section == Section::ManagePipelines {
            panel = pipelines::render(self, panel, cx);
        } else {
            panel = sections::render(self, panel, cx);
            let close = mount.clone();
            let section = self.section;
            panel = panel.child(
                Button::new("cm-close-other")
                    .label("Close")
                    .disabled(self.blocked())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.blocked()
                            && view.section == section
                            && view.section_revision == section_revision
                            && close.is_current()
                            && close.matches(&view.mount)
                        {
                            view.close(window, cx);
                        }
                    })),
            );
            if self.section != Section::Help
                && self.source.read(cx).value().len() > LARGE_SOURCE
                && !self.large_allowed
            {
                let allow = mount.clone();
                let consent_revision = self.source_revision;
                panel = panel
                    .child(Label::new("Source exceeds 5 MiB. Preview may take longer."))
                    .child(
                        Button::new("cm-allow-large-other")
                            .label("Preview large source")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if !view.blocked()
                                    && view.section == section
                                    && view.section_revision == section_revision
                                    && allow.is_current()
                                    && allow.matches(&view.mount)
                                    && consent_is_current(
                                        consent_revision,
                                        view.source_revision,
                                        view.source.read(cx).value().len(),
                                    )
                                {
                                    view.large_allowed = true;
                                    view.schedule(cx);
                                }
                            })),
                    );
            }
        }
        panel
    }

    #[inline(never)]
    fn render_preview(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if matches!(self.section, Section::Help | Section::ManageTemplates) {
            return panel;
        }
        let (text, summary) = match self.preview.state() {
            PreviewState::IdleMissing => ("Preview unavailable.".to_owned(), None),
            PreviewState::PendingDebounce { .. } => ("Preview pending…".into(), None),
            PreviewState::Running { .. } => ("Preview running…".into(), None),
            PreviewState::Completed { display, .. } => (
                display.text.clone(),
                Some(format!(
                    "{} characters · {} lines · {} bytes{}",
                    display.metadata.chars,
                    display.metadata.lines,
                    display.metadata.bytes,
                    if display.truncated {
                        " · truncated"
                    } else {
                        ""
                    }
                )),
            ),
            PreviewState::Cancelled { .. } => ("Preview cancelled.".into(), None),
            PreviewState::Failed { error, .. } => (format!("Preview failed: {error}"), None),
        };
        if let Some(summary) = summary {
            panel = panel.child(Label::new(summary));
        }
        if section_has_preview_wrap_control(self.section) {
            let mount = self.mount.clone();
            let section = self.section;
            let revision = self.section_revision;
            panel = panel.child(
                Button::new("cm-wrap-preview")
                    .label(if self.wrap { "Wrap preview: On" } else { "Wrap preview: Off" })
                    .selected(self.wrap)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.blocked()
                            && view.section == section
                            && view.section_revision == revision
                            && mount.is_current()
                            && mount.matches(&view.mount)
                        {
                            view.wrap = !view.wrap;
                            cx.notify();
                        }
                    })),
            );
        }
        if let Some(editor) = &self.preview_editor {
            panel = panel.child(editor.render(cx));
        } else {
            panel = panel.child(Label::new(text).id("cm-preview"));
        }
        panel
    }

    #[inline(never)]
    fn render_modify_footer(
        &self,
        mount: &utility_mount::MountReceipt,
        launcher_effect_pending: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut footer = div().flex().flex_wrap().flex_shrink_0().gap_2().px_3().pb_3().pr_8();
        let effect_receipt = self.effect_receipt();
        let available = effect_receipt.is_some() && self.picker.is_none() && !launcher_effect_pending;
        for (id, label, kind) in [
            ("cm-apply", "Apply", EffectKind::Apply),
            ("cm-apply-close", "Apply and Close", EffectKind::ApplyClose),
            ("cm-copy-result", "Copy Result", EffectKind::Copy),
        ] {
            let receipt = mount.clone();
            let focus = match kind {
                EffectKind::Apply => &self.apply_focus,
                EffectKind::ApplyClose => &self.apply_close_focus,
                EffectKind::Copy => &self.copy_focus,
            };
            footer = footer.child(
                Button::new(id)
                    .label(label)
                    .track_focus(focus)
                    .disabled(!available)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if receipt.is_current() && receipt.matches(&view.mount) {
                            if let Some(expected) = effect_receipt {
                                view.effect(kind, expected, None, window, cx);
                            }
                        }
                    })),
            );
        }
        let close = mount.clone();
        let section_revision = self.section_revision;
        footer.child(
            Button::new("cm-close")
                .label("Cancel")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if close.is_current()
                        && close.matches(&view.mount)
                        && view.section == Section::Modify
                        && view.section_revision == section_revision
                        && !view.blocked()
                    {
                        view.close(window, cx);
                    }
                })),
        )
    }
}

impl Render for ClipboardModifyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        preview_editor::sync(self, window, cx);
        if !self.rehosting
            && self.review.is_none()
            && self.pipelines.review.is_none()
            && window.is_window_active()
            && self.host.window_id() == window.window_handle().window_id()
            && host::HostAuthority::capture(self, window, cx).is_some()
            && transfer::automatic_focus_allowed(
                self.post_transition_focus.is_some(),
                self.recovery_focus_target.is_some(),
            )
            && let Some(target) = self.post_transition_focus
            && transfer::focus_target(self, target, window, cx)
        {
            self.post_transition_focus = None;
        }
        if self.rehost_readonly && !self.rehosting {
            self.rehost_readonly = false;
            self.sync_editor_readonly(cx);
            eprintln!("cm focus");
        let mount = self.mount.clone();
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, app| {
                let _ = weak.update(app, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.queue_dock_reveal(window, cx);
                        view.wake_pending_read(window, cx);
                    }
                });
            });
        }
        let mount = self.mount.clone();
        let launcher_effect_pending = self
            .root
            .upgrade()
            .is_some_and(|root| root.read(cx).external_launch.clipboard_effect_pending());
        let section_revision = self.section_revision;
        let key_mount = mount.clone();
        let shell = div()
            .id("clipboard-modify")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !key_mount.is_current()
                    || !key_mount.matches(&view.mount)
                    || !view.open
                    || window.default_prevented()
                    || window.has_active_dialog(cx)
                    || !window.is_window_active()
                {
                    return;
                }
                if host::HostAuthority::capture(view, window, cx).is_none() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                let mods = event.keystroke.modifiers;
                if pipelines::handle_review_key(view, event, window, cx) {
                    return;
                }
                if view.review.is_some()
                    && (view.review_focus.is_focused(window)
                        || view.review_focus.contains_focused(window, cx))
                {
                    if mods == Modifiers::default() && key == "escape" {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held && view.effect_pending.is_none() {
                            view.review = None;
                            view.review_serial = view.review_serial.wrapping_add(1);
                            view.clear_block_wait(cx);
                            view.focus.focus(window, cx);
                            cx.notify();
                        }
                    } else if held_activation(event.is_held, mods, key) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if let Some(id) = picker_escape_target(view.section, view.picker, key, mods) {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held && !view.blocked() {
                        view.picker = None;
                        if let Some(stage) = view.stages.iter().find(|stage| stage.id == id) {
                            stage.operation_focus.focus(window, cx);
                        }
                        cx.notify();
                    }
                    return;
                }
                if held_activation(event.is_held, mods, key)
                    && (view.apply_focus.is_focused(window)
                        || view.apply_close_focus.is_focused(window)
                        || view.copy_focus.is_focused(window)
                        || (view.section == Section::ManageTemplates
                            && !view.management.input_focused(window, cx))
                        || (view.section == Section::ManagePipelines
                            && !view.pipelines.input_focused(window, cx)))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.blocked() || view.picker.is_some() {
                    return;
                }
                if key == "r"
                    && view.section == Section::Modify
                    && mods
                        == (Modifiers {
                            control: true,
                            shift: mods.shift,
                            ..Modifiers::default()
                        })
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held && view.source.read(cx).value() == view.reset_source {
                        view.read_source(false, window, cx);
                    }
                    return;
                }
                if key == "enter"
                    && section_allows_effect(
                        view.section,
                        if mods.shift {
                            EffectKind::ApplyClose
                        } else {
                            EffectKind::Apply
                        },
                    )
                    && mods
                        == (Modifiers {
                            control: true,
                            shift: mods.shift,
                            ..Modifiers::default()
                        })
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        if let Some(receipt) = view.effect_receipt() {
                            view.effect(
                                if mods.shift {
                                    EffectKind::ApplyClose
                                } else {
                                    EffectKind::Apply
                                },
                                receipt,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                }
            }))
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col();
        let mut panel = div()
            .id("cm-body-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.active_body_scroll_handle())
            .gap_2()
            .p_3();
        let rehost_mount = mount.clone();
        panel = panel.child(div().flex().justify_end().child(Button::new("cm-rehost")
            .label(if self.popout { "Dock" } else { "Pop Out" })
            .disabled(self.rehosting || self.pending_editor_transfer.is_some() || self.reading || self.effect_pending.is_some() || self.management.pending.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if rehost_mount.is_current() && rehost_mount.matches(&view.mount) {
                    let _ = view.request_rehost(!view.popout, window, cx);
                }
            }))));
        if self.lost_source_recovery_failed && self.pending_editor_transfer.is_some() {
            let retry_mount = mount.clone();
            panel = panel.child(
                Button::new("cm-retry-editor-transfer")
                    .label("Retry restoring editor state")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if retry_mount.is_current() && retry_mount.matches(&view.mount) {
                            view.retry_lost_source_editor_transfer(window, cx);
                        }
                    })),
            );
        }
        if let Some(error) = &self.presentation_error { panel = panel.child(Label::new(error.clone())); }
        if let Some(error) = &self.geometry_error { panel = panel.child(Label::new(error.clone())); }
        if self.blocked() && self.management.pending.is_none() && self.pipelines.review.is_none() {
            if let Some(review) = &self.review {
                let id = review.id;
                let effect = review.effect;
                let expected = review.receipt;
                let confirm = mount.clone();
                let cancel = mount.clone();
                panel = panel.child(
                    div()
                        .track_focus(&self.review_focus)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Label::new(
                            "The clipboard changed. Replace its current contents?",
                        ))
                        .child(Label::new(format!(
                            "Original: {} bytes · Current: {} bytes",
                            review.review.baseline.bytes, review.review.current.bytes
                        )))
                        .child(
                            Button::new(SharedString::from(format!("cm-review-cancel-{id}")))
                                .label("Cancel")
                                .track_focus(&self.review_cancel_focus)
                                .disabled(self.effect_pending.is_some() || self.rehosting)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if cancel.is_current()
                                        && cancel.matches(&view.mount)
                                        && view.effect_pending.is_none()
                                        && !view.rehosting
                                        && view
                                            .review
                                            .as_ref()
                                            .is_some_and(|review| review.id == id)
                                        && !window.has_active_dialog(cx)
                                    {
                                        view.review = None;
                                        view.review_serial = view.review_serial.wrapping_add(1);
                                        view.clear_block_wait(cx);
                                        view.focus.focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("cm-review-confirm-{id}")))
                                .label("Overwrite clipboard")
                                .disabled(self.effect_pending.is_some())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if confirm.is_current() && confirm.matches(&view.mount) {
                                        view.effect(effect, expected, Some(id), window, cx);
                                    }
                                })),
                        ),
                );
            }
            if self.effect_pending.is_some() {
                panel = panel.child(Label::new(EFFECT_WAIT));
            }
            if let Some(feedback) = &self.feedback {
                panel = panel.child(Label::new(feedback.clone()));
            }
            return shell.child(panel);
        }
        let mut tabs = div().flex().flex_wrap().gap_2();
        for (id, label, section) in [
            ("cm-tab-modify", "Modify", Section::Modify),
            ("cm-tab-template", "Templates", Section::Templates),
            (
                "cm-tab-pipeline",
                "Saved Pipelines",
                Section::SavedPipelines,
            ),
            (
                "cm-tab-manage-templates",
                "Manage Templates",
                Section::ManageTemplates,
            ),
            (
                "cm-tab-manage-pipelines",
                "Manage Pipelines",
                Section::ManagePipelines,
            ),
            ("cm-tab-help", "Help", Section::Help),
        ] {
            let receipt = mount.clone();
            tabs = tabs.child(
                Button::new(id)
                    .label(label)
                    .selected(self.section == section)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if receipt.is_current()
                            && receipt.matches(&view.mount)
                            && view.section_revision == section_revision
                        {
                            view.select_section(section, window, cx);
                        }
                    })),
            );
        }
        panel = panel.child(tabs);
        if launcher_effect_pending {
            panel = panel.child(Label::new(LAUNCHER_EFFECT_WAIT));
        }
        if self.section == Section::Modify {
            panel = panel
                .child(ClipboardModifyToolbar {
                    view: cx.entity(),
                    mount: mount.clone(),
                })
                .child(Label::new("Source"))
                .child(Textarea::new(&self.source).aria_label("Clipboard Modify source"));
        }
        if let Some(feedback) = &self.catalog_feedback {
            panel = panel.child(Label::new(feedback.clone()));
        }
        if let Some(feedback) = &self.feedback {
            panel = panel.child(Label::new(feedback.clone()));
        }
        let panel = panel.child(ClipboardModifySection {
            view: cx.entity(),
            mount: mount.clone(),
        });
        if self.section == Section::Modify {
            let body = self.render_preview(panel.child(Label::new("Result")), cx);
            shell
                .child(body)
                .child(self.render_modify_footer(&mount, launcher_effect_pending, cx))
        } else if self.section == Section::Templates {
            if let Some(footer) = sections::template_footer(self, launcher_effect_pending, cx) {
                shell
                    .child(self.render_preview(panel.child(Label::new("Preview")), cx))
                    .child(footer)
            } else {
                shell.child(panel)
            }
        } else {
            shell.child(self.render_preview(panel, cx))
        }
    }
}
#[derive(IntoElement)]
struct ClipboardModifyToolbar {
    view: Entity<ClipboardModifyView>,
    mount: utility_mount::MountReceipt,
}

#[inline(never)]
fn render_stage_operation_selector(
    view: &ClipboardModifyView,
    mount: utility_mount::MountReceipt,
    cx: &Context<ClipboardModifyView>,
) -> AnyElement {
    let selected = view.selected_stage_operation;
    let label = catalog::operation_by_id(selected).map_or("Choose operation", |info| info.label);
    let section_revision = view.section_revision;
    let owner = cx.entity().downgrade();
    Button::new("cm-stage-operation")
        .label(label)
        .dropdown_menu(move |mut menu, _, _| {
            for info in catalog::operations().iter().filter(|info| info.pipeline_available) {
                let operation = info.id;
                let owner = owner.clone();
                let mount = mount.clone();
                menu = menu.item(
                    PopupMenuItem::new(info.label)
                        .checked(operation == selected)
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                if mount.is_current()
                                    && mount.matches(&view.mount)
                                    && view.section == Section::Modify
                                    && view.section_revision == section_revision
                                    && view.open
                                    && !view.blocked()
                                    && host::HostAuthority::capture(view, window, cx).is_some()
                                {
                                    view.selected_stage_operation = operation;
                                    cx.notify();
                                }
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
}

impl RenderOnce for ClipboardModifyToolbar {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.view.update(app, |view, cx| {
            let toolbar = div().flex().flex_wrap().gap_2();
            let mount = self.mount;
            if !mount.is_current() || !mount.matches(&view.mount) || view.section != Section::Modify {
                return toolbar;
            }
            let section_revision = view.section_revision;
            let launcher_effect_pending = view
                .root
                .upgrade()
                .is_some_and(|root| root.read(cx).external_launch.clipboard_effect_pending());
            let add = mount.clone();
            let reset = mount.clone();
            let reload = mount.clone();
            let cancel_preview = mount.clone();
            let preview_operation = view.preview.current_operation();
            toolbar
                .child(render_stage_operation_selector(view, mount, cx))
                .child(Button::new("cm-add-stage").label("Add stage").on_click(
                    cx.listener(move |view, _, window, cx| {
                        if view.blocked()
                            || view.section != Section::Modify
                            || view.section_revision != section_revision
                        {
                            return;
                        }
                        if add.is_current() && add.matches(&view.mount) && view.open {
                            view.add_stage(window, cx);
                        }
                    }),
                ))
                .child(Button::new("cm-reset").label("Reset").on_click(cx.listener(
                    move |view, _, window, cx| {
                        if view.blocked()
                            || view.section != Section::Modify
                            || view.section_revision != section_revision
                            || !reset.is_current()
                            || !reset.matches(&view.mount)
                            || !view.open
                        {
                            return;
                        }
                        view.read_revision = view.read_revision.wrapping_add(1);
                        view.read_authority.fetch_add(1, Ordering::AcqRel);
                        view.queued_read = None;
                        view.resolved = view.reset_resolved;
                        view.source_revision = view.source_revision.wrapping_add(1);
                        view.source.update(cx, |input, cx| {
                            input.set_value(view.reset_source.clone(), window, cx)
                        });
                        view.stages.clear();
                        view.picker = None;
                        view.large_allowed = false;
                        view.changed(cx);
                    },
                )))
                .child(
                    Button::new("cm-reload")
                        .label("Reload clipboard")
                        .disabled(view.reading || launcher_effect_pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.blocked()
                                || view.section != Section::Modify
                                || view.section_revision != section_revision
                            {
                                return;
                            }
                            if reload.is_current() && reload.matches(&view.mount) {
                                view.read_source(false, window, cx);
                            }
                        })),
                )
                .child(
                    Button::new("cm-cancel-preview")
                        .label("Cancel Preview")
                        .disabled(!view.preview.is_active())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.blocked()
                                || view.section != Section::Modify
                                || view.section_revision != section_revision
                            {
                                return;
                            }
                            if cancel_preview.is_current()
                                && cancel_preview.matches(&view.mount)
                                && preview_operation
                                    .is_some_and(|id| view.preview.cancel_if_current(id))
                            {
                                cx.notify();
                            }
                        })),
                )
        })
    }
}

#[derive(IntoElement)]
struct ClipboardModifyStageRow {
    view: Entity<ClipboardModifyView>,
    mount: utility_mount::MountReceipt,
    index: usize,
    id: u64,
    revision: u64,
    section_revision: u64,
}

impl RenderOnce for ClipboardModifyStageRow {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.view.update(app, |view, cx| {
            if !self.mount.is_current()
                || !self.mount.matches(&view.mount)
                || view.stage_revision != self.revision
                || view.section_revision != self.section_revision
            {
                return div().into_any_element();
            }
            let Some(stage) = view.stages.get(self.index).filter(|stage| stage.id == self.id)
            else {
                return div().into_any_element();
            };
            view.render_stage_row(
                self.index,
                stage,
                &self.mount,
                self.revision,
                self.section_revision,
                cx,
            ).into_any_element()
        })
    }
}

// Build this content after constructing the shared controls.
#[derive(IntoElement)]
struct ClipboardModifySection {
    view: Entity<ClipboardModifyView>,
    mount: utility_mount::MountReceipt,
}

impl RenderOnce for ClipboardModifySection {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.view.update(app, |view, cx| {
            let panel = div().id("cm-section").flex().flex_col().gap_2();
            if !self.mount.is_current() || !self.mount.matches(&view.mount) {
                return panel;
            }
            view.render_section(
                panel,
                &self.mount,
                view.stage_revision,
                view.section_revision,
                cx,
            )
        })
    }
}

impl RootWindow {
    pub(super) fn open_clipboard_modify(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_clipboard_modify_with_origin(section, None, None, window, cx);
    }

    pub(super) fn open_clipboard_modify_from_settings(
        &mut self,
        origin: settings_actions::ClipboardOpenOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !origin.current(self, cx) || self.clipboard_modify_startup.refresh_pending
            || self.external_launch.clipboard_effect_pending()
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).rehosting)
        { return; }
        self.open_clipboard_modify_with_origin(Section::Modify, Some(origin), None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_clipboard_modify(
        &mut self, section: Section, action: Action, query: String,
        receipt: gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native_window else { return; };
        if self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.root_visibility.is_current_visible_revision(revision, native)
            || self.query.read(cx).value().as_str() != query || !receipt.matches(&query, &action)
            || self.clipboard_gesture_open_current(&query, &action, self.launcher_results.generation, cx) != Some(section)
        { return; }
        if let Some(view) = &self.clipboard_modify_view {
            let view = view.read(cx);
            if view.open && (view.blocked() || match &self.clipboard_modify_popup {
                Some(popup) => !view.is_mounted_in(popup.window.window_id(), true)
                    || popup.native.is_none_or(|native| !checked_hash_popup_visible(native)),
                None => !view.is_mounted_in(window.window_handle().window_id(), false),
            }) { return; }
        } else if self.clipboard_modify_popup.is_some() { return; }
        // The claim and visibility publication share the queue lock. No
        // visibility check runs inside this closure.
        if self.root_visibility.claim_without_visibility_request(|| receipt.claim()) != Some(true) { return; }
        let gesture = GestureOpen { receipt, native, revision, section, query, action, attempt: Arc::new(()) };
        self.open_clipboard_modify_with_origin(section, None, Some(gesture), window, cx);
    }

    fn open_clipboard_modify_with_origin(
        &mut self,
        section: Section,
        origin: Option<settings_actions::ClipboardOpenOrigin>,
        gesture: Option<GestureOpen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "clipboard_modify")
            || gesture.as_ref().is_some_and(|gesture| !gesture.current(self, cx))
        {
            return;
        }
        if self.external_launch.clipboard_effect_pending()
            && !self
                .clipboard_modify_view
                .as_ref()
                .is_some_and(|view| view.read(cx).open)
        {
            self.launcher_search_error = Some(LAUNCHER_EFFECT_WAIT.into());
            cx.notify();
            return;
        }
        if let (Some(popup), Some(view), Some(root_native)) = (
            &self.clipboard_modify_popup,
            &self.clipboard_modify_view,
            self.native_window,
        ) {
            let Some(native) = popup.native else { return; };
            let source = origin.as_ref().map_or(root_native, |origin| origin.shell().native);
            if current_foreground_identity() != Some(source.identity) || view.read(cx).rehosting
                || !view.read(cx).is_mounted_in(popup.window.window_id(), true)
            {
                return;
            }
            let Some(permit) = self.restart_admission.admit() else { return; };
            let popup_window = popup.window;
            let view = view.clone();
            let receipt = view.read(cx).mount.clone();
            let worker_receipt = receipt.clone();
            let visibility = self.root_visibility.clone();
            let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
            let admission = self.restart_admission.clone();
            let guard = view.read(cx).activation_revision.clone();
            let revision = guard.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker = guard.clone();
            // Like Dashboard's native Settings opener, make one guarded USER32
            // attempt while the UI still owns the exact live section and shell.
            // A worker cannot see disclosure changes or newer auxiliary actions.
            if let Some(origin) = &origin
                && !activate_for_secondary_window_if(
                    &guard, revision, native, Some(source.identity),
                    &|| receipt.is_current() && origin.current(self, cx),
                )
            { return; }
            if let Some(gesture) = &gesture
                && !activate_for_secondary_window_if(
                    &guard, revision, native, Some(source.identity),
                    &|| receipt.is_current() && gesture.current(self, cx),
                )
            { return; }
            cx.spawn(async move |root, cx| {
                let _permit = permit;
                if origin.is_none() && gesture.is_none() {
                    cx.background_executor().spawn(async move {
                        activate_for_secondary_window_if(
                            &worker, revision, native, Some(source.identity), &|| {
                                worker_receipt.is_current()
                                    && !admission.is_fenced()
                                    && json_utility::native_host_current(
                                        &visibility, visibility_revision, Some(source), false,
                                    )
                            },
                        );
                    }).await;
                }
                if !receipt.is_current() || guard.load(Ordering::Acquire) != revision
                    || current_foreground_identity() != Some(native.identity)
                    || origin.as_ref().is_some_and(|origin|
                        !root.update(cx, |root, cx| origin.retained(root, cx)).unwrap_or(false))
                    || gesture.as_ref().is_some_and(|gesture| !root.update(cx, |root, cx| {
                        gesture.current(root, cx) && root.clipboard_modify_popup.as_ref().is_some_and(|popup|
                            popup.window.window_id() == popup_window.window_id() && popup.native == Some(native))
                            && root.clipboard_modify_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    }).unwrap_or(false))
                {
                    return;
                }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if view.is_mounted_in(window.window_handle().window_id(), true) && !view.rehosting
                        && (gesture.is_none() || gesture_popup_target_current(&receipt, &view.mount,
                            guard.load(Ordering::Acquire) == revision, native.identity, current_foreground_identity(),
                            window.is_window_active(), window.has_active_dialog(cx), window.has_active_prompt())) {
                        view.select_section(section, window, cx);
                        view.after_host(window, cx);
                    }
                });
            }).detach();
            return;
        }
        // A later open can adopt the still-docked candidate before the native
        // handoff finishes. Its new mount prevents the old handoff rolling it back.
        if self.clipboard_modify_popup.is_none() && let Some(view) = self.clipboard_modify_view.clone() {
            let native = self.native_window;
            view.update(cx, |view, cx| view.adopt_provisional_as_docked(native, window, cx));
        }
        let root = cx.entity().downgrade();
        let native = self.native_window;
        let admission = self.restart_admission.clone();
        let previous = self.clipboard_modify_view.clone();
        let was_open = previous.as_ref().is_some_and(|view| view.read(cx).open);
        let remembered_popout = (!was_open || origin.is_some())
            && multi_launcher::settings::UtilityToolKey::parse("clipboard-modify")
                .ok()
                .is_some_and(|key| self.utility_presentations.preference(key)
                    == Some(multi_launcher::settings::RememberedPresentation::Popout));
        let plan = clipboard_open_plan(was_open, origin.as_ref().map(|origin| origin.shell().presentation), remembered_popout);
        let gesture_popout = gesture.is_some() && plan.popout;
        let provisional = gesture_popout && !was_open;
        let view = if provisional {
            cx.new(|cx| ClipboardModifyView::new(window, cx, root.clone(), native, admission.clone()))
        } else {
            previous.clone().unwrap_or_else(|| cx.new(|cx| ClipboardModifyView::new(window, cx, root, native, admission)))
        };
        if origin.is_some() && was_open {
            let current = view.read(cx);
            if !current.is_mounted_in(window.window_handle().window_id(), false)
                || (plan.popout && (current.reading || current.pumping || current.preview.is_active()
                    || current.blocked()))
            { return; }
        }
        if !was_open && !provisional {
            self.floating_workspace
                .retire(view.read(cx).floating_workspace_key());
        }
        let ready = self.clipboard_modify_startup.runtime.clone();
        let diagnostic = self.clipboard_modify_startup.diagnostic.clone();
        let waiting = self.clipboard_modify_startup.pending;
        view.update(cx, |view, cx| {
            if !was_open { view.host = window.window_handle(); view.native = native; view.popout = false; }
            if let Some(runtime) = ready {
                view.install_startup(runtime, diagnostic, window, cx);
            }
            if provisional {
                if let Some(origin) = gesture.as_ref() {
                    view.provisional_gesture_open = Some(ProvisionalGestureOpen {
                        owner: cx.entity().entity_id(), previous: previous.clone(), origin: origin.clone(),
                        host: window.window_handle(), focus: view.focus.clone(),
                    });
                }
                view.open = true;
                view.sync_editor_readonly(cx);
            } else {
                view.reopen(window, cx);
            }
            if !gesture_popout { view.select_section(section, window, cx); }
            plan.settle_read(&mut view.queued_read, InitialReadPoint::Open);
            if !was_open && waiting && view.runtime.is_none() {
                view.feedback = Some("Loading Clipboard Modify settings…".into());
            }
        });
        self.clipboard_modify_view = Some(view.clone());
        if let Some(gesture) = gesture && plan.popout {
            let native = gesture.native;
            let revision = gesture.revision;
            let attempt = gesture.attempt.clone();
            let staged = view.update(cx, |view, cx| {
                if view.reading || view.pumping || view.preview.is_active() || view.blocked() { return None; }
                if let Err(error) = transfer::source_eligibility(view, cx) {
                    view.feedback = Some(error);
                    cx.notify();
                    return None;
                }
                view.gesture_open = Some(gesture);
                view.stage_rehost(window, cx);
                Some((view.mount.clone(), view.focus.clone()))
            });
            if let Some((mount, focus)) = staged {
                // Staging changes the focused control. Retain that exact focus
                // as the source of the native transition.
                let origin = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus, revision };
                cx.spawn(async move |root, cx| {
                    let _ = root.update(cx, |root, cx| {
                        let owns_view = root.clipboard_modify_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id());
                        if !owns_view || root.clipboard_modify_popup.is_some() { return; }
                        // Staging makes `blocked()` true through `rehosting`.
                        // Recheck the remaining blockers and editor eligibility
                        // before allocating a native transfer ticket.
                        let eligible = view.update(cx, |view, cx| {
                            unstarted_gesture_owned(&mount, &view.mount, &attempt, view.gesture_open.as_ref().map(|open| &open.attempt),
                                view.rehosting, view.popout, view.pending_editor_transfer.is_some())
                                && !view.reading && !view.pumping && !view.preview.is_active() && !view.blocks_close()
                                && transfer::source_eligibility(view, cx).is_ok()
                        });
                        let current = eligible && origin.host.update(cx, |_, window, app| {
                            let modal = window.has_active_dialog(app);
                            let state = view.read(app);
                            unstarted_gesture_owned(&mount, &state.mount, &attempt, state.gesture_open.as_ref().map(|open| &open.attempt),
                                state.rehosting, state.popout, state.pending_editor_transfer.is_some())
                                && state.is_mounted_in(origin.host.window_id(), false) && state.native == Some(origin.native)
                                && state.rehost_readonly && state.gesture_open.as_ref().is_some_and(|open| open.current(root, app))
                                && root.root_window.is_some_and(|host| host.window_id() == origin.host.window_id())
                                && root.native_window == Some(origin.native) && checked_native_window(window).ok().flatten() == Some(origin.native)
                                && current_foreground_identity() == Some(origin.native.identity) && window.is_window_active()
                                && !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                                && origin.focus.is_focused(window) && root.external_owner_is_current(Some(&origin.focus), window, app)
                        }).unwrap_or(false);
                        if current {
                            root.start_hosted_rehost::<ClipboardModifyView>(true, None, mount.clone(), None, Some(origin), cx);
                        } else {
                            let focus = view.update(cx, |view, cx| view.cancel_unstarted_gesture_rehost(&mount, &attempt, cx));
                            if let Some(focus) = focus {
                                let _ = origin.host.update(cx, |_, window, app| {
                                    let modal = window.has_active_dialog(app);
                                    if root.native_window == Some(origin.native) && current_foreground_identity() == Some(origin.native.identity)
                                        && checked_native_window(window).ok().flatten() == Some(origin.native) && window.is_window_active()
                                        && !modal && !window.has_active_prompt() && origin.focus.is_focused(window)
                                        && root.external_owner_is_current(Some(&origin.focus), window, app)
                                        && json_utility::native_host_current(&root.root_visibility, origin.revision, Some(origin.native), false) {
                                        view.update(app, |view, cx| { transfer::focus_target(view, focus, window, cx); });
                                    }
                                });
                            }
                        }
                    });
                }).detach();
            } else if provisional {
                view.update(cx, |view, cx| view.settle_provisional_gesture_open(cx));
            }
            cx.notify();
            return;
        }
        if let Some(origin) = origin
            && plan.popout
        {
            let gesture = hash_dock::Gesture {
                source: origin.shell().native,
                foreground_authorized: true,
                visibility_revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            };
            let receipt = view.update(cx, |view, cx| {
                if view.reading || view.pumping || view.preview.is_active() || view.blocked() { return None; }
                if let Err(error) = transfer::source_eligibility(view, cx) {
                    view.feedback = Some(error);
                    cx.notify();
                    return None;
                }
                view.settings_transfer = Some(SettingsTransfer { origin, plan });
                view.stage_rehost(window, cx);
                Some(view.mount_receipt())
            });
            if let Some(receipt) = receipt {
                self.start_clipboard_modify_rehost(true, Some(gesture), receipt, cx);
            }
            cx.notify();
            return;
        }
        if !was_open {
            if plan.popout {
                let weak = view.downgrade();
                let mount = view.read(cx).mount.clone();
                window.defer(cx, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if mount.is_current() && mount.matches(&view.mount)
                            && !view.request_rehost(true, window, cx)
                        {
                            view.queue_dock_reveal(window, cx);
                            view.wake_pending_read(window, cx);
                        }
                    });
                });
                cx.notify();
                return;
            }
        }
        if !was_open
            || (view.read(cx).runtime.is_some()
                && view.read(cx).queued_read.is_some()
                && !view.read(cx).reading)
        {
            if view.read(cx).rehosting { cx.notify(); return; }
            let weak = view.downgrade();
            let mount = view.read(cx).mount.clone();
            let source_revision = view.read(cx).source_revision;
            window.defer(cx, move |window, app| {
                let _ = weak.update(app, |view, cx| {
                    if view.open
                        && mount.is_current()
                        && mount.matches(&view.mount)
                        && view.source_revision == source_revision
                    {
                        let initial = view.queued_read.take().unwrap_or(true);
                        view.read_source(initial, window, cx);
                    }
                });
            });
        }
        let receipt = view.read(cx).mount_receipt();
        if let Some((key, mount)) = self.sync_clipboard_modify_workspace_mount(&receipt, cx) {
            self.raise_floating_workspace_window(key, mount, window, cx);
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::super::utility_mount::MountOwner;
    use super::{
        EffectReceipt, LARGE_SOURCE, consent_is_current, current_completion, current_provider,
        current_undo_provider, held_activation, pump_is_current, read_result_current,
        redacted_read_error,
    };
    #[test]
    fn gesture_open_accepts_only_exact_first_stock_section_rows() {
        use super::{Section, gesture_open_published_section};
        use super::super::{LauncherResultOrigin, LauncherSearchResults};
        use multi_launcher::plugins::clipboard_modify::bare_modify_opener;
        use std::collections::{HashMap, HashSet};
        let enabled = HashSet::from(["clipboard_modify".to_owned()]);
        let denied = HashMap::from([("clipboard_modify".to_owned(), Vec::new())]);
        for (query, section) in [
            ("cm", Section::Modify), ("cm modify", Section::Modify),
            ("cm template", Section::Templates), ("cm apply", Section::SavedPipelines),
            ("cm manage-templates", Section::ManageTemplates), ("cm manage-pipelines", Section::ManagePipelines),
            ("cm help", Section::Help),
        ] {
            let action = bare_modify_opener(query).unwrap();
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions(query.into(), vec![action.clone(), action.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("clipboard_modify".into());
            results.actions[1].origin = LauncherResultOrigin::Provider("clipboard_modify".into());
            let generation = results.generation;
            let check = |results: &LauncherSearchResults, action: &super::Action, generation,
                enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
                gesture_open_published_section(results, query, query, action, generation, enabled, caps)
            };
            assert_eq!(check(&results, &action, generation, Some(&enabled), None), Some(section));
            assert_eq!(check(&results, &action, generation, Some(&HashSet::new()), None), None);
            assert_eq!(check(&results, &action, generation, Some(&enabled), Some(&denied)), None);
            let mut forged = action.clone(); forged.args = Some("forged".into());
            assert_eq!(check(&results, &forged, generation, Some(&enabled), None), None);
            results.actions[0].origin = LauncherResultOrigin::Provider("other".into());
            assert_eq!(check(&results, &action, generation, Some(&enabled), None), None);
            results.actions.swap(0, 1);
            assert_eq!(check(&results, &action, generation, Some(&enabled), None), Some(section));
            results.replace_test_actions(query.into(), vec![action.clone()], Default::default(), 10);
            assert_eq!(check(&results, &action, generation, Some(&enabled), None), None);
        }
        for query in ["cm undo", "cm apply example", "cm template extra", "cm modify extra"] {
            assert!(bare_modify_opener(query).is_none());
        }
    }
    #[test]
    fn gesture_popup_delivery_requires_the_same_mount_and_native_target() {
        use super::{ForegroundIdentity, gesture_popup_target_current};
        let owner = MountOwner::default();
        let issued = owner.attach();
        let target = ForegroundIdentity { hwnd: 10, process_id: 20, thread_id: 30 };
        let other = ForegroundIdentity { hwnd: 11, ..target };
        assert!(gesture_popup_target_current(&issued, &issued, true, target, Some(target), true, false, false));
        assert!(!gesture_popup_target_current(&issued, &issued, false, target, Some(target), true, false, false));
        assert!(!gesture_popup_target_current(&issued, &issued, true, target, Some(other), true, false, false));
        assert!(!gesture_popup_target_current(&issued, &issued, true, target, Some(target), false, false, false));
        assert!(!gesture_popup_target_current(&issued, &issued, true, target, Some(target), true, true, false));
        assert!(!gesture_popup_target_current(&issued, &issued, true, target, Some(target), true, false, true));
        let replacement = owner.attach();
        assert!(!gesture_popup_target_current(&issued, &replacement, true, target, Some(target), true, false, false));
    }
    #[test]
    fn cold_gesture_rollback_restores_only_its_own_unpublished_view() {
        use super::provisional_reopen_can_restore;
        assert!(provisional_reopen_can_restore(1, Some(1), false, true));
        assert!(!provisional_reopen_can_restore(1, None, false, true));
        assert!(!provisional_reopen_can_restore(1, Some(2), false, true));
        // A newly installed popup may use the same view. Its live mode and anchor survive.
        assert!(!provisional_reopen_can_restore(1, Some(1), true, true));
        // A newer docked mount can also reuse the same view after cancellation.
        assert!(!provisional_reopen_can_restore(1, Some(1), false, false));
    }

    #[::core::prelude::v1::test]
    fn unstarted_gesture_cancellation_cannot_touch_an_adopted_or_transferred_mount() {
        use super::{unstarted_gesture_owned, utility_mount};
        use std::sync::Arc;
        let owner = utility_mount::MountOwner::default();
        let issued = owner.attach();
        let attempt = Arc::new(());
        let newer = Arc::new(());
        assert!(unstarted_gesture_owned(&issued, &issued, &attempt, Some(&attempt), true, false, false));
        assert!(!unstarted_gesture_owned(&issued, &issued, &attempt, Some(&newer), true, false, false));
        assert!(!unstarted_gesture_owned(&issued, &issued, &attempt, None, true, false, false));
        assert!(!unstarted_gesture_owned(&issued, &issued, &attempt, Some(&attempt), false, false, false));
        assert!(!unstarted_gesture_owned(&issued, &issued, &attempt, Some(&attempt), true, true, false));
        assert!(!unstarted_gesture_owned(&issued, &issued, &attempt, Some(&attempt), true, false, true));
        let adopted = owner.attach();
        assert!(!unstarted_gesture_owned(&issued, &adopted, &attempt, Some(&attempt), true, false, false));
    }

    #[test]
    fn clipboard_open_promotes_a_live_editor_without_a_second_initial_read() {
        use super::{InitialReadPoint::*, clipboard_open_plan, settings_editor::SettingsPresentation::*};
        let promote = clipboard_open_plan(true, Some(Popout), false);
        assert!(promote.popout);
        for mut queued in [None, Some(false)] {
            let original = queued;
            promote.settle_read(&mut queued, Open);
            promote.settle_read(&mut queued, TransferCommitted);
            assert_eq!(queued, original);
        }
        let retained = clipboard_open_plan(true, Some(Attached), false);
        assert!(!retained.popout && retained.initial_read.is_none());
    }
    #[test]
    fn clipboard_open_requires_successful_settings_popout_before_first_read() {
        use super::{InitialReadPoint::*, clipboard_open_plan, settings_editor::SettingsPresentation::*};
        for (parent, remembered) in [(Popout, false), (Attached, true)] {
            let fresh = clipboard_open_plan(false, Some(parent), remembered);
            assert!(fresh.popout);
            let mut queued = None;
            fresh.settle_read(&mut queued, Open);
            assert_eq!(queued, None, "failed transfer must leave no queued read");
            fresh.settle_read(&mut queued, TransferCommitted);
            assert_eq!(queued, Some(true));
        }
        for (parent, remembered) in [(Some(Attached), false), (None, true)] {
            let mut queued = None;
            clipboard_open_plan(false, parent, remembered).settle_read(&mut queued, Open);
            assert_eq!(queued, Some(true), "attached Settings and Search retain the normal first read");
        }
    }
    #[test]
    fn rehost_requires_a_live_idle_mount_and_a_different_host() {
        assert!(super::rehost_idle(true, false, false, false, false, false));
        assert!(!super::rehost_idle(false, false, false, false, false, false));
        assert!(!super::rehost_idle(true, true, false, false, false, false));
        assert!(!super::rehost_idle(true, false, true, false, false, false));
        assert!(!super::rehost_idle(true, false, false, true, false, false));
        assert!(!super::rehost_idle(true, false, false, false, true, false));
        assert!(!super::rehost_idle(true, false, false, false, false, true));
    }
    #[test]
    fn configuration_reload_refuses_effects_and_reviews() {
        assert!(!super::configuration_reload_blocked(false, false, false, false, false));
        assert!(super::configuration_reload_blocked(false, true, false, false, false));
        assert!(super::configuration_reload_blocked(false, false, true, false, false));
        assert!(super::configuration_reload_blocked(false, false, false, true, false));
        assert!(super::configuration_reload_blocked(false, false, false, false, true));
        assert!(super::configuration_reload_blocked(true, false, false, false, false));
    }

    #[test]
    fn queued_read_wakes_only_once_after_runtime_and_prior_read_are_ready() {
        assert!(super::queued_read_can_start(Some(true), false, true));
        assert!(super::queued_read_can_start(Some(false), false, true));
        assert!(!super::queued_read_can_start(None, false, true));
        assert!(!super::queued_read_can_start(Some(true), true, true));
        assert!(!super::queued_read_can_start(Some(true), false, false));
    }
    #[test]
    fn deferred_dock_reveal_rejects_retired_or_popup_mounts() {
        let owner = MountOwner::default();
        let first = owner.attach();
        assert!(super::dock_reveal_is_current(&first, &first, false));
        assert!(!super::dock_reveal_is_current(&first, &first, true));
        let replacement = owner.attach();
        assert!(!super::dock_reveal_is_current(&first, &replacement, false));
        assert!(super::dock_reveal_is_current(&replacement, &replacement, false));
        owner.retire();
        assert!(!super::dock_reveal_is_current(&replacement, &replacement, false));
    }
    #[test]
    fn clipboard_mount_identity_and_content_reveal_follow_exact_current_receipt() {
        let owner = MountOwner::default();
        let first = owner.attach();
        let first_key = super::floating_key_for_receipt(&first);
        let first_mount = super::floating_workspace::MountIdentity {
            generation: first.generation(),
            session_epoch: first.owner_identity(),
        };
        assert_eq!(
            first_key,
            super::floating_workspace::FloatingWindowKey::ClipboardModify(
                super::floating_workspace::ClipboardModifyWindowId(
                    first.owner_identity(),
                    first.generation(),
                ),
            )
        );
        assert!(super::floating_content_reveal_is_current(&first, &first, false, true));
        assert!(!super::floating_content_reveal_is_current(&first, &first, false, false));

        let replacement = owner.attach();
        let replacement_mount = super::floating_workspace::MountIdentity {
            generation: replacement.generation(),
            session_epoch: replacement.owner_identity(),
        };
        assert_ne!(first_key, super::floating_key_for_receipt(&replacement));
        assert_ne!(first_mount, replacement_mount);
        assert!(!super::floating_content_reveal_is_current(&first, &replacement, false, true));
        assert!(!super::floating_content_reveal_is_current(&replacement, &replacement, true, true));
    }
    #[test]
    fn independent_clipboard_views_cannot_alias_owner_identity_at_same_generation() {
        let first = MountOwner::default().attach();
        let replacement = MountOwner::default().attach();
        assert_eq!(first.generation(), replacement.generation());
        assert_ne!(
            super::floating_key_for_receipt(&first),
            super::floating_key_for_receipt(&replacement),
        );
        assert_ne!(
            super::floating_workspace::MountIdentity {
                generation: first.generation(),
                session_epoch: first.owner_identity(),
            },
            super::floating_workspace::MountIdentity {
                generation: replacement.generation(),
                session_epoch: replacement.owner_identity(),
            },
        );
    }
    #[test]
    fn deferred_review_reveal_requires_exact_review_visibility_and_cancel_focus() {
        let owner = MountOwner::default();
        let receipt = owner.attach();
        let valid = || {
            super::review_content_reveal_is_current(
                &receipt,
                &receipt,
                false,
                false,
                7,
                Some(7),
                11,
                11,
                true,
                true,
                true,
            )
        };
        assert!(valid());
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            None,
            11,
            11,
            true,
            true,
            true,
        ));
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            Some(8),
            11,
            11,
            true,
            true,
            true,
        ));
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            Some(7),
            11,
            12,
            true,
            true,
            true,
        ));
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            Some(7),
            11,
            11,
            false,
            true,
            true,
        ));
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            Some(7),
            11,
            11,
            true,
            false,
            true,
        ));
        assert!(!super::review_content_reveal_is_current(
            &receipt,
            &receipt,
            false,
            false,
            7,
            Some(7),
            11,
            11,
            true,
            true,
            false,
        ));
    }
    #[test]
    fn stage_picker_escape_is_scoped_to_the_open_modify_picker() {
        use super::{Modifiers, Section, picker_escape_target};
        let plain = Modifiers::default();
        assert_eq!(picker_escape_target(Section::Modify, Some(42), "escape", plain), Some(42));
        assert_eq!(picker_escape_target(Section::Modify, None, "escape", plain), None);
        assert_eq!(picker_escape_target(Section::Templates, Some(42), "escape", plain), None);
        assert_eq!(picker_escape_target(Section::Modify, Some(42), "enter", plain), None);
        assert_eq!(picker_escape_target(Section::Modify, Some(42), "escape", Modifiers { shift: true, ..plain }), None);
    }
    #[::core::prelude::v1::test]
    fn effect_receipts_and_held_confirm_are_exact() {
        use multi_launcher::clipboard_modify::coordinator::OperationId;
        let current = EffectReceipt {
            source: 1,
            stages: 2,
            preview: OperationId(3),
            section_revision: 1,
        };
        assert!(
            current
                == EffectReceipt {
                    source: 1,
                    stages: 2,
                    preview: OperationId(3),
                    section_revision: 1
                }
        );
        assert!(
            current
                != EffectReceipt {
                    source: 1,
                    stages: 2,
                    preview: OperationId(4),
                    section_revision: 1
                }
        );
        assert!(
            current
                != EffectReceipt {
                    source: 2,
                    stages: 2,
                    preview: OperationId(3),
                    section_revision: 1
                }
        );
        assert!(
            current
                != EffectReceipt {
                    source: 1,
                    stages: 2,
                    preview: OperationId(3),
                    section_revision: 2
                }
        );
        assert!(current_completion(Some(7), 7));
        assert!(!current_completion(None, 7));
        assert!(!current_completion(Some(8), 7));
        assert!(held_activation(true, Default::default(), "enter"));
        assert!(held_activation(true, Default::default(), "space"));
        assert!(!held_activation(false, Default::default(), "enter"));
    }
    #[test]
    fn section_effect_scope_excludes_wrong_controls() {
        use super::{EffectKind, Section, section_allows_effect};
        assert!(section_allows_effect(Section::Modify, EffectKind::Copy));
        assert!(section_allows_effect(Section::Templates, EffectKind::Apply));
        assert!(section_allows_effect(
            Section::SavedPipelines,
            EffectKind::Apply
        ));
        assert!(!section_allows_effect(Section::Templates, EffectKind::Copy));
        assert!(!section_allows_effect(
            Section::SavedPipelines,
            EffectKind::ApplyClose
        ));
        assert!(!section_allows_effect(Section::Help, EffectKind::Apply));
    }
    #[test]
    fn preview_wrap_control_is_available_for_saved_pipeline_results() {
        use super::{Section, section_has_preview_wrap_control};
        for section in [Section::Modify, Section::Templates, Section::SavedPipelines] {
            assert!(section_has_preview_wrap_control(section));
        }
        for section in [Section::ManageTemplates, Section::ManagePipelines, Section::Help] {
            assert!(!section_has_preview_wrap_control(section));
        }
    }
    #[test]
    fn pipeline_stage_receipts_reject_old_section_and_mount() {
        use super::{Section, StageOwner, stage_receipt_current};
        assert!(stage_receipt_current(
            StageOwner::Pipeline(7),
            Section::ManagePipelines,
            2,
            2,
            true
        ));
        assert!(!stage_receipt_current(
            StageOwner::Pipeline(7),
            Section::ManagePipelines,
            2,
            3,
            true
        ));
        assert!(!stage_receipt_current(
            StageOwner::Pipeline(7),
            Section::ManagePipelines,
            2,
            2,
            false
        ));
        assert!(!stage_receipt_current(
            StageOwner::Pipeline(7),
            Section::Modify,
            2,
            2,
            true
        ));
    }
    #[test]
    fn old_mount_pump_and_old_large_consent_are_rejected() {
        let owner = MountOwner::default();
        let old = owner.attach();
        let new = owner.attach();
        assert!(!pump_is_current(3, 4, true, &old, &new));
        assert!(pump_is_current(4, 4, true, &new, &new));
        assert!(!consent_is_current(3, 4, LARGE_SOURCE + 1));
        assert!(!consent_is_current(4, 4, LARGE_SOURCE));
        assert!(consent_is_current(4, 4, LARGE_SOURCE + 1));
    }
    #[test]
    fn read_completion_rejects_edited_source_and_reopened_mount() {
        let owner = MountOwner::default();
        let old = owner.attach();
        let mut displayed = "draft";
        let completion = "clipboard";
        if read_result_current(true, &old, &old, 1, 1, 3, 4) {
            displayed = completion;
        }
        assert_eq!(displayed, "draft");
        let new = owner.attach();
        if read_result_current(true, &old, &new, 1, 2, 3, 3) {
            displayed = completion;
        }
        assert_eq!(displayed, "draft");
        assert!(read_result_current(true, &new, &new, 2, 2, 4, 4));
    }
    #[test]
    fn deferred_worker_rearms_only_current_unattempted_intents() {
        use super::deferred_read_after_worker;
        assert_eq!(
            deferred_read_after_worker(true, true, true, None),
            Some(true)
        );
        assert_eq!(deferred_read_after_worker(true, false, true, None), None);
        assert_eq!(deferred_read_after_worker(true, true, false, None), None);
        assert_eq!(
            deferred_read_after_worker(true, true, true, Some(false)),
            None
        );
        assert_eq!(
            deferred_read_after_worker(false, true, true, None),
            Some(false)
        );
        assert_eq!(deferred_read_after_worker(false, false, true, None), None);
    }
    #[test]
    fn admitted_read_consumes_only_the_request_it_supersedes() {
        use super::{begin_read_intent, effective_read_intent};
        let mut queued = Some(false);
        assert!(!effective_read_intent(true, queued));
        assert!(!begin_read_intent(true, &mut queued));
        assert_eq!(queued, None);
        assert_eq!(
            super::deferred_read_after_worker(false, false, true, queued),
            None
        );
        let mut queued = Some(true);
        assert!(!begin_read_intent(false, &mut queued));
        assert_eq!(queued, None);
        let mut queued = Some(true);
        assert!(begin_read_intent(true, &mut queued));
        assert_eq!(queued, None);
    }
    #[test]
    fn protected_read_categories_do_not_publish_backend_details() {
        use multi_launcher::clipboard_modify::clipboard::ClipboardError;
        assert_eq!(
            redacted_read_error(ClipboardError::ProtectedItem),
            "This clipboard item was copied privately."
        );
        assert!(
            !redacted_read_error(ClipboardError::Busy("synthetic secret".into()))
                .contains("synthetic secret")
        );
    }
    #[test]
    fn explicit_empty_optional_separator_differs_from_default() {
        use multi_launcher::clipboard_modify::{
            defaults::default_catalog,
            executor::execute_stages,
            model::{OperationId, StageArguments, StageSpec},
        };
        use std::sync::atomic::AtomicBool;
        let stage = |separator| StageSpec {
            operation: OperationId::JoinLines,
            arguments: StageArguments {
                separator,
                ..Default::default()
            },
        };
        let cancel = AtomicBool::new(false);
        let catalog = default_catalog();
        assert_eq!(
            execute_stages("a\nb", &[stage(None)], &catalog, &cancel).unwrap(),
            "a b"
        );
        assert_eq!(
            execute_stages("a\nb", &[stage(Some(String::new()))], &catalog, &cancel).unwrap(),
            "ab"
        );
    }
    #[test]
    fn only_exact_stock_modify_actions_are_admitted() {
        let root = multi_launcher::plugins::clipboard_modify::bare_modify_opener("cm").unwrap();
        let modify =
            multi_launcher::plugins::clipboard_modify::bare_modify_opener("cm modify").unwrap();
        assert!(current_provider("cm", &root, None, None));
        assert!(current_provider("cm modify", &modify, None, None));
        assert!(!current_provider("cm help", &root, None, None));
        assert!(!current_provider("cm modify", &root, None, None));
        for query in [
            "cm template",
            "cm apply",
            "cm help",
            "cm manage-templates",
            "cm manage-pipelines",
        ] {
            let action =
                multi_launcher::plugins::clipboard_modify::bare_modify_opener(query).unwrap();
            assert!(current_provider(query, &action, None, None));
            let mut forged = action.clone();
            forged.label.push('!');
            assert!(!current_provider(query, &forged, None, None));
        }
    }
    #[test]
    fn undo_route_requires_exact_stock_action_query_and_enablement() {
        use std::collections::HashSet;
        let action =
            multi_launcher::plugins::clipboard_modify::bare_undo_action("cm undo").unwrap();
        assert!(current_undo_provider("cm undo", &action, None, None));
        assert!(!current_undo_provider("cm undo extra", &action, None, None));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_undo_provider("cm undo", &forged, None, None));
        assert!(!current_undo_provider(
            "cm undo",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let commands = multi_launcher::plugins::clipboard_modify::admitted_modify_commands();
        assert_eq!(
            commands
                .iter()
                .map(|action| action.action.as_str())
                .collect::<Vec<_>>(),
            vec![
                "query:cm",
                "query:cm modify",
                "query:cm template",
                "query:cm apply",
                "query:cm manage-templates",
                "query:cm manage-pipelines",
                "query:cm help",
                "query:cm undo"
            ]
        );
    }
}
