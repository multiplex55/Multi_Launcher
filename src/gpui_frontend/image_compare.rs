//! File-only retained Image Comparison. One session and budget survive warm reopen.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::{
    image_compare::{
        ImageBudgetLease, ImageCompareSession, ImageCompareSnapshot, ImageLoadStatus, ImageSide,
        SUPPORTED_IMAGE_FILE_EXTENSIONS,
    },
    plugin::Plugin,
    plugins::image_compare::ImageComparePlugin,
};
use utility_mount::{MountOwner, MountReceipt};
mod presentation;
use presentation::{Camera, Frame, Mode, PairKey};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ImageCompare;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1100.,
    height: 760.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 430.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Dialog(DialogCommand::ImageCompare))
        )
        && search_providers::search_routed(
            [&ImageComparePlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "image_compare" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "image_compare" && current_row(query, &result.action, enabled, capabilities)
}

pub(super) struct Host {
    owner: MountOwner,
    session: Arc<ImageCompareSession>,
    wake: Arc<HashWakeSignal>,
    driver: Option<gpui::Task<()>>,
    subscription: Option<Subscription>,
    picker: Option<Arc<AtomicBool>>,
    pub(super) view: Option<Entity<CompareView>>,
}

impl Default for Host {
    fn default() -> Self {
        let wake = Arc::new(HashWakeSignal::default());
        let signal = wake.clone();
        Self {
            owner: MountOwner::default(),
            session: Arc::new(ImageCompareSession::with_wake(Arc::new(move || {
                signal.notify()
            }))),
            wake,
            driver: None,
            subscription: None,
            picker: None,
            view: None,
        }
    }
}

impl Host {
    pub(super) fn picker_pending(&self) -> bool {
        self.picker.is_some()
    }

    pub(super) fn retire(&mut self, window: Option<&mut Window>, cx: &mut Context<RootWindow>) {
        if let Some(picker) = self.picker.take() {
            picker.store(false, Ordering::Release);
        }
        self.owner.retire();
        self.subscription = None;
        if let Some(view) = self.view.take() {
            view.update(cx, |view, cx| {
                view.paste_guards = [None, None];
                view.release_frame(window, cx);
            });
        }
        self.session.close();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.wake.close();
        self.session.close();
    }
}

#[derive(Clone)]
struct FileRequest {
    mount: MountReceipt,
    revisions: [u64; 2],
    side: ImageSide,
}

struct Picker {
    request: FileRequest,
    view: gpui::EntityId,
    native: NativeWindow,
    visibility_revision: u64,
    live: Arc<AtomicBool>,
}

impl Picker {
    fn claim(live: &Arc<AtomicBool>, active: &mut Option<Arc<AtomicBool>>) -> bool {
        if !active
            .as_ref()
            .is_some_and(|other| Arc::ptr_eq(other, live))
        {
            return false;
        }
        *active = None;
        live.swap(false, Ordering::AcqRel)
    }
}

impl RootWindow {
    pub(super) fn open_image_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        if let Err(error) = self.image_compare.session.reopen() {
            self.launcher_search_error = Some(format!(
                "Image Comparison: {error}. Open again after it retires."
            ));
            cx.notify();
            return;
        }
        self.launcher_search_error = None;
        let view = if let Some(view) = &self.image_compare.view {
            view.clone()
        } else {
            let receipt = self.image_compare.owner.attach();
            let root = cx.weak_entity();
            let session = self.image_compare.session.clone();
            let view = cx.new(|cx| CompareView::new(root, receipt, session, window, cx));
            self.image_compare.subscription = Some(cx.subscribe_in(
                &view,
                window,
                |root, view, event: &FileRequest, window, cx| {
                    root.begin_image_compare_picker(view, event, window, cx);
                },
            ));
            self.image_compare.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        self.ensure_image_compare_driver(window, cx);
        view.update(cx, |view, cx| view.focus_start(window, cx));
        cx.notify();
    }

    pub(super) fn focus_image_compare(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.image_compare.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_image_compare(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.image_compare.view.as_ref() else {
            return false;
        };
        let presenter = view.read(cx);

        if !receipt.is_current()
            || !presenter.mount.matches(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.image_compare.retire(Some(window), cx);
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_image_compare_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.image_compare.view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || self.image_compare.picker_pending()
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_image_compare(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

impl RootWindow {
    fn ensure_image_compare_driver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_compare.driver.is_some() {
            return;
        }
        let wake = self.image_compare.wake.clone();
        // One coalesced receiver survives warm reopen. Only display conversion
        // runs here. The shared session owns the sole file and comparison worker.
        self.image_compare.driver = Some(cx.spawn_in(window, async move |root, cx| {
            while wake.wait().await {
                let Ok(job) = root.update_in(cx, |root, window, cx| {
                    let host = &root.image_compare;
                    let view = host.view.as_ref()?;
                    let state = view.read(cx);
                    let mount = state.mount()?;
                    if !root.floating_workspace.is_mounted(KEY, mount) {
                        return None;
                    }
                    let snapshot = host.session.snapshot();
                    view.update(cx, |state, cx| {
                        state.retire_settled_pastes(&snapshot);
                        cx.notify();
                        let key = PairKey::of(&snapshot)?;
                        if state.frame.as_ref().is_some_and(|frame| frame.key == key)
                            || state
                                .failed
                                .as_ref()
                                .is_some_and(|(failed, _)| *failed == key)
                        {
                            return None;
                        }
                        // Reserve before dispatch so a peak-budget refusal can
                        // synchronously evict the old GPUI atlas on its owner.
                        let lease = Frame::reserve(&host.session, &snapshot, || {
                            if state.frame.is_none()
                                || PairKey::of(&host.session.snapshot()) != Some(key)
                            {
                                return false;
                            }
                            state.release_frame(Some(window), cx);
                            true
                        });
                        match lease {
                            Ok(lease) => Some((lease, state.mount.clone(), snapshot, key)),
                            Err(error) => {
                                state.failed = Some((key, error));
                                None
                            }
                        }
                    })
                }) else {
                    break;
                };
                let Some((lease, ticket, snapshot, key)) = job else {
                    continue;
                };
                let check = ticket.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { Frame::prepare(lease, &snapshot, key, &check) })
                    .await;
                let _ = root.update_in(cx, |root, window, cx| {
                    if !ticket.is_current() {
                        return;
                    }
                    let Some(view) = &root.image_compare.view else {
                        return;
                    };
                    if !view.read(cx).mount.matches(&ticket)
                        || !view
                            .read(cx)
                            .mount()
                            .is_some_and(|id| root.floating_workspace.is_mounted(KEY, id))
                        || PairKey::of(&root.image_compare.session.snapshot()) != Some(key)
                    {
                        return;
                    }
                    view.update(cx, |state, cx| {
                        match result {
                            Ok(frame) => {
                                state.release_frame(Some(window), cx);
                                state.frame = Some(Arc::new(frame));
                                state.failed = None;
                            }
                            Err(error) => state.failed = Some((key, error)),
                        }
                        cx.notify();
                    });
                });
            }
        }));
    }

    fn image_picker_current(
        &self,
        picker: &Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.image_compare.view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            view.entity_id() == picker.view
                && state.host == window.window_handle().window_id()
                && state.owns_focus(window, cx)
                && picker.request.current(
                    &state.mount,
                    self.image_compare.session.snapshot().revisions(),
                )
                && state
                    .mount()
                    .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
        }) && !self.restart_admission.is_fenced()
            && self.floating_workspace.focused_window() == Some(KEY)
            && self
                .root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && checked_native_window(window).ok().flatten() == Some(picker.native)
            && self.native_window == Some(picker.native)
            && self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire)
                == picker.visibility_revision
            && self.floating_workspace_host_is_current()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && self
                .enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains("image_compare"))
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "image_compare")
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "image_compare",
            )
    }

    fn begin_image_compare_picker(
        &mut self,
        view: &Entity<CompareView>,
        request: &FileRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.image_compare.picker_pending() {
            return;
        }
        let (Some(native), Some(host), Some(permit)) = (
            self.native_window,
            self.root_window,
            self.restart_admission.admit(),
        ) else {
            return;
        };
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let live = Arc::new(AtomicBool::new(true));
        let picker = Picker {
            view: view.entity_id(),
            request: request.clone(),
            live: live.clone(),
            native,
            visibility_revision,
        };
        if !self.image_picker_current(&picker, window, cx) {
            return;
        }
        self.image_compare.picker = Some(live.clone());
        view.update(cx, |state, cx| {
            state.picking = true;
            state.notice = None;
            cx.notify();
        });
        let dialog = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("Supported images", SUPPORTED_IMAGE_FILE_EXTENSIONS);
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            (live.load(Ordering::Acquire)
                && !admission.is_fenced()
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(
                    &visibility,
                    visibility_revision,
                    Some(native),
                    false,
                ))
            .then(|| dialog.pick_file())
            .flatten()
        });
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let path = task.await;
            if let Some(root) = root.upgrade() {
                let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                    if !Picker::claim(&picker.live, &mut root.image_compare.picker) {
                        return;
                    }
                    let Some(view) = root
                        .image_compare
                        .view
                        .clone()
                        .filter(|view| view.entity_id() == picker.view)
                    else {
                        return;
                    };
                    let accepted = root.image_picker_current(&picker, window, cx);
                    let notice = path.and_then(|path| {
                        if !accepted {
                            return Some(
                                "The comparison changed. Choose the file again.".to_owned(),
                            );
                        }
                        root.image_compare
                            .session
                            .replace_file(picker.request.side, path)
                            .err()
                            .map(|error| error.to_string())
                    });
                    view.update(cx, |state, cx| {
                        state.picking = false;
                        state.notice = notice;
                        cx.notify();
                    });
                });
            }
            drop(permit);
        })
        .detach();
    }
}

