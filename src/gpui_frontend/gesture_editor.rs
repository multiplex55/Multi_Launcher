//! Retained checked editor for the supported Mouse Gestures subset.
use super::*;
pub(super) mod host;
mod jump;
mod bind_action;
mod query_picker;
mod recorder;
use gpui_kit::base::{Radio, RadioGroup, Selectable};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use multi_launcher::mouse_gestures::db::{BindingKind, GestureEntry};
use multi_launcher::mouse_gestures::engine::DirMode;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::mouse_gestures::{BindingEditBasis, BindingEditPayload, ExecuteBindingTarget, GestureEdit, GestureEditorSnapshot, GpuiGestureOwner, QueryBindingTarget};
use multi_launcher::settings::{ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value};

pub(in crate::gpui_frontend) fn dispatch_binding_jump(
    editor: &Entity<GestureEditor>,
    receipt: PhysicalKeydown,
    window: &mut Window,
    app: &mut App,
) -> bool {
    let child = editor.read(app).binding_child.clone();
    child.is_some_and(|child| {
        child.update(app, |child, cx| child.handle_binding_jump(receipt, window, cx))
    })
}

pub(in crate::gpui_frontend) fn dispatch_editor_jump(
    editor: &Entity<GestureEditor>, receipt: PhysicalKeydown, window: &mut Window, app: &mut App,
) -> bool {
    editor.update(app, |editor, cx| editor.handle_editor_jump(receipt, window, cx))
}

fn direction_tokens_hint(mode: DirMode) -> &'static str {
    match mode {
        DirMode::Four => "Directions: U D L R",
        DirMode::Eight => "Directions: 1 2 3 4 6 7 8 9",
    }
}

fn binding_enabled_content(
    label: &'static str,
    enabled: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> impl IntoElement {
    div().flex().items_center().gap_2()
        .child(CheckboxIndicator::new().checked(enabled).size(px(18.0)).rounded(px(3.0)).border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .when(enabled, |indicator| indicator.bg(appearance::to_hsla(palette.accent)).text_color(appearance::to_hsla(palette.primary_text)))
            .items_center().justify_center().child(if enabled { "✓" } else { "" }))
        .when(!label.is_empty(), |content| content.child(Label::new(label)))
}

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::MouseGestures;
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 720.0,
    height: 420.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.0,
    height: 320.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 980.0,
    height: 760.0,
};

const TITLE_HEIGHT: f32 = 36.0;

fn collapsed_geometry(
    fitted: floating_workspace::FittedFloatingRect,
    available: AppliedWindowSize,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed { fitted.fit_title_only(TITLE_HEIGHT, available) } else { fitted }
}

fn title_drag_geometry(
    fitted: floating_workspace::FittedFloatingRect,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed { fitted.drag_visible_size() } else { fitted }
}

#[derive(Clone)]
pub(super) struct FocusReturn {
    pub focus: FocusHandle,
    pub owner: Option<(
        floating_workspace::FloatingWindowKey,
        floating_workspace::MountIdentity,
    )>,
    pub search: bool,
    pub window: WindowId,
    pub native: Option<NativeWindow>,
    pub visibility_revision: u64,
}

pub(super) enum CloseAttempt {
    Refused,
    Closed {
        owned_focus: bool,
        focus_return: Option<FocusReturn>,
    },
}

#[derive(Clone)]
struct GestureHostReceipt {
    mount: utility_mount::MountReceipt,
    window: WindowId,
    native: NativeWindow,
    popout: bool,
    effect_authority: Arc<AtomicBool>,
    transition: u64,
    visibility_revision: u64,
}

impl GestureHostReceipt {
    fn native_is_foreground(&self, visibility: &RootVisibility) -> bool {
        self.effect_authority.load(Ordering::Acquire) && if self.popout {
            checked_hash_popup_visible(self.native)
                && current_foreground_identity() == Some(self.native.identity)
        } else {
            native_current(visibility, self.visibility_revision, self.native)
        }
    }

    fn owns_window(
        &self,
        mount: &utility_mount::MountReceipt,
        window: WindowId,
        native: Option<NativeWindow>,
        transition: u64,
    ) -> bool {
        self.mount.is_current()
            && self.mount.matches(mount)
            && self.window == window
            && Some(self.native) == native
            && self.transition == transition
    }
}

#[derive(Clone)]
struct GestureOperationReceipt {
    host: GestureHostReceipt,
    generation: u64,
}

#[derive(Clone)]
pub(super) struct DashboardAddOrigin {
    pub(super) revision: u64,
    pub(super) epoch: u64,
    pub(super) root_window: WindowId,
    pub(super) root_native: NativeWindow,
    pub(super) source: Arc<dashboard::Source>,
    pub(super) layout_current: Arc<dyn Fn() -> bool + Send + Sync>,
}

fn dashboard_add_epoch_current(expected: u64, actual: u64, popup: bool) -> bool {
    actual == expected || (popup && actual == expected.wrapping_add(1))
}

fn dashboard_focus_editor_ready(open: bool, available: bool) -> bool {
    !open || available
}

fn claim_dashboard_focus(authority: Option<&Arc<AtomicBool>>, request: &Arc<AtomicBool>) -> bool {
    authority.is_some_and(|current| Arc::ptr_eq(current, request))
        && request.swap(false, Ordering::AcqRel)
}

fn add_transfer_source_matches(
    issued: &utility_mount::MountReceipt, source: &utility_mount::MountReceipt,
    issued_native: NativeWindow, source_native: NativeWindow, target_popup: bool,
) -> bool {
    target_popup && issued.matches(source) && issued_native == source_native
}

fn claim_add_name(claimed: &AtomicBool) -> bool { !claimed.swap(true, Ordering::AcqRel) }

impl DashboardAddOrigin {
    pub(super) fn current(&self, root: &RootWindow, cx: &App, popup: bool) -> bool {
        #[cfg(windows)]
        if root.root_visibility.has_current_visibility_request() { return false; }
        root.gesture_membership_enabled() && !root.restart_admission.is_fenced()
            && Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.root_window.is_some_and(|window| window.window_id() == self.root_window)
            && root.native_window == Some(self.root_native)
            && root.root_visibility.is_current(self.revision, true)
            && root.dashboard_body_owned(cx)
            && !root.root_menu_or_dialog_open(&[])
            && dashboard_add_epoch_current(self.epoch, root.dashboard_epoch, popup)
            && (self.layout_current)()
    }
}

#[derive(Clone)]
struct AddOpenRequest {
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    origin: DashboardAddOrigin,
    target_popup: bool,
    claimed: Arc<AtomicBool>,
}

#[derive(Clone)]
struct FocusOpenRequest {
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    origin: DashboardAddOrigin,
    target: dashboard::DashboardGestureFocusTarget,
    target_popup: bool,
    claim: Arc<AtomicBool>,
}

