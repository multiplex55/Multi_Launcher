//! Attached Notification Inbox. The existing profile worker owns all facts and writes.
mod commands;
mod host;
mod jump;
pub(super) mod related;
use commands::SettingsEditor;
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::{
    notification_inbox::NotificationInboxPlugin,
    timer_session::{
        InboxWriteRequest, InboxClearTarget, InboxFactId, InboxPersistence, InboxReadOutcome, InboxReadRequest, InboxSnapshot,
        InboxCategory, InboxFlag, InboxSource, TimerSession, InboxAction, InboxPreferences, InboxWriteOutcome,
    },
};
use multi_launcher::plugins::timer_session::InboxWindowsConsent;
use std::hash::{DefaultHasher, Hash, Hasher};
use multi_launcher::settings::PluginMembershipTarget;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::NotificationInbox;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.,
    height: 640.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.,
    height: 320.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};

const STALE: &str = "The notification changed or is no longer available.";
const MEMORY_ONLY: &str = "Inbox history is unavailable; this session is memory only.";
const PAGE_SIZE: usize = 50;

trait DrainSource<R, C> {
    fn completed(&self, read: Option<&R>, clear: Option<&C>) -> Option<(bool, bool)>;
}

impl DrainSource<InboxReadRequest, InboxWriteRequest> for Arc<TimerSession> {
    fn completed(&self, read: Option<&InboxReadRequest>, clear: Option<&InboxWriteRequest>) -> Option<(bool, bool)> {
        let snapshot = self.try_inbox_snapshot()?;
        Some((read.is_some_and(|r| snapshot.read_outcome(r).is_some()),
            clear.is_some_and(|r| snapshot.write_outcome(r).is_some())))
    }
}

struct RetiredWrites<S = Arc<TimerSession>, R = InboxReadRequest, C = InboxWriteRequest> {
    session: S,
    read: Option<R>,
    clear: Option<C>,
}

impl<S: DrainSource<R, C>, R, C> RetiredWrites<S, R, C> {
    fn pending(&mut self) -> bool {
        let Some((read_done, clear_done)) = self.session.completed(self.read.as_ref(), self.clear.as_ref()) else { return true; };
        if read_done { self.read = None; }
        if clear_done { self.clear = None; }
        self.read.is_some() || self.clear.is_some()
    }
}

fn drain_retired<T>(writes: &mut Vec<T>, pending: impl FnMut(&mut T) -> bool) -> bool {
    writes.retain_mut(pending);
    !writes.is_empty()
}

#[derive(Default)]
pub(super) struct Retirements {
    writes: Vec<RetiredWrites>,
    epoch: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct OpenReceipt(u64);

impl Retirements {
    pub(super) fn busy(&mut self) -> bool {
        drain_retired(&mut self.writes, RetiredWrites::pending)
    }

    fn track(&mut self, writes: Option<RetiredWrites>) {
        if let Some(writes) = writes { self.writes.push(writes); }
    }

    pub(super) fn retire_direct(&mut self) { self.epoch = self.epoch.wrapping_add(1); }
    pub(super) fn open_receipt(&self) -> OpenReceipt { OpenReceipt(self.epoch) }
    fn current(&self, receipt: OpenReceipt) -> bool { self.epoch == receipt.0 }
}

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::NotificationInbox)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::NotificationInbox.id()))
}

fn mounted_provider_enabled(
    enabled: Option<&HashSet<String>>,
    pending: Option<PluginMembershipTarget>,
    uncertain: bool,
) -> bool {
    // Search controls discovery. Mounted controls depend on provider membership.
    !uncertain && membership_enabled(enabled, pending)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClearConfirmation<T = InboxClearTarget> {
    generation: u64,
    target: T,
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("notification_inbox"))
        && multi_launcher::settings::provider_search_capability_enabled(
            capabilities,
            "notification_inbox",
        )
        && action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Dialog(DialogCommand::NotificationInbox))
        )
        && search_providers::search_routed(
            [&NotificationInboxPlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "notification_inbox" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        (origin, source),
        (LauncherResultActivationOrigin::DeferredSearchEnter, ActivationSource::Enter)
            | (LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click | ActivationSource::Enter)
    ) && matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "notification_inbox")
        && current_provider(query, &result.action, enabled, capabilities)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadFilter {
    All,
    Unread,
    Read,
}

