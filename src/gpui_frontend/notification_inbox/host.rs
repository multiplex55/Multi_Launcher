use super::*;
use multi_launcher::settings::RememberedPresentation;
use utility_host::HostedUtility;
use utility_mount::{MountReceipt, UtilityPopup};
use multi_launcher::plugins::timer_session::{InboxRelated, InboxRelatedRoute};
use std::rc::Rc;

struct RelatedIntent {
    related: InboxRelated,
    route: InboxRelatedRoute,
    mount: MountReceipt,
    identity: MountIdentity,
    focus: FocusHandle,
    source: AnyWindowHandle,
    source_native: NativeWindow,
    target: AnyWindowHandle,
    target_native: NativeWindow,
    revision: u64,
}

pub(super) struct RelatedDelivery {
    intent: Rc<RelatedIntent>,
    _delivery: utility_host::ForegroundDelivery,
}

fn owns_delivery<T>(current: Option<&Rc<T>>, requested: &Rc<T>) -> bool {
    current.is_some_and(|current| Rc::ptr_eq(current, requested))
}

impl RelatedIntent {
    fn current(this: &Rc<Self>, root: &RootWindow, view: &Entity<InboxView>, cx: &App) -> bool {
        let state = view.read(cx);
        owns_delivery(state.related_delivery.as_ref().map(|pending| &pending.intent), this)
            && this.mount.is_current()
            && this.mount.matches(&state.receipt)
            && state.is_current(this.identity)
            && state.presentation.popout
            && !state.presentation.rehosting
            && state.presentation.host == this.source
            && state.presentation.native == Some(this.source_native)
            && state.host_current(root)
            && state.session_current(root)
            && !state.write_busy()
            && root.notification_inbox_view.as_ref() == Some(view)
            && !root.restart_admission.is_fenced()
            && root.root_window == Some(this.target)
            && root.native_window == Some(this.target_native)
            && json_utility::native_host_current(&root.root_visibility, this.revision, Some(this.target_native), false)
            && !root.root_menu_or_dialog_open(&[])
            && state.session.resolve_inbox_related(&this.related, state.selected.as_ref()).as_ref() == Some(&this.route)
    }

    fn source_focused(&self, cx: &mut App) -> bool {
        checked_hash_popup_visible(self.source_native)
            && self.source.update(cx, |_, window, app| {
                checked_native_window(window).ok().flatten() == Some(self.source_native)
                    && self.focus.is_focused(window)
                    && !window.has_active_prompt()
                    && !window.has_active_dialog(app)
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            }).unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FocusTarget {
    Input(usize),
    Presentation,
    #[default]
    Pane,
}

pub(super) struct Presentation {
    pub(super) host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) error: Option<String>,
    gesture: Option<(WindowId, hash_dock::Gesture, bool)>,
    transfer_source: Option<MountReceipt>,
    prepared: Option<Prepared>,
    focus: FocusTarget,
}

impl Presentation {
    pub(super) fn new(window: &Window) -> Self {
        Self {
            host: window.window_handle(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            error: None,
            gesture: None,
            transfer_source: None,
            prepared: None,
            focus: FocusTarget::Pane,
        }
    }
}

struct Prepared {
    destination: MountReceipt,
    inputs: Vec<(Entity<InputState>, InputTransferReceipt)>,
}

fn input(
    index: usize,
    text: SharedString,
    window: &mut Window,
    cx: &mut Context<InboxView>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let field = InputState::new(window, cx);
        let field = match index {
            0 => field
                .placeholder("Search notifications")
                .character_limit(256),
            1 => field.placeholder("Filter Windows app").character_limit(256),
            _ => field,
        };
        field.default_value(text)
    })
}

pub(super) fn filters(window: &mut Window, cx: &mut Context<InboxView>) -> [Entity<InputState>; 2] {
    [0, 1].map(|index| input(index, "".into(), window, cx))
}