impl GestureOperationReceipt {
    fn can_settle(&self, mount: &utility_mount::MountReceipt, transition: u64, active: Option<u64>) -> bool {
        self.host.mount.is_current()
            && self.host.mount.matches(mount)
            && self.host.transition == transition
            && active == Some(self.generation)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowProjection {
    Query,
    Bindings,
    Selection,
    Directions,
    Recording { label_changed: bool },
    Execute,
}

fn editable_query(binding: &multi_launcher::mouse_gestures::db::BindingEntry) -> bool {
    binding.kind.uses_query()
}

const QUERY_EXECUTE_SCOPE: &str = "Runs the first result when its action supports gesture execution. Otherwise, the search stays open.";

fn token_row_current<T: PartialEq>(selected: Option<usize>, index: usize, basis: Option<&T>, stored: Option<&T>) -> bool {
    selected == Some(index) && basis.is_some() && basis == stored
}

fn imported_tokens(text: &str) -> String { text.trim().to_owned() }

fn stored_tokens(row: &multi_launcher::mouse_gestures::db::GestureEntry) -> String { row.tokens.clone() }

fn editable_executable(binding: &multi_launcher::mouse_gestures::db::BindingEntry) -> bool {
    multi_launcher::plugins::mouse_gestures::gesture_executable(binding).is_some()
        && !binding.label.contains(['\r', '\n'])
        && binding.args.as_deref().is_none_or(|args| !args.contains(['\r', '\n']))
}

fn native_current(visibility: &RootVisibility, revision: u64, native: NativeWindow) -> bool {
    #[cfg(windows)]
    { visibility.is_current_visible_revision(revision, native) && current_foreground_identity() == Some(native.identity) }
    #[cfg(not(windows))]
    { let _ = (visibility, revision, native); false }
}

pub(super) fn current_provider(query: &str, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled.is_none_or(|set| set.contains("mouse_gestures"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "mouse_gestures")
        && search_providers::search_routed([&search_providers::MouseGestureEdit as &dyn Plugin], query, enabled, caps)
            .iter().any(|(name, row)| name == "mouse_gestures" && row == action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CatalogRow {
    revision: u64,
    index: usize,
}

impl CatalogRow {
    fn matches(self, revision: u64, rows: &[GestureEntry], expected: &GestureEntry) -> bool {
        self.revision == revision && rows.get(self.index) == Some(expected)
    }

    fn toggle(self, revision: u64, rows: &[GestureEntry], expected: &GestureEntry,
        focused: Option<Self>, enabled: bool) -> Option<GestureEdit> {
        if !self.matches(revision, rows, expected) || focused != Some(self) || expected.enabled == enabled
        {
            return None;
        }
        Some(GestureEdit::Enabled { index: self.index, expected: expected.clone(), enabled })
    }
}

fn catalog_dimensions(width: f32, height: f32) -> (f32, f32) {
    // Match the stock split after panel padding. Leave the host title, toolbar
    // and heading visible, and let the outer scroll handle narrow wrapped hosts.
    let width = ((width - 24.) * 0.42).clamp(260., 380.);
    (width, (height - TITLE_HEIGHT - 96.).max(120.))
}

fn binding_can_toggle(entry: &multi_launcher::mouse_gestures::db::BindingEntry) -> bool {
    // Enablement is addressed by slot and the full expected gesture. Matching
    // sibling values can arise from the previous toggle and must be reversible.
    multi_launcher::plugins::mouse_gestures::gpui_binding_supported(entry)
        && !entry.label.contains(['\r', '\n'])
        && (entry.kind != BindingKind::Execute
            || entry.args.as_deref().is_none_or(|args| !args.contains(['\r', '\n'])))
}

fn binding_enable_edit(index: usize, row: &GestureEntry, slot: usize, enabled: bool) -> Option<GestureEdit> {
    let entry = row.bindings.get(slot)?;
    (binding_can_toggle(entry) && entry.enabled != enabled).then(|| GestureEdit::BindingEnabled {
        index, expected: row.clone(), binding: slot, enabled,
    })
}

fn catalog_order(rows: &[GestureEntry]) -> Vec<usize> {
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_by_cached_key(|&index| rows[index].label.to_lowercase());
    order
}

#[derive(Debug, PartialEq, Eq)]
enum ReloadSelection {
    Retain(usize),
    Project(usize),
    Clear,
}

fn reload_selection(selected: Option<usize>, basis: Option<&GestureEntry>, rows: &[GestureEntry]) -> ReloadSelection {
    if let Some((index, expected)) = selected.zip(basis) {
        if rows.get(index) == Some(expected) {
            return ReloadSelection::Retain(index);
        }
        if let Some(moved) = rows.iter().position(|row| row == expected) {
            return ReloadSelection::Retain(moved);
        }
    }
    catalog_order(rows).first().copied().map_or(ReloadSelection::Clear, ReloadSelection::Project)
}

fn selection_after_delete(selected: Option<usize>, removed: usize, survivors: &[GestureEntry]) -> Option<usize> {
    match selected {
        Some(index) if index < removed => Some(index),
        Some(index) if index > removed => Some(index - 1),
        _ => catalog_order(survivors).first().copied(),
    }
}

fn selection_to_refresh(selected: Option<usize>, edited_index: Option<usize>) -> Option<usize> {
    selected.filter(|index| edited_index.is_none_or(|target| target == *index))
}

fn rename_allowed(dirty: bool, retained: Option<&(CatalogRow, GestureEntry, String)>,
    key: CatalogRow, expected: &GestureEntry) -> bool {
    !dirty || retained.is_some_and(|(row, entry, _)| *row == key && entry == expected)
}

pub(super) struct GestureEditor {
    jump: Option<jump::Jump>,
    pub open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    owner: Arc<GpuiGestureOwner>,
    mount_owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) host_native: Option<NativeWindow>,
    pub(super) host_popout: bool,
    effect_authority: Arc<AtomicBool>,
    pub(super) rehosting: bool,
    transition: Option<host::Transition>,
    lost_host: Option<GestureHostReceipt>,
    last_focus: host::ToolFocus,
    transition_generation: u64,
    operation_generation: u64,
    active_operation: Option<u64>,
    pending_projection: Option<RowProjection>,
    focus: FocusHandle,
    title_focus: FocusHandle,
    collapse_focus: FocusHandle,
    close_focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    collapsed: bool,
    initial_size: PreferredWindowSize,
    initial_size_applied: bool,
    return_focus: Option<FocusReturn>,
    row_enabled_focus: Vec<FocusHandle>,
    row_focus_revision: Option<u64>,
    name: Entity<InputState>,
    tokens: Entity<InputState>,
    binding: Entity<InputState>,
    query: Entity<InputState>,
    execute_label: Entity<InputState>,
    execute_target: Entity<InputState>,
    execute_args: Entity<InputState>,
    snapshot: Option<GestureEditorSnapshot>,
    selected: Option<usize>,
    selected_basis: Option<multi_launcher::mouse_gestures::db::GestureEntry>,
    selected_query: Option<usize>,
    selected_execute: Option<usize>,
    pending_bind_open: bool,
    pending_add_open: Option<AddOpenRequest>,
    pending_focus_open: Option<FocusOpenRequest>,
    focus_authority: Option<Arc<AtomicBool>>,
    dashboard_mutation: Option<Arc<AtomicBool>>,
    binding_child: Option<Entity<bind_action::BindAction>>,
    initial_snapshot_pending: bool,
    initial_start_from_render: bool,
    renaming: bool,
    rename_draft: Option<(CatalogRow, GestureEntry, String)>,
    catalog_dialog: u64,
    settings_baseline_valid: bool,
    pub(super) busy: bool,
    enabled: bool,
    practice: bool,
    pending_apply: Option<(Option<bool>, Option<bool>)>,
    status: Option<String>,
    settings_error: Option<String>,
    enable_lease: Option<Arc<AtomicBool>>,
    enable_blur: Option<Subscription>,
    enable_active: Option<Subscription>,
    token_copy: Option<Arc<AtomicBool>>,
    token_copy_guard: Option<Subscription>,
    recording: Option<recorder::Recording>,
    recording_preview: Option<recorder::RecordedStroke>,
}

impl GestureEditor {
    pub(super) fn binding_reset_receipt(
        &self, root: &RootWindow, cx: &App,
    ) -> Option<utility_host::GestureChildResetReceipt> {
        let native = self.host_native?;
        if !self.open || self.rehosting || self.transition.is_some() || self.lost_host.is_some()
            || !self.mount.is_current() || !native_window_is_valid(native) || !self.host_is_tracked(root, native)
        { return None; }
        let child = self.binding_child.as_ref()?;
        child.read(cx).native_reset_receipt(child.entity_id(), &self.mount, self.host.window_id(), native)
    }

    pub(super) fn with_binding_reset_geometry<R>(
        &self, cx: &mut Context<Self>, f: impl FnOnce(&mut utility_host::ShellGeometry) -> R,
    ) -> Option<R> {
        self.binding_child.as_ref()?.update(cx, |child, _| child.with_native_reset_geometry(f))
    }

    pub(super) fn drain_binding_geometry(
        &self, detach: bool, cx: &mut Context<Self>,
    ) -> Option<utility_host::GestureChildGeometryDrain> {
        self.binding_child.as_ref()?.update(cx, |child, _| child.drain_native_geometry(detach))
    }

    pub(super) fn revoke_token_copy(&mut self) {
        if let Some(lease) = self.token_copy.take() { lease.store(false, Ordering::Release); }
        self.token_copy_guard = None;
    }

    fn token_ui_unblocked(&self, window: &mut Window, cx: &mut App) -> bool {
        let contexts = window.context_stack();
        !window.has_active_prompt() && !window.has_active_dialog(cx)
            && !context_stack_has_primary(&contexts, "PopupMenu")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && !context_stack_has_primary(&contexts, "Dialog")
            && (self.host_popout || self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.action_sheet.is_none() && root.context_favorite_popup.is_none()
                    && !root.file_menu_open && !root.settings_menu_open && !root.help_menu_open
            }))
    }

    fn token_row_is_current(&self, index: usize, expected: &multi_launcher::mouse_gestures::db::GestureEntry) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            self.owner.editor_snapshot_is_current(snapshot)
                && token_row_current(self.selected, index, self.selected_basis.as_ref(), snapshot.database.gestures.get(index))
                && self.selected_basis.as_ref() == Some(expected)
        })
    }

    fn export_tokens(&mut self, index: usize, expected: multi_launcher::mouse_gestures::db::GestureEntry,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.token_copy.is_some() || !self.current(window, cx)
            || !self.token_ui_unblocked(window, cx) || !self.token_row_is_current(index, &expected) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let Some(native) = self.host_native else { return; };
        let Some(permit) = root.restart_admission.admit() else { return; };
        let host = self.receipt_for(native, root.root_visibility.request_revision.load(Ordering::Acquire));
        let visibility = root.root_visibility.clone();
        let admission = root.restart_admission.clone();
        let Some(focus) = window.focused(cx) else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let inactive = lease.clone();
        let inactive = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.store(false, Ordering::Release); }
        });
        self.token_copy_guard = Some(Subscription::join(blur, inactive));
        self.token_copy = Some(lease.clone());
        let worker_lease = lease.clone();
        let text = stored_tokens(&expected);
        let owner = self.owner.clone();
        let snapshot = self.snapshot.clone().unwrap();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
                && owner.editor_snapshot_is_current(&snapshot) && host.native_is_foreground(&visibility);
            super::external_launch::copy_if_current(&multi_launcher::clipboard_modify::ArboardClipboardBackend, &text, &current)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !view.token_copy.as_ref().is_some_and(|live| Arc::ptr_eq(live, &lease)) { return; }
                view.token_copy = None;
                view.token_copy_guard = None;
                if lease.load(Ordering::Acquire) && view.token_row_is_current(index, &expected) {
                    view.status = Some(match result { Ok(()) => "Stored tokens copied.".into(), Err(error) => error });
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn directory_loaded(&self) -> Result<bool, &'static str> {
        if self.snapshot.is_some() { Ok(true) }
        else if self.initial_snapshot_pending || self.busy { Ok(false) }
        else { Err("The Mouse Gestures document could not be loaded.") }
    }

    /// Reveal the exact published binding after the destination owns focus.
    pub(super) fn reveal_directory_binding(
        &mut self,
        publication: u64,
        entry: &multi_launcher::hotkey::directory::EntryId,
        gesture_index: usize,
        binding_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.busy || self.rehosting || self.lost_host.is_some() || self.binding_child.is_some()
            || self.dirty(cx) || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return Err("Finish the current Mouse Gestures edit first.");
        }
        let snapshot = self.snapshot.as_ref().ok_or("Mouse Gestures is unavailable.")?;
        if !self.owner.editor_snapshot_is_current(snapshot)
            || !multi_launcher::plugins::mouse_gestures::hotkey_directory_binding_matches_committed(
                publication, entry, gesture_index, binding_index, &snapshot.database,
            )
        {
            return Err("The Mouse Gesture binding changed after publication.");
        }
        let row = snapshot.database.gestures.get(gesture_index)
            .ok_or("The Mouse Gesture is no longer present.")?.clone();
        let basis = BindingEditBasis::capture(&row, binding_index)
            .ok_or("The Mouse Gesture binding is unavailable or ambiguous.")?;
        if snapshot.database.gestures.iter().filter(|item| **item == row).count() != 1 {
            return Err("The Mouse Gesture is ambiguous.");
        }
        self.select(gesture_index, window, cx);
        self.open_binding(gesture_index, row, Some(basis), window, cx);
        if self.binding_child.is_none() {
            return Err("The Mouse Gesture binding could not be opened.");
        }
        Ok(())
    }

    fn new(
        root: WeakEntity<RootWindow>,
        owner: Arc<GpuiGestureOwner>,
        controller: JumpModeController,
        initial_size: PreferredWindowSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let jump = Some(jump::Jump::new(controller));
        Self { jump, open: true, root, owner, mount_owner, mount, host: window.window_handle(),
            host_native: checked_native_window(window).ok().flatten(),
            host_popout: false, effect_authority: Arc::new(AtomicBool::new(true)), rehosting: false, transition: None, lost_host: None, token_copy: None, token_copy_guard: None,
            last_focus: host::ToolFocus::Panel,
            transition_generation: 0, operation_generation: 0, active_operation: None,
            pending_projection: None, focus: cx.focus_handle(), recording: None, recording_preview: None,
            title_focus: cx.focus_handle(), collapse_focus: cx.focus_handle(),
            close_focus: cx.focus_handle(), resize_focus: cx.focus_handle(),
            body_scroll: ScrollHandle::new(), collapsed: false, initial_size,
            initial_size_applied: false, return_focus: None, row_enabled_focus: Vec::new(), row_focus_revision: None, catalog_dialog: 0,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Gesture name")),
            tokens: cx.new(|cx| InputState::new(window, cx).placeholder(direction_tokens_hint(DirMode::Four))),
            binding: cx.new(|cx| InputState::new(window, cx).placeholder("Binding name")),
            query: cx.new(|cx| InputState::new(window, cx).placeholder("Search query")),
            execute_label: cx.new(|cx| InputState::new(window, cx).placeholder("Execute binding name")),
            execute_target: cx.new(|cx| InputState::new(window, cx).placeholder("Local path or HTTP(S) URL")),
            execute_args: cx.new(|cx| InputState::new(window, cx).placeholder("Arguments")),
            snapshot: None, selected: None, selected_basis: None, selected_query: None, selected_execute: None, pending_bind_open: false, pending_add_open: None, pending_focus_open: None, focus_authority: None, dashboard_mutation: None, binding_child: None, initial_snapshot_pending: true, initial_start_from_render: false, renaming: false, rename_draft: None, settings_baseline_valid: false, busy: true, enabled: true, practice: false, pending_apply: None, status: None, settings_error: None, enable_lease: None, enable_blur: None, enable_active: None }
    }

    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }

    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }

    pub(super) fn floating_mount_is_current(&self, mount: floating_workspace::MountIdentity) -> bool {
        !self.host_popout && self.open && self.mount.is_current() && self.floating_mount_identity() == mount
    }

    fn apply_initial_size_once(&mut self) -> Option<PreferredWindowSize> {
        if self.initial_size_applied {
            return None;
        }
        self.initial_size_applied = true;
        Some(self.initial_size)
    }

    fn attach_fresh_mount(&mut self) {
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        self.mount = self.mount_owner.attach();
        self.effect_authority = Arc::new(AtomicBool::new(true));
        self.collapsed = false;
        self.open = true;
        self.busy = true;
        self.status = None;
        self.initial_snapshot_pending = true;
        self.initial_start_from_render = false;
    }

    fn start_initial_snapshot(&mut self, mount: utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.initial_snapshot_pending || !mount.is_current() || !mount.matches(&self.mount) || !self.open {
            return;
        }
        self.initial_start_from_render = true;
        self.run_checked(None, None, window, cx);
    }

    fn record_return_focus(&mut self, focus: Option<FocusReturn>, window: &Window, cx: &App) {
        if !self.owns_floating_focus(window, cx) {
            self.return_focus = focus;
        }
    }

    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.title_focus.is_focused(window)
            || self.collapse_focus.is_focused(window)
            || self.close_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
    }

    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }

    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    fn close_for_workspace(
        &mut self,
        mount: floating_workspace::MountIdentity,
        escape: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<CloseAttempt> {
        if !self.floating_mount_is_current(mount) || self.busy || self.rehosting || self.binding_child.is_some() {
            return None;
        }
        if self.cancel_recording(cx) && escape {
            return Some(CloseAttempt::Refused);
        }
        if escape && self.renaming {
            self.renaming = false;
            self.rename_draft = None;
            cx.notify();
            return Some(CloseAttempt::Refused);
        }
        if self.renaming {
            return None;
        }
        if self.dirty(cx) {
            self.status = Some("Save or discard the current draft before closing.".into());
            self.collapsed = false;
            self.body_scroll.scroll_to_bottom();
            cx.notify();
            return Some(CloseAttempt::Refused);
        }
        let owned_focus = self.owns_floating_focus(window, cx);
        let focus_return = self.return_focus.take();
        self.open = false;
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        self.recording_preview = None;
        self.mount_owner.retire();
        self.status = None;
        cx.notify();
        Some(CloseAttempt::Closed { owned_focus, focus_return })
    }

    fn body_scroll_handle(&self) -> ScrollHandle {
        self.body_scroll.clone()
    }

    fn collapsed(&self) -> bool {
        self.collapsed
    }

    fn toggle_collapsed(&mut self, mount: floating_workspace::MountIdentity, cx: &mut Context<Self>) {
        if self.floating_mount_is_current(mount) {
            self.collapsed = !self.collapsed;
            self.cancel_recording(cx);
        }
    }

    fn current(&self, window: &Window, cx: &App) -> bool {
        self.open && !self.rehosting && self.lost_host.is_none() && self.mount.is_current()
            && window.is_window_active() && self.host.window_id() == window.window_handle().window_id()
            && self.host_native.is_some_and(|native| {
                checked_native_window(window).ok().flatten() == Some(native)
                    && self.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        !root.restart_admission.is_fenced()
                            && (self.host_popout || root.action_sheet.is_none())
                            && self.host_is_tracked(root, native)
                            && self.receipt_for(native, root.root_visibility.request_revision.load(Ordering::Acquire))
                                .native_is_foreground(&root.root_visibility)
                    })
            })
    }

    fn sync_row_focus(&mut self, cx: &App) {
        let revision = self.snapshot.as_ref().map(|snapshot| snapshot.revision);
        if self.row_focus_revision != revision {
            self.row_enabled_focus.clear();
            self.row_focus_revision = revision;
        }
        let count = self.snapshot.as_ref().map_or(0, |snapshot| snapshot.database.gestures.len());
        self.row_enabled_focus.resize_with(count, || cx.focus_handle());
    }

    fn focused_row(&self, window: &Window) -> Option<CatalogRow> {
        let revision = self.row_focus_revision?;
        let index = self.row_enabled_focus.iter().position(|handle| handle.is_focused(window))?;
        Some(CatalogRow { revision, index })
    }

    fn row_enable_authority(&self, index: usize, root: &RootWindow, focus: &FocusHandle, window: &Window, cx: &App) -> bool {
        self.row_enabled_focus.get(index) == Some(focus)
            && self.snapshot.as_ref().is_some_and(|snapshot| self.row_focus_revision == Some(snapshot.revision)
                && self.owner.editor_snapshot_is_current(snapshot))
            && (self.host_popout || !self.collapsed)
            && self.current(window, cx)
            && (self.host_popout || root.external_owner_is_current(Some(focus), window, cx))
    }

    fn begin_operation(&mut self, native: NativeWindow, visibility_revision: u64) -> GestureOperationReceipt {
        self.host_native = Some(native);
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.active_operation = Some(self.operation_generation);
        self.busy = true;
        GestureOperationReceipt {
            host: self.receipt_for(native, visibility_revision),
            generation: self.operation_generation,
        }
    }

    fn settle_operation(&mut self, receipt: &GestureOperationReceipt) -> bool {
        if !self.open || !receipt.can_settle(&self.mount, self.transition_generation, self.active_operation) {
            return false;
        }
        self.active_operation = None;
        self.busy = false;
        true
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.snapshot.as_ref().and_then(|snapshot| snapshot.database.gestures.get(index)).cloned() else { return; };
        self.revoke_dashboard_focus();
        self.install_selection(index, row);
        self.project_pending_row(window, cx);
        cx.notify();
    }

    fn install_selection(&mut self, index: usize, row: GestureEntry) {
        self.revoke_token_copy();
        self.recording_preview = None;
        self.selected = Some(index);
        self.selected_query = row.bindings.iter().position(editable_query);
        self.selected_execute = row.bindings.iter().position(editable_executable);
        self.selected_basis = Some(row);
        self.renaming = false;
        self.pending_projection = Some(RowProjection::Selection);
    }

    fn clear_selection(&mut self) {
        self.selected = None;
        self.selected_basis = None;
        self.selected_query = None;
        self.selected_execute = None;
        self.recording_preview = None;
        self.pending_projection = None;
    }

    fn reconcile_reload(&mut self, rows: &[GestureEntry]) {
        match reload_selection(self.selected, self.selected_basis.as_ref(), rows) {
            ReloadSelection::Retain(index) => {
                // An exact surviving entry still owns its selected binding slots.
                self.selected = Some(index);
            }
            ReloadSelection::Project(index) => self.install_selection(index, rows[index].clone()),
            ReloadSelection::Clear => self.clear_selection(),
        }
    }

    fn project_pending_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(projection) = self.pending_projection.take() else { return; };
        let Some(row) = &self.selected_basis else { return; };
        if matches!(projection, RowProjection::Selection | RowProjection::Recording { label_changed: true }) {
            self.name.update(cx, |input, cx| input.set_value(&row.label, window, cx));
        }
        if matches!(projection, RowProjection::Selection | RowProjection::Query | RowProjection::Bindings) {
            let binding = self.selected_query.and_then(|index| row.bindings.get(index));
            self.binding.update(cx, |input, cx| input.set_value(binding.map_or("", |item| item.label.as_str()), window, cx));
            self.query.update(cx, |input, cx| input.set_value(binding.map_or("", |item| item.action.as_str()), window, cx));
        }
        if matches!(projection, RowProjection::Selection | RowProjection::Directions | RowProjection::Recording { .. }) {
            self.tokens.update(cx, |input, cx| {
                input.set_placeholder(direction_tokens_hint(row.dir_mode), window, cx);
                input.set_value(&row.tokens, window, cx);
            });
        }
        if matches!(projection, RowProjection::Selection | RowProjection::Execute | RowProjection::Bindings) {
            let executable = self.selected_execute.and_then(|index| row.bindings.get(index));
            self.execute_label.update(cx, |input, cx| input.set_value(executable.map_or("", |item| item.label.as_str()), window, cx));
            self.execute_target.update(cx, |input, cx| input.set_value(executable.map_or("", |item| item.action.as_str()), window, cx));
            self.execute_args.update(cx, |input, cx| input.set_value(executable.and_then(|item| item.args.as_deref()).unwrap_or(""), window, cx));
        }
    }

    fn adjust_binding_selection_after_removal(&mut self, removed: usize) -> Option<RowProjection> {
        let shift = |selected: usize| match selected.cmp(&removed) {
            std::cmp::Ordering::Less => Some(selected),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(selected - 1),
        };
        let projection = if self.selected_query == Some(removed) {
            Some(RowProjection::Query)
        } else if self.selected_execute == Some(removed) {
            Some(RowProjection::Execute)
        } else {
            None
        };
        self.selected_query = self.selected_query.and_then(shift);
        self.selected_execute = self.selected_execute.and_then(shift);
        projection
    }

    fn project_pending_row_in_current_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_projection.is_some()
            && self.open
            && !self.rehosting
            && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id()
            && self.host_native.is_some()
            && checked_native_window(window).ok().flatten() == self.host_native
        {
            self.project_pending_row(window, cx);
        }
    }

    fn fields_dirty(&self, cx: &App) -> bool {
        let preferences = self.snapshot.as_ref().is_some_and(|snapshot| self.enabled != snapshot.enabled || self.practice != snapshot.practice_mode);
        let row = self.selected_basis.as_ref().is_some_and(|row| {
            let binding = self.selected_query.and_then(|index| row.bindings.get(index));
            let executable = self.selected_execute.and_then(|index| row.bindings.get(index));
            let projection = self.pending_projection;
            projection != Some(RowProjection::Selection)
                && ((!matches!(projection, Some(RowProjection::Directions | RowProjection::Recording { .. }))
                && self.tokens.read(cx).value().as_str() != row.tokens)
                || (!matches!(projection, Some(RowProjection::Query | RowProjection::Bindings))
                    && (self.binding.read(cx).value().as_str() != binding.map_or("", |item| item.label.as_str())
                        || self.query.read(cx).value().as_str() != binding.map_or("", |item| item.action.as_str())))
                || (!matches!(projection, Some(RowProjection::Execute | RowProjection::Bindings))
                    && (self.execute_label.read(cx).value().as_str() != executable.map_or("", |item| item.label.as_str())
                        || self.execute_target.read(cx).value().as_str() != executable.map_or("", |item| item.action.as_str())
                        || self.execute_args.read(cx).value().as_str() != executable.and_then(|item| item.args.as_deref()).unwrap_or(""))))
        });
        preferences || row
    }

    fn dirty(&self, cx: &App) -> bool {
        self.fields_dirty(cx) || self.renaming || self.rename_draft.is_some()
    }

    pub(super) fn blocks_root_close(&self, cx: &App) -> bool {
        self.busy || self.rehosting || self.lost_host.is_some() || self.binding_child.is_some() || (self.open && self.dirty(cx))
    }

    pub(super) fn recovery_pending(&self) -> bool { self.lost_host.is_some() }

    pub(super) fn set_host_status(&mut self, status: Option<String>) { self.status = status; }

    pub(super) fn revoke_enabled_operation(&mut self) {
        if let Some(lease) = &self.enable_lease { lease.store(false, Ordering::Release); }
    }

    fn catalog_current(&self, key: CatalogRow, expected: &GestureEntry, window: &Window, cx: &App) -> bool {
        !self.busy && self.binding_child.is_none() && self.pending_projection.is_none()
            && (self.host_popout || !self.collapsed) && self.current(window, cx)
            && !window.has_active_prompt()
            && self.snapshot.as_ref().is_some_and(|snapshot| self.owner.editor_snapshot_is_current(snapshot)
                && key.matches(snapshot.revision, &snapshot.database.gestures, expected))
    }

    fn present_rename(&mut self, key: CatalogRow, expected: GestureEntry, window: &mut Window, cx: &mut Context<Self>) {
        if !self.catalog_current(key, &expected, window, cx) || self.renaming || self.fields_dirty(cx)
            || !rename_allowed(self.dirty(cx), self.rename_draft.as_ref(), key, &expected)
            || !self.token_ui_unblocked(window, cx) { return; }
        let index = key.index;
        let initial = self.rename_draft.as_ref().map_or(&expected.label, |(_, _, name)| name).clone();
        self.name.update(cx, |input, cx| input.set_value(&initial, window, cx));
        self.rename_draft = Some((key, expected.clone(), initial));
        self.catalog_dialog = self.catalog_dialog.wrapping_add(1);
        let dialog = self.catalog_dialog;
        self.renaming = true;
        let owner = cx.entity().downgrade();
        let mount = self.mount.clone();
        let input = self.name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let save = owner.clone(); let cancel = owner.clone(); let close = owner.clone();
            let save_mount = mount.clone(); let cancel_mount = mount.clone(); let close_mount = mount.clone();
            let expected = expected.clone();
            alert.title(Label::new("Rename gesture"))
                .description(Input::new(&input).aria_label("Gesture name"))
                .close_button(true).keyboard(true).confirm()
                .on_cancel(move |_, _, app| cancel.update(app, |view, cx| {
                    if !cancel_mount.is_current() || !cancel_mount.matches(&view.mount) || !view.renaming || view.catalog_dialog != dialog { return false; }
                    view.renaming = false; view.rename_draft = None; cx.notify(); true
                }).unwrap_or(false))
                .on_close(move |_, _, app| { let _ = close.update(app, |view, cx| {
                    if close_mount.is_current() && close_mount.matches(&view.mount) && view.renaming && view.catalog_dialog == dialog { view.renaming = false; view.rename_draft = None; cx.notify(); }
                }); })
                .on_ok(move |_, window, app| {
                    let expected = expected.clone();
                    let admitted = save.update(app, |view, cx| {
                        if !save_mount.is_current() || !save_mount.matches(&view.mount) || !view.renaming
                            || view.catalog_dialog != dialog || !window.has_active_dialog(cx)
                            || view.fields_dirty(cx) || !view.catalog_current(key, &expected, window, cx) { return None; }
                        let label = view.name.read(cx).value().to_string();
                        if label.trim().is_empty() { view.status = Some("Gesture name cannot be empty.".into()); cx.notify(); return None; }
                        view.renaming = false;
                        view.rename_draft = Some((key, expected.clone(), label.clone()));
                        Some(label)
                    }).ok().flatten();
                    let Some(label) = admitted else { return false; };
                    let owner = save.clone(); let mount = save_mount.clone();
                    window.defer(app, move |window, app| { let _ = owner.update(app, |view, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && view.catalog_dialog == dialog
                            && view.catalog_current(key, &expected, window, cx) && !view.fields_dirty(cx)
                            && !window.has_active_dialog(cx) && !view.renaming
                            && view.rename_draft.as_ref().is_some_and(|(row, entry, value)| *row == key && *entry == expected && *value == label) {
                            view.run(Some(GestureEdit::Rename { index, expected, label }), window, cx);
                        }
                    }); });
                    true
                })
        });
        if self.mount.is_current() && self.current(window, cx) && window.has_active_dialog(cx) { self.name.focus_handle(cx).focus(window, cx); }
    }

    fn add_open_current(&self, request: &AddOpenRequest, window: &Window, cx: &App) -> bool {
        request.mount.is_current() && request.mount.matches(&self.mount)
            && request.target_popup == self.host_popout
            && !request.claimed.load(Ordering::Acquire)
            && checked_native_window(window).ok().flatten() == Some(request.native)
            && self.root.upgrade().is_some_and(|root|
                request.origin.current(root.read(cx), cx, request.target_popup))
            && self.current(window, cx)
            && self.snapshot.as_ref().is_some_and(|snapshot| self.owner.editor_snapshot_is_current(snapshot))
    }

    fn present_add_name(&mut self, request: AddOpenRequest, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_projection.is_some() || self.dirty(cx)
            || !self.add_open_current(&request, window, cx) || !self.token_ui_unblocked(window, cx)
        { return; }
        let Some(snapshot) = &self.snapshot else { return; };
        let name = format!("Gesture {}", snapshot.database.gestures.len() + 1);
        self.name.update(cx, |input, cx| input.set_value(&name, window, cx));
        let owner = cx.weak_entity();
        let input = self.name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let request = request.clone();
            let cancelled = request.claimed.clone();
            let accepted = Arc::new(AtomicBool::new(false));
            let close_accepted = accepted.clone();
            let close_claim = request.claimed.clone();
            alert.title(Label::new("Add gesture"))
                .description(Input::new(&input).aria_label("Gesture name"))
                .close_button(true).keyboard(true).confirm()
                .on_cancel(move |_, _, _| { cancelled.store(true, Ordering::Release); true })
                .on_close(move |_, _, _| {
                    if !close_accepted.load(Ordering::Acquire) { close_claim.store(true, Ordering::Release); }
                })
                .on_ok(move |_, window, app| {
                    let label = owner.update(app, |view, cx| {
                        if !view.add_open_current(&request, window, cx) || view.busy || view.dirty(cx) {
                            return None;
                        }
                        let label = view.name.read(cx).value().to_string();
                        (!label.trim().is_empty()).then_some(label)
                    }).ok().flatten();
                    let Some(label) = label else { return false; };
                    if accepted.swap(true, Ordering::AcqRel) { return false; }
                    let owner = owner.clone();
                    let request = request.clone();
                    window.defer(app, move |window, app| { let _ = owner.update(app, |view, cx| {
                        if view.add_open_current(&request, window, cx) && !view.busy && !view.dirty(cx)
                            && claim_add_name(&request.claimed) {
                            view.run(Some(GestureEdit::AddNamed { label }), window, cx);
                        }
                    }); });
                    true
                })
        });
        if self.current(window, cx) && window.has_active_dialog(cx) { self.name.focus_handle(cx).focus(window, cx); }
    }

    fn open_binding(&mut self, index: usize, expected: multi_launcher::mouse_gestures::db::GestureEntry, basis: Option<BindingEditBasis>, window: &mut Window, cx: &mut Context<Self>) {
        if self.binding_child.is_some() || self.busy || self.dirty(cx) || !self.current(window, cx)
            || window.has_active_dialog(cx) || self.selected != Some(index)
            || self.selected_basis.as_ref() != Some(&expected)
            || basis.as_ref().is_some_and(|basis| !self.existing_binding_current(index, &expected, basis))
        {
            return;
        }
        let owner = cx.weak_entity();
        let root = self.root.clone();
        let mount = self.mount.clone();
        let beside = if basis.is_some() && !self.host_popout {
            root.upgrade().and_then(|root| {
                let root = root.read(cx);
                let available = root.root_body_viewport
                    .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
                let preferred = root.floating_workspace.preferred_size(FLOATING_KEY, FLOATING_DEFAULT_SIZE);
                root.floating_workspace.fitted_rect(FLOATING_KEY, preferred, available).map(|rect| rect.fitted)
            })
        } else { None };
        let child = cx.new(|cx| bind_action::BindAction::new(owner, root, mount, index, expected, basis, beside, self.host_popout, window, cx));
        let input = child.read(cx).label.clone();
        self.binding_child = Some(child);
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn existing_binding_current(&self, index: usize, expected: &multi_launcher::mouse_gestures::db::GestureEntry, basis: &BindingEditBasis) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            self.owner.editor_snapshot_is_current(snapshot)
                && snapshot.database.gestures.get(index) == Some(expected)
                && snapshot.database.gestures.iter().filter(|row| *row == expected).take(2).count() == 1
                && basis.is_current(expected)
        })
    }

    fn binding_child_current(&self, child: EntityId, mount: &utility_mount::MountReceipt, window: &Window, cx: &App) -> bool {
        self.binding_parent_current(child, mount, cx) && self.current(window, cx)
    }

    fn binding_parent_current(&self, child: EntityId, mount: &utility_mount::MountReceipt, cx: &App) -> bool {
        self.binding_child.as_ref().is_some_and(|current| current.entity_id() == child)
            && self.open && !self.rehosting && self.lost_host.is_none()
            && mount.is_current() && mount.matches(&self.mount)
            && self.host_native.is_some_and(|native| native_window_is_valid(native)
                && self.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    !root.restart_admission.is_fenced() && self.host_is_tracked(root, native)
                }))
    }

    fn dismiss_binding_child(&mut self, child: EntityId, restore: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if self.binding_child.as_ref().is_none_or(|current| current.entity_id() != child) {
            return;
        }
        self.binding_child = None;
        if self.current(window, cx) {
            restore.unwrap_or_else(|| self.focus.clone()).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn request_bind_open(&mut self, bind: bool, cx: &mut Context<Self>) {
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        self.pending_bind_open = bind && self.binding_child.is_none();
        cx.notify();
    }

    pub(super) fn request_add_open(&mut self, window: &Window, origin: DashboardAddOrigin, target_popup: bool, cx: &mut Context<Self>) {
        self.revoke_dashboard_focus();
        self.pending_add_open = (|| {
            let native = checked_native_window(window).ok().flatten()?;
            Some(AddOpenRequest { mount: self.mount.clone(), native, origin, target_popup,
                claimed: Arc::new(AtomicBool::new(false)) })
        })();
        cx.notify();
    }

    pub(super) fn dashboard_add_target_available(&self, cx: &App) -> bool {
        self.open && !self.rehosting && !self.busy && !self.dirty(cx)
            && self.pending_add_open.is_none() && self.binding_child.is_none() && self.recording.is_none()
            && !self.recovery_pending() && self.pending_projection.is_none() && !self.pending_bind_open
    }

    pub(super) fn dashboard_focus_target_available(&self, cx: &App) -> bool {
        self.dashboard_add_target_available(cx) && self.pending_focus_open.is_none()
    }

    pub(super) fn request_dashboard_focus(&mut self, window: &Window, origin: DashboardAddOrigin,
        target: dashboard::DashboardGestureFocusTarget, target_popup: bool, cx: &mut Context<Self>) {
        self.revoke_dashboard_focus();
        self.pending_focus_open = (|| {
            let native = checked_native_window(window).ok().flatten()?;
            let claim = Arc::new(AtomicBool::new(true));
            self.focus_authority = Some(claim.clone());
            Some(FocusOpenRequest { mount: self.mount.clone(), native, origin, target, target_popup, claim })
        })();
        cx.notify();
    }

    fn revoke_dashboard_focus(&mut self) {
        self.pending_focus_open = None;
        if let Some(claim) = self.focus_authority.take() { claim.store(false, Ordering::Release); }
    }

    pub(super) fn request_native_dashboard_focus(&mut self, origin: DashboardAddOrigin,
        target: dashboard::DashboardGestureFocusTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.host_popout || !self.dashboard_focus_target_available(cx) || !self.current(window, cx)
            || !self.token_ui_unblocked(window, cx)
            || !self.root.upgrade().is_some_and(|root| origin.current(root.read(cx), cx, true)) { return; }
        self.request_dashboard_focus(window, origin, target, true, cx);
    }

    fn deliver_dashboard_focus(&mut self, request: FocusOpenRequest, window: &mut Window, cx: &mut Context<Self>) {
        if !request.mount.is_current() || !request.mount.matches(&self.mount)
            || !self.owns_floating_focus(window, cx)
            || request.target_popup != self.host_popout
            || checked_native_window(window).ok().flatten() != Some(request.native)
            || !self.current(window, cx) || !self.token_ui_unblocked(window, cx)
            || self.busy || self.dirty(cx) || self.binding_child.is_some() || self.recording.is_some()
            || self.pending_projection.is_some() || self.recovery_pending() || self.pending_bind_open
            || !self.root.upgrade().is_some_and(|root| request.origin.current(root.read(cx), cx, self.host_popout))
        { return; }
        let Some(snapshot) = self.snapshot.as_ref().filter(|s| self.owner.editor_snapshot_is_current(s)) else { return; };
        let Some(index) = request.target.resolve(&snapshot.database) else { return; };
        if !claim_dashboard_focus(self.focus_authority.as_ref(), &request.claim) { return; }
        self.focus_authority = None;
        let binding = request.target.binding;
        self.select(index, window, cx);
        if let Some(binding) = binding {
            let row = &request.target.gesture;
            // Stock focuses the gesture for every binding kind. The two editable
            // sections can additionally select their exact binding.
            if editable_query(&row.bindings[binding]) { self.selected_query = Some(binding); }
            if editable_executable(&row.bindings[binding]) { self.selected_execute = Some(binding); }
            self.pending_projection = Some(RowProjection::Selection);
            self.project_pending_row(window, cx);
        }
        self.focus_host(window, cx);
        cx.notify();
    }

    pub(super) fn request_native_dashboard_add(&mut self, origin: DashboardAddOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if !self.host_popout || !self.dashboard_add_target_available(cx) || !self.current(window, cx)
            || !self.token_ui_unblocked(window, cx)
            || !self.root.upgrade().is_some_and(|root| origin.current(root.read(cx), cx, true)) { return; }
        self.request_add_open(window, origin, true, cx);
    }

    fn deliver_bind_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_bind_open || self.binding_child.is_some() || self.busy || self.pending_projection.is_some()
            || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else { self.pending_bind_open = false; return; };
        let index = self.selected.unwrap_or(0);
        let Some(row) = snapshot.database.gestures.get(index).cloned() else {
            self.pending_bind_open = false;
            if snapshot.database.gestures.is_empty() && !self.dirty(cx) {
                self.pending_bind_open = true;
                self.run(Some(GestureEdit::Add), window, cx);
                if !self.busy { self.pending_bind_open = false; }
            }
            return;
        };
        self.pending_bind_open = false;
        if self.dirty(cx) {
            self.status = Some("Save or discard the current draft before binding an action.".into());
            cx.notify();
            return;
        }
        if self.selected != Some(index) {
            self.select(index, window, cx);
        }
        self.open_binding(index, row, None, window, cx);
    }

    fn confirm_delete(&mut self, key: CatalogRow, expected: GestureEntry, binding: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let index = key.index;
        let selected_bindings = (self.selected_query, self.selected_execute);
        let valid = move |view: &Self, row: &GestureEntry, window: &Window, cx: &App| {
            !view.dirty(cx) && view.catalog_current(key, row, window, cx)
                && binding.is_none_or(|slot| row.bindings.get(slot).is_some()
                    && view.selected == Some(index) && view.selected_basis.as_ref() == Some(row)
                    && (view.selected_query, view.selected_execute) == selected_bindings)
        };
        if !valid(self, &expected, window, cx) || !self.token_ui_unblocked(window, cx) { return; }
        self.catalog_dialog = self.catalog_dialog.wrapping_add(1);
        let dialog = self.catalog_dialog;
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let mount = mount.clone();
            let expected = expected.clone();
            let (title, description) = match binding.and_then(|index| expected.bindings.get(index)) {
                Some(entry) => ("Remove binding?", format!("Remove {} from {}?", entry.label, expected.label)),
                None => ("Delete gesture?", format!("Delete {} and its bindings?", expected.label)),
            };
            alert.title(Label::new(title))
                .description(Label::new(description))
                .close_button(true).keyboard(false).confirm()
                .on_ok(move |_, window, app| {
                    if !owner.update(app, |view, cx| {
                        mount.is_current() && mount.matches(&view.mount) && view.catalog_dialog == dialog
                            && window.has_active_dialog(cx) && valid(view, &expected, window, cx)
                    }).unwrap_or(false) { return false; }
                    let owner = owner.clone();
                    let mount = mount.clone();
                    let expected = expected.clone();
                    window.defer(app, move |window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if mount.is_current() && mount.matches(&view.mount) && view.catalog_dialog == dialog
                                && !window.has_active_dialog(cx) && valid(view, &expected, window, cx)
                            {
                                let edit = match binding {
                                    Some(binding) => GestureEdit::DeleteBinding { index, expected, binding },
                                    None => GestureEdit::Delete { index, expected },
                                };
                                view.run(Some(edit), window, cx);
                            }
                        });
                    });
                    true
                })
        });
    }

    fn run(&mut self, edit: Option<GestureEdit>, window: &mut Window, cx: &mut Context<Self>) {
        if self.binding_child.is_some() { return; }
        if edit.is_none() && self.dirty(cx) {
            self.status = Some("Save or discard the current draft before reloading gestures.".into());
            cx.notify();
            return;
        }
        self.run_checked(edit, None, window, cx);
    }

    fn run_checked(
        &mut self,
        edit: Option<GestureEdit>,
        binding_save: Option<bind_action::SaveAuthority>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.revoke_token_copy();
        // A restored popup may still be activating. Only its first read may run
        // before foreground ownership, and only on the exact installed host.
        let initial_read = self.initial_snapshot_pending && self.initial_start_from_render
            && edit.is_none() && binding_save.is_none() && self.active_operation.is_none();
        if initial_read {
            if !self.initial_read_host_current(window, cx) { return; }
        } else if self.busy || self.pending_projection.is_some() || window.has_active_dialog(cx) { return; }
        let native_child = binding_save.as_ref().and_then(|save| save.native);
        if let Some(save) = &binding_save {
            if !self.binding_parent_current(save.id, &save.mount, cx)
                || !save.window_current(window, cx)
                || (native_child.is_none() && !self.current(window, cx))
            { return; }
            match (&save.basis, &edit) {
                (Some(captured), Some(GestureEdit::EditBinding { index, expected, basis, .. }))
                    if captured == basis && self.existing_binding_current(*index, expected, basis) => {}
                (None, Some(GestureEdit::SetQuery { .. } | GestureEdit::Execute { .. } | GestureEdit::AddToggleLauncher { .. })) => {}
                _ => return,
            }
        } else if !initial_read && !self.current(window, cx) { return; }
        if !initial_read { self.cancel_recording(cx); }
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let Some(native) = self.host_native else { return; };
        if checked_native_window(window).ok().flatten() != Some(native_child.unwrap_or(native)) { return; }
        let visibility = root.root_visibility.clone();
        let admission = root.restart_admission.clone();
        let settings_path = root.settings_path.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let owner = self.owner.clone();
        let snapshot = self.snapshot.clone();
        let added = matches!(edit, Some(GestureEdit::Add | GestureEdit::AddNamed { .. }));
        let named_add = matches!(edit, Some(GestureEdit::AddNamed { .. }));
        let deleted = match &edit {
            Some(GestureEdit::Delete { index, .. }) => Some(*index),
            _ => None,
        };
        let removed_binding = match &edit {
            Some(GestureEdit::DeleteBinding { binding, .. }) => Some(*binding),
            _ => None,
        };
        let moved_binding = match &edit {
            Some(GestureEdit::MoveBinding { binding, destination, .. }) => Some((*binding, *destination)),
            _ => None,
        };
        let renamed = match &edit {
            Some(GestureEdit::Rename { index, .. }) => Some(*index),
            _ => None,
        };
        let mode_changed = matches!(edit, Some(GestureEdit::DirectionMode { .. }));
        let directions = matches!(edit, Some(GestureEdit::Tokens { .. }));
        let recorded = matches!(edit, Some(GestureEdit::Recording { .. }));
        let execute = matches!(edit, Some(GestureEdit::Execute { .. }));
        let new_execute = matches!(edit, Some(GestureEdit::Execute { binding: ExecuteBindingTarget::Create { .. }, .. }));
        let binding_edit = match &edit {
            Some(GestureEdit::EditBinding { basis, payload, .. }) => Some((basis.slot, payload.kind())),
            _ => None,
        };
        let new_query = matches!(edit, Some(GestureEdit::SetQuery {
            target: QueryBindingTarget::Create { .. } | QueryBindingTarget::CreateAndShow { .. } | QueryBindingTarget::CreateAndExecute { .. },
            ..
        }));
        let enabled_index = match &edit {
            Some(GestureEdit::Enabled { index, .. }) => Some(*index),
            _ => None,
        };
        let row_enabled = enabled_index.is_some();
        let edited = edit.is_some();
        if added && self.dirty(cx) { self.status = Some("Save or discard the current draft before adding a gesture.".into()); cx.notify(); return; }
        let enabled_lease = if let Some(index) = enabled_index {
            if self.dirty(cx) || !window.is_window_active() || window.has_active_prompt() { return; }
            let Some(focus) = window.focused(cx) else { return; };
            if !self.row_enable_authority(index, root, &focus, window, cx) { return; }
            let lease = Arc::new(AtomicBool::new(true));
            let blur = lease.clone();
            self.enable_blur = Some(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)));
            let inactive = lease.clone();
            self.enable_active = Some(cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() { inactive.store(false, Ordering::Release); }
            }));
            self.enable_lease = Some(lease.clone());
            Some(lease)
        } else { None };
        if initial_read {
            self.initial_snapshot_pending = false;
            self.initial_start_from_render = false;
        }
        let receipt = self.begin_operation(native, revision);
        let effect_host = receipt.host.clone();
        let child_lease = binding_save.as_ref().and_then(|save| save.lease.clone());
        let binding_child_save = binding_save.is_some();
        self.status = None;
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            let durable_settings = (!row_enabled).then(|| multi_launcher::settings::Settings::read_mouse_gesture_preferences(&settings_path));
            let current = || effect_host.mount.is_current()
                && (!binding_child_save || !admission.is_fenced())
                && native_child.map_or_else(|| effect_host.native_is_foreground(&visibility), |native| {
                    !admission.is_fenced() && effect_host.effect_authority.load(Ordering::Acquire)
                        && native_window_is_valid(effect_host.native)
                        && child_lease.as_ref().is_some_and(|lease| lease.load(Ordering::Acquire))
                        && checked_hash_popup_visible(native) && current_foreground_identity() == Some(native.identity)
                })
                && enabled_lease.as_ref().is_none_or(|lease| lease.load(Ordering::Acquire) && !admission.is_fenced());
            let result = match edit {
                Some(edit) => owner.commit_editor(&snapshot.ok_or_else(|| anyhow::anyhow!("Reload the gesture list first"))?, edit, current),
                None => owner.editor_snapshot(),
            };
            Ok::<_, anyhow::Error>((result, durable_settings))
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let outcome = task.await;
            if let Some(view) = weak.upgrade() {
                let settlement = view.update(cx, |view, cx| {
                    if !view.settle_operation(&receipt) { return None; }
                    let mut add_rename = false;
                    let mut binding_saved = false;
                    if row_enabled { view.enable_lease = None; view.enable_blur = None; view.enable_active = None; }
                    match outcome {
                        Ok((Ok(_), _)) if !edited && view.dirty(cx) => {
                            view.status = Some("The draft changed while reloading. Save or discard it before retrying.".into());
                        }
                        Ok((Ok(mut snapshot), durable)) if view.owner.editor_snapshot_is_current(&snapshot) => {
                            binding_saved = binding_save.as_ref().is_some_and(|save| {
                                view.binding_child.as_ref().is_some_and(|child| {
                                    child.entity_id() == save.id && child.read(cx).matches_save(save)
                                })
                            });
                            if let Some(durable) = durable {
                                view.settings_baseline_valid = durable.is_ok();
                                match durable { Ok((enabled, practice)) => { snapshot.enabled = enabled; snapshot.practice_mode = practice; view.settings_error = None; }, Err(error) => view.settings_error = Some(format!("Could not read Mouse Gestures settings: {error}")) }
                                if view.snapshot.as_ref().is_none_or(|old| view.enabled == old.enabled) { view.enabled = snapshot.enabled; }
                                if view.snapshot.as_ref().is_none_or(|old| view.practice == old.practice_mode) { view.practice = snapshot.practice_mode; }
                            } else if let Some(old) = &view.snapshot {
                                snapshot.enabled = old.enabled;
                                snapshot.practice_mode = old.practice_mode;
                            }
                            if let Some(removed) = deleted {
                                let survivors = &snapshot.database.gestures;
                                let next = selection_after_delete(view.selected, removed, survivors);
                                if view.selected.is_none() || view.selected == Some(removed) {
                                    if let Some(index) = next {
                                        view.install_selection(index, survivors[index].clone());
                                    } else {
                                        view.clear_selection();
                                    }
                                } else {
                                    // The surviving row keeps its draft and binding slots.
                                    view.selected = next;
                                }
                                view.status = Some("Gesture deleted.".into());
                            } else if !edited {
                                view.reconcile_reload(&snapshot.database.gestures);
                            }
                            let selection = if added { snapshot.database.gestures.len().checked_sub(1) } else { view.selected.filter(|index| *index < snapshot.database.gestures.len()) };
                            if row_enabled {
                                // A checked enablement changes no row positions. Retain its focus
                                // across the new revision without replacing another row's draft.
                                view.row_focus_revision = Some(snapshot.revision);
                            }
                            view.snapshot = Some(snapshot);
                            if edited && deleted.is_none() && let Some(index) = selection_to_refresh(selection, enabled_index.or(renamed)) {
                                let next_basis = view.snapshot.as_ref().and_then(|snapshot| snapshot.database.gestures.get(index)).cloned();
                                let label_changed = next_basis.as_ref().zip(view.selected_basis.as_ref())
                                    .is_some_and(|(next, previous)| next.label != previous.label);
                                view.selected_basis = next_basis;
                                view.pending_projection = if added {
                                    view.selected = Some(index);
                                    view.selected_query = None;
                                    view.selected_execute = None;
                                    view.renaming = false;
                                    add_rename = !view.pending_bind_open && !named_add;
                                    Some(RowProjection::Selection)
                                } else if let Some(removed) = removed_binding {
                                    view.adjust_binding_selection_after_removal(removed)
                                } else if let Some((source, destination)) = moved_binding {
                                    let moved = |slot: usize| {
                                        if slot == source { destination }
                                        else if slot == destination { source }
                                        else { slot }
                                    };
                                    view.selected_query = view.selected_query.map(moved);
                                    view.selected_execute = view.selected_execute.map(moved);
                                    Some(RowProjection::Bindings)
                                } else if mode_changed {
                                    view.recording_preview = None;
                                    Some(RowProjection::Directions)
                                } else if directions {
                                    Some(RowProjection::Directions)
                                } else if recorded {
                                    view.recording_preview = None;
                                    Some(RowProjection::Recording { label_changed })
                                } else if let Some((slot, kind)) = binding_edit.filter(|_| binding_saved) {
                                    if kind.uses_query() {
                                        view.selected_query = Some(slot);
                                    } else if view.selected_query == Some(slot) {
                                        view.selected_query = None;
                                    }
                                    if kind == BindingKind::Execute {
                                        view.selected_execute = Some(slot);
                                    } else if view.selected_execute == Some(slot) {
                                        view.selected_execute = None;
                                    }
                                    Some(RowProjection::Bindings)
                                } else if new_query {
                                    view.selected_query = view.selected_basis.as_ref().and_then(|row| row.bindings.len().checked_sub(1));
                                    Some(RowProjection::Query)
                                } else if execute {
                                    if new_execute {
                                        view.selected_execute = view.selected_basis.as_ref().and_then(|row| row.bindings.len().checked_sub(1));
                                    }
                                    Some(RowProjection::Execute)
                                } else {
                                    None
                                };
                            }
                            if row_enabled { view.status = Some("Gesture enabled setting saved.".into()); }
                            if mode_changed { view.status = Some("Direction mode saved.".into()); }
                            if renamed.is_some() { view.renaming = false; view.rename_draft = None; }
                        }
                        Ok((Ok(_), _)) => {
                            view.pending_bind_open = false;
                            view.status = Some("Gesture list changed; reload it.".into());
                        }
                        Ok((Err(error), _)) | Err(error) => {
                            view.pending_bind_open = false;
                            view.status = Some(error.to_string());
                        }
                    }
                    if let Some(child) = &view.binding_child { child.update(cx, |_, cx| cx.notify()); }
                    cx.notify();
                    view.wake_lost_recovery(cx);
                    Some((add_rename, binding_saved))
                });
                let Some((add_rename, binding_saved)) = settlement else { return; };
                if !initial_read && !binding_saved && !added && !directions && !recorded && !execute && !new_query && removed_binding.is_none() { return; }
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.open || view.operation_generation != receipt.generation
                        || view.host.window_id() != receipt.host.window
                        || view.host_native != Some(receipt.host.native)
                        || !receipt.host.owns_window(&view.mount, window.window_handle().window_id(),
                            checked_native_window(window).ok().flatten(), view.transition_generation)
                    {
                        return;
                    }
                    view.project_pending_row(window, cx);
                    if binding_saved && let Some(save) = binding_save {
                        if let Some(child) = view.binding_child.as_ref().filter(|child| child.entity_id() == save.id).cloned() {
                            window.defer(cx, move |_, app| child.update(app, |child, cx| child.finish_save(save, cx)));
                        }
                    }
                    if add_rename && view.root.upgrade().is_some_and(|root| {
                        receipt.host.native_is_foreground(&root.read(cx).root_visibility)
                    }) {
                        if let (Some(snapshot), Some(index), Some(expected)) = (&view.snapshot, view.selected, view.selected_basis.clone()) {
                            view.present_rename(CatalogRow { revision: snapshot.revision, index }, expected, window, cx);
                        }
                    }
                });
            }
        }).detach();
        cx.notify();
    }

    fn save_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_projection.is_some() || !self.settings_baseline_valid || !self.current(window, cx) || window.has_active_dialog(cx) { return; }
        let Some(snapshot) = self.snapshot.clone() else { return; };
        let changes: Vec<_> = [Change { field: Field::MouseGesturesEnabled, baseline: Value::Bool(snapshot.enabled), desired: Value::Bool(self.enabled) }, Change { field: Field::MouseGesturesPracticeMode, baseline: Value::Bool(snapshot.practice_mode), desired: Value::Bool(self.practice) }].into_iter().filter(|change| change.baseline != change.desired).collect();
        let apply_enabled = if self.enabled != snapshot.enabled { Some(self.enabled) } else { self.pending_apply.and_then(|pair| pair.0) };
        let apply_practice = if self.practice != snapshot.practice_mode { Some(self.practice) } else { self.pending_apply.and_then(|pair| pair.1) };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let Some(native) = self.host_native else { return; };
        if checked_native_window(window).ok().flatten() != Some(native) { return; }
        let workers = root.settings_save_workers.clone();
        let settings_path = root.settings_path.clone();
        let (receiver, token) = match workers.begin_scoped_preferences_save(settings_path.clone(), changes.clone()) { Ok(result) => result, Err(error) => { self.status = Some(error); cx.notify(); return; } };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let owner = self.owner.clone();
        let enabled = self.enabled; let practice = self.practice;
        let receipt = self.begin_operation(native, revision);
        let effect_host = receipt.host.clone();
        let task = cx.background_executor().spawn(async move {
            let ack = match receiver.recv() { Ok(Ok(ack)) => ack, Ok(Err(error)) => return (false, Err(error.to_string())), Err(_) => return (false, Err("Settings writer ended without acknowledgement".to_owned())) };
            if !settings_actions::ack_matches(&changes, &ack) { return (false, Err("Settings acknowledgement changed".into())); }
            let current = || effect_host.mount.is_current() && effect_host.native_is_foreground(&visibility);
            let result = multi_launcher::settings::Settings::with_checked_mouse_gesture_preferences(&settings_path, Some(enabled), Some(practice), || owner.apply_saved_preferences(apply_enabled, apply_practice, current)).and_then(|result| match result {
                multi_launcher::plugins::mouse_gestures::GpuiGestureCapture::Failed(error) => Err(error),
                other => Ok((format!("Saved. Capture: {other:?}"), owner.editor_snapshot().ok())),
            });
            (true, result)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let (saved, result) = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                if !view.settle_operation(&receipt) { return; }
                if saved && let Some(snapshot) = view.snapshot.as_mut() { snapshot.enabled = enabled; snapshot.practice_mode = practice; }
                if saved { view.pending_apply = Some((apply_enabled, apply_practice)); }
                view.status = Some(match result {
                    Ok((message, snapshot)) => {
                        view.pending_apply = None;
                        // Saving preferences cannot install a different catalog over an active draft.
                        if let Some(mut snapshot) = snapshot.filter(|snapshot| view.owner.editor_snapshot_is_current(snapshot)
                            && view.snapshot.as_ref().is_some_and(|old| old.database == snapshot.database)) {
                            snapshot.enabled = enabled;
                            snapshot.practice_mode = practice;
                            view.snapshot = Some(snapshot);
                        }
                        message
                    }
                    Err(error) if saved => format!("Settings saved; capture could not be applied: {error}. Retry capture."),
                    Err(error) => format!("Could not save preferences: {error}"),
                });
                view.wake_lost_recovery(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

impl Render for GestureEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A surviving host can project the retained result when it next renders. The
        // automatic Rename prompt belongs only to the original foreground delivery.
        self.project_pending_row_in_current_host(window, cx);
        self.check_recording(window, cx);
        if self.host_popout && !self.token_ui_unblocked(window, cx) { self.revoke_token_copy(); }
        let mut panel = div()
            .id("gesture-editor")
            .key_context("MouseGesturesPane")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .p_3();
        if self.host_popout {
            panel = panel.track_focus(&self.focus);
        }
        if self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.host_popout) {
            return panel;
        }
        panel = panel.child(self.recorder_pointer_capture(cx));
        self.sync_row_focus(cx);
        self.observe_focus(window, cx);
        if !self.busy && self.snapshot.is_some() && window.is_window_active()
            && self.pending_focus_open.as_ref().is_some_and(|request| request.target_popup == self.host_popout)
            && let Some(request) = self.pending_focus_open.take() {
            let weak = cx.weak_entity();
            let mount = self.mount.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) { view.deliver_dashboard_focus(request, window, cx); }
                });
            });
        }
        if !self.busy && window.is_window_active()
            && self.pending_add_open.as_ref().is_some_and(|request| request.target_popup == self.host_popout)
            && let Some(request) = self.pending_add_open.take() {
            let weak = cx.weak_entity();
            let mount = self.mount.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount)
                        && !view.busy && !view.dirty(cx) && view.add_open_current(&request, window, cx)
                        && !window.has_active_dialog(cx)
                    {
                        view.present_add_name(request, window, cx);
                    }
                });
            });
        }
        if self.pending_bind_open && !self.busy && self.snapshot.is_some() {
            let weak = cx.weak_entity();
            let mount = self.mount.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.deliver_bind_open(window, cx);
                    }
                });
            });
        }
        if self.initial_snapshot_pending && self.initial_start_from_render {
            let weak = cx.entity().downgrade();
            let mount = self.mount.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.start_initial_snapshot(mount, window, cx));
            });
        }
        if self.binding_child.as_ref().is_some_and(|child| !child.read(cx).mount.matches(&self.mount)) {
            if let Some(child) = self.binding_child.take() {
                child.update(cx, |child, cx| child.discard_host(cx));
            }
        }
        let busy = self.busy || self.pending_projection.is_some() || self.binding_child.is_some();
        let jump_publisher = self.begin_editor_jump(window, cx);
        if self.host_popout {
            panel = self.render_native_controls(panel, busy, cx);
        }
        let toolbar = self.render_toolbar(
            div().id("gesture-toolbar").flex().flex_wrap().items_center().gap_2(),
            busy,
            cx,
        );
        let selected = self.selected.zip(self.selected_basis.clone());
        let (width, height) = if self.host_popout {
            let size = window.viewport_size();
            (size.width.as_f32(), size.height.as_f32())
        } else {
            self.root.upgrade().and_then(|root| {
                let root = root.read(cx);
                let available = root.root_body_viewport
                    .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
                let preferred = root.floating_workspace.preferred_size(FLOATING_KEY, FLOATING_DEFAULT_SIZE);
                root.floating_workspace.fitted_rect(FLOATING_KEY, preferred, available)
                    .map(|rect| (rect.fitted.width, rect.fitted.height))
            }).unwrap_or((FLOATING_DEFAULT_SIZE.width, FLOATING_DEFAULT_SIZE.height))
        };
        let (catalog_width, catalog_height) = catalog_dimensions(width, height);
        let catalog = self.render_catalog_controls(
            div().id("gesture-catalog").flex().flex_col().gap_1()
                .max_h(px(catalog_height)).overflow_y_scroll(),
            busy,
            window,
            cx,
        );
        let mut detail = div().id("gesture-details").flex().flex_col().gap_2();
        if let Some((index, row)) = selected {
            detail = self.render_selected_controls(detail, index, row, busy, cx);
        }
        let split = div().flex().flex_wrap().gap_3()
            .child(div().flex().flex_col().gap_1().flex_basis(px(catalog_width)).min_w(px(0.0))
                .child(Label::new("Gestures"))
                .child(catalog))
            .child(div().flex().flex_col().gap_1().flex_basis(px(320.)).flex_grow(1.).min_w(px(0.0))
                .child(detail));
        panel = panel.child(toolbar).child(split);
        panel = self.render_preferences(panel, busy, cx);
        let panel = self.render_feedback(panel, busy, cx);
        if let Some(child) = self.binding_child.as_ref().filter(|child| child.read(cx).attached()) {
            panel.children(jump_publisher).child(deferred(
                anchored().position(point(px(0.0), px(0.0))).child(child.clone()),
            ).with_priority(gpui_kit::base::POPUP_PRIORITY - 1))
        } else {
            panel.children(jump_publisher)
        }
    }
}