impl ReadFilter {
    fn matches(
        self,
        read: bool,
        query: &str,
        summary: &str,
        app: Option<&str>,
        body: Option<&str>,
    ) -> bool {
        (self == Self::All || (self == Self::Read) == read)
            && (query.is_empty()
                || [Some(summary), app, body]
                    .into_iter()
                    .flatten()
                    .any(|value| value.to_lowercase().contains(query)))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Group {
    #[default]
    Date,
    Source,
    Category,
    App,
}

impl Group {
    fn key(self, timestamp: &str, source: InboxSource, category: InboxCategory, app: Option<&str>) -> String {
        match self {
            Self::Date => timestamp.chars().take(10).collect(),
            Self::Source => source.label(),
            Self::Category => category.label(),
            Self::App => app.unwrap_or("Application sources").to_owned(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Filters {
    days: Option<i64>,
    source: Option<InboxSource>,
    category: Option<InboxCategory>,
    group: Group,
}

impl Filters {
    fn matches(self, now: i64, occurred: i64, source: InboxSource, category: InboxCategory,
        app: Option<&str>, app_query: &str) -> bool {
        self.days.is_none_or(|days| now.checked_sub(occurred)
            .is_some_and(|age| (0..=days * 86_400).contains(&age)))
            && self.source.is_none_or(|value| value == source)
            && self.category.is_none_or(|value| value == category)
            && (app_query.is_empty() || app.is_some_and(|name| name.to_lowercase().contains(app_query)))
    }
}

fn date(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "Unknown time".into())
}

fn page_label(total: usize, page: usize, pages: usize) -> String {
    let noun = if total == 1 { "notification" } else { "notifications" };
    format!("{total} {noun} · page {} / {pages}", page + 1)
}

fn page_limits(total: usize, requested: usize) -> (usize, usize) {
    let pages = total.div_ceil(PAGE_SIZE).max(1);
    (requested.min(pages - 1), pages)
}

fn notice(outcome: InboxReadOutcome) -> Option<&'static str> {
    match outcome {
        InboxReadOutcome::Applied | InboxReadOutcome::MemoryOnly => None,
        InboxReadOutcome::WriteFailed => Some("The Inbox could not save this change."),
        InboxReadOutcome::Stale => Some(STALE),
    }
}

pub(super) struct InboxView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    admission: Arc<RestartAdmission>,
    presentation: host::Presentation,
    lifetime: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    focus: FocusHandle,
    presentation_focus: FocusHandle,
    jump: jump::Jump,
    _jump_observers: (Subscription, Subscription),
    root: WeakEntity<RootWindow>,
    session: Arc<TimerSession>,
    snapshot: Option<InboxSnapshot>,
    selected: Option<InboxFactId>,
    pending: Option<InboxReadRequest>,
    clear: Option<ClearConfirmation>,
    clear_generation: u64,
    write_pending: Option<InboxWriteRequest>,
    related_delivery: Option<host::RelatedDelivery>,
    settings: Option<SettingsEditor>,
    settings_revision: u64,
    windows_consent: InboxWindowsConsent,
    notice: Option<String>,
    filter: ReadFilter,
    filters: Filters,
    page: usize,
    search: Entity<InputState>,
    app_filter: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl InboxView {
    fn take_writes(&mut self) -> Option<RetiredWrites> {
        if self.pending.is_none() && self.write_pending.is_none() { return None; }
        Some(RetiredWrites {
            session: self.session.clone(), read: self.pending.take(), clear: self.write_pending.take(),
        })
    }

    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<TimerSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
        admission: Arc<RestartAdmission>,
        controller: JumpModeController,
    ) -> Self {
        let lifetime = utility_mount::MountOwner::default();
        let receipt = lifetime.attach();
        let mount = MountIdentity {
            generation: receipt.generation(),
            session_epoch: receipt.owner_identity(),
        };
        let [search, app_filter] = host::filters(window, cx);
        let subscriptions = host::subscribe(&search, &app_filter, mount, window, cx);
        let focus = cx.focus_handle();
        let jump_observers = jump::observe(&focus, receipt.clone(), window, cx);
        Self {
            open: true,
            admission,
            presentation: host::Presentation::new(window),
            mount,
            resize_focus: cx.focus_handle(),
            lifetime,
            receipt,
            focus,
            presentation_focus: cx.focus_handle(),
            jump: jump::Jump::new(controller),
            _jump_observers: jump_observers,
            root,
            snapshot: session.try_inbox_snapshot(),
            session,
            selected: None,
            pending: None,
            clear: None,
            clear_generation: 0,
            write_pending: None,
            related_delivery: None,
            settings: None,
            settings_revision: 0,
            windows_consent: InboxWindowsConsent::default(),
            notice: None,
            filter: ReadFilter::All,
            filters: Filters::default(),
            page: 0,
            search,
            app_filter,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn is_current(&self, mount: MountIdentity) -> bool {
        self.open && self.mount == mount && self.receipt.is_current()
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_current(self.mount) && self.presentation.host == window.window_handle() && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.is_current(self.mount) && self.presentation.host == window.window_handle()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn retire(&mut self) {
        self.jump.retire();
        self.lifetime.retire();
        self.windows_consent.stop();
        self.settings = None;
        self.open = false;
        self.pending = None;
        self.clear = None;
        self.write_pending = None;
        self.related_delivery = None;
        self.selected = None;
        self.snapshot = None;
        self.notice = None;
    }

    fn refresh(&mut self) {
        let Some(snapshot) = self.session.try_inbox_snapshot() else {
            return;
        };
        if !snapshot.windows_capture_enabled() {
            self.windows_consent.stop();
        }
        if let Some(outcome) = self.write_pending.as_ref().and_then(|request| snapshot.write_outcome(request)) {
            self.write_pending = None;
            self.notice = commands::write_notice(outcome).map(str::to_owned);
        }
        if self.settings.as_ref().is_some_and(|editor| !editor.draft.current(&snapshot)) {
            self.settings = None;
            self.notice = Some("Inbox settings changed. Reopen settings to review them.".into());
        }
        if let Some(outcome) = self
            .pending
            .as_ref()
            .and_then(|request| snapshot.read_outcome(request))
        {
            self.pending = None;
            self.notice = notice(outcome).map(str::to_owned);
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|id| snapshot.record(id).is_none())
        {
            self.selected = None;
        }
        if self.clear.as_ref().is_some_and(|confirmation|
            !confirmation.target.matches_selection(self.selected.as_ref())
                || !snapshot.clear_target_current(&confirmation.target))
        {
            self.clear = None;
        }
        self.snapshot = Some(snapshot);
    }

    fn clear_action_current(&self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.current_action(mount, window, cx) || !self.owns_focus(window, cx)
            || self.pending.is_some() || self.write_pending.is_some() { return false; }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        !root.restart_admission.is_fenced()
            && (self.presentation.popout || root.floating_workspace.focused_window() == Some(KEY))
            && mounted_provider_enabled(root.enabled_plugins.as_ref(), root.plugin_membership_pending, root.plugin_membership_uncertain)
    }

    fn begin_clear(&mut self, mount: MountIdentity, target: InboxClearTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.clear_action_current(mount, window, cx) || self.clear.is_some()
            || !target.matches_selection(self.selected.as_ref())
            || self.session.try_inbox_snapshot().is_none_or(|snapshot| !snapshot.clear_target_current(&target))
        { return; }
        let Some(generation) = self.clear_generation.checked_add(1) else { return; };
        self.clear_generation = generation;
        self.clear = Some(ClearConfirmation { generation, target });
        self.notice = None;
        cx.notify();
    }

    fn finish_clear(&mut self, mount: MountIdentity, confirmation: &ClearConfirmation, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.clear_action_current(mount, window, cx) || self.clear.as_ref() != Some(confirmation) { return; }
        let target = self.clear.take().unwrap().target;
        if confirm && target.matches_selection(self.selected.as_ref()) {
            let Some(root) = self.root.upgrade() else { return; };
            let admission = &root.read(cx).restart_admission;
            let Some(_permit) = admission.admit() else { return; };
            if let Some(result) = admission.claim_if_unfenced(|| self.session.clear_inbox(&target)) {
                match result {
                    Ok(request) => { self.write_pending = Some(request); self.notice = None; }
                    Err(error) => self.notice = Some(error),
                }
            }
        }
        cx.notify();
    }

    fn current_action(
        &self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_current(mount) || self.presentation.rehosting || self.presentation.host != window.window_handle()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || self.settings.as_ref().is_some_and(|editor| editor.composing(cx))
            || self.search.read(cx).has_active_composition()
            || self.app_filter.read(cx).has_active_composition()
        {
            return false;
        }
        let Some(owner) = self.root.upgrade() else {
            return false;
        };
        let root = owner.read(cx);
        self.host_current(root) && !root.restart_admission.is_fenced()
            && mounted_provider_enabled(root.enabled_plugins.as_ref(), root.plugin_membership_pending, root.plugin_membership_uncertain)
            && root
                .notification_inbox_view
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            && root
                .timer_session
                .as_ref()
                .is_some_and(|session| Arc::ptr_eq(session, &self.session))
            && if self.presentation.popout {
                self.popup_active(window)
            } else {
                root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            }
    }

    fn toggle(
        &mut self,
        mount: MountIdentity,
        id: &InboxFactId,
        rendered: InboxFlag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_action(mount, window, cx)
            || self.pending.is_some() || self.write_pending.is_some() || self.clear.is_some()
            || self.selected.as_ref() != Some(id)
            || !self.owns_focus(window, cx)
        {
            return;
        }
        let Some(owner) = self.root.upgrade() else {
            return;
        };
        let root = owner.read(cx);
        if (!self.presentation.popout && root.floating_workspace.focused_window() != Some(KEY))
            || !mounted_provider_enabled(root.enabled_plugins.as_ref(), root.plugin_membership_pending, root.plugin_membership_uncertain)
        {
            return;
        }
        let Some(snapshot) = self.session.try_inbox_snapshot() else {
            self.notice = Some("Inbox is busy.".into());
            cx.notify();
            return;
        };
        if snapshot.record(id).is_none_or(|row| !rendered.matches(row)) {
            self.notice = Some(STALE.into());
        } else {
            // Hold restart admission through the nonblocking enqueue. Forced quit
            // also fences the claim, and checked shutdown drains accepted writes.
            let Some(_permit) = root.restart_admission.admit() else {
                return;
            };
            let Some(submission) = root
                .restart_admission
                .claim_if_unfenced(|| self.session.set_inbox_flag(id, rendered.toggled()))
            else {
                return;
            };
            match submission {
                Ok(request) => {
                    self.pending = Some(request);
                    self.notice = None;
                }
                Err(error) => self.notice = Some(error),
            }
        }
        self.snapshot = Some(snapshot);
        cx.notify();
    }
}

impl RootWindow {
    pub(super) fn inbox_direct_current(&self, query: &str, action: &Action) -> bool {
        mounted_provider_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending, self.plugin_membership_uncertain)
            && current_provider(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn inbox_membership_blocked(&mut self) -> bool {
        self.notification_inbox_view.is_some() || self.notification_inbox_retirements.busy()
    }

    pub(super) fn open_notification_inbox(
        &mut self,
        receipt: OpenReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.notification_inbox_retirements.current(receipt)
            || !mounted_provider_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending, self.plugin_membership_uncertain)
            || !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "notification_inbox")
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return Err("Notification Inbox requires the current launcher window.".into());
        }
        let session = self.timer_session.clone().ok_or("Inbox is unavailable.")?;
        if self.reopen_inbox_popup(receipt, window, cx)? { return Ok(()); }
        let existing = self
            .notification_inbox_view
            .as_ref()
            .map(|view| view.read(cx));
        let mount = if let Some(view) = existing
            .filter(|view| view.is_current(view.mount) && Arc::ptr_eq(&view.session, &session))
        {
            view.mount
        } else {
            if let Some(old) = self.notification_inbox_view.take() {
                let writes = old.update(cx, |view, _| { let writes = view.take_writes(); view.retire(); writes });
                self.notification_inbox_retirements.track(writes);
            }
            if self.notification_inbox_retirements.busy() {
                return Err("A previous Inbox change is still pending. Try again shortly.".into());
            }
            let root = cx.weak_entity();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| InboxView::new(root, session, window, cx, self.restart_admission.clone(), controller));
            let mount = view.read(cx).mount;
            self.notification_inbox_view = Some(view);
            mount
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        if self.floating_workspace.focused_window() != Some(KEY) {
            return Err("The Notification Inbox could not be focused in the launcher.".into());
        }
        self.refresh_notification_inbox(cx);
        self.restore_inbox_presentation(window, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn refresh_notification_inbox(&self, cx: &mut Context<Self>) {
        let Some(view) = &self.notification_inbox_view else {
            return;
        };
        let state = view.read(cx);
        if state.is_current(state.mount)
            && !state.presentation.rehosting && state.host_current(self)
            && self
                .timer_session
                .as_ref()
                .is_some_and(|session| Arc::ptr_eq(session, &state.session))
        {
            view.update(cx, |view, cx| {
                view.refresh();
                cx.notify();
            });
        }
    }
}

impl Render for InboxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_current(self.mount) || self.presentation.host != window.window_handle() {
            return Empty.into_any_element();
        }
        let publisher = self.begin_jump(cx);
        let mount = self.mount;
        let root = self.root.clone();
        let owner = cx.weak_entity();
        let mut pane = div()
            .id("notification-inbox-pane")
            .track_focus(&self.focus)
            .tab_index(0)
            .key_context("NotificationInboxPane")
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .gap(px(4.))
            .p(px(8.))
            .overflow_y_scroll()
            .overflow_x_scroll()
            .when(self.presentation.popout, |pane| pane.capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| view.escape_popup(mount,window,cx)
            )))
            .child(div().flex().flex_shrink_0().gap_2()
                .child(self.jump.fixed_button(Button::new("inbox-presentation").small()
                    .debug_selector(|| "inbox-presentation".to_owned())
                    .label(if self.presentation.popout { "Dock" } else { "Pop Out" })
                    .disabled(self.presentation.rehosting || self.composing(cx)
                        || self.windows_consent.access() == multi_launcher::plugins::timer_session::InboxWindowsAccess::Requesting)
                    .on_click(cx.listener(move |view, _, window, cx| view.request_rehost(mount, window, cx))),
                    "presentation", if self.presentation.popout { "Dock" } else { "Pop Out" }, &self.presentation_focus, cx))
                .child(self.jump.button(
                Button::new("inbox-close").small().label("Close").on_click(
                    move |_, window, app| {
                        if let Some(view) = owner.upgrade() {
                            let _ = root.update(app, |root, cx| {
                                close_inbox(root, &view, mount, window, cx)
                            });
                        }
                    },
                ), "close", "Close", true, cx
            )));
        if self.presentation.rehosting { return pane.into_any_element(); }
        if let Some(error) = &self.presentation.error {
            pane = pane.child(Label::new(error.clone()).id("inbox-presentation-error"));
        }
        if self.pending.is_some() || self.write_pending.is_some() {
            pane = pane.child(Label::new("Applying Inbox change…").id("inbox-pending"));
        }
        if let Some(message) = &self.notice {
            pane = pane.child(Label::new(message.clone()).id("inbox-notice"));
        }
        let Some(snapshot) = &self.snapshot else {
            return pane
                .child(Label::new("Loading Inbox…").id("inbox-loading"))
                .children(publisher)
                .into_any_element();
        };
        let status = match snapshot.persistence() {
            InboxPersistence::Loading => Some("Loading Inbox…"),
            InboxPersistence::MemoryOnly => Some(MEMORY_ONLY),
            InboxPersistence::WriteFailed => Some("Inbox history could not be saved."),
            InboxPersistence::Durable => None,
        };
        if let Some(message) = status {
            pane = pane.child(Label::new(message).id("inbox-persistence"));
        }
        if snapshot.dropped_events() > 0 {
            pane = pane.child(Label::new(format!("{} incoming notifications could not be retained.", snapshot.dropped_events())).id("inbox-dropped"));
        }
        if snapshot.omitted() > 0 {
            pane = pane.child(Label::new(format!("Inbox capacity omitted {} notifications.", snapshot.omitted())).id("inbox-omitted"));
        }
        if snapshot.calendar_warning() {
            pane = pane.child(Label::new("Calendar reminders need attention.").id("inbox-reminder-warning"));
        }
        if let Some(start) = snapshot.windows_started_at() {
            pane = pane.child(Label::new(format!("Windows collection began {}", date(start))).id("inbox-collection-start"));
        }
        if snapshot.windows_incomplete() {
            pane = pane.child(Label::new("Windows returned a limited snapshot. Some current toasts may be missing.").id("inbox-incomplete"));
        }
        pane = pane
            .child(
                Label::new(format!(
                    "Windows notifications · {}",
                    commands::windows_access(snapshot, &self.windows_consent).label()
                ))
                .id("inbox-windows"),
            )
            .child(
                Label::new(format!("Inbox — {} unread", snapshot.unread_count()))
                    .id("inbox-unread")
                    .text_size(px(17.)),
            )
            .child(self.jump.input(
                Input::new(&self.search)
                    .small()
                    .aria_label("Search notifications")
                    .w(px(280.))
                    .flex_shrink_0(),
                "search", "Search notifications", &self.search, cx
            ));
        let palette = appearance::current(cx).palette;
        let choice_style = gpui_kit::component::button::ButtonCustomVariant::new(cx)
            .foreground(appearance::to_hsla(palette.primary_text))
            .hover(appearance::to_hsla(palette.control_hover_fill))
            .active(appearance::to_hsla(palette.selection_fill));
        let mut filters = div().flex().flex_shrink_0().gap(px(4.));
        for (filter, label, key) in [
            (ReadFilter::All, "All", "inbox-all"),
            (ReadFilter::Unread, "Unread", "inbox-unread-filter"),
            (ReadFilter::Read, "Read", "inbox-read"),
        ] {
            filters = filters.child(self.jump.choice(
                Button::new(key)
                    .small()
                    .custom(choice_style)
                    .label(label)
                    .selected(self.filter == filter)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current_action(mount, window, cx) && view.filter != filter {
                            view.filter = filter;
                            view.page = 0;
                            cx.notify();
                        }
                    })),
                key, label, true, cx
            ));
        }
        pane = pane.child(filters);
        let current = self.filters;
        let option = |key: String, label: String, next: Filters| {
            let button = Button::new(SharedString::from(key.clone())).small().custom(choice_style).label(label.clone()).selected(current == next)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.filters == current && view.current_action(mount, window, cx) {
                        view.filters = next;
                        view.page = 0;
                        cx.notify();
                    }
                }));
            self.jump.choice(button, &key, &label, true, cx)
        };
        let line = || div().flex().flex_wrap().flex_shrink_0().gap(px(4.)).items_center();
        let mut dates = line();
        for (days, label) in [(None, "Any date"), (Some(1), "Last day"), (Some(7), "Last 7 days"), (Some(30), "Last 30 days")] {
            dates = dates.child(option(format!("inbox-date-{label}"), label.into(), Filters { days, ..current }));
        }
        let mut sources = line().child(Label::new("Source").id("inbox-source-heading"));
        for source in std::iter::once(None).chain(InboxSource::ALL.map(Some)) {
            let label = source.map_or_else(|| "All sources".into(), InboxSource::label);
            sources = sources.child(option(format!("inbox-source-{label}"), label, Filters { source, ..current }));
        }
        let mut categories = line().child(Label::new("Category").id("inbox-category-heading"));
        for category in std::iter::once(None).chain(InboxCategory::ALL.map(Some)) {
            let label = category.map_or_else(|| "All categories".into(), InboxCategory::label);
            categories = categories.child(option(format!("inbox-category-{label}"), label, Filters { category, ..current }));
        }
        let app_input = self.jump.input(
            Input::new(&self.app_filter).small().aria_label("Filter Windows app").w(px(280.)).flex_shrink_0(),
            "app-filter", "Filter Windows app", &self.app_filter, cx,
        );
        let mut groups = line().child(Label::new("Group by").id("inbox-group-heading"));
        for (group, label) in [(Group::Date, "Date"), (Group::Source, "Source"), (Group::Category, "Category"), (Group::App, "App")] {
            groups = groups.child(option(format!("inbox-group-{label}"), label.into(), Filters { group, ..current }));
        }
        pane = pane.child(dates).child(sources).child(categories).child(app_input).child(groups);
        let query = self.search.read(cx).value().to_lowercase();
        let app_query = self.app_filter.read(cx).value().to_lowercase();
        let now = chrono::Utc::now().timestamp();
        let mut rows: Vec<_> = snapshot
            .records()
            .filter(|row| {
                current.matches(now, row.occurred_at(), row.source(), row.category(), row.app(), &app_query)
                    && self.filter
                    .matches(row.read(), &query, row.summary(), row.app(), row.body())
            })
            .map(|row| {
                let timestamp = date(row.occurred_at());
                let group = current.group.key(&timestamp, row.source(), row.category(), row.app());
                (group, timestamp, row)
            })
            .collect();
        // Stock sorts groups ascending and shows the newest records first within each.
        rows.sort_by(|(a, _, left), (b, _, right)| {
            a.cmp(b)
                .then_with(|| right.occurred_at().cmp(&left.occurred_at()))
                .then_with(|| right.updated_at().cmp(&left.updated_at()))
        });
        let (page, pages) = page_limits(rows.len(), self.page);
        self.page = page;
        let page_button = |id: &'static str, label: &'static str, next: Option<usize>| {
            let button = Button::new(id)
                .small()
                .label(label)
                .disabled(next.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(next) = next
                        && view.page == page
                        && view.current_action(mount, window, cx)
                    {
                        view.page = next;
                        cx.notify();
                    }
                }));
            self.jump.button(button, id, label, next.is_some(), cx)
        };
        pane = pane.child(
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(page_button(
                    "inbox-previous",
                    "Previous page",
                    page.checked_sub(1),
                ))
                .child(
                    Label::new(page_label(rows.len(), page, pages))
                    .id("inbox-page"),
                )
                .child(page_button(
                    "inbox-next",
                    "Next page",
                    (page + 1 < pages).then_some(page + 1),
                )),
        );
        let mut previous = None;
        for (index, (group, timestamp, row)) in rows.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate() {
            if previous.as_ref() != Some(&group) {
                pane = pane.child(
                    Label::new(group.clone()).id(("inbox-group-heading-row", index)),
                );
                previous = Some(group);
            }
            let id = row.id();
            let mut hash = DefaultHasher::new();
            id.hash(&mut hash);
            let key = format!("inbox-row-{:x}", hash.finish());
            let text = format!(
                "{}{} · {timestamp}",
                if row.read() { "" } else { "● " },
                row.summary()
            );
            pane = pane.child(
                div().flex().flex_shrink_0().child(
                    self.jump.choice(Button::new(SharedString::from(key.clone()))
                        .small()
                        .custom(choice_style)
                        .label(text)
                        .selected(self.selected.as_ref() == Some(&id))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.current_action(mount, window, cx) {
                                return;
                            }
                            view.refresh();
                            if view
                                .snapshot
                                .as_ref()
                                .is_some_and(|snapshot| snapshot.record(&id).is_some())
                            {
                                view.selected = Some(id.clone());
                                if view.clear.as_ref().is_some_and(|confirmation| !confirmation.target.matches_selection(view.selected.as_ref())) {
                                    view.clear = None;
                                }
                            } else {
                                view.notice = Some(STALE.into());
                            }
                            cx.notify();
                        })), &key, "Select notification", true, cx),
                ),
            );
        }
        if let Some(row) = self.selected.as_ref().and_then(|id| snapshot.record(id)) {
            let id = row.id();
            let source_clear = row.clear_source();
            let app_clear = row.clear_app();
            let was_read = row.read();
            let pinned = row.pinned();
            let pin_id = id.clone();
            let dismiss = row.dismiss();
            let busy = self.pending.is_some() || self.write_pending.is_some() || self.clear.is_some();
            pane = pane
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .flex_shrink_0()
                        .bg(cx.theme().border),
                )
                .child(
                    Label::new(row.summary().to_owned())
                        .id("inbox-title")
                        .text_size(px(17.)),
                )
                .child(Label::new(format!("Source: {}", row.source_details())).id("inbox-source"))
                .child(
                    Label::new(format!(
                        "Occurred: {} · Updated: {}",
                        date(row.occurred_at()),
                        date(row.updated_at())
                    ))
                    .id("inbox-times"),
                );
            if let Some(app) = row.app() {
                pane = pane.child(Label::new(format!("App: {app}")).id("inbox-app"));
            }
            if row.windows_source_removed() {
                pane = pane.child(Label::new("Removed from Windows.").id("inbox-windows-removed"));
            }
            if let Some(body) = row.body() {
                pane = pane.child(Label::new(body.to_owned()).id("inbox-body"));
            }
            pane = pane.child(
                line().child(self.jump.choice(
                    Button::new("inbox-toggle-read")
                        .small()
                        .label(if was_read { "Mark unread" } else { "Mark read" })
                        .disabled(self.pending.is_some() || self.write_pending.is_some() || self.clear.is_some())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.toggle(mount, &id, InboxFlag::Read(was_read), window, cx);
                        })), "toggle-read", if was_read { "Mark unread" } else { "Mark read" }, !busy, cx
                )).child(self.jump.choice(Button::new("inbox-toggle-pin").small().disabled(busy)
                    .label(if pinned { "Unpin" } else { "Pin" })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.toggle(mount, &pin_id, InboxFlag::Pinned(pinned), window, cx);
                    })), "toggle-pin", if pinned { "Unpin" } else { "Pin" }, !busy, cx))
                .child(self.jump.button(Button::new("inbox-dismiss").small().label("Dismiss locally…").disabled(busy)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.begin_clear(mount, dismiss.clone(), window, cx);
                    })), "dismiss", "Dismiss locally", !busy, cx)),
            );
            pane = pane.child(self.record_commands(row, cx));
            pane = pane.child(self.jump.button(Button::new("inbox-clear-source").small().label("Clear this source…")
                .disabled(self.pending.is_some() || self.write_pending.is_some())
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.begin_clear(mount, source_clear.clone(), window, cx);
                })), "clear-source", "Clear this source", !self.write_busy(), cx));
            if let Some(target) = app_clear {
                pane = pane.child(self.jump.button(Button::new("inbox-clear-app").small().label("Clear this app…")
                    .disabled(self.pending.is_some() || self.write_pending.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.begin_clear(mount, target.clone(), window, cx);
                    })), "clear-app", "Clear this app", !self.write_busy(), cx));
            }
        }
        let all = snapshot.clear_all();
        pane = pane.child(self.jump.button(Button::new("inbox-clear-all").small().label("Clear all locally…")
            .disabled(self.pending.is_some() || self.write_pending.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                view.begin_clear(mount, all.clone(), window, cx);
            })), "clear-all", "Clear all locally", !self.write_busy(), cx));
        if let Some(confirmation) = self.clear.clone() {
            let confirm = confirmation.clone();
            pane = pane.child(
                div().flex().flex_col()
                    .child(Label::new(confirmation.target.prompt()).id("inbox-clear-prompt"))
                    .child(Label::new("This does not dismiss or delete notifications from Windows or their source.").id("inbox-clear-warning"))
                    .child(self.jump.button(Button::new("inbox-clear-confirm").small().label("Confirm local clear")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.finish_clear(mount, &confirm, true, window, cx);
                        })), "clear-confirm", "Confirm local clear", true, cx))
                    .child(self.jump.button(Button::new("inbox-clear-cancel").small().label("Cancel")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.finish_clear(mount, &confirmation, false, window, cx);
                        })), "clear-cancel", "Cancel local clear", true, cx)),
            );
        }
        pane.child(self.settings_controls(snapshot, cx)).children(publisher).into_any_element()
    }
}

