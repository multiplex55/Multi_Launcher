use super::*;
use utility_host::{MacroChildKind, MacroGeometry};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::mkmacro::runtime::RecordingAnnotation;

mod floating;

const KEY: FloatingWindowKey = FloatingWindowKey::MkMacroRecordingAnnotation;
const TITLE: &str = "Recording annotation";
const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.,
    height: 180.,
};
const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 280.,
    height: 140.,
};
const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
const TITLE_HEIGHT: f32 = 36.;

#[derive(Clone)]
pub(super) struct Source {
    pub(super) pair: Arc<PlaybackRecorderPair>,
    pub(super) recording_id: u64,
    pub(super) pause_id: Option<u64>,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) field_host: WindowId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Marker,
    Annotate,
}

pub(super) struct Session {
    lease: RecordingAnnotation,
    pane: Entity<Pane>,
}

impl Session {
    pub(super) fn matches_snapshot(&self, snapshot: &RecorderSnapshot) -> bool {
        snapshot.state == RecorderRuntimeState::Paused
            && snapshot.recording_id == Some(self.lease.recording_id())
            && snapshot.pause_id == Some(self.lease.pause_id())
    }
}

impl RootWindow {
    fn mount_mkmacro_annotation(&mut self, mount: MountIdentity) {
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_macro_child_size(KEY, MacroChildKind::Annotation);
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_annotation_geometry<'a>(
        &self, app: &'a App,
    ) -> Option<(&'a MacroGeometry, AnyWindowHandle)> {
        let manager = self.mkmacro.as_ref()?;
        let parent = manager.read(app);
        let session = parent.recording_controls.annotation.as_ref()?;
        let pane = session.pane.read(app);
        let geometry = pane.geometry.as_ref()?;
        (parent.owns_annotation(session.pane.entity_id()) && !parent.rehosting
            && pane.native && !pane.transitioning && pane.manager.upgrade()?.entity_id() == manager.entity_id()
            && geometry.current(MacroChildKind::Annotation, &parent.mount, &pane.window_mount))
            .then_some((geometry, pane.host))
    }

    pub(in crate::gpui_frontend) fn with_mkmacro_annotation_geometry<R>(
        &self, cx: &mut Context<Self>, f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        let pane = self.mkmacro.as_ref()?.read(cx).recording_controls.annotation.as_ref()?.pane.clone();
        Some(pane.update(cx, |pane, _| f(&mut pane.geometry)))
    }
}

impl Manager {
    pub(in crate::gpui_frontend::mkmacro) fn rebind_annotation_geometry(
        &self, previous: &utility_mount::MountReceipt, cx: &mut Context<Self>,
    ) {
        let Some(session) = &self.recording_controls.annotation else { return; };
        if !self.owns_annotation(session.pane.entity_id()) { return; }
        let manager = cx.entity_id();
        session.pane.update(cx, |pane, _| {
            if pane.native && pane.manager.upgrade().is_some_and(|owner| owner.entity_id() == manager)
                && let Some(geometry) = &mut pane.geometry
            {
                geometry.rebind_manager_parent(previous, &self.mount, &pane.window_mount);
            }
        });
    }

    pub(in crate::gpui_frontend::mkmacro) fn attached_annotation_blocks_manager(
        &self,
        cx: &App,
    ) -> bool {
        !self.popout
            && self
                .recording_controls
                .annotation
                .as_ref()
                .is_some_and(|session| {
                    let pane = session.pane.read(cx);
                    !pane.native && pane.host == self.host && pane.window_mount.is_current()
                })
    }

    fn owns_annotation(&self, pane: EntityId) -> bool {
        self.open
            && self
                .recording_controls
                .annotation
                .as_ref()
                .is_some_and(|session| {
                    session.pane.entity_id() == pane
                        && self
                            .recording_controls
                            .active
                            .as_ref()
                            .is_some_and(|active| {
                                pair_is_current(self, &active.pair)
                                    && active.recording_id == session.lease.recording_id()
                                    && active.pause_id == Some(session.lease.pause_id())
                            })
                })
    }