impl GestureEditor {
    pub(super) fn begin_dashboard_mutation(&mut self, owner: &Arc<GpuiGestureOwner>,
        lease: Arc<AtomicBool>, cx: &mut Context<Self>) -> bool {
        if !Arc::ptr_eq(&self.owner, owner) || self.busy || self.rehosting || self.recovery_pending()
            || self.dirty(cx) || self.binding_child.is_some() || self.recording.is_some()
            || self.pending_projection.is_some() || self.pending_bind_open || self.pending_add_open.is_some()
            || self.pending_focus_open.is_some() || self.renaming || self.dashboard_mutation.is_some()
            || (self.open && self.snapshot.as_ref().is_none_or(|snapshot| !owner.editor_snapshot_is_current(snapshot)))
        { return false; }
        self.revoke_token_copy();
        self.dashboard_mutation = Some(lease);
        self.busy = true;
        cx.notify();
        true
    }

    pub(super) fn finish_dashboard_mutation(&mut self, lease: &Arc<AtomicBool>,
        snapshot: Option<GestureEditorSnapshot>, cx: &mut Context<Self>) {
        if !self.dashboard_mutation.as_ref().is_some_and(|current| Arc::ptr_eq(current, lease)) { return; }
        self.dashboard_mutation = None;
        self.busy = false;
        if let Some(snapshot) = snapshot.filter(|s| self.owner.editor_snapshot_is_current(s)) {
            if let Some((index, previous)) = self.selected.zip(self.selected_basis.as_ref()) {
                let next = snapshot.database.gestures.get(index).filter(|g| {
                    let mut expected = previous.clone();
                    expected.enabled = g.enabled;
                    **g == expected
                });
                if let Some(next) = next { self.selected_basis = Some(next.clone()); }
                else { self.selected = None; self.selected_basis = None; self.selected_query = None; self.selected_execute = None; }
            }
            self.snapshot = Some(snapshot);
        }
        cx.notify();
    }
    // Keep Kit element construction in separate stack frames for Windows debug builds.
    #[inline(never)]
    fn render_native_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(div().flex().items_center().gap_2()
            .child(self.editor_jump_button(format!("gesture-dock"), "Dock", Button::new("gesture-dock").label("Dock").disabled(busy || self.recording.is_some())
                .on_click(cx.listener(|view, _, window, cx| { view.request_rehost(false, window, cx); })), !(busy || self.recording.is_some()), cx))
            .child(self.editor_jump_button(format!("gesture-close"), "Close", Button::new("gesture-close").label("Close").disabled(busy)
                .on_click(cx.listener(|view, _, window, cx| view.request_native_close(window, cx))), !(busy), cx)))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                if !window.has_active_dialog(cx)
                    && quick_help_escape_capture_should_close(&window.context_stack(), true) {
                    if !view.cancel_recording(cx) { view.request_native_close(window, cx); }
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default()
                    && !window.has_active_dialog(cx)
                    && quick_help_escape_capture_should_close(&window.context_stack(), true)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held && !view.cancel_recording(cx) { view.request_native_close(window, cx); }
                }
            }));
        panel
    }

    #[inline(never)]
    fn render_preferences(
        &self,
        panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.snapshot.is_none() {
            return if self.initial_snapshot_pending || self.busy {
                panel.child(Label::new("Loading Mouse Gestures settings…"))
            } else { panel };
        }
        let busy = busy || !self.settings_baseline_valid;
        let mut toolbar = div().flex().flex_wrap().items_center().gap_2();
        let receipt = self.mount.clone();
        toolbar = toolbar.child(self.editor_jump_button(format!("gesture-enabled"), "Enabled", Button::new("gesture-enabled").label(format!("Enabled: {}", self.enabled)).disabled(busy).on_click(cx.listener(move |view, _, window, cx| {
            if !view.busy && receipt.is_current() && view.current(window, cx) { view.enabled = !view.enabled; cx.notify(); }
        })), !(busy), cx));
        let receipt = self.mount.clone();
        toolbar = toolbar.child(self.editor_jump_button(format!("gesture-practice"), "Practice", Button::new("gesture-practice").label(format!("Practice: {}", self.practice)).disabled(busy).on_click(cx.listener(move |view, _, window, cx| {
            if !view.busy && receipt.is_current() && view.current(window, cx) { view.practice = !view.practice; cx.notify(); }
        })), !(busy), cx));
        toolbar = toolbar.child(self.editor_jump_button(format!("gesture-save-settings"), "Save settings / retry capture", Button::new("gesture-save-settings").label("Save settings / retry capture").disabled(busy || self.snapshot.is_none() || !self.settings_baseline_valid).on_click(cx.listener(|view, _, window, cx| view.save_preferences(window, cx))), !(busy || self.snapshot.is_none() || !self.settings_baseline_valid), cx));
        panel.child(toolbar)
    }

    #[inline(never)]
    fn render_toolbar(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(self.editor_jump_button(format!("gesture-add-gesture"), "Add gesture", Button::new("gesture-add").label("Add gesture").disabled(busy || self.snapshot.is_none()).on_click(cx.listener(|view, _, window, cx| view.run(Some(GestureEdit::Add), window, cx))), !(busy || self.snapshot.is_none()), cx));
        panel = panel.child(self.editor_jump_button(format!("gesture-reload"), "Reload gestures", Button::new("gesture-reload").label("Reload gestures").disabled(busy || self.dirty(cx)).on_click(cx.listener(|view, _, window, cx| view.run(None, window, cx))), !(busy || self.dirty(cx)), cx));
        panel
    }

    #[inline(never)]
    fn render_catalog_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some(snapshot) = &self.snapshot {
            let dirty = self.dirty(cx);
            let current = self.owner.editor_snapshot_is_current(snapshot);
            let revision = snapshot.revision;
            for index in catalog_order(&snapshot.database.gestures) {
                let row = &snapshot.database.gestures[index];
                let label = multi_launcher::mouse_gestures::db::format_gesture_label(row);
                let mount = self.mount.clone();
                let expected = row.clone();
                let select = self.editor_jump_button(format!("gesture-gesture-{index}"), "Select gesture", Button::new(SharedString::from(format!("gesture-row-{index}")))
                    .small().flex_1().min_w(px(0.)).accessibility_label(label.clone())
                    .label(label).selected(self.selected == Some(index))
                    .disabled(busy).on_click(cx.listener(move |view, _, window, cx| {
                    if !view.busy && view.binding_child.is_none() && view.pending_projection.is_none()
                        && mount.is_current() && mount.matches(&view.mount) && view.current(window, cx)
                        && view.snapshot.as_ref().is_some_and(|snapshot| snapshot.revision == revision
                            && view.owner.editor_snapshot_is_current(snapshot) && snapshot.database.gestures.get(index) == Some(&expected)) {
                        if view.selected == Some(index) { return; }
                        if view.dirty(cx) { view.status = Some("Save or discard the current draft before selecting another gesture.".into()); cx.notify(); }
                        else { view.select(index, window, cx); }
                    }
                })), !(busy), cx);
                let key = CatalogRow { revision, index };
                let checkbox = self.render_enablement(key, row, busy || dirty || !current, window, cx);
                let actions = self.render_catalog_actions(key, row, busy || !current, cx);
                // Wrap the actions before truncating the direction tokens that distinguish duplicate labels.
                panel = panel.child(div().flex().flex_wrap().items_center().gap_1().flex_shrink_0()
                    .child(div().flex().items_center().gap_1().flex_basis(px(230.)).flex_grow(1.).min_w(px(0.))
                        .child(checkbox).child(select))
                    .child(actions));
            }
            if dirty { panel = panel.child(Label::new("Save or discard the current draft before changing gesture enablement.")); }
            if !current { panel = panel.child(Label::new("Gesture list changed; reload it.")); }
        }
        panel
    }

    #[inline(never)]
    fn render_selected_controls(
        &self,
        mut panel: Stateful<Div>,
        index: usize,
        row: multi_launcher::mouse_gestures::db::GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(self.render_direction_mode(index, &row, busy, cx));
        let mount = self.mount.clone();
        let expected = row.clone();
        panel = panel.child(Label::new("Bindings").id("gesture-bindings-title"))
            .child(self.editor_jump_button(format!("gesture-add-binding-{index}"), "Add Binding", Button::new("gesture-bind-query").label("Add Binding").disabled(busy || self.dirty(cx))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.open_binding(index, expected.clone(), None, window, cx);
                    }
                })), !(busy || self.dirty(cx)), cx));
        let mut bindings = div().id(("gesture-bindings", index)).flex().flex_col().gap_1()
            .max_h(px(200.)).overflow_y_scroll();
        if row.bindings.is_empty() {
            bindings = bindings.child(Label::new("No bindings yet."));
        }
        for slot in 0..row.bindings.len() {
            bindings = bindings.child(self.render_binding_row(index, &row, slot, busy, cx));
        }
        panel = panel.child(bindings);
        panel = panel.child(self.render_recorder(index, &row, busy, cx));
        panel = panel.child(self.render_direction_tokens(index, &row, busy, cx));
        panel = self.render_query_bindings(panel, index, &row, busy, cx);
        panel = self.render_executable(panel, index, row, busy, cx);
        panel
    }

    #[inline(never)]
    fn render_catalog_actions(
        &self,
        key: CatalogRow,
        row: &GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = key.index;
        let dirty = self.dirty(cx);
        let mut controls = div().flex().items_center().gap_1();
        let rename_row = row.clone();
        let rename_mount = self.mount.clone();
        controls = controls.child(self.editor_jump_button(format!("gesture-rename-{index}"), "Rename", Button::new(("gesture-rename", index)).small().label("Rename")
            .accessibility_label(format!("Rename gesture: {} ({})", row.label, index + 1))
            .disabled(busy || !rename_allowed(dirty, self.rename_draft.as_ref(), key, row)).on_click(cx.listener(move |view, _, window, cx| {
            if rename_mount.is_current() && rename_mount.matches(&view.mount) {
                view.present_rename(key, rename_row.clone(), window, cx);
            }
        })), !(busy || !rename_allowed(dirty, self.rename_draft.as_ref(), key, row)), cx));
        let expected = row.clone();
        let mount = self.mount.clone();
        controls = controls.child(self.editor_jump_button(format!("gesture-delete-{index}"), "Delete", Button::new(("gesture-delete", index)).small().label("Delete")
            .accessibility_label(format!("Delete gesture: {} ({})", row.label, index + 1))
            .disabled(busy || dirty).on_click(cx.listener(move |view, _, window, cx| {
            if mount.is_current() && mount.matches(&view.mount) {
                view.confirm_delete(key, expected.clone(), None, window, cx);
            }
        })), !(busy || dirty), cx));
        controls.into_any_element()
    }

    #[inline(never)]
    fn render_enablement(
        &self,
        key: CatalogRow,
        row: &GestureEntry,
        disabled: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expected = row.clone();
        let mount = self.mount.clone();
        let weak = cx.entity().downgrade();
        let palette = appearance::current(cx).palette;
        let Some(focus) = self.row_enabled_focus.get(key.index) else {
            return div().into_any_element();
        };
        let focused = focus.is_focused(window);
        let checkbox = Checkbox::new(("gesture-row-enabled", key.index))
            .checked(row.enabled)
            .disabled(disabled && !(focused && self.enable_lease.is_some()))
            .accessibility_label(format!("Gesture enabled: {} ({})", row.label, key.index + 1))
            .track_focus(focus)
            .flex_shrink_0()
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    let enabled = state == CheckboxState::Checked;
                    if view.busy || view.dirty(cx) || view.pending_projection.is_some() || view.binding_child.is_some()
                        || !mount.is_current() || !mount.matches(&view.mount) || !view.current(window, cx)
                        || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
                    let Some(snapshot) = &view.snapshot else { return; };
                    if !view.owner.editor_snapshot_is_current(snapshot) {
                        view.status = Some("Gesture list changed; reload it.".into()); cx.notify(); return;
                    }
                    let Some(edit) = key.toggle(snapshot.revision, &snapshot.database.gestures,
                        &expected, view.focused_row(window), enabled) else { return; };
                    view.run(Some(edit), window, cx);
                });
            })
            .child(CheckboxIndicator::new().checked(row.enabled).size(px(18.0)).rounded(px(3.0)).border_1()
                    .border_color(appearance::to_hsla(if focused { palette.focus } else { palette.control_border }))
                    .when(row.enabled, |indicator| indicator.bg(appearance::to_hsla(palette.accent)).text_color(appearance::to_hsla(palette.primary_text)))
                    .flex().items_center().justify_center().child(if row.enabled { "✓" } else { "" }))
            ;
        self.editor_jump_checkbox(format!("enabled-{}", key.index), "Gesture enabled", checkbox,
            focus.clone(), !disabled, cx)
    }

    #[inline(never)]
    fn render_direction_mode(
        &self,
        index: usize,
        row: &multi_launcher::mouse_gestures::db::GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current = row.dir_mode;
        let caption = match current { DirMode::Four => "4-way", DirMode::Eight => "8-way" };
        let expected = row.clone();
        let mount = self.mount.clone();
        let weak = cx.entity().downgrade();
        let key = format!("gesture-direction-mode-{index}");
        let focus = self.editor_jump_focus(&key, cx);
        div().flex().items_center().gap_2()
            .child(Label::new("Direction mode"))
            .child(self.editor_jump_menu(key, "Direction mode", Button::new("gesture-direction-mode").label(caption)
                .track_focus(&focus)
                .accessibility_label(format!("Direction mode, {caption}"))
                .disabled(busy || self.dirty(cx))
                .dropdown_menu(move |mut menu, _, _| {
                    for (mode, label) in [(DirMode::Four, "4-way"), (DirMode::Eight, "8-way")] {
                        let weak = weak.clone();
                        let mount = mount.clone();
                        let expected = expected.clone();
                        menu = menu.item(PopupMenuItem::new(label).checked(mode == current)
                            .on_click(move |_, window, app| {
                                let _ = weak.update(app, |view, cx| {
                                    if mode == current || view.dirty(cx) || !mount.is_current()
                                        || !mount.matches(&view.mount) || view.selected != Some(index)
                                        || view.selected_basis.as_ref() != Some(&expected)
                                    { return; }
                                    view.run(Some(GestureEdit::DirectionMode {
                                        index, expected: expected.clone(), mode,
                                    }), window, cx);
                                });
                            }));
                    }
                    menu
                }), focus, !(busy || self.dirty(cx)), cx))
    }

    #[inline(never)]
    fn render_direction_tokens(
        &self,
        index: usize,
        row: &multi_launcher::mouse_gestures::db::GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let expected = row.clone();
        let token_mount = self.mount.clone();
        let save_directions = self.editor_jump_button(format!("gesture-import-tokens-{index}"), "Import / Apply", Button::new("gesture-save-tokens").label("Import / Apply").disabled(busy || self.token_copy.is_some()).on_click(cx.listener(move |view, _, window, cx| {
            if !token_mount.is_current() || !token_mount.matches(&view.mount) || !view.token_row_is_current(index, &expected)
                || !view.token_ui_unblocked(window, cx) { return; }
            let tokens = imported_tokens(view.tokens.read(cx).value().as_str());
            view.run(Some(GestureEdit::Tokens { index, expected: expected.clone(), tokens }), window, cx);
        })), !(busy || self.token_copy.is_some()), cx);
        let export_mount = self.mount.clone();
        let export_row = row.clone();
        let export = self.editor_jump_button(format!("gesture-export-tokens-{index}"), "Export stored tokens", Button::new("gesture-export-tokens").label("Export stored tokens").disabled(busy || self.token_copy.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if export_mount.is_current() && export_mount.matches(&view.mount) {
                    view.export_tokens(index, export_row.clone(), window, cx);
                }
            })), !(busy || self.token_copy.is_some()), cx);
        div().flex().items_center().gap_2()
            .child(div().flex_1().min_w(px(0.0)).child(
                self.editor_jump_input(format!("tokens-{index}"), "Direction tokens", Input::new(&self.tokens).readonly(busy).aria_label(match row.dir_mode {
                    DirMode::Four => "Four direction tokens",
                    DirMode::Eight => "Eight direction tokens",
                }), self.tokens.read(cx).focus_handle(cx), !busy, cx),
            ))
            .child(save_directions)
            .child(export)
    }

    #[inline(never)]
    fn render_query_bindings(
        &self,
        mut panel: Stateful<Div>,
        index: usize,
        row: &multi_launcher::mouse_gestures::db::GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let binding = self.selected_query;
        let Some(binding_index) = binding else { return panel; };
        let query_mount = self.mount.clone();
        let query_row = row.clone();
        panel = panel.child(self.editor_jump_input(format!("binding-{index}"), "Binding name", Input::new(&self.binding).readonly(busy).aria_label("Binding name"), self.binding.read(cx).focus_handle(cx), !busy, cx));
        panel = panel.child(self.editor_jump_input(format!("query-{index}"), "Set query", Input::new(&self.query).readonly(busy).aria_label("Set query"), self.query.read(cx).focus_handle(cx), !busy, cx));
        let save_label = match row.bindings[binding_index].kind {
            BindingKind::SetQueryAndShow => "Save Set Query and Show",
            BindingKind::SetQueryAndExecute => {
                panel = panel.child(Label::new(QUERY_EXECUTE_SCOPE));
                "Save Set Query and Execute"
            }
            _ => "Save Set Query",
        };
        panel = panel.child(self.editor_jump_button(format!("gesture-save-query-{index}"), save_label, Button::new("gesture-save-query").label(save_label).disabled(busy).on_click(cx.listener(move |view, _, window, cx| {
            if !query_mount.is_current() || !query_mount.matches(&view.mount) || view.selected != Some(index) || view.selected_basis.as_ref() != Some(&query_row) || view.selected_query != binding { return; }
            let label = view.binding.read(cx).value().to_string();
            let query = view.query.read(cx).value().to_string();
            view.run(Some(GestureEdit::SetQuery { index, expected: query_row.clone(), target: QueryBindingTarget::Edit(binding_index), label, query }), window, cx);
        })), !(busy), cx));
        panel
    }

    #[inline(never)]
    fn render_binding_row(
        &self, index: usize, row: &GestureEntry, slot: usize, busy: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let binding = &row.bindings[slot];
        let edit = self.render_existing_binding_edit(index, row, slot, busy, cx);
        let name = if editable_query(binding) || editable_executable(binding) {
            self.binding_choice(index, row, Some(slot), busy, cx).into_any_element()
        } else {
            let label = if binding_can_toggle(binding) { binding.label.clone() } else { format!("{} (read-only)", binding.label) };
            Label::new(label).id(format!("gesture-binding-label-{slot}")).into_any_element()
        };
        let mut actions = div().flex().flex_wrap().items_center().gap_1();
        let key = self.snapshot.as_ref().map(|snapshot| CatalogRow { revision: snapshot.revision, index });
        for (label, arrow, destination) in [
            ("up", "↑", slot.checked_sub(1)),
            ("down", "↓", slot.checked_add(1).filter(|next| *next < row.bindings.len())),
        ] {
            let expected = row.clone();
            let mount = self.mount.clone();
            let button = self.editor_jump_button(format!("gesture-move-binding-{index}-{slot}-{label}"), if label == "up" { "Move binding up" } else { "Move binding down" }, Button::new(SharedString::from(format!("gesture-move-{index}-{slot}-{label}")))
                .small().label(arrow)
                .accessibility_label(format!("Move binding {label}: {}", binding.label))
                .disabled(busy || self.dirty(cx) || destination.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    let (Some(destination), Some(key)) = (destination, key) else { return; };
                    if mount.is_current() && mount.matches(&view.mount) && !view.dirty(cx)
                        && view.catalog_current(key, &expected, window, cx)
                        && view.selected == Some(index) && view.selected_basis.as_ref() == Some(&expected)
                    {
                        view.run(Some(GestureEdit::MoveBinding {
                            index, expected: expected.clone(), binding: slot, destination,
                        }), window, cx);
                    }
                })), !(busy || self.dirty(cx) || destination.is_none()), cx);
            actions = actions.child(button);
        }
        actions = actions.when_some(edit, |actions, edit| actions.child(edit))
            .child(self.render_remove_binding(index, row, slot, busy, cx));
        div().id(("gesture-binding-row", slot)).flex().flex_wrap().items_center().gap_1().flex_shrink_0()
            .child(self.render_binding_checkbox(index, row, slot, busy, cx))
            .child(div().flex().flex_col().min_w(px(0.)).flex_basis(px(130.)).flex_grow(1.)
                .child(name)
                .child(Label::new(binding.display_target()).id(format!("gesture-binding-target-{slot}"))))
            .child(actions)
            .into_any_element()
    }

    #[inline(never)]
    fn render_binding_checkbox(
        &self, index: usize, row: &GestureEntry, slot: usize, busy: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = &row.bindings[slot];
        let enabled = entry.enabled;
        let palette = appearance::current(cx).palette;
        let expected = row.clone();
        let mount = self.mount.clone();
        let weak = cx.weak_entity();
        let selected = (self.selected_query, self.selected_execute);
        let key = self.snapshot.as_ref().map(|snapshot| CatalogRow { revision: snapshot.revision, index });
        let jump_key = format!("binding-enabled-{index}-{slot}");
        let focus = self.editor_jump_focus(&jump_key, cx);
        let checkbox = Checkbox::new(("gesture-binding-enabled", slot))
            .checked(enabled)
            .disabled(busy || self.dirty(cx) || !binding_can_toggle(entry))
            .accessibility_label(format!("Binding enabled: {} ({})", entry.label, slot + 1))
            .track_focus(&focus)
            .child(binding_enabled_content("", enabled, palette))
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    let Some(key) = key else { return; };
                    if view.dirty(cx) || !mount.is_current() || !mount.matches(&view.mount)
                        || !view.catalog_current(key, &expected, window, cx)
                        || view.selected != Some(index) || view.selected_basis.as_ref() != Some(&expected)
                        || selected != (view.selected_query, view.selected_execute)
                    { return; }
                    if let Some(edit) = binding_enable_edit(index, &expected, slot, state == CheckboxState::Checked) {
                        view.run(Some(edit), window, cx);
                    }
                });
            });
        self.editor_jump_checkbox(jump_key, "Binding enabled", checkbox, focus, !busy && !self.dirty(cx) && binding_can_toggle(entry), cx)
    }
    fn render_existing_binding_edit(
        &self,
        index: usize,
        row: &multi_launcher::mouse_gestures::db::GestureEntry,
        slot: usize,
        busy: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let basis = BindingEditBasis::capture(row, slot)?;
        let expected = row.clone();
        let mount = self.mount.clone();
        Some(self.editor_jump_button(format!("gesture-edit-binding-{index}-{slot}"), "Edit", Button::new(("gesture-edit-binding", slot)).label("Edit")
            .disabled(busy || self.dirty(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) {
                    view.open_binding(index, expected.clone(), Some(basis.clone()), window, cx);
                }
            })), !(busy || self.dirty(cx)), cx))
    }

    fn render_remove_binding(
        &self,
        index: usize,
        row: &multi_launcher::mouse_gestures::db::GestureEntry,
        binding: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let expected = row.clone();
        let revision = self.snapshot.as_ref().map(|snapshot| snapshot.revision);
        let selected = (self.selected_query, self.selected_execute);
        self.editor_jump_button(format!("gesture-remove-binding-{index}-{binding}"), "Remove", Button::new(("gesture-binding-remove", binding))
            .label("Remove")
            .accessibility_label(format!("Remove binding: {}", row.bindings[binding].label))
            .disabled(busy || self.dirty(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount)
                    && view.selected == Some(index) && view.selected_basis.as_ref() == Some(&expected)
                    && (view.selected_query, view.selected_execute) == selected
                {
                    if let Some(revision) = revision {
                        view.confirm_delete(CatalogRow { revision, index }, expected.clone(), Some(binding), window, cx);
                    }
                }
            })), !(busy || self.dirty(cx)), cx)
    }

    #[inline(never)]
    fn binding_choice(
        &self, index: usize, row: &GestureEntry, slot: Option<usize>, busy: bool, cx: &Context<Self>,
    ) -> AnyElement {
        let entry = slot.and_then(|slot| row.bindings.get(slot));
        let query = entry.is_some_and(editable_query);
        let selected = if query { self.selected_query } else { self.selected_execute };
        let mount = self.mount.clone();
        let expected = row.clone();
        let id = match slot {
            Some(slot) if query => ("gesture-query-binding", slot),
            _ => ("gesture-execute-binding", slot.map_or(0, |slot| slot + 1)),
        };
        self.editor_jump_button(format!("gesture-select-binding-{index}-{slot:?}"), "Select binding", Button::new(id)
            .small()
            .label(entry.map_or_else(|| "Add Execute binding".to_owned(), |entry| entry.label.clone()))
            .selected(selected == slot)
            .disabled(busy || self.dirty(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.busy || view.dirty(cx) || !mount.is_current() || !mount.matches(&view.mount)
                    || !view.current(window, cx) || view.selected != Some(index)
                    || view.selected_basis.as_ref() != Some(&expected)
                { return; }
                if query {
                    if view.selected_query == slot { return; }
                    view.selected_query = slot;
                    view.pending_projection = Some(RowProjection::Query);
                } else {
                    if view.selected_execute == slot { return; }
                    view.selected_execute = slot;
                    view.pending_projection = Some(RowProjection::Execute);
                }
                view.project_pending_row(window, cx);
                cx.notify();
            })), !(busy || self.dirty(cx)), cx)
    }

    #[inline(never)]
    fn render_executable(
        &self,
        mut panel: Stateful<Div>,
        index: usize,
        row: multi_launcher::mouse_gestures::db::GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let executable = self.selected_execute;
        panel = panel.child(self.binding_choice(index, &row, None, busy, cx));
        panel = panel.child(self.editor_jump_input(format!("execute-label-{index}"), "Execute binding name", Input::new(&self.execute_label).readonly(busy).aria_label("Execute binding name"), self.execute_label.read(cx).focus_handle(cx), !busy, cx));
        panel = panel.child(self.editor_jump_input(format!("execute-target-{index}"), "Local path or HTTP URL", Input::new(&self.execute_target).readonly(busy).aria_label("Local path or HTTP URL"), self.execute_target.read(cx).focus_handle(cx), !busy, cx));
        panel = panel.child(self.editor_jump_input(format!("execute-args-{index}"), "Binding arguments", Input::new(&self.execute_args).readonly(busy).aria_label("Binding arguments"), self.execute_args.read(cx).focus_handle(cx), !busy, cx));
        let execute_mount = self.mount.clone();
        panel = panel.child(self.editor_jump_button(format!("gesture-save-execute-{index}"), "Save Execute", Button::new("gesture-save-execute").label("Save Execute").disabled(busy).on_click(cx.listener(move |view, _, window, cx| {
            if !execute_mount.is_current() || !execute_mount.matches(&view.mount) || view.selected != Some(index) || view.selected_basis.as_ref() != Some(&row) || view.selected_execute != executable { return; }
            let label = view.execute_label.read(cx).value().to_string();
            let target = view.execute_target.read(cx).value().to_string();
            let raw_args = view.execute_args.read(cx).value().to_string();
            let existing = executable.and_then(|index| row.bindings.get(index)).and_then(|item| item.args.as_deref());
            let args = if raw_args == existing.unwrap_or("") { existing.map(str::to_owned) }
                else { let trimmed = raw_args.trim(); (!trimmed.is_empty()).then(|| trimmed.to_owned()) };
            let binding = executable.map_or(ExecuteBindingTarget::Create { enabled: true }, ExecuteBindingTarget::Edit);
            view.run(Some(GestureEdit::Execute { index, expected: row.clone(), binding, label, target, args }), window, cx);
        })), !(busy), cx));
        panel
    }

    #[inline(never)]
    fn render_feedback(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(self.editor_jump_button(format!("gesture-discard-drafts"), "Discard drafts", Button::new("gesture-discard-draft").label("Discard drafts").disabled(busy || !self.dirty(cx)).on_click(cx.listener(|view, _, window, cx| {
            if !view.busy && view.current(window, cx) {
                if let Some(snapshot) = &view.snapshot { view.enabled = snapshot.enabled; view.practice = snapshot.practice_mode; }
                view.rename_draft = None;
                if let Some(index) = view.selected { view.select(index, window, cx); }
                view.status = None; cx.notify();
            }
        })), !(busy || !self.dirty(cx)), cx));
        if let Some(error) = &self.settings_error { panel = panel.child(Label::new(error.clone()).id("gesture-settings-error")); }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()).id("gesture-editor-status"));
        }
        panel
    }
}