pub(super) fn render_frame(
    view: &Entity<InboxView>,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view_state = view.read(cx);
    if !view_state.is_attached(view_state.mount) {
        return None;
    }
    let mount = view_state.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            view: view.clone(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<InboxView>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx)
                    && self.view.read(cx).is_current(self.mount)
                {
                    build_frame(root, self.view, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

fn build_frame(
    root: &mut RootWindow,
    view: Entity<InboxView>,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let fitted = root
        .floating_workspace
        .fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("notification-inbox-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.))
        .items_center()
        .justify_center()
        .child(
            Label::new("Notification Inbox")
                .id("notification-inbox-title-label")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if root.floating_workspace.focused_window() == Some(KEY) {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("notification-inbox-close")
                .small()
                .ghost()
                .w(px(28.))
                .h(px(28.))
                .px_0()
                .label("×")
                .accessibility_label("Close window")
                .tab_stop(false)
                .on_click({
                    let view = view.clone();
                    cx.listener(move |root, _, window, cx| {
                        close_inbox(root, &view, mount, window, cx)
                    })
                }),
        );
    let grip = div()
        .id("notification-inbox-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Notification Inbox")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("NotificationInboxPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").id("notification-inbox-resize-label"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "notification-inbox-floating-frame".into(),
            "Notification Inbox",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

fn close_inbox(
    root: &mut RootWindow,
    view: &Entity<InboxView>,
    mount: MountIdentity,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    if window.has_active_dialog(cx) { return; }
    let state = view.read(cx);
    if !state.is_current(mount) || state.presentation.rehosting || state.presentation.host != window.window_handle()
        || !state.host_current(root) || !window.is_window_active()
        || state.composing(cx) || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        || root.notification_inbox_view.as_ref() != Some(view)
        || window.has_active_prompt()
    {
        return;
    }
    if state.presentation.popout {
        if state.popup_active(window) {
            root.drain_host_geometry::<InboxView>(cx, false);
            window.remove_window();
        }
        return;
    }
    if !root.floating_workspace_mount_is_current(KEY,mount,cx) { return; }
    let writes = view.update(cx, |view, cx| {
        let writes = view.take_writes();
        view.retire();
        cx.notify();
        writes
    });
    root.notification_inbox_retirements.track(writes);
    root.notification_inbox_view = None;
    root.floating_workspace.unmount(KEY);
    root.focus_focused_floating_window(window, cx);
    cx.notify();
}

pub(super) fn handle_escape(
    root: &mut RootWindow,
    view: &Entity<InboxView>,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
    held: bool,
) -> bool {
    if window.has_active_dialog(cx) { return false; }
    let view_state = view.read(cx);
    if window.has_active_prompt()
        || !view_state.owns_focus(window, cx)
        || view_state.settings.as_ref().is_some_and(|editor| editor.composing(cx))
        || view_state.search.read(cx).has_active_composition()
        || view_state.app_filter.read(cx).has_active_composition()
        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
    {
        return false;
    }
    let mount = view_state.mount;
    if view_state.presentation.rehosting
        || !(if view_state.presentation.popout { view_state.popup_active(window) } else { root.floating_workspace_mount_is_current(KEY, mount, cx) }) {
        return false;
    }
    window.prevent_default();
    if !held && !root.pane_escape_latched {
        root.pane_escape_latched = true;
        close_inbox(root, view, mount, window, cx);
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn quick_tool_click_uses_the_current_inbox_opener() {
        use super::super::{ActivationSource, LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult};
        use super::{NotificationInboxPlugin, Plugin, current_activation};
        use std::collections::{HashMap, HashSet};
        let enabled = HashSet::from(["notification_inbox".into()]);
        let result = LauncherSearchResult { action: NotificationInboxPlugin.search("inbox").pop().unwrap(),
            origin: LauncherResultOrigin::Provider("notification_inbox".into()), display_label: None, hide_description: false };
        let click = |result: &LauncherSearchResult, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
            current_activation(LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click, "inbox", result, enabled, caps)
        };
        assert!(click(&result, Some(&enabled), None));
        assert!(!click(&result, Some(&HashSet::new()), None));
        let disabled = HashMap::from([("notification_inbox".into(), Vec::new())]);
        assert!(!click(&result, Some(&enabled), Some(&disabled)));
        let mut saved = result.clone();
        saved.origin = LauncherResultOrigin::Saved;
        assert!(!click(&saved, Some(&enabled), None));
    }

    #[::core::prelude::v1::test]
    fn inbox_page_label_uses_filtered_count_and_one_based_position() {
        assert_eq!(super::page_label(0, 0, 1), "0 notifications · page 1 / 1");
        assert_eq!(super::page_label(1, 0, 1), "1 notification · page 1 / 1");
        assert_eq!(super::page_label(70, 1, 2), "70 notifications · page 2 / 2");
    }

    #[::core::prelude::v1::test]
    fn inbox_filters_combine_date_source_category_and_windows_app() {
        use super::{Filters, Group, InboxCategory, InboxSource};
        let source = InboxSource::ALL[7];
        let category = InboxCategory::ALL[4];
        let filters = Filters { days: Some(7), source: Some(source), category: Some(category), group: Group::Date };
        let now = 10 * 86_400;
        let app = Some("Example.App");
        assert!(filters.matches(now, now - 7 * 86_400, source, category, app, "ample.a"));
        for timestamp in [now + 1, now - 7 * 86_400 - 1, i64::MIN] {
            assert!(!filters.matches(now, timestamp, source, category, app, ""));
        }
        assert!(!filters.matches(now, now, InboxSource::ALL[0], category, app, ""));
        assert!(!filters.matches(now, now, source, InboxCategory::ALL[0], app, ""));
        assert!(!filters.matches(now, now, source, category, None, "example"));
        assert!(Filters::default().matches(now, i64::MIN, source, category, None, ""));
        let key = |group: Group, app| group.key("2026-12-29 12:34 UTC", source, category, app);
        assert_eq!(key(Group::Date, app), "2026-12-29");
        assert_eq!(key(Group::Source, app), "Windows");
        assert_eq!(key(Group::Category, app), "Information");
        assert_eq!(key(Group::App, app), "Example.App");
        assert_eq!(key(Group::App, None), "Application sources");
    }

    #[::core::prelude::v1::test]
    fn retired_read_and_clear_block_until_exact_receipts_complete() {
        use super::{drain_retired, DrainSource, RetiredWrites};
        use std::sync::{Arc, Mutex};
        type Key = (u64, u64);
        type Published = (Option<Key>, Option<Key>);
        #[derive(Clone, Default)]
        struct Fake(Arc<Mutex<Option<Published>>>);
        impl DrainSource<Key, Key> for Fake {
            fn completed(&self, read: Option<&Key>, clear: Option<&Key>) -> Option<(bool, bool)> {
                let published = self.0.lock().unwrap();
                let (r, c) = published.as_ref()?;
                Some((read.is_some_and(|key| Some(key) == r.as_ref()),
                    clear.is_some_and(|key| Some(key) == c.as_ref())))
            }
        }
        let source = Fake::default();
        let mut retired = vec![RetiredWrites {
            session: source.clone(), read: Some((1, 7)), clear: Some((1, 8)),
        }];
        assert!(drain_retired(&mut retired, RetiredWrites::pending));
        *source.0.lock().unwrap() = Some((Some((2, 7)), Some((1, 6))));
        assert!(drain_retired(&mut retired, RetiredWrites::pending));
        assert!(retired[0].read.is_some() && retired[0].clear.is_some());
        *source.0.lock().unwrap() = Some((Some((1, 7)), Some((2, 8))));
        assert!(drain_retired(&mut retired, RetiredWrites::pending));
        assert!(retired[0].read.is_none() && retired[0].clear.is_some());
        *source.0.lock().unwrap() = Some((Some((1, 7)), Some((1, 8))));
        assert!(!drain_retired(&mut retired, RetiredWrites::pending));
        assert!(retired.is_empty());
    }
    #[::core::prelude::v1::test]
    fn membership_transition_retires_open_receipts_without_touching_session() {
        use super::{membership_enabled, PluginMembershipTarget, Retirements};
        let members = std::collections::HashSet::from(["notification_inbox".to_owned(), "timer".to_owned()]);
        assert!(membership_enabled(Some(&members), None));
        assert!(!membership_enabled(Some(&members), Some(PluginMembershipTarget::NotificationInbox)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::NotificationInbox)));
        assert!(membership_enabled(Some(&members), Some(PluginMembershipTarget::System)));
        let mut retired = Retirements::default();
        assert!(!retired.busy());
        let old = retired.open_receipt();
        assert!(retired.current(old));
        retired.retire_direct();
        assert!(!retired.current(old));
        let fresh = retired.open_receipt();
        assert!(retired.current(fresh));
        retired.retire_direct();
        assert!(!retired.current(old) && !retired.current(fresh));
        assert!(!retired.busy());
    }
    use super::{NotificationInboxPlugin, ReadFilter, current_provider, date, page_limits};
    use multi_launcher::plugin::Plugin;
    use std::collections::HashSet;

    #[test]
    fn inbox_clear_confirmation_rejects_old_callback_after_reopen() {
        let old = super::ClearConfirmation { generation: 1, target: "same target" };
        let reopened = super::ClearConfirmation { generation: 2, target: "same target" };
        assert_ne!(Some(&old), Some(&reopened));
        assert!(Some(&reopened) == Some(&reopened));
    }

    #[::core::prelude::v1::test]
    fn mounted_inbox_controls_survive_search_disabled_but_require_provider_membership() {
        use super::{mounted_provider_enabled, PluginMembershipTarget};
        use std::collections::{HashMap, HashSet};

        let members = HashSet::from(["notification_inbox".to_owned()]);
        let capabilities = HashMap::from([("notification_inbox".to_owned(), Vec::new())]);
        let action = NotificationInboxPlugin.search("inbox").pop().unwrap();
        assert!(!current_provider("inbox", &action, Some(&members), Some(&capabilities)));
        assert!(mounted_provider_enabled(Some(&members), None, false));
        assert!(!mounted_provider_enabled(Some(&HashSet::new()), None, false));
        assert!(!mounted_provider_enabled(Some(&members), Some(PluginMembershipTarget::NotificationInbox), false));
        assert!(!mounted_provider_enabled(None, Some(PluginMembershipTarget::NotificationInbox), false));
        assert!(!mounted_provider_enabled(Some(&members), None, true));
        assert!(mounted_provider_enabled(Some(&members), Some(PluginMembershipTarget::System), false));
    }

    #[test]
    fn inbox_provider_requires_current_alias_exact_action_and_membership() {
        let mut action = NotificationInboxPlugin.search("inbox").pop().unwrap();
        for alias in ["inbox", "notifications", "Notification Inbox"] {
            assert!(current_provider(alias, &action, None, None));
        }
        assert!(!current_provider(
            "notifications extra",
            &action,
            None,
            None
        ));
        assert!(!current_provider(
            "inbox",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let disabled = std::collections::HashMap::from([("notification_inbox".to_owned(), Vec::new())]);
        assert!(!current_provider("notifications", &action, None, Some(&disabled)));
        let mut forged = action.clone();
        forged.args = Some(String::new());
        assert!(!current_provider("inbox", &forged, None, None));
        action.label.push('!');
        assert!(!current_provider("inbox", &action, None, None));
    }

    #[test]
    fn inbox_search_combines_read_filter_and_only_displayed_text() {
        assert!(ReadFilter::Unread.matches(false, "timer", "Timer finished", None, None));
        assert!(!ReadFilter::Read.matches(false, "timer", "Timer finished", None, None));
        assert!(ReadFilter::Read.matches(true, "news", "Alert", Some("Daily News"), None));
        assert!(ReadFilter::All.matches(false, "text", "Alert", None, Some("Visible text")));
        assert!(!ReadFilter::All.matches(false, "text", "Alert", None, None));
        assert_eq!(page_limits(0, 4), (0, 1));
        assert_eq!(page_limits(51, 1), (1, 2));
        assert_eq!(page_limits(50, 1), (0, 1));
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
    }
}
