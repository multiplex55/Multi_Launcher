//! Retained JSON Text workspace and checked clipboard receipts.
use super::*;
use gpui_kit::base::Selectable;
mod floating;
mod transfer;
pub(super) use floating::{DEFAULT_SIZE, KEY, MAX_SIZE, MIN_SIZE, render_frame};
const TITLE: &str = "JSON Utility";
use multi_launcher::commands::{JsonUtilityCommand, JsonUtilityCommandHost, JsonUtilityIntent};
use multi_launcher::json_utility_session::{JsonEditorState, Transform};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let plugin = multi_launcher::plugins::json_utility::JsonUtilityPlugin;
    search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .iter()
    .any(|(name, row)| name == "json_utility" && row == action)
}

#[derive(Default)]
struct OpenHost(Option<JsonUtilityIntent>);
impl JsonUtilityCommandHost for OpenHost {
    fn open_json_utility(&mut self, intent: JsonUtilityIntent) {
        self.0 = Some(intent);
    }
}

fn receipt_current(open: bool, epoch: u64, expected: u64, active: bool) -> bool {
    open && epoch == expected && active
}
fn effect_epochs_current(source: u64, expected: u64, tree: Option<(u64, u64)>) -> bool {
    source == expected && tree.is_none_or(|(current, expected)| current == expected)
}
fn mounted_effect_current(mount: &super::utility_mount::MountReceipt, source: u64, expected: u64, tree: Option<(u64, u64)>) -> bool {
    mount.is_current() && effect_epochs_current(source, expected, tree)
}

fn apply_paste_result(
    session: &mut JsonEditorState,
    initial_projection: &mut Option<(u64, u64)>,
    checking: &mut Option<u64>,
    initial_current: bool,
    result: Result<String, ClipboardError>,
) {
    if initial_projection.is_some() && !initial_current {
        session.cancel_initial_clipboard();
        *initial_projection = None;
        *checking = None;
    }
    if result.is_ok() {
        *initial_projection = None;
        *checking = None;
    }
    session.finish_reload(result);
}

