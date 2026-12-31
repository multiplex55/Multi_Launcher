//! Independent, fixed native host for the Screen Draw toolbar.
//!
//! This host owns one ScreenDrawController across toolbar close/reopen cycles.
//! The native canvas belongs to that controller. The toolbar can request a
//! session through the root's admission hook, never by spawning its own worker.

use super::screen_draw_capture::{
    DeferredRecovery, Mount, Progress, RecoveryProgress, Session, ToolbarDisposition,
};
use super::screen_draw_toolbar::{Effect, EffectHandler, ScreenDrawToolbar, SessionAction};
use super::*;
use multi_launcher::screen_draw::{
    DesktopPoint, ScreenDrawController, ScreenDrawGeneration, ScreenDrawSettings, ScreenDrawState,
    ScreenDrawRecoveryBridge, ScreenDrawRecoveryIntent, ToolbarOrientation,
};
use multi_launcher::settings::{
    NativeWindowGeometry, PreferredWindowSize, SavedWindowPosition, Settings,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

const TOOLBAR_TITLE: &str = "Screen Draw — Multi Launcher";
const TOOLBAR_POSITION_DEFAULT: DesktopPoint = DesktopPoint::new(24, 24);
const TOOLBAR_VERTICAL_CLIENT_SIZE: (f32, f32) = (264.0, 700.0);
const TOOLBAR_HORIZONTAL_CLIENT_SIZE: (f32, f32) = (700.0, 264.0);

fn recovery_receipt_current(
    receipt_epoch: u64,
    current_epoch: u64,
    active: bool,
    has_session: bool,
) -> bool {
    receipt_epoch == current_epoch && !active && !has_session
}

/// One canonical controller with a separately addressable native toolbar.
/// Construct once in the launcher owner and keep it for the owner's lifetime.
pub(super) struct ScreenDrawHost {
    owner: Rc<RefCell<ScreenDrawOwner>>,
    toolbar: Rc<RefCell<Option<ToolbarWindow>>>,
}

struct ScreenDrawOwner {
    settings_path: PathBuf,
    controller: ScreenDrawController,
    session: Option<Session>,
    start: Option<StartHandler>,
    recovery: Arc<ScreenDrawRecoveryBridge>,
    last_recovery: Option<u64>,
    deferred_generation: Option<ScreenDrawGeneration>,
    completed_recovery: Option<(u64, DeferredRecovery)>,
}

impl ScreenDrawOwner {
    fn blocks_membership_change(&self, toolbar_mounted: bool) -> bool {
        // A mounted toolbar owns pending preference and native-move effects.
        // Its normal Close settles those effects before membership can change.
        toolbar_mounted
            || self.session.is_some()
            || !controller_is_idle(&self.controller)
            || self.controller.export_in_flight()
            || self.recovery.is_active()
            || self.deferred_generation.is_some()
            || self.completed_recovery.is_some()
    }
}

pub(super) type StartHandler = Rc<dyn Fn(Mount, &mut App) -> Result<(), String>>;

struct ToolbarWindow {
    window: AnyWindowHandle,
    view: Entity<ScreenDrawToolbar>,
    native: NativeWindow,
    retiring: Rc<Cell<bool>>,
    _closed_subscription: Subscription,
}

/// A new slot per checked mount. Only completed native move/size gestures
/// reach this slot. Programmatic placement, activation, DPI and orientation
/// changes alone must never become user position preferences.
struct ToolbarMoveSlot {
    key: UtilityToolKey,
    stamp: NativeGeometryStamp,
    slot: NativeGeometrySlot,
}

impl ToolbarMoveSlot {
    fn new(native: NativeWindow, window: WindowId) -> Result<Self, String> {
        Ok(Self {
            key: UtilityToolKey::parse("screen-draw-toolbar").map_err(|error| error.to_string())?,
            stamp: NativeGeometryStamp {
                session_epoch: window.as_u64(),
                mount_generation: native.identity.hwnd as u64,
            },
            slot: new_native_geometry_slot(),
        })
    }

    fn take(&self) -> Option<DesktopPoint> {
        let sample = take_native_geometry(&self.slot, self.key, self.stamp)?;
        Some(DesktopPoint::new(sample.position.left, sample.position.top))
    }
}

pub(super) struct ToolbarMoves {
    completed: ToolbarMoveSlot,
    pub(super) wake: Arc<HashWakeSignal>,
    _binding: NativeGeometryBinding,
}

impl ToolbarMoves {
    fn attach(native: NativeWindow, window: WindowId) -> Result<Self, String> {
        let target = checked_geometry_target(native)
            .ok_or_else(|| "Could not verify the Screen Draw toolbar HWND.".to_owned())?;
        let completed = ToolbarMoveSlot::new(native, window)?;
        let wake = Arc::new(HashWakeSignal::default());
        let notify = wake.clone();
        let binding = NativeGeometryBinding::attach_checked(
            target,
            completed.key,
            completed.stamp,
            completed.slot.clone(),
            1.0,
            Arc::new(AtomicU64::new(0)),
            Arc::new(move |_| notify.notify()),
        )
        .map_err(|error| format!("Could not track Screen Draw toolbar movement: {error}"))?;
        Ok(Self {
            completed,
            wake,
            _binding: binding,
        })
    }

    pub(super) fn take(&self) -> Option<DesktopPoint> {
        self.completed.take()
    }
}

impl Drop for ToolbarMoves {
    fn drop(&mut self) {
        self.wake.close();
    }
}

impl ScreenDrawHost {
    pub(super) fn new(settings_path: impl Into<PathBuf>, mut settings: ScreenDrawSettings) -> Self {
        settings.normalize();
        let mut controller = ScreenDrawController::default();
        controller.update_settings(settings);
        let recovery = Arc::new(ScreenDrawRecoveryBridge::default());
        controller.set_recovery_bridge(Arc::clone(&recovery));
        Self {
            owner: Rc::new(RefCell::new(ScreenDrawOwner {
                settings_path: settings_path.into(),
                controller,
                session: None,
                start: None,
                recovery,
                last_recovery: None,
                deferred_generation: None,
                completed_recovery: None,
            })),
            toolbar: Rc::new(RefCell::new(None)),
        }
    }

    pub(super) fn with_start_handler(self, start: StartHandler) -> Self {
        self.owner.borrow_mut().start = Some(start);
        self
    }

    pub(super) fn is_busy(&self) -> bool {
        self.owner.borrow().session.is_some()
    }

    pub(super) fn blocks_membership_change(&self) -> bool {
        self.owner
            .borrow()
            .blocks_membership_change(self.toolbar.borrow().is_some())
    }

    pub(super) fn focus_current(&self, app: &mut App) -> Result<(), String> {
        let (handle, view, native, retiring) = self.current_toolbar()
            .ok_or("The Screen Draw toolbar is unavailable.")?;
        if retiring.get() || !native_window_is_valid(native) {
            return Err("The Screen Draw toolbar changed.".into());
        }
        handle.update(app, |_, window, app| -> Result<(), String> {
            if checked_native_window(window)? != Some(native) {
                return Err("The Screen Draw toolbar changed.".into());
            }
            set_native_window_visible(native, true)?;
            activate_native_window(native)?;
            view.update(app, |view, cx| view.focus(window, cx));
            Ok(())
        }).map_err(|error| format!("Could not focus Screen Draw: {error}"))?
    }

    /// The input service and controller must share this exact lifetime owner.
    pub(super) fn recovery_bridge(&self) -> Arc<ScreenDrawRecoveryBridge> {
        Arc::clone(&self.owner.borrow().recovery)
    }

    /// Reduce a hook admission only for the currently owned capture. The
    /// parking receipt remains with the session until restoration succeeds.
    pub(super) fn recover(
        &self,
        intent: ScreenDrawRecoveryIntent,
        root: Option<Mount>,
    ) -> Result<RecoveryProgress, String> {
        let mut owner = self.owner.borrow_mut();
        if owner.recovery.active_lifetime().is_none_or(|lifetime| {
            lifetime.get() != intent.activity_epoch()
        }) || owner.last_recovery.is_some_and(|last| last >= intent.id())
            || owner.session.is_none()
        {
            return Ok(RecoveryProgress::Stale);
        }
        // Emergency delivery may already have happened on the input thread.
        // Repeating it here is harmless and also covers queued GUI delivery.
        if intent.kind == multi_launcher::screen_draw::ScreenDrawRecoveryKind::Emergency {
            owner.recovery.emergency_pause(intent)?;
        }
        let ScreenDrawOwner { controller, session, last_recovery, deferred_generation, .. } = &mut *owner;
        let Some(session) = session.as_mut() else { return Ok(RecoveryProgress::Stale) };
        let progress = session.recover(intent, controller, root)?;
        if progress != RecoveryProgress::Stale {
            *last_recovery = Some(intent.id());
        }
        if progress == RecoveryProgress::Deferred {
            *deferred_generation = Some(session.driver().0);
        }
        Ok(progress)
    }

    /// Consume only after poll has acknowledged native retirement and restored
    /// the exact launcher. A newer visibility request revokes the receipt.
    pub(super) fn take_deferred_recovery(&self, root: Option<Mount>) -> bool {
        let mut owner = self.owner.borrow_mut();
        let Some((epoch, receipt)) = owner.completed_recovery.take() else { return false };
        recovery_receipt_current(
            epoch, owner.recovery.activity_epoch(), owner.recovery.is_active(), owner.session.is_some(),
        ) && receipt.is_current(root)
    }

    pub(super) fn request_close(&self) {
        if let Some(session) = self.owner.borrow_mut().session.as_mut() {
            session.request_close();
        }
    }

    pub(super) fn observe_search_publication(&self, publication: u64) {
        if let Some(session) = self.owner.borrow_mut().session.as_mut() {
            session.search_publication = Some(publication);
        }
    }

    pub(super) fn close_from_search(&self, publication: u64) -> Result<(), String> {
        let mut owner = self.owner.borrow_mut();
        let session = owner
            .session
            .as_mut()
            .filter(|session| session.search_publication == Some(publication))
            .ok_or("The Screen Draw session changed after this Close action was published.")?;
        session.request_close();
        Ok(())
    }

    /// Normal quit is gated by the root close blocker. An unsolicited app
    /// shutdown cannot be cancelled and GPUI destroys all windows before it
    /// awaits quit observers. Request shutdown now and transfer only the
    /// remaining acknowledgement work, never a window restoration.
    pub(super) fn shutdown_capture(&self) -> Option<impl Future<Output = ()> + use<>> {
        let owner = self.owner.clone();
        let mut session = owner.borrow_mut().session.take()?;
        let (generation, wake) = session.driver();
        session.shutdown();
        let mut progress = session.poll(generation, &mut owner.borrow_mut().controller, None, None);
        Some(async move {
            while matches!(progress, Progress::Pending { .. }) && wake.wait().await {
                progress = session.poll(generation, &mut owner.borrow_mut().controller, None, None);
            }
        })
    }

    /// A toolbar click has already flushed preferences in its own window
    /// update. A Search invocation must settle an existing toolbar here, or
    /// create a hidden mount that never flashes into the frozen desktop.
    pub(super) fn start_capture(
        &mut self,
        root: Mount,
        source: Option<Mount>,
        visibility: &RootVisibility,
        overlay: multi_launcher::gui::mkmacro_dialog::visual_capture_workflow::ScreenDrawSelector,
        admission: Arc<RestartAdmission>,
        permit: EffectPermit,
        app: &mut App,
    ) -> Result<(ScreenDrawGeneration, Arc<HashWakeSignal>), String> {
        if self.is_busy() {
            return Err("Screen Draw already has a session.".into());
        }
        let created = source.is_none() && self.current_toolbar().is_none();
        if created {
            self.mount_toolbar(false, app)?;
        } else if source.is_none() {
            self.settle_idle_toolbar(app)?;
        }
        let result = (|| {
            let toolbar = self
                .toolbar
                .borrow()
                .as_ref()
                .filter(|host| !host.retiring.get())
                .map(|host| (host.window.window_id(), host.native))
                .filter(|mount| source.is_none_or(|source| source == *mount))
                .ok_or("The Screen Draw toolbar changed before Start.")?;
            let mut owner = self.owner.borrow_mut();
            owner.deferred_generation = None;
            owner.completed_recovery = None;
            let session = Session::start(
                &mut owner.controller,
                root,
                toolbar,
                source.unwrap_or(root).1,
                visibility,
                overlay,
                admission,
                permit,
            )?;
            let driver = session.driver();
            owner.session = Some(session);
            Ok(driver)
        })();
        if created && result.is_err() {
            self.close(app)?;
        }
        result
    }

    pub(super) fn checked_mount(&self, app: &mut App) -> Result<Option<Mount>, String> {
        let Some((handle, _, native, retiring)) = self.current_toolbar() else {
            return Ok(None);
        };
        if retiring.get() || !native_window_is_valid(native) {
            return Ok(None);
        }
        handle
            .update(app, |_, window, _| {
                let current = checked_native_window(window)?
                    .ok_or("Could not verify the Screen Draw toolbar window.")?;
                Ok((current == native).then_some((handle.window_id(), native)))
            })
            .map_err(|error| format!("Could not inspect the Screen Draw toolbar: {error}"))?
    }

    pub(super) fn poll_capture(
        &mut self,
        expected: ScreenDrawGeneration,
        root: Option<Mount>,
        editor: &mut Option<image::RgbaImage>,
        app: &mut App,
    ) -> Progress {
        let checked = self.checked_mount(app);
        let toolbar = checked.as_ref().ok().copied().flatten();
        let (mut progress, mut state) = {
            let mut owner = self.owner.borrow_mut();
            let ScreenDrawOwner {
                controller,
                session,
                ..
            } = &mut *owner;
            let Some(session) = session.as_mut() else {
                return Progress::Stale;
            };
            let progress = session.poll(expected, controller, root, toolbar);
            (progress, controller.state().clone())
        };
        if let Progress::Finished {
            toolbar: disposition,
            ..
        } = &progress
        {
            let retirement = match disposition {
                ToolbarDisposition::Retire(mount) => self.retire_toolbar(*mount, app),
                ToolbarDisposition::Idle(_) | ToolbarDisposition::Replace(_) => Ok(()),
                // A failed GPUI lookup with a still-live native window is
                // not evidence that the toolbar has been destroyed.
                ToolbarDisposition::Detached => checked.map(|_| ()),
            };
            if let Err(error) = retirement {
                let mut owner = self.owner.borrow_mut();
                let Some(session) = owner.session.as_mut() else {
                    return Progress::Stale;
                };
                progress = session.recovery_failed(expected, toolbar, error);
            }
        }
        let diagnostic = match &progress {
            Progress::Stale => return progress,
            Progress::Pending { diagnostic, .. } => diagnostic.clone(),
            Progress::RestoreFailed { error, .. } => {
                // Keep Close bound to the retiring generation while a retry
                // is required. Idle actions cannot replace that ownership.
                state = ScreenDrawState::AwaitingNativeTeardown {
                    generation: expected,
                };
                Some(error.clone())
            }
            Progress::Finished { diagnostic, .. } => {
                let mut owner = self.owner.borrow_mut();
                if owner.deferred_generation == Some(expected) {
                    owner.deferred_generation = None;
                    owner.completed_recovery = owner.session.as_ref()
                        .and_then(|session| session.completed_recovery(root))
                        .map(|receipt| (owner.recovery.activity_epoch(), receipt));
                }
                if let Some(mut session) = owner.session.take() {
                    *editor = session.take_editor(root);
                }
                diagnostic.clone()
            }
        };
        if let Some((handle, view, native, retiring)) = self.current_toolbar()
            && !retiring.get()
            && toolbar == Some((handle.window_id(), native))
            && !matches!(
                &progress,
                Progress::Finished {
                    toolbar: ToolbarDisposition::Detached,
                    ..
                }
            )
        {
            let exporting = self.owner.borrow().controller.export_in_flight();
            let runtime = self.owner.borrow().controller.runtime_state();
            view.update(app, |view, cx| {
                view.present(state, runtime, exporting, diagnostic, cx)
            });
        }
        progress
    }

    fn retire_toolbar(&self, mount: Mount, app: &mut App) -> Result<(), String> {
        let Some((handle, view, native, retiring)) = self.current_toolbar() else {
            return Ok(());
        };
        if (handle.window_id(), native) != mount || retiring.get() {
            return Ok(());
        }
        handle
            .update(app, |_, window, app| {
                if checked_native_window(window)? != Some(native) || !native_window_is_valid(native)
                {
                    return Err("The Screen Draw toolbar changed before retirement.".into());
                }
                view.update(app, |toolbar, cx| toolbar.flush_pending_effects(window, cx))?;
                retiring.set(true);
                window.remove_window();
                Ok(())
            })
            .map_err(|error| format!("Could not retire the Screen Draw toolbar: {error}"))?
    }

    /// Settle actual idle preference and verified-position changes before a
    /// checked frontend restart, while retaining the same toolbar HWND for
    /// the restart snapshot.
    pub(super) fn prepare_for_restart(
        &mut self,
        app: &mut App,
    ) -> Result<Option<(AnyWindowHandle, NativeWindow)>, String> {
        self.settle_idle_toolbar(app)
    }

    fn settle_idle_toolbar(
        &mut self,
        app: &mut App,
    ) -> Result<Option<(AnyWindowHandle, NativeWindow)>, String> {
        if self.is_busy() || !controller_is_idle(&self.owner.borrow().controller) {
            return Err("Screen Draw has an active session and cannot restart yet.".into());
        }
        let Some((window, view, native, retiring)) = self.current_toolbar() else {
            return Ok(None);
        };
        if retiring.get() || !native_window_is_valid(native) {
            return Err("The Screen Draw toolbar is closing or has a stale HWND.".into());
        }
        window
            .update(app, |_, window, app| -> Result<(), String> {
                if checked_native_window(window)? != Some(native) || !native_window_is_valid(native)
                {
                    return Err(
                        "The Screen Draw toolbar HWND changed before the restart snapshot.".into(),
                    );
                }
                view.update(app, |toolbar, cx| toolbar.flush_pending_effects(window, cx))
                    .map_err(|error| format!("Could not settle Screen Draw preferences: {error}"))
            })
            .map_err(|error| format!("Could not inspect the Screen Draw toolbar: {error}"))??;
        if !native_window_is_valid(native) {
            return Err("The Screen Draw toolbar HWND retired during the restart snapshot.".into());
        }
        Ok(Some((window, native)))
    }

    /// Open the one idle toolbar, or reveal and focus its exact existing HWND.
    /// Opening and raising only read canonical Settings; neither writes them.
    pub(super) fn open(&mut self, app: &mut App) -> Result<(), String> {
        self.mount_toolbar(true, app)
    }

    fn mount_toolbar(&mut self, reveal: bool, app: &mut App) -> Result<(), String> {
        if self.is_busy() || !controller_is_idle(&self.owner.borrow().controller) {
            return Err(
                "The idle Screen Draw toolbar is unavailable during a capture session.".into(),
            );
        }
        let settings_path = self.owner.borrow().settings_path.clone();
        let settings = read_screen_draw_settings(&settings_path)?;
        self.owner
            .borrow_mut()
            .controller
            .update_settings(settings.clone());

        if let Some((window, view, native, retiring)) = self.current_toolbar() {
            if retiring.get() {
                return Err("The Screen Draw toolbar is already closing.".into());
            }
            let result = window.update(app, |_, window, app| -> Result<(), String> {
                if checked_native_window(window)? != Some(native) || !native_window_is_valid(native)
                {
                    return Err("The Screen Draw toolbar HWND is no longer current.".into());
                }
                view.update(app, |toolbar, cx| {
                    toolbar.sync_settings_if_no_pending_change(settings.clone(), window, cx);
                });
                if reveal {
                    if !native_window_is_visible(native)? {
                        set_native_window_visible(native, true)?;
                    }
                    activate_native_window(native)?;
                    view.update(app, |toolbar, cx| toolbar.focus(window, cx));
                }
                Ok(())
            });
            result
                .map_err(|error| format!("Could not raise the Screen Draw toolbar: {error}"))??;
            self.owner.borrow_mut().controller.open_toolbar();
            return Ok(());
        }

        let orientation = settings.toolbar_orientation;
        let saved_position = settings
            .toolbar_position
            .unwrap_or(TOOLBAR_POSITION_DEFAULT);
        let initial_placement = initial_toolbar_placement(saved_position, orientation, app)?;
        let options = WindowOptions {
            window_bounds: Some(initial_placement.window_bounds),
            display_id: initial_placement.display_id,
            titlebar: Some(TitlebarOptions {
                title: Some(TOOLBAR_TITLE.into()),
                ..Default::default()
            }),
            // The pinned Windows backend maps PopUp to WS_EX_TOOLWINDOW and
            // WS_EX_TOPMOST, keeping this independent toolbar above other
            // windows and out of the taskbar/Alt+Tab list.
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            show: false,
            focus: false,
            ..Default::default()
        };

        let owner = Rc::downgrade(&self.owner);
        let toolbar_slot = self.toolbar.clone();
        let closed_subscription = Rc::new(RefCell::new(None));
        let closed_subscription_in_builder = closed_subscription.clone();
        let retiring = Rc::new(Cell::new(false));
        let close_retiring = retiring.clone();

        let (window, view) = gpui_kit::open_window(options, app, move |window, app| {
            let native = checked_native_window(window).ok().flatten();
            let effects = effect_handler(owner.clone(), Rc::downgrade(&toolbar_slot));
            let view = app.new(|cx| ScreenDrawToolbar::new(settings, effects, native, window, cx));

            let close_owner = owner.clone();
            let close_view = view.clone();
            let close_slot = Rc::downgrade(&toolbar_slot);
            window.on_window_should_close(app, move |window, app| {
                let Some(native) = native else { return false };
                if checked_native_window(window).ok().flatten() != Some(native)
                    || !close_slot.upgrade().is_some_and(|slot| {
                        slot.borrow().as_ref().is_some_and(|host| {
                            host.native == native
                                && host.window.window_id() == window.window_handle().window_id()
                        })
                    })
                {
                    return false;
                }
                let Some(owner) = close_owner.upgrade() else {
                    return true;
                };
                if let Some(session) = owner.borrow_mut().session.as_mut() {
                    // Do not let preferences prevent native input shutdown.
                    // The acknowledged retirement flushes any pending move.
                    session.request_close();
                    return false;
                }
                if !matches!(
                    close_view.update(app, |toolbar, cx| {
                        toolbar.flush_pending_effects(window, cx)
                    }),
                    Ok(())
                ) {
                    return false;
                }
                let mut owner = owner.borrow_mut();
                if !controller_is_idle(&owner.controller) {
                    return false;
                }
                owner.controller.close();
                close_retiring.set(true);
                let _ = close_view.update(app, |toolbar, cx| {
                    toolbar.cancel_pending_effects(cx);
                });
                true
            });

            let window_id = window.window_handle().window_id();
            let closed_owner = owner.clone();
            let closed_toolbar = Rc::downgrade(&toolbar_slot);
            *closed_subscription_in_builder.borrow_mut() =
                Some(app.on_window_closed(move |_, closed| {
                    if closed != window_id {
                        return;
                    }
                    if let Some(toolbar) = closed_toolbar.upgrade() {
                        let current_matches = toolbar
                            .borrow()
                            .as_ref()
                            .is_some_and(|current| current.window.window_id() == closed);
                        if !current_matches {
                            return;
                        }
                        toolbar.borrow_mut().take();
                    }
                    if let Some(owner) = closed_owner.upgrade() {
                        let mut owner = owner.borrow_mut();
                        if let Some(session) = owner.session.as_mut() {
                            session.request_close();
                        } else if controller_is_idle(&owner.controller) {
                            owner.controller.close();
                        }
                    }
                }));
            view
        })
        .map_err(|error| format!("Could not create the Screen Draw toolbar: {error}"))?;

        // Keep admission synchronous while the window is hidden. The pinned
        // Windows backend queues the original, client-based WindowBounds on
        // the first GPUI activate_window(). That would overwrite our checked
        // outer placement after even a Window::defer callback has run.
        let admitted = window
            .update(app, |_, window, app| -> Result<ToolbarWindow, String> {
                let native = view.read(app).native().ok_or_else(|| {
                    "Windows did not provide a checked Screen Draw toolbar HWND.".to_owned()
                })?;
                if checked_native_window(window)? != Some(native) {
                    return Err("The Screen Draw toolbar HWND changed during creation.".into());
                }
                let subscription = closed_subscription.borrow_mut().take().ok_or_else(|| {
                    "Screen Draw toolbar close tracking was not installed.".to_owned()
                })?;
                ensure_native_close_button(native)?;
                place_native_toolbar(native, saved_position, orientation)?;
                if checked_native_window(window)? != Some(native) {
                    return Err("The Screen Draw toolbar HWND changed during placement.".into());
                }
                let moves = ToolbarMoves::attach(native, window.window_handle().window_id())?;
                view.update(app, |toolbar, cx| toolbar.observe_moves(moves, window, cx));
                if reveal {
                    set_native_window_visible(native, true)?;
                    activate_native_window(native)?;
                }
                // Synchronous WM_SIZE cannot reenter this GPUI update. Read
                // the final platform viewport before the first visible draw.
                window.bounds_changed(app);
                if reveal {
                    view.update(app, |toolbar, cx| toolbar.focus(window, cx));
                }
                Ok(ToolbarWindow {
                    window: window.window_handle(),
                    view: view.clone(),
                    native,
                    retiring: retiring.clone(),
                    _closed_subscription: subscription,
                })
            })
            .map_err(|error| format!("Could not show the Screen Draw toolbar: {error}"))
            .and_then(|result| result);
        match admitted {
            Ok(toolbar) => *self.toolbar.borrow_mut() = Some(toolbar),
            Err(error) => {
                // Never retain a partly initialized host that could later be
                // raised without its native movement observer.
                let _ = window.update(app, |_, window, _| window.remove_window());
                return Err(error);
            }
        }
        self.owner.borrow_mut().controller.open_toolbar();
        Ok(())
    }

    /// Retire an idle toolbar through the same controller transition used by
    /// both the native titlebar Close and the in-toolbar Close button.
    pub(super) fn close(&mut self, app: &mut App) -> Result<(), String> {
        if self.is_busy() || !controller_is_idle(&self.owner.borrow().controller) {
            return Err("Screen Draw cannot close its toolbar while a session is active.".into());
        }
        let current = self.current_toolbar();
        if let Some((window, view, native, _)) = current.as_ref() {
            window
                .update(app, |_, window, app| -> Result<(), String> {
                    if checked_native_window(window)? != Some(*native) {
                        return Err(
                            "The Screen Draw toolbar HWND changed before closing.".to_owned()
                        );
                    }
                    view.update(app, |toolbar, cx| toolbar.flush_pending_effects(window, cx))
                        .map_err(|error| {
                            format!("Could not flush pending Screen Draw changes: {error}")
                        })
                })
                .map_err(|error| format!("Could not update the Screen Draw toolbar: {error}"))??;
        }
        self.owner.borrow_mut().controller.close();
        let Some((window, _, native, retiring)) = current else {
            return Ok(());
        };
        if retiring.replace(true) {
            return Ok(());
        }
        match window.update(app, |_, window, _| {
            if checked_native_window(window).ok().flatten() != Some(native) {
                return Ok(());
            }
            window.remove_window();
            Ok(())
        }) {
            Ok(result) => result,
            Err(_) => {
                self.toolbar.borrow_mut().take();
                Ok(())
            }
        }
    }

    fn current_toolbar(
        &self,
    ) -> Option<(
        AnyWindowHandle,
        Entity<ScreenDrawToolbar>,
        NativeWindow,
        Rc<Cell<bool>>,
    )> {
        self.toolbar.borrow().as_ref().map(|toolbar| {
            (
                toolbar.window,
                toolbar.view.clone(),
                toolbar.native,
                toolbar.retiring.clone(),
            )
        })
    }
}

fn effect_handler(
    owner: std::rc::Weak<RefCell<ScreenDrawOwner>>,
    toolbar: std::rc::Weak<RefCell<Option<ToolbarWindow>>>,
) -> EffectHandler {
    Rc::new(move |effect, window, app| {
        let owner = owner
            .upgrade()
            .ok_or_else(|| "Screen Draw is no longer available.".to_owned())?;
        let toolbar_slot = toolbar
            .upgrade()
            .ok_or_else(|| "The Screen Draw toolbar is no longer available.".to_owned())?;
        let id = window.window_handle().window_id();
        let expected = toolbar_slot
            .borrow()
            .as_ref()
            .filter(|host| !host.retiring.get() && host.window.window_id() == id)
            .map(|host| host.native)
            .ok_or("The Screen Draw toolbar mount is no longer current.")?;
        if checked_native_window(window)? != Some(expected) || !native_window_is_valid(expected) {
            return Err("The Screen Draw toolbar HWND is no longer current.".into());
        }

        match effect {
            Effect::Session(generation, action) => {
                let mut owner = owner.borrow_mut();
                let ScreenDrawOwner {
                    controller,
                    session,
                    settings_path,
                    ..
                } = &mut *owner;
                session
                    .as_mut()
                    .ok_or("Screen Draw has already closed.")?
                    .apply_action(generation, (id, expected), action, controller)?;
                // Only an admitted, successfully dispatched canvas command
                // can change the defaults used by subsequent captures.
                if let SessionAction::Live(_, change) = action
                    && let Some(desired) = change.preferences(controller.settings())
                {
                    let merged = persist_idle_preferences(settings_path, controller.settings(), &desired)?;
                    controller.update_settings(merged.clone());
                    return Ok(Some(merged));
                }
                Ok(None)
            }
            Effect::Start => {
                let start = {
                    let owner = owner.borrow();
                    if owner.session.is_some() || !controller_is_idle(&owner.controller) {
                        return Err("A Screen Draw session is already active.".into());
                    }
                    owner
                        .start
                        .clone()
                        .ok_or("The launcher is unavailable for Screen Draw.")?
                };
                start((id, expected), app)?;
                Ok(None)
            }
            Effect::SettingsChanged(mut desired) => {
                let baseline = {
                    let owner = owner.borrow();
                    if owner.session.is_some() || !controller_is_idle(&owner.controller) {
                        return Err(
                            "Idle Screen Draw preferences cannot change during a session.".into(),
                        );
                    }
                    owner.controller.settings().clone()
                };
                desired.normalize();
                // Position is owned by the checked native move observer, not
                // by these preference controls. Ignore any stale snapshot.
                desired.toolbar_position = baseline.toolbar_position;
                let path = owner.borrow().settings_path.clone();
                let merged = persist_idle_preferences(&path, &baseline, &desired)?;
                owner
                    .borrow_mut()
                    .controller
                    .update_settings(merged.clone());

                if baseline.toolbar_orientation != merged.toolbar_orientation {
                    window.resize(toolbar_client_size(merged.toolbar_orientation));
                }
                let _ = app;
                Ok(Some(merged))
            }
            Effect::NativePositionChanged { native, position } => {
                if expected != native {
                    return Err("The measured Screen Draw toolbar position is stale.".into());
                }
                let baseline = {
                    let owner = owner.borrow();
                    if let Some(session) = owner.session.as_ref()
                        && owner.controller.runtime_state().is_some()
                        && !matches!(
                            owner.controller.state(),
                            ScreenDrawState::AwaitingNativeTeardown { .. }
                        )
                    {
                        session.sync_toolbar(&owner.controller, Some((id, native)))?;
                    }
                    owner.controller.settings().clone()
                };
                if baseline.toolbar_position == Some(position) {
                    return Ok(Some(baseline));
                }
                let mut desired = baseline.clone();
                desired.toolbar_position = Some(position);
                let path = owner.borrow().settings_path.clone();
                let merged = persist_idle_preferences(&path, &baseline, &desired)?;
                owner
                    .borrow_mut()
                    .controller
                    .update_settings(merged.clone());
                Ok(Some(merged))
            }
            Effect::CloseToolbar(generation) => {
                let mut owner = owner.borrow_mut();
                if let Some(session) = owner.session.as_mut() {
                    if generation != Some(session.driver().0) {
                        return Err("The Screen Draw session changed before Close.".into());
                    }
                    session.request_close();
                    return Ok(None);
                }
                if generation.is_some() || !controller_is_idle(&owner.controller) {
                    return Err("The Screen Draw session is no longer current.".into());
                }
                owner.controller.close();
                drop(owner);
                if let Some(host) = toolbar_slot.borrow().as_ref() {
                    host.retiring.set(true);
                }
                window.remove_window();
                let _ = app;
                Ok(None)
            }
        }
    })
}

fn read_screen_draw_settings(path: &Path) -> Result<ScreenDrawSettings, String> {
    let settings = Settings::read_current(path)
        .map_err(|error| format!("Could not read Screen Draw settings: {error}"))?;
    let Some(value) = settings.plugin_settings.get("screen_draw") else {
        return Ok(ScreenDrawSettings::default());
    };
    decode_screen_draw_settings(value.clone())
}

fn persist_idle_preferences(
    path: &Path,
    baseline: &ScreenDrawSettings,
    desired: &ScreenDrawSettings,
) -> Result<ScreenDrawSettings, String> {
    let path = path
        .to_str()
        .ok_or_else(|| "The Screen Draw settings path is not valid Unicode.".to_owned())?;
    if !has_idle_preference_changes(baseline, desired) {
        return read_screen_draw_settings(Path::new(path));
    }

    let mut accepted = None;
    Settings::update(path, |settings| {
        accepted = Some(patch_settings_screen_draw(settings, baseline, desired)?);
        Ok(())
    })
    .map_err(|error| format!("Could not save Screen Draw preferences: {error}"))?;
    accepted.ok_or_else(|| "Screen Draw preferences were not acknowledged.".into())
}

fn patch_settings_screen_draw(
    settings: &mut Settings,
    baseline: &ScreenDrawSettings,
    desired: &ScreenDrawSettings,
) -> anyhow::Result<ScreenDrawSettings> {
    let latest = settings.plugin_settings.get("screen_draw");
    let (merged, _) = merge_idle_preference_entry(latest, baseline, desired)?;
    let accepted = decode_screen_draw_settings(merged.clone()).map_err(anyhow::Error::msg)?;
    settings
        .plugin_settings
        .insert("screen_draw".into(), merged);
    Ok(accepted)
}

fn has_idle_preference_changes(
    baseline: &ScreenDrawSettings,
    desired: &ScreenDrawSettings,
) -> bool {
    baseline.default_tool != desired.default_tool
        || baseline.palette != desired.palette
        || baseline.default_color != desired.default_color
        || baseline.default_thickness != desired.default_thickness
        || baseline.default_background != desired.default_background
        || baseline.custom_background != desired.custom_background
        || baseline.toolbar_orientation != desired.toolbar_orientation
        || baseline.toolbar_position != desired.toolbar_position
}

fn merge_idle_preference_entry(
    latest: Option<&Value>,
    baseline: &ScreenDrawSettings,
    desired: &ScreenDrawSettings,
) -> anyhow::Result<(Value, bool)> {
    let mut object = match latest {
        Some(Value::Object(object)) => object.clone(),
        Some(_) => anyhow::bail!("plugin_settings.screen_draw must be a JSON object"),
        None => Map::new(),
    };
    let mut changed = false;
    if baseline.palette != desired.palette {
        let mut palette = decode_screen_draw_settings(Value::Object(object.clone()))
            .map_err(anyhow::Error::msg)?.palette;
        for (index, color) in desired.palette.iter().enumerate() {
            if baseline.palette[index] != *color {
                if palette[index] != baseline.palette[index] && palette[index] != *color {
                    anyhow::bail!("Screen Draw color {} changed since it was opened.", index + 1);
                }
                palette[index] = *color;
            }
        }
        let value = serde_json::to_value(palette)?;
        if object.get("palette") != Some(&value) {
            object.insert("palette".into(), value);
            changed = true;
        }
    }
    patch_if_changed(
        &mut object,
        "default_tool",
        &baseline.default_tool,
        &desired.default_tool,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "default_color",
        &baseline.default_color,
        &desired.default_color,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "default_thickness",
        &baseline.default_thickness,
        &desired.default_thickness,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "default_background",
        &baseline.default_background,
        &desired.default_background,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "custom_background",
        &baseline.custom_background,
        &desired.custom_background,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "toolbar_orientation",
        &baseline.toolbar_orientation,
        &desired.toolbar_orientation,
        &mut changed,
    )?;
    patch_if_changed(
        &mut object,
        "toolbar_position",
        &baseline.toolbar_position,
        &desired.toolbar_position,
        &mut changed,
    )?;
    Ok((Value::Object(object), changed))
}

fn patch_if_changed<T>(
    object: &mut Map<String, Value>,
    key: &str,
    baseline: &T,
    desired: &T,
    changed: &mut bool,
) -> anyhow::Result<()>
where
    T: PartialEq + Serialize,
{
    if baseline == desired {
        return Ok(());
    }
    let value = serde_json::to_value(desired)?;
    if object.get(key) != Some(&value) {
        object.insert(key.to_owned(), value);
        *changed = true;
    }
    Ok(())
}

fn decode_screen_draw_settings(value: Value) -> Result<ScreenDrawSettings, String> {
    let mut settings: ScreenDrawSettings = serde_json::from_value(value)
        .map_err(|error| format!("Screen Draw settings are invalid: {error}"))?;
    settings.normalize();
    Ok(settings)
}

fn toolbar_client_size(orientation: ToolbarOrientation) -> Size<Pixels> {
    match orientation {
        ToolbarOrientation::Vertical => size(
            px(TOOLBAR_VERTICAL_CLIENT_SIZE.0),
            px(TOOLBAR_VERTICAL_CLIENT_SIZE.1),
        ),
        ToolbarOrientation::Horizontal => size(
            px(TOOLBAR_HORIZONTAL_CLIENT_SIZE.0),
            px(TOOLBAR_HORIZONTAL_CLIENT_SIZE.1),
        ),
    }
}

struct InitialToolbarPlacement {
    window_bounds: WindowBounds,
    display_id: Option<DisplayId>,
}

fn initial_toolbar_placement(
    position: DesktopPoint,
    orientation: ToolbarOrientation,
    app: &App,
) -> Result<InitialToolbarPlacement, String> {
    #[cfg(windows)]
    let (display_id, scale_factor) = {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
            UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        };

        let point = POINT {
            x: position.x,
            y: position.y,
        };
        let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_invalid() {
            return Err("Windows could not identify the Screen Draw toolbar display.".into());
        }
        let display_id = DisplayId::new(monitor.0 as usize as u64);
        if !app
            .displays()
            .iter()
            .any(|display| display.id() == display_id)
        {
            return Err("GPUI could not identify the Screen Draw toolbar display.".into());
        }
        let (mut dpi_x, mut dpi_y) = (0, 0);
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
            .map_err(|error| format!("Could not read Screen Draw display DPI: {error}"))?;
        if dpi_x == 0 || dpi_y == 0 || dpi_x != dpi_y {
            return Err("Windows reported an invalid Screen Draw display DPI.".into());
        }
        (Some(display_id), dpi_x as f32 / 96.0)
    };
    #[cfg(not(windows))]
    let (display_id, scale_factor) = {
        let _ = app;
        (None, 1.0)
    };

    Ok(InitialToolbarPlacement {
        window_bounds: toolbar_window_bounds(position, orientation, scale_factor)?,
        display_id,
    })
}