pub(super) fn subscribe(
    search: &Entity<InputState>,
    app_filter: &Entity<InputState>,
    mount: MountIdentity,
    window: &mut Window,
    cx: &mut Context<InboxView>,
) -> [Subscription; 2] {
    [search, app_filter].map(|field| {
        cx.subscribe_in(
            field,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if view.is_current(mount)
                    && !view.presentation.rehosting
                    && view.presentation.host == window.window_handle()
                    && (&view.search == input || &view.app_filter == input)
                    && matches!(event, InputEvent::Change)
                {
                    view.page = 0;
                    cx.notify();
                }
            },
        )
    })
}

impl InboxView {
    fn session_current(&self, root: &RootWindow) -> bool {
        root.timer_session
            .as_ref()
            .is_some_and(|session| Arc::ptr_eq(session, &self.session))
            && mounted_provider_enabled(
                root.enabled_plugins.as_ref(),
                root.plugin_membership_pending,
                root.plugin_membership_uncertain,
            )
    }

    pub(in crate::gpui_frontend) fn is_attached(&self, mount: MountIdentity) -> bool {
        !self.presentation.popout && self.is_current(mount)
    }

    fn recover_mount(
        &self,
        host: Option<AnyWindowHandle>,
        workspace: &mut floating_workspace::FloatingWorkspace,
    ) -> bool {
        if !self.is_attached(self.mount) || host != Some(self.presentation.host) {
            return false;
        }
        // A failed pop-out still replaces the view's mount. Keep the previous
        // stack position, including any newer owner selected during activation.
        workspace.mount_preserving_focus(KEY, self.mount);
        true
    }

    fn retains_dock_focus(
        &self,
        window: &Window,
        workspace: &floating_workspace::FloatingWorkspace,
    ) -> bool {
        self.is_attached(self.mount)
            && self.presentation.host == window.window_handle()
            && self.focus.is_focused(window)
            && workspace.is_mounted(KEY, self.mount)
            && workspace.focused_window() == Some(KEY)
    }

    pub(in crate::gpui_frontend) fn accepts_dock(
        &self,
        receipt: &MountReceipt,
        host: WindowId,
    ) -> bool {
        self.mounted(host, false) && self.receipt.matches(receipt)
    }
    pub(in crate::gpui_frontend) fn dock_anchor_is_focused(&self, window: &Window) -> bool {
        self.rehosting()
            && self.mounted(window.window_handle().window_id(), false)
            && self.focus.is_focused(window)
            && !window.has_active_prompt()
    }
    pub(super) fn host_current(&self, root: &RootWindow) -> bool {
        if self.presentation.popout {
            root.notification_inbox_popup.as_ref().is_some_and(|p| {
                p.window == self.presentation.host && p.native == self.presentation.native
            })
        } else {
            root.root_window == Some(self.presentation.host)
                && root.floating_workspace.is_mounted(KEY, self.mount)
        }
    }