impl FileRequest {
    fn current(&self, mount: &MountReceipt, revisions: [u64; 2]) -> bool {
        self.mount.is_current() && self.mount.matches(mount) && self.revisions == revisions
    }
}

pub(super) struct CompareView {
    root: WeakEntity<RootWindow>,
    host: WindowId,
    mount: MountReceipt,
    session: Arc<ImageCompareSession>,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    open_focus: FocusHandle,
    frame: Option<Arc<Frame>>,
    failed: Option<(PairKey, String)>,
    mode: Mode,
    wipe: f32,
    camera: Camera,
    zoom_slider: Entity<SliderState>,
    _zoom_subscription: Subscription,
    pan: Option<Pan>,
    wipe_slider: Entity<SliderState>,
    _wipe_subscription: Subscription,
    paste_guards: [Option<PasteGuard>; 2],
    notice: Option<String>,
    picking: bool,
}

struct Pan {
    key: PairKey,
    last: Point<Pixels>,
    _activation: Subscription,
}

struct PasteGuard {
    lease: PasteLease,
    _focus: Subscription,
    _activation: Subscription,
    _workspace: Subscription,
}

struct PasteLease {
    revision: u64,
    live: Arc<AtomicBool>,
}

impl PasteLease {
    fn settled(&self, status: &ImageLoadStatus) -> bool {
        !matches!(status, ImageLoadStatus::Loading { revision } if *revision == self.revision)
    }
}