fn toolbar_window_bounds(
    position: DesktopPoint,
    orientation: ToolbarOrientation,
    scale_factor: f32,
) -> Result<WindowBounds, String> {
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return Err("The Screen Draw toolbar display has an invalid DPI scale.".into());
    }
    let origin = point(
        px(position.x as f32 / scale_factor),
        px(position.y as f32 / scale_factor),
    );
    Ok(WindowBounds::Windowed(Bounds::new(
        origin,
        toolbar_client_size(orientation),
    )))
}

fn place_native_toolbar(
    native: NativeWindow,
    saved_position: DesktopPoint,
    orientation: ToolbarOrientation,
) -> Result<(), String> {
    if !native_window_is_valid(native) {
        return Err("The Screen Draw toolbar HWND retired during initial placement.".into());
    }
    let target = checked_geometry_target(native)
        .ok_or_else(|| "Could not verify the Screen Draw toolbar HWND.".to_owned())?;
    let initial_metrics = native_window_metrics(target, 1.0)
        .map_err(|error| format!("Could not measure the Screen Draw toolbar: {error}"))?
        .ok_or_else(|| "Windows did not report Screen Draw toolbar geometry.".to_owned())?;
    let restore = |metrics| -> Result<NativeWindowMetrics, String> {
        let geometry = geometry_at_physical_position(saved_position, metrics, orientation)?;
        restore_native_window_geometry(target, Some(geometry), client_dimensions(orientation), 1.0)
            .map_err(|error| format!("Could not place the Screen Draw toolbar: {error}"))?
            .ok_or_else(|| "Windows did not confirm Screen Draw toolbar placement.".to_owned())
    };
    let placed = restore(initial_metrics)?;
    if placed.scale_factor != initial_metrics.scale_factor {
        // CreateWindowEx may start on another monitor. Recompute the fixed
        // client size with the actual destination DPI and frame.
        restore(placed)?;
    }
    if !native_window_is_valid(native) {
        return Err("The Screen Draw toolbar HWND retired during initial placement.".into());
    }
    Ok(())
}