fn capture_focus_return(root: &RootWindow, window: &Window, cx: &App) -> Option<FocusReturn> {
    if !root.floating_workspace_host_is_current()
        || root.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
    {
        return None;
    }
    let focus = window.focused(cx)
        .filter(|focus| root.external_owner_is_current(Some(focus), window, cx))?;
    let search_focus = root.query.read(cx).focus_handle(cx);
    let search = search_focus.contains(&focus, window);
    let owner = (!search).then(|| root.floating_workspace.focused_window()).flatten().and_then(|key| {
        let mount = root.floating_workspace.mounted_identity(key)?;
        floating_owner_has_focus(root, key, mount, &focus, window, cx).then_some((key, mount))
    });
    Some(FocusReturn {
        focus,
        owner,
        search,
        window: window.window_handle().window_id(),
        native: root.native_window,
        visibility_revision: root.root_visibility.request_revision.load(Ordering::Acquire),
    })
}

fn floating_owner_has_focus(
    root: &RootWindow,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    if !root.floating_workspace_mount_is_current(key, mount, cx) {
        return false;
    }
    match key {
        floating_workspace::FloatingWindowKey::Help(kind) => root.help_owner(kind).contains_focused(window, cx),
        floating_workspace::FloatingWindowKey::CalculationDependencies => root.dependencies_own_focus(window, cx),
        floating_workspace::FloatingWindowKey::CalculationSensitivity => root.sensitivity_own_focus(window, cx),
        floating_workspace::FloatingWindowKey::CalculationCharts => root.charts_own_focus(window, cx),
        floating_workspace::FloatingWindowKey::CalculationReference => root.reference_owns_focus(window, cx),
        floating_workspace::FloatingWindowKey::NotePrint(id) => root.note_print_owns_focus(id, window, cx),
        floating_workspace::FloatingWindowKey::NoteForm(id) => root.note_form_owns_focus(id, window, cx),
        floating_workspace::FloatingWindowKey::NoteImageViewer(id) =>
            root.note_image_viewer_owns_focus(id, window, cx),
        floating_workspace::FloatingWindowKey::QuickNotes(_) => root
            .quick_notes_view
            .as_ref()
            .is_some_and(|view| view.read(cx).contains_focus(window, cx)),
        floating_workspace::FloatingWindowKey::NoteEditor(_) => root
            .note_editors
            .editor_by_window_key(key, cx)
            .is_some_and(|editor| editor.read(cx).is_focused(window, cx)),
        note_graph::KEY => root.note_graph_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        calendar_view::KEY => root.calendar_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        calendar_view::child::KEY => root.calendar_child_host.view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        floating_workspace::FloatingWindowKey::CalculationPad => root
            .calculation_pad_view
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::ClipboardModify(_) => root
            .clipboard_modify_view
            .as_ref()
            .is_some_and(|view| view.read(cx).contains_focus(window, cx)),
        floating_workspace::FloatingWindowKey::Snippets(_) => root
            .snippets_view
            .as_ref()
            .is_some_and(|view| view.read(cx).contains_focus(window, cx)),
        floating_workspace::FloatingWindowKey::MultiManager => root
            .multi_manager_view
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::MultiManagerPaths => root
            .multi_manager_paths
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::PluginEditor => root
            .plugin_editor
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        floating_workspace::FloatingWindowKey::Settings => settings_editor::contains_focus(
            &root.settings_owner_focus_handle,
            &root.settings_close_focus_handle,
            &root.settings_resize_focus_handle,
            focus,
            window,
        ),
        floating_workspace::FloatingWindowKey::AppEditor => {
            root.app_editor.owns_floating_focus(window, cx)
        }
        floating_workspace::FloatingWindowKey::AppEditorForm(_) => {
            root.app_editor.owns_form_focus(window, cx)
        }
        floating_workspace::FloatingWindowKey::FolderBookmarkForm(_) => root
            .folder_bookmark_forms
            .ticket_for(key, mount)
            .is_some_and(|ticket| root.folder_bookmark_forms.owns_focus(ticket, window, cx)),
        floating_workspace::FloatingWindowKey::TempfileCreate => root
            .tempfile_view
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::TempfileAlias => root
            .tempfile_alias
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::Timer => root
            .timer_view
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::MouseGestures => root
            .gesture_editor
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
        floating_workspace::FloatingWindowKey::DashboardEditor => root.dashboard_editor.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        hotkey_directory::FLOATING_KEY => root.hotkey_directory.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        paste_sequences::FLOATING_KEY => root.paste_sequences.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        file_search::FLOATING_KEY => root.file_search.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        folder_size::FLOATING_KEY => root.folder_size_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        markdown_studio::FLOATING_KEY => root.studio_focus_is_active(window, cx),
        diagram_studio::FLOATING_KEY => root.diagram_studio_focus_is_active(window, cx),
        diagram_studio::VIEWER_KEY => root.diagram_viewer(cx).is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        file_lock::FLOATING_KEY => root.file_lock_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        todo_view::FLOATING_KEY => root.todo_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        todo_quick_add::FLOATING_KEY => root.todo_quick_add.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        duplicate_finder::FLOATING_KEY => root.duplicate_finder_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        diff_view::KEY => root.diff_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        batch_rename::KEY => root.batch_rename_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        search_replace::KEY => root.search_replace_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        #[cfg(windows)]
        file_operations_center::KEY => root.file_operations_center_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        explorer_tabs::KEY => root.explorer_tabs_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        todo_list::KEY => root.todo_list_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        ocr_results::KEY => root.ocr_results.owns_focus(window, cx),
        hotfolder::KEY => root.hotfolder_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        unused_note_assets::KEY => root.unused_note_assets.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        note_templates::KEY => root.note_templates.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        #[cfg(windows)]
        zip_extractor::FLOATING_KEY => root.zip_extractor_owns_focus(window, cx),
        key @ (mkmacro::CATALOG_KEY | mkmacro::EDITOR_KEY) => root.mkmacro_child(key, cx).is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        legacy_macros::KEY => root.legacy_macros.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        json_utility::KEY => root.json_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        xml_utility::KEY => root.xml_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        regex_tester::floating::KEY => root.regex_view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        mkmacro::FLOATING_KEY => root.mkmacro.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        file_search_preview::FLOATING_KEY => root.attached_file_preview(cx).is_some_and(|(view, _)| view.read(cx).owns_focus(window, cx)),
        floating_workspace::FloatingWindowKey::MouseGestureSettings => root.gesture_settings.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        floating_workspace::FloatingWindowKey::MouseSettings => root.mouse_settings.view.as_ref().is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        floating_workspace::FloatingWindowKey::PinboardList | floating_workspace::FloatingWindowKey::NotificationInbox => false,
        floating_workspace::FloatingWindowKey::ScreenshotEditor(_) | image_crop::KEY => false,
        qr_generator::FLOATING_KEY => root.qr_generator_view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        table_utility::FLOATING_KEY => root.table_utility_view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        convert_panel::KEY => root.convert_panel.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        date_time_studio::KEY => root.date_time_studio.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        password_generator::KEY => root.password_generator.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        screen_recorder::KEY => root.screen_recorder.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        image_compare::KEY => root.image_compare.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        brightness::KEY => root.brightness.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        volume_host::KEY => root.volume.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        cpu_list::KEY => root.cpu_list.view.as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx)),
        data_health_host::KEY => root.data_health.view.as_ref()
            .is_some_and(|view| view.owns_focus(window, cx)),
        snippet_fill::KEY => root.snippet_fill.as_ref().is_some_and(|view| view.read(cx).contains_focus(window, cx)),
        floating_workspace::FloatingWindowKey::TimerFinished => {
            root.timer_finished.owns_focus(window, cx)
        }
        floating_workspace::FloatingWindowKey::Favorites => root.result_favorites.owns_focus(window, cx),
        floating_workspace::FloatingWindowKey::HashGenerator
        | mkmacro::recording_review::FLOATING_KEY
        | floating_workspace::FloatingWindowKey::MkMacroWindowPicker
        | floating_workspace::FloatingWindowKey::MkMacroRecordingAnnotation
        | floating_workspace::FloatingWindowKey::MkMacroStepSearch => false,
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.gesture_editor.as_ref()?.clone();
    if !view.read(cx).open {
        return None;
    }
    let mount = view.read(cx).floating_mount_identity();
    if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
        return None;
    }
    let available = root.root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let preferred = root.floating_workspace.preferred_size(FLOATING_KEY, FLOATING_DEFAULT_SIZE);
    let fitted = root.floating_workspace.fitted_rect(FLOATING_KEY, preferred, available)?;
    let collapsed = view.read(cx).collapsed();
    let fitted = collapsed_geometry(fitted, available, collapsed);
    let title_capture = root.floating_workspace.reserve_capture(
        FLOATING_KEY,
        mount,
        floating_workspace::PointerKind::Move,
    )?;
    let resize_capture = root.floating_workspace.reserve_capture(
        FLOATING_KEY,
        mount,
        floating_workspace::PointerKind::Resize,
    )?;
    let editor = view.read(cx);
    Some(FloatingFrame {
        root: cx.weak_entity(),
        view: view.clone(),
        mount,
        fitted,
        title_capture,
        resize_capture,
        pane_focus: editor.focus.clone(),
        title_focus: editor.title_focus.clone(),
        collapse_focus: editor.collapse_focus.clone(),
        close_focus: editor.close_focus.clone(),
        resize_focus: editor.resize_focus.clone(),
        body_scroll: editor.body_scroll_handle(),
        collapsed,
        busy: editor.busy || editor.rehosting || editor.recording.is_some() || editor.binding_child.is_some(),
        focused: editor.owns_floating_focus(window, cx),
        palette,
        metrics,
    }.into_any_element())
}