impl Drop for PasteLease {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

impl EventEmitter<FileRequest> for CompareView {}

impl CompareView {
    fn new(
        root: WeakEntity<RootWindow>,
        mount: MountReceipt,
        session: Arc<ImageCompareSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let wipe_slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(50.));
        let subscription = cx.subscribe_in(&wipe_slider, window, |view, _, event: &SliderEvent, window, cx| {
            if !view.current(window, cx) || view.mode != Mode::Wipe { return; }
            if let SliderEvent::Change(SliderValue::Single(value)) | SliderEvent::Release(SliderValue::Single(value)) = event {
                if value.is_finite() { view.wipe = (value / 100.).clamp(0., 1.); }
                cx.notify();
            }
        });
        let zoom_slider = cx.new(|_| SliderState::new().min(10.).max(800.).step(1.).default_value(100.));
        let zoom_subscription = cx.subscribe_in(&zoom_slider, window, |view, _, event: &SliderEvent, window, cx| {
            if !view.current(window, cx) || view.frame.is_none() { return; }
            if let SliderEvent::Change(SliderValue::Single(value)) | SliderEvent::Release(SliderValue::Single(value)) = event {
                view.camera.zoom_to(value / 100.);
                cx.notify();
            }
        });
        Self {
            root,
            mount,
            session,
            host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            open_focus: cx.focus_handle(),
            frame: None,
            failed: None,
            mode: Mode::Difference,
            wipe: 0.5,
            camera: Camera::default(),
            zoom_slider,
            _zoom_subscription: zoom_subscription,
            pan: None,
            wipe_slider,
            _wipe_subscription: subscription,
            paste_guards: [None, None],
            notice: None,
            picking: false,
        }
    }

