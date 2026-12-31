//! Retained capability editor for installed providers.
use super::*;
use std::borrow::Cow;
use gpui_kit::KeyUpEvent;
use multi_launcher::settings::{
    PluginMembershipError, PluginMembershipRequest, PluginMembershipSnapshot,
    PluginCapabilityLeaf, PluginCapabilitySaveRequest, PluginMembershipTarget, provider_capability_enabled,
};
use multi_launcher::settings_editor::catalog::{BuiltinPluginEditorControl, PluginEditorControlKind};
pub(super) mod host;
mod jump;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::PluginEditor;
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize =
    PreferredWindowSize { width: 540.0, height: 440.0 };
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize =
    PreferredWindowSize { width: 320.0, height: 240.0 };
const ATTACHED_TITLE_HEIGHT: f32 = 42.0;
const ATTACHED_COMPACT_TITLE: PreferredWindowSize =
    PreferredWindowSize { width: 177.0, height: ATTACHED_TITLE_HEIGHT };

pub(super) fn default_attached_size(available: AppliedWindowSize) -> PreferredWindowSize {
    PreferredWindowSize { width: available.width, height: FLOATING_DEFAULT_SIZE.height }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InitialEntry {
    pub(super) mount: floating_workspace::MountIdentity,
    pub(super) visibility_revision: u64,
}

impl InitialEntry {
    pub(super) fn matches(
        self,
        mount: Option<floating_workspace::MountIdentity>,
        visibility_revision: u64,
    ) -> bool {
        mount == Some(self.mount) && visibility_revision == self.visibility_revision
    }
}

fn plugin_mount_identity(receipt: &utility_mount::MountReceipt) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CloseDecision {
    Ignore,
    Wait,
    Close,
}

#[derive(Debug, PartialEq, Eq)]
enum MenuAction { Open, Keep, Wait, CloseAttached, ClosePopup }

fn menu_action(open: bool, pinned: bool, pending: bool, popout: bool) -> MenuAction {
    if !open { MenuAction::Open }
    else if pinned { MenuAction::Keep }
    else if pending { MenuAction::Wait }
    else if popout { MenuAction::ClosePopup }
    else { MenuAction::CloseAttached }
}

fn popup_return_allowed(closed: bool, same_session: bool, menu_active: bool, newer_focus: bool) -> bool {
    closed && same_session && !menu_active && !newer_focus
}

fn preserve_presentation_pointer_focus(button: &MouseButton, focus: host::FocusTarget) -> bool {
    *button == MouseButton::Left
        && matches!(focus, host::FocusTarget::Resize | host::FocusTarget::Filter
            | host::FocusTarget::Reload | host::FocusTarget::Exact)
}

#[derive(Clone)]
struct EditorHost {
    mount: utility_mount::MountReceipt,
    window: WindowId,
    native: NativeWindow,
    popout: bool,
    visibility: RootVisibility,
    revision: u64,
}

impl EditorHost {
    fn current(&self) -> bool {
        self.mount.is_current()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility, self.revision, Some(self.native), self.popout,
            )
    }

    fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.window == other.window
            && self.native == other.native
            && self.popout == other.popout
            && (self.popout || self.revision == other.revision)
    }
}

fn close_decision(
    mounted: Option<&utility_mount::MountReceipt>,
    requested: floating_workspace::MountIdentity,
    pending: bool,
) -> CloseDecision {
    if !mounted.is_some_and(|receipt| receipt.is_current() && plugin_mount_identity(receipt) == requested) {
        CloseDecision::Ignore
    } else if pending {
        CloseDecision::Wait
    } else {
        CloseDecision::Close
    }
}

fn receipt_is_current(
    open: bool,
    pending: bool,
    session: u64,
    request: u64,
    expected_session: u64,
    expected_request: u64,
) -> bool {
    open && pending && session == expected_session && request == expected_request
}

fn missing_maintenance_blocks_change(pending: bool, provider: &str) -> bool {
    pending && matches!(provider, "missing" | "folders" | "favorites" | "bookmarks")
}

fn editable_membership(name: &str) -> Option<PluginMembershipTarget> {
    PluginMembershipTarget::from_id(name)
}

// Capability keys are stored by provider name. A built-in name alone cannot
// identify its owner when external plugin directories were configured.
fn builtin_authoring_allowed(startup_safe: bool, uncertain: bool, pending: Option<PluginMembershipTarget>) -> bool {
    startup_safe && !uncertain && pending.is_none()
}

fn configured_plugin_directories_notice(startup_safe: bool) -> Option<&'static str> {
    (!startup_safe).then_some(
        "Built-in plugin editing is unavailable because plugin directories were configured at startup. External plugins may share built-in names. Relaunch without plugin directories to edit.",
    )
}

fn builtin_authoring_current(root: &RootWindow) -> bool {
    builtin_authoring_allowed(root.plugin_membership_startup_safe, root.plugin_membership_uncertain, root.plugin_membership_pending)
}

pub(super) fn exact_target_installed(root: &RootWindow, target: &BuiltinPluginEditorControl) -> bool {
    if !root.plugin_membership_startup_safe || root.plugin_membership_uncertain {
        return false;
    }
    editor_target_installed(root.search_catalog.providers.plugins(), &target.name, target.kind)
}

// Resolve identity before applying the visible filter, so a duplicate can never
// be made editable by filtering out its sibling's description.
fn editor_providers<'a>(
    providers: impl Iterator<Item = &'a dyn multi_launcher::plugin::Plugin>,
) -> impl Iterator<Item = &'a dyn multi_launcher::plugin::Plugin> {
    let mut unique = std::collections::BTreeMap::new();
    for provider in providers {
        unique.entry(provider.name()).and_modify(|entry| *entry = None).or_insert(Some(provider));
    }
    let mut rows = unique.into_values().flatten().filter(|provider| {
        multi_launcher::plugin::builtin_plugin_ids().contains(&provider.name())
            && (editable_membership(provider.name()).is_some()
                || provider_exposes_capability(*provider, PluginCapabilityLeaf::Search))
    }).collect::<Vec<_>>();
    rows.sort_by_cached_key(|provider| provider.name().to_lowercase());
    rows.into_iter()
}

fn editor_target_installed<'a>(
    providers: impl Iterator<Item = &'a dyn multi_launcher::plugin::Plugin>,
    name: &str, kind: PluginEditorControlKind,
) -> bool {
    editor_providers(providers.filter(|provider| provider.name() == name))
        .any(|provider| match kind {
            PluginEditorControlKind::Enabled => editable_membership(provider.name()).is_some(),
            PluginEditorControlKind::Capability(leaf) => provider_exposes_capability(provider, leaf),
        })
}

fn provider_exposes_capability(provider: &dyn multi_launcher::plugin::Plugin, leaf: PluginCapabilityLeaf) -> bool {
    editor_capabilities(provider.name()).contains(&leaf) && provider.capabilities().contains(&leaf.id())
}

fn editor_capabilities(name: &str) -> &'static [PluginCapabilityLeaf] {
    use PluginCapabilityLeaf::*;
    match name {
        "MultiManager" => &[MultiManagerWorkspaceManager, MultiManagerWindowManager, MultiManagerHotkeys],
        "folders" => &[Search, FoldersShowFullPath],
        "hotfolder" => &[HotFolderFileWatch, HotFolderAutomation],
        "timer" => &[Search, TimerCompletionDialog],
        _ => &[Search],
    }
}

// A row can outlive the start of a settings write. Keep the committed
// capability map intact until acknowledgement, including on write failure.
#[derive(Default)]
pub(super) struct PendingSearchSave(Option<String>);

impl PendingSearchSave {
    pub(super) fn pending_for(&self, name: &str) -> bool {
        self.0.as_deref() == Some(name)
    }

    fn begin(&mut self, name: &str, leaf: PluginCapabilityLeaf) {
        if leaf == PluginCapabilityLeaf::Search {
            self.0 = Some(name.to_owned());
        }
    }

    fn finish(&mut self, name: &str, leaf: PluginCapabilityLeaf) {
        if leaf == PluginCapabilityLeaf::Search && self.pending_for(name) {
            self.0 = None;
        }
    }

    pub(super) fn blocks_result(&self, result: &LauncherSearchResult) -> bool {
        self.blocks(&result.origin)
            || (self.pending_for("notes")
                && result.origin == LauncherResultOrigin::CachedCommand
                && (is_note_reload_candidate(result) || result.action.action == "note:unused_assets"))
            || (result.origin == LauncherResultOrigin::CachedCommand
                && ((self.pending_for("date_arithmetic") && super::date_search::is_cached_studio_action(&result.action))
                    || (self.pending_for("browser_tabs") && matches!(result.action.action.as_str(), "query:tab cache" | "query:tab clear"))
                    || (self.pending_for("diff") && super::diff_view::is_cached_open_action(&result.action))
                    || (self.pending_for("screenshot") && super::screenshot_countdown::is_cached_command_action(&result.action))))
    }

    fn blocks(&self, origin: &LauncherResultOrigin) -> bool {
        use LauncherResultOrigin::*;
        let Some(pending) = self.0.as_deref() else { return false };
        // Some providers replace the generic origin with a typed receipt.
        let provider = match origin {
            Provider(name) => name.as_str(),
            Missing { .. } => "missing",
            History(_) => "history",
            Omni(_) | OmniNote { .. } => "omni_search",
            CalendarJump { .. } => "calendar",
            LinkNote(_) => "link",
            Note { .. } | NoteRemove { .. } | NoteNew { .. } => "notes",
            FavoriteRemove(_) => "favorites",
            TodoEdit(_) | TodoLink(_) | TodoAdd(_) | TodoMutation(_) => "todo",
            TimerMutation(_) => "timer",
            StopwatchSearch(_) => "stopwatch",
            Saved | Indexed { .. } | CachedCommand => return false,
        };
        pending == provider
    }
}

fn capability_editable(member: bool, pending: bool) -> bool {
    member && !pending
}

fn capability_caption(leaf: PluginCapabilityLeaf) -> &'static str {
    if leaf == PluginCapabilityLeaf::FoldersShowFullPath { leaf.label() } else { leaf.id() }
}

fn filter_locked(operation: Option<PendingKind>) -> bool {
    matches!(operation, Some(PendingKind::MembershipSave | PendingKind::CapabilitySave(_)))
}

fn reveal_offset(viewport: Bounds<Pixels>, control: Bounds<Pixels>, offset: Pixels, max: Pixels) -> Pixels {
    (offset + viewport.center().y - control.center().y).clamp(-max.max(px(0.)), px(0.))
}

fn inherited_siblings(provider: &dyn multi_launcher::plugin::Plugin, leaf: PluginCapabilityLeaf) -> Vec<String> {
    let mut siblings = provider.capabilities().iter().copied()
        .filter(|cap| *cap != leaf.id() && provider_capability_enabled(None, provider.name(), cap))
        .map(str::to_owned).collect::<Vec<_>>();
    // Stock also inherits Search for providers that do not advertise a Search checkbox.
    // The store only consumes this default when the provider entry is absent.
    if leaf != PluginCapabilityLeaf::Search && !siblings.iter().any(|cap| cap == "search") {
        siblings.push("search".into());
    }
    siblings
}

pub(super) fn exact_target_available(root: &RootWindow, target: &BuiltinPluginEditorControl) -> bool {
    builtin_authoring_current(root) && exact_target_installed(root, target)
        && membership_allows_target(target, root.enabled_plugins.as_ref())
}

fn membership_allows_target(target: &BuiltinPluginEditorControl, enabled: Option<&HashSet<String>>) -> bool {
    target.kind == PluginEditorControlKind::Enabled || enabled.is_none_or(|set| set.contains(&target.name))
}

struct ExactReveal {
    target: BuiltinPluginEditorControl,
    source: (u64, u64),
    focus: FocusHandle,
    delivered: bool,
    needs_snapshot: bool,
    filter_before_reveal: SharedString,
}

fn can_transfer_reveal(
    source: (u64, u64), current: (u64, u64), delivered: bool, focused: bool,
    original_filter: &str, filter: &str,
) -> bool {
    delivered && focused && source == current && original_filter == filter
}

fn can_transfer_initial_reveal(
    source: (u64, u64), current: (u64, u64), delivered: bool, initial_entry: bool,
    original_filter: &str, filter: &str,
) -> bool {
    initial_entry && !delivered && source == current && original_filter == filter
}

pub(super) fn effective_membership(
    canonical: Option<&HashSet<String>>,
    pending: Option<PluginMembershipTarget>,
) -> Option<Cow<'_, HashSet<String>>> {
    let Some(pending) = pending else {
        return canonical.map(Cow::Borrowed);
    };
    let mut enabled = canonical.cloned().unwrap_or_else(|| {
        multi_launcher::plugin::builtin_plugin_ids()
            .iter()
            .map(|id| (*id).to_owned())
            .collect()
    });
    enabled.remove(pending.id());
    Some(Cow::Owned(enabled))
}

#[derive(Clone, Copy)]
enum PendingKind { MembershipRead, MembershipSave, CapabilitySave(PluginCapabilityLeaf) }

impl PendingKind {
    fn message(self) -> &'static str {
        match self {
            Self::MembershipRead => "Wait for the plugin membership read.",
            Self::MembershipSave => "Wait for the plugin membership save.",
            Self::CapabilitySave(PluginCapabilityLeaf::Search) => "Wait for the plugin Search capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::TimerCompletionDialog) => "Wait for the Timer completion dialog capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::MultiManagerWorkspaceManager) => "Wait for the MultiManager workspace_manager capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::MultiManagerWindowManager) => "Wait for the MultiManager window_manager capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::MultiManagerHotkeys) => "Wait for the MultiManager hotkeys capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::FoldersShowFullPath) => "Wait for the folders show full path always capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::HotFolderFileWatch) => "Wait for the hotfolder file_watch capability save.",
            Self::CapabilitySave(PluginCapabilityLeaf::HotFolderAutomation) => "Wait for the hotfolder automation capability save.",
        }
    }
}

pub(super) struct PluginEditorView {
    pub open: bool,
    pub pending: bool,
    pending_kind: Option<PendingKind>,
    root: WeakEntity<RootWindow>,
    filter: Entity<InputState>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    reload_focus: FocusHandle,
    attached_title_focus: FocusHandle,
    attached_collapsed: bool,
    return_focus: Option<FocusHandle>,
    mount_owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    transition: Option<host::Transition>,
    transition_generation: u64,
    transfer_focus: Option<host::FocusTarget>,
    scroll: ScrollHandle,
    escape_waiting_for_release: bool,
    _focus_subscriptions: Vec<Subscription>,
    session: u64,
    request: u64,
    status: Option<String>,
    membership: Option<Arc<PluginMembershipSnapshot>>,
    membership_lease: Option<Arc<AtomicBool>>,
    membership_blur: Option<Subscription>,
    membership_active: Option<Subscription>,
    membership_review: Option<u64>,
    membership_review_generation: u64,
    exact_reveal: Option<ExactReveal>,
    reveal_rows: settings_navigation::measured::SearchRows,
    jump: Option<jump::Panel>,
    control_focus: std::collections::HashMap<String, FocusHandle>,
}

impl PluginEditorView {
    pub(super) fn open(&self) -> bool { self.open }
    pub(super) fn root_handle(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    pub(super) fn popout(&self) -> bool { self.popout }
    pub(super) fn rehosting(&self) -> bool { self.rehosting }
    pub(super) fn mount(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    pub(super) fn floating_mount(&self) -> floating_workspace::MountIdentity { plugin_mount_identity(&self.mount) }
    pub(super) fn host_operation_pending(&self) -> bool { self.pending || self.membership_review.is_some() }
    pub(super) fn set_popout(&mut self, value: bool) { self.popout = value; }
    pub(super) fn set_error_from_host(&mut self, value: Option<String>) { self.status = value; }
    pub(super) fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.jump = None;
        self.rehosting = value;
        if !value {
            self.transition = None;
        }
        cx.notify();
    }

    fn effect_host(
        &self,
        root: &RootWindow,
        window: &mut Window,
        cx: &mut App,
        owner_id: EntityId,
        allow_review: bool,
    ) -> Option<EditorHost> {
        let native = self.native?;
        let id = window.window_handle().window_id();
        if !root.plugin_editor.as_ref().is_some_and(|view| view.entity_id() == owner_id)
            || !self.current_window(window)
            || !self.tracked_host(root, id, native, self.popout)
            || !window.is_window_active()
            || root.restart_admission.is_fenced()
            || window.has_active_prompt()
            || self.filter.read(cx).has_active_composition()
            || (!allow_review && window.has_active_dialog(cx))
            || (!self.popout && (
                !root.floating_workspace.is_mounted(FLOATING_KEY, plugin_mount_identity(&self.mount))
                || root.action_sheet.is_some()
                || root.context_favorite_popup.is_some()
                || root.file_menu_open
                || root.settings_menu_open
                || root.help_menu_open
            ))
        {
            return None;
        }
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let host = EditorHost {
            mount: self.mount.clone(),
            window: id,
            native,
            popout: self.popout,
            visibility,
            revision,
        };
        host.current().then_some(host)
    }

    pub(super) fn native_pending(&self, _: &App) -> bool {
        self.host_operation_pending() || self.rehosting
    }

    fn clear_review(&mut self, review: u64, cx: &mut Context<Self>) {
        if self.membership_review == Some(review) {
            self.membership_review = None;
            cx.notify();
        }
    }

    fn current_window(&self, window: &Window) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && !self.rehosting
            && self.native.is_some()
            && checked_native_window(window).ok().flatten() == self.native
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout
    }

    pub(super) fn matches_native_popup(&self, id: WindowId, native: NativeWindow) -> bool {
        self.mounted(id, true) && self.native == Some(native) && native_window_is_valid(native)
    }