pub(super) fn native_host_current(
    visibility: &RootVisibility,
    revision: u64,
    native: Option<NativeWindow>,
    popout: bool,
) -> bool {
    #[cfg(windows)]
    {
        native.is_some_and(|window| {
            if popout {
                use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
                native_window_is_valid(window) && native_window_is_visible(window).unwrap_or(false)
                    && !unsafe { IsIconic(HWND(window.identity.hwnd as *mut _)) }.as_bool()
                    && current_foreground_identity() == Some(window.identity)
            } else { visibility.is_current_visible_revision(revision, window) }
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (native, popout);
        visibility.is_current(revision, true)
    }
}

#[derive(Default)]
pub(super) struct ClipboardLane {
    pub(super) active: bool,
    latest_initial: Option<(u64, u64)>,
}
impl ClipboardLane {
    fn queue_initial(&mut self, epoch: u64, revision: u64) {
        self.latest_initial = Some((epoch, revision));
    }
    fn invalidate(&mut self) {
        self.latest_initial = None;
    }
    fn take_ready(&mut self) -> Option<(u64, u64)> {
        if self.active {
            None
        } else {
            self.latest_initial.take()
        }
    }
}

struct GuardedClipboard {
    epoch: Arc<AtomicU64>,
    expected: u64,
    visibility: RootVisibility,
    visibility_revision: u64,
    native: Option<NativeWindow>,
    admission: Arc<RestartAdmission>,
    tree_guard: Option<(Arc<AtomicU64>, u64)>,
    mount: super::utility_mount::MountReceipt,
    popout: bool,
}
impl ClipboardBackend for GuardedClipboard {
    fn read_text(&self) -> Result<String, ClipboardError> {
        ArboardClipboardBackend.read_text()
    }
    fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
        if !mounted_effect_current(&self.mount, self.epoch.load(Ordering::Acquire), self.expected,
                self.tree_guard.as_ref().map(|(epoch, expected)| (epoch.load(Ordering::Acquire), *expected)))
            || self.admission.is_fenced()
            || !native_host_current(&self.visibility, self.visibility_revision, self.native, self.popout)
        {
            return Err(ClipboardError::Permanent(
                "JSON editor changed before copy".into(),
            ));
        }
        ArboardClipboardBackend.write_text(text)
    }
}

pub(super) struct JsonMount {
    receipt: super::utility_mount::MountReceipt,
    root_window: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) input: Entity<TextareaState>,
    pub(super) jump: super::json_jump::JsonJump,
    pub(super) tree_search: Entity<InputState>,
    pub(super) tree_scroll: gpui_kit::UniformListScrollHandle,
    pub(super) focus: FocusHandle,
    resize: FocusHandle,
    return_focus: Option<FocusHandle>,
    return_scroll: Option<Point<Pixels>>,
    escape_waiting: bool,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum PopoutIntent {
    Passive,
    Explicit { visibility_revision: u64 },
}

#[derive(Clone, Copy)]
struct PopoutRequest {
    activation_revision: u64,
    intent: PopoutIntent,
}

impl PopoutRequest {
    fn requires_activation(self) -> bool {
        matches!(self.intent, PopoutIntent::Explicit { .. })
    }

    fn current(self, activation_revision: u64, visibility_revision: u64, foreground: bool) -> bool {
        self.activation_revision == activation_revision
            && match self.intent {
                PopoutIntent::Passive => true,
                PopoutIntent::Explicit { visibility_revision: issued } => issued == visibility_revision && foreground,
            }
    }
}

pub(super) struct JsonWorkspace {
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    open_popout_after_load: bool,
    activation_revision: Arc<AtomicU64>,
    popout_request: Option<PopoutRequest>,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) visibility: RootVisibility,
    mount_owner: super::utility_mount::MountOwner,
    pub(super) mount: JsonMount,
    pub(super) tree_mode: bool,
    pub(super) session: JsonEditorState,
    intent: JsonUtilityIntent,
    pub(super) epoch: Arc<AtomicU64>,
    pub(super) tree_epoch: Arc<AtomicU64>,
    wake: Arc<HashWakeSignal>,
    pub(super) lane: ClipboardLane,
    initial_projection: Option<(u64, u64)>,
    pub(super) checking: Option<u64>,
    transfer: Option<transfer::JsonTransfer>,
}
impl std::ops::Deref for JsonWorkspace {
    type Target = JsonMount;
    fn deref(&self) -> &Self::Target { &self.mount }
}
impl std::ops::DerefMut for JsonWorkspace {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.mount }
}
impl JsonMount {
    fn new(window: &mut Window, cx: &mut Context<JsonWorkspace>, owner: &super::utility_mount::MountOwner,
        root_window: AnyWindowHandle, native: Option<NativeWindow>, return_focus: Option<FocusHandle>, return_scroll: Point<Pixels>, jump_controller: JumpModeController) -> Self {
        let receipt = owner.attach();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("Enter JSON")
        });
        let focus = cx.focus_handle();
        let tree_search = cx.new(|cx| InputState::new(window, cx).placeholder("Keys or values"));
        let search_receipt = receipt.clone();
        let search_subscription = cx.subscribe(&tree_search, move |this: &mut JsonWorkspace, input: Entity<InputState>, event: &InputEvent, cx: &mut Context<JsonWorkspace>| {
            if !search_receipt.is_current() || !matches!(event, InputEvent::Change) || !this.open || this.rehosting || !this.tree_mode || this.admission.is_fenced() { return; }
            this.tree_epoch.fetch_add(1, Ordering::AcqRel);
            let fields = this.session.tree_search_fields();
            this.session.tree_set_search(input.read(cx).value().to_string(), fields);
            this.service(cx);
        });
        let input_receipt = receipt.clone();
        let subscription = cx.subscribe(
            &input,
            move |this: &mut JsonWorkspace,
             input: Entity<TextareaState>,
             event: &InputEvent,
             cx: &mut Context<JsonWorkspace>| {
                if !input_receipt.is_current() || !matches!(event, InputEvent::Change) || !this.open || this.rehosting || this.admission.is_fenced()
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                if value != this.session.source() {
                    this.epoch.fetch_add(1, Ordering::AcqRel);
                    this.lane.invalidate();
                    this.initial_projection = None;
                    this.checking = None;
                    this.session.set_source(value);
                    this.service(cx);
                    cx.notify();
                }
            },
        );
        let focus_receipt = receipt.clone();
        let focus_subscription = cx.on_focus_out(&focus, window, move |this: &mut JsonWorkspace, _, _, cx| { if focus_receipt.is_current() { this.escape_waiting = false; if this.mount.jump.controller.retire() { cx.notify(); } } });
        let jump = super::json_jump::JsonJump::new(jump_controller, cx);
        Self { receipt, root_window, native, input, jump, tree_search, tree_scroll: gpui_kit::UniformListScrollHandle::default(),
            focus, resize: cx.focus_handle(), return_focus, return_scroll: Some(return_scroll), escape_waiting: false,
            _subscriptions: vec![subscription, focus_subscription, search_subscription] }
    }
}
impl JsonWorkspace {
    pub(super) fn pin_activation_guard(&self) -> (Arc<AtomicU64>, u64) {
        (self.activation_revision.clone(), self.activation_revision.load(Ordering::Acquire))
    }
    pub(super) fn mount_receipt(&self) -> super::utility_mount::MountReceipt { self.mount.receipt.clone() }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount.receipt.is_current() && self.root_window.window_id() == id
    }
    pub(super) fn replace_mount(&mut self, root_window: AnyWindowHandle, native: Option<NativeWindow>, origin: Option<FocusHandle>, offset: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let jump_controller = self.mount.jump.controller.fresh();
        let return_focus = origin.or_else(|| self.mount.return_focus.clone());
        let return_scroll = self.mount.return_scroll.unwrap_or(offset);
        let mut mount = JsonMount::new(window, cx, &self.mount_owner, root_window, native, return_focus, return_scroll, jump_controller);
        mount.tree_scroll = self.mount.tree_scroll.clone();
        let text = self.session.source().to_owned();
        let query = self.session.tree_search_query().to_owned();
        mount.input.update(cx, |input, cx| input.set_value(text, window, cx));
        mount.tree_search.update(cx, |input, cx| input.set_value(query, window, cx));
        self.mount = mount;
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool { self.focus.is_focused(window) || self.focus.contains_focused(window, cx) }
    pub(super) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting { self.focus.focus(window, cx); return; }
        if self.tree_mode { self.tree_search.focus_handle(cx).focus(window, cx); }
        else { self.input.focus_handle(cx).focus(window, cx); }
    }
    pub(super) fn finish_dock_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_editor(window, cx); }
    }
    pub(super) fn finish_popout_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let authorized = self.popout_requires_activation() && self.popout_activation_current();
        self.popout_request = None;
        if authorized && self.focus.is_focused(window) {
            self.focus_editor(window, cx);
        }
    }
    pub(super) fn popout_requires_activation(&self) -> bool {
        self.popout_request.is_some_and(PopoutRequest::requires_activation)
    }
    pub(super) fn passive_popout_pending(&self) -> bool {
        self.rehosting && self.popout && self.popout_request.is_some_and(|request| !request.requires_activation())
    }
    pub(super) fn popout_activation_current(&self) -> bool {
        self.open && self.popout && self.mount_receipt().is_current() && !self.admission.is_fenced()
            && self.native.is_some_and(native_window_is_valid)
            && self.popout_request.is_some_and(|request| {
                let revision = self.visibility.request_revision.load(Ordering::Acquire);
                request.current(
                    self.activation_revision.load(Ordering::Acquire), revision,
                    native_host_current(&self.visibility, revision, self.native, true),
                )
            })
    }
    pub(super) fn can_rehost(&self) -> bool {
        self.open && !self.rehosting && !self.lane.active && self.checking.is_none() && !self.admission.is_fenced()
    }
    fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_with_intent(popout, false, cx);
    }
    fn request_rehost_with_intent(&mut self, popout: bool, passive: bool, cx: &mut Context<Self>) {
        if !self.can_rehost() || self.popout == popout { return; }
        let source = self.mount_receipt();
        let gesture = (!passive).then_some(self.native).flatten().map(|source| hash_dock::Gesture {
                source,
                foreground_authorized: native_window_is_valid(source) && current_foreground_identity() == Some(source.identity),
                visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            });
        self.retire_jump(cx);
        self.rehosting = true;
        let activation_revision = self.activation_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.popout_request = popout.then(|| PopoutRequest {
            activation_revision,
            intent: if passive { PopoutIntent::Passive } else {
                PopoutIntent::Explicit {
                    visibility_revision: gesture.map_or_else(
                        || self.visibility.request_revision.load(Ordering::Acquire),
                        |gesture| gesture.visibility_revision,
                    ),
                }
            },
        });
        let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_json_rehost(popout, gesture, source, cx)); }).detach();
        cx.notify();
    }
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        root_window: AnyWindowHandle,
        admission: Arc<RestartAdmission>,
        visibility: RootVisibility,
        native: Option<NativeWindow>,
        intent: JsonUtilityIntent,
        return_focus: Option<FocusHandle>,
        return_scroll: Point<Pixels>,
        jump_controller: JumpModeController,
    ) -> Self {
        let mount_owner = super::utility_mount::MountOwner::default();
        let mount = JsonMount::new(window, cx, &mount_owner, root_window, native, return_focus, return_scroll, jump_controller);
        let mut session = JsonEditorState::default();
        session.begin_initialize();
        Self { open: false, popout: false, rehosting: false, presentation_error: None, geometry_error: None, open_popout_after_load: false, activation_revision: Arc::new(AtomicU64::new(0)), popout_request: None, root, admission, visibility, mount_owner, mount, tree_mode: false, session, intent,
            epoch: Arc::new(AtomicU64::new(1)), tree_epoch: Arc::new(AtomicU64::new(1)),
            wake: Arc::new(HashWakeSignal::default()), lane: ClipboardLane::default(),
            initial_projection: None, checking: None, transfer: None }
    }
    fn mount_passive(&mut self, cx: &mut Context<Self>) {
        self.session.cancel_initial_clipboard();
        self.open = true;
        self.start_wake(cx);
        cx.notify();
    }
    pub(super) fn service(&mut self, cx: &mut Context<Self>) {
        let before_tree = self.session.tree_stamp();
        if self.initial_projection.is_some_and(|(epoch, revision)| {
            !receipt_current(
                self.open,
                self.epoch.load(Ordering::Acquire),
                epoch,
                !self.admission.is_fenced()
                    && native_host_current(&self.visibility, revision, self.native, self.popout),
            )
        }) {
            self.tree_epoch.fetch_add(1, Ordering::AcqRel);
            self.initial_projection = None;
            self.checking = None;
            self.session.cancel_initial_clipboard();
        }
        if self.session.tree_search_status().2 {
            self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        }
        let wake = self.wake.clone();
        self.session.service_projection(|| {
            let wake = wake.clone();
            Arc::new(move || wake.notify())
        });
        if before_tree != self.session.tree_stamp() {
            self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        }
        if !self.session.loading_clipboard() && self.initial_projection.take().is_some() {
            self.checking = None;
        }
        if self.open_popout_after_load && self.checking.is_none() && !self.lane.active {
            self.open_popout_after_load = false;
            self.request_rehost(true, cx);
        }
        if let Some(index) = self.session.tree_take_reveal() {
            if self.mount.receipt.is_current() {
                self.tree_scroll.scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }
    fn reopen(
        &mut self,
        intent: JsonUtilityIntent,
        origin: Option<FocusHandle>,
        offset: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let first_open = !self.open;
        if first_open {
            if !self.mount.receipt.is_current() {
                let root_window = self.root_window;
                let native = self.native;
                self.replace_mount(root_window, native, origin.clone(), offset, window, cx);
            }
            self.wake.close();
            self.session.close();
            self.session = JsonEditorState::default();
            self.wake = Arc::new(HashWakeSignal::default());
        }
        self.session.begin_initialize();
        self.open = true;
        self.intent = intent;
        self.tree_scroll = gpui_kit::UniformListScrollHandle::default();
        self.tree_search.update(cx, |input, cx| input.set_value("", window, cx));
        self.return_focus = origin;
        self.return_scroll = Some(offset);
        self.initial_projection = None;
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if first_open {
            self.start_wake(cx);
        }
        let epoch = self.epoch.load(Ordering::Acquire);
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.checking = Some(epoch);
        self.lane.queue_initial(epoch, revision);
        self.drain_initial(cx);
        if self.tree_mode { self.tree_search.focus_handle(cx).focus(window, cx); }
        else { self.input.focus_handle(cx).focus(window, cx); }
        cx.notify();
    }
    fn drain_initial(&mut self, cx: &mut Context<Self>) {
        let Some((epoch, revision)) = self.lane.take_ready() else {
            return;
        };
        if receipt_current(
            self.open,
            self.epoch.load(Ordering::Acquire),
            epoch,
            !self.admission.is_fenced()
                && native_host_current(&self.visibility, revision, self.native, self.popout),
        ) {
            self.read_clipboard(true, cx);
        } else {
            self.checking = None;
        }
    }
    fn sync_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.session.source().to_owned();
        if self.input.read(cx).value().as_str() != text {
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }
    fn start_wake(&self, cx: &mut Context<Self>) {
        let wake = self.wake.clone();
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while wake.wait().await {
                let Some(view) = owner.upgrade() else {
                    break;
                };
                let root_window = cx.update(|app| view.read(app).root_window);
                let Ok(current) =
                    update_kit_window_content(root_window, &view, cx, |view, window, cx| {
                        if !view.open {
                            return false;
                        }
                        view.service(cx);
                        if view.mount.receipt.is_current() { view.sync_input(window, cx); }
                        true
                    })
                else {
                    break;
                };
                if !current {
                    break;
                }
            }
        })
        .detach();
    }
    fn read_clipboard(&mut self, initial: bool, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.lane.active {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            if initial {
                self.checking = None;
            }
            return;
        };
        self.lane.active = true;
        let expected = self.epoch.load(Ordering::Acquire);
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let owner = cx.entity().downgrade();
        let mount = self.mount.receipt.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            ArboardClipboardBackend.read_text()
        });
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = owner.upgrade() else {
                return;
            };
            let root_window = cx.update(|app| view.read(app).root_window);
            let _ = update_kit_window_content(root_window, &view, cx, |view, window, cx| {
                view.lane.active = false;
                if !receipt_current(
                    view.open,
                    view.epoch.load(Ordering::Acquire),
                    expected,
                    mount.is_current() && !view.admission.is_fenced()
                        && native_host_current(&view.visibility, visibility_revision, view.native, view.popout),
                ) {
                    if view.checking == Some(expected) {
                        view.checking = None;
                    }
                    view.drain_initial(cx);
                    cx.notify();
                    return;
                }
                if initial {
                    view.session.finish_initialize(result);
                    view.initial_projection = Some((expected, visibility_revision));
                } else {
                    let initial_current =
                        view.initial_projection.is_none_or(|(epoch, revision)| {
                            receipt_current(
                                view.open,
                                view.epoch.load(Ordering::Acquire),
                                epoch,
                                !view.admission.is_fenced()
                                    && native_host_current(&view.visibility, revision, view.native, view.popout),
                            )
                        });
                    apply_paste_result(
                        &mut view.session,
                        &mut view.initial_projection,
                        &mut view.checking,
                        initial_current,
                        result,
                    );
                }
                view.service(cx);
                view.sync_input(window, cx);
                view.drain_initial(cx);
            });
        })
        .detach();
        cx.notify();
    }
    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.lane.active || self.checking.is_some() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.lane.active = true;
        let expected = self.epoch.load(Ordering::Acquire);
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let epoch = self.epoch.clone();
        let visibility = self.visibility.clone();
        let native = self.native;
        let popout = self.popout;
        let admission = self.admission.clone();
        let mount = self.mount.receipt.clone();
        let worker_mount = mount.clone();
        let text = self.session.source().to_owned();
        let owner = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let mut session = JsonEditorState::default();
            session.set_source(text);
            session.copy(&GuardedClipboard {
                epoch,
                expected,
                visibility,
                visibility_revision,
                native,
                admission,
                tree_guard: None,
                mount: worker_mount,
                popout,
            });
            session
        });
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = owner.upgrade() else {
                return;
            };
            let root_window = cx.update(|app| view.read(app).root_window);
            let _ = update_kit_window_content(root_window, &view, cx, |view, _, cx| {
                view.lane.active = false;
                if receipt_current(
                    view.open,
                    view.epoch.load(Ordering::Acquire),
                    expected,
                    mount.is_current() && !view.admission.is_fenced()
                        && native_host_current(&view.visibility, visibility_revision, view.native, view.popout),
                ) {
                    view.session.accept_copy_feedback(&result);
                }
                view.drain_initial(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn copy_tree(&mut self, stamp: multi_launcher::json_utility_session::TreeStamp, kind: multi_launcher::json_utility_session::TreeCopyKind, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || !self.tree_mode || self.lane.active || self.checking.is_some() { return; }
        let Some(request) = self.session.tree_copy_request(stamp, kind) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        self.lane.active = true;
        let expected = self.epoch.load(Ordering::Acquire);
        let expected_tree = self.tree_epoch.load(Ordering::Acquire);
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let mount = self.mount.receipt.clone();
        let backend = GuardedClipboard { epoch: self.epoch.clone(), expected, visibility: self.visibility.clone(), visibility_revision, native: self.native, admission: self.admission.clone(), tree_guard: Some((self.tree_epoch.clone(), expected_tree)), mount: mount.clone(), popout: self.popout };
        let owner = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move { let _permit = permit; let result = request.execute(&backend); (request, result) });
        cx.spawn(async move |_, cx| {
            let (request, result) = task.await;
            let Some(view) = owner.upgrade() else { return; };
            let root_window = cx.update(|app| view.read(app).root_window);
            let _ = update_kit_window_content(root_window, &view, cx, |view, _, cx| {
                view.lane.active = false;
                if receipt_current(view.open && view.tree_mode, view.epoch.load(Ordering::Acquire), expected,
                    effect_epochs_current(view.epoch.load(Ordering::Acquire), expected, Some((view.tree_epoch.load(Ordering::Acquire), expected_tree)))
                    && mount.is_current() && !view.admission.is_fenced() && native_host_current(&view.visibility, visibility_revision, view.native, view.popout)) {
                    view.session.finish_tree_copy(&request, result);
                }
                view.drain_initial(cx); cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn transform(&mut self, transform: Transform, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.checking.is_some() {
            return;
        }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.lane.invalidate();
        self.initial_projection = None;
        self.checking = None;
        self.session.transform(transform);
        self.sync_input(window, cx);
        self.service(cx);
    }
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting { return; }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.lane.invalidate();
        self.initial_projection = None;
        self.checking = None;
        self.session.clear();
        self.sync_input(window, cx);
        self.service(cx);
        if self.tree_mode { self.tree_search.focus_handle(cx).focus(window, cx); }
        else { self.input.focus_handle(cx).focus(window, cx); }
    }
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.upgrade().is_some_and(|root| root.read(cx).structured_pins.saved(Panel::JsonUtilityDialog)) { return; }
        if !self.open || self.rehosting {
            return;
        }
        let owned = window.is_window_active() && (self.contains_focus(window, cx)
            || !self.popout && self.root.upgrade().is_some_and(|root| root.read(cx).floating_workspace.focused_window() == Some(KEY)));
        let popout = self.popout;
        let origin = self.return_focus.take();
        let offset = self.return_scroll.take();
        if popout { let _ = self.root.update(cx, |root, cx| root.drain_json_native_geometry(cx, true)); }
        self.shutdown();
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.tree_search.update(cx, |input, cx| input.set_value("", window, cx));
        self.tree_scroll = gpui_kit::UniformListScrollHandle::default();
        let _ = self.root.update(cx, |root, cx| {
            panel_stack::retire(&mut root.panel_stack, Panel::JsonUtilityDialog);
            root.floating_workspace.unmount(KEY);
            if popout {
                root.drain_json_native_geometry(cx, true);
                if let Some(popup) = root.json_popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.json_retiring.push(retiring);
                    let root_weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        let retired = remove_and_wait_for_hash_window(cx, retiring).await;
                        if retired { let _ = root_weak.update(cx, |root, _| root.json_retiring.retain(|item| item.window.window_id() != retiring.window.window_id())); }
                    }).detach();
                }
            } else if owned && !root.restart_admission.is_fenced() {
                if let Some(focus) =
                    origin.filter(|focus| root.focus_handle.contains(focus, window))
                {
                    if let Some(offset) = offset {
                        root.root_scroll.set_offset(offset);
                    }
                    focus.focus(window, cx);
                } else {
                    root.query.focus_handle(cx).focus(window, cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn shutdown(&mut self) {
        self.mount.jump.controller.retire();
        self.open = false;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.mount_owner.retire();
        self.transfer = None;
        self.popout_request = None;
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.lane.invalidate();
        self.initial_projection = None;
        self.checking = None;
        self.wake.close();
        self.session.close();
        self.session = JsonEditorState::default();
        self.mount._subscriptions.clear();
        self.return_focus = None;
        self.return_scroll = None;
    }
    pub(super) fn draft(&self) -> Option<String> {
        self.open.then(|| self.session.source().to_owned())
    }
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        let contexts = window.context_stack();
        if !self.open
            || !self.focus.contains_focused(window, cx)
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
        {
            return false;
        }
        if !held && !self.escape_waiting {
            self.escape_waiting = true;
            self.close(window, cx);
        }
        true
    }
}
impl Drop for JsonWorkspace {
    fn drop(&mut self) {
        self.mount_owner.retire();
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.wake.close();
    }
}
impl JsonWorkspace {
    #[inline(never)]
    fn render_source(&self, draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let editor = Textarea::new(&self.input).aria_label("JSON text").tab_index(0).readonly(self.rehosting);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(if self.popout { 0. } else { 100. }))
            .child(self.mount.jump.wrap_source_editor(editor.h_full(), draft, cx))
            .into_any_element()
    }

    #[inline(never)]
    fn render_toolbar(&self, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount_receipt();
        let rehost_mount = mount.clone();
        let copy_mount = mount.clone();
        let paste_mount = mount.clone();
        let clear_mount = mount.clone();
        let first = self.intent == JsonUtilityIntent::Minify;
        let checking = self.checking.is_some();
        let actions = if first {
            [("Minify", Transform::Minify), ("Format", Transform::Format)]
        } else {
            [("Format", Transform::Format), ("Minify", Transform::Minify)]
        };
        let buttons = actions
            .into_iter()
            .map(|(name, action)| {
                let mount = mount.clone();
                let button = Button::new(SharedString::from(format!("json-{name}")))
                    .label(name).small()
                    .tab_stop(!checking && !self.rehosting)
                    .disabled(checking || self.rehosting)
                    .on_click(
                        cx.listener(move |view, _, window, cx| { if mount.is_current() { view.transform(action, window, cx); } }),
                    );
                if name == "Format" { self.mount.jump.wrap(button.track_focus(&self.mount.jump.format), super::json_jump::Role::Format, if checking { None } else { jump_draft.clone() }, cx) } else { button.into_any_element() }
            })
            .collect::<Vec<_>>();

        let busy = self.rehosting;
        let can_rehost = self.can_rehost();
        let actions = div().flex().flex_wrap().gap_1()
            .children(buttons)
            .child(Button::new("json-copy").label("Copy Result").small()
                .tab_stop(!busy && !self.lane.active && !checking)
                .disabled(busy || self.lane.active || checking)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if copy_mount.is_current() { view.copy(cx); }
                })))
            .child(Button::new("json-paste").label("Paste from Clipboard").small()
                .tab_stop(!busy && !self.lane.active).disabled(busy || self.lane.active)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if paste_mount.is_current() { view.read_clipboard(false, cx); }
                })))
            .child(Button::new("json-clear").label("Clear").small().tab_stop(!busy).disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if clear_mount.is_current() { view.clear(window, cx); }
                })));
        div().flex().flex_col().gap_1()
            .child(div().flex().child(Button::new("json-rehost").label(if self.popout { "Dock" } else { "Pop Out" })
                .small().tab_stop(can_rehost).disabled(!can_rehost)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if rehost_mount.is_current() { view.request_rehost(!view.popout, cx); }
                }))))
            .child(actions)
            .child(self.render_view_modes(cx))
            .into_any_element()
    }

    #[inline(never)]
    fn render_view_modes(&self, cx: &mut Context<Self>) -> AnyElement {
        div().flex().gap_1()
            .children([(false, "Text", "json-view-text"), (true, "Tree", "json-view-tree")].into_iter().map(|(tree, label, id)| {
                let mount = self.mount_receipt();
                Button::new(id).label(label).small().tab_stop(!self.rehosting).disabled(self.rehosting)
                    .selected(self.tree_mode == tree)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if mount.is_current() && !view.rehosting && view.tree_mode != tree {
                            view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                            view.tree_mode = tree;
                            cx.notify();
                        }
                    }))
            }))
            .into_any_element()
    }
}