// Build the attached chrome during layout, after the larger root render frame returns.
#[derive(IntoElement)]
struct FloatingFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<GestureEditor>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    pane_focus: FocusHandle,
    title_focus: FocusHandle,
    collapse_focus: FocusHandle,
    close_focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    collapsed: bool,
    busy: bool,
    focused: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for FloatingFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
                    .then(|| floating_frame(self, cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn floating_frame(
    frame: FloatingFrame,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let FloatingFrame {
        view,
        mount,
        fitted,
        title_capture,
        resize_capture,
        pane_focus,
        title_focus,
        collapse_focus,
        close_focus,
        resize_focus,
        body_scroll,
        collapsed,
        busy,
        focused,
        palette,
        metrics,
        ..
    } = frame;
    let title_geometry = title_drag_geometry(fitted, collapsed);
    let title_payload = FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: title_geometry,
    };
    let title_mouse = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse = resize_payload.clone();
    let resize_drag = resize_payload;
    let close = Button::new(("gesture-window-close", mount.generation))
        .label("Close")
        .disabled(busy)
        .track_focus(&close_focus)
        .tab_index(0)
        .on_click(cx.listener(move |root, _, window, cx| {
            root.close_gesture_floating_form(FLOATING_KEY, mount, false, window, cx);
        }));
    let collapse = Button::new(("gesture-window-collapse", mount.generation))
        .label(if collapsed { "▢" } else { "—" })
        .disabled(busy)
        .track_focus(&collapse_focus)
        .tab_index(0)
        .on_click(cx.listener(move |root, _, _, cx| {
            root.toggle_gesture_floating_collapse(FLOATING_KEY, mount, cx);
        }));
    let popout = Button::new(("gesture-window-popout", mount.generation))
        .label("Pop Out")
        .disabled(busy)
        .tab_index(0)
        .on_click(cx.listener(move |root, _, window, cx| {
            if root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                && let Some(view) = root.gesture_editor.clone()
            {
                let weak = view.downgrade();
                window.defer(cx, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.floating_mount_is_current(mount) {
                            view.request_rehost(true, window, cx);
                        }
                    });
                });
            }
        }));
    let title_bar = div()
        .id(("gesture-floating-titlebar", mount.generation))
        .role(Role::Group)
        .aria_label("Mouse Gestures title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.primary_text))
        .track_focus(&title_focus)
        .child(
            div()
                .id(("gesture-floating-drag", mount.generation))
                .role(Role::Group)
                .aria_label("Mouse Gestures title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(&title_mouse, event.position, window, cx);
                    cx.stop_propagation();
                }))
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Mouse Gestures").text_size(px(metrics.heading_text_size))),
        )
        .child(collapse)
        .child(popout)
        .child(close);
    let resize = (!collapsed).then(|| {
        div()
            .id(("gesture-floating-resize", mount.generation))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Mouse Gestures window")
            .key_context("MouseGesturesWindow")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(&resize_mouse, event.position, window, cx);
                cx.stop_propagation();
            }))
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(FLOATING_KEY, mount, event.keystroke.key.as_str(), window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)))
    });
    let content = div()
        .id(("gesture-floating-content", mount.generation))
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden();
    let content = if collapsed {
        content
    } else {
        content.child(
            div()
                .id(("gesture-floating-scroll", mount.generation))
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_y_scroll()
                .track_scroll(&body_scroll)
                .child(view.clone()),
        )
    };
    let content = if let Some(resize) = resize { content.child(resize) } else { content };
    floating_workspace::floating_frame(
        SharedString::from("gesture-floating-frame"),
        "Mouse Gestures floating window",
        fitted,
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused { palette.focus } else { palette.control_border }),
        metrics.corner_radius,
        title_bar,
        content,
    )
    .capture_action(cx.listener(move |root, _: &gpui_kit::base::input::Escape, window, cx| {
        if root.gesture_floating_form_owns_focus(FLOATING_KEY, mount, window, cx)
            && !window.has_active_dialog(cx)
            && quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            if !root.pane_escape_latched {
                root.pane_escape_latched = true;
                root.close_gesture_floating_form(FLOATING_KEY, mount, true, window, cx);
            }
            cx.stop_propagation();
        }
    }))
    .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !root.gesture_floating_form_owns_focus(FLOATING_KEY, mount, window, cx)
            || window.has_active_dialog(cx)
            || !quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !root.pane_escape_latched {
            root.pane_escape_latched = true;
            if !event.is_held {
                root.close_gesture_floating_form(FLOATING_KEY, mount, true, window, cx);
            }
        }
    }))
    .track_focus(&pane_focus)
    .key_context("MouseGesturesWindow")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx| {
        root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
    }))
    .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
        let payload = event.drag(cx).clone();
        root.update_floating_workspace_pointer_drag(FLOATING_KEY, &payload, event.event.position, cx);
    }))
    .into_any_element()
}