    pub(super) fn request_recording_note(
        &mut self,
        source: &Source,
        action: Action,
        occurrence: Vec<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !interaction_current(self, &source.mount, source.host, source.field_host, window)
            || !pair_is_current(self, &source.pair)
            || self.busy()
            || multi_launcher::mkmacro::runtime::record_stop_pending()
            || (occurrence.is_empty() && (!window.is_window_active() || !window_clear(window, cx)))
        {
            return;
        }
        let Some((state, pause)) = recording_state(self, &source.pair, source.recording_id) else {
            return;
        };
        if pause != source.pause_id
            || !matches!(
                (state, pause),
                (RecorderRuntimeState::Recording, None) | (RecorderRuntimeState::Paused, Some(_))
            )
        {
            return;
        }
        if let Some(session) = &self.recording_controls.annotation {
            if action == Action::Annotate && self.owns_annotation(session.pane.entity_id()) {
                let pane = session.pane.clone();
                window.defer(cx, move |window, app| reveal(&pane, window, app));
            }
            return;
        }
        if modal_open(self, cx) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let operation = Arc::new(());
        self.recording_controls.transition = Some(PendingTransition {
            token: operation.clone(),
            kind: match action {
                Action::Marker => TransitionKind::Marking,
                Action::Annotate => TransitionKind::OpeningAnnotation,
            },
        });
        let pair = source.pair.clone();
        let recording_id = source.recording_id;
        let worker = cx.background_executor().spawn(async move {
            match action {
                Action::Marker => pair.mark_recording_with_control(recording_id, pause, occurrence).map(|_| None),
                Action::Annotate => pair
                    .begin_recording_annotation(recording_id, pause)
                    .map(Some),
            }
        });
        let source = source.clone();
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let mut result = worker.await;
            if let Some(manager) = owner.upgrade() {
                let delivered =
                    update_kit_window_content(source.host, &manager, cx, |view, window, cx| {
                        if !view.recording_controls.complete_transition(&operation) {
                            return;
                        }
                        cx.notify();
                        if !interaction_current(
                            view,
                            &source.mount,
                            source.host,
                            source.field_host,
                            window,
                        ) || !pair_is_current(view, &source.pair)
                            || view
                                .recording_controls
                                .active
                                .as_ref()
                                .is_none_or(|active| {
                                    active.recording_id != recording_id
                                        || !Arc::ptr_eq(&active.pair, &source.pair)
                                })
                        {
                            return;
                        }
                        match &mut result {
                            Ok(note) => {
                                view.status = None;
                                if let Some(lease) = note.take() {
                                    view.install_annotation(lease, window, cx);
                                }
                            }
                            Err(error) => view.status = Some(format!("Command failed: {error}")),
                        }
                    });
                if delivered.is_err() {
                    manager.update(cx, |view, cx| {
                        if view.recording_controls.complete_transition(&operation) {
                            view.status = Some("The recording control window closed.".into());
                            cx.notify();
                        }
                    });
                }
            }
            if let Ok(Some(lease)) = result {
                // A retired host must not leave its automatic pause behind.
                let _ = cx
                    .background_executor()
                    .spawn(async move { lease.finish(None) })
                    .await;
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn install_annotation(
        &mut self,
        lease: RecordingAnnotation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(active) = self.recording_controls.active.as_mut() {
            active.pause_id = Some(lease.pause_id());
        }
        let owner = cx.weak_entity();
        let root = self.root.clone();
        let pane = cx.new(|cx| Pane::new(owner.clone(), root.clone(), window, cx));
        self.recording_controls.annotation = Some(Session {
            lease,
            pane: pane.clone(),
        });
        let native = self.popout;
        window.defer(cx, move |window, app| {
            let Some(manager) = owner.upgrade() else {
                return;
            };
            if !manager.read(app).owns_annotation(pane.entity_id()) {
                return;
            }
            let prefer_native = native
                || root.upgrade().is_some_and(|root| {
                    UtilityToolKey::parse("mkmacro-recording-annotation")
                        .ok()
                        .is_some_and(|key| {
                            root.read(app).utility_presentations.preference(key)
                                == Some(RememberedPresentation::Popout)
                        })
                });
            if !window.is_window_active()
                || !window_clear(window, app)
                || !foreground_current(window)
            {
                manager.update(app, |manager, cx| {
                    manager.finish_annotation(pane.entity_id(), None, cx);
                    manager.status =
                        Some("Activate the macro manager and try Annotate again.".into());
                });
            } else if prefer_native {
                if let Err(error) = open_native(&pane, app) {
                    manager.update(app, |manager, cx| {
                        manager.finish_annotation(pane.entity_id(), None, cx);
                        manager.status = Some(error);
                    });
                }
            } else {
                reveal(&pane, window, app);
            }
        });
    }

    fn finish_annotation(
        &mut self,
        pane: EntityId,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.owns_annotation(pane)
            || self.recording_controls.busy()
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return false;
        }
        let Some(permit) = self.admission.admit() else {
            return false;
        };
        let Some(session) = self.recording_controls.annotation.take() else {
            return false;
        };
        let recording_id = session.lease.recording_id();
        let operation = Arc::new(());
        self.recording_controls.transition = Some(PendingTransition {
            token: operation.clone(),
            kind: TransitionKind::FinishingAnnotation,
        });
        let worker = cx
            .background_executor()
            .spawn(async move { session.lease.finish(note) });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = worker.await;
            let _ = owner.update(cx, |view, cx| {
                if !view.recording_controls.complete_transition(&operation) {
                    return;
                }
                if let Some(active) = &mut view.recording_controls.active
                    && active.recording_id == recording_id
                    && let Some(snapshot) = active.pair.recorder().try_snapshot()
                    && snapshot.recording_id == Some(recording_id)
                {
                    active.pause_id = snapshot.pause_id;
                }
                if let Err(error) = result {
                    view.status = Some(format!("Command failed: {error}"));
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn retire_recording_annotation(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.recording_controls.annotation.take() else {
            return;
        };
        session.pane.update(cx, |pane, cx| MacroGeometry::retire(&mut pane.geometry, pane.root.clone(), cx));
        let pane = session.pane.read(cx);
        let host = pane.native.then_some(pane.host);
        let root = pane.root.clone();
        cx.defer(move |app| {
            if let Some(host) = host {
                let _ = host.update(app, |_, window, _| window.remove_window());
            }
            let _ = root.update(app, |_, cx| cx.notify());
        });
    }
}

impl State {
    fn complete_transition(&mut self, operation: &Arc<()>) -> bool {
        if !self
            .transition
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(&pending.token, operation))
        {
            return false;
        }
        self.transition = None;
        true
    }
}

fn window_clear(window: &mut Window, app: &mut App) -> bool {
    !window.has_active_dialog(app)
        && !window.has_active_prompt()
        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
}

fn foreground_current(window: &Window) -> bool {
    !cfg!(windows)
        || checked_native_window(window)
            .ok()
            .flatten()
            .is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
}

struct Pane {
    manager: WeakEntity<Manager>,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    window_owner: utility_mount::MountOwner,
    window_mount: utility_mount::MountReceipt,
    geometry: Option<MacroGeometry>,
    native: bool,
    transitioning: bool,
    collapsed: bool,
    focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    input: Entity<InputState>,
    focus_input: bool,
    escape_composition_press: bool,
    error: Option<String>,
    _input_subscription: Subscription,
}

impl Pane {
    fn new(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let window_owner = utility_mount::MountOwner::default();
        let input = cx.new(|cx| InputState::new(window, cx));
        Self {
            manager,
            root,
            host: window.window_handle(),
            window_mount: window_owner.attach(),
            geometry: None,
            window_owner,
            native: false,
            transitioning: false,
            collapsed: false,
            focus: cx.focus_handle(),
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            _input_subscription: Self::observe_input(&input, cx),
            input,
            focus_input: true,
            escape_composition_press: false,
            error: None,
        }
    }

    fn observe_input(input: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
    }

    fn current(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.host == window.window_handle()
            && self.window_mount.is_current()
            && self
                .manager
                .upgrade()
                .is_some_and(|manager| manager.read(cx).owns_annotation(cx.entity_id()))
    }

    fn adopt(
        &mut self,
        native: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let text = self.input.read(cx).value();
        let target = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let receipt = self
            .input
            .read(cx)
            .preflight_transfer_to(target.read(cx))
            .map_err(|error| format!("Could not prepare the recording annotation: {error:?}"))?;
        let receipt = self
            .input
            .read(cx)
            .validate_transfer_to(target.read(cx), receipt)
            .map_err(|error| format!("The recording annotation changed: {error:?}"))?;
        self.input
            .update(cx, |input, cx| {
                target.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(input, receipt, cx)
                })
            })
            .map_err(|error| format!("Could not transfer the recording annotation: {error:?}"))?;
        MacroGeometry::retire(&mut self.geometry, self.root.clone(), cx);
        self._input_subscription = Self::observe_input(&target, cx);
        self.input = target;
        self.host = window.window_handle();
        self.window_mount = self.window_owner.attach();
        self.native = native;
        self.transitioning = false;
        self.focus_input = true;
        self.error = None;
        cx.notify();
        Ok(())
    }

    fn rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.transitioning
            || !self.current(window, cx)
            || !window_clear(window, cx)
            || !window.is_window_active()
            || self.input.read(cx).has_active_composition()
        {
            return;
        }
        self.transitioning = true;
        let old = self.window_mount.clone();
        let native = self.native;
        let pane = cx.entity();
        let root = self.root.clone();
        window.defer(cx, move |source, app| {
            let view = pane.read(app);
            if !old.matches(&view.window_mount) || !view.transitioning {
                return;
            }
            let valid = view.host == source.window_handle()
                && view
                    .manager
                    .upgrade()
                    .is_some_and(|owner| owner.read(app).owns_annotation(pane.entity_id()))
                && source.is_window_active()
                && foreground_current(source)
                && window_clear(source, app);
            let result = if !valid {
                Err("Activate the recording annotation and try again.".into())
            } else if native {
                dock(&pane, app)
            } else {
                open_native(&pane, app)
            };
            if let Err(error) = result {
                pane.update(app, |view, cx| {
                    if old.matches(&view.window_mount) {
                        view.transitioning = false;
                        view.error = Some(error);
                        cx.notify();
                    }
                });
            } else {
                let _ = pane
                    .read(app)
                    .manager
                    .clone()
                    .update(app, |_, cx| cx.notify());
                let _ = root.update(app, |root, cx| {
                    let presentation = if native {
                        RememberedPresentation::Docked
                    } else {
                        RememberedPresentation::Popout
                    };
                    root.remember_host_presentation(
                        "mkmacro-recording-annotation",
                        presentation,
                        cx,
                    );
                    if let Some((_, mount)) = root.attached_mkmacro_annotation(cx) {
                        root.mount_mkmacro_annotation(mount);
                        root.floating_workspace.raise(KEY);
                    }
                    cx.notify();
                });
                if native {
                    source.remove_window();
                }
            }
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(false, window, cx);
    }

    fn finish(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.transitioning || !self.current(window, cx) {
            return;
        }
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let note = if commit {
            let input = self.input.read(cx);
            let text = input.value();
            if text.as_str().trim().is_empty() || input.has_active_composition() {
                return;
            }
            Some(text.to_string())
        } else {
            None
        };
        let id = cx.entity_id();
        let parent = manager.read(cx).host;
        let parent_mount = manager.read(cx).mount.clone();
        if !manager.update(cx, |manager, cx| manager.finish_annotation(id, note, cx)) {
            return;
        }
        MacroGeometry::retire(&mut self.geometry, self.root.clone(), cx);
        self.window_owner.retire();
        let root = self.root.clone();
        let native = self.native;
        let source_host = self.host;
        window.defer(cx, move |source, app| {
            let active = source.is_window_active() && foreground_current(source);
            if active && parent_mount.is_current() {
                let restore =
                    |view: &mut Manager, window: &mut Window, cx: &mut Context<Manager>| {
                        if view.live(&parent_mount, window)
                            && view.recording_controls.annotation.is_none()
                            && window_clear(window, cx)
                        {
                            if parent != source_host {
                                window.activate_window();
                            }
                            view.focus.focus(window, cx);
                        }
                    };
                if parent == source_host {
                    manager.update(app, |view, cx| restore(view, source, cx));
                } else {
                    let _ = update_kit_window_content(parent, &manager, app, restore);
                }
            }
            if native && source.window_handle() == source_host {
                source.remove_window();
            }
            let _ = root.update(app, |_, cx| cx.notify());
        });
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.focus.contains_focused(window, cx) || !window_clear(window, cx) {
            return false;
        }
        if self.input.read(cx).has_active_composition() {
            self.escape_composition_press = true;
            return false;
        }
        if !self.escape_composition_press {
            self.close(window, cx);
        }
        true
    }
}

fn reveal(pane: &Entity<Pane>, source: &mut Window, app: &mut App) {
    let view = pane.read(app);
    if view.transitioning
        || !view.window_mount.is_current()
        || !view.manager.upgrade().is_some_and(|owner| {
            let owner = owner.read(app);
            owner.host == source.window_handle() && owner.owns_annotation(pane.entity_id())
        })
        || !source.is_window_active()
        || !foreground_current(source)
    {
        return;
    }
    let host = view.host;
    let root = view.root.clone();
    let mount = view.window_mount.clone();
    if !view.native {
        let _ = root.update(app, |root, cx| {
            if let Some((_, current)) = root.attached_mkmacro_annotation(cx) {
                root.mount_mkmacro_annotation(current);
                root.floating_workspace.raise(KEY);
                cx.notify();
            }
        });
    }
    let focus = |view: &mut Pane, window: &mut Window, cx: &mut Context<Pane>| {
        if mount.matches(&view.window_mount) && view.current(window, cx) && window_clear(window, cx)
        {
            view.collapsed = false;
            view.focus_input = true;
            if !window.is_window_active() {
                window.activate_window();
            }
            cx.notify();
        }
    };
    if host == source.window_handle() {
        pane.update(app, |view, cx| focus(view, source, cx));
    } else {
        let _ = update_kit_window_content(host, pane, app, focus);
    }
}

fn dock(pane: &Entity<Pane>, app: &mut App) -> Result<(), String> {
    let root = pane
        .read(app)
        .root
        .upgrade()
        .ok_or("The launcher has closed.")?;
    let host = root
        .read(app)
        .root_window
        .ok_or("The launcher has closed.")?;
    host.update(app, |_, window, app| {
        if window.has_active_dialog(app)
            || window.has_active_prompt()
            || (window.is_window_active()
                && context_stack_has_primary(&window.context_stack(), "PopupMenu"))
        {
            return Err("Close the launcher dialog before docking the annotation.".into());
        }
        if !root
            .read(app)
            .mkmacro
            .as_ref()
            .is_some_and(|owner| owner.read(app).owns_annotation(pane.entity_id()))
        {
            return Err("The macro manager changed before docking.".into());
        }
        pane.update(app, |view, cx| view.adopt(false, window, cx))?;
        window.activate_window();
        Ok(())
    })
    .map_err(|error| format!("Could not reach the launcher: {error}"))?
}

fn open_native(pane: &Entity<Pane>, app: &mut App) -> Result<(), String> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(DEFAULT_SIZE.width), px(DEFAULT_SIZE.height)),
            app,
        )),
        window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let view = pane.clone();
    let failure = Rc::new(RefCell::new(None));
    let opening_failure = failure.clone();
    let (host, _) = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
        view.update(app, |pane, cx| {
            let result = (|| -> Result<(), String> {
                let native = checked_native_window(window)?.ok_or("Missing Recording Annotation window.")?;
                let root = pane.root.upgrade().ok_or("The launcher has closed.")?;
                let manager = pane.manager.upgrade().ok_or("The macro manager has closed.")?;
                let parent = manager.read(cx).mount.clone();
                if !parent.is_current() || !manager.read(cx).owns_annotation(cx.entity_id()) {
                    return Err("The recording annotation changed.".into());
                }
                pane.adopt(true, window, cx)?;
                match MacroGeometry::attach(root.read(cx), MacroChildKind::Annotation, native, pane.window_mount.clone(), parent) {
                    Ok(geometry) => pane.geometry = Some(geometry),
                    Err(error) => tracing::warn!(%error, "could not observe recording annotation geometry"),
                }
                Ok(())
            })();
            *opening_failure.borrow_mut() = result.err();
        });
        if opening_failure.borrow().is_none() {
            window.set_window_title(TITLE);
            window.activate_window();
        }
        let close = view.downgrade();
        let mount = view.read(app).window_mount.clone();
        window.on_window_should_close(app, move |window, app| {
            close
                .update(app, |pane, cx| {
                    if !pane.native
                        || !mount.matches(&pane.window_mount)
                        || !pane.current(window, cx)
                    {
                        return true;
                    }
                    pane.close(window, cx);
                    false
                })
                .unwrap_or(true)
        });
        view
    })
    .map_err(|error| format!("Could not open the recording annotation: {error}"))?;
    if pane.read(app).host.window_id() != host.window_id() {
        let _ = host.update(app, |_, window, _| window.remove_window());
        return Err(failure
            .borrow_mut()
            .take()
            .unwrap_or_else(|| "Could not open the recording annotation.".into()));
    }
    Ok(())
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.current(window, cx) {
            return Empty.into_any_element();
        }
        if self.focus_input && !self.transitioning && window.is_window_active() {
            self.input.focus_handle(cx).focus(window, cx);
            self.focus_input = false;
        }
        let metrics = appearance::current(cx).metrics;
        let empty = self.input.read(cx).value().as_str().trim().is_empty();
        div()
            .id("mkmacro-recording-annotation")
            .role(Role::Group)
            .aria_label(TITLE)
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .gap(px(4.))
            .capture_key_up(cx.listener(|pane, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" {
                    pane.escape_composition_press = false;
                }
            }))
            .capture_key_down(cx.listener(|pane, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && !event.is_held
                    && event.keystroke.modifiers == Modifiers::default()
                    && pane.escape(window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|pane, _: &gpui_kit::base::input::Escape, window, cx| {
                    if pane.escape(window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .child(
                Button::new("mkmacro-annotation-rehost")
                    .label(if self.native { "Dock" } else { "Pop Out" })
                    .small()
                    .h(px(28.))
                    .self_start()
                    .tab_stop(true)
                    .disabled(self.transitioning || self.input.read(cx).has_active_composition())
                    .on_click(cx.listener(|pane, _, window, cx| pane.rehost(window, cx))),
            )
            .child(
                div()
                    .id("mkmacro-annotation-body")
                    .flex()
                    .flex_col()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .gap(px(4.))
                    .child(
                        Label::new("Add a note at the current recording position.")
                            .text_size(px(metrics.body_text_size)),
                    )
                    .child(
                        div()
                            .w(px(288.))
                            .max_w_full()
                            .flex_shrink_0()
                            .child(Styled::h(
                                Input::new(&self.input)
                                    .small()
                                    .aria_label("Recording annotation")
                                    .text_size(px(metrics.body_text_size))
                                    .disabled(self.transitioning),
                                px(24.),
                            )),
                    )
                    .children(
                        self.error
                            .clone()
                            .map(|error| Label::new(error).text_color(cx.theme().danger)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap(px(metrics.item_spacing_x))
                    .child(
                        Button::new("mkmacro-annotation-add")
                            .label("Add note")
                            .small()
                            .h(px(28.))
                            .tab_stop(true)
                            .disabled(empty || self.transitioning)
                            .on_click(
                                cx.listener(|pane, _, window, cx| pane.finish(true, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("mkmacro-annotation-cancel")
                            .label("Cancel")
                            .small()
                            .h(px(28.))
                            .tab_stop(true)
                            .disabled(self.transitioning)
                            .on_click(cx.listener(|pane, _, window, cx| pane.close(window, cx))),
                    ),
            )
            .into_any_element()
    }
}