    fn frame_current(&self, key: Option<PairKey>) -> bool {
        key.is_some() && self.frame.as_ref().map(|frame| frame.key) == key
    }

    fn sync_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = (self.camera.zoom * 100.).round();
        if self.zoom_slider.read(cx).value().end() != value {
            self.zoom_slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
        }
    }

    fn start_pan(&mut self, key: PairKey, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.frame_current(Some(key)) { return; }
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() { view.pan = None; cx.notify(); }
        });
        self.pan = Some(Pan { key, last: position, _activation: activation });
        cx.notify();
    }

    fn update_pan(&mut self, key: Option<PairKey>, position: Point<Pixels>, button: Option<MouseButton>,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.pan.is_none() { return; }
        if !self.frame_current(key) || !self.current(window, cx) || button != Some(MouseButton::Left)
            || self.pan.as_ref().is_some_and(|pan| Some(pan.key) != key) {
            self.pan = None;
            cx.notify();
            return;
        }
        if let Some(pan) = self.pan.as_mut() {
            self.camera.move_by(((position.x - pan.last.x).as_f32(), (position.y - pan.last.y).as_f32()));
            pan.last = position;
            cx.notify();
        }
    }

    fn end_pan(&mut self, key: Option<PairKey>, cx: &mut Context<Self>) {
        if self.pan.as_ref().is_some_and(|pan| Some(pan.key) == key) {
            self.pan = None;
            cx.notify();
        }
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx)
                || self.resize_focus.is_focused(window)
                || self.open_focus.is_focused(window))
    }

    fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            self.open_focus.focus(window, cx);
        }
    }

    fn release_frame(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.pan = None;
        if let Some(frame) = self.frame.take() {
            frame.retire(window, cx);
        }
    }

    fn retire_settled_pastes(&mut self, snapshot: &ImageCompareSnapshot) {
        for (index, side) in [ImageSide::A, ImageSide::B].into_iter().enumerate() {
            if self.paste_guards[index].as_ref().is_some_and(|guard| {
                guard.lease.settled(snapshot.status(side))
            }) {
                self.paste_guards[index] = None;
            }
        }
    }

    fn paste(&mut self, side: ImageSide, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) { return; }
        let Some(root_entity) = self.root.upgrade() else { return; };
        let root = root_entity.read(cx);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let Some(native) = root.native_window else { return; };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = root.restart_admission.clone();
        let mount = self.mount.clone();
        let Some(identity) = self.mount() else { return; };
        if checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity) { return; }
        let live = Arc::new(AtomicBool::new(true));
        let blur = live.clone();
        let focus = cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        });
        let activation_live = live.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { activation_live.store(false, Ordering::Release); }
        });
        let workspace_live = live.clone();
        let host = window.window_handle();
        let workspace = cx.observe(&root_entity, move |_, root, cx| {
            let root = root.read(cx);
            if root.floating_workspace.focused_window() != Some(KEY)
                || !root.floating_workspace_mount_is_current(KEY, identity, cx)
                || root.restart_admission.is_fenced()
                || host.update(cx, |_, window, cx| window.has_active_dialog(cx) || window.has_active_prompt()).unwrap_or(true)
            { workspace_live.store(false, Ordering::Release); }
        });
        let guard_live = live.clone();
        let current = Arc::new(move || {
            let _keep_permit = &permit;
            live.load(Ordering::Acquire) && mount.is_current() && !admission.is_fenced()
                && native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
        });
        match self.session.paste_image_if(side, current) {
            Ok(revision) => {
                let index = match side { ImageSide::A => 0, ImageSide::B => 1 };
                self.paste_guards[index] = Some(PasteGuard {
                    lease: PasteLease { revision, live: guard_live },
                    _focus: focus, _activation: activation, _workspace: workspace,
                });
                self.notice = None;
            }
            Err(error) => {
                guard_live.store(false, Ordering::Release);
                self.notice = Some(error.to_string());
            }
        }
        cx.notify();
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        !self.picking
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root
                        .image_compare
                        .view
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && !root.restart_admission.is_fenced()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn status(&self, snapshot: &ImageCompareSnapshot) -> Option<String> {
        let key = PairKey::of(snapshot);
        let mut messages = Vec::new();
        if let Some(notice) = &self.notice {
            messages.push(notice.clone());
        }
        for (side, name) in [(ImageSide::A, "A"), (ImageSide::B, "B")] {
            match snapshot.status(side) {
                ImageLoadStatus::Loading { .. } => messages.push(format!("Loading {name}…")),
                ImageLoadStatus::Failed { message, .. } => {
                    messages.push(format!("Could not load {name}: {message}"))
                }
                ImageLoadStatus::Cancelled { .. } => {
                    messages.push(format!("Loading {name} was canceled."))
                }
                _ => {}
            }
        }
        if let Some((_, error)) = self
            .failed
            .as_ref()
            .filter(|(failed, _)| Some(*failed) == key)
        {
            messages.push(error.clone());
        } else if key.is_some() && self.frame.as_ref().map(|frame| frame.key) != key {
            messages.push("Preparing comparison…".to_owned());
        }
        if messages.is_empty() {
            return None;
        }
        if self.frame.is_some() {
            messages.push("Showing the previous comparison.".to_owned());
        }
        Some(messages.join("  "))
    }
}