impl RootWindow {
    pub(super) fn gesture_membership_enabled(&self) -> bool {
        self.plugin_membership_pending != Some(multi_launcher::settings::PluginMembershipTarget::MouseGestures)
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("mouse_gestures"))
    }

    pub(super) fn dashboard_gesture_add_available(&self, cx: &App) -> bool {
        if !self.gesture_membership_enabled() || self.dashboard_gesture_mutation_pending() { return false; }
        if self.restart_admission.is_fenced() || self.gesture_owner.is_none() || !self.gesture_retiring.is_empty() {
            return false;
        }
        if self.gesture_editor.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.busy || view.recovery_pending() || view.dirty(cx)
                || view.pending_add_open.is_some() || view.binding_child.is_some() || view.recording.is_some()
                || view.pending_bind_open || view.pending_projection.is_some()
        }) {
            return false;
        }
        true
    }

    pub(super) fn dashboard_gesture_focus_available(&self, cx: &App) -> bool {
        self.dashboard_gesture_add_available(cx)
            && self.gesture_editor.as_ref().is_none_or(|view| {
                let view = view.read(cx);
                dashboard_focus_editor_ready(view.open, view.dashboard_focus_target_available(cx))
            })
    }

    pub(super) fn open_dashboard_gesture_focus(&mut self, origin: DashboardAddOrigin,
        target: dashboard::DashboardGestureFocusTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dashboard_gesture_focus_available(cx) || !origin.current(self, cx, false) { return; }
        if self.gesture_editor.as_ref().is_some_and(|view| view.read(cx).open && view.read(cx).host_popout) {
            self.raise_gesture_popup_with_focus(origin, target, window, cx);
            return;
        }
        let cold = self.gesture_editor.as_ref().is_none_or(|view| !view.read(cx).open);
        let target_popup = cold && UtilityToolKey::parse(host::KEY).ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        self.open_gesture_editor(false, window, cx);
        if let Some(view) = self.gesture_editor.clone() {
            view.update(cx, |view, cx| {
                if view.open && !view.rehosting && !view.host_popout {
                    view.request_dashboard_focus(window, origin, target, target_popup, cx);
                }
            });
        }
    }

    pub(super) fn open_dashboard_gesture_add(&mut self, origin: DashboardAddOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dashboard_gesture_add_available(cx) || !origin.current(self, cx, false) {
            return;
        }
        if self.gesture_editor.as_ref().is_some_and(|view| view.read(cx).open && view.read(cx).host_popout) {
            self.raise_gesture_popup_with_add(false, Some(origin), window, cx);
            return;
        }
        let cold = self.gesture_editor.as_ref().is_none_or(|view| !view.read(cx).open);
        let target_popup = cold && UtilityToolKey::parse(host::KEY).ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        self.open_gesture_editor(false, window, cx);
        if let Some(view) = self.gesture_editor.clone() {
            view.update(cx, |view, cx| {
                if view.open && !view.rehosting && !view.host_popout {
                    view.request_add_open(window, origin, target_popup, cx);
                }
            });
        }
    }

    pub(super) fn open_gesture_editor(&mut self, bind: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || !self.gesture_membership_enabled()
            || self.dashboard_gesture_mutation_pending() { return; }
        if let Some(view) = &self.gesture_editor {
            let state = view.read(cx);
            if state.rehosting { return; }
            if state.recovery_pending() {
                view.update(cx, |view, cx| view.wake_lost_recovery(cx));
                return;
            }
            if state.host_popout {
                self.raise_gesture_popup(bind, window, cx);
                return;
            }
        }
        if !self.gesture_retiring.is_empty() { return; }
        let Some(owner) = self.gesture_owner.clone() else { self.gesture_status = Some("Mouse Gestures is unavailable.".into()); cx.notify(); return; };
        let focus_return = capture_focus_return(self, window, cx);
        let (view, fresh) = if let Some(view) = self.gesture_editor.clone() {
            let fresh = view.update(cx, |view, _| {
                if !view.open {
                    view.attach_fresh_mount();
                    true
                } else {
                    false
                }
            });
            (view, fresh)
        } else {
            let initial_size = UtilityToolKey::parse("mouse-gestures")
                .ok()
                .map(|key| {
                    self.utility_size_store
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .preference(key)
                })
                .and_then(|preference| match preference {
                    multi_launcher::settings::UtilitySizePreference::Preferred(size) => Some(size),
                    multi_launcher::settings::UtilitySizePreference::Missing
                    | multi_launcher::settings::UtilitySizePreference::Reset
                    | multi_launcher::settings::UtilitySizePreference::Unsupported => None,
                })
                .unwrap_or(FLOATING_DEFAULT_SIZE);
            let root = cx.entity().downgrade();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| GestureEditor::new(root, owner, controller, initial_size, window, cx));
            self.gesture_editor = Some(view.clone());
            (view, true)
        };
        let mount = view.read(cx).floating_mount_identity();
        self.floating_workspace.mount(FLOATING_KEY, mount);
        if let Some(initial_size) = view.update(cx, |view, _| view.apply_initial_size_once()) {
            self.floating_workspace.set_preferred_size(FLOATING_KEY, initial_size);
        }
        view.update(cx, |view, cx| {
            view.request_bind_open(bind, cx);
            view.record_return_focus(focus_return, window, cx);
        });
        self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        if fresh {
            let prefers_popout = UtilityToolKey::parse(host::KEY).ok().is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout)
            });
            let receipt = view.read(cx).mount_receipt();
            let weak = view.downgrade();
            window.defer(cx, move |window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |view, cx| {
                        if !receipt.is_current() { return; }
                        if prefers_popout && view.request_rehost(true, window, cx) {
                            view.initial_start_from_render = true;
                        } else {
                            if view.pending_add_open.as_ref().is_some_and(|request| request.target_popup) {
                                view.pending_add_open = None;
                            }
                            if view.pending_focus_open.as_ref().is_some_and(|request| request.target_popup) {
                                view.revoke_dashboard_focus();
                            }
                            view.start_initial_snapshot(receipt, window, cx);
                        }
                    });
                }
            });
        }
        cx.notify();
    }

    pub(super) fn gesture_floating_form_owns_focus(
        &self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &Window,
        cx: &App,
    ) -> bool {
        key == FLOATING_KEY
            && self.floating_workspace_mount_is_current(key, mount, cx)
            && self.gesture_editor.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.binding_child.is_none() && view.owns_floating_focus(window, cx)
            })
    }

    pub(super) fn close_gesture_floating_form(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        escape: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key != FLOATING_KEY
            || !self.floating_workspace_mount_is_current(key, mount, cx)
            || !self.floating_workspace_host_is_current()
            || self.action_sheet.is_some()
            || window.has_active_dialog(cx)
            || (escape
                && (!self.gesture_floating_form_owns_focus(key, mount, window, cx)
                    || !quick_help_escape_capture_should_close(&window.context_stack(), true)))
        {
            return false;
        }
        let result = self.gesture_editor.as_ref().and_then(|view| {
            view.update(cx, |view, cx| view.close_for_workspace(mount, escape, window, cx))
        });
        let Some(result) = result else { return false; };
        if escape {
            self.pane_escape_latched = true;
        }
        match result {
            CloseAttempt::Refused => {
                cx.notify();
                true
            }
            CloseAttempt::Closed { owned_focus, focus_return } => {
                self.floating_workspace.unmount(key);
                if owned_focus
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && self.floating_workspace_host_is_current()
                {
                    let contexts = window.context_stack();
                    let no_competing_owner = self.action_sheet.is_none()
                        && self.context_favorite_popup.is_none()
                        && !self.file_menu_open
                        && !self.settings_menu_open
                        && !self.help_menu_open
                        && !context_stack_has_primary(&contexts, "PopupMenu")
                        && !context_stack_has_primary(&contexts, "AlertDialog")
                        && !context_stack_has_primary(&contexts, "Dialog");
                    let exact_return = no_competing_owner.then_some(focus_return).flatten().filter(|origin| {
                        origin.window == window.window_handle().window_id()
                            && self.root_window.is_some_and(|host| host.window_id() == origin.window)
                            && origin.visibility_revision == self.root_visibility.request_revision.load(Ordering::Acquire)
                            && origin.native.map(|native| native.identity) == self.native_window.map(|native| native.identity)
                            && self.focus_handle.contains(&origin.focus, window)
                            && origin.owner.is_none_or(|(owner, receipt)| self.floating_workspace_mount_is_current(owner, receipt, cx))
                            && if origin.search {
                                self.query.focus_handle(cx).contains(&origin.focus, window)
                            } else if origin.owner.is_some() {
                                true
                            } else {
                                self.focus_handle.contains(&origin.focus, window)
                            }
                    });
                    if let Some(origin) = exact_return {
                        if let Some((owner, _)) = origin.owner {
                            self.floating_workspace.raise(owner);
                        }
                        origin.focus.focus(window, cx);
                    } else if no_competing_owner && self.floating_workspace.focused_window().is_some() {
                        self.focus_focused_floating_window(window, cx);
                    } else if no_competing_owner {
                        self.query.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
                true
            }
        }
    }

    pub(super) fn toggle_gesture_floating_collapse(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) {
        if key != FLOATING_KEY || !self.floating_workspace_mount_is_current(key, mount, cx) {
            return;
        }
        if let Some(view) = &self.gesture_editor {
            view.update(cx, |view, cx| view.toggle_collapsed(mount, cx));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    fn catalog_entry(label: &str, tokens: &str) -> super::GestureEntry {
        super::GestureEntry { label: label.into(), tokens: tokens.into(), dir_mode: super::DirMode::Four,
            stroke: Vec::new(), enabled: true, bindings: Vec::new() }
    }

    #[test]
    fn gesture_binding_toggle_targets_the_exact_supported_slot_and_rejects_stale_rows() {
        use super::{BindingKind, CatalogRow, GestureEdit, binding_enable_edit};
        use multi_launcher::mouse_gestures::db::BindingEntry;
        let mut row = catalog_entry("Toggle", "UR");
        let toggle = BindingEntry {
            label: "Launcher".into(), kind: BindingKind::ToggleLauncher, action: String::new(),
            args: None, enabled: false,
        };
        row.bindings = vec![
            BindingEntry { kind: BindingKind::SetQuery, action: "example".into(), ..toggle.clone() },
            toggle.clone(),
            BindingEntry { kind: BindingKind::Execute, action: "radial:edit".into(), ..toggle.clone() },
        ];
        assert_eq!(row.bindings[1].display_target(), "launcher:toggle");
        assert!(matches!(binding_enable_edit(0, &row, 1, true),
            Some(GestureEdit::BindingEnabled { index: 0, expected, binding: 1, enabled: true })
            if expected == row));
        assert!(binding_enable_edit(0, &row, 0, true).is_some());
        assert!(binding_enable_edit(0, &row, 1, false).is_none());
        assert!(binding_enable_edit(0, &row, 2, true).is_none());
        assert!(binding_enable_edit(0, &row, 3, true).is_none());
        let key = CatalogRow { revision: 3, index: 0 };
        let mut moved = row.clone();
        moved.bindings.swap(0, 1);
        assert!(!key.matches(3, &[moved], &row));
        assert!(!key.matches(4, std::slice::from_ref(&row), &row));
        row.bindings.push(BindingEntry { enabled: true, ..toggle });
        let Some(GestureEdit::BindingEnabled { binding, enabled, .. }) = binding_enable_edit(0, &row, 1, true)
            else { panic!("opposite-enabled siblings must allow toggling the requested slot"); };
        row.bindings[binding].enabled = enabled;
        assert_eq!(row.bindings[1], row.bindings[3]);
        assert!(super::BindingEditBasis::capture(&row, 1).is_none());
        let Some(GestureEdit::BindingEnabled { binding, enabled, expected, .. }) = binding_enable_edit(0, &row, 1, false)
            else { panic!("identical siblings must allow reversing the previous toggle"); };
        assert_eq!(expected, row);
        assert_eq!(binding, 1);
        row.bindings[binding].enabled = enabled;
        assert!(!row.bindings[1].enabled && row.bindings[3].enabled);
    }

    #[test]
    fn gesture_catalog_sizing_tracks_host_height_and_stock_width_bounds() {
        let narrow = super::catalog_dimensions(520., 320.);
        let ordinary = super::catalog_dimensions(724., 420.);
        let wide = super::catalog_dimensions(1100., 760.);
        assert_eq!(narrow.0, 260.);
        assert_eq!(ordinary.0, 294.);
        assert_eq!(wide.0, 380.);
        assert!(narrow.1 < ordinary.1 && ordinary.1 < wide.1);
        assert!(ordinary.1 > 240.);
    }

    #[test]
    fn catalog_order_preserves_database_indices_and_equal_label_order() {
        let rows = [catalog_entry("zeta", "L"), catalog_entry("Alpha", "U"),
            catalog_entry("alpha", "R"), catalog_entry("Alpha", "D")];
        assert_eq!(super::catalog_order(&rows), [1, 2, 3, 0]);
        let key = super::CatalogRow { revision: 6, index: 3 };
        assert!(key.matches(6, &rows, &rows[3]));
        assert!(!key.matches(6, &rows, &rows[1]));
        assert!(!key.matches(7, &rows, &rows[3]));
        assert!(!key.matches(6, &rows[..3], &rows[3]));
        assert_eq!(rows[0].label, "zeta");
    }

    #[test]
    fn catalog_reload_rebases_the_exact_row_before_toggling_after_an_earlier_removal() {
        use super::{CatalogRow, GestureEdit, ReloadSelection, reload_selection};
        let selected = catalog_entry("Repeat", "R");
        let duplicate = catalog_entry("Repeat", "D");
        let rows = [selected.clone(), duplicate.clone()];
        let old = CatalogRow { revision: 5, index: 1 };
        assert_eq!(reload_selection(Some(1), Some(&selected), &rows), ReloadSelection::Retain(0));
        assert!(old.toggle(6, &rows, &selected, Some(old), false).is_none());
        let current = CatalogRow { revision: 6, index: 0 };
        assert!(current.toggle(6, &rows, &selected, Some(old), false).is_none());
        assert!(matches!(current.toggle(6, &rows, &selected, Some(current), false),
            Some(GestureEdit::Enabled { index: 0, expected, enabled: false }) if expected == selected));
        assert_eq!(rows[1], duplicate);
    }

    #[test]
    fn catalog_reload_projects_a_sorted_fallback_when_the_selected_entry_changed_or_disappeared() {
        use super::{ReloadSelection, reload_selection};
        let old = catalog_entry("Zulu", "U");
        let rows = [catalog_entry("Zulu", "D"), catalog_entry("alpha", "R")];
        assert_eq!(reload_selection(Some(0), Some(&old), &rows), ReloadSelection::Project(1));
        assert_eq!(reload_selection(Some(2), Some(&old), &rows), ReloadSelection::Project(1));
        assert_eq!(reload_selection(None, None, &rows), ReloadSelection::Project(1));
        assert_eq!(reload_selection(Some(0), Some(&rows[0]), &rows), ReloadSelection::Retain(0));
        assert_eq!(reload_selection(Some(0), Some(&old), &[]), ReloadSelection::Clear);
    }

    #[test]
    fn catalog_rename_recovers_only_the_exact_draft_and_rejects_dirty_or_stale_rows() {
        use super::{CatalogRow, rename_allowed};
        let first = catalog_entry("Repeat", "U");
        let second = catalog_entry("Repeat", "R");
        let key = CatalogRow { revision: 7, index: 1 };
        let draft = (key, second.clone(), "Retry".into());
        assert!(rename_allowed(false, None, key, &second));
        assert!(!rename_allowed(true, None, key, &second));
        assert!(rename_allowed(true, Some(&draft), key, &second));
        assert!(!rename_allowed(true, Some(&draft), key, &first));
        assert!(!rename_allowed(true, Some(&draft), CatalogRow { index: 0, ..key }, &second));
        assert!(!rename_allowed(true, Some(&draft), CatalogRow { revision: 8, ..key }, &second));
        assert_eq!(draft.2, "Retry");
    }

    #[test]
    fn catalog_delete_rebases_a_surviving_selection_or_projects_the_first_sorted_row() {
        use super::selection_after_delete;
        let survivors = [catalog_entry("Zulu", "L"), catalog_entry("alpha", "R")];
        assert_eq!(selection_after_delete(Some(1), 0, &survivors), Some(0));
        assert_eq!(selection_after_delete(Some(0), 2, &survivors), Some(0));
        assert_eq!(selection_after_delete(Some(0), 0, &survivors), Some(1));
        assert_eq!(selection_after_delete(None, 0, &survivors), Some(1));
        assert_eq!(selection_after_delete(Some(0), 0, &[]), None);
    }

    #[test]
    fn catalog_toggle_targets_the_focused_duplicate_label_without_projecting_another_draft() {
        use super::{CatalogRow, DirMode, GestureEdit, GestureEntry, selection_to_refresh};
        let first = GestureEntry { label: "Repeat".into(), tokens: "UR".into(), dir_mode: DirMode::Four,
            stroke: Vec::new(), enabled: true, bindings: Vec::new() };
        let second = GestureEntry { tokens: "DL".into(), ..first.clone() };
        let rows = [first.clone(), second.clone()];
        let target = CatalogRow { revision: 4, index: 1 };
        let edit = target.toggle(4, &rows, &second, Some(target), false);
        assert!(matches!(edit, Some(GestureEdit::Enabled { index: 1, ref expected, enabled: false })
            if expected == &second));
        assert_eq!(selection_to_refresh(Some(0), Some(1)), None);
        assert_eq!(selection_to_refresh(None, Some(1)), None);
        assert_eq!(selection_to_refresh(Some(1), Some(1)), Some(1));
        assert_eq!(selection_to_refresh(Some(0), None), Some(0));
        assert_eq!(rows, [first, second]);
    }

    #[test]
    fn catalog_toggle_rejects_stale_revision_index_focus_and_repeated_state() {
        use super::{CatalogRow, DirMode, GestureEntry};
        let row = GestureEntry { label: "Repeat".into(), tokens: "UR".into(), dir_mode: DirMode::Four,
            stroke: Vec::new(), enabled: true, bindings: Vec::new() };
        let target = CatalogRow { revision: 4, index: 0 };
        let rows = std::slice::from_ref(&row);
        assert!(target.toggle(5, rows, &row, Some(target), false).is_none());
        assert!(target.toggle(4, &[], &row, Some(target), false).is_none());
        assert!(target.toggle(4, rows, &row, None, false).is_none());
        for stale in [CatalogRow { index: 1, ..target }, CatalogRow { revision: 3, ..target }] {
            assert!(target.toggle(4, rows, &row, Some(stale), false).is_none());
        }
        assert!(target.toggle(4, rows, &row, Some(target), true).is_none());
        let changed = GestureEntry { tokens: "DL".into(), ..row.clone() };
        assert!(target.toggle(4, rows, &changed, Some(target), false).is_none());
        assert!(row.enabled);
    }

    #[test]
    fn dashboard_focus_claim_rejects_replacement_revocation_and_reuse() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let old = Arc::new(AtomicBool::new(true));
        let current = Arc::new(AtomicBool::new(true));
        assert!(!super::claim_dashboard_focus(Some(&current), &old));
        current.store(false, Ordering::Release);
        assert!(!super::claim_dashboard_focus(Some(&current), &current));
        let fresh = Arc::new(AtomicBool::new(true));
        assert!(super::claim_dashboard_focus(Some(&fresh), &fresh));
        assert!(!super::claim_dashboard_focus(Some(&fresh), &fresh));
    }
    #[test]
    fn dashboard_focus_can_reopen_a_clean_retained_editor() {
        // The common Add gate separately rejects dirty, busy and child-owned editors.
        assert!(super::dashboard_focus_editor_ready(false, false));
        assert!(!super::dashboard_focus_editor_ready(true, false));
        assert!(super::dashboard_focus_editor_ready(true, true));
    }
    #[::core::prelude::v1::test]
    fn token_interchange_uses_exact_stored_row_and_preserves_invalid_input_for_validation() {
        use multi_launcher::mouse_gestures::{db::GestureEntry, engine::DirMode};
        let row = GestureEntry { label: "first".into(), tokens: "UR".into(), dir_mode: DirMode::Four,
            stroke: Vec::new(), enabled: true, bindings: Vec::new() };
        let mut other = row.clone();
        other.label = "second".into();
        other.tokens = "DL".into();
        let draft = "  invalid  ";
        assert_eq!(super::stored_tokens(&row), "UR");
        assert_eq!(super::imported_tokens(draft), "invalid"); // Shared edit validates it.
        assert!(super::token_row_current(Some(0), 0, Some(&row), Some(&row)));
        assert!(!super::token_row_current(Some(1), 0, Some(&row), Some(&row)));
        assert!(!super::token_row_current(Some(0), 0, Some(&row), Some(&other)));
        assert_eq!(row.tokens, "UR");
        assert_eq!(other.tokens, "DL");
    }

    #[::core::prelude::v1::test]
    fn token_export_revocation_and_failure_leave_rows_untouched() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct Fake;
        impl ClipboardBackend for Fake {
            fn read_text(&self) -> Result<String, ClipboardError> { Ok(String::new()) }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("unexpected write") }
            fn write_text_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> { Ok(false) }
            fn write_text_acquired_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> { Ok(false) }
        }
        assert!(super::super::external_launch::copy_if_current(&Fake, "UR", &|| false).is_err());
        assert!(super::super::external_launch::copy_if_current(&Fake, "UR", &|| true).is_err());
    }

    use multi_launcher::plugin::Plugin;
    use super::{
        FLOATING_DEFAULT_SIZE, FLOATING_MAX_SIZE, FLOATING_MIN_SIZE, ForegroundIdentity,
        GestureHostReceipt, GestureOperationReceipt, NativeWindow, WindowId, collapsed_geometry,
        current_provider, title_drag_geometry, utility_mount::MountOwner,
    };
    use multi_launcher::actions::Action;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use crate::gpui_frontend::{
        AppliedWindowSize,
        floating_workspace::{FloatingWindowKey, FloatingWorkspace, MountIdentity, PointerKind},
    };

    #[test]
    fn dashboard_add_allows_only_the_expected_popup_activation_epoch() {
        assert!(super::dashboard_add_epoch_current(4, 4, false));
        assert!(!super::dashboard_add_epoch_current(4, 5, false));
        assert!(super::dashboard_add_epoch_current(4, 4, true));
        assert!(super::dashboard_add_epoch_current(4, 5, true));
        assert!(!super::dashboard_add_epoch_current(4, 6, true));
    }

    #[test]
    fn dashboard_add_cold_rebinding_requires_exact_original_mount_and_native() {
        let owner = MountOwner::default();
        let source = owner.attach();
        let destination = owner.attach();
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 12, process_id: 34, thread_id: 56 } };
        let changed = NativeWindow { identity: ForegroundIdentity { thread_id: 57, ..native.identity } };
        assert!(!source.is_current());
        assert!(destination.is_current());
        assert!(super::add_transfer_source_matches(&source, &source, native, native, true));
        assert!(!super::add_transfer_source_matches(&source, &destination, native, native, true));
        assert!(!super::add_transfer_source_matches(&source, &source, native, changed, true));
        assert!(!super::add_transfer_source_matches(&source, &source, native, native, false));
    }

    #[test]
    fn dashboard_add_name_submit_is_single_use_and_cancelled_request_cannot_submit() {
        let claim = AtomicBool::new(false);
        assert!(super::claim_add_name(&claim));
        assert!(!super::claim_add_name(&claim));
        let cancelled = AtomicBool::new(false);
        cancelled.store(true, Ordering::Release);
        assert!(!super::claim_add_name(&cancelled));
    }

    #[test]
    fn gesture_operation_settles_after_window_loss_for_exact_retained_owner() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let native = NativeWindow {
            identity: ForegroundIdentity { hwnd: 0x1234, process_id: 10, thread_id: 11 },
        };
        let receipt = GestureOperationReceipt {
            host: GestureHostReceipt {
                mount: mount.clone(),
                window: WindowId::from(23),
                native,
                popout: true,
                effect_authority: Arc::new(AtomicBool::new(true)),
                transition: 4,
                visibility_revision: 2,
            },
            generation: 9,
        };

        assert!(receipt.host.owns_window(&mount, WindowId::from(23), Some(native), 4));
        assert!(!receipt.host.owns_window(&mount, WindowId::from(23), None, 4));
        assert!(!receipt.host.owns_window(&mount, WindowId::from(24), Some(native), 4));
        let recycled = NativeWindow {
            identity: ForegroundIdentity { process_id: 12, ..native.identity },
        };
        assert!(!receipt.host.owns_window(&mount, WindowId::from(23), Some(recycled), 4));
        assert!(!receipt.host.owns_window(&mount, WindowId::from(23), Some(native), 5));

        // Window delivery can be revoked before Windows retires the HWND.
        // The already-issued operation still settles on its exact retained mount.
        receipt.host.effect_authority.store(false, Ordering::Release);
        assert!(receipt.can_settle(&mount, 4, Some(9)));
        assert!(!receipt.can_settle(&mount, 4, None));
        assert!(!receipt.can_settle(&mount, 4, Some(8)));
        assert!(!receipt.can_settle(&mount, 5, Some(9)));
        assert!(!receipt.can_settle(&MountOwner::default().attach(), 4, Some(9)));
        owner.retire();
        assert!(!receipt.can_settle(&mount, 4, Some(9)));
    }

    #[test]
    fn floating_geometry_uses_stock_mouse_gesture_size_and_limits() {
        assert_eq!(FLOATING_DEFAULT_SIZE.width, 720.0);
        assert_eq!(FLOATING_DEFAULT_SIZE.height, 420.0);
        assert_eq!(FLOATING_MIN_SIZE.width, 520.0);
        assert_eq!(FLOATING_MIN_SIZE.height, 320.0);
        assert_eq!(FLOATING_MAX_SIZE.width, 980.0);
        assert_eq!(FLOATING_MAX_SIZE.height, 760.0);
    }

    #[test]
    fn collapsed_mouse_gestures_drag_uses_visible_title_height() {
        let key = FloatingWindowKey::MouseGestures;
        let mount = MountIdentity { generation: 1, session_epoch: 17 };
        let viewport = AppliedWindowSize { width: 1000.0, height: 500.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(key, mount);
        let expanded = workspace.fitted_rect(key, FLOATING_DEFAULT_SIZE, viewport).unwrap();
        let collapsed = collapsed_geometry(expanded, viewport, true);
        let capture = workspace.reserve_capture(key, mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(
            capture,
            collapsed.fitted.x,
            collapsed.fitted.y,
            title_drag_geometry(collapsed, true),
        ));
        assert!(workspace.update_move(capture, collapsed.fitted.x, 490.0, viewport));
        assert!(workspace.finish_capture(capture));

        let after = workspace.fitted_rect(key, FLOATING_DEFAULT_SIZE, viewport).unwrap();
        let collapsed_after = collapsed_geometry(after, viewport, true);
        assert_eq!(collapsed_after.fitted.height, super::TITLE_HEIGHT);
        assert_eq!(collapsed_after.fitted.y, viewport.height - super::TITLE_HEIGHT);
        assert_eq!(after.requested.height, FLOATING_DEFAULT_SIZE.height);
    }

    #[test]
    fn editor_route_accepts_only_exact_stock_search_row() {
        let row = Action { label: "Edit mouse gestures".into(), desc: "Mouse gestures".into(), action: "mg:dialog".into(), args: None };
        assert!(current_provider("mg edit", &row, None, None));
        assert!(!current_provider("mg", &row, None, None));
        let binding = super::search_providers::MouseGestureEdit.search("mg add");
        assert_eq!(binding.len(), 1);
        assert_eq!(binding[0].action, "mg:dialog:binding");
        assert!(current_provider("mg add", &binding[0], None, None));
        assert!(!current_provider("mg edit", &binding[0], None, None));
        assert!(!current_provider("mg add", &binding[0], Some(&Default::default()), None));
        let search_disabled = std::collections::HashMap::from([("mouse_gestures".to_owned(), Vec::new())]);
        assert!(!current_provider("mg add", &binding[0], None, Some(&search_disabled)));
        let forged = Action { args: Some("unexpected".into()), ..row };
        assert!(!current_provider("mg edit", &forged, None, None));
    }

    #[cfg(windows)]
    #[test]
    fn multiline_executable_arguments_stay_runtime_supported_and_read_only() {
        use multi_launcher::mouse_gestures::db::{BindingEntry, BindingKind};
        let mut binding = BindingEntry {
            label: "Run".into(), kind: BindingKind::Execute,
            action: r"C:\Tools\app.exe".into(), args: Some("--one\n--two".into()), enabled: true,
        };
        assert!(multi_launcher::plugins::mouse_gestures::gesture_executable(&binding).is_some());
        assert!(!super::editable_executable(&binding));
        binding.args = Some("--one --two".into());
        assert!(super::editable_executable(&binding));
        binding.args = Some("--one\r--two".into());
        assert!(!super::editable_executable(&binding));
        binding.args = None;
        binding.label = "Run\napplication".into();
        assert!(multi_launcher::plugins::mouse_gestures::gesture_executable(&binding).is_some());
        assert!(!super::editable_executable(&binding));
        binding.label = "Run\rapplication".into();
        assert!(!super::editable_executable(&binding));
    }
}