#[cfg(windows)]
fn ensure_native_close_button(native: NativeWindow) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
            WS_THICKFRAME,
        },
    };

    if !native_window_is_valid(native) {
        return Err("The Screen Draw toolbar HWND is stale before adding its Close button.".into());
    }
    let hwnd = HWND(native.identity.hwnd as *mut c_void);
    let fixed_style_bits = (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX).0;
    let required_style_bits = (WS_CAPTION | WS_SYSMENU).0;
    let current_style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let desired_style = (current_style | required_style_bits) & !fixed_style_bits;
    if current_style != desired_style {
        unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, desired_style as isize) };
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .map_err(|error| format!("Could not refresh the Screen Draw toolbar frame: {error}"))?;
    }
    if !native_window_is_valid(native) {
        return Err("The Screen Draw toolbar HWND changed while adding its Close button.".into());
    }
    let actual_style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if actual_style & required_style_bits != required_style_bits
        || actual_style & fixed_style_bits != 0
        || ex_style & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 != (WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0
    {
        return Err(
            "Windows could not confirm fixed Screen Draw toolbar chrome and ownership.".into(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn ensure_native_close_button(_: NativeWindow) -> Result<(), String> {
    Err("The Screen Draw toolbar native Close button is only available on Windows.".into())
}

fn client_dimensions(orientation: ToolbarOrientation) -> (i32, i32) {
    let (width, height) = match orientation {
        ToolbarOrientation::Vertical => TOOLBAR_VERTICAL_CLIENT_SIZE,
        ToolbarOrientation::Horizontal => TOOLBAR_HORIZONTAL_CLIENT_SIZE,
    };
    (width.round() as i32, height.round() as i32)
}

fn geometry_at_physical_position(
    position: DesktopPoint,
    metrics: NativeWindowMetrics,
    orientation: ToolbarOrientation,
) -> Result<NativeWindowGeometry, String> {
    let scale = metrics.scale_factor;
    if !scale.is_finite() || scale <= 0.0 {
        return Err("The Screen Draw toolbar has an invalid DPI scale.".into());
    }
    let chrome_width = metrics
        .outer
        .width()
        .saturating_sub(metrics.client_width)
        .max(0);
    let chrome_height = metrics
        .outer
        .height()
        .saturating_sub(metrics.client_height)
        .max(0);
    let (client_width, client_height) = client_dimensions(orientation);
    NativeWindowGeometry::new(
        SavedWindowPosition {
            x: position.x as f32 / scale,
            y: position.y as f32 / scale,
        },
        PreferredWindowSize::new(
            client_width as f32 + chrome_width as f32 / scale,
            client_height as f32 + chrome_height as f32 / scale,
        )
        .map_err(|error| format!("Invalid Screen Draw toolbar size: {error}"))?,
        scale,
    )
    .map_err(|error| format!("Invalid Screen Draw toolbar placement: {error}"))
}

fn controller_is_idle(controller: &ScreenDrawController) -> bool {
    matches!(
        controller.state(),
        ScreenDrawState::NoSession | ScreenDrawState::Failed { .. }
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn screen_draw_membership_waits_for_toolbar_and_controller_retirement() {
        let host = super::ScreenDrawHost::new(
            std::path::PathBuf::new(),
            super::ScreenDrawSettings::default(),
        );
        assert!(!host.blocks_membership_change());
        assert!(host.owner.borrow().blocks_membership_change(true));
        let generation = host.owner.borrow_mut().controller.request_start().unwrap();
        assert!(host.blocks_membership_change());
        assert_eq!(host.owner.borrow().controller.state().generation(), Some(generation));
    }

    #[test]
    fn deferred_recovery_requires_the_retired_lifetime_and_no_live_session() {
        assert!(super::recovery_receipt_current(4, 4, false, false));
        assert!(!super::recovery_receipt_current(4, 5, false, false));
        assert!(!super::recovery_receipt_current(4, 4, true, false));
        assert!(!super::recovery_receipt_current(4, 4, false, true));
    }
    use super::super::{ForegroundIdentity, NativeWindow, NativeWindowMetrics, NativeWindowRect};
    use super::{
        ToolbarMoveSlot, WindowBounds, WindowId, geometry_at_physical_position,
        has_idle_preference_changes, merge_idle_preference_entry, patch_settings_screen_draw,
        toolbar_window_bounds,
    };
    use multi_launcher::screen_draw::{
        CanvasBackground, DesktopPoint, RgbaColor, ScreenDrawSettings, ScreenDrawTool,
        ToolbarOrientation,
    };
    use multi_launcher::settings::{SavedWindowPosition, Settings};
    use multi_launcher::utility_geometry_binding::NativeGeometryGesture;
    use serde_json::{Value, json};

    #[test]
    fn toolbar_position_requires_a_completed_move_for_this_exact_mount() {
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 41,
                process_id: 2,
                thread_id: 3,
            },
        };
        let first = ToolbarMoveSlot::new(native, WindowId::from(1)).unwrap();
        let reopened = ToolbarMoveSlot::new(native, WindowId::from(2)).unwrap();
        // Startup and programmatic bounds updates have no gesture receipt.
        assert_eq!(reopened.take(), None);
        let gesture = NativeGeometryGesture {
            tool_key: first.key,
            stamp: first.stamp,
            position: NativeWindowRect {
                left: -1040,
                top: -55,
                right: -620,
                bottom: 1065,
            },
            position_scale: 1.5,
            position_sequence: 1,
            size: None,
            size_sequence: None,
        };
        *reopened.slot.lock().unwrap() = Some(gesture);
        assert_eq!(reopened.take(), None, "reject a recycled HWND");
        *reopened.slot.lock().unwrap() = Some(NativeGeometryGesture {
            stamp: reopened.stamp,
            ..gesture
        });
        assert_eq!(reopened.take(), Some(DesktopPoint::new(-1040, -55)));
        assert_eq!(reopened.take(), None, "close must not replay the move");
    }

    #[test]
    fn idle_preferences_merge_only_touched_fields_into_latest_screen_draw_settings() {
        let baseline = ScreenDrawSettings::default();
        let mut desired = baseline.clone();
        desired.default_tool = ScreenDrawTool::Arrow;
        desired.default_color = RgbaColor::rgba(9, 8, 7, 255);
        desired.default_thickness = 4.5;
        desired.default_background = CanvasBackground::Black;
        desired.toolbar_orientation = ToolbarOrientation::Horizontal;
        desired.toolbar_position = Some(DesktopPoint::new(-1200, 48));
        let latest = json!({
            "launch_hotkey": "Alt+Shift+9",
            "emergency_hotkey": "Ctrl+Shift+F11",
            "toolbar_orientation": "vertical",
            "future_setting": { "preserve": true }
        });

        let (merged, changed) =
            merge_idle_preference_entry(Some(&latest), &baseline, &desired).unwrap();
        assert!(changed);
        assert_eq!(merged["default_tool"], "arrow");
        assert_eq!(merged["default_color"], json!([9, 8, 7, 255]));
        assert_eq!(merged["default_thickness"], 4.5);
        assert_eq!(merged["default_background"], "black");
        assert_eq!(merged["toolbar_orientation"], "horizontal");
        assert_eq!(merged["toolbar_position"], json!({ "x": -1200, "y": 48 }));
        assert_eq!(merged["launch_hotkey"], "Alt+Shift+9");
        assert_eq!(merged["emergency_hotkey"], "Ctrl+Shift+F11");
        assert_eq!(merged["future_setting"]["preserve"], true);
    }

    #[::core::prelude::v1::test]
    fn screen_draw_palette_updates_only_selected_slot_and_default_ink() {
        use super::super::screen_draw_toolbar::LiveAction;
        let baseline = ScreenDrawSettings::default();
        let ink = RgbaColor::rgba(7, 37, 77, 255);
        let mut concurrent = baseline.clone();
        concurrent.palette[0] = RgbaColor::rgba(9, 2, 3, 255);
        let desired = LiveAction::Palette(23, baseline.palette[23], ink).preferences(&baseline).unwrap();
        let latest = serde_json::to_value(&concurrent).unwrap();
        let (merged, changed) = merge_idle_preference_entry(Some(&latest), &baseline, &desired).unwrap();
        assert!(changed);
        let restored = super::decode_screen_draw_settings(merged).unwrap();
        assert_eq!(restored.default_color, ink);
        assert_eq!(restored.palette[23], ink);
        assert_eq!(restored.palette[..23], concurrent.palette[..23]);
        assert!(LiveAction::Palette(24, baseline.palette[23], ink).preferences(&baseline).is_none());
        let mut conflicting = concurrent.clone();
        conflicting.palette[23] = RgbaColor::rgba(30, 20, 10, 255);
        let conflicting = serde_json::to_value(conflicting).unwrap();
        assert!(merge_idle_preference_entry(Some(&conflicting), &baseline, &desired).is_err());
        let mut already_saved = concurrent;
        already_saved.palette[23] = ink;
        let already_saved = serde_json::to_value(already_saved).unwrap();
        assert!(merge_idle_preference_entry(Some(&already_saved), &baseline, &desired).is_ok());
    }

    #[test]
    fn screen_draw_live_preferences_restore_custom_background_and_refresh_finish_export() {
        use super::super::screen_draw_toolbar::{LiveAction, reconcile_export_background};
        use multi_launcher::screen_draw::ExportBackground;

        let mut saved = json!({"future_setting": 17});
        let original = ScreenDrawSettings::default();
        let mut selected = ExportBackground::Solid(original.custom_background);
        let custom = RgbaColor::rgba(9, 42, 100, 255);
        let ink = RgbaColor::rgba(17, 66, 29, 255);
        for change in [
            LiveAction::Tool(ScreenDrawTool::Arrow),
            LiveAction::Thickness(9.5),
            LiveAction::Color(ink),
            LiveAction::Background(CanvasBackground::Solid(custom)),
            LiveAction::Background(CanvasBackground::White),
        ] {
            let baseline = super::decode_screen_draw_settings(saved.clone()).unwrap();
            let desired = change.preferences(&baseline).unwrap();
            assert!(has_idle_preference_changes(&baseline, &desired));
            saved = merge_idle_preference_entry(Some(&saved), &baseline, &desired).unwrap().0;
            selected = reconcile_export_background(selected, &desired);
        }
        let reopened = super::decode_screen_draw_settings(saved.clone()).unwrap();
        assert_eq!(reopened.default_background, CanvasBackground::White);
        assert_eq!(reopened.custom_background, custom);
        assert_eq!(reopened.default_tool, ScreenDrawTool::Arrow);
        assert_eq!(reopened.default_color, ink);
        assert_eq!(reopened.default_thickness, 9.5);
        assert_eq!(selected, ExportBackground::Solid(custom));
        assert_eq!(saved["future_setting"], 17);
        let restored = LiveAction::Background(CanvasBackground::Solid(reopened.custom_background))
            .preferences(&reopened).unwrap();
        assert_eq!(restored.default_background, CanvasBackground::Solid(custom));
        assert_eq!(reconcile_export_background(ExportBackground::Transparent, &restored),
            ExportBackground::Transparent);
        assert!(LiveAction::Clear.preferences(&restored).is_none());
    }

    #[test]
    fn idle_preference_noop_does_not_create_or_rewrite_fields() {
        let baseline = ScreenDrawSettings::default();
        let desired = baseline.clone();
        let latest = json!({
            "launch_hotkey": "Alt+Shift+9",
            "future_setting": 17
        });

        assert!(!has_idle_preference_changes(&baseline, &desired));
        let (merged, changed) =
            merge_idle_preference_entry(Some(&latest), &baseline, &desired).unwrap();
        assert!(!changed);
        assert_eq!(merged, latest);
    }

    #[test]
    fn idle_preference_patch_refuses_malformed_screen_draw_entry() {
        let baseline = ScreenDrawSettings::default();
        let mut desired = baseline.clone();
        desired.default_thickness = 4.5;
        let malformed = Value::String("do not replace this value".into());
        assert!(merge_idle_preference_entry(Some(&malformed), &baseline, &desired).is_err());
    }

    #[test]
    fn screen_draw_update_keeps_unrelated_plugin_settings() {
        let mut settings = Settings::default();
        settings.plugin_settings.insert(
            "screen_draw".into(),
            json!({ "emergency_hotkey": "Ctrl+Shift+F11", "future": 3 }),
        );
        settings.plugin_settings.insert(
            "launcher_other_plugin".into(),
            json!({ "unknown": [1, 2, 3] }),
        );
        let other_plugin = settings.plugin_settings["launcher_other_plugin"].clone();
        let baseline = ScreenDrawSettings::default();
        let mut desired = baseline.clone();
        desired.default_tool = ScreenDrawTool::Text;

        let accepted = patch_settings_screen_draw(&mut settings, &baseline, &desired).unwrap();

        assert_eq!(accepted.default_tool, ScreenDrawTool::Text);
        assert!(!settings.plugin_settings.contains_key("emergency_hotkey"));
        assert_eq!(
            settings.plugin_settings["launcher_other_plugin"],
            other_plugin
        );
        assert_eq!(
            settings.plugin_settings["screen_draw"]["emergency_hotkey"],
            "Ctrl+Shift+F11"
        );
    }

    #[test]
    fn cold_toolbar_geometry_uses_orientation_client_size_and_preserves_signed_origin() {
        let position = DesktopPoint::new(-1200, 48);
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: -1200,
                top: 48,
                right: -1098,
                bottom: 170,
            },
            client_width: 80,
            client_height: 90,
            scale_factor: 1.5,
        };

        let geometry =
            geometry_at_physical_position(position, metrics, ToolbarOrientation::Vertical).unwrap();

        assert_eq!(
            geometry.position,
            SavedWindowPosition { x: -800.0, y: 32.0 }
        );
        assert_eq!(geometry.size.width, 264.0 + 22.0 / 1.5);
        assert_eq!(geometry.size.height, 700.0 + 32.0 / 1.5);
    }

    #[test]
    fn native_placement_uses_the_requested_outer_origin_despite_backend_frame_offsets() {
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: 16,
                top: 5,
                right: 296,
                bottom: 744,
            },
            client_width: 264,
            client_height: 700,
            scale_factor: 1.0,
        };
        for position in [super::TOOLBAR_POSITION_DEFAULT, DesktopPoint::new(450, 400)] {
            let geometry =
                geometry_at_physical_position(position, metrics, ToolbarOrientation::Vertical)
                    .unwrap();
            assert_eq!(geometry.position.x, position.x as f32);
            assert_eq!(geometry.position.y, position.y as f32);
            assert_eq!((geometry.size.width, geometry.size.height), (280.0, 739.0));
        }
    }

    #[test]
    fn initial_gpui_bounds_use_the_signed_saved_physical_origin_and_display_scale() {
        let bounds = toolbar_window_bounds(
            DesktopPoint::new(-1200, 48),
            ToolbarOrientation::Horizontal,
            1.5,
        )
        .unwrap();
        let WindowBounds::Windowed(bounds) = bounds else {
            panic!("the idle toolbar must open windowed");
        };

        assert_eq!(bounds.origin.x.as_f32(), -800.0);
        assert_eq!(bounds.origin.y.as_f32(), 32.0);
        assert_eq!(bounds.size.width.as_f32(), 700.0);
        assert_eq!(bounds.size.height.as_f32(), 264.0);
    }
}