impl Render for JsonWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            return Empty.into_any_element();
        }
        let scope = super::json_jump::Scope::new(self);
        let jump_draft = self.mount.jump.begin(scope, window);
        let jump_receipt = self.mount_receipt();
        let jump_host = self.mount.root_window.window_id();
        let jump_publisher = jump_draft.clone().map(|draft| self.mount.jump.publish_draft(draft, cx, jump_receipt, jump_host, scope));
        let mount = self.mount_receipt();
        let escape_action = mount.clone();
        let escape_key = mount.clone();
        let escape_release = mount.clone();
        let toolbar = self.render_toolbar(jump_draft.clone(), cx);
        let error = self
            .session
            .parse_error()
            .map(ToString::to_string)
            .or_else(|| self.session.worker_error().map(str::to_owned));
        let feedback = self.session.feedback().map(|result| match result {
            Ok(message) | Err(message) => message.clone(),
        });
        let tree_panel = self.tree_mode.then(|| super::json_tree::render(self, jump_draft.clone(), cx));
        div()
            .id("json-utility-pane")
            .role(Role::Group)
            .aria_label(TITLE)
            .key_context("JsonUtilityWindow")
            .w_full()
            .when(self.popout && !self.tree_mode, |body| body.h_full())
            .when(!self.popout, |body| body.flex_1().min_h(px(0.0)).overflow_y_scroll())
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .track_focus(&self.focus)
            .capture_action(
                cx.listener(move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if escape_action.is_current() && view.escape(window, cx, false) {
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if window.default_prevented() { return; }
                if escape_key.is_current() && event.keystroke.key == "w" && event.keystroke.modifiers.control
                    && view.focus.contains_focused(window, cx) && !window.has_active_dialog(cx)
                    && view.root.upgrade().is_some_and(|root| root.read(cx).structured_pins.saved(Panel::JsonUtilityDialog)) {
                    cx.stop_propagation();
                    return;
                }
                if escape_key.is_current() && event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.escape(window, cx, event.is_held)
                {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(move |view, event: &gpui_kit::KeyUpEvent, _, _| {
                if escape_release.is_current() && event.keystroke.key == "escape" {
                    view.escape_waiting = false;
                }
            }))
            .child(toolbar)
            .when(!self.tree_mode, |body| body.child(self.render_source(jump_draft.clone(), cx)))
            .children(tree_panel)
            .children(jump_publisher)
            .children(self.checking.is_some().then(|| {
                div()
                    .id("json-checking-clipboard")
                    .role(Role::Status)
                    .aria_label("Checking clipboard JSON…")
                    .child("Checking clipboard JSON…")
            }))
            .children(error.map(|message| {
                div()
                    .id("json-error")
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .child(message)
            }))
            .children(feedback.map(|message| {
                div()
                    .id("json-feedback")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .child(message)
            }))
            .children(self.presentation_error.as_ref().map(|message| Label::new(message.clone())))
            .children(self.geometry_error.as_ref().map(|message| Label::new(message.clone())))
            .into_any_element()
    }
}
impl RootWindow {
    pub(super) fn mount_pinned_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.json_view.is_some() { return; }
        let Some(root_window) = self.root_window else { return; };
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| JsonWorkspace::new(window, cx, root, root_window, self.restart_admission.clone(), self.root_visibility.clone(), self.native_window, JsonUtilityIntent::General, None, point(px(0.0), px(0.0)), self.search_jump_mode.fresh()));
        view.update(cx, |view, cx| view.mount_passive(cx));
        self.json_view = Some(view.clone());
        self.sync_json_workspace_mount(cx);
        panel_stack::ensure(&mut self.panel_stack, Panel::JsonUtilityDialog);
        let popout = multi_launcher::settings::UtilityToolKey::parse("json-utility").ok().is_some_and(|key| self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        if popout { view.update(cx, |view, cx| view.request_rehost_with_intent(true, true, cx)); }
    }
    pub(super) fn retire_json_workspace(&mut self, cx: &mut Context<Self>) {
        self.drain_json_native_geometry(cx, true);
        self.floating_workspace.unmount(KEY);
        if let Some(view) = self.json_view.take() { view.update(cx, |view, _| view.shutdown()); }
    }
    pub(super) fn open_json_utility(
        &mut self,
        intent: JsonUtilityIntent,
        origin: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut host = OpenHost::default();
        multi_launcher::commands::handlers::handle_json_utility(
            &mut host,
            &JsonUtilityCommand::Open { intent },
        );
        let Some(intent) = host.0 else {
            return;
        };
        if self.restart_admission.is_fenced() {
            return;
        }
        if self.json_view.as_ref().is_some_and(|view| view.read(cx).rehosting) { return; }
        if let (Some(popup), Some(view), Some(root_native)) = (&self.json_popup, &self.json_view, self.native_window) {
            let Some(native) = popup.native else { return; };
            if current_foreground_identity() != Some(root_native.identity) || view.read(cx).rehosting { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            let popup_window = popup.window;
            let view = view.clone();
            let receipt = view.read(cx).mount_receipt();
            let revision_guard = view.read(cx).activation_revision.clone();
            let revision = revision_guard.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker_guard = revision_guard.clone();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                cx.background_executor().spawn(async move {
                    activate_for_secondary_window(&worker_guard, revision, native, Some(root_native.identity));
                }).await;
                if !receipt.is_current() || revision_guard.load(Ordering::Acquire) != revision
                    || current_foreground_identity() != Some(native.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if receipt.is_current() && view.popout && !view.rehosting {
                        view.reopen(intent, None, point(px(0.0), px(0.0)), window, cx);
                    }
                });
            }).detach();
            return;
        }
        let Some(root_window) = self.root_window else {
            return;
        };
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let origin = origin.filter(|focus| self.focus_handle.contains(focus, window));
        let offset = self.root_scroll.offset();
        let native = self.native_window;
        let view = if let Some(view) = &self.json_view {
            view.clone()
        } else {
            cx.new(|cx| {
                JsonWorkspace::new(
                    window,
                    cx,
                    root,
                    root_window,
                    admission,
                    visibility,
                    native,
                    intent,
                    origin.clone(),
                    offset,
                    self.search_jump_mode.fresh(),
                )
            })
        };
        let should_popout = multi_launcher::settings::UtilityToolKey::parse("json-utility").ok()
            .is_some_and(|key| self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        view.update(cx, |view, cx| {
            view.reopen(intent, origin, offset, window, cx);
            view.open_popout_after_load = should_popout;
        });
        self.json_view = Some(view);
        panel_stack::promote(&mut self.panel_stack, Panel::JsonUtilityDialog);
        if let Some(mount) = self.sync_json_workspace_mount(cx) {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::{
        ClipboardLane, OpenHost, apply_paste_result, effect_epochs_current, mounted_effect_current, provider_is_current, receipt_current,
    };
    use multi_launcher::{
        commands::{Command, JsonUtilityCommand, JsonUtilityIntent, parse_action},
        plugin::Plugin,
        plugins::json_utility::JsonUtilityPlugin,
    };
    #[test]
    fn json_explicit_popout_requires_current_activation_visibility_and_foreground() {
        use super::{PopoutIntent, PopoutRequest};

        let explicit = PopoutRequest {
            activation_revision: 4,
            intent: PopoutIntent::Explicit { visibility_revision: 7 },
        };
        assert!(explicit.requires_activation());
        assert!(explicit.current(4, 7, true));
        assert!(!explicit.current(4, 7, false));
        assert!(!explicit.current(4, 8, true));
        assert!(!explicit.current(5, 7, true));

        let passive = PopoutRequest { intent: PopoutIntent::Passive, ..explicit };
        assert!(!passive.requires_activation());
        assert!(passive.current(4, 8, false));
        assert!(!passive.current(5, 8, false));
    }

    #[test]
    fn json_route_and_clipboard_receipts_are_exact() {
        let plugin = JsonUtilityPlugin;
        for query in ["json", "json format", "json pretty", "json minify"] {
            let action = plugin.search(query).pop().unwrap();
            assert!(provider_is_current(query, &action, None, None));
            assert!(!provider_is_current("json extra", &action, None, None));
            assert!(!provider_is_current(
                query,
                &action,
                Some(&std::collections::HashSet::new()),
                None
            ));
            let disabled =
                std::collections::HashMap::from([("json_utility".to_owned(), Vec::new())]);
            assert!(!provider_is_current(query, &action, None, Some(&disabled)));
            assert!(matches!(
                super::super::parse_installed_search_invocation(
                    action.clone(),
                    multi_launcher::commands::ActivationSource::Enter
                )
                .unwrap()
                .route,
                super::super::InstalledSearchRoute::JsonUtility(_)
            ));
            let Command::JsonUtility(command) = parse_action(&action).unwrap() else {
                panic!("expected JSON command")
            };
            let JsonUtilityCommand::Open { intent } = command;
            let mut host = OpenHost::default();
            multi_launcher::commands::handlers::handle_json_utility(&mut host, &command);
            assert_eq!(host.0, Some(intent));
        }
        assert_eq!(
            plugin.search("json pretty")[0].action,
            "json_utility:format"
        );
        let mut host = OpenHost::default();
        multi_launcher::commands::handlers::handle_json_utility(
            &mut host,
            &JsonUtilityCommand::Open {
                intent: JsonUtilityIntent::Minify,
            },
        );
        assert_eq!(host.0, Some(JsonUtilityIntent::Minify));
        assert!(receipt_current(true, 4, 4, true));
        assert!(!receipt_current(true, 5, 4, true));
        assert!(!receipt_current(false, 4, 4, true));
        assert!(!receipt_current(true, 4, 4, false));
    }

    #[test]
    fn clipboard_lane_coalesces_reopens_and_discards_after_edit_or_close() {
        let mut lane = ClipboardLane::default();
        lane.active = true;
        lane.queue_initial(2, 8);
        lane.queue_initial(3, 8);
        assert_eq!(lane.take_ready(), None);
        lane.active = false;
        assert_eq!(lane.take_ready(), Some((3, 8)));
        lane.queue_initial(4, 8);
        lane.invalidate();
        assert_eq!(lane.take_ready(), None);
        assert!(!receipt_current(true, 5, 4, true));
        assert!(!receipt_current(false, 4, 4, true));
        assert!(!receipt_current(true, 4, 4, false));
    }

    #[test]
    fn tree_changes_do_not_invalidate_text_clipboard_but_revoke_tree_copy() {
        assert!(effect_epochs_current(4, 4, None));
        assert!(!effect_epochs_current(4, 4, Some((8, 7))));
        assert!(effect_epochs_current(4, 4, Some((8, 8))));
        assert!(!effect_epochs_current(5, 4, None));
    }

    #[test]
    fn mount_receipt_invalidation_does_not_change_session_or_lane() {
        use super::super::utility_mount::MountOwner;
        use multi_launcher::json_utility_session::JsonEditorState;
        let owner = MountOwner::default();
        let old = owner.attach();
        let mut session = JsonEditorState::default();
        session.set_source("{\"draft\":1}".into());
        let mut lane = ClipboardLane::default();
        lane.active = true;
        lane.queue_initial(4, 8);
        lane.queue_initial(5, 8);
        let current = owner.attach();
        assert!(!old.is_current());
        assert!(current.is_current());
        assert!(!mounted_effect_current(&old, 1, 1, None));
        assert!(mounted_effect_current(&current, 1, 1, None));
        assert_eq!(session.source(), "{\"draft\":1}");
        assert_eq!(lane.take_ready(), None);
        lane.active = false;
        assert_eq!(lane.take_ready(), Some((5, 8)));
        owner.retire();
        assert!(!current.is_current());
        assert!(!mounted_effect_current(&current, 1, 1, None));
    }

    #[test]
    fn paste_result_retires_only_stale_or_successfully_replaced_initial_projection() {
        use multi_launcher::clipboard_modify::clipboard::ClipboardError;
        use multi_launcher::json_utility_session::JsonEditorState;

        let mut session = JsonEditorState::default();
        session.begin_initialize();
        session.finish_initialize(Ok("{\"old\":true}".into()));
        let mut initial = Some((1, 2));
        let mut checking = Some(1);
        apply_paste_result(
            &mut session,
            &mut initial,
            &mut checking,
            false,
            Ok("new text".into()),
        );
        assert_eq!(session.source(), "new text");
        assert_eq!(initial, None);
        assert_eq!(checking, None);

        session.begin_initialize();
        session.finish_initialize(Ok("{}".into()));
        session.tree_set_search("needle".into(), multi_launcher::json_transform::JsonSearchFields::Keys);
        initial = Some((3, 4));
        checking = Some(3);
        apply_paste_result(
            &mut session,
            &mut initial,
            &mut checking,
            false,
            Err(ClipboardError::NonText),
        );
        assert!(
            matches!(session.feedback(), Some(Err(message)) if message.contains("Could not read clipboard"))
        );
        assert_eq!(initial, None);
        assert_eq!(checking, None);
        assert_eq!(session.tree_search_query(), "needle");
        assert_eq!(session.tree_search_fields(), multi_launcher::json_transform::JsonSearchFields::Keys);

        session.finish_initialize(Ok("{}".into()));
        initial = Some((5, 6));
        checking = Some(5);
        apply_paste_result(
            &mut session,
            &mut initial,
            &mut checking,
            true,
            Err(ClipboardError::NonText),
        );
        assert_eq!(initial, Some((5, 6)));
        assert_eq!(checking, Some(5));
        assert!(session.loading_clipboard());
    }
}