    fn inputs(&self) -> Vec<Entity<InputState>> {
        let mut fields = vec![self.search.clone(), self.app_filter.clone()];
        if let Some(editor) = &self.settings {
            fields.extend([editor.days.clone(), editor.maximum.clone()]);
        }
        fields
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.search.read(cx).has_active_composition()
            || self.app_filter.read(cx).has_active_composition()
            || self
                .settings
                .as_ref()
                .is_some_and(|editor| editor.composing(cx))
    }
    pub(super) fn popup_active(&self, window: &Window) -> bool {
        self.presentation.popout
            && self.presentation.host == window.window_handle()
            && self.presentation.native.is_some_and(|native| {
                checked_native_window(window).ok().flatten() == Some(native)
                    && checked_hash_popup_visible(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }
    pub(super) fn request_rehost(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_action(mount, window, cx) || self.composing(cx)
            || self.windows_consent.access() == multi_launcher::plugins::timer_session::InboxWindowsAccess::Requesting
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let Some(source) = self.presentation.native else {
            return;
        };
        let revision = state
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if state.restart_admission.is_fenced()
            || !self.session_current(state)
            || current_foreground_identity() != Some(source.identity)
            || checked_native_window(window).ok().flatten() != Some(source)
            || !json_utility::native_host_current(
                &state.root_visibility,
                revision,
                Some(source),
                self.presentation.popout,
            )
        {
            return;
        }
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: revision,
        };
        let target = !self.presentation.popout;
        let receipt = self.receipt.clone();
        // Component buttons preserve the current focus on pointer activation.
        self.presentation.focus = self.focus_target(window, cx);
        self.presentation.gesture = Some((
            window.window_handle().window_id(),
            gesture,
            self.presentation.popout,
        ));
        self.presentation.rehosting = true;
        self.presentation.error = None;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost::<InboxView>(
                    target,
                    Some(gesture),
                    receipt,
                    None,
                    None,
                    cx,
                )
            });
        })
        .detach();
        cx.notify();
    }
    fn focus_target(&self, window: &Window, cx: &App) -> FocusTarget {
        if let Some(index) = self
            .inputs()
            .iter()
            .position(|field| field.read(cx).focus_handle(cx).is_focused(window))
        {
            FocusTarget::Input(index)
        } else if self.presentation_focus.is_focused(window) {
            FocusTarget::Presentation
        } else {
            FocusTarget::Pane
        }
    }

    fn focus_after_move(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.presentation.host != window.window_handle() {
            return;
        }
        if !self.rehosting() {
            match self.presentation.focus {
                FocusTarget::Input(index) => {
                    if let Some(input) = self.inputs().get(index) {
                        input.read(cx).focus_handle(cx).focus(window, cx);
                        return;
                    }
                }
                FocusTarget::Presentation => {
                    self.presentation_focus.focus(window, cx);
                    return;
                }
                FocusTarget::Pane => {}
            }
        }
        self.focus.focus(window, cx);
    }
    pub(super) fn escape_popup(
        &self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.popup_active(window)
            || !self.current_action(mount, window, cx)
            || !self.owns_focus(window, cx)
        {
            return;
        }
        let owner = cx.weak_entity();
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            if let Some(view) = owner.upgrade() {
                let _ = root.update(app, |root, cx| close_inbox(root, &view, mount, window, cx));
            }
        });
        cx.stop_propagation();
    }
}
impl HostedUtility for InboxView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::NotificationInbox;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "notification-inbox";
    const TITLE: &'static str = "Notification Inbox";
    const INITIAL: (f32, f32) = (760., 640.);
    const MINIMUM: (f32, f32) = (420., 320.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.notification_inbox_view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.notification_inbox_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.notification_inbox_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.notification_inbox_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = Self::workspace(root) {
            view.update(cx, |view, cx| {
                view.set_geometry_error(message);
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(KEY);
        } else {
            root.sync_inbox_mount(cx);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        Self::workspace(root).is_some_and(|view| view.read(cx).receipt.matches(destination))
            && root.sync_inbox_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = Self::workspace(root)
            && view
                .read(cx)
                .recover_mount(root.root_window, &mut root.floating_workspace)
        {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.notification_inbox_view.take() {
            let writes = view.update(cx, |view, cx| {
                let writes = view.take_writes();
                view.retire();
                cx.notify();
                writes
            });
            root.notification_inbox_retirements.track(writes);
        }
        if let Some(popup) = root.notification_inbox_popup.take() {
            root.notification_inbox_retiring.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.presentation.rehosting
    }
    fn transfer_requires_activation(&self) -> bool {
        true
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.composing(cx)
            && self.windows_consent.access() != multi_launcher::plugins::timer_session::InboxWindowsAccess::Requesting
    }
    fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        self.presentation
            .gesture
            .is_some_and(|(host, gesture, popout)| {
                !modal
                    && self.session_current(root)
                    && self.editor_rehost_ready(cx)
                    && !window.has_active_prompt()
                    && host == window.window_handle().window_id()
                    && checked_native_window(window).ok().flatten() == Some(gesture.source)
                    && current_foreground_identity() == Some(gesture.source.identity)
                    && json_utility::native_host_current(
                        &root.root_visibility,
                        gesture.visibility_revision,
                        Some(gesture.source),
                        popout,
                    )
                    && !root.restart_admission.is_fenced()
            })
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.rehosting()
            && self.session_current(root)
            && !self.admission.is_fenced()
            && root.notification_inbox_popup.as_ref().is_some_and(|popup| {
                self.mounted(popup.window.window_id(), true)
                    && popup.native == self.presentation.native
            })
            && self.presentation.native.is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.rehosting() || self.composing(cx)
    }
    fn close_observer_current(
        root: &RootWindow,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        root.notification_inbox_view
            .as_ref()
            .is_some_and(|view| view.read(cx).mounted(id, true))
            && root
                .notification_inbox_popup
                .as_ref()
                .is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool {
        self.presentation.popout
    }
    fn fenced(&self) -> bool {
        self.root.upgrade().is_none() || self.admission.is_fenced() || !self.open
    }
    fn receipt(&self) -> MountReceipt {
        self.receipt.clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.is_current(self.mount)
            && self.presentation.host.window_id() == id
            && self.presentation.popout == popout
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.related_delivery = None;
        self.receipt = self.lifetime.attach();
        self.mount = MountIdentity {
            generation: self.receipt.generation(),
            session_epoch: self.receipt.owner_identity(),
        };
        self.presentation.host = host;
        self.presentation.native = native;
        self.presentation.prepared = None;
        self.focus = cx.focus_handle();
        self.presentation_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.jump.rehost();
        self._jump_observers = super::jump::observe(&self.focus, self.receipt.clone(), window, cx);
        cx.notify();
    }
    fn begin_editor_transfer(
        &mut self,
        source: &MountReceipt,
        _: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if self.presentation.transfer_source.is_some()
            || !self.rehosting()
            || !self.editor_rehost_ready(cx)
            || !self.receipt.matches(source)
            || !source.is_current()
        {
            return Err("The Inbox changed before it could move.".into());
        }
        self.presentation.transfer_source = Some(source.clone());
        Ok(Some(source.generation()))
    }
    fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer_current(ticket, source, destination, popout, native, window) {
            return Err("Inbox presentation changed.".into());
        }
        let mut inputs = Vec::new();
        for (index, previous) in self.inputs().into_iter().enumerate() {
            let target = input(index, previous.read(cx).value(), window, cx);
            let check = previous
                .read(cx)
                .preflight_transfer_to(target.read(cx))
                .map_err(|_| "Finish editing before moving the Inbox.")?;
            inputs.push((target, check));
        }
        self.presentation.prepared = Some(Prepared {
            destination: destination.clone(),
            inputs,
        });
        Ok(())
    }
    fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer_current(ticket, source, destination, popout, native, window) {
            return Err("Inbox presentation changed.".into());
        }
        let current = self.inputs();
        let prepared = self
            .presentation
            .prepared
            .take()
            .filter(|p| p.destination.matches(destination) && p.inputs.len() == current.len())
            .ok_or("Inbox editor transfer expired.")?;
        let mut validated = Vec::new();
        for (previous, (target, check)) in current.into_iter().zip(prepared.inputs) {
            let transfer = previous
                .read(cx)
                .validate_transfer_to(target.read(cx), check)
                .map_err(|_| "Inbox input changed.")?;
            validated.push((previous, target, transfer));
        }
        let mut fields = Vec::new();
        for (previous, target, transfer) in validated {
            previous
                .update(cx, |old, cx| {
                    target.update(cx, |new, cx| {
                        new.apply_prevalidated_transfer_from(old, transfer, cx)
                    })
                })
                .map_err(|_| "Could not move Inbox input.")?;
            fields.push(target);
        }
        self.search = fields[0].clone();
        self.app_filter = fields[1].clone();
        if let Some(editor) = &mut self.settings {
            editor.days = fields[2].clone();
            editor.maximum = fields[3].clone();
        }
        self._subscriptions = subscribe(&self.search, &self.app_filter, self.mount, window, cx);
        Ok(())
    }
    fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        restored: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_editor_transfer(
            ticket,
            source,
            restored,
            self.popout(),
            self.presentation.native,
            window,
            cx,
        )?;
        self.commit_editor_transfer(
            ticket,
            source,
            restored,
            self.popout(),
            self.presentation.native,
            window,
            cx,
        )
    }
    fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        _: bool,
        _: Option<NativeWindow>,
        _: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.restore_editor_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &MountReceipt) {
        if ticket == Some(source.generation())
            && self
                .presentation
                .transfer_source
                .as_ref()
                .is_some_and(|original| original.matches(source))
        {
            self.presentation.prepared = None;
            self.presentation.transfer_source = None;
        }
    }
    fn set_popout(&mut self, value: bool) {
        self.presentation.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.presentation.rehosting = value;
        if value {
            self.related_delivery = None;
            self.jump.retire();
        }
        if !value {
            self.presentation.gesture = None;
            self.presentation.transfer_source = None;
            self.presentation.prepared = None;
            self.refresh();
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation.error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if value.is_some() {
            self.presentation.error = value;
        }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Native retirement yielded after focusing the dock anchor. Only
        // restore the editor while that same anchor still owns input.
        if !self.current_action(self.mount, window, cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if self.session_current(root)
            && self.retains_dock_focus(window, &root.floating_workspace)
            && root.native_window == self.presentation.native
            && checked_native_window(window).ok().flatten() == self.presentation.native
        {
            self.focus_after_move(window, cx);
        }
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_move(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_move(window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        // The close observer transfers accepted requests to root retirement.
        self.related_delivery = None;
        self.lifetime.retire();
        self.open = false;
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}

impl InboxView {
    fn transfer_current(
        &self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &Window,
    ) -> bool {
        self.rehosting()
            && self.mounted(window.window_handle().window_id(), popout)
            && self.presentation.native == native
            && self.receipt.matches(destination)
            && ticket == Some(source.generation())
            && self
                .presentation
                .transfer_source
                .as_ref()
                .is_some_and(|saved| saved.matches(source))
    }

    pub(super) fn dispatch_related(
        &mut self,
        route: multi_launcher::plugins::timer_session::InboxRelated,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.clear_action_current(self.mount, window, cx) || self.clear.is_some() {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let state = root.read(cx);
        let Some((target, native)) = state.root_window.zip(state.native_window) else {
            return false;
        };
        let Some(source_native) = self.presentation.native else {
            return false;
        };
        let Some(focus) = window.focused(cx) else {
            return false;
        };
        let Some(permit) = self.admission.admit() else {
            return false;
        };
        let revision = state
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let receipt = self.receipt.clone();
        let source = self.presentation.host;
        let popup = self.presentation.popout;
        if !json_utility::native_host_current(&state.root_visibility, revision, Some(native), false)
            || state.action_sheet.is_some()
            || state.context_favorite_popup.is_some()
            || checked_native_window(window).ok().flatten() != Some(source_native)
            || current_foreground_identity() != Some(source_native.identity)
        {
            return false;
        }
        if popup {
            let Some(resolved) = self.session.resolve_inbox_related(&route, self.selected.as_ref()) else {
                return false;
            };
            let intent = Rc::new(RelatedIntent {
                related: route,
                route: resolved,
                mount: receipt.clone(),
                identity: self.mount,
                focus,
                source,
                source_native,
                target,
                target_native: native,
                revision,
            });
            let view_id = cx.entity_id();
            let validate = intent.clone();
            let deliver = intent.clone();
            let finish = intent.clone();
            let admission = self.admission.clone();
            let delivery = root.update(cx, |_, cx| utility_host::ForegroundDelivery::start(
                cx, permit, (source, source_native), (target, native),
                move |root, foreground, cx| {
                    let Some(view) = root.notification_inbox_view.as_ref().filter(|view| view.entity_id() == view_id) else {
                        return false;
                    };
                    (foreground == source_native.identity || foreground == native.identity)
                        && RelatedIntent::current(&validate, root, view, cx)
                        && validate.source_focused(cx)
                },
                move || receipt.is_current() && !admission.is_fenced(),
                || true,
                move |root, window, cx| root.open_inbox_related(deliver.related.clone(), window, cx),
                move |root, delivered, cx| {
                    let Some(view) = root.notification_inbox_view.clone().filter(|view| view.entity_id() == view_id) else {
                        return;
                    };
                    let report = !delivered
                        && current_foreground_identity().is_some_and(|foreground| foreground == source_native.identity || foreground == native.identity)
                        && RelatedIntent::current(&finish, root, &view, cx)
                        && finish.source_focused(cx);
                    view.update(cx, |view, cx| {
                        if owns_delivery(view.related_delivery.as_ref().map(|pending| &pending.intent), &finish) {
                            view.related_delivery = None;
                            if report {
                                view.notice = Some("Could not open the related item. Check the source and try again.".into());
                                cx.notify();
                            }
                        }
                    });
                },
            ));
            self.related_delivery = Some(RelatedDelivery { intent, _delivery: delivery });
            return true;
        }
        let view = cx.entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let opened = update_kit_window_content(target, &root, cx, |root, window, cx| {
                if !receipt.is_current()
                    || root.restart_admission.is_fenced()
                    || root.root_window != Some(target)
                    || root.native_window != Some(native)
                    || !window.is_window_active()
                    || !json_utility::native_host_current(
                        &root.root_visibility,
                        revision,
                        Some(native),
                        false,
                    )
                    || current_foreground_identity() != Some(native.identity)
                    || checked_native_window(window).ok().flatten() != Some(native)
                    || window.has_active_dialog(cx)
                    || window.has_active_prompt()
                    || root.root_menu_or_dialog_open(&window.context_stack())
                    || root.notification_inbox_view.as_ref() != Some(&view)
                    || !view.read(cx).host_current(root)
                    || !view.read(cx).session_current(root)
                    || view.read(cx).presentation.rehosting
                {
                    return false;
                }
                let retained = focus.is_focused(window)
                    && root.floating_workspace.focused_window() == Some(KEY);
                retained && root.open_inbox_related(route, window, cx)
            })
            .unwrap_or(false);
            if !opened && receipt.is_current() {
                let _ = view.update(cx, |view, cx| {
                    view.notice = Some(
                        "Could not open the related item. Check the source and try again.".into(),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn blocks_inbox_root_close(&self, cx: &App) -> bool {
        self.notification_inbox_view
            .as_ref()
            .is_some_and(|view| view.read(cx).open && view.read(cx).close_blocked(cx))
            || self
                .notification_inbox_retiring
                .iter()
                .any(|item| item.native_window.is_none_or(native_window_is_valid))
    }
    fn sync_inbox_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.notification_inbox_view.as_ref()?.read(cx);
        if !view.is_attached(view.mount) || self.root_window != Some(view.presentation.host) {
            return None;
        }
        let mount = view.mount;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        }
        Some(mount)
    }
    pub(in crate::gpui_frontend) fn focus_inbox_dock(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.notification_inbox_view.clone() else {
            return false;
        };
        if !view
            .read(cx)
            .accepts_dock(receipt, window.window_handle().window_id())
            || !view.read(cx).rehosting()
            || window.has_active_prompt()
        {
            return false;
        }
        if self.sync_inbox_mount(cx).is_none() || !self.floating_workspace.raise(KEY) {
            return false;
        }
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        cx.notify();
        self.floating_workspace.focused_window() == Some(KEY)
            && view.read(cx).dock_anchor_is_focused(window)
    }
    pub(super) fn reopen_inbox_popup(
        &mut self,
        receipt: OpenReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if self.blocks_inbox_root_close(cx) {
            return Err("Notification Inbox is changing presentation or editing text.".into());
        }
        if self.notification_inbox_popup.is_none() {
            return Ok(false);
        }
        let epoch = self.search_command_epoch;
        let generation = self.launcher_results.generation;
        let query = self.query.read(cx).value();
        let accepted = self.reveal_hosted_popup_if::<InboxView>(
            window,
            cx,
            move |root, app| {
                root.notification_inbox_retirements.current(receipt)
                    && root.search_command_epoch == epoch
                    && root.launcher_results.generation == generation
                    && root.query.read(app).value() == query
                    && mounted_provider_enabled(
                        root.enabled_plugins.as_ref(),
                        root.plugin_membership_pending,
                        root.plugin_membership_uncertain,
                    )
                    && multi_launcher::settings::provider_search_capability_enabled(
                        root.enabled_capabilities.as_ref(),
                        "notification_inbox",
                    )
                    && root.notification_inbox_view.as_ref().is_some_and(|view| {
                        root.timer_session
                            .as_ref()
                            .is_some_and(|session| Arc::ptr_eq(session, &view.read(app).session))
                    })
            },
            |view, window, cx| {
                view.refresh();
                view.focus_after_move(window, cx);
                cx.notify();
            },
        );
        if !accepted {
            return Err("Restore the Notification Inbox window and try again.".into());
        }
        Ok(true)
    }
    pub(super) fn restore_inbox_presentation(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !UtilityToolKey::parse(InboxView::KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            })
        {
            return;
        }
        let Some(view) = self.notification_inbox_view.as_ref() else {
            return;
        };
        let mount = view.read(cx).mount;
        let weak = view.downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if view.is_attached(mount) && view.owns_focus(window, cx) {
                    view.request_rehost(mount, window, cx);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn related_delivery_rejects_replaced_and_retired_requests() {
        use super::{Rc, owns_delivery};
        let first = Rc::new(1);
        let replacement = Rc::new(1);
        assert!(owns_delivery(Some(&first), &first));
        assert!(!owns_delivery(Some(&replacement), &first));
        assert!(!owns_delivery(None, &first));
    }

    #[::core::prelude::v1::test]
    fn inbox_host_transfer_retains_drafts_and_pending_receipts_and_rejects_stale_mounts() {
        use super::*;
        use multi_launcher::platform::app_data::AppDataRoot;
        let directory = tempfile::tempdir().unwrap();
        let profile =
            AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let session = Arc::new(TimerSession::start(profile, Arc::new(|| {})).unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = session.try_inbox_snapshot()
                && snapshot.persistence() != InboxPersistence::Loading
            {
                break snapshot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Inbox loading timed out"
            );
            std::thread::yield_now();
        };
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (dock, view) = app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    InboxView::new(
                        WeakEntity::new_invalid(),
                        session.clone(),
                        window,
                        cx,
                        Arc::new(RestartAdmission::default()),
                        JumpModeController::new(false, Default::default(), Default::default()),
                    )
                })
            })
            .unwrap()
        });
        let (popup, _) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, _| view.clone()).unwrap()
        });
        let mut attached = gpui_test::VisualTestContext::from_window(dock, &app);
        let mut detached = gpui_test::VisualTestContext::from_window(popup, &app);
        attached.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| view.search.read(cx).focus_handle(cx).focus(window, cx));
        });
        let presentation = attached.debug_bounds("inbox-presentation").unwrap().center();
        attached.simulate_mouse_down(presentation, MouseButton::Left, Modifiers::default());
        let captured_focus = attached.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.focus_target(window, cx), FocusTarget::Input(0));
            view.focus_target(window, cx)
        });
        attached.simulate_mouse_up(presentation, MouseButton::Left, Modifiers::default());
        attached.update(|window, cx| {
            view.update(cx, |view, cx| {
                assert_eq!(view.focus_target(window, cx), FocusTarget::Input(0));
                // The simulated window has no native foreground authorization.
                // Supply the observed focus at the checked host boundary.
                view.presentation.focus = captured_focus;
                view.search.update(cx, |field, cx| {
                    field.set_value("needle", window, cx);
                    field.set_selected_range_with_direction(1..4, true, cx);
                });
                view.app_filter
                    .update(cx, |field, cx| field.set_value("example", window, cx));
                let mut editor = SettingsEditor::new(snapshot.preferences(), window, cx);
                editor
                    .days
                    .update(cx, |field, cx| field.set_value("23", window, cx));
                editor
                    .maximum
                    .update(cx, |field, cx| field.set_value("123", window, cx));
                editor.draft.toggle_source(InboxSource::ALL[0], true);
                view.settings = Some(editor);
                view.filters.days = Some(14);
            })
        });
        let (source, old_mount, ticket) = attached.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.write_pending = Some(session.clear_inbox(&snapshot.clear_all()).unwrap());
                let source = view.receipt.clone();
                view.set_rehosting(true, cx);
                let ticket = view.begin_editor_transfer(&source, true, cx).unwrap();
                (source, view.mount, ticket)
            })
        });
        let destination = detached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(true);
                assert!(!view.is_current(old_mount));
                assert!(!view.is_attached(view.mount));
                let destination = view.receipt.clone();
                assert!(
                    view.prepare_editor_transfer(ticket, &source, &source, true, None, window, cx)
                        .is_err()
                );
                view.prepare_editor_transfer(ticket, &source, &destination, true, None, window, cx)
                    .unwrap();
                view.commit_editor_transfer(ticket, &source, &destination, true, None, window, cx)
                    .unwrap();
                assert!(view.write_pending.is_some());
                view.set_rehosting(false, cx);
                destination
            })
        });
        let ticket2 = detached.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                view.focus_after_move(window, cx);
                assert!(view.search.read(cx).focus_handle(cx).is_focused(window));
                view.presentation.focus = FocusTarget::Presentation;
                view.focus_after_move(window, cx);
                assert!(view.presentation_focus.is_focused(window));
                view.set_rehosting(true, cx);
                view.begin_editor_transfer(&destination, false, cx).unwrap()
            })
        });
        attached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(false);
                let docked = view.receipt.clone();
                assert!(!view.accepts_dock(&source, window.window_handle().window_id()));
                assert!(!view.accepts_dock(&destination, window.window_handle().window_id()));
                assert!(view.accepts_dock(&docked, window.window_handle().window_id()));
                view.prepare_editor_transfer(
                    ticket2,
                    &destination,
                    &docked,
                    false,
                    None,
                    window,
                    cx,
                )
                .unwrap();
                view.commit_editor_transfer(
                    ticket2,
                    &destination,
                    &docked,
                    false,
                    None,
                    window,
                    cx,
                )
                .unwrap();
                view.set_rehosting(false, cx);
                let fields = view.inputs();
                assert_eq!(
                    fields
                        .iter()
                        .map(|f| f.read(cx).value().to_string())
                        .collect::<Vec<_>>(),
                    ["needle", "example", "23", "123"]
                );
                assert_eq!(view.search.read(cx).selected_range(), 1..4);
                assert!(view.search.read(cx).is_selection_reversed());
                assert_eq!(view.filters.days, Some(14));
                assert_eq!(
                    view.settings
                        .as_ref()
                        .unwrap()
                        .draft
                        .source_flags(InboxSource::ALL[0]),
                    (false, true)
                );
            })
        });
        // Simulate activation failure after replacing the original dock mount.
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let (original, source, ticket) = attached.update(|_, cx| {
            view.update(cx, |view, cx| {
                workspace.mount(KEY, view.mount);
                let source = view.receipt.clone();
                view.set_rehosting(true, cx);
                let ticket = view.begin_editor_transfer(&source, true, cx).unwrap();
                (view.mount, source, ticket)
            })
        });
        detached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(true);
                let candidate = view.receipt.clone();
                view.prepare_editor_transfer(ticket, &source, &candidate, true, None, window, cx)
                    .unwrap();
                assert!(!view.recover_mount(Some(dock), &mut workspace));
            })
        });
        workspace.mount(FloatingWindowKey::Calendar, original);
        attached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(false);
                let restored = view.receipt.clone();
                view.restore_editor_transfer(ticket, &source, &restored, window, cx)
                    .unwrap();
                view.set_rehosting(false, cx);
                assert!(!view.recover_mount(Some(popup), &mut workspace));
                assert!(view.recover_mount(Some(dock), &mut workspace));
                assert!(!workspace.is_mounted(KEY, original));
                assert!(workspace.is_mounted(KEY, view.mount));
                assert_eq!(
                    workspace.focused_window(),
                    Some(FloatingWindowKey::Calendar)
                );
                view.focus.focus(window, cx);
                assert!(!view.retains_dock_focus(window, &workspace));
                assert!(workspace.raise(KEY));
                assert!(view.retains_dock_focus(window, &workspace));
                let other = cx.focus_handle();
                other.focus(window, cx);
                assert!(!view.retains_dock_focus(window, &workspace));
                assert_eq!(view.search.read(cx).selected_range(), 1..4);
            });
        });
        session.shutdown().unwrap();
    }
}