fn input_label(snapshot: &ImageCompareSnapshot, side: ImageSide, name: &str) -> String {
    let Some(input) = snapshot.input(side) else {
        return format!("Current input {name}: none");
    };
    let (w, h) = input.dimensions();
    format!("Current input {name}: {} ({w} × {h})", input.display_name())
}

impl Render for CompareView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.session.snapshot();
        let mut inputs = div().flex().items_center().gap_1();
        for (side, id, label, paste_id, paste) in [
            (
                ImageSide::A,
                "image-open-a",
                "Open A…",
                "image-paste-a",
                "Paste A",
            ),
            (
                ImageSide::B,
                "image-open-b",
                "Open B…",
                "image-paste-b",
                "Paste B",
            ),
        ] {
            let request = FileRequest {
                side,
                mount: self.mount.clone(),
                revisions: snapshot.revisions(),
            };
            let consumed = Cell::new(false);
            let button = Button::new(id)
                .small()
                .label(label)
                .disabled(self.picking)
                .when(side == ImageSide::A, |button| {
                    button.track_focus(&self.open_focus)
                })
                .on_click(cx.listener(move |state, _, window, cx| {
                    if state.current(window, cx)
                        && request.current(&state.mount, state.session.snapshot().revisions())
                        && !consumed.replace(true)
                    {
                        cx.emit(request.clone());
                        cx.notify();
                    }
                }));
            let paste_request = FileRequest { side, mount: self.mount.clone(), revisions: snapshot.revisions() };
            let consumed = Cell::new(false);
            inputs = inputs.child(button).child(Button::new(paste_id).small().label(paste)
                .disabled(self.picking)
                .on_click(cx.listener(move |state, _, window, cx| {
                    if state.current(window, cx)
                        && paste_request.current(&state.mount, state.session.snapshot().revisions())
                        && !consumed.replace(true)
                    {
                        state.paste(side, window, cx);
                    }
                })));
        }
        let mut modes = div().flex().items_center().gap_1();
        for (mode, id, label) in [
            (Mode::A, "image-mode-a", "A"),
            (Mode::B, "image-mode-b", "B"),
            (Mode::Difference, "image-mode-difference", "Difference"),
        ] {
            if mode == Mode::Difference {
                modes = modes.child(
                    Button::new("image-mode-wipe")
                        .small()
                        .label("Wipe")
                        .disabled(self.picking || self.frame.is_none())
                        .on_click(cx.listener(move |state, _, window, cx| {
                            if state.current(window, cx) { state.mode = Mode::Wipe; cx.notify(); }
                        })),
                );
            }
            let key = self.frame.as_ref().map(|frame| frame.key);
            modes = modes.child(
                Button::new(id)
                    .small()
                    .label(label)
                    .when(self.mode == mode, |button| button.primary())
                    .when(self.mode != mode, |button| button.ghost())
                    .disabled(self.picking || self.frame.is_none())
                    .on_click(cx.listener(move |state, _, window, cx| {
                        if state.current(window, cx)
                            && key.is_some()
                            && state.frame.as_ref().map(|frame| frame.key) == key
                        {
                            state.mode = mode;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut body = div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .gap_1()
            .overflow_hidden()
            .child(
                div().flex().child(
                    Button::new("image-pop-out")
                        .small()
                        .label("Pop Out")
                        .disabled(true),
                ),
            )
            .child(inputs)
            .child(modes)
            .child(
                Label::new(format!(
                    "{}    {}",
                    input_label(&snapshot, ImageSide::A, "A"),
                    input_label(&snapshot, ImageSide::B, "B")
                ))
                .id("image-compare-inputs"),
            );
        if let Some(key) = self.frame.as_ref().map(|frame| frame.key) {
            body = body.child(div().flex().items_center().gap_1()
                .child(Label::new("Zoom"))
                .child(Slider::new(&self.zoom_slider).accessibility_label("Image zoom")
                    .w(px(180.)).h(px(24.)).flex().items_center()
                    .child(SliderTrack::new(&self.zoom_slider).w_full().h(px(24.)).flex().items_center()
                        .child(SliderIndicator::new(&self.zoom_slider).relative().w_full().h(px(8.))
                            .bg(cx.theme().primary).rounded(px(4.))
                            .child(SliderThumb::new(&self.zoom_slider).absolute()
                                .left(gpui::relative((self.camera.zoom * 100. - 10.) / 790.))
                                .top(px(-7.)).ml(px(-8.)).w(px(16.)).h(px(22.))
                                .rounded(px(4.)).bg(cx.theme().primary)))))
                .child(Label::new(format!("{:.2}×", self.camera.zoom)))
                .child(Button::new("image-zoom-reset").label("Fit").small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current(window, cx) && view.frame_current(Some(key)) {
                            view.camera = Camera::default();
                            view.pan = None;
                            view.sync_zoom(window, cx);
                            cx.notify();
                        }
                    }))));
        }
        if self.mode == Mode::Wipe && self.frame.is_some() {
            body = body.child(div().flex().items_center().gap_1()
                .child(Label::new("A to B wipe"))
                .child(Slider::new(&self.wipe_slider).accessibility_label("A to B wipe")
                    .w(px(180.)).h(px(24.)).flex().items_center()
                    .child(SliderTrack::new(&self.wipe_slider).w_full().h(px(24.)).flex().items_center()
                        .child(SliderIndicator::new(&self.wipe_slider).relative().w_full().h(px(8.))
                            .bg(cx.theme().primary).rounded(px(4.))
                            .child(SliderThumb::new(&self.wipe_slider).absolute()
                                .left(gpui::relative(self.wipe)).top(px(-7.)).ml(px(-8.))
                                .w(px(16.)).h(px(22.)).rounded(px(4.)).bg(cx.theme().primary)))))
                .child(Label::new(format!("{}%", (self.wipe * 100.).round() as u32))));
        }
        if let Some(status) = self.status(&snapshot) {
            body = body.child(
                Label::new(status)
                    .id("image-compare-status")
                    .text_color(cx.theme().warning),
            );
        }
        if let Some(frame) = &self.frame {
            let mut legend = div().flex().items_center().gap_1();
            // Label defaults to its call site. Siblings built here need
            // separate identities in GPUI's accessibility tree.
            for (id, color, name) in [
                ("image-legend-changed", 0xf030dc, "Changed"),
                ("image-legend-a-only", 0x20b9ee, "A only"),
                ("image-legend-b-only", 0xffa120, "B only"),
                ("image-legend-neither", 0x848484, "Neither: checkerboard"),
            ] {
                legend = legend
                    .child(div().size(px(10.)).bg(rgb(color)))
                    .child(Label::new(name).id(id));
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_1()
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Label::new(frame.summary.clone()).id("image-compare-summary"))
                    .child(legend),
            );
        }
        body.child(presentation::viewport(
            self.frame.as_ref().map(Arc::downgrade),
            self.mode,
            self.wipe,
            self.camera,
            cx.weak_entity(),
            cx,
        ))
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.image_compare.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Image Comparison";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("image-compare-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("image-compare-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("image-compare-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_image_compare(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("image-compare-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ImageCompareResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "image-compare-frame".into(),
            title_text,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("ImageComparePane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{FileRequest, ImageLoadStatus, ImageSide, MountOwner, PasteLease, Picker};
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

    #[test]
    fn paste_leases_retire_only_the_settled_side_and_revision() {
        let a = Arc::new(AtomicBool::new(true));
        let b = Arc::new(AtomicBool::new(true));
        let mut leases = [
            Some(PasteLease { revision: 3, live: a.clone() }),
            Some(PasteLease { revision: 7, live: b.clone() }),
        ];
        assert!(!leases[0].as_ref().unwrap().settled(&ImageLoadStatus::Loading { revision: 3 }));
        if leases[0].as_ref().unwrap().settled(&ImageLoadStatus::Ready { revision: 3 }) {
            leases[0] = None;
        }
        assert!(!a.load(Ordering::Acquire));
        assert!(b.load(Ordering::Acquire));
        assert!(leases[1].as_ref().unwrap().settled(&ImageLoadStatus::Loading { revision: 8 }));
        drop(leases);
        assert!(!b.load(Ordering::Acquire));
    }

    #[test]
    fn chooser_rejects_replacement_revisions_remount_and_duplicate_delivery() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let request = FileRequest {
            mount: mount.clone(),
            revisions: [7, 10],
            side: ImageSide::B,
        };
        assert!(request.current(&mount, [7, 10]));
        assert!(!request.current(&mount, [8, 10]));
        assert!(!request.current(&mount, [7, 11]));
        assert!(!request.current(&MountOwner::default().attach(), [7, 10]));
        owner.retire();
        assert!(!request.current(&mount, [7, 10]));
        assert!(!request.current(&owner.attach(), [7, 10]));
        let first = Arc::new(AtomicBool::new(true));
        let second = Arc::new(AtomicBool::new(true));
        let mut active = Some(second.clone());
        assert!(!Picker::claim(&first, &mut active));
        assert!(Picker::claim(&second, &mut active));
        assert!(!Picker::claim(&second, &mut active));
    }
}