    pub(super) fn set_host_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.status = error;
        cx.notify();
    }

    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.focus_handle(cx).focus(window, cx);
    }

    fn replace_host(
        &mut self,
        mount: utility_mount::MountReceipt,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        filter: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump = None;
        self.control_focus.clear();
        self.mount = mount;
        self.host = host;
        self.native = native;
        self.filter = filter;
        cx.subscribe(&self.filter, Self::filter_changed).detach();
        self._focus_subscriptions = vec![
            cx.on_focus_out(&self.focus, window, |this, _, _, cx| {
                this.retire_jump(cx);
                this.escape_waiting_for_release = false;
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.retire_jump(cx);
                    this.escape_waiting_for_release = false;
                }
            }),
        ];
        cx.notify();
    }

    pub(super) fn shutdown_host(&mut self, cx: &mut Context<Self>) {
        self.jump = None;
        self.open = false;
        self.mount_owner.retire();
        self.transition = None;
        self.membership_review = None;
        self.revoke_membership();
        self.session = self.session.wrapping_add(1).max(1);
        self.return_focus = None;
        cx.notify();
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter plugins"));
        cx.subscribe(&filter, Self::filter_changed)
            .detach();
        let focus = cx.focus_handle();
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let subscriptions = vec![
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.retire_jump(cx);
                this.escape_waiting_for_release = false
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.retire_jump(cx);
                    this.escape_waiting_for_release = false;
                }
            }),
        ];
        Self {
            open: false,
            pending: false,
            pending_kind: None,
            root,
            filter,
            focus,
            resize_focus: cx.focus_handle(),
            reload_focus: cx.focus_handle(),
            attached_title_focus: cx.focus_handle(),
            attached_collapsed: false,
            return_focus: None,
            mount_owner,
            mount,
            host: window.window_handle(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transition: None,
            transition_generation: 0,
            transfer_focus: None,
            scroll: ScrollHandle::new(),
            escape_waiting_for_release: false,
            _focus_subscriptions: subscriptions,
            session: 0,
            request: 0,
            status: None,
            membership: None,
            membership_lease: None,
            membership_blur: None,
            membership_active: None,
            membership_review: None,
            membership_review_generation: 0,
            exact_reveal: None,
            reveal_rows: Default::default(),
            jump: None,
            control_focus: Default::default(),
        }
    }
    pub(super) fn show(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (floating_workspace::MountIdentity, bool) {
        let opening = !self.open;
        if !self.open {
            self.session = self.session.wrapping_add(1).max(1);
            self.open = true;
            self.membership = None;
            self.exact_reveal = None;
            self.status = None;
            self.return_focus = return_focus;
            self.mount = self.mount_owner.attach();
            self.rebind_closed_filter(window, cx);
        }
        cx.notify();
        (plugin_mount_identity(&self.mount), opening)
    }

    pub(super) fn queue_exact_reveal(
        &mut self,
        target: BuiltinPluginEditorControl,
        cx: &mut Context<Self>,
    ) {
        self.attached_collapsed = false;
        self.jump = None;
        self.exact_reveal = Some(ExactReveal {
            target,
            source: (self.session, self.request),
            focus: cx.focus_handle(),
            delivered: false,
            needs_snapshot: true,
            filter_before_reveal: self.filter.read(cx).value(),
        });
        cx.notify();
    }

    fn exact_reveal_focused(&self, window: &Window, cx: &App) -> bool {
        self.exact_reveal.as_ref().is_some_and(|reveal| can_transfer_reveal(
            reveal.source, (self.session, self.request), reveal.delivered, reveal.focus.is_focused(window),
            reveal.filter_before_reveal.as_str(), self.filter.read(cx).value().as_str(),
        ))
    }

    fn deliver_exact_reveal(&mut self, focus: FocusHandle, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.exact_reveal.as_ref() else { return; };
        if request.delivered || request.focus != focus || request.source != (self.session, self.request) {
            return;
        }
        let owner = cx.entity_id();
        let root = self.root.clone();
        let (current, matching_snapshot) = root.update(cx, |root, cx| {
            (
                !root.plugin_editor_initial_entry_pending(self.floating_mount())
                    && self.effect_host(root, window, cx, owner, false).is_some()
                    && exact_target_available(root, &request.target),
                self.membership.as_ref().is_some_and(|snapshot| snapshot.enabled == root.enabled_plugins),
            )
        }).unwrap_or_default();
        if !current {
            return;
        }
        if !self.filter.focus_handle(cx).is_focused(window) {
            self.exact_reveal = None;
            cx.notify();
            return;
        }
        let filter = self.filter.read(cx).value();
        if filter != request.filter_before_reveal {
            self.exact_reveal = None;
            cx.notify();
            return;
        }
        if row.is_none() && !filter.is_empty() {
            if let Some(request) = &mut self.exact_reveal {
                request.filter_before_reveal = "".into();
            }
            self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
            cx.notify();
            return;
        }
        if self.pending {
            return;
        }
        if request.needs_snapshot {
            self.load_membership(window, cx);
            return;
        }
        if !matching_snapshot {
            return;
        }
        let Some(row) = row else { return; };
        focus.focus(window, cx);
        // A wrapped provider description and its capabilities can exceed the
        // viewport, so center the requested checkbox using this frame's bounds.
        if let Some(control) = self.reveal_rows.focused(&focus, window) {
            let offset = self.scroll.offset();
            let y = reveal_offset(self.scroll.bounds(), control, offset.y, self.scroll.max_offset().y);
            self.scroll.set_offset(point(offset.x, y));
        } else if let Some(item) = self.scroll.bounds_for_item(row) {
            let viewport = self.scroll.bounds();
            let centered = viewport.center().y - item.center().y;
            self.scroll.set_offset(point(self.scroll.offset().x, centered.clamp(-self.scroll.max_offset().y, px(0.0))));
        } else {
            self.scroll.scroll_to_item(row);
        }
        if let Some(request) = &mut self.exact_reveal {
            request.delivered = true;
        }
        cx.notify();
    }

    pub(super) fn floating_mount_is_current(&self, mount: floating_workspace::MountIdentity) -> bool {
        self.open && !self.popout && !self.rehosting && self.mount.is_current()
            && plugin_mount_identity(&self.mount) == mount
    }

    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            if self.attached_collapsed {
                self.attached_title_focus.focus(window, cx);
            } else {
                self.focus_host(window, cx);
            }
        }
    }

    pub(super) fn initial_entry_focus_is_current(&self, window: &Window, cx: &App) -> bool {
        if self.attached_collapsed {
            self.attached_title_focus.is_focused(window)
        } else {
            self.filter.focus_handle(cx).is_focused(window)
        }
    }

    fn toggle_attached_collapse(
        &mut self,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_mount_is_current(mount)
            || !self.current_window(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || self.native_pending(cx)
        {
            return;
        }
        self.jump = None;
        self.attached_collapsed = !self.attached_collapsed;
        if self.attached_collapsed {
            self.attached_title_focus.focus(window, cx);
        } else {
            self.focus_host(window, cx);
        }
        cx.notify();
    }
    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }
    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && self.focus.contains_focused(window, cx)
    }

    pub(super) fn pending_message(&self) -> &'static str {
        if self.rehosting {
            "Wait for Plugin Settings to finish changing windows."
        } else if self.membership_review.is_some() {
            "Finish reviewing plugin membership before closing."
        } else {
            self.pending_kind.map(PendingKind::message).unwrap_or("Wait for the plugin operation.")
        }
    }

    pub(super) fn revoke_membership(&mut self) {
        if let Some(lease) = &self.membership_lease {
            lease.store(false, Ordering::Release);
        }
    }

    pub(super) fn load_membership(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.pending {
            return;
        }
        if let Some(request) = &mut self.exact_reveal {
            request.needs_snapshot = false;
        }
        let root = self.root.clone();
        let owner_id = cx.entity_id();
        let session = self.session;
        let start = root.update(cx, |root, cx| {
            if let Some(notice) = configured_plugin_directories_notice(root.plugin_membership_startup_safe) {
                return Err(notice.to_owned());
            }
            if root.plugin_membership_uncertain {
                return Err("Plugin membership is uncertain. Close and manually relaunch to reconcile.".to_owned());
            }
            if self.effect_host(root, window, cx, owner_id, false).is_none() {
                return Err("Plugin Editor window is no longer current.".into());
            }
            let permit = root.restart_admission.admit().ok_or_else(|| "Application is closing.".to_owned())?;
            let receiver = root.settings_save_workers.begin_plugin_membership_read(root.settings_path.clone())?;
            Ok((receiver, permit))
        });
        let (receiver, permit) = match start {
            Ok(Ok(start)) => start,
            Ok(Err(error)) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
            Err(_) => return,
        };
        self.jump = None;
        self.pending = true;
        self.pending_kind = Some(PendingKind::MembershipRead);
        self.membership = None;
        self.status = Some("Reading plugin membership…".into());
        let weak = cx.entity().downgrade();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |_, cx| {
            let _permit = permit; let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let Some(view) = weak.upgrade() else { return; };
                if !root.plugin_editor.as_ref().is_some_and(|mounted| mounted.entity_id() == view.entity_id()) { return; }
                view.update(cx, |view, cx| {
                    if !view.open || !view.pending || view.session != session { return; }
                    view.pending = false;
                    view.pending_kind = None;
                    match result {
                        Ok(Ok(snapshot)) if snapshot.enabled == root.enabled_plugins && snapshot.plugin_dirs.as_ref().is_none_or(Vec::is_empty) => { view.membership = Some(Arc::new(snapshot)); view.status = None; }
                        Ok(Ok(snapshot)) if snapshot.plugin_dirs.as_ref().is_some_and(|dirs| !dirs.is_empty()) => view.status = Some("Plugin directories are configured in saved settings. Close and relaunch to reconcile plugin editing.".into()),
                        Ok(Ok(_)) => view.status = Some("Plugin membership differs from the running launcher; close and relaunch.".into()),
                        Ok(Err(error)) => view.status = Some(format!("Could not read plugin membership: {error}")),
                        Err(error) => view.status = Some(format!("Plugin membership reader ended: {error}")),
                    }
                    cx.notify();
                });
                if root.restart_status.as_deref() == Some("Wait for the plugin membership read.") { root.restart_status = None; }
                root.recover_plugin_editor_popup(cx);
            });
        }).detach();
        cx.notify();
    }

    fn toggle_membership(
        &mut self,
        plugin: PluginMembershipTarget,
        enabled: bool,
        reviewed: bool,
        session: u64,
        rendered_request: u64,
        rendered_filter: String,
        rendered_member: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || self.pending
            || self.session != session
            || self.request != rendered_request
            || self.filter.read(cx).value().to_lowercase() != rendered_filter
            || !self.owns_focus(window, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(baseline) = self.membership.clone() else {
            return;
        };
        if baseline
            .enabled
            .as_ref()
            .is_none_or(|set| set.contains(plugin.id()))
            != rendered_member
        {
            return;
        }
        let request = PluginMembershipRequest {
            plugin,
            enabled,
            reviewed_all_to_explicit: reviewed,
        };
        let desired = match baseline.propose(request) {
            Ok(desired) => desired,
            Err(PluginMembershipError::ReviewRequired) => {
                let weak = cx.entity().downgrade();
                let expected = baseline.clone();
                let owner = cx.entity_id();
                let host = self.root.update(cx, |root, cx| {
                    self.effect_host(root, window, cx, owner, false)
                }).ok().flatten();
                let Some(host) = host else { return; };
                self.membership_review_generation = self.membership_review_generation.wrapping_add(1);
                let review = self.membership_review_generation;
                self.jump = None;
                self.membership_review = Some(review);
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let close = weak.clone();
                    let cancel = weak.clone();
                    let accept = weak.clone();
                    let expected = expected.clone();
                    let host = host.clone();
                    let rendered_filter = rendered_filter.clone();
                    alert.title(Label::new("Use an explicit plugin list?"))
                        .description(Label::new(format!("All current built-in plugins will remain enabled except {}. Future installed plugins require explicit enabling. Plugin directories must be empty.", plugin.id())))
                        .confirm().close_button(true).keyboard(true)
                        .on_cancel(move |_, _, app| {
                            let _ = cancel.update(app, |view, cx| view.clear_review(review, cx));
                            true
                        })
                        .on_close(move |_, _, app| {
                            let _ = close.update(app, |view, cx| view.clear_review(review, cx));
                        })
                        .on_ok(move |_, window, app| accept.update(app, |view, cx| {
                            let owner = cx.entity_id();
                            if view.membership_review != Some(review) || view.pending || view.session != session
                                || view.request != rendered_request || view.filter.read(cx).value().to_lowercase() != rendered_filter
                                || view.membership.as_ref() != Some(&expected)
                                || !view.root.update(cx, |root, cx| {
                                    view.effect_host(root, window, cx, owner, true).is_some_and(|current| current.matches(&host))
                                }).unwrap_or(false)
                            {
                                return false;
                            }
                            view.clear_review(review, cx);
                            window.close_dialog(cx);
                            view.toggle_membership(plugin, enabled, true, session, rendered_request, rendered_filter.clone(), rendered_member, window, cx);
                            false
                        }).unwrap_or(false))
                });
                return;
            }
            Err(error) => {
                self.status = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.membership_blur = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let inactive = lease.clone();
        self.membership_active = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        }));
        self.membership_lease = Some(lease.clone());
        self.jump = None;
        self.pending = true;
        self.pending_kind = Some(PendingKind::MembershipSave);
        self.request = self.request.wrapping_add(1).max(1);
        let request_id = self.request;
        self.status = Some(format!("Saving {} Enabled…", plugin.id()));
        let root = self.root.clone();
        let owner_id = cx.entity_id();
        let start = root.update(cx, |root, cx| {
            if !builtin_authoring_current(root)
                || root.external_launch.is_pending()
                || root.enabled_plugins != baseline.enabled
                || !editor_target_installed(root.search_catalog.providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled)
            {
                return Err("Plugin membership changed or another action is pending.".to_owned());
            }
            if missing_maintenance_blocks_change(root.missing_search.maintenance_pending(), plugin.id()) {
                return Err("Wait for the saved entry removal to finish.".to_owned());
            }
            let provider_busy = match plugin {
                PluginMembershipTarget::Todo => root.todo_view.as_ref().is_some_and(|view| view.read(cx).blocks_membership_change())
                    || root.todo_list_view.as_ref().is_some_and(|view| view.read(cx).blocks_membership_change())
                    || root.todo_popup.is_some() || !root.todo_retiring.is_empty(),
                PluginMembershipTarget::Snippets => root.snippets_search.pending
                    || root.snippets_view.as_ref().is_some_and(|view| view.read(cx).blocks_membership_change())
                    || root.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open || view.read(cx).pending),
                PluginMembershipTarget::ClipboardModify => root.clipboard_modify_startup.pending
                    || root.clipboard_modify_startup.refresh_pending
                    || root.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).open),
                PluginMembershipTarget::MouseGestures => root.gesture_owner.is_none()
                    || root.dashboard_gesture_mutation_pending()
                    || root.gesture_query_execute.is_some()
                    || !root.gesture_retiring.is_empty() || !root.gesture_settings_retiring.is_empty()
                    || root.gesture_editor.as_ref().is_some_and(|view| view.read(cx).open || view.read(cx).blocks_root_close(cx))
                    || root.gesture_settings.as_ref().is_some_and(|view| view.read(cx).open() || view.read(cx).busy() || view.read(cx).rehosting()),
                PluginMembershipTarget::Bookmarks => root.bookmark_authoring.busy()
                    || root.external_launch.auxiliary_effect_pending(),
                PluginMembershipTarget::Favorites => root.result_favorites.current_mount().is_some()
                    || root.result_favorites.restart_blocker().is_some()
                    || root.context_favorite_popup.is_some(),
                PluginMembershipTarget::Folders => root.folder_authoring.busy() || root.external_drop.blocks_folder_membership_change()
                    || root.app_editor.has_folder_repair_draft()
                    || root.external_launch.auxiliary_effect_pending() || root.external_launch.usage_repair_pending(),
                PluginMembershipTarget::HotFolder => root.hotfolder_control_pending.is_some()
                    || root.hotfolder_view.as_ref().is_some_and(|view| view.read(cx).restart_blocker(cx).is_some()),
                PluginMembershipTarget::VirtualDesktop => root.settings_virtual_desktop.as_ref()
                    .is_some_and(|view| view.read(cx).busy() || view.read(cx).dirty()),
                PluginMembershipTarget::FileSearch => root.file_search_popup.is_some()
                    || !root.file_search_retiring.is_empty()
                    || root.file_search.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        view.open || view.rehosting || view.host_effect_pending(cx)
                    })
                    || root.settings_file_search.as_ref().is_some_and(|view| view.read(cx).busy() || view.read(cx).dirty()),
                PluginMembershipTarget::Shell => root.shell_editor.blocks_membership_change(),
                PluginMembershipTarget::Screenshot => root.screenshot_membership_blocked(cx),
                PluginMembershipTarget::Recording => root.recording_membership_blocked(cx),
                PluginMembershipTarget::ScreenDraw => root.screen_draw_membership_blocked(),
                PluginMembershipTarget::PasteSequences => false,
                PluginMembershipTarget::MkMacro => root.mkmacro_membership_blocked(cx),
                PluginMembershipTarget::NotificationInbox => root.inbox_membership_blocked(),
                PluginMembershipTarget::Layout => root.layout_membership_blocked(),
                PluginMembershipTarget::Diff => root.diff_membership_blocked(cx),
                PluginMembershipTarget::Notes => root.notes_membership_blocked(cx),
                // HUD commands publish through a local worker authority. Wait for
                // that work before changing Mouse membership. The settings view
                // and the separate gesture hook remain independently owned.
                PluginMembershipTarget::Stateless(multi_launcher::settings::StatelessPlugin::Mouse) => root.coordinate_hud_probe_pending,
                PluginMembershipTarget::OmniSearch => root.omni_reconciliation
                    || root.settings_omni.as_ref().is_some_and(|view| view.read(cx).busy() || view.read(cx).dirty()),
                PluginMembershipTarget::Calendar => root.calendar_membership_blocked(cx),
                PluginMembershipTarget::Network => root.settings_network.as_ref()
                    .is_some_and(|view| view.read(cx).busy() || view.read(cx).dirty()),
                PluginMembershipTarget::BrowserTabs => root.dashboard_browser_tabs_busy()
                    || root.settings_browser_tabs.as_ref().is_some_and(|view| view.read(cx).busy() || view.read(cx).dirty()),
                PluginMembershipTarget::MultiManager => root.multi_manager_view.as_ref()
                    .is_some_and(|view| view.read(cx).open || view.read(cx).blocks_close())
                    || root.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).blocks_close())
                    || root.multi_manager_paths_uncertain
                    || root.multi_manager_paths.as_ref().is_some_and(|view| {
                        view.read(cx).open || view.read(cx).blocks_close(cx)
                    }),
                _ => false,
            };
            if provider_busy {
                return Err("Close the provider editor and wait for its operations before changing membership.".to_owned());
            }
            root.favorite_effect_settings_epoch.fetch_add(1, Ordering::AcqRel);
            if plugin == PluginMembershipTarget::Snippets {
                root.snippets_search.request_epoch.fetch_add(1, Ordering::AcqRel);
                root.snippets_search.membership_epoch.fetch_add(1, Ordering::AcqRel);
            }
            let host = self.effect_host(root, window, cx, owner_id, false)
                .ok_or_else(|| "Plugin Settings window is no longer current.".to_owned())?;
            let permit = root
                .restart_admission
                .admit()
                .ok_or_else(|| "Application is closing.".to_owned())?;
            let admission = root.restart_admission.clone();
            let check_lease = lease.clone();
            let worker_host = host.clone();
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                check_lease.load(Ordering::Acquire) && !admission.is_fenced() && worker_host.current()
            });
            let paste_edit = if plugin == PluginMembershipTarget::PasteSequences {
                Some(root.reserve_paste_membership_edit(cx)?)
            } else { None };
            let macro_edit = if plugin == PluginMembershipTarget::MkMacro {
                Some(root.reserve_mkmacro_membership(request.enabled, cx)?)
            } else { None };
            root.external_launch.retire_omni_before_effect();
            if plugin == PluginMembershipTarget::SysInfo {
                root.retire_sysinfo_membership(cx);
            }
            if plugin == PluginMembershipTarget::NotificationInbox { root.notification_inbox_retirements.retire_direct(); }
            if plugin == PluginMembershipTarget::Recycle { root.recycle_clean.retire_search(); }
            if plugin == PluginMembershipTarget::System { root.external_launch.retire_system_search(); root.retire_dashboard_system_actions(); } if plugin == PluginMembershipTarget::Shell { root.shell_editor.retire(); }
            if plugin == PluginMembershipTarget::FileSearch { root.retire_file_search_membership(); }
            if plugin == PluginMembershipTarget::Notes { root.retire_notes_membership(); } if plugin == PluginMembershipTarget::OmniSearch { root.retire_omni_membership(cx); }
            if plugin == PluginMembershipTarget::Network {
                root.search_catalog.providers.network.retire_membership();
            }
            if plugin == PluginMembershipTarget::Layout {
                root.search_catalog.providers.layout.retire();
            }
            root.search_catalog.providers.processes.retire();
            if plugin == PluginMembershipTarget::Calculator { root.retire_calculator_membership(); }
            if plugin == PluginMembershipTarget::Windows { root.retire_window_search_membership(); }
            if plugin == PluginMembershipTarget::BrowserTabs { root.retire_browser_tabs_membership(); }
            root.search_catalog.providers.ip.retire();
            root.search_catalog.providers.virtual_desktop.retire();
            if plugin == PluginMembershipTarget::Media { root.external_launch.retire_media(); }
            root.external_launch.retire_task_manager();
            root.external_launch.retire_keys();
            root.revoke_data_folder();
            root.volume.revoke_session_effects();
            if plugin == PluginMembershipTarget::Timestamp { root.external_launch.retire_timestamp_copy(); } else { root.external_launch.retire_provider_copy(); }
            // Serialize the transition with mutation admission. The slot lock
            // also prevents replacing the owner while authority is revoked.
            let todo_slot = root.todo_owner.clone();
            let todo_slot_guard = if plugin == PluginMembershipTarget::Todo {
                Some(todo_slot.lock().map_err(|_| "Todo owner is unavailable.".to_owned())?)
            } else { None };
            let todo_reservation = match todo_slot_guard.as_ref().and_then(|slot| slot.as_ref()).and_then(|owner| owner.as_ref().ok()) {
                Some(owner) => Some(owner.reserve_membership_change().ok_or_else(|| "Wait for the current Todo operation to finish.".to_owned())?),
                None => None,
            };
            let hotfolder_reservation = if plugin == PluginMembershipTarget::HotFolder {
                Some(root.hotfolder_runtime.lock()
                    .map_err(|_| "Hot Folder owner is unavailable.".to_owned())?
                    .reserve_membership_change()?)
            } else { None };
            if plugin == PluginMembershipTarget::Todo {
                root.todo_membership_epoch.fetch_add(1, Ordering::AcqRel);
            }
            if plugin == PluginMembershipTarget::Calendar {
                root.calendar_membership_epoch.fetch_add(1, Ordering::AcqRel);
            }
            root.radial_runtime.invalidate_query_configuration();
            root.plugin_membership_pending = Some(plugin);
            if plugin == PluginMembershipTarget::from(multi_launcher::settings::StatelessPlugin::LegacyMacros) {
                root.legacy_macro_run.retire();
            }
            match plugin {
                PluginMembershipTarget::Stateless(multi_launcher::settings::StatelessPlugin::Mouse) => root.coordinate_commands.cancel(),
                PluginMembershipTarget::Stateless(multi_launcher::settings::StatelessPlugin::ColorPicker) => root.color_pick.cancel(),
                PluginMembershipTarget::Stateless(multi_launcher::settings::StatelessPlugin::Pinboard) => root.pinboard_host.cancel(),
                PluginMembershipTarget::Stateless(multi_launcher::settings::StatelessPlugin::Stopwatch) => root.stopwatch_search_refresh.cancel(),
                _ => {}
            }
            if plugin == PluginMembershipTarget::Missing { root.missing_search.retire(); }
            if plugin == PluginMembershipTarget::PasteSequences { root.sync_playback_shortcut_scope(); }
            if plugin == PluginMembershipTarget::VirtualDesktop { root.fence_virtual_desktop_rules(cx); }
            if plugin == PluginMembershipTarget::HotFolder { root.fence_hotfolder_membership(cx); }
            root.search_catalog.providers.fence_association_membership(plugin);
            drop(todo_reservation);
            drop(todo_slot_guard);
            if plugin == PluginMembershipTarget::MouseGestures { root.reconcile_gesture_membership(cx); }
            if plugin == PluginMembershipTarget::MultiManager {
                root.multi_manager_auto.retire();
                root.configure_multi_manager_hotkeys();
            }
            root.revoke_data_health(cx);
            root.renew_plugin_membership_projection(cx); #[cfg(windows)] { root.reconcile_mkmacro_hotkeys(cx); }
            Ok((
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
                current,
                host,
                root.search_catalog.providers.association_membership_refresh(plugin),
                hotfolder_reservation,
                paste_edit,
                macro_edit,
            ))
        });
        let (permit, workers, settings_path, current, host, association_refresh, mut hotfolder_reservation, mut paste_edit, mut macro_edit) =
            match start {
                Ok(Ok(start)) => start,
                Ok(Err(error)) => {
                    self.pending = false;
                    self.pending_kind = None;
                    self.membership_lease = None;
                    self.membership_blur = None;
                    self.membership_active = None;
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
                Err(_) => {
                    self.pending = false;
                    self.pending_kind = None;
                    self.membership_lease = None;
                    self.membership_blur = None;
                    self.membership_active = None;
                    return;
                }
            };
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                let root_current = root.update(cx, |root, cx| {
                    root.plugin_editor.as_ref().is_some_and(|mounted| mounted.entity_id() == owner_id)
                        && root.plugin_membership_pending == Some(plugin) && !root.plugin_membership_uncertain
                        && root.enabled_plugins == baseline.enabled && root.settings_path == settings_path
                        && !root.external_launch.is_pending() && !root.restart_admission.is_fenced()
                        && view.effect_host(root, window, cx, owner_id, false)
                            .is_some_and(|current| current.matches(&host))
                }).unwrap_or(false);
                if !receipt_is_current(view.open, view.pending, view.session, view.request, session, request_id)
                    || view.filter.read(cx).value().to_lowercase() != rendered_filter
                    || view.membership.as_ref() != Some(&baseline) || !lease.load(Ordering::Acquire)
                    || !focus.is_focused(window) || !view.owns_focus(window, cx) || !window.is_window_active()
                    || window.has_active_dialog(cx) || !root_current
                    || !current() {
                    drop(paste_edit.take());
                    drop(macro_edit.take());
                    view.pending = false; view.pending_kind = None; view.membership_lease = None; view.membership_blur = None; view.membership_active = None;
                    view.status = Some("Plugin membership save was superseded; try again.".into());
                    if let Some(reservation) = hotfolder_reservation.take() { reservation.restore(); }
                    let _ = root.update(cx, |root, cx| { if root.plugin_membership_pending == Some(plugin) { root.radial_runtime.invalidate_query_configuration(); if plugin == PluginMembershipTarget::Missing { root.missing_search.retire(); } if plugin == PluginMembershipTarget::Processes { root.search_catalog.providers.processes.retire(); } if plugin == PluginMembershipTarget::Calculator { root.retire_calculator_membership(); } if plugin == PluginMembershipTarget::Windows { root.retire_window_search_membership(); } if plugin == PluginMembershipTarget::BrowserTabs { root.retire_browser_tabs_membership(); } if plugin == PluginMembershipTarget::Network { root.search_catalog.providers.network.retire_membership(); } if plugin == PluginMembershipTarget::FileSearch { root.retire_file_search_membership(); } if plugin == PluginMembershipTarget::Notes { root.retire_notes_membership(); } if plugin == PluginMembershipTarget::OmniSearch { root.retire_omni_membership(cx); } if plugin == PluginMembershipTarget::Media { root.external_launch.retire_media(); } if plugin == PluginMembershipTarget::SysInfo { root.retire_sysinfo_membership(cx); } if plugin == PluginMembershipTarget::Recycle { root.recycle_clean.retire_search(); } if plugin == PluginMembershipTarget::System { root.external_launch.retire_system_search(); root.retire_dashboard_system_actions(); } if plugin == PluginMembershipTarget::Shell { root.shell_editor.retire(); } if plugin == PluginMembershipTarget::TaskManager { root.external_launch.retire_task_manager(); } if plugin == PluginMembershipTarget::Ip { root.search_catalog.providers.ip.retire(); } if plugin == PluginMembershipTarget::Timestamp { root.external_launch.retire_timestamp_copy(); } if plugin == PluginMembershipTarget::NotificationInbox { root.notification_inbox_retirements.retire_direct(); } if plugin == PluginMembershipTarget::Layout { root.search_catalog.providers.layout.retire(); } root.plugin_membership_pending = None; if plugin == PluginMembershipTarget::PasteSequences { root.sync_playback_shortcut_scope(); } if plugin == PluginMembershipTarget::VirtualDesktop { root.reconcile_virtual_desktop_rules(cx); } if plugin == PluginMembershipTarget::MouseGestures { root.reconcile_gesture_membership(cx); } root.configure_multi_manager_hotkeys(); root.renew_plugin_membership_projection(cx); #[cfg(windows)] { root.reconcile_mkmacro_hotkeys(cx); } } if root.restart_status.as_deref() == Some(PendingKind::MembershipSave.message()) { root.restart_status = None; } });
                    cx.notify(); return;
                }
                #[cfg(windows)]
                let paste_work = paste_edit.as_ref().map(|edit| edit.work());
                let macro_work = macro_edit.clone();
                let save_baseline = (*baseline).clone();
                let save_path = settings_path.clone();
                let (receiver, token) = match workers.begin_plugin_membership_route_save::<paste_sequences::runtime::PasteMembershipPublication>(move |token| {
                    if let Some(work) = macro_work {
                        return (work.save(&save_path, &save_baseline, request, token, &*current), (None, None));
                    }
                    #[cfg(windows)]
                    if let Some(work) = paste_work {
                        return work.save(&save_path, &save_baseline, request, token, &*current);
                    }
                    (multi_launcher::settings::Settings::save_plugin_membership_cancellable(
                        std::path::Path::new(&save_path), &save_baseline, request, token, || current()), (None, None))
                }) {
                    Ok(value) => value,
                    Err(error) => { drop(paste_edit.take()); drop(macro_edit.take()); if let Some(reservation) = hotfolder_reservation.take() { reservation.restore(); } view.pending = false; view.pending_kind = None; view.membership_lease = None; view.membership_blur = None; view.membership_active = None; view.status = Some(error); let _ = root.update(cx, |root, cx| { if root.plugin_membership_pending == Some(plugin) { root.radial_runtime.invalidate_query_configuration(); if plugin == PluginMembershipTarget::Missing { root.missing_search.retire(); } if plugin == PluginMembershipTarget::Processes { root.search_catalog.providers.processes.retire(); } if plugin == PluginMembershipTarget::Calculator { root.retire_calculator_membership(); } if plugin == PluginMembershipTarget::Windows { root.retire_window_search_membership(); } if plugin == PluginMembershipTarget::BrowserTabs { root.retire_browser_tabs_membership(); } if plugin == PluginMembershipTarget::Network { root.search_catalog.providers.network.retire_membership(); } if plugin == PluginMembershipTarget::FileSearch { root.retire_file_search_membership(); } if plugin == PluginMembershipTarget::Notes { root.retire_notes_membership(); } if plugin == PluginMembershipTarget::OmniSearch { root.retire_omni_membership(cx); } if plugin == PluginMembershipTarget::Media { root.external_launch.retire_media(); } if plugin == PluginMembershipTarget::SysInfo { root.retire_sysinfo_membership(cx); } if plugin == PluginMembershipTarget::Recycle { root.recycle_clean.retire_search(); } if plugin == PluginMembershipTarget::System { root.external_launch.retire_system_search(); root.retire_dashboard_system_actions(); } if plugin == PluginMembershipTarget::Shell { root.shell_editor.retire(); } if plugin == PluginMembershipTarget::TaskManager { root.external_launch.retire_task_manager(); } if plugin == PluginMembershipTarget::Ip { root.search_catalog.providers.ip.retire(); } if plugin == PluginMembershipTarget::Timestamp { root.external_launch.retire_timestamp_copy(); } if plugin == PluginMembershipTarget::NotificationInbox { root.notification_inbox_retirements.retire_direct(); } if plugin == PluginMembershipTarget::Layout { root.search_catalog.providers.layout.retire(); } root.plugin_membership_pending = None; if plugin == PluginMembershipTarget::PasteSequences { root.sync_playback_shortcut_scope(); } if plugin == PluginMembershipTarget::VirtualDesktop { root.reconcile_virtual_desktop_rules(cx); } if plugin == PluginMembershipTarget::MouseGestures { root.reconcile_gesture_membership(cx); } root.configure_multi_manager_hotkeys(); root.renew_plugin_membership_projection(cx); #[cfg(windows)] { root.reconcile_mkmacro_hotkeys(cx); } } if root.restart_status.as_deref() == Some(PendingKind::MembershipSave.message()) { root.restart_status = None; } }); cx.notify(); return; }
                };
                let expected_membership = desired.clone();
                let expected_dirs = baseline.plugin_dirs.clone();
                let task = cx.background_executor().spawn(async move {
                    let (result, publication) = match receiver.recv() {
                        Ok((result, publication)) => (Ok(result), publication),
                        Err(error) => (Err(error), (None, None)),
                    };
                    // Keep membership pending until the exact retained owner has
                    // reread the latest committed store. The owner's transaction
                    // lock serializes this read with local writes and watcher reloads.
                    if let Ok(Ok(ack)) = &result
                        && ack.snapshot.enabled.as_ref() == Some(&expected_membership)
                        && ack.snapshot.plugin_dirs == expected_dirs
                        && expected_membership.contains(plugin.id())
                        && let Some(refresh) = association_refresh
                    {
                        refresh();
                    }
                    // Starting the file watcher can read disk and register a native
                    // handle. Prepare it off the UI thread after the exact save
                    // acknowledgement, and adopt it only for the current owner.
                    let favorites = (plugin == PluginMembershipTarget::Favorites
                        && expected_membership.contains(plugin.id())
                        && matches!(&result, Ok(Ok(_)))
                        && result.as_ref().ok().and_then(|result| result.as_ref().ok())
                            .is_some_and(|ack| ack.snapshot.enabled.as_ref() == Some(&expected_membership)
                                && ack.snapshot.plugin_dirs == expected_dirs))
                        .then(multi_launcher::plugins::fav::FavPlugin::new);
                    (result, publication, favorites)
                });
                cx.spawn(async move |weak, cx| {
                    let _permit = permit;
                    let (mut result, (installation, catalog), mut favorites) = task.await;
                    let mut retired_favorites = None;
                    workers.acknowledge_boolean_preference_save(token.id());
                    let _ = root.update(cx, |root, cx| {
                        if let Some(edit) = macro_edit.take() {
                            let confirmed = match &result {
                                Ok(Ok(ack)) => ack.snapshot.enabled.as_ref() == Some(&desired)
                                    && ack.snapshot.plugin_dirs == baseline.plugin_dirs,
                                Ok(Err(PluginMembershipError::CommittedUnverified(_))) | Err(_) => false,
                                Ok(Err(_)) => true,
                            };
                            let owner_current = root.plugin_editor.as_ref().is_some_and(|view| view.entity_id() == owner_id)
                                && root.plugin_membership_pending == Some(plugin) && root.enabled_plugins == baseline.enabled
                                && root.settings_path == settings_path;
                            if !confirmed || !owner_current { edit.mark_uncertain(); }
                            drop(edit);
                        }
                        #[cfg(windows)]
                        if let Some(edit) = paste_edit.take() {
                            let catalog_current = if matches!(&result, Ok(Ok(_))) && plugin == PluginMembershipTarget::PasteSequences && request.enabled {
                                catalog.is_some_and(|catalog| root.search_catalog.providers.adopt_paste_sequence_catalog(catalog))
                            } else { true };
                            if !root.finish_paste_membership_edit(edit, if catalog_current { installation.as_ref() } else { None }, cx) {
                                result = Ok(Err(PluginMembershipError::CommittedUnverified(
                                    "Playback shortcut installation could not be adopted.".into(),
                                )));
                            }
                        }
                        #[cfg(not(windows))]
                        let _ = (&installation, &catalog);
                        let Some(view) = weak.upgrade() else { return; };
                        if !root.plugin_editor.as_ref().is_some_and(|mounted| mounted.entity_id() == view.entity_id())
                            || root.plugin_membership_pending != Some(plugin) || root.enabled_plugins != baseline.enabled
                            || root.settings_path != settings_path { return; }
                        let disposition = view.update(cx, |view, cx| {
                            if !receipt_is_current(view.open, view.pending, view.session, view.request, session, request_id)
                                || view.membership.as_ref() != Some(&baseline) { return None; }
                            view.pending = false; view.pending_kind = None; view.membership_lease = None; view.membership_blur = None; view.membership_active = None;
                            let value = match result {
                                Ok(Ok(ack)) if ack.snapshot.enabled.as_ref() == Some(&desired) && ack.snapshot.plugin_dirs == baseline.plugin_dirs => {
                                    let state = if ack.snapshot.enabled.as_ref().is_some_and(|enabled| enabled.contains(plugin.id())) { "Enabled" } else { "Disabled" };
                                    view.membership = Some(Arc::new(ack.snapshot.clone()));
                                    view.status = Some(format!("Saved {} {state}.", plugin.id()));
                                    Some(Ok(ack.snapshot.enabled))
                                }
                                Ok(Err(PluginMembershipError::CommittedUnverified(error))) => { view.membership = None; view.status = Some(format!("Membership may have changed: {error}. Close and manually relaunch.")); Some(Err(true)) }
                                Ok(Ok(_)) | Err(_) => { view.membership = None; view.status = Some("Membership acknowledgement is uncertain. Close and manually relaunch.".into()); Some(Err(true)) }
                                Ok(Err(error)) => { view.status = Some(format!("Could not save membership: {error}")); Some(Err(false)) }
                            }; cx.notify(); value
                        });
                        if let Some(disposition) = disposition {
                            let was_hotfolder_enabled = root.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("hotfolder"));
                            if root.restart_status.as_deref() == Some(PendingKind::MembershipSave.message()) { root.restart_status = None; }
                            if plugin == PluginMembershipTarget::SysInfo {
                                root.retire_sysinfo_membership(cx);
                            }
                            if plugin == PluginMembershipTarget::NotificationInbox { root.notification_inbox_retirements.retire_direct(); }
                            if plugin == PluginMembershipTarget::Recycle { root.recycle_clean.retire_search(); }
                            if plugin == PluginMembershipTarget::System { root.external_launch.retire_system_search(); root.retire_dashboard_system_actions(); } if plugin == PluginMembershipTarget::Shell { root.shell_editor.retire(); }
                            if plugin == PluginMembershipTarget::Network {
                                root.search_catalog.providers.network.retire_membership();
                            } else if let Ok(Some(enabled)) = &disposition && !enabled.contains("network") {
                                root.search_catalog.providers.network.retire();
                            }
                            if plugin == PluginMembershipTarget::Layout {
                                root.search_catalog.providers.layout.retire();
                            }
                            root.search_catalog.providers.processes.retire();
                            if plugin == PluginMembershipTarget::FileSearch { root.retire_file_search_membership(); } if plugin == PluginMembershipTarget::Notes { root.retire_notes_membership(); } if plugin == PluginMembershipTarget::OmniSearch { root.retire_omni_membership(cx); }
                            if plugin == PluginMembershipTarget::Calculator { root.retire_calculator_membership(); }
                            if plugin == PluginMembershipTarget::Windows { root.retire_window_search_membership(); }
                            if plugin == PluginMembershipTarget::BrowserTabs { root.retire_browser_tabs_membership(); }
                            root.search_catalog.providers.ip.retire();
                            root.search_catalog.providers.virtual_desktop.retire();
                            if plugin == PluginMembershipTarget::Media { root.external_launch.retire_media(); }
                            root.external_launch.retire_task_manager();
                            root.external_launch.retire_keys();
                            root.revoke_data_folder();
                            root.volume.revoke_session_effects();
                            if plugin == PluginMembershipTarget::Timestamp { root.external_launch.retire_timestamp_copy(); } else { root.external_launch.retire_provider_copy(); }
                            root.radial_runtime.invalidate_query_configuration();
                            if plugin == PluginMembershipTarget::Missing { root.missing_search.retire(); }
                            let hotfolder_committed = disposition.is_ok();
                            let hotfolder_uncertain = matches!(&disposition, Err(true));
                            match disposition { Ok(enabled) => {
                                if plugin == PluginMembershipTarget::Favorites {
                                    retired_favorites = root.search_catalog.providers.replace_favorites_watcher(favorites.take());
                                }
                                root.enabled_plugins = enabled;
                                root.plugin_membership_pending = None;
                            }, Err(true) => root.plugin_membership_uncertain = true, Err(false) => root.plugin_membership_pending = None }
                            if plugin == PluginMembershipTarget::PasteSequences { root.sync_playback_shortcut_scope(); }
                            if plugin.id() == "virtual_desktop" { root.reconcile_virtual_desktop_rules(cx); }
                            if plugin == PluginMembershipTarget::MouseGestures { root.reconcile_gesture_membership(cx); }
                            root.configure_multi_manager_hotkeys();
                            if let Some(reservation) = hotfolder_reservation.take() {
                                if hotfolder_committed {
                                    root.sync_hotfolder_runtime(was_hotfolder_enabled, reservation, cx);
                                } else if !hotfolder_uncertain {
                                    reservation.restore();
                                }
                            }
                            root.revoke_data_health(cx);
                            root.renew_plugin_membership_projection(cx); #[cfg(windows)] { root.reconcile_mkmacro_hotkeys(cx); } cx.notify();
                            root.recover_plugin_editor_popup(cx);
                        }
                    });
                    if favorites.is_some() || retired_favorites.is_some() {
                        cx.background_executor().spawn(async move {
                            drop((favorites, retired_favorites));
                        }).detach();
                    }
                }).detach();
            });
        });
        cx.notify();
    }
    fn close(&mut self, mount: floating_workspace::MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let owner_id = cx.entity_id();
        let _ = root.update(cx, |root, cx| {
            if !root.plugin_editor.as_ref().is_some_and(|view| view.entity_id() == owner_id)
                || root.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
                || !root.floating_workspace_host_is_current()
                || !root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                || window.has_active_dialog(cx)
            {
                return;
            }
            match close_decision(Some(&self.mount), mount, self.native_pending(cx)) {
                CloseDecision::Ignore => return,
                CloseDecision::Wait => {
                    self.status = Some(self.pending_message().into());
                    cx.notify();
                    return;
                }
                CloseDecision::Close => {}
            }
            let owned_focus = self.owns_focus(window, cx);
            self.jump = None;
            self.open = false;
            self.mount_owner.retire();
            self.session = self.session.wrapping_add(1).max(1);
            if root.plugin_editor_initial_entry.is_some_and(|entry| entry.mount == mount) {
                root.plugin_editor_initial_entry = None;
            }
            let return_focus = self.return_focus.take();
            root.floating_workspace.unmount(FLOATING_KEY);
            if owned_focus {
                if let Some(focus) =
                    return_focus.filter(|focus| root.focus_handle.contains(focus, window))
                {
                    focus.focus(window, cx);
                } else if root.floating_workspace.focused_window().is_some() {
                    root.focus_focused_floating_window(window, cx);
                } else {
                    root.query.focus_handle(cx).focus(window, cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: Option<bool>,
    ) -> bool {
        let contexts = window.context_stack();
        if !self.owns_focus(window, cx)
            || self.filter.read(cx).has_active_composition()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&contexts, "List")
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "AlertDialog")
        {
            return false;
        }
        if !held.unwrap_or(self.escape_waiting_for_release) {
            self.escape_waiting_for_release = true;
            self.request_close(window, cx);
        }
        true
    }

    fn save(
        &mut self,
        name: String,
        leaf: PluginCapabilityLeaf,
        baseline: bool,
        desired: bool,
        rendered_session: u64,
        rendered_request: u64,
        rendered_filter: &str,
        rendered_member: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || !capability_editable(rendered_member, self.pending)
            || baseline == desired
            || self.session != rendered_session
            || self.request != rendered_request
            || self.filter.read(cx).value().to_lowercase() != rendered_filter
        {
            return;
        }
        let root = self.root.clone();
        let owner_id = cx.entity_id();
        let start = root.update(cx, |root, root_cx| {
            if !builtin_authoring_current(root) {
                return Err("Plugin ownership is unavailable or changing. Reload membership before editing.".to_owned());
            }
            if self.effect_host(root, window, root_cx, owner_id, false).is_none() {
                return Err("Plugin Settings is no longer the active window.".to_owned());
            }
            if name == "mouse" && root.coordinate_hud_probe_pending {
                return Err("Wait for the current Mouse command to finish.".to_owned());
            }
            let mut providers = root
                .search_catalog
                .providers
                .plugins()
                .filter(|provider| provider.name() == name);
            let Some(provider) = providers.next() else {
                return Err("Plugin catalog changed. Try again.".to_owned());
            };
            if providers.next().is_some()
                || !provider_exposes_capability(provider, leaf)
                || !matches_filter(provider.name(), provider.description(), rendered_filter)
                || root
                    .enabled_plugins
                    .as_ref()
                    .is_none_or(|plugins| plugins.contains(&name))
                    != rendered_member
                || provider_capability_enabled(root.enabled_capabilities.as_ref(), &name, leaf.id())
                    != baseline
            {
                return Err("Plugin selection changed. Try again.".to_owned());
            }
            let permit = root
                .restart_admission
                .admit()
                .ok_or_else(|| "Application is closing.".to_owned())?;
            if root.pending_search_save.0.is_some() {
                return Err("Wait for the plugin Search capability save.".to_owned());
            }
            if missing_maintenance_blocks_change(root.missing_search.maintenance_pending(), &name) {
                return Err("Wait for the saved entry removal to finish.".to_owned());
            }
            let request = PluginCapabilitySaveRequest {
                provider: name.clone(),
                leaf,
                inherited_enabled_siblings: inherited_siblings(provider, leaf),
                expected_baseline: baseline,
                desired,
            };
            drop(providers);
            // An admitted Todo write must finish before Search authority
            // changes. Revoke queued receipts before releasing the reservation.
            let todo_search = name == "todo" && leaf == PluginCapabilityLeaf::Search;
            let todo_slot = root.todo_owner.clone();
            let slot = if todo_search {
                Some(todo_slot.try_lock().map_err(|_| "Wait for the Todo owner to finish.".to_owned())?)
            } else { None };
            let reservation = match slot.as_ref().and_then(|slot| slot.as_ref()).and_then(|owner| owner.as_ref().ok()) {
                Some(owner) => Some(owner.reserve_membership_change().ok_or_else(|| "Wait for the current Todo operation to finish.".to_owned())?),
                None => None,
            };
            let receiver = root
                .settings_save_workers
                .begin_plugin_capability_save(root.settings_path.clone(), request)?;
            root.pending_search_save.begin(&name, leaf);
            if todo_search {
                root.todo_membership_epoch.fetch_add(1, Ordering::AcqRel);
            }
            drop(reservation);
            drop(slot);
            root.favorite_effect_settings_epoch.fetch_add(1, Ordering::AcqRel);
            if name == "processes" {
                root.search_catalog.providers.processes.retire();
            }
            if name == "ip" {
                root.search_catalog.providers.ip.retire();
            }
            if name == "virtual_desktop" {
                root.search_catalog.providers.virtual_desktop.retire();
            }
            if name == "media" {
                root.external_launch.retire_media();
            }
            if name == "task_manager" {
                root.external_launch.retire_task_manager();
            }
            if name == "keys" {
                root.external_launch.retire_keys();
            }
            if name == "data" {
                root.revoke_data_folder();
            }
            if name == "volume" {
                root.volume.revoke_session_effects();
            }
            if name == "macros" {
                root.legacy_macro_run.retire();
            }
            match name.as_str() {
                "mouse" => root.coordinate_commands.cancel(),
                "color_picker" => root.color_pick.cancel(),
                "pinboard" => root.pinboard_host.cancel(),
                "stopwatch" => root.stopwatch_search_refresh.cancel(),
                _ => {}
            }
            if matches!(name.as_str(), "timestamp" | "ip") {
                root.external_launch.retire_provider_copy();
            }
            Ok::<_, String>((
                receiver,
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            ))
        });
        let (receiver, permit, workers, settings_path) = match start {
            Ok(Ok(start)) => start,
            Ok(Err(error)) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
            Err(_) => return,
        };
        self.jump = None;
        self.pending = true;
        let pending = PendingKind::CapabilitySave(leaf);
        self.pending_kind = Some(pending);
        self.status = Some(format!("Saving {name} {}…", leaf.label()));
        self.request = self.request.wrapping_add(1).max(1);
        let (session, request) = (self.session, self.request);
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err(multi_launcher::settings::PluginCapabilityError::Store(
                            "Settings writer ended without an acknowledgement.".to_owned(),
                        ));
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let refresh = if matches!(
                &result,
                Err(multi_launcher::settings::PluginCapabilityError::Conflict { .. })
            ) {
                match workers.begin_plugin_capability_read(settings_path, name.clone(), leaf) {
                    Ok(receiver) => loop {
                        match receiver.try_recv() {
                            Ok(result) => break result.ok(),
                            Err(TryRecvError::Disconnected) => break None,
                            Err(TryRecvError::Empty) => {
                                cx.background_executor()
                                    .timer(Duration::from_millis(20))
                                    .await
                            }
                        }
                    },
                    Err(_) => None,
                }
            } else {
                None
            };
            let _ = root.update(cx, |root, cx| {
                root.pending_search_save.finish(&name, leaf);
                // A completed or canceled capability write ends the old settings
                // epoch even when the canonical map did not change.
                root.favorite_effect_settings_epoch.fetch_add(1, Ordering::AcqRel);
                let Some(view) = owner.upgrade() else {
                    return;
                };
                if !root
                    .plugin_editor
                    .as_ref()
                    .is_some_and(|mounted| mounted.entity_id() == view.entity_id())
                {
                    return;
                }
                let committed = view.update(cx, |view, cx| {
                    if !receipt_is_current(
                        view.open,
                        view.pending,
                        view.session,
                        view.request,
                        session,
                        request,
                    ) {
                        return None;
                    }
                    view.pending = false;
                    view.pending_kind = None;
                    match result {
                        Ok(ack)
                            if ack.snapshot.capability_enabled == desired
                                && provider_capability_enabled(
                                    ack.snapshot.capabilities.as_ref(),
                                    &name,
                                    leaf.id(),
                                ) == desired =>
                        {
                            view.status = Some(format!("Saved {name} {}.", leaf.label()));
                            cx.notify();
                            Some(ack.snapshot.capabilities)
                        }
                        Ok(_) => {
                            view.status = Some(
                                "Settings acknowledgement did not match the requested value."
                                    .into(),
                            );
                            cx.notify();
                            None
                        }
                        Err(error) => {
                            view.status = Some(format!("Could not save {name} {}: {error}", leaf.label()));
                            cx.notify();
                            refresh.map(|snapshot| snapshot.capabilities)
                        }
                    }
                });
                if root.restart_status.as_deref()
                    == Some(pending.message())
                    || root.restart_status.as_deref()
                        == Some("A plugin Search capability save is still pending.")
                {
                    root.restart_status = None;
                }
                if let Some(map) = committed {
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "sysinfo") {
                        root.revoke_cpu_list(cx);
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "network") {
                        root.search_catalog.providers.network.retire();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "layout") {
                        root.search_catalog.providers.layout.retire();
                    }
                    if root.enabled_capabilities != map {
                        root.search_catalog.providers.processes.retire();
                        root.search_catalog.providers.ip.retire();
                        root.search_catalog.providers.virtual_desktop.retire();
                        root.external_launch.retire_media();
                        root.external_launch.retire_task_manager();
                        root.external_launch.retire_keys();
                        root.revoke_data_folder();
                        root.volume.revoke_session_effects();
                        root.external_launch.retire_provider_copy();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "macros") {
                        root.legacy_macro_run.retire();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "mouse") {
                        root.coordinate_commands.cancel();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "color_picker") {
                        root.color_pick.cancel();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "pinboard") {
                        root.pinboard_host.cancel();
                    }
                    if !multi_launcher::settings::provider_search_capability_enabled(map.as_ref(), "stopwatch") {
                        root.stopwatch_search_refresh.cancel();
                    }
                    if root.enabled_capabilities != map { root.radial_runtime.invalidate_query_configuration(); }
                    if root.enabled_capabilities != map {
                        root.favorite_effect_settings_epoch.fetch_add(1, Ordering::AcqRel);
                    }
                    root.enabled_capabilities = map;
                    root.revoke_data_health(cx);
                    root.sync_playback_shortcut_scope();
                    root.configure_multi_manager_hotkeys();
                    root.revalidate_note_remove_provider();
                    if !multi_launcher::settings::provider_search_capability_enabled(
                        root.enabled_capabilities.as_ref(),
                        "MultiManager",
                    ) {
                        root.cancel_multi_manager_capture(cx);
                    }
                    let query = root.query.read(cx).value().to_string();
                    root.refresh_launcher_results_with_viewport(query, false, cx);
                    cx.notify();
                }
                root.recover_plugin_editor_popup(cx);
            });
        })
        .detach();
        cx.notify();
    }
}

type EditorRow = (String, String, Vec<(PluginCapabilityLeaf, bool)>, bool);

fn matches_filter(name: &str, description: &str, lowercase_filter: &str) -> bool {
    name.to_lowercase().contains(lowercase_filter)
        || description.to_lowercase().contains(lowercase_filter)
}

fn editor_rows(root: &RootWindow, filter: &str) -> Vec<EditorRow> {
    editor_providers(root.search_catalog.providers.plugins())
        .filter(|provider| matches_filter(provider.name(), provider.description(), filter))
        .map(|provider| {
            let name = provider.name();
            let capabilities = editor_capabilities(name).iter().copied()
                .filter(|&leaf| provider_exposes_capability(provider, leaf))
                .map(|leaf| (leaf, provider_capability_enabled(
                    root.enabled_capabilities.as_ref(), name, leaf.id(),
                )))
                .collect::<Vec<_>>();
            let member = root
                .enabled_plugins
                .as_ref()
                .is_none_or(|plugins| plugins.contains(name));
            (name.to_owned(), provider.description().to_owned(), capabilities, member)
        })
        .collect::<Vec<_>>()
}

impl Render for PluginEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rehosting {
            return div().size_full().track_focus(&self.focus).into_any_element();
        }
        let query = self.filter.read(cx).value().to_lowercase();
        let session = self.session;
        let rendered_request = self.request;
        let (rows, authoring, directories_notice) = self.root.upgrade().map(|root| {
            let root = root.read(cx);
            (editor_rows(root, &query), builtin_authoring_current(root),
                configured_plugin_directories_notice(root.plugin_membership_startup_safe))
        }).unwrap_or_default();
        self.reveal_rows = Default::default();
        let publisher = self.prepare_jump(&rows, cx);
        if let Some(request) = self.exact_reveal.as_ref()
            && !request.delivered && window.is_window_active()
            && (!query.is_empty() || (!self.pending && (request.needs_snapshot || self.membership.is_some())))
        {
            let row = rows.iter().position(|(name, _, _, _)| name == &request.target.name);
            let focus = request.focus.clone();
            let weak = cx.entity().downgrade();
            window.on_next_frame(move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.deliver_exact_reveal(focus, row, window, cx));
            });
        }
        let palette = appearance::current(cx).palette;
        let items = rows
            .into_iter()
            .map(|(name, description, capabilities, member)| {
                let controls = capabilities.into_iter().map(|(leaf, enabled)| {
                    let target = name.clone();
                    let rendered_filter = query.clone();
                    let owner = cx.entity().downgrade();
                    let id = SharedString::from(format!("plugin-editor-{}-{name}", leaf.id()));
                    let control = Checkbox::new(id)
                        .checked(enabled)
                        .tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(leaf.id())).into()
                        })
                        .disabled(!authoring || !capability_editable(member, self.pending))
                        .accessibility_label(format!("{name} {}", leaf.label()))
                        .self_start()
                        .rounded(px(4.0)).border_1().border_color(gpui::transparent_black())
                        .focus(|style| style.border_color(appearance::to_hsla(palette.focus)))
                        .on_change(move |state, _, window, app| {
                            let _ = owner.update(app, |view, cx| {
                                view.save(
                                    target.clone(),
                                    leaf,
                                    enabled,
                                    state == CheckboxState::Checked,
                                    session,
                                    rendered_request,
                                    &rendered_filter,
                                    member,
                                    window,
                                    cx,
                                )
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center().gap_1()
                                .child(
                                    CheckboxIndicator::new()
                                        .checked(enabled)
                                        .size(px(16.0)).rounded(px(4.0))
                                        .flex().text_size(px(12.0)).line_height(px(14.0))
                                        .border_1()
                                        .border_color(appearance::to_hsla(palette.control_border))
                                        .items_center().justify_center()
                                        .child(if enabled { "✓" } else { "" }),
                                )
                                .child(Label::new(capability_caption(leaf)).text_size(px(14.0))),
                        );
                    self.jump_checkbox(control, &name, PluginEditorControlKind::Capability(leaf), cx)
                }).map(|control| div().min_h(px(32.0)).flex().items_center().child(control))
                    .collect::<Vec<_>>();
                let plugin = editable_membership(&name);
                let membership = self.membership.clone();
                let membership_control = plugin.map(|plugin| {
                    let target = cx.entity().downgrade();
                    let expected = membership.clone();
                    let rendered_filter = query.clone();
                    let checked = membership.as_ref().map_or(member, |snapshot| {
                        snapshot
                            .enabled
                            .as_ref()
                            .is_none_or(|set| set.contains(plugin.id()))
                    });
                    let control = Checkbox::new(SharedString::from(format!(
                        "plugin-editor-enabled-{}",
                        plugin.id()
                    )))
                    .checked(checked)
                    .disabled(!authoring || self.pending || membership.is_none())
                    .accessibility_label(format!("{} Enabled", plugin.id()))
                    .rounded(px(4.0)).border_1().border_color(gpui::transparent_black())
                    .focus(|style| style.border_color(appearance::to_hsla(palette.focus)))
                    .on_change(move |state, _, window, app| {
                        let _ = target.update(app, |view, cx| {
                            if view.membership == expected {
                                view.toggle_membership(
                                    plugin,
                                    state == CheckboxState::Checked,
                                    false,
                                    session,
                                    rendered_request,
                                    rendered_filter.clone(),
                                    member,
                                    window,
                                    cx,
                                );
                            }
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                CheckboxIndicator::new()
                                    .checked(checked)
                                    .size(px(16.0))
                                    .flex().text_size(px(12.0)).line_height(px(14.0))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(appearance::to_hsla(palette.control_border))
                                    .when(checked, |indicator| {
                                        indicator
                                            .bg(appearance::to_hsla(palette.accent))
                                            .text_color(appearance::to_hsla(palette.primary_text))
                                    })
                                    .items_center()
                                    .justify_center()
                                    .child(if checked { "✓" } else { "" }),
                            )
                            .child(Label::new(name.clone()).text_size(px(14.0))),
                    );
                    self.jump_checkbox(control, &name, PluginEditorControlKind::Enabled, cx)
                });
                div()
                    .id(SharedString::from(format!("plugin-editor-row-{name}")))
                    .flex().flex_col().flex_shrink_0().min_w_0()
                    .child(div().flex().flex_wrap().items_center().gap_x(px(4.0))
                        .min_h(px(32.0)).min_w_0()
                        .when_some(membership_control, |row, control| row.child(control))
                        .when(plugin.is_none(), |row| row.child(Label::new(name.clone()).text_size(px(14.0))))
                        .child(Label::new(description).text_size(px(14.0)).min_w_0().max_w_full().whitespace_normal()))
                    .when(!controls.is_empty(), |row| row.child(div().ml(px(9.0)).pl(px(8.0)).border_l_1()
                        .border_color(appearance::to_hsla(palette.control_border))
                        .min_h(px(32.0)).flex().flex_col().children(controls)))
                    .when(name == "web_search", |row| row.child(
                        Label::new("Explicit g searches remain available when Enabled is off; Search controls them separately.")
                            .w_full()
                            .min_w(px(0.0))
                            .whitespace_normal(),
                    ))
            })
            .collect::<Vec<_>>();
        div()
            .id("plugin-editor-pane")
            .role(Role::Group)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap_y(px(6.0))
            .w_full()
            .p(px(8.0))
            .when(self.popout, |pane| {
                pane.h_full()
                    .track_focus(&self.focus)
                    .key_context("PluginEditorPane")
                    .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                        if view.handle_escape(window, cx, None) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_key_up(cx.listener(|view, event: &KeyUpEvent, _, _| {
                        if event.keystroke.key == "escape" {
                            view.escape_waiting_for_release = false;
                        }
                    }))
            })
            .child(div().flex().self_start()
                // Keep the source control focused while requesting a host change.
                .capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    if preserve_presentation_pointer_focus(&event.button, view.capture_transfer_focus(window, cx)) {
                        window.prevent_default();
                    }
                })).child(
                self.jump_presentation(Button::new(if self.popout { "plugin-editor-dock" } else { "plugin-editor-popout" })
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .small().h(px(28.0))
                    .disabled(self.native_pending(cx))
                    .on_click(cx.listener(|view, _, window, cx| view.native_rehost(window, cx))), cx),
            ))
            .child(div().w_full().h(px(1.0)).bg(appearance::to_hsla(palette.control_border)))
            .child(Label::new("Plugins:").text_size(px(14.0)))
            .child(div().flex().flex_wrap().items_center().gap_1()
                .child(Label::new("Filter:").text_size(px(14.0)))
                .child(div().w(px(280.0)).max_w_full()
                    .child(self.jump_wrap(Input::new(&self.filter).small().h(px(24.0))
                        .disabled(filter_locked(self.pending_kind)).aria_label("Filter plugins"), "filter", cx))))
            .child(
                div()
                    .id("plugin-editor-rows")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .max_h(px(200.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(items),
            )
            .child(div().flex().flex_col().items_start().gap_1().w_full().min_w_0()
                .child(self.jump_reload(Button::new("plugin-editor-reload-membership")
                    .label("Reload membership")
                    .small()
                    .disabled(self.pending)
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.owns_focus(window, cx)
                            && window.is_window_active()
                            && !window.has_active_dialog(cx)
                        {
                            view.load_membership(window, cx);
                        }
                    })), cx))
                .when_some(self.status.clone(), |row, status| {
                    row.child(Label::new(status).w_full().min_w_0().whitespace_normal())
                })
                .when_some(directories_notice.filter(|notice| self.status.as_deref() != Some(*notice)), |row, notice| {
                    row.child(Label::new(notice).w_full().min_w_0().whitespace_normal())
                }))
            .children(publisher)
            .into_any_element()
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.plugin_editor.clone()?;
    let mount = plugin_mount_identity(&view.read(cx).mount);
    if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
        return None;
    }
    let available = root.floating_workspace.client_viewport_for(FLOATING_KEY)
        .or(root.root_body_viewport)
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let collapsed = view.read(cx).attached_collapsed;
    let preferred = root.floating_workspace.preferred_size(FLOATING_KEY, default_attached_size(available));
    let fitted = root.floating_workspace.fit_client_window_with_compact_title(
        FLOATING_KEY,
        preferred,
        collapsed.then_some(ATTACHED_COMPACT_TITLE),
    )?;
    let capture = |root: &mut RootWindow, kind| Some(FloatingWorkspacePointerPayload {
        capture: root.floating_workspace.reserve_capture(FLOATING_KEY, mount, kind)?,
        resize: None,
        geometry: fitted,
    });
    let move_drag = capture(root, floating_workspace::PointerKind::Move)?;
    let resize_drag = capture(root, floating_workspace::PointerKind::Resize)?;
    Some(AttachedFrame {
        root: cx.weak_entity(),
        view,
        mount,
        fitted,
        workspace_origin: root.root_scroll.bounds().origin,
        collapsed,
        move_drag,
        resize_drag,
        metrics,
        palette,
    }.into_any_element())
}

impl RootWindow {
    pub(super) fn toggle_plugin_editor_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = window.window_handle().window_id();
        if !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|host| host.window_id() != source)
            || window.has_active_prompt() || window.has_active_dialog(cx)
        {
            return;
        }
        let action = self.plugin_editor.as_ref().map_or(MenuAction::Open, |view| {
            let editor = view.read(cx);
            menu_action(editor.open, self.plugin_editor_pinned, editor.native_pending(cx), editor.popout)
        });
        match action {
            MenuAction::Open => {
                if self.file_menu_open { self.root_menu_action_routed_focus = true; }
                self.open_plugin_editor(window, cx);
                return;
            }
            MenuAction::Keep => return,
            MenuAction::Wait => {
                if let Some(view) = &self.plugin_editor {
                    view.update(cx, |editor, cx| {
                        editor.status = Some(editor.pending_message().into());
                        cx.notify();
                    });
                }
                return;
            }
            MenuAction::CloseAttached | MenuAction::ClosePopup => {}
        }
        let Some(view) = self.plugin_editor.clone() else { return; };
        let editor = view.read(cx);
        let receipt = editor.mount.clone();
        let host = editor.host;
        let popout = action == MenuAction::ClosePopup;
        let launcher = window.window_handle();
        let issued_focus = window.focused(cx);
        let return_focus = self.root_menu_previous_focus.clone().into_iter()
            .chain(editor.return_focus.clone())
            .find(|focus| focus != &self.focus_handle && self.focus_handle.contains(focus, window));
        let session = editor.session;
        if !popout && self.root_menu_previous_focus.as_ref().is_some_and(|focus| editor.focus.contains(focus, window)) {
            self.root_menu_previous_focus = editor.return_focus.clone()
                .filter(|focus| self.focus_handle.contains(focus, window))
                .or_else(|| Some(self.query.focus_handle(cx)));
        }
        // Close uses the owning window and updates the root. Release the menu's
        // root borrow first, then revalidate both the launcher and the editor.
        let root = cx.weak_entity();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        window.defer(cx, move |window, app| {
            let Some(root) = root.upgrade() else { return; };
            if window.has_active_prompt() || window.has_active_dialog(app) { return; }
            let root = root.read(app);
            let editor = view.read(app);
            if root.plugin_editor_pinned || !root.floating_workspace_host_is_current()
                || root.root_visibility.request_revision.load(Ordering::Acquire) != revision
                || root.root_window.is_none_or(|handle| handle.window_id() != source)
                || root.plugin_editor.as_ref().is_none_or(|current| current.entity_id() != view.entity_id())
                || !receipt.matches(&editor.mount) || !editor.mounted(host.window_id(), popout)
                || editor.native_pending(app)
            {
                return;
            }
            if popout {
                let owner = editor.root.clone();
                let editor_id = view.entity_id();
                let _ = update_kit_window_content(host, &view, app, |editor, window, cx| {
                    if !window.has_active_prompt() && editor.native_close_current(host.window_id(), cx) {
                        // Native shutdown clears the editor's origin. Return only after
                        // the guarded close succeeds, without taking focus from a newer owner.
                        editor.request_popup_close(window, cx, move |app| {
                            let _ = launcher.update(app, |_, window, app| {
                                if !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(app) {
                                    return;
                                }
                                let Some(owner) = owner.upgrade() else { return; };
                                let root = owner.read(app);
                                if !root.floating_workspace_host_is_current()
                                    || root.root_visibility.request_revision.load(Ordering::Acquire) != revision
                                    || root.root_window.is_none_or(|host| host.window_id() != source)
                                {
                                    return;
                                }
                                let Some(view) = root.plugin_editor.as_ref().filter(|view| view.entity_id() == editor_id) else { return; };
                                let editor = view.read(app);
                                let newer_focus = window.focused(app).is_some_and(|focus| {
                                    Some(&focus) != issued_focus.as_ref() && focus != root.focus_handle
                                        && root.focus_handle.contains(&focus, window)
                                });
                                if !popup_return_allowed(
                                    !editor.open,
                                    editor.session == session.wrapping_add(1).max(1),
                                    root.file_menu_open || root.settings_menu_open || root.help_menu_open,
                                    newer_focus,
                                ) { return; }
                                let target = return_focus.filter(|focus| root.focus_handle.contains(focus, window))
                                    .unwrap_or_else(|| root.query.focus_handle(app));
                                target.focus(window, app);
                            });
                        });
                    }
                });
            } else if host.window_id() == source {
                view.update(app, |editor, cx| editor.request_close(window, cx));
            }
        });
    }

    fn reconcile_gesture_membership(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.gesture_owner.clone() else { return; };
        let enabled = !self.plugin_membership_uncertain
            && self.plugin_membership_pending != Some(PluginMembershipTarget::MouseGestures)
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("mouse_gestures"));
        let ticket = owner.begin_membership_transition();
        let Some(permit) = self.restart_admission.admit() else { return; };
        cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.reconcile_membership(ticket, enabled);
        }).detach();
    }

    pub(super) fn route_plugin_editor_resize_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.plugin_editor.clone() else { return false; };
        let state = view.read(cx);
        if !state.owns_focus(window, cx) {
            return false;
        }
        let collapsed = state.attached_collapsed;
        let mount = plugin_mount_identity(&state.mount);
        if self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
            && self.floating_workspace_host_is_current()
            && !window.has_active_dialog(cx)
            && self.floating_workspace.raise(FLOATING_KEY)
        {
            if !collapsed {
                view.update(cx, |view, cx| view.focus_resize_handle(window, cx));
            }
            cx.notify();
        }
        true
    }
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<PluginEditorView>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    collapsed: bool,
    move_drag: FloatingWorkspacePointerPayload,
    resize_drag: FloatingWorkspacePointerPayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone().update(app, |root, cx| {
            root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
                .then(|| self.frame(window, cx))
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(self, window: &Window, cx: &mut Context<RootWindow>) -> AnyElement {
        let Self { view, mount, fitted, workspace_origin, collapsed, move_drag, resize_drag, metrics, palette, .. } = self;
        let move_down = move_drag.clone();
        let resize_down = resize_drag.clone();
        let close = view.downgrade();
        let collapse = view.downgrade();
        let busy = view.read(cx).native_pending(cx);
        let escape_action = view.downgrade();
        let escape_down = view.downgrade();
        let escape_up = view.downgrade();
        let focus = view.read(cx).focus.clone();
        let resize_focus = view.read(cx).resize_focus.clone();
        let focused = view.read(cx).owns_focus(window, cx);
        let title = div()
            .id("plugin-editor-titlebar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(ATTACHED_TITLE_HEIGHT))
            .px(px(4.0))
            .bg(appearance::to_hsla(if focused { palette.control_active_fill } else { palette.panel_surface }))
            .child(Button::new("plugin-editor-collapse")
                .label(if collapsed { "▶" } else { "▼" })
                .accessibility_label(if collapsed { "Expand Plugin Settings" } else { "Collapse Plugin Settings" })
                .small().ghost().w(px(28.0)).px_0()
                .track_focus(&view.read(cx).attached_title_focus)
                .disabled(busy)
                .on_click(move |_, window, app| {
                    let _ = collapse.update(app, |view, cx| view.toggle_attached_collapse(mount, window, cx));
                }))
            .child(div()
                .id("plugin-editor-title-drag")
                .role(Role::Group)
                .aria_label("Plugin Settings title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(&move_down, event.position, window, cx);
                    cx.stop_propagation();
                }))
                .on_drag(move_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Plugin Settings").text_size(px(metrics.heading_text_size))))
            .child(Button::new("plugin-editor-close")
                .label("×").accessibility_label("Close Plugin Settings")
                .small().ghost().w(px(28.0)).px_0()
                .tab_stop(true)
                .on_click(move |_, window, app| {
                    let _ = close.update(app, |view, cx| view.close(mount, window, cx));
                }));
        let resize = div()
            .id("plugin-editor-resize")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Plugin Settings window")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(&resize_down, event.position, window, cx);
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
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
        floating_workspace::floating_frame(
            "plugin-editor-floating-frame".into(),
            "Plugin Settings floating window",
            fitted.relative_to(workspace_origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(if focused { palette.focus } else { palette.control_border }),
            metrics.corner_radius,
            title,
            div().relative().flex().flex_col().flex_1().min_h(px(0.0))
                .when(!collapsed, |body| body.child(view).child(resize)),
        )
        .track_focus(&focus)
        .key_context("PluginEditorPane")
        .capture_action(move |_: &gpui_kit::base::input::Escape, window, app| {
            let _ = escape_action.update(app, |view, cx| {
                if view.floating_mount_is_current(mount) && view.handle_escape(window, cx, None) {
                    cx.stop_propagation();
                }
            });
        })
        .capture_key_down(move |event: &KeyDownEvent, window, app| {
            if event.keystroke.key != "escape" || event.keystroke.modifiers != Modifiers::default() {
                return;
            }
            let _ = escape_down.update(app, |view, cx| {
                if view.floating_mount_is_current(mount) && view.handle_escape(window, cx, Some(event.is_held)) {
                    cx.stop_propagation();
                }
            });
        })
        .capture_key_up(move |event: &KeyUpEvent, _, app| {
            if event.keystroke.key == "escape" {
                let _ = escape_up.update(app, |view, _| {
                    if view.floating_mount_is_current(mount) {
                        view.escape_waiting_for_release = false;
                    }
                });
            }
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn plugin_editor_presentation_preserves_supported_pointer_focus_only() {
        use super::{MouseButton, host::FocusTarget::*, preserve_presentation_pointer_focus};
        for focus in [Resize, Filter, Reload, Exact] {
            assert!(preserve_presentation_pointer_focus(&MouseButton::Left, focus));
            assert!(!preserve_presentation_pointer_focus(&MouseButton::Right, focus));
        }
        for focus in [Panel, InitialExact] {
            assert!(!preserve_presentation_pointer_focus(&MouseButton::Left, focus));
        }
    }

    #[test]
    fn plugin_editor_builtin_authoring_requires_unambiguous_stable_ownership() {
        use super::{builtin_authoring_allowed, PluginMembershipTarget};
        assert!(builtin_authoring_allowed(true, false, None));
        assert!(!builtin_authoring_allowed(false, false, None));
        assert!(!builtin_authoring_allowed(true, true, None));
        assert!(!builtin_authoring_allowed(true, false, Some(PluginMembershipTarget::Calculator)));
    }

    #[test]
    fn configured_plugin_directories_explain_disabled_editing() {
        use super::{builtin_authoring_allowed, configured_plugin_directories_notice};
        assert!(configured_plugin_directories_notice(true).is_none());
        assert!(!builtin_authoring_allowed(false, false, None));
        let notice = configured_plugin_directories_notice(false).unwrap();
        assert!(notice.contains("plugin directories"));
        assert!(notice.contains("External plugins may share built-in names"));
        assert!(notice.contains("Relaunch"));
    }

    #[test]
    fn missing_maintenance_fences_only_related_providers_until_publication() {
        use super::{PluginMembershipTarget::*, missing_maintenance_blocks_change};
        for plugin in [Missing, Folders, Favorites, Bookmarks] {
            assert!(missing_maintenance_blocks_change(true, plugin.id()));
            assert!(!missing_maintenance_blocks_change(false, plugin.id()));
        }
        assert!(!missing_maintenance_blocks_change(true, Todo.id()));
    }

    #[test]
    fn plugin_editor_filter_preserves_spaces_and_locks_only_for_writes() {
        use super::{PendingKind::*, PluginCapabilityLeaf, filter_locked, matches_filter};
        let matches = |query: &str| matches_filter("MultiManager", "Manage Windows", &query.to_lowercase());
        assert!(matches("MULTI"));
        assert!(matches(" WINDOWS"));
        assert!(matches(""));
        assert!(!matches(" Multi"));
        assert!(!matches("windows "));
        assert!(!filter_locked(None));
        assert!(!filter_locked(Some(MembershipRead)));
        assert!(filter_locked(Some(MembershipSave)));
        assert!(filter_locked(Some(CapabilitySave(PluginCapabilityLeaf::Search))));
    }

    #[test]
    fn plugin_editor_exact_reveal_centers_each_checkbox_in_a_short_scrolled_host() {
        use super::{Bounds, point, px, reveal_offset, size};
        let rect = |top, height| Bounds::new(point(px(0.), px(top)), size(px(200.), px(height)));
        let viewport = rect(100., 60.);
        let centered = |top| reveal_offset(viewport, rect(top, 24.), px(-100.), px(400.));
        // Two controls in the same tall provider have different reveal offsets.
        assert_eq!(centered(70.), px(-52.));
        assert_eq!(centered(190.), px(-172.));
        assert_eq!(centered(118.), px(-100.));
        assert_eq!(centered(-50.), px(0.));
        assert_eq!(centered(580.), px(-400.));
    }

    #[::core::prelude::v1::test]
    fn pending_search_save_blocks_cached_screenshot_commands_only_for_owner() {
        use super::LauncherResultOrigin::CachedCommand;
        use multi_launcher::plugin::Plugin;
        let commands = multi_launcher::plugins::screenshot::ScreenshotPlugin.commands();
        let mut pending = super::PendingSearchSave::default();
        pending.begin("screenshot", PluginCapabilityLeaf::Search);
        for action in commands {
            let row = super::LauncherSearchResult {
                action, origin: CachedCommand, display_label: None, hide_description: false,
            };
            assert!(pending.blocks_result(&row));
            let mut saved = row.clone();
            saved.origin = super::LauncherResultOrigin::Saved;
            assert!(!pending.blocks_result(&saved));
            pending.finish("screenshot", PluginCapabilityLeaf::Search);
            assert!(!pending.blocks_result(&row));
            pending.begin("screenshot", PluginCapabilityLeaf::Search);
        }
    }

    #[::core::prelude::v1::test]
    fn pending_search_save_blocks_only_its_cached_date_or_diff_opener() {
        use super::LauncherResultOrigin::CachedCommand;
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{date_arithmetic::DateArithmeticPlugin, diff::DiffPlugin};
        let date = DateArithmeticPlugin.commands().into_iter().find(|row| row.action == "date:studio").unwrap();
        let diff = DiffPlugin::default().commands().remove(0);
        let row = |action| super::LauncherSearchResult {
            action, origin: CachedCommand, display_label: None, hide_description: false,
        };
        let date = row(date);
        let diff = row(diff);
        let mut pending = super::PendingSearchSave::default();
        pending.begin("date_arithmetic", PluginCapabilityLeaf::Search);
        assert!(pending.blocks_result(&date));
        assert!(!pending.blocks_result(&diff));
        pending.finish("date_arithmetic", PluginCapabilityLeaf::Search);
        pending.begin("diff", PluginCapabilityLeaf::Search);
        assert!(!pending.blocks_result(&date));
        assert!(pending.blocks_result(&diff));
        pending.finish("diff", PluginCapabilityLeaf::Search);
        assert!(!pending.blocks_result(&diff));
    }

    #[test]
    fn pending_search_save_blocks_only_its_provider_until_settlement() {
        use super::LauncherResultOrigin::*;
        let mut pending = super::PendingSearchSave::default();
        let row = Provider("notes".into());
        let typed = NoteNew { version: 7 };
        assert!(!pending.blocks(&row));
        pending.begin("timer", PluginCapabilityLeaf::TimerCompletionDialog);
        assert!(!pending.blocks(&Provider("timer".into())));
        pending.begin("notes", PluginCapabilityLeaf::Search);
        assert!(pending.blocks(&row));
        assert!(pending.blocks(&typed));
        assert!(!pending.blocks(&Saved));
        assert!(!pending.blocks(&Provider("timer".into())));
        pending.finish("timer", PluginCapabilityLeaf::Search);
        assert!(pending.blocks(&row));
        pending.finish("notes", PluginCapabilityLeaf::Search);
        assert!(!pending.blocks(&row));
        assert!(!pending.blocks(&typed));
        let mut cached = super::LauncherSearchResult {
            action: super::search_providers::note_reload_action().expect("stock note reload"),
            origin: CachedCommand,
            display_label: None,
            hide_description: false,
        };
        pending.begin("notes", PluginCapabilityLeaf::Search);
        assert!(pending.blocks_result(&cached));
        cached.action.action = "note:unused_assets".into();
        assert!(pending.blocks_result(&cached));
        cached.action.action = "hotfolder:open".into();
        assert!(!pending.blocks_result(&cached));
        cached.action.action = "note:unused_assets".into();
        pending.finish("notes", PluginCapabilityLeaf::Search);
        assert!(!pending.blocks_result(&cached));
        let missing = Missing { index: Some(0), epoch: 1 };
        let windows = Provider("windows".into());
        pending.begin("missing", PluginCapabilityLeaf::Search);
        assert!(pending.blocks(&missing));
        assert!(!pending.blocks(&windows));
        pending.finish("missing", PluginCapabilityLeaf::Search);
        pending.begin("windows", PluginCapabilityLeaf::Search);
        assert!(pending.blocks(&windows));
        assert!(!pending.blocks(&missing));
    }

    use multi_launcher::settings::StatelessPlugin;
    use super::{CloseDecision, EditorHost, ForegroundIdentity, InitialEntry, NativeWindow, PendingKind, PluginCapabilityLeaf, RootVisibility, WindowId, close_decision, editable_membership, effective_membership, plugin_mount_identity, receipt_is_current, utility_mount};
    use std::{borrow::Cow, collections::HashSet};
    #[test]
    fn plugin_editor_multi_manager_membership_is_independent_of_search() {
        use super::{editor_providers, editor_target_installed, PluginEditorControlKind::*, PluginMembershipTarget};
        use multi_launcher::settings_editor::catalog::SettingsCatalog;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let catalog = SettingsCatalog::for_installed_builtins(providers.plugins());
        let target = catalog.search("Enable MultiManager plugin").into_iter()
            .filter_map(SettingsCatalog::plugin_editor_control)
            .find(|target| target.name == "MultiManager").expect("stock Enabled target");
        assert_eq!(target.kind, Enabled);
        let names = editor_providers(providers.plugins()).map(|p| p.name().to_lowercase()).collect::<Vec<_>>();
        assert!(names.is_sorted());
        assert!(super::membership_allows_target(&target, None));
        assert!(super::membership_allows_target(&target, Some(&HashSet::new())));
        assert!(super::membership_allows_target(&target, Some(&HashSet::from([target.name.clone()]))));
        assert_eq!(editable_membership(&target.name), Some(PluginMembershipTarget::MultiManager));
        let rows = editor_providers(providers.plugins()).filter(|p| p.name() == target.name).collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert!(editor_target_installed(providers.plugins(), &target.name, target.kind));
        for leaf in [PluginCapabilityLeaf::Search, PluginCapabilityLeaf::TimerCompletionDialog] {
            assert!(!editor_target_installed(providers.plugins(), &target.name, Capability(leaf)));
        }
        assert!(!editor_target_installed(providers.plugins(), "multimanager", Enabled));
        assert!(!editor_target_installed(providers.plugins(), "unknown", Enabled));
        assert!(!editor_target_installed([row, row].into_iter(), &target.name, Enabled));
        assert_eq!(editor_providers([row, row].into_iter()).count(), 0);
        for name in ["hash_generator", "timer"] {
            assert!(editor_target_installed(providers.plugins(), name, Enabled));
            assert!(editor_target_installed(providers.plugins(), name, Capability(PluginCapabilityLeaf::Search)));
        }
        assert!(editor_target_installed(providers.plugins(), "timer", Capability(PluginCapabilityLeaf::TimerCompletionDialog)));
    }

    #[test]
    fn folder_capabilities_match_stock_order_identity_and_membership() {
        use super::{PluginEditorControlKind::Capability, editor_capabilities, editor_target_installed};
        use multi_launcher::settings_editor::catalog::SettingsCatalog;
        use multi_launcher::plugin::Plugin;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.json");
        std::fs::write(&path, "[]").unwrap();
        let folders = multi_launcher::plugins::folders::FoldersPlugin::new_for_path_with_wake(path.to_str().unwrap(), None);
        let hotfolder = multi_launcher::plugins::hotfolder::HotFolderPlugin;
        let installed: [&dyn Plugin; 2] = [&folders, &hotfolder];
        let catalog = SettingsCatalog::for_installed_builtins(installed);
        for (provider, labels) in installed.into_iter().zip([
            ["search", "show full path always"], ["file_watch", "automation"],
        ]) {
            let leaves = editor_capabilities(provider.name());
            assert_eq!(leaves.iter().copied().map(super::capability_caption).collect::<Vec<_>>(), labels);
            assert_eq!(leaves.iter().map(|leaf| leaf.id()).collect::<Vec<_>>(), provider.capabilities());
            for &leaf in leaves {
                let target = catalog.search(leaf.id()).into_iter()
                    .filter_map(SettingsCatalog::plugin_editor_control)
                    .find(|target| target.name == provider.name() && target.kind == Capability(leaf)).unwrap();
                assert!(editor_target_installed(installed.into_iter(), provider.name(), target.kind));
                assert!(!super::membership_allows_target(&target, Some(&HashSet::new())));
                assert!(super::membership_allows_target(&target, None));
            }
        }
        assert!(!editor_target_installed(installed.into_iter(), "hotfolder", Capability(PluginCapabilityLeaf::Search)));
        assert!(!super::capability_editable(false, false));
        assert!(!super::capability_editable(true, true));
        assert!(super::capability_editable(true, false));
        assert_eq!(super::inherited_siblings(&folders, PluginCapabilityLeaf::FoldersShowFullPath), ["search"]);
        assert!(super::inherited_siblings(&folders, PluginCapabilityLeaf::Search).is_empty());
        assert_eq!(super::inherited_siblings(&hotfolder, PluginCapabilityLeaf::HotFolderFileWatch), ["automation", "search"]);
        assert_eq!(super::inherited_siblings(&hotfolder, PluginCapabilityLeaf::HotFolderAutomation), ["file_watch", "search"]);
    }

    #[test]
    fn folder_capabilities_follow_acknowledged_map_for_same_alias_and_grid() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, decorate_folder_descriptions};
        use multi_launcher::settings::{PluginCapabilitySaveRequest, Settings};
        use std::collections::HashMap;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let aliases = HashMap::from([("C:/owned".to_string(), HashSet::from(["Alias".to_string()]))]);
        let mut rows = [LauncherSearchResult {
            action: multi_launcher::actions::Action {
                label: "Alias".into(), desc: "C:/owned".into(), action: "C:/owned".into(), args: None,
            },
            origin: LauncherResultOrigin::Provider("folders".into()), display_label: None, hide_description: true,
        }];
        let leaf = PluginCapabilityLeaf::FoldersShowFullPath;
        for desired in [true, false] {
            let ack = Settings::save_plugin_capability_checked(&path, PluginCapabilitySaveRequest {
                provider: "folders".into(), leaf, expected_baseline: !desired, desired,
                inherited_enabled_siblings: vec!["search".into()],
            }).unwrap();
            let caps = ack.snapshot.capabilities.as_ref();
            assert!(super::provider_capability_enabled(caps, "folders", "search"));
            let show = super::provider_capability_enabled(caps, "folders", leaf.id());
            assert_eq!(show, desired);
            decorate_folder_descriptions(&mut rows, false, show, &aliases);
            assert_eq!(rows[0].hide_description, !desired);
            decorate_folder_descriptions(&mut rows, true, show, &aliases);
            assert!(!rows[0].hide_description);
        }
    }

    #[test]
    fn multi_manager_capabilities_use_advertised_order_and_require_membership() {
        use super::{PluginEditorControlKind::Capability, editor_capabilities, editor_target_installed};
        use multi_launcher::settings_editor::catalog::SettingsCatalog;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let provider = providers.plugins().find(|p| p.name() == "MultiManager").unwrap();
        let leaves = editor_capabilities(provider.name());
        let labels: Vec<_> = leaves.iter().map(|leaf| leaf.label()).collect();
        assert_eq!(labels, ["workspace_manager", "window_manager", "hotkeys"]);
        assert_eq!(labels.as_slice(), provider.capabilities());
        let catalog = SettingsCatalog::for_installed_builtins(providers.plugins());
        for &leaf in leaves {
            let target = catalog.search(leaf.id()).into_iter()
                .filter_map(SettingsCatalog::plugin_editor_control)
                .find(|target| target.name == provider.name() && target.kind == Capability(leaf)).unwrap();
            assert!(editor_target_installed(providers.plugins(), provider.name(), target.kind));
            assert!(!editor_target_installed(providers.plugins(), "timer", target.kind));
            assert!(super::membership_allows_target(&target, None));
            assert!(!super::membership_allows_target(&target, Some(&HashSet::new())));
            assert!(!super::capability_editable(false, false));
            assert!(super::capability_editable(true, false));
            assert!(PendingKind::CapabilitySave(leaf).message().contains(leaf.id()));
        }
    }

    #[test]
    fn multi_manager_capabilities_keep_inherited_or_explicit_search_behavior() {
        use multi_launcher::settings::{PluginCapabilitySaveRequest, Settings};
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let provider = providers.plugins().find(|p| p.name() == "MultiManager").unwrap();
        let command = provider.commands().into_iter().find(|action| action.label == "mm").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for &leaf in super::editor_capabilities(provider.name()) {
            let siblings = super::inherited_siblings(provider, leaf);
            let expected: Vec<_> = provider.capabilities().iter().copied().filter(|id| *id != leaf.id())
                .chain(["search"]).collect();
            assert_eq!(siblings, expected);
            for inherited in [true, false] {
                let source = if inherited {
                    serde_json::json!({"enabled_capabilities": {}})
                } else {
                    serde_json::json!({"enabled_capabilities": {"MultiManager": ["opaque", leaf.id()]}})
                };
                std::fs::write(&path, source.to_string()).unwrap();
                let map = Settings::save_plugin_capability_checked(&path, PluginCapabilitySaveRequest {
                    provider: provider.name().into(), leaf, inherited_enabled_siblings: siblings.clone(),
                    expected_baseline: true, desired: false,
                }).unwrap().snapshot.capabilities.unwrap();
                if inherited {
                    assert_eq!(map[provider.name()], siblings);
                } else {
                    assert_eq!(map[provider.name()], ["opaque"]);
                }
                assert_eq!(super::super::multi_manager::current_provider("mm", &command, None, Some(&map)), inherited);
            }
        }
    }

    #[test]
    fn cold_plugin_popout_keeps_only_the_pending_initial_reveal() {
        let eligible = |source, delivered, initial, filter: &str| {
            super::can_transfer_initial_reveal(source, (3, 9), delivered, initial, "mm", filter)
        };
        assert!(eligible((3, 9), false, true, "mm"));
        assert!(!eligible((3, 9), true, true, "mm"));
        assert!(!eligible((3, 9), false, false, "mm"));
        assert!(!eligible((3, 9), false, true, "todo"));
        assert!(!eligible((2, 9), false, true, "mm"));
        assert!(!eligible((3, 8), false, true, "mm"));
    }

    #[test]
    fn only_current_focused_plugin_reveals_follow_a_host_transfer() {
        let current = (4, 9);
        let eligible = |source, delivered, focused, filter: &str| {
            super::can_transfer_reveal(source, current, delivered, focused, "todo", filter)
        };
        assert!(eligible(current, true, true, "todo"));
        assert!(!eligible(current, true, false, "todo"));
        assert!(!eligible(current, false, true, "todo"));
        assert!(!eligible(current, true, true, ""));
        assert!(!eligible((3, 9), true, true, "todo"));
        assert!(!eligible((4, 8), true, true, "todo"));
    }
    #[test]
    fn pending_messages_follow_the_actual_operation() {
        assert_eq!(PendingKind::MembershipRead.message(), "Wait for the plugin membership read.");
        assert_eq!(PendingKind::MembershipSave.message(), "Wait for the plugin membership save.");
        assert_eq!(PendingKind::CapabilitySave(PluginCapabilityLeaf::Search).message(), "Wait for the plugin Search capability save.");
    }
    #[test]
    fn plugin_editor_popup_menu_return_requires_closed_session_and_no_new_focus_owner() {
        use super::popup_return_allowed;
        assert!(popup_return_allowed(true, true, false, false));
        assert!(!popup_return_allowed(false, true, false, false));
        assert!(!popup_return_allowed(true, false, false, false));
        assert!(!popup_return_allowed(true, true, true, false));
        assert!(!popup_return_allowed(true, true, false, true));
    }

    #[test]
    fn plugin_editor_menu_toggles_only_open_unpinned_idle_hosts() {
        use super::{menu_action, MenuAction::*};
        for popout in [true, false] {
            for pinned in [true, false] {
                assert_eq!(menu_action(false, pinned, false, popout), Open);
            }
            assert_eq!(menu_action(true, true, false, popout), Keep);
            assert_eq!(menu_action(true, true, true, popout), Keep);
            assert_eq!(menu_action(true, false, true, popout), Wait);
        }
        assert_eq!(menu_action(true, false, false, false), CloseAttached);
        assert_eq!(menu_action(true, false, false, true), ClosePopup);
    }

    #[test]
    fn attached_close_requires_exact_live_mount_and_waits_for_pending_work() {
        let owner = utility_mount::MountOwner::default();
        let first = owner.attach();
        let old = plugin_mount_identity(&first);
        assert_eq!(close_decision(Some(&first), old, true), CloseDecision::Wait);
        assert_eq!(close_decision(Some(&first), old, false), CloseDecision::Close);
        owner.retire();
        assert_eq!(close_decision(Some(&first), old, false), CloseDecision::Ignore);
        let second = owner.attach();
        assert_eq!(close_decision(Some(&second), old, true), CloseDecision::Ignore);
        assert_eq!(close_decision(Some(&second), plugin_mount_identity(&second), false), CloseDecision::Close);
    }

    #[test]
    fn plugin_editor_initial_entry_rejects_closed_remounted_or_hidden_launcher() {
        let owner = utility_mount::MountOwner::default();
        let mount = plugin_mount_identity(&owner.attach());
        let queued = InitialEntry { mount, visibility_revision: 4 };
        assert!(queued.matches(Some(mount), 4));
        assert!(!queued.matches(None, 4));
        assert!(!queued.matches(Some(mount), 5));
        owner.retire();
        let replacement = plugin_mount_identity(&owner.attach());
        assert!(!queued.matches(Some(replacement), 4));
    }

    #[test]
    fn effect_host_matches_exact_mount_window_and_presentation() {
        let owner = utility_mount::MountOwner::default();
        let host = EditorHost {
            mount: owner.attach(),
            window: WindowId::from(41),
            native: NativeWindow {
                identity: ForegroundIdentity { hwnd: 42, process_id: 43, thread_id: 44 },
            },
            popout: true,
            visibility: RootVisibility::new(),
            revision: 10,
        };
        let mut other = host.clone();
        other.revision = 11;
        assert!(host.matches(&other));
        other.window = WindowId::from(45);
        assert!(!host.matches(&other));
        other.window = host.window;
        other.popout = false;
        assert!(!host.matches(&other));
        let attached = EditorHost { popout: false, ..host.clone() };
        assert!(!attached.matches(&other));
        other = host.clone();
        other.mount = owner.attach();
        assert!(!host.matches(&other));
        assert!(!host.mount.is_current());
    }
    #[test]
    fn save_receipt_requires_current_open_session_and_request() {
        assert!(receipt_is_current(true, true, 4, 8, 4, 8));
        assert!(!receipt_is_current(false, true, 4, 8, 4, 8));
        assert!(!receipt_is_current(true, false, 4, 8, 4, 8));
        assert!(!receipt_is_current(true, true, 5, 8, 4, 8));
        assert!(!receipt_is_current(true, true, 4, 9, 4, 8));
    }

    #[test]
    fn membership_edit_admits_only_supported_installed_ids() {
        for name in ["date_arithmetic", "base_convert", "unit_convert", "text_case", "web_search", "wikipedia", "youtube", "reddit", "runescape_search", "weather", "history", "tempfile", "timer", "hash_generator", "diagram_studio", "snippets", "clipboard_modify", "processes", "calculator"] {
            assert_eq!(editable_membership(name).unwrap().id(), name);
        }
        assert!(editable_membership("uninstalled_plugin").is_none());
        assert!(editable_membership("Date_Arithmetic").is_none());
    }

    #[test]
    fn disabled_membership_does_not_remove_installed_editor_rows() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let disabled = std::collections::HashSet::<String>::new();
        for name in ["date_arithmetic", "base_convert", "unit_convert", "text_case", "web_search", "wikipedia", "youtube", "reddit", "runescape_search", "weather", "history", "tempfile", "timer", "hash_generator", "processes", "calculator"] {
            assert!(!disabled.contains(name));
            assert!(providers.plugins().any(|provider| provider.name() == name));
            assert!(editable_membership(name).is_some());
        }
    }

    #[test]
    fn pending_history_tempfile_timer_fences_only_the_exact_provider() {
        let canonical = HashSet::from(["history".to_owned(), "tempfile".to_owned(), "timer".to_owned()]);
        for (pending, id) in [(StatelessPlugin::History, "history"), (StatelessPlugin::Tempfile, "tempfile"), (StatelessPlugin::Timer, "timer")] {
            let effective = effective_membership(Some(&canonical), Some(pending.into())).unwrap();
            assert!(!effective.contains(id));
            assert_eq!(effective.len(), 2);
            assert_eq!(canonical.len(), 3);
        }
    }

    #[test]
    fn pending_membership_omits_provider_and_cache_but_keeps_conversion_sibling() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let canonical = HashSet::from([
            "base_convert".to_owned(),
            "unit_convert".to_owned(),
            "unknown".to_owned(),
        ]);
        let effective =
            effective_membership(Some(&canonical), Some(StatelessPlugin::BaseConvert.into())).unwrap();
        assert!(
            effective.contains("unknown")
                && effective.contains("unit_convert")
                && !effective.contains("base_convert")
        );
        let query = "conv 1010 bin to hex";
        let before = super::super::search_providers::search_routed(
            providers.plugins(),
            query,
            Some(&canonical),
            None,
        );
        let fenced = super::super::search_providers::search_routed(
            providers.plugins(),
            query,
            Some(effective.as_ref()),
            None,
        );
        assert!(before.iter().any(|(name, _)| name == "base_convert"));
        assert!(!fenced.iter().any(|(name, _)| name == "base_convert"));
        let commands = providers.cached_commands(Some(effective.as_ref()));
        assert!(commands.iter().any(|action| action.desc == "Unit convert"));
        assert!(!commands.iter().any(|action| action.desc == "Base Convert"));
        assert!(matches!(effective_membership(Some(&canonical), None), Some(Cow::Borrowed(value)) if value == &canonical));
        let implicit = effective_membership(None, Some(StatelessPlugin::DateArithmetic.into())).unwrap();
        assert!(!implicit.contains("date_arithmetic") && implicit.contains("base_convert"));
    }

    #[test]
    fn pending_capture_membership_fences_only_the_changing_provider() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let routes = [("screenshot", "ss delay 3"), ("recording", "record"), ("screen_draw", "sd toolbar")];
        let explicit = routes.iter().map(|(name, _)| name.to_string()).collect::<HashSet<_>>();
        for (name, _) in routes {
            let target = editable_membership(name).unwrap();
            assert_eq!(target.id(), name);
            for baseline in [None, Some(&explicit)] {
                let members = effective_membership(baseline, Some(target)).unwrap();
                for (provider, query) in routes {
                    let rows = search_routed(providers.plugins(), query, Some(&members), None);
                    assert_eq!(rows.iter().any(|(id, _)| id == provider), provider != name,
                        "pending {name}, query {query}");
                }
            }
        }
    }

    #[test]
    fn pending_text_case_membership_fences_only_its_search_results() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let canonical = HashSet::from(["text_case".to_owned(), "emoji".to_owned()]);
        let search = |query: &str, members: &HashSet<String>| {
            search_routed(providers.plugins(), query, Some(members), None)
        };
        let before = search("case upper hello", &canonical);
        let sibling = search("emoji thumbs", &canonical);
        assert!(before.iter().any(|(name, _)| name == "text_case"));
        assert!(sibling.iter().any(|(name, _)| name == "emoji"));
        for current in [None, Some(&canonical)] {
            let pending = effective_membership(current, Some(StatelessPlugin::TextCase.into())).unwrap();
            assert!(!search("case upper hello", &pending).iter().any(|(name, _)| name == "text_case"));
            assert_eq!(search("emoji thumbs", &pending), sibling);
        }
        let settled = effective_membership(Some(&canonical), None).unwrap();
        assert_eq!(search("case upper hello", &settled), before);
    }

    #[::core::prelude::v1::test]
    fn pending_document_utility_membership_fences_only_its_queries_and_cache() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use StatelessPlugin::*;
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let utilities = [(JsonUtility, "json"), (XmlToolkit, "xml"), (RegexTester, "regex"),
            (TableUtility, "table"), (Csv, "csv"), (Help, "help"), (Activity, "activity"),
            (MarkdownStudio, "markdown studio")];
        let explicit: HashSet<_> = utilities.iter().map(|(plugin, _)| plugin.id().to_owned()).collect();
        for (plugin, own_query) in utilities {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let disabled_search = std::collections::HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!search_routed(providers.plugins(), own_query, Some(&explicit), Some(&disabled_search))
                .iter().any(|(name, _)| name == plugin.id()));
            for current in [None, Some(&explicit)] {
                let pending = effective_membership(current, Some(plugin.into())).unwrap();
                let cache = providers.cached_commands(Some(pending.as_ref()));
                for (sibling, query) in utilities {
                    let expected = sibling != plugin;
                    let actions = search_routed(providers.plugins(), query, Some(pending.as_ref()), None);
                    assert_eq!(actions.iter().any(|(name, _)| name == sibling.id()), expected, "{query}");
                    assert_eq!(cache.iter().any(|row| row.action == format!("query:{query}")), expected, "{query}");
                }
                assert!(explicit.contains(plugin.id()));
            }
        }
    }

    #[test]
    fn pending_local_utility_membership_fences_only_its_queries_and_cache() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use StatelessPlugin::*;
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let utilities = [(Emoji, "emoji thumbs", "query:emoji "), (AsciiArt, "ascii hello", "query:ascii "),
            (Lorem, "lorem w 2", "query:lorem w "), (ConvertPanel, "conv", "query:conv "),
            (Qr, "qr", "query:qr")];
        let explicit: HashSet<_> = utilities.iter().map(|(plugin, _, _)| plugin.id().to_owned()).collect();
        for (plugin, _, _) in utilities {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            for current in [None, Some(&explicit)] {
                let pending = effective_membership(current, Some(plugin.into())).unwrap();
                let cache = providers.cached_commands(Some(pending.as_ref()));
                for (sibling, query, cached_action) in utilities {
                    let expected = sibling != plugin;
                    let actions = search_routed(providers.plugins(), query, Some(pending.as_ref()), None);
                    assert_eq!(actions.iter().any(|(name, _)| name == sibling.id()), expected, "{query}");
                    // Unit and Base Convert also advertise the conv shortcut.
                    let cached = cache.iter().any(|row| {
                        row.action == cached_action && (sibling != ConvertPanel || row.desc == "Convert")
                    });
                    assert_eq!(cached, expected, "{query}");
                }
                assert!(explicit.contains(plugin.id()));
            }
        }
    }

    #[test]
    fn pending_dialog_membership_fences_only_its_routes_and_cache() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use multi_launcher::actions::Action;
        use StatelessPlugin::*;
        use std::collections::HashMap;

        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let utilities: &[(StatelessPlugin, &str, &[&str], Option<&str>)] = &[
            (Crop, "crop", &["crop:screenshot", "crop:image"], None),
            (FolderSize, "foldersize", &["foldersize:open"], Some("query:foldersize")),
            (BatchRename, "rename", &["rename:open"], Some("query:rename")),
            (SearchReplace, "replace", &["replace:open"], Some("query:replace")),
            (DuplicateFinder, "dff", &["dff:open"], Some("query:dff")),
            #[cfg(windows)]
            (ZipExtractor, "zip", &["zip:open"], Some("query:zip")),
            #[cfg(windows)]
            (FileLock, "filelock", &["filelock:open"], Some("query:filelock")),
        ];
        let explicit: HashSet<_> = utilities.iter().map(|(plugin, ..)| plugin.id().to_owned()).collect();
        let current = |plugin: StatelessPlugin, query: &str, action: &Action,
                       enabled: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            use super::super::{batch_rename, duplicate_finder, folder_size, search_replace};
            match plugin {
                Crop => super::super::is_supported_launcher_search_action(action)
                    && search_routed(providers.plugins(), query, Some(enabled), caps)
                        .iter().any(|(name, row)| name == "crop" && row == action),
                FolderSize => folder_size::current_provider(query, action, Some(enabled), caps),
                BatchRename => batch_rename::provider_is_current(query, action, Some(enabled), caps),
                SearchReplace => search_replace::provider_is_current(query, action, Some(enabled), caps),
                DuplicateFinder => duplicate_finder::current_provider(query, action, Some(enabled), caps),
                #[cfg(windows)]
                ZipExtractor => super::super::zip_extractor::current_provider(query, action, Some(enabled), caps),
                #[cfg(windows)]
                FileLock => super::super::file_lock::current_provider(query, action, Some(enabled), caps),
                _ => unreachable!(),
            }
        };
        for &(plugin, query, expected_actions, _) in utilities {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let rows = search_routed(providers.plugins(), query, Some(&explicit), None);
            let own: Vec<_> = rows.iter().filter(|(name, _)| name == plugin.id()).map(|(_, action)| action).collect();
            assert_eq!(own.iter().map(|action| action.action.as_str()).collect::<Vec<_>>(), expected_actions);
            let disabled = HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!search_routed(providers.plugins(), query, Some(&explicit), Some(&disabled))
                .iter().any(|(name, _)| name == plugin.id()));
            for action in own {
                assert!(current(plugin, query, action, &explicit, None));
                assert!(!current(plugin, query, action, &explicit, Some(&disabled)));
                for pending in [None, Some(&explicit)] {
                    let members = effective_membership(pending, Some(plugin.into())).unwrap();
                    assert!(!current(plugin, query, action, &members, None));
                }
            }
        }
        for &(pending, _, _, _) in utilities {
            for canonical in [None, Some(&explicit)] {
                let members = effective_membership(canonical, Some(pending.into())).unwrap();
                let cache = providers.cached_commands(Some(&members));
                for &(sibling, query, actions, cached) in utilities {
                    let rows = search_routed(providers.plugins(), query, Some(&members), None);
                    let actual: Vec<_> = rows.iter().filter(|(name, _)| name == sibling.id())
                        .map(|(_, action)| action.action.as_str()).collect();
                    assert_eq!(actual, if sibling == pending { &[] } else { actions }, "{query}");
                    if let Some(cached) = cached {
                        assert_eq!(cache.iter().any(|action| action.action == cached), sibling != pending, "{query}");
                    } else {
                        let only_crop = HashSet::from([Crop.id().to_owned()]);
                        assert!(providers.cached_commands(Some(&only_crop)).is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn pending_image_ocr_and_drop_membership_preserves_exact_provider_routes() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use multi_launcher::actions::Action;
        use multi_launcher::settings::PluginMembershipTarget;
        use std::collections::HashMap;
        use StatelessPlugin::*;

        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let utilities: &[(StatelessPlugin, &str, &str, Option<&str>)] = &[
            (ImageCompare, "imgdiff", "imgdiff:open", Some("query:imgdiff")),
            (Ocr, "ocr", "ocr:start", None),
            (DropCalc, "drop 1/2 2", "calc:75.00", Some("query:drop ")),
            #[cfg(windows)]
            (DownloadsTriage, "downloads", "downloads_triage:open", Some("query:downloads")),
            #[cfg(windows)]
            (FileOperations, "fileops", "file_operations:open", Some("query:fileops")),
        ];
        let mut explicit: HashSet<_> = utilities.iter().map(|(plugin, ..)| plugin.id().to_owned()).collect();
        explicit.insert("calculator".to_owned());
        let current = |plugin: StatelessPlugin, query: &str, action: &Action,
                       enabled: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            match plugin {
                ImageCompare => super::super::image_compare::current_row(query, action, Some(enabled), caps),
                Ocr => super::super::ocr_selection::current_provider(query, action, Some(enabled), caps),
                DropCalc => super::super::calculator_search::classify_dropcalc(
                    plugin.id(), query, action, Some(enabled), caps,
                ).is_some(),
                #[cfg(windows)]
                DownloadsTriage => super::super::is_downloads_triage_opener(action)
                    && search_routed(providers.plugins(), query, Some(enabled), caps)
                        .iter().any(|(name, row)| name == plugin.id() && row == action),
                #[cfg(windows)]
                FileOperations => super::super::file_operations_center::provider_is_current(
                    query, action, Some(enabled), caps,
                ),
                _ => unreachable!(),
            }
        };
        for &(plugin, query, action_id, cached) in utilities {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let rows = search_routed(providers.plugins(), query, Some(&explicit), None);
            let own: Vec<_> = rows.iter().filter(|(name, _)| name == plugin.id()).collect();
            assert_eq!(own.len(), 1, "{query}");
            let action = &own[0].1;
            assert_eq!(action.action, action_id);
            assert!(action.args.is_none());
            assert!(current(plugin, query, action, &explicit, None));
            let denied = HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!current(plugin, query, action, &explicit, Some(&denied)));
            assert!(!search_routed(providers.plugins(), query, Some(&explicit), Some(&denied))
                .iter().any(|(name, _)| name == plugin.id()));
            if plugin == Ocr {
                assert!(matches!(multi_launcher::commands::parse_action(action),
                    Ok(multi_launcher::commands::Command::Ocr(multi_launcher::commands::OcrCommand::Start))));
                let provider = providers.plugins().find(|provider| provider.name() == plugin.id()).unwrap();
                assert_eq!(provider.commands(), vec![action.clone()]);
                let only_ocr = HashSet::from([plugin.id().to_owned()]);
                assert!(providers.cached_commands(Some(&only_ocr)).is_empty());
            }
            if plugin == DropCalc {
                let scalar = super::super::calculator_search::classify_dropcalc(
                    plugin.id(), query, action, Some(&explicit), None,
                ).unwrap();
                assert_eq!(scalar.result, "75.00");
                assert!(scalar.expression.is_none());
                assert!(super::super::calculator_search::classify("calculator", query, action).is_none());
                assert!(super::super::calculator_search::classify_dropcalc(
                    "calculator", query, action, Some(&explicit), None,
                ).is_none());
            }
            for pending in [None, Some(&explicit)] {
                let members = effective_membership(pending, Some(plugin.into())).unwrap();
                assert!(!current(plugin, query, action, &members, None));
                let cache = providers.cached_commands(Some(&members));
                for &(sibling, sibling_query, sibling_action, sibling_cached) in utilities {
                    let rows = search_routed(providers.plugins(), sibling_query, Some(&members), None);
                    let own: Vec<_> = rows.iter().filter(|(name, _)| name == sibling.id()).collect();
                    assert_eq!(own.len(), usize::from(sibling != plugin), "{sibling_query}");
                    if let Some((_, row)) = own.first() {
                        assert_eq!(row.action, sibling_action);
                        assert!(current(sibling, sibling_query, row, &members, None));
                    }
                    if let Some(cached) = sibling_cached {
                        assert_eq!(cache.iter().any(|row| row.action == cached), sibling != plugin, "{sibling_query}");
                    }
                }
                assert!(super::super::calculator_search::enabled(Some(&members), None));
            }
            let calculator: PluginMembershipTarget = PluginMembershipTarget::Calculator;
            let without_calculator = effective_membership(Some(&explicit), Some(calculator)).unwrap();
            assert!(current(plugin, query, action, &without_calculator, None));
            let cache = providers.cached_commands(Some(&explicit));
            if let Some(cached) = cached {
                assert!(cache.iter().any(|row| row.action == cached), "{query}");
            }
        }
    }

    #[test]
    fn pending_link_mouse_color_stopwatch_and_pinboard_keep_exact_routes() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use multi_launcher::actions::Action;
        use std::collections::HashMap;
        use StatelessPlugin::*;

        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        // These queries project only static rows. In particular, Stopwatch Start
        // does not read or change the global watch store.
        let cases = [
            (Link, "link", "query:link ", "query:link "),
            (Mouse, "mouse settings", "mouse:settings", "mouse:settings"),
            (ColorPicker, "color pick", "color:pick", "query:color pick"),
            (Stopwatch, "sw start Example", "stopwatch:start:Example", "query:sw start "),
            (Pinboard, "pinboard list", "pinboard:list", "query:pinboard"),
        ];
        let explicit: HashSet<_> = cases.iter().map(|(plugin, ..)| plugin.id().to_owned())
            .chain(["mouse_gestures".to_owned(), "notes".to_owned(), "custom".to_owned()]).collect();
        let routes = |query: &str, members: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            search_routed(providers.plugins().filter(|provider| cases.iter().any(|(plugin, ..)| plugin.id() == provider.name())),
                query, Some(members), caps)
        };
        let current = |plugin: StatelessPlugin, query: &str, row: &Action,
                       members: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            match plugin {
                Link => matches!(providers.link.current_row(query, row, Some(members), caps), Some(super::super::link_search::Row::Query)),
                Mouse => super::super::coordinate_commands::current_provider(query, row, Some(members), caps),
                ColorPicker => super::super::color_pick::current_provider(&providers.color_picker, query, row, Some(members), caps),
                Stopwatch => super::super::stopwatch_search::routed_stock_rows(query, &providers.stopwatch, &[], Some(members), caps)
                    .iter().any(|entry| entry.action == *row && super::super::stopwatch_search::row_is_current(entry, query, &[], Some(members), caps)),
                Pinboard => super::super::pinboard_list::current_provider(query, row, Some(members), caps),
                _ => unreachable!(),
            }
        };
        let cached_for = |members: &HashSet<String>| {
            let only_tested: HashSet<_> = cases.iter().filter(|(plugin, ..)| members.contains(plugin.id()))
                .map(|(plugin, ..)| plugin.id().to_owned()).collect();
            providers.cached_commands(Some(&only_tested))
        };
        for &(plugin, query, action, cached) in &cases {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let rows = routes(query, &explicit, None);
            let own: Vec<_> = rows.iter().filter(|(name, _)| name == plugin.id()).map(|(_, row)| row).collect();
            assert_eq!(own.len(), 1, "{query}");
            let row = own[0];
            assert_eq!(row.action, action);
            assert!(row.args.is_none() && current(plugin, query, row, &explicit, None));
            let denied = HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!current(plugin, query, row, &explicit, Some(&denied)));
            assert!(!routes(query, &explicit, Some(&denied)).iter().any(|(name, _)| name == plugin.id()));
            let mut stale = row.clone();
            stale.label.push('!');
            assert!(!current(plugin, query, &stale, &explicit, None));
            assert!(cached_for(&explicit).iter().any(|row| row.action == cached));
            for canonical in [None, Some(&explicit)] {
                let pending = effective_membership(canonical, Some(plugin.into())).unwrap();
                assert!(!current(plugin, query, row, &pending, None));
                let cache = cached_for(&pending);
                for &(sibling, sibling_query, sibling_action, sibling_cached) in &cases {
                    let rows = routes(sibling_query, &pending, None);
                    let own: Vec<_> = rows.iter().filter(|(name, _)| name == sibling.id()).map(|(_, row)| row).collect();
                    assert_eq!(own.len(), usize::from(sibling != plugin), "{sibling_query}");
                    if let Some(row) = own.first() {
                        assert_eq!(row.action, sibling_action);
                        assert!(current(sibling, sibling_query, row, &pending, None));
                    }
                    assert_eq!(cache.iter().any(|row| row.action == sibling_cached), sibling != plugin);
                }
                assert!(pending.contains("mouse_gestures") && pending.contains("notes"));
                assert_eq!(pending.contains("custom"), canonical.is_some());
            }
        }
        // Membership changes do not reset the independently owned preview.
        let mut preview = multi_launcher::plugins::color_picker::ColorPickerPlugin::default();
        preview.preview_selection(eframe::egui::Color32::from_rgb(12, 34, 56));
        let preview_row = multi_launcher::plugin::Plugin::search(&preview, "color").remove(0);
        assert_eq!(preview_row.label, "#0c2238");
        let disabled = effective_membership(Some(&explicit), Some(ColorPicker.into())).unwrap();
        assert!(!super::super::color_pick::current_provider(&preview, "color", &preview_row, Some(&disabled), None));
        assert!(super::super::color_pick::current_provider(&preview, "color", &preview_row, Some(&explicit), None));
    }

    #[test]
    fn pending_device_and_legacy_membership_keeps_exact_independent_routes() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use multi_launcher::actions::Action;
        use std::collections::HashMap;
        use StatelessPlugin::*;

        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let cases: &[(StatelessPlugin, &str, &[&str], Option<&str>)] = &[
            (Brightness, "bright", &["brightness:dialog", "query:bright "], Some("query:bright ")),
            (Volume, "vol", &["volume:dialog"], Some("query:vol ")),
            (ExplorerTabs, "explorertabs", &["explorertabs:open"], None),
            (LegacyMacros, "macro", &["macro:dialog"], None),
        ];
        let explicit = HashSet::from(["brightness", "volume", "explorer_tabs", "macros", "mkmacro", "custom"].map(str::to_owned));
        // Limit projection and cache inspection to these passive providers. No
        // device, store, editor, or macro execution is needed for their openers.
        let route = |query: &str, enabled: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            search_routed(providers.plugins().filter(|provider| cases.iter().any(|(plugin, ..)| provider.name() == plugin.id())),
                query, Some(enabled), caps)
        };
        let current = |plugin: StatelessPlugin, query: &str, row: &Action,
                       enabled: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            match plugin {
                Brightness => super::super::brightness::current_row(query, row, Some(enabled), caps),
                Volume => super::super::volume_host::current_row(query, row, Some(enabled), caps),
                ExplorerTabs => super::super::explorer_tabs::provider_is_current(query, row, Some(enabled), caps),
                LegacyMacros => super::super::legacy_macros::current_provider(query, row, Some(enabled), caps),
                _ => unreachable!(),
            }
        };
        let cached_for = |enabled: &HashSet<String>| {
            let only_tested: HashSet<_> = cases.iter().filter(|(plugin, ..)| enabled.contains(plugin.id()))
                .map(|(plugin, ..)| plugin.id().to_owned()).collect();
            providers.cached_commands(Some(&only_tested))
        };
        for &(plugin, query, expected, _) in cases {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let rows = route(query, &explicit, None);
            let own: Vec<_> = rows.iter().filter(|(name, _)| name == plugin.id()).map(|(_, row)| row).collect();
            assert_eq!(own.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(), expected, "{query}");
            let denied = HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!route(query, &explicit, Some(&denied)).iter().any(|(name, _)| name == plugin.id()));
            for row in own {
                assert!(current(plugin, query, row, &explicit, None));
                assert!(!current(plugin, query, row, &explicit, Some(&denied)));
                let mut stale = row.clone();
                stale.label.push('!');
                assert!(!current(plugin, query, &stale, &explicit, None));
                for canonical in [None, Some(&explicit)] {
                    let pending = effective_membership(canonical, Some(plugin.into())).unwrap();
                    assert!(!current(plugin, query, row, &pending, None));
                }
            }
        }
        for &(pending_plugin, ..) in cases {
            for canonical in [None, Some(&explicit)] {
                let pending = effective_membership(canonical, Some(pending_plugin.into())).unwrap();
                let cache = cached_for(&pending);
                for &(sibling, query, expected, cached) in cases {
                    let rows = route(query, &pending, None);
                    let own: Vec<_> = rows.iter().filter(|(name, _)| name == sibling.id()).map(|(_, row)| row).collect();
                    assert_eq!(own.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(),
                        if sibling == pending_plugin { &[] } else { expected }, "{query}");
                    assert!(own.iter().all(|row| current(sibling, query, row, &pending, None)));
                    if let Some(cached) = cached {
                        assert_eq!(cache.iter().any(|row| row.action == cached), sibling != pending_plugin, "{cached}");
                    }
                }
                assert!(pending.contains("mkmacro"));
                assert_eq!(pending.contains("custom"), canonical.is_some());
            }
        }
        for plugin in [ExplorerTabs, LegacyMacros] {
            let only = HashSet::from([plugin.id().to_owned()]);
            assert!(cached_for(&only).is_empty());
        }
        let without_mkmacro = effective_membership(Some(&explicit), Some(super::PluginMembershipTarget::MkMacro)).unwrap();
        assert!(without_mkmacro.contains("macros") && !without_mkmacro.contains("mkmacro"));
    }

    #[test]
    fn pending_settings_keys_random_and_data_membership_fences_only_their_routes() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        use super::{PluginEditorControlKind, editor_target_installed};
        use multi_launcher::{actions::Action, commands::{Command, DataCommand, DialogCommand, parse_action}};
        use std::collections::HashMap;
        use StatelessPlugin::*;

        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let cases: &[(StatelessPlugin, &str, &[&str])] = &[
            (SettingsPanel, "settings", &["settings:dialog"]),
            (SettingsPanel, "settings launcher", &["settings:search"]),
            (SettingsPanel, "dashboard", &["dashboard:settings"]),
            (SettingsPanel, "theme", &["theme:dialog"]),
            (Keys, "keys", &["query:keys "]),
            (Keys, "keys Ctrl+Shift+X", &["keys:Ctrl+Shift+X"]),
            (Random, "password", &["password:generator"]),
            (Data, "data", &["data:dialog", "data:health", "data:backup", "data:folder"]),
        ];
        let explicit = HashSet::from(["settings", "keys", "random", "data", "custom"].map(str::to_owned));
        let current = |plugin: StatelessPlugin, query: &str, action: &Action,
                       enabled: &HashSet<String>, caps: Option<&HashMap<String, Vec<String>>>| {
            let routed = || search_routed(providers.plugins(), query, Some(enabled), caps)
                .iter().any(|(name, row)| name == plugin.id() && row == action);
            match plugin {
                SettingsPanel => match action.action.as_str() {
                    "settings:search" => super::super::settings_navigation::current_provider(query, action, Some(enabled), caps).is_some(),
                    "dashboard:settings" => super::super::dashboard_editor::current_provider(query, action, Some(enabled), caps),
                    "theme:dialog" => super::super::theme_provider_row_is_current(query, action, Some(enabled), caps),
                    "settings:dialog" => matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::Settings))) && routed(),
                    _ => false,
                },
                Keys if query == "keys" => action.action == "query:keys " && routed(),
                Keys => super::super::keys_search::provider_is_current(query, action, Some(enabled), caps),
                Random => matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::PasswordGenerator))) && routed(),
                Data => super::super::data_health_host::current_row(query, action, Some(enabled), caps),
                _ => unreachable!(),
            }
        };
        for &(plugin, query, expected) in cases {
            assert_eq!(editable_membership(plugin.id()), Some(plugin.into()));
            assert!(editor_target_installed(providers.plugins(), plugin.id(), PluginEditorControlKind::Enabled));
            let rows = search_routed(providers.plugins(), query, Some(&explicit), None);
            let own: Vec<_> = rows.iter().filter(|(name, _)| name == plugin.id()).map(|(_, row)| row).collect();
            assert_eq!(own.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(), expected, "{query}");
            let denied = HashMap::from([(plugin.id().to_owned(), Vec::new())]);
            assert!(!search_routed(providers.plugins(), query, Some(&explicit), Some(&denied))
                .iter().any(|(name, _)| name == plugin.id()));
            for row in own {
                assert!(current(plugin, query, row, &explicit, None), "{query}");
                assert!(!current(plugin, query, row, &explicit, Some(&denied)), "{query}");
                for pending in [None, Some(&explicit)] {
                    let members = effective_membership(pending, Some(plugin.into())).unwrap();
                    assert!(!current(plugin, query, row, &members, None), "{query}");
                }
                if plugin == Data {
                    assert!(matches!(parse_action(row), Ok(Command::Data(
                        DataCommand::Dialog | DataCommand::Health | DataCommand::Backup | DataCommand::OpenFolder
                    ))));
                }
            }
        }
        for pending in [SettingsPanel, Keys, Random, Data] {
            for canonical in [None, Some(&explicit)] {
                let members = effective_membership(canonical, Some(pending.into())).unwrap();
                let cache = providers.cached_commands(Some(&members));
                for &(sibling, query, expected) in cases {
                    let rows = search_routed(providers.plugins(), query, Some(&members), None);
                    let actual: Vec<_> = rows.iter().filter(|(name, _)| name == sibling.id())
                        .map(|(_, row)| row.action.as_str()).collect();
                    assert_eq!(actual, if sibling == pending { &[] } else { expected }, "{query}");
                }
                for (plugin, cached) in [
                    (SettingsPanel, "settings:dialog"), (Keys, "query:keys "),
                    (Random, "query:password"), (Random, "query:rand dice"),
                    (Random, "query:rand number "), (Random, "query:rand pw "),
                ] {
                    assert_eq!(cache.iter().any(|row| row.action == cached), pending != plugin, "{cached}");
                }
                assert_eq!(members.contains("custom"), canonical.is_some());
            }
        }
        // Data uses its live route. Random advertises all four stock query presets.
        let only_data = HashSet::from(["data".to_owned()]);
        assert!(providers.cached_commands(Some(&only_data)).is_empty());
        let only_random = HashSet::from(["random".to_owned()]);
        let cache = providers.cached_commands(Some(&only_random));
        assert_eq!(
            cache.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(),
            ["query:password", "query:rand dice", "query:rand number ", "query:rand pw "],
        );
        assert!(cache.iter().all(|row| row.args.is_none()));
        // An explicit profile can already omit Settings. Editing Data leaves it omitted.
        let no_settings = HashSet::from(["data", "keys", "random", "custom"].map(str::to_owned));
        let members = effective_membership(Some(&no_settings), Some(Data.into())).unwrap();
        assert!(!members.contains("settings") && !members.contains("data"));
        assert!(!search_routed(providers.plugins(), "settings", Some(&members), None)
            .iter().any(|(name, _)| name == "settings"));
        assert!(editor_target_installed(providers.plugins(), "settings", PluginEditorControlKind::Enabled));
    }

    #[::core::prelude::v1::test]
    fn pending_diagram_studio_membership_fences_search_and_keeps_sibling_installed() {
        use super::super::search_providers::{InstalledLauncherProviders, search_routed};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let canonical = HashSet::from(["diagram_studio".to_owned(), "markdown_studio".to_owned(), "custom".to_owned()]);
        assert_eq!(editable_membership("diagram_studio"), Some(StatelessPlugin::DiagramStudio.into()));
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "diagram_studio").count(), 1);
        let search = |query: &str, members: &HashSet<String>| search_routed(providers.plugins(), query, Some(members), None);
        let diagram = search("diagram studio", &canonical);
        let markdown = search("markdown studio", &canonical);
        assert!(diagram.iter().any(|(name, _)| name == "diagram_studio"));
        assert!(markdown.iter().any(|(name, _)| name == "markdown_studio"));
        for current in [None, Some(&canonical)] {
            let pending = effective_membership(current, Some(StatelessPlugin::DiagramStudio.into())).unwrap();
            assert!(!pending.contains("diagram_studio") && pending.contains("markdown_studio"));
            assert!(search("diagram studio", &pending).iter().all(|(name, _)| name != "diagram_studio"));
            assert_eq!(search("markdown studio", &pending), markdown);
            assert!(!providers.cached_commands(Some(&pending)).iter().any(|row| row.action == "query:diagram studio"));
        }
        assert!(canonical.contains("diagram_studio") && canonical.contains("custom"));
        assert_eq!(search("diagram studio", &canonical), diagram);
    }

    #[test]
    fn pending_hash_membership_hides_only_the_search_provider() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let canonical = HashSet::from(["hash_generator".to_owned(), "base_convert".to_owned()]);
        let effective = effective_membership(Some(&canonical), Some(StatelessPlugin::HashGenerator.into())).unwrap();
        assert!(!effective.contains("hash_generator"));
        assert!(effective.contains("base_convert"));
        assert!(canonical.contains("hash_generator"));

        let before = super::super::search_providers::search_routed(
            providers.plugins(), "hash", Some(&canonical), None,
        );
        let fenced = super::super::search_providers::search_routed(
            providers.plugins(), "hash", Some(effective.as_ref()), None,
        );
        assert!(before.iter().any(|(name, _)| name == "hash_generator"));
        assert!(!fenced.iter().any(|(name, _)| name == "hash_generator"));
    }

    #[test]
    fn pending_stateful_membership_hides_only_its_provider() {
        use multi_launcher::settings::PluginMembershipTarget;
        let canonical = HashSet::from(["todo".to_owned(), "snippets".to_owned(), "clipboard_modify".to_owned(), "MultiManager".to_owned(), "mouse_gestures".to_owned(), "processes".to_owned(), "custom".to_owned()]);
        for plugin in [PluginMembershipTarget::Todo, PluginMembershipTarget::Snippets, PluginMembershipTarget::ClipboardModify, PluginMembershipTarget::MultiManager, PluginMembershipTarget::MouseGestures, PluginMembershipTarget::Processes] {
            let pending = effective_membership(Some(&canonical), Some(plugin)).unwrap();
            assert!(!pending.contains(plugin.id()));
            assert!(pending.contains("custom"));
            assert_eq!(pending.len(), canonical.len() - 1);
            assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
        }
    }

    #[::core::prelude::v1::test]
    fn media_enabled_control_fences_only_exact_installed_identity() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "media" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("media"), Some(PluginMembershipTarget::Media));
        assert!(editable_membership("Media").is_none());
        let canonical = HashSet::from(["media".to_owned(), "omni_search".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Media)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["omni_search".to_owned(), "custom".to_owned()]));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Media)).unwrap();
        assert!(!implicit.contains("media"));
        assert!(implicit.contains("omni_search"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn processes_enabled_control_remains_installed_and_pending_fences_exact_identity() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let rows = providers.plugins().filter(|provider| provider.name() == "processes" && provider.capabilities().contains(&"search")).count();
        assert_eq!(rows, 1);
        assert_eq!(editable_membership("processes"), Some(PluginMembershipTarget::Processes));
        assert!(editable_membership("Processes").is_none());
        let mut installed: HashSet<String> = multi_launcher::plugin::builtin_plugin_ids().iter().map(|id| (*id).to_owned()).collect();
        assert!(installed.remove("processes"));
        let pending = effective_membership(None, Some(PluginMembershipTarget::Processes)).unwrap();
        assert_eq!(pending.as_ref(), &installed);
        assert!(pending.contains("sysinfo"));
        let canonical = HashSet::from(["processes".to_owned(), "sysinfo".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Processes)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["sysinfo".to_owned(), "custom".to_owned()]));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[test]
    fn calculator_enabled_membership_fences_only_calculator_and_keeps_dropcalc_routed() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "calculator" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("calculator"), Some(PluginMembershipTarget::Calculator));
        assert!(editable_membership("Calculator").is_none());
        let canonical = HashSet::from(["calculator".to_owned(), "dropcalc".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Calculator)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["dropcalc".to_owned(), "custom".to_owned()]));
        assert!(!super::super::calculator_search::enabled(Some(pending.as_ref()), None));
        let rows = super::super::search_providers::search_routed(providers.plugins(), "drop 1/4 2", Some(pending.as_ref()), None);
        assert!(rows.iter().any(|(provider, _)| provider == "dropcalc"));
        assert!(super::super::calculator_search::enabled(effective_membership(Some(&canonical), None).as_deref(), None));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Calculator)).unwrap();
        assert!(!implicit.contains("calculator") && implicit.contains("dropcalc"));
    }

    #[test]
    fn windows_enabled_membership_fences_exact_search_owner_and_keeps_shared_catalog_siblings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let installed = providers.plugins().filter(|provider| provider.name() == "windows" && provider.capabilities().contains(&"search")).count();
        assert_eq!(installed, usize::from(cfg!(windows)));
        assert_eq!(editable_membership("windows"), Some(PluginMembershipTarget::Windows));
        assert!(editable_membership("Windows").is_none());
        let canonical = HashSet::from(["windows".to_owned(), "virtual_desktop".to_owned(), "recording".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Windows)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["virtual_desktop".to_owned(), "recording".to_owned(), "custom".to_owned()]));
        assert!(!super::super::window_search::enabled(Some(pending.as_ref()), None));
        assert_eq!(super::super::window_search::enabled(Some(&canonical), None), cfg!(windows));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Windows)).unwrap();
        assert!(!implicit.contains("windows") && implicit.contains("virtual_desktop") && implicit.contains("recording"));
    }

    #[test]
    fn browser_tabs_enabled_membership_uses_exact_installed_owner_and_preserves_other_providers() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "browser_tabs" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("browser_tabs"), Some(PluginMembershipTarget::BrowserTabs));
        assert!(editable_membership("Browser_Tabs").is_none());
        let canonical = HashSet::from(["browser_tabs".to_owned(), "windows".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::BrowserTabs)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["windows".to_owned(), "custom".to_owned()]));
        assert!(!super::super::browser_tabs::enabled(Some(pending.as_ref()), None));
        assert!(super::super::browser_tabs::enabled(Some(&canonical), None));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::BrowserTabs)).unwrap();
        assert!(!implicit.contains("browser_tabs") && implicit.contains("windows"));
    }

    #[::core::prelude::v1::test]
    fn system_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "system" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("system"), Some(PluginMembershipTarget::System));
        assert!(editable_membership("System").is_none());
        let canonical = HashSet::from(["system", "sysinfo", "volume", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::System)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["sysinfo", "volume", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::System)).unwrap();
        assert!(!implicit.contains("system") && implicit.contains("sysinfo"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn shell_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "shell" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("shell"), Some(PluginMembershipTarget::Shell));
        assert!(editable_membership("Shell").is_none());
        let canonical = HashSet::from(["shell", "system", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Shell)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["system", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Shell)).unwrap();
        assert!(!implicit.contains("shell") && implicit.contains("system"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn task_manager_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "task_manager" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("task_manager"), Some(PluginMembershipTarget::TaskManager));
        assert!(editable_membership("Task_Manager").is_none());
        let canonical = HashSet::from(["task_manager", "system", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::TaskManager)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["system", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::TaskManager)).unwrap();
        assert!(!implicit.contains("task_manager") && implicit.contains("system"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn ip_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "ip" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("ip"), Some(PluginMembershipTarget::Ip));
        assert!(editable_membership("IP").is_none());
        let canonical = HashSet::from(["ip", "system", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Ip)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["system", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Ip)).unwrap();
        assert!(!implicit.contains("ip") && implicit.contains("system"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn missing_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "missing" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("missing"), Some(PluginMembershipTarget::Missing));
        assert!(editable_membership("Missing").is_none());
        let canonical = HashSet::from(["missing", "layout", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Missing)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["layout", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Missing)).unwrap();
        assert!(!implicit.contains("missing") && implicit.contains("layout"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn timestamp_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "timestamp" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("timestamp"), Some(PluginMembershipTarget::Timestamp));
        assert!(editable_membership("Timestamp").is_none());
        let canonical = HashSet::from(["timestamp", "ip", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Timestamp)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["ip", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Timestamp)).unwrap();
        assert!(!implicit.contains("timestamp") && implicit.contains("ip"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn notification_inbox_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "notification_inbox" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("notification_inbox"), Some(PluginMembershipTarget::NotificationInbox));
        assert!(editable_membership("Notification_Inbox").is_none());
        let canonical = HashSet::from(["notification_inbox", "timer", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::NotificationInbox)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["timer", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::NotificationInbox)).unwrap();
        assert!(!implicit.contains("notification_inbox") && implicit.contains("timer"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn layout_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "layout" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("layout"), Some(PluginMembershipTarget::Layout));
        assert!(editable_membership("layouts").is_none());
        let canonical = HashSet::from(["layout", "layouts", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Layout)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["layouts", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Layout)).unwrap();
        assert!(!implicit.contains("layout") && implicit.contains("system"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn recycle_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "recycle" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("recycle"), Some(PluginMembershipTarget::Recycle));
        assert!(editable_membership("Recycle").is_none());
        let canonical = HashSet::from(["recycle", "sysinfo", "volume", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Recycle)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["sysinfo", "volume", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Recycle)).unwrap();
        assert!(!implicit.contains("recycle") && implicit.contains("sysinfo"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn sysinfo_enabled_membership_preserves_sibling_settings() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "sysinfo" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("sysinfo"), Some(PluginMembershipTarget::SysInfo));
        assert!(editable_membership("SysInfo").is_none());
        let canonical = HashSet::from(["sysinfo", "volume", "processes", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::SysInfo)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["volume", "processes", "custom"].map(str::to_owned)));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::SysInfo)).unwrap();
        assert!(!implicit.contains("sysinfo") && implicit.contains("volume"));
        assert_eq!(effective_membership(Some(&canonical), None).unwrap().as_ref(), &canonical);
    }

    #[::core::prelude::v1::test]
    fn network_enabled_membership_fences_exact_retained_owner_and_preserves_sysinfo_and_desktop() {
        use multi_launcher::settings::PluginMembershipTarget;
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        assert_eq!(providers.plugins().filter(|provider| provider.name() == "network" && provider.capabilities().contains(&"search")).count(), 1);
        assert_eq!(editable_membership("network"), Some(PluginMembershipTarget::Network));
        assert!(editable_membership("Network").is_none());
        let canonical = HashSet::from(["network".to_owned(), "sysinfo".to_owned(), "virtual_desktop".to_owned(), "custom".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Network)).unwrap();
        assert_eq!(pending.as_ref(), &HashSet::from(["sysinfo".to_owned(), "virtual_desktop".to_owned(), "custom".to_owned()]));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Network)).unwrap();
        assert!(!implicit.contains("network") && implicit.contains("sysinfo") && implicit.contains("virtual_desktop"));
    }

    #[test]
    fn calendar_membership_fences_direct_search_and_preserves_omni() {
        use multi_launcher::settings::PluginMembershipTarget;
        assert_eq!(editable_membership("calendar"), Some(PluginMembershipTarget::Calendar));
        assert!(editable_membership("Calendar").is_none());
        let canonical = HashSet::from(["calendar", "omni_search", "notes", "todo", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Calendar)).unwrap();
        assert!(!pending.contains("calendar"));
        assert!(pending.contains("omni_search") && pending.contains("notes") && pending.contains("custom"));
        assert!(super::super::omni_search::notes_enabled(Some(&pending), None, true));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Calendar)).unwrap();
        assert!(!implicit.contains("calendar") && implicit.contains("omni_search"));
        assert!(effective_membership(Some(&canonical), None).unwrap().contains("calendar"));
        let sibling = effective_membership(Some(&canonical), Some(PluginMembershipTarget::OmniSearch)).unwrap();
        assert!(sibling.contains("calendar") && !sibling.contains("omni_search"));
    }

    #[test]
    fn omni_membership_fences_only_omni_and_preserves_direct_children() {
        use multi_launcher::settings::PluginMembershipTarget;
        assert_eq!(editable_membership("omni_search"), Some(PluginMembershipTarget::OmniSearch));
        assert!(editable_membership("Omni_Search").is_none());
        assert!(editable_membership("omni").is_none());
        let canonical = HashSet::from(["omni_search", "notes", "todo", "calendar", "folders", "bookmarks", "custom"].map(str::to_owned));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::OmniSearch)).unwrap();
        assert!(!pending.contains("omni_search"));
        assert!(["notes", "todo", "calendar", "folders", "bookmarks", "custom"].iter().all(|id| pending.contains(*id)));
        assert!(!super::super::omni_search::notes_enabled(Some(&pending), None, true));
        let restored = effective_membership(Some(&canonical), None).unwrap();
        assert!(super::super::omni_search::notes_enabled(Some(&restored), None, true));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::OmniSearch)).unwrap();
        assert!(!implicit.contains("omni_search") && implicit.contains("notes") && implicit.contains("todo"));
        let sibling = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Notes)).unwrap();
        assert!(sibling.contains("omni_search") && !sibling.contains("notes"));
    }

    #[test]
    fn notes_membership_fences_only_notes_and_preserves_omni_source() {
        use multi_launcher::settings::PluginMembershipTarget;
        assert_eq!(editable_membership("notes"), Some(PluginMembershipTarget::Notes));
        assert!(editable_membership("Notes").is_none());
        assert!(editable_membership("note").is_none());
        let canonical = HashSet::from(["notes".to_owned(), "omni_search".to_owned(), "todo".to_owned()]);
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::Notes)).unwrap();
        assert!(!pending.contains("notes"));
        assert!(pending.contains("todo"));
        assert!(super::super::omni_search::notes_enabled(Some(&pending), None, true));
        assert!(!super::super::omni_search::notes_enabled(Some(&pending), None, false));
        let implicit = effective_membership(None, Some(PluginMembershipTarget::Notes)).unwrap();
        assert!(!implicit.contains("notes") && implicit.contains("omni_search"));
        assert!(effective_membership(Some(&canonical), None).unwrap().contains("notes"));
    }

    #[test]
    fn stateful_membership_refreshes_the_same_query() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (plugin, query) in [
            (multi_launcher::settings::PluginMembershipTarget::Todo, "todo view"),
            (multi_launcher::settings::PluginMembershipTarget::Snippets, "cs"),
            (multi_launcher::settings::PluginMembershipTarget::ClipboardModify, "cm"),
            (multi_launcher::settings::PluginMembershipTarget::MultiManager, "mm"),
            (multi_launcher::settings::PluginMembershipTarget::MouseGestures, "mg edit"),
        ] {
            let canonical = HashSet::from([plugin.id().to_owned()]);
            let pending = effective_membership(Some(&canonical), Some(plugin)).unwrap();
            let search = |enabled: &HashSet<String>| {
                super::super::search_providers::search_routed(providers.plugins(), query, Some(enabled), None)
            };
            assert!(search(&canonical).iter().any(|(id, _)| id == plugin.id()), "missing provider {} for {query}", plugin.id());
            assert!(!search(&pending).iter().any(|(id, _)| id == plugin.id()), "pending provider {} for {query}", plugin.id());
            assert!(search(&canonical).iter().any(|(id, _)| id == plugin.id()), "missing provider {} for {query}", plugin.id());
        }
    }
}
