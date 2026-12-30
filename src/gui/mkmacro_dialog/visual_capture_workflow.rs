//! Immediate, host-independent rectangle authoring orchestration.
//!
//! Selection starts synchronously when requested. Confirmation completes in the
//! purpose-specific way: search regions publish geometry directly, while
//! reference images are captured and persisted. The workflow neither observes
//! nor changes launcher or dialog visibility, and has no restoration phase.

use super::visual_overlay::{
    NativeVisualOverlayService, OperationId, OverlayErrorKind, RectanglePurpose,
    VisualOverlayCommand, VisualOverlayController, VisualOverlayError, VisualOverlayEvent,
};
use crate::mkmacro::ScreenRect;
use crate::mkmacro::{
    ImageAssetAuthoringService, ImageImportChoice, ImageImportResult, MkImageRef, MkMacroStore,
    ScreenCaptureBackend,
};
use crate::pinboard::{PinCaptureIdentity, PinCaptureOperationId, Pinboard};
use image::RgbaImage;
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

type OverlayServiceFactory =
    Arc<dyn Fn() -> Result<NativeVisualOverlayService, std::io::Error> + Send + Sync>;

/// Cloneable command client for the thread which exclusively owns native overlays.
/// GUI calls only enqueue work or drain already-produced semantic events.
#[derive(Clone)]
pub struct SharedVisualOverlayController(Arc<SharedOverlayClient>);

/// Launcher-owned GPUI access to the production rectangle authoring worker.
pub struct RegionAuthoringOverlay(SharedVisualOverlayController);

/// A passive recorder outline. It never acquires a selector or captures pixels.
pub struct RecordingRegionPreview {
    service: NativeVisualOverlayService,
}

impl RecordingRegionPreview {
    pub fn show(rect: ScreenRect) -> Result<Self, String> {
        let command = recording_region_preview_command(rect)?;
        let service = NativeVisualOverlayService::start()
            .map_err(|error| format!("Could not start recording outline: {error}"))?;
        let preview = Self { service };
        preview.service.commands.send(command)
            .map_err(|error| format!("Could not show recording outline: {error}"))?;
        Ok(preview)
    }

    /// Drain only already-produced events. Native shutdown never blocks the UI.
    pub fn poll(&self) -> Option<Result<(), String>> {
        let event = match self.service.events.try_recv() {
            Ok(event) => event,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Some(Err("The recording outline service stopped.".into()));
            }
        };
        Some(match event {
            VisualOverlayEvent::Expired { operation_id: 1 }
            | VisualOverlayEvent::Cancelled { operation_id: 1 } => Ok(()),
            VisualOverlayEvent::Error { operation_id: 1, error } => Err(error.message),
            _ => Err("The recording outline returned an unexpected response.".into()),
        })
    }
}

fn recording_region_preview_command(rect: ScreenRect) -> Result<VisualOverlayCommand, String> {
    rect.validate_capture().map_err(|error| error.to_string())?;
    Ok(VisualOverlayCommand::RecordingRectangle { operation_id: 1, rect, persistent: false })
}

impl Drop for RecordingRegionPreview {
    fn drop(&mut self) {
        self.service.request_shutdown();
    }
}

/// Operation-scoped recorder selector on the shared native overlay worker.
pub struct RecordingRegionOperation {
    overlay: SharedVisualOverlayController,
    id: OperationId,
}

impl RecordingRegionOperation {
    pub fn poll(&self) -> Option<Result<Option<ScreenRect>, String>> {
        Some(match self.overlay.poll_recording_region_rectangle_event(self.id)? {
            VisualOverlayEvent::RectangleConfirmed { purpose: RectanglePurpose::RecordingRegion, rect, .. } => Ok(Some(rect)),
            VisualOverlayEvent::Cancelled { .. } | VisualOverlayEvent::Expired { .. } => Ok(None),
            VisualOverlayEvent::Error { error, .. } => Err(error.message),
            _ => Err("The recording selector returned an unexpected response.".into()),
        })
    }

    pub fn cancel(&self) {
        self.overlay.cancel_recording_region_operation(self.id);
    }
}

impl Drop for RecordingRegionOperation {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Default for RegionAuthoringOverlay {
    fn default() -> Self {
        Self(SharedVisualOverlayController::from_factory(Arc::new(NativeVisualOverlayService::start), false))
    }
}

/// Shares the launcher's selector without allowing a drawing session to
/// replace or cancel an unrelated visual operation.
pub struct ScreenDrawSelector(SharedVisualOverlayController);

impl ScreenDrawSelector {
    pub fn begin(&self, bounds: ScreenRect) -> Result<OperationId, String> {
        if self.0.has_pending_selector() {
            return Err("Another screen selection is active.".into());
        }
        Ok(self.0.begin_rectangle_pick(RectanglePurpose::ScreenDrawExport, bounds))
    }

    pub fn operation_id(&self) -> Option<OperationId> {
        self.0.operation_id()
    }

    pub fn poll(&self, id: OperationId) -> Option<VisualOverlayEvent> {
        self.0.poll_rectangle_event(id)
    }

    pub fn cancel(&self, id: OperationId) {
        self.0.cancel_screen_draw_operation(id);
    }
}

impl RegionAuthoringOverlay {
    pub fn begin_recording_selection(&self, desktop: ScreenRect) -> Result<RecordingRegionOperation, String> {
        desktop.validate_capture().map_err(|error| error.to_string())?;
        let _dispatch = self.0.0.selector_dispatch_control.lock().unwrap();
        if self.0.has_pending_selector() {
            return Err("Another screen selection is active.".into());
        }
        let id = self.0.begin_recording_region_serialized(desktop).map_err(|error| error.to_string())?;
        Ok(RecordingRegionOperation { overlay: self.0.clone(), id })
    }
    pub fn screen_draw_client(&self) -> ScreenDrawSelector {
        ScreenDrawSelector(self.0.clone())
    }

    /// Acquire the shared selector and image budget together, without opening
    /// the overlay. Park ROOT and exclude existing pins before dispatch.
    pub fn reserve_pinboard_selection(
        &self,
        board: &mut Pinboard,
    ) -> Result<PinboardSelection, String> {
        self.reserve_pinboard(board, false)
    }

    pub fn reserve_pinboard_live_selection(&self, board: &mut Pinboard) -> Result<PinboardSelection, String> {
        self.reserve_pinboard(board, true)
    }

    fn reserve_pinboard(&self, board: &mut Pinboard, live: bool) -> Result<PinboardSelection, String> {
        let id = self
            .0
            .reserve_pinboard_rectangle_pick()
            .map_err(|error| error.to_string())?;
        let reservation = PinCaptureOperationId::new(id)
            .ok_or_else(|| "Invalid screenshot pin selector identity.".to_owned())
            .and_then(|id| (if live { board.reserve_live_capture(id) } else { board.reserve_capture(id) }).map_err(|error| error.to_string()));
        match reservation {
            Ok(identity) => Ok(PinboardSelection {
                overlay: self.0.clone(),
                identity,
                selecting: None,
                cancelled: false,
            }),
            Err(error) => {
                self.0.abort_reserved_pinboard_rectangle_pick(id);
                Err(error)
            }
        }
    }

    /// Includes retired selectors whose terminal cleanup is still pending.
    pub fn has_pending_selector(&self) -> bool {
        if self.0.0.screen_draw_id.load(Ordering::Acquire) != 0 {
            self.0.receive_into_editor();
        }
        self.0.has_pending_selector()
    }

    /// Reserve the existing rectangle worker without displacing another user.
    /// The checked desktop is the one used for launcher parking.
    pub fn begin_ocr_selection(&self, desktop: ScreenRect) -> Result<GeneralOcrOperation, String> {
        let id = self.0.begin_retained_ocr_selection(desktop)?;
        Ok(GeneralOcrOperation {
            overlay: self.0.clone(),
            id,
        })
    }

    pub fn select(&self) -> Result<RegionOverlayOperation, String> {
        self.select_for(RectanglePurpose::SearchRegion)
    }

    pub fn select_reference(&self) -> Result<RegionOverlayOperation, String> {
        self.select_for(RectanglePurpose::ReferenceImageCapture)
    }

    fn select_for(&self, purpose: RectanglePurpose) -> Result<RegionOverlayOperation, String> {
        #[cfg(windows)]
        {
            use crate::mkmacro::{ScreenCaptureBackend, WindowsScreenCaptureBackend};
            let desktop = WindowsScreenCaptureBackend::system()
                .virtual_desktop()
                .map_err(|error| error.message)?;
            let id = self.0.begin_rectangle_pick(purpose, desktop);
            Ok(RegionOverlayOperation { overlay: self.0.clone(), id })
        }
        #[cfg(not(windows))]
        Err("Screen rectangle selection is only supported on Windows.".into())
    }

    pub fn preview(&self, rect: ScreenRect) -> RegionOverlayOperation {
        let id = self.0.preview_rectangle(rect);
        RegionOverlayOperation { overlay: self.0.clone(), id }
    }

    pub fn preview_ocr_debug(
        &self,
        plan: super::visual_overlay::OcrDebugOverlayPlan,
    ) -> RegionOverlayOperation {
        let id = self.0.preview_ocr_debug(plan);
        RegionOverlayOperation { overlay: self.0.clone(), id }
    }

    pub fn preview_desktop(&self, monitors: Vec<crate::mkmacro::MonitorDescriptor>) -> RegionOverlayOperation {
        let id = self.0.preview_desktop(monitors);
        RegionOverlayOperation { overlay: self.0.clone(), id }
    }

    pub fn preview_monitor(&self, monitor: crate::mkmacro::MonitorDescriptor) -> RegionOverlayOperation {
        let id = self.0.highlight_monitor(monitor);
        RegionOverlayOperation { overlay: self.0.clone(), id }
    }

    pub fn preview_window(&self, rect: ScreenRect, client: bool) -> RegionOverlayOperation {
        let kind = if client {
            super::visual_overlay::WindowAreaKind::ClientArea
        } else {
            super::visual_overlay::WindowAreaKind::WholeWindow
        };
        let id = self.0.highlight_window(rect, kind);
        RegionOverlayOperation { overlay: self.0.clone(), id }
    }
}

/// The exact selector lease survives native close, readback and restoration.
/// Dropping a live lease cannot release another operation or imply cleanup.
#[must_use = "retain through selector close, capture drain and restoration, then finish"]
pub struct PinboardSelection {
    overlay: SharedVisualOverlayController,
    identity: PinCaptureIdentity,
    selecting: Option<ScreenRect>,
    cancelled: bool,
}

impl PinboardSelection {
    pub fn identity(&self) -> PinCaptureIdentity {
        self.identity
    }

    fn id(&self) -> OperationId {
        self.identity.operation_id.get()
    }

    /// Dispatch only after both native exclusion acknowledgements.
    pub fn dispatch(&mut self, board: &Pinboard, desktop: ScreenRect) -> Result<(), String> {
        if self.cancelled || board.active_capture() != Some(self.identity) {
            return Err("The screenshot pin reservation is no longer current.".into());
        }
        desktop
            .validate_capture()
            .map_err(|error| error.to_string())?;
        self.overlay
            .begin_reserved_pinboard_rectangle_pick(self.id(), desktop)?;
        self.selecting = Some(desktop);
        Ok(())
    }

    pub fn cancel(&mut self) {
        if !self.cancelled && self.selecting.is_some() {
            self.overlay.cancel_pinboard_rectangle_pick(self.id());
        }
        self.cancelled = true;
    }

    /// Pending until the native terminal has been consumed and acknowledged.
    /// A confirmation racing a cancellation never authorizes a pixel read.
    pub fn poll(&mut self) -> Option<Result<Option<ScreenRect>, String>> {
        let desktop = self.selecting?;
        let event = self.overlay.poll_pinboard_rectangle_event(self.id())?;
        if event_operation_id(&event) != self.id()
            || !self
                .overlay
                .acknowledge_pinboard_rectangle_closed(self.id())
        {
            return Some(Err(
                "Screenshot pin selector closure was not acknowledged.".into()
            ));
        }
        self.selecting = None;
        Some(match event {
            VisualOverlayEvent::Error { error, .. } => Err(error.to_string()),
            _ if self.cancelled => Ok(None),
            VisualOverlayEvent::RectangleConfirmed {
                purpose: RectanglePurpose::PinboardCapture,
                rect,
                ..
            } if desktop.contains(rect) => Ok(Some(rect)),
            VisualOverlayEvent::Cancelled { .. } | VisualOverlayEvent::Expired { .. } => Ok(None),
            _ => Err("The screenshot pin selector returned an invalid selection.".into()),
        })
    }

    /// Call after restoring excluded windows and committing or cancelling the
    /// exact board reservation. A premature attempt retains the shared slot.
    pub fn finish(&mut self, board: &Pinboard) -> bool {
        self.selecting.is_none()
            && board.active_capture() != Some(self.identity)
            && self.overlay.finish_pinboard_rectangle_pick(self.id())
    }
}

/// Handle to the dedicated OCR terminal queue. Cancellation invalidates native
/// selection immediately but the caller must poll through acknowledgement.
#[must_use = "retain and poll through native selector cleanup"]
pub struct GeneralOcrOperation {
    overlay: SharedVisualOverlayController,
    id: OperationId,
}

impl GeneralOcrOperation {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn cancel(&self) {
        self.overlay.cancel_general_ocr_operation(self.id);
    }

    pub fn poll(&self) -> Option<Result<Option<ScreenRect>, String>> {
        let event = self.overlay.poll_general_ocr_rectangle_event(self.id)?;
        Some(match event {
            VisualOverlayEvent::RectangleConfirmed {
                purpose: RectanglePurpose::GeneralOcrCapture,
                rect,
                ..
            } => Ok(Some(rect)),
            VisualOverlayEvent::Cancelled { .. } | VisualOverlayEvent::Expired { .. } => Ok(None),
            VisualOverlayEvent::Error { error, .. } => Err(error.to_string()),
            _ => Err("OCR selector returned an unexpected terminal event".into()),
        })
    }
}

/// A single overlay request, cancelled only if it still owns the worker.
pub struct RegionOverlayOperation {
    overlay: SharedVisualOverlayController,
    id: OperationId,
}

impl RegionOverlayOperation {
    pub fn poll_selection(&self) -> Option<Result<Option<ScreenRect>, String>> {
        // Leave other owners' terminal events queued for their own operations.
        let event = self.overlay.poll_rectangle(self.id)?;
        match event {
            VisualOverlayEvent::RectangleConfirmed { purpose: RectanglePurpose::SearchRegion | RectanglePurpose::ReferenceImageCapture, rect, .. } => Some(Ok(Some(rect))),
            VisualOverlayEvent::Cancelled { .. } | VisualOverlayEvent::Expired { .. } => Some(Ok(None)),
            VisualOverlayEvent::Error { error, .. } => Some(Err(error.message)),
            _ => Some(Err("The rectangle overlay returned an unexpected response.".into())),
        }
    }
}

impl Drop for RegionOverlayOperation {
    fn drop(&mut self) {
        self.overlay.cancel_operation(self.id);
    }
}
struct SharedOverlayClient {
    /// This mutex is the serialization boundary for starts, retirement, and
    /// terminal shutdown.  In particular, shutdown cannot race a replacement
    /// worker into existence.
    service: Mutex<OverlayServiceState>,
    selector_dispatch_control: Mutex<()>,
    factory: OverlayServiceFactory,
    next_id: AtomicU64,
    active_id: AtomicU64,
    editor_events: Mutex<VecDeque<VisualOverlayEvent>>,
    pinboard_selection: Mutex<PinboardSelectionOwner>,
    pinboard_selection_id: AtomicU64,
    screen_draw_id: AtomicU64,
    screen_draw_events: Mutex<VecDeque<VisualOverlayEvent>>,
    discarded_screen_draw_ids: Mutex<HashSet<OperationId>>,
    general_ocr_control: Mutex<()>,
    general_ocr_events: Mutex<GeneralOcrEventOwner>,
    recording_region_control: Mutex<()>,
    recording_region_events: Mutex<RecordingRegionEventOwner>,
    #[cfg(test)]
    pending_native_events_for_test: Mutex<VecDeque<VisualOverlayEvent>>,
}
#[derive(Default)]
struct PinboardSelectionOwner {
    slot: Option<PinboardSelectionSlot>,
    retired_ids: VecDeque<OperationId>,
    retired_operation_floor: OperationId,
}
struct PinboardSelectionSlot {
    operation_id: OperationId,
    dispatched: bool,
    retired: bool,
    terminal_seen: bool,
    selector_closed: bool,
    event: Option<VisualOverlayEvent>,
}
const PINBOARD_RETIRED_OPERATION_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinboardSelectionBusy {
    pub operation_id: Option<OperationId>,
    pub reason: &'static str,
}
impl fmt::Display for PinboardSelectionBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(operation_id) = self.operation_id {
            write!(f, "visual selection {operation_id} is still active")
        } else {
            f.write_str(self.reason)
        }
    }
}
impl std::error::Error for PinboardSelectionBusy {}
#[derive(Default)]
struct GeneralOcrEventOwner {
    current_id: Option<OperationId>,
    admission: OcrAdmission,
    retired_id: Option<OperationId>,
    events: VecDeque<VisualOverlayEvent>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum OcrAdmission {
    #[default]
    Replace,
    Retain,
}

#[derive(Default)]
struct RecordingRegionEventOwner {
    operation_id: Option<OperationId>,
    events: VecDeque<VisualOverlayEvent>,
    retired_ids: VecDeque<OperationId>,
}

impl RecordingRegionEventOwner {
    fn owns(&self, id: OperationId) -> bool {
        self.operation_id == Some(id)
    }

    fn retire(&mut self, id: OperationId) {
        if self.operation_id == Some(id) {
            self.operation_id = None;
        }
        self.events.retain(|event| event_operation_id(event) != id);
        if self.retired_ids.len() == PINBOARD_RETIRED_OPERATION_LIMIT {
            self.retired_ids.pop_front();
        }
        self.retired_ids.push_back(id);
    }
}
impl GeneralOcrEventOwner {
    fn retained(&self) -> Option<OperationId> {
        self.current_id
            .filter(|_| self.admission == OcrAdmission::Retain)
    }

    fn owns(&self, id: OperationId) -> bool {
        self.current_id == Some(id) || self.retired_id == Some(id)
    }

    fn retire(&mut self, id: OperationId) {
        if self.current_id == Some(id) {
            self.current_id = None;
        } else if self.retired_id == Some(id) {
            self.retired_id = None;
        }
        self.events.retain(|event| event_operation_id(event) != id);
    }
}

/// A prior OCR operation is still retired and must be polled before another
/// replacement can exceed the bounded pair of current/retired identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GeneralOcrSelectionBusy {
    pub operation_id: OperationId,
}
impl fmt::Display for GeneralOcrSelectionBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "OCR selection {} still has an unconsumed terminal event",
            self.operation_id
        )
    }
}
impl std::error::Error for GeneralOcrSelectionBusy {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordingRegionSelectionBusy;

impl fmt::Display for RecordingRegionSelectionBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the recording region selector is still awaiting native cleanup")
    }
}

impl std::error::Error for RecordingRegionSelectionBusy {}

struct OverlayServiceState {
    service: Option<NativeVisualOverlayService>,
    terminal_shutdown: bool,
}
impl SharedVisualOverlayController {
    /// Cooperatively stop the native owner before eframe exits the process.
    /// Keep the service/JoinHandle owned here while its shields await release.
    /// None means no exit was requested; false asks the GUI to cancel Close.
    pub(crate) fn poll_app_exit(&self, requested: bool) -> Option<bool> {
        let mut state = self.0.service.lock().unwrap();
        if !requested && !state.terminal_shutdown {
            return None;
        }
        if !state.terminal_shutdown {
            state.terminal_shutdown = true;
            if let Some(service) = &state.service {
                service.request_shutdown();
            }
        }
        if state
            .service
            .as_ref()
            .is_some_and(|service| !service.is_finished())
        {
            return Some(false);
        }
        if let Some(mut service) = state.service.take() {
            service.shutdown_and_join();
        }
        self.set_active_id(0);
        if let Ok(mut owner) = self.0.recording_region_events.lock()
            && let Some(id) = owner.operation_id
        {
            owner.retire(id);
        }
        self.sync_exclusive_owner();
        Some(true)
    }
    fn set_active_id(&self, id: OperationId) {
        self.0.active_id.store(id, Ordering::Release);
        self.sync_exclusive_owner();
    }

    fn sync_exclusive_owner(&self) {
        let ocr_pending = self
            .0
            .general_ocr_events
            .lock()
            .is_ok_and(|owner| owner.retained().is_some());
        let recording_region_pending = self
            .0
            .recording_region_events
            .lock()
            .is_ok_and(|owner| owner.operation_id.is_some());
        crate::hotkey::launcher_invocation::set_exclusive_owner(
            crate::hotkey::launcher_invocation::ExclusiveOwner::VisualSelection,
            self.0.active_id.load(Ordering::Acquire) != 0
                || self.0.pinboard_selection_id.load(Ordering::Acquire) != 0
                || recording_region_pending
                || ocr_pending,
        );
    }
    /// Creates the production owner.  This is deliberately visible only to the
    /// containing dialog module so action/condition editors cannot accidentally
    /// grow their own native worker.
    pub(super) fn new_dialog_owner() -> Self {
        Self::from_factory(Arc::new(NativeVisualOverlayService::start), true)
    }
    pub(in crate::gui) fn new_crop_owner() -> Self {
        Self::from_factory(Arc::new(NativeVisualOverlayService::start), false)
    }
    /// Legacy one-shot test constructor.  Because the controller is consumed by
    /// generation one, this constructor cannot validate worker restart.
    pub fn new(controller: VisualOverlayController) -> Self {
        let controller = Arc::new(Mutex::new(Some(controller)));
        Self::from_factory(
            Arc::new(move || {
                let controller = controller.lock().unwrap().take().ok_or_else(|| {
                    std::io::Error::other("one-shot overlay controller was already consumed")
                })?;
                NativeVisualOverlayService::start_with(move || controller)
            }),
            true,
        )
    }
    fn from_factory(factory: OverlayServiceFactory, eager_start: bool) -> Self {
        let service = eager_start.then(|| factory()).and_then(Result::ok);
        Self(Arc::new(SharedOverlayClient {
            service: Mutex::new(OverlayServiceState {
                service,
                terminal_shutdown: false,
            }),
            selector_dispatch_control: Mutex::new(()),
            factory,
            next_id: AtomicU64::new(1),
            active_id: AtomicU64::new(0),
            editor_events: Mutex::new(VecDeque::new()),
            pinboard_selection: Mutex::new(PinboardSelectionOwner::default()),
            pinboard_selection_id: AtomicU64::new(0),
            screen_draw_id: AtomicU64::new(0),
            screen_draw_events: Mutex::new(VecDeque::new()),
            discarded_screen_draw_ids: Mutex::new(HashSet::new()),
            general_ocr_control: Mutex::new(()),
            general_ocr_events: Mutex::new(GeneralOcrEventOwner::default()),
            recording_region_control: Mutex::new(()),
            recording_region_events: Mutex::new(RecordingRegionEventOwner::default()),
            #[cfg(test)]
            pending_native_events_for_test: Mutex::new(VecDeque::new()),
        }))
    }

    /// Restart-capable constructor for deterministic unit tests.  The closure
    /// is invoked once per generation and may inject a startup failure.
    #[cfg(test)]
    pub(crate) fn new_with_controller_factory<F>(factory: F) -> Self
    where
        F: Fn() -> Result<VisualOverlayController, std::io::Error> + Send + Sync + 'static,
    {
        let factory = Arc::new(factory);
        Self::from_factory(
            Arc::new(move || {
                let controller = factory()?;
                NativeVisualOverlayService::start_with(move || controller)
            }),
            false,
        )
    }

    /// Explicitly and permanently shuts down the shared native owner.
    #[cfg(test)]
    pub(crate) fn terminal_shutdown_for_test(&self) {
        let mut state = self.0.service.lock().unwrap();
        state.terminal_shutdown = true;
        self.set_active_id(0);
        if let Some(mut service) = state.service.take() {
            service.shutdown_and_join();
        }
    }

    #[cfg(test)]
    pub(crate) fn inject_editor_event_for_test(&self, event: VisualOverlayEvent) {
        self.0.editor_events.lock().unwrap().push_back(event);
    }

    #[cfg(test)]
    pub(crate) fn inject_pinboard_event_for_test(&self, event: VisualOverlayEvent) {
        self.0
            .pending_native_events_for_test
            .lock()
            .unwrap()
            .push_back(event);
    }

    #[cfg(test)]
    fn inject_native_event_for_test(&self, event: VisualOverlayEvent) {
        let id = event_operation_id(&event);
        let _ = self
            .0
            .active_id
            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
        self.sync_exclusive_owner();
        self.route_event(event);
    }

    #[cfg(test)]
    pub(crate) fn screen_draw_discard_pending_for_test(&self, operation_id: OperationId) -> bool {
        self.0
            .discarded_screen_draw_ids
            .lock()
            .unwrap()
            .contains(&operation_id)
    }

    #[cfg(test)]
    pub(crate) fn test_fixture() -> TestOverlayServiceFixture {
        let observer = Arc::new(super::visual_overlay::ServiceTestObserver::default());
        let factory: OverlayServiceFactory = Arc::new({
            let observer = observer.clone();
            move || {
                NativeVisualOverlayService::start_with_observer(
                    {
                        let observer = observer.clone();
                        move || {
                            VisualOverlayController::new(Box::new(
                                super::visual_overlay::ServiceTestRenderer(observer),
                            ))
                        }
                    },
                    observer.clone(),
                )
            }
        });
        TestOverlayServiceFixture {
            controller: Self::from_factory(factory, true),
            observer,
        }
    }
    fn allocate(&self) -> OperationId {
        loop {
            let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                return id;
            }
        }
    }
    fn send_with_recovery(&self, id: OperationId, command: VisualOverlayCommand) -> OperationId {
        let _dispatch = self.0.selector_dispatch_control.lock().unwrap();
        self.send_with_recovery_serialized(id, command)
    }

    fn send_with_recovery_serialized(
        &self,
        id: OperationId,
        command: VisualOverlayCommand,
    ) -> OperationId {
        let retained_ocr = self.0.general_ocr_events.lock().unwrap().retained();
        if retained_ocr.is_some_and(|owned| owned != id) {
            return self.finish_dispatch(
                id,
                Vec::new(),
                Some("OCR still owns the shared screen selection".into()),
            );
        }
        let incoming_is_recording = matches!(
            &command,
            VisualOverlayCommand::BeginRectanglePick {
                purpose: RectanglePurpose::RecordingRegion,
                ..
            }
        );
        let recorder_owner = self.0.recording_region_events.lock().unwrap();
        let recorder_operation = recorder_owner.operation_id;
        let recorder_conflict = recorder_operation.filter(|owned| *owned != id);
        drop(recorder_owner);
        if let Some(owned) = recorder_conflict {
            return self.finish_dispatch(
                id,
                Vec::new(),
                Some(format!(
                    "Recording region selector operation {owned} still owns the shared selector"
                )),
            );
        }
        if incoming_is_recording && self.other_selector_owner(id).is_some() {
            return self.finish_dispatch(
                id,
                Vec::new(),
                Some("Another visual selector owns the shared screen selection".into()),
            );
        }
        let mut buffered = Vec::new();
        let failure = {
            let mut state = self.0.service.lock().unwrap();
            if state.terminal_shutdown {
                Some("Visual overlay owner has shut down".to_owned())
            } else if self.0.pinboard_selection_id.load(Ordering::Acquire) != 0
                && self.0.pinboard_selection_id.load(Ordering::Acquire) != id
            {
                Some("A pinboard capture owns the shared screen selection".to_owned())
            } else {
                let dead = state
                    .service
                    .as_ref()
                    .is_some_and(|service| service.is_finished());
                if dead {
                    let mut retired = state.service.take().unwrap();
                    buffered.extend(retired.cleanup_finished());
                    self.set_active_id(0);
                }
                if state.service.is_none() {
                    match (self.0.factory)() {
                        Ok(service) => state.service = Some(service),
                        Err(error) => {
                            let prefix = if dead {
                                "Visual overlay worker terminated and could not be restarted"
                            } else {
                                "Could not start visual overlay worker"
                            };
                            return self.finish_dispatch(
                                id,
                                buffered,
                                Some(format!("{prefix}: {error}")),
                            );
                        }
                    }
                }
                let service = state.service.as_ref().unwrap();
                let previous = self.0.active_id.load(Ordering::Acquire);
                // Replacement is part of dispatch, rather than a convention imposed
                // on individual editors.  Consequently active and passive operations
                // have identical ordering and the old operation is cancelled once.
                let replacement_sent = previous == 0
                    || service
                        .commands
                        .send(VisualOverlayCommand::Cancel {
                            expected_operation_id: Some(previous),
                        })
                        .is_ok();
                if replacement_sent && service.commands.send(command.clone()).is_ok() {
                    self.set_active_id(id);
                    None
                } else {
                    // The receiver can close between is_finished and send. Retire
                    // that generation and retry this same request (and id) once.
                    let mut retired = state.service.take().unwrap();
                    retired.shutdown_and_join();
                    self.set_active_id(0);
                    match (self.0.factory)() {
                        Err(error) => Some(format!(
                            "Visual overlay worker terminated and could not be restarted: {error}"
                        )),
                        Ok(service) => {
                            state.service = Some(service);
                            if state
                                .service
                                .as_ref()
                                .unwrap()
                                .commands
                                .send(command)
                                .is_ok()
                            {
                                self.set_active_id(id);
                                None
                            } else {
                                let mut rejected = state.service.take().unwrap();
                                rejected.shutdown_and_join();
                                Some("Visual overlay replacement rejected the command".into())
                            }
                        }
                    }
                }
            }
        };
        self.finish_dispatch(id, buffered, failure)
    }

    fn other_selector_owner(&self, expected: OperationId) -> Option<OperationId> {
        let active = self.0.active_id.load(Ordering::Acquire);
        if active != 0 && active != expected {
            return Some(active);
        }
        let screen_draw = self.0.screen_draw_id.load(Ordering::Acquire);
        if screen_draw != 0 && screen_draw != expected {
            return Some(screen_draw);
        }
        let pinboard = self.0.pinboard_selection_id.load(Ordering::Acquire);
        if pinboard != 0 && pinboard != expected {
            return Some(pinboard);
        }
        let ocr = self.0.general_ocr_events.lock().unwrap();
        if let Some(id) = ocr
            .current_id
            .into_iter()
            .chain(ocr.retired_id)
            .find(|id| *id != expected)
        {
            return Some(id);
        }
        None
    }
    fn finish_dispatch(
        &self,
        id: OperationId,
        buffered: Vec<VisualOverlayEvent>,
        failure: Option<String>,
    ) -> OperationId {
        for event in buffered {
            self.route_event(event);
        }
        if let Some(message) = failure {
            let _ = self
                .0
                .active_id
                .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
            let event = VisualOverlayEvent::Error {
                operation_id: id,
                error: VisualOverlayError {
                    kind: OverlayErrorKind::Platform,
                    message,
                },
            };
            self.route_event(event);
        }
        self.sync_exclusive_owner();
        id
    }
    pub fn begin_rectangle_pick(
        &self,
        purpose: RectanglePurpose,
        virtual_desktop: ScreenRect,
    ) -> OperationId {
        let id = self.allocate();
        if purpose == RectanglePurpose::ScreenDrawExport {
            self.0.screen_draw_id.store(id, Ordering::Release);
        }
        self.send_with_recovery(
            id,
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose,
                virtual_desktop,
            },
        )
    }

    /// Reserves the one shared rectangle-selection slot for a pin capture
    /// without dispatching native work. The caller must reserve its image
    /// budget and obtain actual capture-exclusion acknowledgements before
    /// calling `begin_reserved_pinboard_rectangle_pick`.
    pub(crate) fn reserve_pinboard_rectangle_pick(
        &self,
    ) -> Result<OperationId, PinboardSelectionBusy> {
        let _dispatch = self.0.selector_dispatch_control.lock().unwrap();
        // Route any already-produced event to its current owner before
        // reserving the shared selection slot.
        self.receive_into_editor();
        let _service = self.0.service.lock().unwrap();
        let active_id = self.0.active_id.load(Ordering::Acquire);
        if active_id != 0 {
            return Err(PinboardSelectionBusy {
                operation_id: Some(active_id),
                reason: "another visual selection is still active",
            });
        }
        if self.0.screen_draw_id.load(Ordering::Acquire) != 0 {
            return Err(PinboardSelectionBusy {
                operation_id: None,
                reason: "Screen Draw still owns the shared screen selection",
            });
        }
        if let Some(operation_id) = self.0.recording_region_events.lock().unwrap().operation_id {
            return Err(PinboardSelectionBusy {
                operation_id: Some(operation_id),
                reason: "the recorder still owns the shared screen selection",
            });
        }
        let ocr_owner = self.0.general_ocr_events.lock().unwrap();
        if ocr_owner.current_id.is_some() || ocr_owner.retired_id.is_some() {
            return Err(PinboardSelectionBusy {
                operation_id: None,
                reason: "Screen Region OCR still owns the shared screen selection",
            });
        }
        drop(ocr_owner);
        let mut owner = self.0.pinboard_selection.lock().unwrap();
        if owner.slot.is_some() {
            return Err(PinboardSelectionBusy {
                operation_id: owner.slot.as_ref().map(|slot| slot.operation_id),
                reason: "a prior pin capture is still draining native cleanup",
            });
        }
        let id = self.allocate();
        owner.slot = Some(PinboardSelectionSlot {
            operation_id: id,
            dispatched: false,
            retired: false,
            terminal_seen: false,
            selector_closed: false,
            event: None,
        });
        self.0.pinboard_selection_id.store(id, Ordering::Release);
        drop(owner);
        drop(_service);
        self.sync_exclusive_owner();
        Ok(id)
    }

    /// Dispatches the already registered pin operation only after the caller
    /// has verified all capture-exclusion acknowledgements.
    pub(crate) fn begin_reserved_pinboard_rectangle_pick(
        &self,
        operation_id: OperationId,
        virtual_desktop: ScreenRect,
    ) -> Result<(), String> {
        {
            let mut owner = self.0.pinboard_selection.lock().unwrap();
            let slot = owner
                .slot
                .as_mut()
                .filter(|slot| slot.operation_id == operation_id)
                .ok_or_else(|| "pinboard selection reservation is no longer owned".to_owned())?;
            if slot.dispatched {
                return Err("pinboard selection was already dispatched".into());
            }
            slot.dispatched = true;
        }
        self.send_with_recovery(
            operation_id,
            VisualOverlayCommand::BeginRectanglePick {
                operation_id,
                purpose: RectanglePurpose::PinboardCapture,
                virtual_desktop,
            },
        );
        Ok(())
    }

    pub(crate) fn poll_pinboard_rectangle_event(
        &self,
        expected: OperationId,
    ) -> Option<VisualOverlayEvent> {
        self.receive_into_editor();
        let mut owner = self.0.pinboard_selection.lock().unwrap();
        let slot = owner
            .slot
            .as_mut()
            .filter(|slot| slot.operation_id == expected)?;
        let event = slot.event.take()?;
        slot.terminal_seen = true;
        Some(event)
    }

    pub(crate) fn cancel_pinboard_rectangle_pick(&self, expected: OperationId) {
        {
            let mut owner = self.0.pinboard_selection.lock().unwrap();
            if let Some(slot) = owner
                .slot
                .as_mut()
                .filter(|slot| slot.operation_id == expected)
            {
                slot.retired = true;
            } else {
                return;
            }
        }
        self.cancel_operation(expected);
    }

    /// Records that the consumed native terminal acknowledges selector close,
    /// while retaining exclusive selection ownership through capture cleanup.
    pub(crate) fn acknowledge_pinboard_rectangle_closed(&self, expected: OperationId) -> bool {
        let mut owner = self.0.pinboard_selection.lock().unwrap();
        let Some(slot) = owner
            .slot
            .as_mut()
            .filter(|slot| slot.operation_id == expected)
        else {
            return false;
        };
        if !slot.dispatched || !slot.terminal_seen {
            return false;
        }
        slot.selector_closed = true;
        true
    }

    /// Releases the reservation only after either no native command was sent
    /// or the terminal close was consumed and capture cleanup has completed.
    /// Late duplicates are quarantined in a bounded tombstone set.
    pub(crate) fn finish_pinboard_rectangle_pick(&self, expected: OperationId) -> bool {
        let mut owner = self.0.pinboard_selection.lock().unwrap();
        let Some(slot) = owner
            .slot
            .as_ref()
            .filter(|slot| slot.operation_id == expected)
        else {
            return false;
        };
        if slot.dispatched && (!slot.terminal_seen || !slot.selector_closed) {
            return false;
        }
        owner.slot = None;
        owner.retired_ids.push_back(expected);
        owner.retired_operation_floor = owner.retired_operation_floor.max(expected);
        while owner.retired_ids.len() > PINBOARD_RETIRED_OPERATION_LIMIT {
            owner.retired_ids.pop_front();
        }
        let _ = self.0.pinboard_selection_id.compare_exchange(
            expected,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        drop(owner);
        self.sync_exclusive_owner();
        true
    }

    /// Used during application teardown. Cancellation is operation-scoped; the
    /// caller waits on the native event channel until cleanup has produced its
    /// terminal acknowledgement or the worker has stopped and closed the owner.
    pub(crate) fn cancel_and_drain_pinboard_rectangle_pick(
        &self,
        expected: OperationId,
    ) -> Option<VisualOverlayEvent> {
        self.cancel_pinboard_rectangle_pick(expected);
        loop {
            if let Some(event) = self.poll_pinboard_rectangle_event(expected) {
                return Some(event);
            }
            let (incoming, stopped_events, stopped) = {
                let mut state = self.0.service.lock().unwrap();
                let Some(service) = state.service.as_ref() else {
                    return Some(VisualOverlayEvent::Error {
                        operation_id: expected,
                        error: VisualOverlayError {
                            kind: OverlayErrorKind::Platform,
                            message: "visual overlay owner stopped during pin cleanup".into(),
                        },
                    });
                };
                if service.is_finished() {
                    let mut stopped = state.service.take().unwrap();
                    let events = stopped.cleanup_finished();
                    (None, events, true)
                } else {
                    (service.events.recv().ok(), Vec::new(), false)
                }
            };
            for event in stopped_events {
                self.route_event(event);
            }
            if let Some(event) = incoming {
                self.route_event(event);
            } else if stopped {
                if let Some(event) = self.poll_pinboard_rectangle_event(expected) {
                    return Some(event);
                }
                return Some(VisualOverlayEvent::Error {
                    operation_id: expected,
                    error: VisualOverlayError {
                        kind: OverlayErrorKind::Platform,
                        message: "visual overlay worker stopped during pin cleanup".into(),
                    },
                });
            }
        }
    }

    /// Aborts a reservation if no native rectangle command was dispatched.
    pub(crate) fn abort_reserved_pinboard_rectangle_pick(&self, expected: OperationId) -> bool {
        let dispatched = self
            .0
            .pinboard_selection
            .lock()
            .unwrap()
            .slot
            .as_ref()
            .filter(|slot| slot.operation_id == expected)
            .is_some_and(|slot| slot.dispatched);
        !dispatched && self.finish_pinboard_rectangle_pick(expected)
    }

    /// Starts a general-purpose OCR selection and registers its identity before
    /// dispatch so startup/recovery errors use the OCR-owned event queue too.
    /// One replaced operation may remain retired until its terminal event is
    /// consumed; refusing a third identity keeps this owner bounded.
    pub(crate) fn begin_general_ocr_rectangle_pick(
        &self,
        virtual_desktop: ScreenRect,
    ) -> Result<OperationId, GeneralOcrSelectionBusy> {
        let _dispatch = self.0.selector_dispatch_control.lock().unwrap();
        self.dispatch_general_ocr_serialized(virtual_desktop, OcrAdmission::Replace)
    }

    /// Serialize admission and dispatch together. The stock replacement path
    /// remains available to its existing owner, but cannot displace this one.
    fn begin_retained_ocr_selection(&self, desktop: ScreenRect) -> Result<OperationId, String> {
        desktop
            .validate_capture()
            .map_err(|error| error.to_string())?;
        let _dispatch = self.0.selector_dispatch_control.lock().unwrap();
        if self.has_pending_selector() {
            return Err("Finish or cancel the current screen selection before OCR.".into());
        }
        self.dispatch_general_ocr_serialized(desktop, OcrAdmission::Retain)
            .map_err(|error| error.to_string())
    }

    fn dispatch_general_ocr_serialized(
        &self,
        virtual_desktop: ScreenRect,
        admission: OcrAdmission,
    ) -> Result<OperationId, GeneralOcrSelectionBusy> {
        let _control = self.0.general_ocr_control.lock().unwrap();
        let id = {
            let mut owner = self.0.general_ocr_events.lock().unwrap();
            if let Some(operation_id) = owner.retired_id.or_else(|| owner.retained()) {
                return Err(GeneralOcrSelectionBusy { operation_id });
            }
            let id = self.allocate();
            owner.retired_id = owner.current_id.take();
            owner.current_id = Some(id);
            owner.admission = admission;
            id
        };
        Ok(self.send_with_recovery_serialized(
            id,
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::GeneralOcrCapture,
                virtual_desktop,
            },
        ))
    }

    /// Starts the recorder's bounded selector route. Its identity remains
    /// owned until the UI consumes the single terminal event after native
    /// overlay cleanup, even when the macro editor polls first.
    pub(crate) fn begin_recording_region_rectangle_pick(
        &self,
        virtual_desktop: ScreenRect,
    ) -> Result<OperationId, RecordingRegionSelectionBusy> {
        let _dispatch = self.0.selector_dispatch_control.lock().unwrap();
        self.begin_recording_region_serialized(virtual_desktop)
    }

    fn begin_recording_region_serialized(
        &self,
        virtual_desktop: ScreenRect,
    ) -> Result<OperationId, RecordingRegionSelectionBusy> {
        let _control = self.0.recording_region_control.lock().unwrap();
        let id = {
            let mut owner = self.0.recording_region_events.lock().unwrap();
            if owner.operation_id.is_some() {
                return Err(RecordingRegionSelectionBusy);
            }
            let id = self.allocate();
            owner.operation_id = Some(id);
            id
        };
        Ok(self.send_with_recovery_serialized(
            id,
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::RecordingRegion,
                virtual_desktop,
            },
        ))
    }

    pub(crate) fn cancel_recording_region_operation(&self, expected: OperationId) {
        let _control = self.0.recording_region_control.lock().unwrap();
        if self
            .0
            .recording_region_events
            .lock()
            .unwrap()
            .owns(expected)
        {
            self.cancel_operation(expected);
        }
    }

    pub(crate) fn poll_recording_region_rectangle_event(
        &self,
        expected: OperationId,
    ) -> Option<VisualOverlayEvent> {
        let _control = self.0.recording_region_control.lock().unwrap();
        self.receive_into_editor();
        let service_stopped = self.0.service.lock().is_ok_and(|state| {
            state
                .service
                .as_ref()
                .is_none_or(|service| service.is_finished())
        });
        if service_stopped {
            // A finished worker may have sent its terminal after the first
            // nonblocking drain. Give that real event one final chance before
            // settling the exact owner as unavailable.
            self.receive_into_editor();
        }
        let mut owner = self.0.recording_region_events.lock().unwrap();
        if !owner.owns(expected) {
            return None;
        }
        let position = owner
            .events
            .iter()
            .position(|event| event_operation_id(event) == expected);
        let event = position
            .and_then(|index| owner.events.remove(index))
            .or_else(|| {
                service_stopped.then(|| VisualOverlayEvent::Error {
                    operation_id: expected,
                    error: VisualOverlayError {
                        kind: OverlayErrorKind::Platform,
                        message: "visual overlay worker stopped before completing recording region selection".into(),
                    },
                })
            });
        if event.is_some() {
            owner.retire(expected);
            drop(owner);
            let _ =
                self.0
                    .active_id
                    .compare_exchange(expected, 0, Ordering::AcqRel, Ordering::Acquire);
            self.sync_exclusive_owner();
        }
        event
    }
    pub fn begin_point_pick(
        &self,
        request: super::visual_overlay::VisualPointRequest,
    ) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::PickPoint {
                operation_id: id,
                request,
            },
        )
    }
    pub fn preview_rectangle(&self, rect: ScreenRect) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::PreviewRectangle {
                operation_id: id,
                rect,
            },
        )
    }
    pub fn highlight_monitor(&self, monitor: crate::mkmacro::MonitorDescriptor) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::HighlightMonitor {
                operation_id: id,
                monitor,
            },
        )
    }
    pub fn identify_monitors(
        &self,
        monitors: Vec<crate::mkmacro::MonitorDescriptor>,
    ) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::IdentifyMonitors {
                operation_id: id,
                monitors,
            },
        )
    }
    pub fn preview_desktop(&self, monitors: Vec<crate::mkmacro::MonitorDescriptor>) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::PreviewDesktop {
                operation_id: id,
                monitors,
            },
        )
    }
    pub fn highlight_window(
        &self,
        rect: ScreenRect,
        area_kind: super::visual_overlay::WindowAreaKind,
    ) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::HighlightWindow {
                operation_id: id,
                rect,
                area_kind,
            },
        )
    }
    pub fn preview_ocr_debug(
        &self,
        plan: super::visual_overlay::OcrDebugOverlayPlan,
    ) -> OperationId {
        let id = self.allocate();
        self.send_with_recovery(
            id,
            VisualOverlayCommand::PreviewOcrDebug {
                operation_id: id,
                plan,
            },
        )
    }
    pub fn operation_id(&self) -> Option<OperationId> {
        match self.0.active_id.load(Ordering::Acquire) {
            0 => None,
            id => Some(id),
        }
    }

    /// True while any visual selector is active or its purpose-specific owner
    /// is still waiting to consume terminal cleanup acknowledgement.
    pub(crate) fn has_pending_selector(&self) -> bool {
        if self.0.active_id.load(Ordering::Acquire) != 0
            || self.0.pinboard_selection_id.load(Ordering::Acquire) != 0
            || self.0.screen_draw_id.load(Ordering::Acquire) != 0
        {
            return true;
        }
        if self
            .0
            .recording_region_events
            .lock()
            .is_ok_and(|owner| owner.operation_id.is_some())
        {
            return true;
        }
        self.0
            .general_ocr_events
            .lock()
            .is_ok_and(|owner| owner.current_id.is_some() || owner.retired_id.is_some())
    }
    pub fn cancel_operation(&self, expected_operation_id: OperationId) {
        if self
            .0
            .active_id
            .compare_exchange(
                expected_operation_id,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            if let Some(service) = self.0.service.lock().unwrap().service.as_ref() {
                let _ = service.commands.send(VisualOverlayCommand::Cancel {
                    expected_operation_id: Some(expected_operation_id),
                });
            }
            self.sync_exclusive_owner();
        }
    }
    pub fn cancel_screen_draw_operation(&self, expected_operation_id: OperationId) {
        {
            // Match route_event's lock order so a terminal cannot arrive between
            // checking the queue and registering the pending cancellation.
            let mut discarded = self.0.discarded_screen_draw_ids.lock().unwrap();
            let mut events = self.0.screen_draw_events.lock().unwrap();
            if self.0.screen_draw_id.load(Ordering::Acquire) != expected_operation_id {
                return;
            }
            let before = events.len();
            events.retain(|event| event_operation_id(event) != expected_operation_id);
            if events.len() == before {
                discarded.insert(expected_operation_id);
            } else {
                discarded.remove(&expected_operation_id);
                let _ = self.0.screen_draw_id.compare_exchange(
                    expected_operation_id,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
        }
        self.cancel_operation(expected_operation_id);
    }

    /// Cancels only an identity currently owned by the general OCR selector.
    /// The owner slot remains until `poll_general_ocr_rectangle_event` consumes
    /// the native terminal acknowledgement emitted after overlay cleanup.
    pub(crate) fn cancel_general_ocr_operation(&self, expected_operation_id: OperationId) {
        let _control = self.0.general_ocr_control.lock().unwrap();
        if self
            .0
            .general_ocr_events
            .lock()
            .unwrap()
            .owns(expected_operation_id)
        {
            self.cancel_operation(expected_operation_id);
        }
    }
    /// Cancels the operation which is current at the instant this method is called.
    /// Prefer [`Self::cancel_operation`] when an owner has retained its operation id.
    pub fn cancel(&self) {
        if let Some(id) = self.operation_id() {
            self.cancel_operation(id);
        }
    }
    fn receive_into_editor(&self) {
        let mut incoming = vec![];
        if let Some(service) = self.0.service.lock().unwrap().service.as_ref() {
            incoming.extend(service.events.try_iter());
        }
        #[cfg(test)]
        incoming.extend(std::mem::take(
            &mut *self.0.pending_native_events_for_test.lock().unwrap(),
        ));
        for event in &incoming {
            let id = match event {
                VisualOverlayEvent::PointConfirmed { operation_id, .. }
                | VisualOverlayEvent::RectangleConfirmed { operation_id, .. }
                | VisualOverlayEvent::Cancelled { operation_id }
                | VisualOverlayEvent::Expired { operation_id }
                | VisualOverlayEvent::Error { operation_id, .. } => *operation_id,
            };
            let _ = self
                .0
                .active_id
                .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
        }
        self.sync_exclusive_owner();
        for event in incoming {
            self.route_event(event);
        }
    }

    fn route_event(&self, event: VisualOverlayEvent) {
        let id = event_operation_id(&event);
        {
            let mut owner = self.0.pinboard_selection.lock().unwrap();
            if let Some(slot) = owner.slot.as_mut().filter(|slot| slot.operation_id == id) {
                // Every event is terminal for a rectangle selection. Keep at
                // most one event and quarantine duplicates until the capture
                // owner releases its reservation after cleanup.
                if !slot.terminal_seen && slot.event.is_none() {
                    slot.event = Some(event);
                }
                return;
            }
            if owner.retired_ids.contains(&id) {
                return;
            }
        }
        {
            let mut owner = self.0.recording_region_events.lock().unwrap();
            if owner.owns(id) {
                if !owner
                    .events
                    .iter()
                    .any(|queued| event_operation_id(queued) == id)
                {
                    owner.events.push_back(event);
                }
                return;
            }
            if owner.retired_ids.contains(&id) {
                return;
            }
        }
        {
            let mut owner = self.0.general_ocr_events.lock().unwrap();
            if owner.owns(id) {
                // Each OCR rectangle operation has one terminal event. Ignore
                // duplicates so the purpose-specific queue stays bounded.
                if !owner
                    .events
                    .iter()
                    .any(|queued| event_operation_id(queued) == id)
                {
                    owner.events.push_back(event);
                }
                return;
            }
        }
        // Confirmation carries its purpose, allowing abandoned owned confirms
        // to be quarantined even after their identity has been consumed.
        if matches!(
            event,
            VisualOverlayEvent::RectangleConfirmed {
                purpose: RectanglePurpose::GeneralOcrCapture | RectanglePurpose::RecordingRegion,
                ..
            }
        ) {
            return;
        }

        let mut discarded = self.0.discarded_screen_draw_ids.lock().unwrap();
        if discarded.remove(&id) {
            let _ =
                self.0
                    .screen_draw_id
                    .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
        } else if self.0.screen_draw_id.load(Ordering::Acquire) == id {
            self.0.screen_draw_events.lock().unwrap().push_back(event);
        } else {
            drop(discarded);
            let retired_floor = self
                .0
                .pinboard_selection
                .lock()
                .unwrap()
                .retired_operation_floor;
            if id <= retired_floor {
                return;
            }
            self.0.editor_events.lock().unwrap().push_back(event);
        }
    }
    /// Drains events already produced by the native worker; it never advances native input.
    pub fn poll(&self) -> Vec<VisualOverlayEvent> {
        self.receive_into_editor();
        self.0.editor_events.lock().unwrap().drain(..).collect()
    }
    pub fn poll_rectangle_event(&self, expected: OperationId) -> Option<VisualOverlayEvent> {
        self.poll_rectangle(expected)
    }

    pub(crate) fn poll_general_ocr_rectangle_event(
        &self,
        expected: OperationId,
    ) -> Option<VisualOverlayEvent> {
        let _control = self.0.general_ocr_control.lock().unwrap();
        self.receive_into_editor();
        let mut owner = self.0.general_ocr_events.lock().unwrap();
        if !owner.owns(expected) {
            return None;
        }
        let position = owner
            .events
            .iter()
            .position(|event| event_operation_id(event) == expected);
        let event = position.and_then(|index| owner.events.remove(index));
        if event.is_some() {
            owner.retire(expected);
            drop(owner);
            let _ =
                self.0
                    .active_id
                    .compare_exchange(expected, 0, Ordering::AcqRel, Ordering::Acquire);
            self.sync_exclusive_owner();
        }
        event
    }

    fn poll_rectangle(&self, expected: OperationId) -> Option<VisualOverlayEvent> {
        self.receive_into_editor();
        let is_screen_draw = self.0.screen_draw_id.load(Ordering::Acquire) == expected;
        let mut queue = if is_screen_draw {
            self.0.screen_draw_events.lock().unwrap()
        } else {
            self.0.editor_events.lock().unwrap()
        };
        let position = queue.iter().position(|event| {
            matches!(event,
            VisualOverlayEvent::RectangleConfirmed { operation_id, .. }
            | VisualOverlayEvent::Cancelled { operation_id }
            | VisualOverlayEvent::Expired { operation_id }
            | VisualOverlayEvent::Error { operation_id, .. } if *operation_id==expected)
        });
        let event = position.and_then(|index| queue.remove(index));
        if event.is_some() {
            let _ =
                self.0
                    .active_id
                    .compare_exchange(expected, 0, Ordering::AcqRel, Ordering::Acquire);
            if is_screen_draw {
                let _ = self.0.screen_draw_id.compare_exchange(
                    expected,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
        }
        event
    }
}

fn event_operation_id(event: &VisualOverlayEvent) -> OperationId {
    match event {
        VisualOverlayEvent::PointConfirmed { operation_id, .. }
        | VisualOverlayEvent::RectangleConfirmed { operation_id, .. }
        | VisualOverlayEvent::Cancelled { operation_id }
        | VisualOverlayEvent::Expired { operation_id }
        | VisualOverlayEvent::Error { operation_id, .. } => *operation_id,
    }
}

#[cfg(test)]
pub(crate) struct TestOverlayServiceFixture {
    pub controller: SharedVisualOverlayController,
    pub observer: Arc<super::visual_overlay::ServiceTestObserver>,
}
impl Drop for SharedOverlayClient {
    fn drop(&mut self) {
        let state = self.service.get_mut().unwrap();
        state.terminal_shutdown = true;
        if let Some(mut service) = state.service.take() {
            service.shutdown_and_join();
        }
    }
}

pub struct VisualOverlayRectangleAdapter {
    overlay: SharedVisualOverlayController,
    backend: Arc<dyn ScreenCaptureBackend>,
    operation_id: Option<OperationId>,
}
impl VisualOverlayRectangleAdapter {
    pub fn new(
        overlay: SharedVisualOverlayController,
        backend: Arc<dyn ScreenCaptureBackend>,
    ) -> Self {
        Self {
            overlay,
            backend,
            operation_id: None,
        }
    }
}
impl RectangleOverlay for VisualOverlayRectangleAdapter {
    fn begin(&mut self, purpose: RectanglePurpose) -> Result<OperationId, String> {
        let desktop = self.backend.virtual_desktop().map_err(|e| e.to_string())?;
        let id = self.overlay.begin_rectangle_pick(purpose, desktop);
        self.operation_id = Some(id);
        Ok(id)
    }
    fn poll(&mut self) -> SelectionEvent {
        let Some(expected) = self.operation_id else {
            return SelectionEvent::Pending;
        };
        if let Some(event) = self.overlay.poll_rectangle(expected) {
            match event {
                VisualOverlayEvent::RectangleConfirmed {
                    operation_id, rect, ..
                } if operation_id == expected => SelectionEvent::Confirmed { operation_id, rect },
                VisualOverlayEvent::Cancelled { operation_id } if operation_id == expected => {
                    SelectionEvent::Cancelled { operation_id }
                }
                VisualOverlayEvent::Error {
                    operation_id,
                    error,
                } if operation_id == expected => SelectionEvent::Failed {
                    operation_id,
                    message: error.to_string(),
                },
                VisualOverlayEvent::Expired { operation_id } if operation_id == expected => {
                    SelectionEvent::Failed {
                        operation_id,
                        message: "interactive rectangle picker expired unexpectedly".into(),
                    }
                }
                _ => SelectionEvent::Pending,
            }
        } else {
            SelectionEvent::Pending
        }
    }
    fn cancel(&mut self, expected_operation_id: OperationId) {
        if self.operation_id == Some(expected_operation_id) {
            self.operation_id = None;
            self.overlay.cancel_operation(expected_operation_id);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionEvent {
    Pending,
    Confirmed {
        operation_id: OperationId,
        rect: ScreenRect,
    },
    Cancelled {
        operation_id: OperationId,
    },
    Failed {
        operation_id: OperationId,
        message: String,
    },
}
pub trait RectangleOverlay: Send {
    fn begin(&mut self, purpose: RectanglePurpose) -> Result<OperationId, String>;
    /// Performs a nonblocking drain of semantic events already produced by the worker.
    /// It must not poll or otherwise advance native input.
    fn poll(&mut self) -> SelectionEvent;
    fn cancel(&mut self, expected_operation_id: OperationId);
}
pub trait CaptureAdapter: Send {
    fn capture_rect(&mut self, rect: ScreenRect) -> Result<RgbaImage, String>;
}
/// Combines filename validation/collision handling and PNG persistence into a
/// transactional boundary. It returns a reference only after the PNG is fully
/// written.
pub trait AssetStoreAdapter: Send {
    fn write_captured_image(
        &mut self,
        image: &RgbaImage,
        filename: MkImageRef,
        choice: ImageImportChoice,
    ) -> Result<ImageImportResult, String>;
}

/// Production capture adapter; importantly this calls the backend's rectangle
/// primitive rather than taking a full-desktop screenshot and cropping it.
pub struct ScreenCaptureAdapter(pub Arc<dyn ScreenCaptureBackend>);
impl CaptureAdapter for ScreenCaptureAdapter {
    fn capture_rect(&mut self, rect: ScreenRect) -> Result<RgbaImage, String> {
        self.0
            .capture_rect(rect, &|| false)
            .map_err(|e| e.to_string())
    }
}
pub struct MkMacroAssetStoreAdapter(pub Arc<MkMacroStore>);
impl AssetStoreAdapter for MkMacroAssetStoreAdapter {
    fn write_captured_image(
        &mut self,
        image: &RgbaImage,
        filename: MkImageRef,
        choice: ImageImportChoice,
    ) -> Result<ImageImportResult, String> {
        ImageAssetAuthoringService::new(&self.0)
            .stage_rgba(image, filename, choice)
            .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraftToken {
    pub macro_id: u64,
    pub draft_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowOutcome {
    Region {
        token: DraftToken,
        rect: ScreenRect,
    },
    Asset {
        token: DraftToken,
        image: MkImageRef,
    },
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowState {
    Idle,
    Selecting {
        operation_id: OperationId,
        purpose: RectanglePurpose,
    },
    Capturing {
        rect: ScreenRect,
    },
    Naming {
        rect: ScreenRect,
        image: RgbaImage,
        suggested_filename: String,
    },
}

pub struct VisualCaptureWorkflow {
    state: WorkflowState,
    token: Option<DraftToken>,
    overlay: Box<dyn RectangleOverlay>,
    capture: Box<dyn CaptureAdapter>,
    assets: Box<dyn AssetStoreAdapter>,
    completed: Option<WorkflowOutcome>,
}

impl VisualCaptureWorkflow {
    pub fn new(
        overlay: Box<dyn RectangleOverlay>,
        capture: Box<dyn CaptureAdapter>,
        assets: Box<dyn AssetStoreAdapter>,
    ) -> Self {
        Self {
            state: WorkflowState::Idle,
            token: None,
            overlay,
            capture,
            assets,
            completed: None,
        }
    }
    pub fn state(&self) -> &WorkflowState {
        &self.state
    }
    pub fn active(&self) -> bool {
        !matches!(self.state, WorkflowState::Idle)
    }
    pub fn begin(
        &mut self,
        token: DraftToken,
        purpose: RectanglePurpose,
    ) -> Result<(), &'static str> {
        if self.active() {
            return Err("a visual authoring operation is already active");
        }
        self.completed = None;
        match self.overlay.begin(purpose) {
            Ok(operation_id) => {
                self.token = Some(token);
                self.state = WorkflowState::Selecting {
                    operation_id,
                    purpose,
                };
                Ok(())
            }
            Err(error) => {
                self.complete(WorkflowOutcome::Failed(error));
                Ok(())
            }
        }
    }
    pub fn tick(&mut self) {
        match self.state.clone() {
            WorkflowState::Idle => {}
            WorkflowState::Selecting {
                operation_id,
                purpose,
            } => match self.overlay.poll() {
                SelectionEvent::Pending => {}
                SelectionEvent::Cancelled { operation_id: id } if id == operation_id => {
                    self.complete(WorkflowOutcome::Cancelled)
                }
                SelectionEvent::Failed {
                    operation_id: id,
                    message,
                } if id == operation_id => self.complete(WorkflowOutcome::Failed(message)),
                SelectionEvent::Confirmed {
                    operation_id: id,
                    rect,
                } if id == operation_id => {
                    if rect.is_empty() {
                        self.complete(WorkflowOutcome::Failed("selection must be nonempty".into()));
                    } else if purpose == RectanglePurpose::SearchRegion {
                        self.complete(WorkflowOutcome::Region {
                            token: self.token.unwrap(),
                            rect,
                        });
                    } else {
                        self.state = WorkflowState::Capturing { rect };
                    }
                }
                _ => {}
            },
            WorkflowState::Capturing { rect } => match self.capture.capture_rect(rect) {
                Ok(image) => {
                    self.state = WorkflowState::Naming {
                        rect,
                        image,
                        suggested_filename: "reference.png".into(),
                    }
                }
                Err(error) => self.complete(WorkflowOutcome::Failed(error)),
            },
            WorkflowState::Naming { .. } => {}
        }
    }

    pub fn pending_image(&self) -> Option<&RgbaImage> {
        match &self.state {
            WorkflowState::Naming { image, .. } => Some(image),
            _ => None,
        }
    }

    pub fn suggested_filename(&self) -> Option<&str> {
        match &self.state {
            WorkflowState::Naming {
                suggested_filename, ..
            } => Some(suggested_filename),
            _ => None,
        }
    }

    pub fn confirm_filename(
        &mut self,
        filename: MkImageRef,
        choice: ImageImportChoice,
    ) -> Result<ImageImportResult, String> {
        let WorkflowState::Naming { image, .. } = &self.state else {
            return Err("no captured image is awaiting a filename".into());
        };
        let result = self.assets.write_captured_image(image, filename, choice)?;
        match &result {
            ImageImportResult::Imported(image) => {
                self.complete(WorkflowOutcome::Asset {
                    token: self.token.unwrap(),
                    image: image.clone(),
                });
            }
            ImageImportResult::Cancelled => self.complete(WorkflowOutcome::Cancelled),
            ImageImportResult::Collision { .. } => {}
        }
        Ok(result)
    }
    fn complete_with_cleanup(&mut self, outcome: WorkflowOutcome) {
        if let WorkflowState::Selecting { operation_id, .. } = self.state {
            self.overlay.cancel(operation_id);
        }
        self.complete(outcome);
    }
    fn complete(&mut self, outcome: WorkflowOutcome) {
        self.state = WorkflowState::Idle;
        self.token = None;
        self.completed = Some(outcome);
    }
    pub fn cancel(&mut self) {
        if self.active() {
            self.complete_with_cleanup(WorkflowOutcome::Cancelled);
        }
    }
    pub fn take_completed(&mut self) -> Option<WorkflowOutcome> {
        self.completed.take()
    }
}
impl Drop for VisualCaptureWorkflow {
    fn drop(&mut self) {
        if let WorkflowState::Selecting { operation_id, .. } = self.state {
            self.overlay.cancel(operation_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_preview_is_validated_passive_and_temporary() {
        let rect = ScreenRect::new(-20, 10, 12, 15);
        assert!(matches!(recording_region_preview_command(rect),
            Ok(VisualOverlayCommand::RecordingRectangle { operation_id: 1, rect: actual, persistent: false }) if actual == rect));
        assert!(recording_region_preview_command(ScreenRect::new(0, 0, 0, 10)).is_err());
    }
    use image::{Rgba, RgbaImage};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    struct Desktop;
    impl ScreenCaptureBackend for Desktop {
        fn virtual_desktop(&self) -> crate::mkmacro::ExecResult<ScreenRect> {
            Ok(ScreenRect::new(-10, -10, 100, 100))
        }
        fn region_bounds(
            &self,
            _: &crate::mkmacro::SearchRegion,
        ) -> crate::mkmacro::ExecResult<ScreenRect> {
            self.virtual_desktop()
        }
        fn capture_rect(
            &self,
            rect: ScreenRect,
            _: &dyn Fn() -> bool,
        ) -> crate::mkmacro::ExecResult<RgbaImage> {
            Ok(RgbaImage::new(rect.width, rect.height))
        }
    }

    #[test]
    fn cloned_clients_cancel_operations_without_terminating_the_shared_service() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let dialog = fixture.controller.clone();
        let editor = dialog.clone();
        let mut adapter = VisualOverlayRectangleAdapter::new(dialog.clone(), Arc::new(Desktop));

        let first = editor.preview_rectangle(ScreenRect::new(1, 2, 3, 4));
        editor.cancel_operation(first);
        fixture.observer.wait_for_commands(2);
        let second = adapter.begin(RectanglePurpose::SearchRegion).unwrap();
        fixture.observer.wait_for_commands(3);
        assert_ne!(first, second);
        assert_eq!(fixture.observer.starts.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.observer.worker_ids.lock().unwrap().len(), 1);
        assert!(
            matches!(fixture.observer.commands.lock().unwrap()[1], VisualOverlayCommand::Cancel { expected_operation_id: Some(id) } if id == first)
        );
        assert!(
            matches!(fixture.observer.commands.lock().unwrap()[2], VisualOverlayCommand::BeginRectanglePick { operation_id, .. } if operation_id == second)
        );
        assert!(!dialog.poll().iter().any(|event| matches!(event, VisualOverlayEvent::Error { error, .. } if error.message.contains("shut down"))));

        drop(editor);
        drop(adapter);
        let third = dialog.preview_rectangle(ScreenRect::new(5, 6, 7, 8));
        fixture.observer.wait_for_commands(5);
        assert!(
            matches!(fixture.observer.commands.lock().unwrap()[3], VisualOverlayCommand::Cancel { expected_operation_id: Some(id) } if id == second)
        );
        assert!(
            matches!(fixture.observer.commands.lock().unwrap()[4], VisualOverlayCommand::PreviewRectangle { operation_id, .. } if operation_id == third)
        );
        assert_eq!(fixture.observer.joins.load(Ordering::SeqCst), 0);
        drop(dialog);
        drop(fixture.controller);
        assert_eq!(fixture.observer.shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.observer.joins.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn crop_screenshot_uses_shared_controller_and_preserves_signed_rectangles() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let signed = ScreenRect::new(-1_920, -240, 1_280, 1_024);
        let operation_id = fixture
            .controller
            .begin_rectangle_pick(RectanglePurpose::CropScreenshot, signed);
        fixture.observer.wait_for_commands(1);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[0],
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::CropScreenshot,
                virtual_desktop,
            } if id == operation_id && virtual_desktop == signed
        ));

        fixture
            .controller
            .inject_editor_event_for_test(VisualOverlayEvent::RectangleConfirmed {
                operation_id,
                purpose: RectanglePurpose::CropScreenshot,
                rect: signed,
            });
        assert_eq!(
            fixture.controller.poll_rectangle_event(operation_id),
            Some(VisualOverlayEvent::RectangleConfirmed {
                operation_id,
                purpose: RectanglePurpose::CropScreenshot,
                rect: signed,
            })
        );
        assert_eq!(fixture.controller.operation_id(), None);
    }

    #[test]
    fn screen_draw_cancel_after_terminal_routing_releases_selector_for_next_request() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let owner = RegionAuthoringOverlay(fixture.controller.clone());
        let selector = owner.screen_draw_client();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let id = selector.begin(desktop).unwrap();
        fixture.controller.inject_native_event_for_test(
            VisualOverlayEvent::RectangleConfirmed {
                operation_id: id,
                purpose: RectanglePurpose::ScreenDrawExport,
                rect: desktop,
            },
        );
        assert!(owner.has_pending_selector());
        selector.cancel(id);
        assert!(!fixture.controller.screen_draw_discard_pending_for_test(id));
        assert!(fixture.controller.0.screen_draw_events.lock().unwrap().is_empty());
        assert!(!owner.has_pending_selector());
        let replacement = selector.begin(desktop).unwrap();
        assert_ne!(replacement, id);
        selector.cancel(id);
        assert_eq!(selector.operation_id(), Some(replacement));
        selector.cancel(replacement);
    }

    #[test]
    fn screen_draw_rectangle_events_are_not_drained_by_macro_editor_polling() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let selector = RegionAuthoringOverlay(fixture.controller.clone()).screen_draw_client();
        let operation_id = selector.begin(desktop).unwrap();
        assert!(selector.begin(desktop).is_err());
        assert_eq!(selector.operation_id(), Some(operation_id));
        fixture.observer.wait_for_commands(1);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[0],
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::ScreenDrawExport,
                virtual_desktop,
            } if id == operation_id && virtual_desktop == desktop
        ));
        fixture.observer.confirm_rectangle(
            operation_id,
            crate::mkmacro::MkPoint { x: -1800, y: -100 },
            crate::mkmacro::MkPoint { x: 300, y: 700 },
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(
                fixture.controller.poll().is_empty(),
                "macro editor polling must not steal Screen Draw events"
            );
            if fixture.controller.operation_id().is_none() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            selector.poll(operation_id),
            Some(VisualOverlayEvent::RectangleConfirmed {
                operation_id,
                purpose: RectanglePurpose::ScreenDrawExport,
                rect: ScreenRect::new(-1800, -100, 2100, 800),
            })
        );
    }

    fn wait_for_general_ocr_event(
        controller: &SharedVisualOverlayController,
        operation_id: OperationId,
    ) -> VisualOverlayEvent {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(
                controller.poll().is_empty(),
                "macro editor polling must not steal general OCR events"
            );
            if let Some(event) = controller.poll_general_ocr_rectangle_event(operation_id) {
                return event;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn recording_rectangle_terminal_stays_owned_when_editor_polls_first() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let operation_id = fixture
            .controller
            .begin_recording_region_rectangle_pick(desktop)
            .unwrap();
        fixture.observer.wait_for_commands(1);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[0],
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::RecordingRegion,
                virtual_desktop,
            } if id == operation_id && virtual_desktop == desktop
        ));

        fixture.observer.confirm_rectangle(
            operation_id,
            crate::mkmacro::MkPoint { x: -1800, y: -100 },
            crate::mkmacro::MkPoint { x: 300, y: 700 },
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(fixture.controller.poll().is_empty());
            assert!(
                fixture
                    .controller
                    .begin_recording_region_rectangle_pick(desktop)
                    .is_err()
            );
            if let Some(event) = fixture
                .controller
                .poll_recording_region_rectangle_event(operation_id)
            {
                assert_eq!(
                    event,
                    VisualOverlayEvent::RectangleConfirmed {
                        operation_id,
                        purpose: RectanglePurpose::RecordingRegion,
                        rect: ScreenRect::new(-1800, -100, 2100, 800),
                    }
                );
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            fixture
                .controller
                .poll_recording_region_rectangle_event(operation_id),
            None
        );
        assert!(fixture.controller.poll().is_empty());

        let abandoned = fixture
            .controller
            .begin_recording_region_rectangle_pick(desktop)
            .unwrap();
        fixture.observer.wait_for_commands(2);
        fixture.controller.terminal_shutdown_for_test();
        assert!(
            fixture
                .controller
                .poll_recording_region_rectangle_event(abandoned)
                .is_some_and(|event| event_operation_id(&event) == abandoned)
        );
        assert!(!fixture.controller.has_pending_selector());
    }

    #[test]
    fn recorder_cancel_drains_before_replacement_and_old_operation_cannot_cancel_it() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let overlay = RegionAuthoringOverlay(fixture.controller.clone());
        let desktop = ScreenRect::new(-1920, 0, 3840, 1080);
        let first = overlay.begin_recording_selection(desktop).unwrap();
        fixture.observer.wait_for_commands(1);
        first.cancel();
        assert!(overlay.begin_recording_selection(desktop).is_err());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if first.poll().is_some() { break; }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        let second = overlay.begin_recording_selection(desktop).unwrap();
        drop(first);
        assert!(overlay.begin_recording_selection(desktop).is_err());
        second.cancel();
        loop {
            if second.poll().is_some() { break; }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    fn wait_for_retained_ocr(
        operation: &GeneralOcrOperation,
    ) -> Result<Option<ScreenRect>, String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(operation.overlay.poll().is_empty());
            if let Some(result) = operation.poll() {
                return result;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn retained_ocr_owns_the_selector_through_cancel_and_exact_terminal_delivery() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let overlay = RegionAuthoringOverlay(fixture.controller.clone());
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let first = overlay.begin_ocr_selection(desktop).unwrap();
        fixture.observer.wait_for_commands(1);
        assert!(overlay.has_pending_selector());
        assert!(overlay.begin_ocr_selection(desktop).is_err());
        assert!(
            fixture
                .controller
                .begin_general_ocr_rectangle_pick(desktop)
                .is_err()
        );
        first.cancel();
        fixture.observer.wait_for_commands(2);
        assert!(overlay.has_pending_selector());
        assert!(overlay.begin_ocr_selection(desktop).is_err());
        let preview = overlay.preview(desktop);
        assert!(matches!(preview.poll_selection(), Some(Err(_))));
        assert_eq!(wait_for_retained_ocr(&first), Ok(None));
        assert!(!overlay.has_pending_selector());

        let current = overlay.begin_ocr_selection(desktop).unwrap();
        fixture.observer.wait_for_commands(3);
        first.cancel();
        assert_eq!(first.poll(), None);
        assert_eq!(fixture.controller.operation_id(), Some(current.id()));
        fixture.observer.confirm_rectangle(
            current.id(),
            crate::mkmacro::MkPoint { x: -1800, y: -100 },
            crate::mkmacro::MkPoint { x: 300, y: 700 },
        );
        assert_eq!(
            wait_for_retained_ocr(&current),
            Ok(Some(ScreenRect::new(-1800, -100, 2100, 800)))
        );
        assert_eq!(current.poll(), None);
        assert!(!overlay.has_pending_selector());
    }

    #[test]
    fn retained_ocr_rejects_existing_selector_and_owns_synchronous_start_errors() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let overlay = RegionAuthoringOverlay(fixture.controller.clone());
        let editing = fixture
            .controller
            .begin_rectangle_pick(RectanglePurpose::SearchRegion, desktop);
        fixture.observer.wait_for_commands(1);
        assert!(overlay.begin_ocr_selection(desktop).is_err());
        assert_eq!(fixture.controller.operation_id(), Some(editing));
        fixture.controller.cancel_operation(editing);

        let unavailable =
            RegionAuthoringOverlay(SharedVisualOverlayController::new_with_controller_factory(
                || Err(std::io::Error::other("OCR fixture unavailable")),
            ));
        let failed = unavailable.begin_ocr_selection(desktop).unwrap();
        assert!(unavailable.has_pending_selector());
        assert!(
            wait_for_retained_ocr(&failed)
                .unwrap_err()
                .contains("OCR fixture unavailable")
        );
        assert!(!unavailable.has_pending_selector());
    }

    #[test]
    fn general_ocr_rectangle_isolated_from_editor_poll_and_preserves_signed_geometry() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let operation_id = fixture
            .controller
            .begin_general_ocr_rectangle_pick(desktop)
            .unwrap();
        fixture.observer.wait_for_commands(1);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[0],
            VisualOverlayCommand::BeginRectanglePick {
                operation_id: id,
                purpose: RectanglePurpose::GeneralOcrCapture,
                virtual_desktop,
            } if id == operation_id && virtual_desktop == desktop
        ));

        fixture.observer.confirm_rectangle(
            operation_id,
            crate::mkmacro::MkPoint { x: -1800, y: -100 },
            crate::mkmacro::MkPoint { x: 300, y: 700 },
        );
        assert_eq!(
            wait_for_general_ocr_event(&fixture.controller, operation_id),
            VisualOverlayEvent::RectangleConfirmed {
                operation_id,
                purpose: RectanglePurpose::GeneralOcrCapture,
                rect: ScreenRect::new(-1800, -100, 2100, 800),
            }
        );
        assert_eq!(fixture.controller.operation_id(), None);
    }

    #[test]
    fn general_ocr_cancel_keeps_owner_until_native_terminal_acknowledgement() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let operation_id = fixture
            .controller
            .begin_general_ocr_rectangle_pick(ScreenRect::new(-1920, -240, 3840, 1320))
            .unwrap();
        fixture.observer.wait_for_commands(1);
        fixture
            .controller
            .cancel_general_ocr_operation(operation_id);
        fixture.observer.wait_for_commands(2);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[1],
            VisualOverlayCommand::Cancel {
                expected_operation_id: Some(id)
            } if id == operation_id
        ));
        assert_eq!(
            wait_for_general_ocr_event(&fixture.controller, operation_id),
            VisualOverlayEvent::Cancelled { operation_id }
        );
        assert_eq!(fixture.controller.operation_id(), None);
    }

    #[test]
    fn general_ocr_replacement_routes_retired_ack_and_rejects_third_owner() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        let first = fixture
            .controller
            .begin_general_ocr_rectangle_pick(desktop)
            .unwrap();
        fixture.observer.wait_for_commands(1);
        let current = fixture
            .controller
            .begin_general_ocr_rectangle_pick(desktop)
            .unwrap();
        fixture.observer.wait_for_commands(3);
        assert_ne!(first, current);
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[1],
            VisualOverlayCommand::Cancel {
                expected_operation_id: Some(id)
            } if id == first
        ));
        assert!(matches!(
            fixture.observer.commands.lock().unwrap()[2],
            VisualOverlayCommand::BeginRectanglePick {
                operation_id,
                purpose: RectanglePurpose::GeneralOcrCapture,
                ..
            } if operation_id == current
        ));

        assert_eq!(
            fixture
                .controller
                .begin_general_ocr_rectangle_pick(desktop)
                .unwrap_err()
                .operation_id,
            first,
            "do not replace again while an older terminal event is unconsumed"
        );
        fixture.controller.cancel_general_ocr_operation(first);
        assert_eq!(
            fixture.controller.operation_id(),
            Some(current),
            "a stale cancellation must not cancel the replacement"
        );
        assert_eq!(
            wait_for_general_ocr_event(&fixture.controller, first),
            VisualOverlayEvent::Cancelled {
                operation_id: first
            }
        );

        fixture.observer.confirm_rectangle(
            current,
            crate::mkmacro::MkPoint { x: -300, y: -120 },
            crate::mkmacro::MkPoint { x: 120, y: 60 },
        );
        assert_eq!(
            wait_for_general_ocr_event(&fixture.controller, current),
            VisualOverlayEvent::RectangleConfirmed {
                operation_id: current,
                purpose: RectanglePurpose::GeneralOcrCapture,
                rect: ScreenRect::new(-300, -120, 420, 180),
            }
        );
    }

    #[test]
    fn synchronous_screen_draw_start_failure_uses_the_screen_draw_event_queue() {
        let controller = SharedVisualOverlayController::new_with_controller_factory(|| {
            Err(std::io::Error::other("fixture startup failure"))
        });
        let operation_id = controller.begin_rectangle_pick(
            RectanglePurpose::ScreenDrawExport,
            ScreenRect::new(-1920, -240, 3840, 1320),
        );
        assert!(controller.poll().is_empty());
        assert!(matches!(
            controller.poll_rectangle_event(operation_id),
            Some(VisualOverlayEvent::Error { operation_id: id, error })
                if id == operation_id && error.message.contains("fixture startup failure")
        ));
        assert_eq!(controller.operation_id(), None);
    }

    #[test]
    fn synchronous_general_ocr_start_failure_uses_the_ocr_event_queue() {
        let controller = SharedVisualOverlayController::new_with_controller_factory(|| {
            Err(std::io::Error::other("fixture OCR startup failure"))
        });
        let operation_id = controller
            .begin_general_ocr_rectangle_pick(ScreenRect::new(-1920, -240, 3840, 1320))
            .unwrap();
        assert!(controller.poll().is_empty());
        assert!(matches!(
            controller.poll_general_ocr_rectangle_event(operation_id),
            Some(VisualOverlayEvent::Error { operation_id: id, error })
                if id == operation_id && error.message.contains("fixture OCR startup failure")
        ));
        assert_eq!(controller.operation_id(), None);
    }
    #[test]
    fn one_service_orders_every_operation_type_and_replaces_each_predecessor_once() {
        use super::super::visual_overlay::WindowAreaKind;
        use crate::mkmacro::MonitorDescriptor;

        let fixture = SharedVisualOverlayController::test_fixture();
        let owner = fixture.controller.clone();
        let signed = ScreenRect::new(-1_920, -240, 1_280, 1_024);
        let monitor = MonitorDescriptor {
            index: 7,
            bounds: signed,
            primary: false,
        };
        let ids = [
            owner.begin_rectangle_pick(RectanglePurpose::ReferenceImageCapture, signed),
            owner.begin_rectangle_pick(RectanglePurpose::SearchRegion, signed),
            owner.preview_rectangle(signed),
            owner.highlight_monitor(monitor.clone()),
            owner.identify_monitors(vec![monitor.clone()]),
            owner.preview_desktop(vec![monitor.clone()]),
            owner.highlight_window(signed, WindowAreaKind::ClientArea),
        ];
        fixture.observer.wait_for_commands(13);

        let commands = fixture.observer.commands.lock().unwrap();
        for (index, id) in ids.iter().copied().enumerate().skip(1) {
            assert!(
                matches!(commands[index * 2 - 1], VisualOverlayCommand::Cancel { expected_operation_id: Some(old) } if old == ids[index - 1])
            );
            assert_eq!(commands.iter().filter(|command| matches!(command, VisualOverlayCommand::Cancel { expected_operation_id: Some(old) } if *old == ids[index - 1])).count(), 1);
            let command_id = match &commands[index * 2] {
                VisualOverlayCommand::BeginRectanglePick { operation_id, .. }
                | VisualOverlayCommand::PreviewRectangle { operation_id, .. }
                | VisualOverlayCommand::HighlightMonitor { operation_id, .. }
                | VisualOverlayCommand::IdentifyMonitors { operation_id, .. }
                | VisualOverlayCommand::PreviewDesktop { operation_id, .. }
                | VisualOverlayCommand::HighlightWindow { operation_id, .. } => *operation_id,
                other => panic!("unexpected operation command: {other:?}"),
            };
            assert_eq!(command_id, id);
        }
        assert!(
            matches!(commands[0], VisualOverlayCommand::BeginRectanglePick { operation_id, purpose: RectanglePurpose::ReferenceImageCapture, virtual_desktop } if operation_id == ids[0] && virtual_desktop == signed)
        );
        assert!(
            matches!(commands[2], VisualOverlayCommand::BeginRectanglePick { operation_id, purpose: RectanglePurpose::SearchRegion, virtual_desktop } if operation_id == ids[1] && virtual_desktop == signed)
        );
        assert!(
            matches!(&commands[8], VisualOverlayCommand::IdentifyMonitors { monitors, .. } if monitors == &vec![monitor.clone()])
        );
        assert!(
            matches!(&commands[10], VisualOverlayCommand::PreviewDesktop { monitors, .. } if monitors == &vec![monitor.clone()])
        );
        assert!(
            matches!(commands[12], VisualOverlayCommand::HighlightWindow { rect, area_kind: WindowAreaKind::ClientArea, .. } if rect == signed)
        );
        assert_eq!(
            ids.iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            ids.len()
        );
        assert_eq!(fixture.observer.starts.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.observer.shutdowns.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.observer.joins.load(Ordering::SeqCst), 0);
        drop(commands);
        drop(owner);
        assert_eq!(fixture.observer.shutdowns.load(Ordering::SeqCst), 0);
        drop(fixture.controller);
        assert_eq!(fixture.observer.shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.observer.joins.load(Ordering::SeqCst), 1);
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Call {
        Begin(RectanglePurpose),
        Poll,
        Cancel,
        Capture(ScreenRect),
        Write {
            filename: MkImageRef,
            choice: ImageImportChoice,
            dimensions: (u32, u32),
        },
    }
    #[derive(Default)]
    struct FakeState {
        calls: Vec<Call>,
        events: Vec<SelectionEvent>,
        begin_error: Option<String>,
        capture_error: Option<String>,
        write_error: Option<String>,
    }
    struct Overlay(Arc<Mutex<FakeState>>);
    impl RectangleOverlay for Overlay {
        fn begin(&mut self, purpose: RectanglePurpose) -> Result<OperationId, String> {
            let mut fake = self.0.lock().unwrap();
            fake.calls.push(Call::Begin(purpose));
            fake.begin_error.take().map_or(Ok(7), Err)
        }
        fn poll(&mut self) -> SelectionEvent {
            let mut fake = self.0.lock().unwrap();
            fake.calls.push(Call::Poll);
            if fake.events.is_empty() {
                SelectionEvent::Pending
            } else {
                fake.events.remove(0)
            }
        }
        fn cancel(&mut self, _expected_operation_id: OperationId) {
            self.0.lock().unwrap().calls.push(Call::Cancel);
        }
    }
    struct Capture(Arc<Mutex<FakeState>>);
    impl CaptureAdapter for Capture {
        fn capture_rect(&mut self, rect: ScreenRect) -> Result<RgbaImage, String> {
            let mut fake = self.0.lock().unwrap();
            fake.calls.push(Call::Capture(rect));
            if let Some(error) = fake.capture_error.take() {
                Err(error)
            } else {
                Ok(RgbaImage::from_pixel(
                    rect.width,
                    rect.height,
                    Rgba([1, 2, 3, 255]),
                ))
            }
        }
    }
    struct Store(Arc<Mutex<FakeState>>);
    impl AssetStoreAdapter for Store {
        fn write_captured_image(
            &mut self,
            image: &RgbaImage,
            filename: MkImageRef,
            choice: ImageImportChoice,
        ) -> Result<ImageImportResult, String> {
            let mut fake = self.0.lock().unwrap();
            fake.calls.push(Call::Write {
                filename: filename.clone(),
                choice,
                dimensions: image.dimensions(),
            });
            fake.write_error
                .take()
                .map_or(Ok(ImageImportResult::Imported(filename)), Err)
        }
    }
    fn fixture() -> (VisualCaptureWorkflow, Arc<Mutex<FakeState>>) {
        let fake = Arc::new(Mutex::new(FakeState::default()));
        (
            VisualCaptureWorkflow::new(
                Box::new(Overlay(fake.clone())),
                Box::new(Capture(fake.clone())),
                Box::new(Store(fake.clone())),
            ),
            fake,
        )
    }
    fn token() -> DraftToken {
        DraftToken {
            macro_id: 3,
            draft_generation: 9,
        }
    }
    fn queue(fake: &Arc<Mutex<FakeState>>, event: SelectionEvent) {
        fake.lock().unwrap().events.push(event);
    }
    fn confirm(fake: &Arc<Mutex<FakeState>>, operation_id: OperationId, rect: ScreenRect) {
        queue(fake, SelectionEvent::Confirmed { operation_id, rect });
    }
    fn data_calls(fake: &Arc<Mutex<FakeState>>) -> Vec<Call> {
        fake.lock()
            .unwrap()
            .calls
            .iter()
            .filter(|call| !matches!(call, Call::Poll | Call::Cancel))
            .cloned()
            .collect()
    }

    #[test]
    fn begin_is_immediate_and_pending_selection_has_no_downstream_effects() {
        let (mut workflow, fake) = fixture();
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        assert_eq!(
            fake.lock().unwrap().calls,
            [Call::Begin(RectanglePurpose::SearchRegion)]
        );
        workflow.tick();
        assert!(matches!(
            workflow.state(),
            WorkflowState::Selecting {
                operation_id: 7,
                purpose: RectanglePurpose::SearchRegion
            }
        ));
        assert_eq!(workflow.take_completed(), None);
        assert_eq!(
            data_calls(&fake),
            [Call::Begin(RectanglePurpose::SearchRegion)]
        );
    }

    #[test]
    fn only_the_exact_operation_id_can_complete_selection() {
        let (mut workflow, fake) = fixture();
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        confirm(&fake, 6, ScreenRect::new(1, 2, 3, 4));
        workflow.tick();
        assert!(workflow.active());
        assert_eq!(workflow.take_completed(), None);
        confirm(&fake, 7, ScreenRect::new(-20, -30, 30, 50));
        workflow.tick();
        assert_eq!(
            workflow.take_completed(),
            Some(WorkflowOutcome::Region {
                token: token(),
                rect: ScreenRect::new(-20, -30, 30, 50)
            })
        );
    }

    #[test]
    fn signed_normalized_search_region_completes_without_capture_or_write() {
        let (mut workflow, fake) = fixture();
        let normalized = ScreenRect::new(-1920, -900, 1820, 1050);
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        confirm(&fake, 7, normalized);
        workflow.tick();
        assert_eq!(
            workflow.take_completed(),
            Some(WorkflowOutcome::Region {
                token: token(),
                rect: normalized
            })
        );
        assert_eq!(
            data_calls(&fake),
            [Call::Begin(RectanglePurpose::SearchRegion)]
        );
    }

    #[test]
    fn reference_capture_keeps_pixels_pending_until_filename_confirmation() {
        let (mut workflow, fake) = fixture();
        let rect = ScreenRect::new(-13, 27, 6, 4);
        workflow
            .begin(token(), RectanglePurpose::ReferenceImageCapture)
            .unwrap();
        confirm(&fake, 7, rect);
        workflow.tick();
        assert_eq!(workflow.state(), &WorkflowState::Capturing { rect });
        assert!(
            !fake
                .lock()
                .unwrap()
                .calls
                .iter()
                .any(|call| matches!(call, Call::Cancel))
        );
        assert_eq!(
            data_calls(&fake),
            [Call::Begin(RectanglePurpose::ReferenceImageCapture)]
        );
        workflow.tick();
        assert!(matches!(workflow.state(), WorkflowState::Naming { .. }));
        assert_eq!(workflow.take_completed(), None);
        workflow
            .confirm_filename(
                MkImageRef::from_filename("captured.png"),
                ImageImportChoice::SaveAs(MkImageRef::from_filename("captured.png")),
            )
            .unwrap();
        assert_eq!(
            workflow.take_completed(),
            Some(WorkflowOutcome::Asset {
                token: token(),
                image: MkImageRef::from_filename("captured.png")
            })
        );
        assert_eq!(
            data_calls(&fake),
            [
                Call::Begin(RectanglePurpose::ReferenceImageCapture),
                Call::Capture(rect),
                Call::Write {
                    filename: MkImageRef::from_filename("captured.png"),
                    choice: ImageImportChoice::SaveAs(MkImageRef::from_filename("captured.png")),
                    dimensions: (6, 4)
                }
            ]
        );
    }

    #[test]
    fn cancellation_event_and_explicit_cancel_never_capture_or_write() {
        for via_event in [false, true] {
            let (mut workflow, fake) = fixture();
            workflow
                .begin(token(), RectanglePurpose::ReferenceImageCapture)
                .unwrap();
            if via_event {
                queue(&fake, SelectionEvent::Cancelled { operation_id: 7 });
                workflow.tick();
            } else {
                workflow.cancel();
            }
            assert_eq!(workflow.take_completed(), Some(WorkflowOutcome::Cancelled));
            workflow.tick();
            workflow.cancel();
            assert_eq!(workflow.take_completed(), None);
            assert_eq!(
                data_calls(&fake),
                [Call::Begin(RectanglePurpose::ReferenceImageCapture)]
            );
        }
    }

    #[test]
    fn overlay_failure_and_empty_geometry_are_terminal_without_capture_or_write() {
        for event in [
            SelectionEvent::Failed {
                operation_id: 7,
                message: "overlay failed".into(),
            },
            SelectionEvent::Confirmed {
                operation_id: 7,
                rect: ScreenRect::new(-5, 8, 0, 4),
            },
        ] {
            let (mut workflow, fake) = fixture();
            workflow
                .begin(token(), RectanglePurpose::ReferenceImageCapture)
                .unwrap();
            queue(&fake, event);
            workflow.tick();
            assert!(matches!(
                workflow.take_completed(),
                Some(WorkflowOutcome::Failed(_))
            ));
            assert_eq!(
                data_calls(&fake),
                [Call::Begin(RectanglePurpose::ReferenceImageCapture)]
            );
        }
    }

    #[test]
    fn overlay_begin_failure_is_reported_synchronously() {
        let (mut workflow, fake) = fixture();
        fake.lock().unwrap().begin_error = Some("overlay unavailable".into());
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        assert_eq!(
            workflow.take_completed(),
            Some(WorkflowOutcome::Failed("overlay unavailable".into()))
        );
        assert!(!workflow.active());
    }

    #[test]
    fn capture_and_store_failures_stop_at_the_failed_boundary() {
        for store_failure in [false, true] {
            let (mut workflow, fake) = fixture();
            if store_failure {
                fake.lock().unwrap().write_error = Some("write failed".into());
            } else {
                fake.lock().unwrap().capture_error = Some("capture failed".into());
            }
            let rect = ScreenRect::new(1, 2, 3, 4);
            workflow
                .begin(token(), RectanglePurpose::ReferenceImageCapture)
                .unwrap();
            confirm(&fake, 7, rect);
            workflow.tick();
            workflow.tick();
            if store_failure {
                assert!(matches!(workflow.state(), WorkflowState::Naming { .. }));
                assert!(
                    workflow
                        .confirm_filename(
                            MkImageRef::from_filename("capture.png"),
                            ImageImportChoice::ReplaceExisting,
                        )
                        .is_err()
                );
            } else {
                assert!(matches!(
                    workflow.take_completed(),
                    Some(WorkflowOutcome::Failed(_))
                ));
            }
            let calls = data_calls(&fake);
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, Call::Capture(_)))
                    .count(),
                1
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, Call::Write { .. }))
                    .count(),
                usize::from(store_failure)
            );
        }
    }

    #[test]
    fn drop_cleans_up_an_active_overlay_once() {
        let (mut workflow, fake) = fixture();
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        drop(workflow);
        assert_eq!(
            fake.lock()
                .unwrap()
                .calls
                .iter()
                .filter(|c| matches!(c, Call::Cancel))
                .count(),
            1
        );
    }

    #[test]
    fn terminal_polling_is_idempotent() {
        let (mut workflow, fake) = fixture();
        workflow
            .begin(token(), RectanglePurpose::SearchRegion)
            .unwrap();
        queue(&fake, SelectionEvent::Cancelled { operation_id: 7 });
        workflow.tick();
        let calls = fake.lock().unwrap().calls.len();
        assert_eq!(workflow.take_completed(), Some(WorkflowOutcome::Cancelled));
        for _ in 0..3 {
            workflow.tick();
            assert_eq!(workflow.take_completed(), None);
        }
        assert_eq!(fake.lock().unwrap().calls.len(), calls);
    }

    #[test]
    fn retained_pinboard_selection_holds_exact_signed_terminal_through_board_cleanup() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let overlay = RegionAuthoringOverlay(fixture.controller.clone());
        let mut board = Pinboard::default();
        let desktop = Desktop.virtual_desktop().unwrap();
        let mut selection = overlay.reserve_pinboard_selection(&mut board).unwrap();
        let identity = selection.identity();
        assert_eq!(board.active_capture(), Some(identity));
        assert!(fixture.observer.commands.lock().unwrap().is_empty());
        assert!(overlay.begin_ocr_selection(desktop).is_err());
        assert!(!selection.finish(&board));
        selection.dispatch(&board, desktop).unwrap();
        fixture.observer.wait_for_commands(1);
        assert!(selection.dispatch(&board, desktop).is_err());
        assert!(!selection.finish(&board));
        let rect = ScreenRect::new(-9, -7, 23, 18);
        let terminal = VisualOverlayEvent::RectangleConfirmed {
            operation_id: identity.operation_id.get(),
            purpose: RectanglePurpose::PinboardCapture,
            rect,
        };
        fixture
            .controller
            .inject_native_event_for_test(terminal.clone());
        assert!(fixture.controller.poll().is_empty());
        assert_eq!(selection.poll(), Some(Ok(Some(rect))));
        assert_eq!(selection.poll(), None);
        assert!(overlay.has_pending_selector());
        assert!(overlay.begin_ocr_selection(desktop).is_err());
        assert!(!selection.finish(&board));
        board.reserve_selected_rect(identity, rect).unwrap();
        let job = board
            .start_static_capture(
                identity,
                Arc::new(Desktop),
                crate::activity::ActivityCenter::new(),
            )
            .unwrap();
        assert!(!selection.finish(&board));
        let (receipt, signed, image) = job.join_result();
        assert_eq!((receipt, signed), (identity, rect));
        board.stage_capture(receipt, signed, image.unwrap()).unwrap();
        assert!(!selection.finish(&board));
        let pin = board.commit_capture(identity).unwrap();
        let snapshot = board.get(pin).unwrap().snapshot().unwrap();
        assert_eq!(snapshot.capture_screen_rect(), rect);
        assert_eq!(snapshot.pixels().dimensions(), (23, 18));
        assert!(selection.finish(&board));
        assert!(!overlay.has_pending_selector());

        let mut next = overlay.reserve_pinboard_live_selection(&mut board).unwrap();
        assert_ne!(next.identity(), identity);
        fixture.controller.inject_native_event_for_test(terminal);
        assert!(!selection.finish(&board));
        assert!(overlay.has_pending_selector());
        next.cancel();
        assert!(next.dispatch(&board, desktop).is_err());
        assert!(board.cancel_capture(next.identity()));
        assert!(next.finish(&board));
        assert_eq!(fixture.observer.commands.lock().unwrap().len(), 1);
    }

    #[test]
    fn retained_pinboard_selection_rolls_back_busy_board_and_discards_cancel_race() {
        let fixture = SharedVisualOverlayController::test_fixture();
        let overlay = RegionAuthoringOverlay(fixture.controller.clone());
        let mut board = Pinboard::default();
        let existing = board
            .reserve_capture(PinCaptureOperationId::new(99).unwrap())
            .unwrap();
        assert!(overlay.reserve_pinboard_selection(&mut board).is_err());
        assert!(!overlay.has_pending_selector());
        assert_eq!(board.active_capture(), Some(existing));
        assert!(board.cancel_capture(existing));

        let mut selection = overlay.reserve_pinboard_selection(&mut board).unwrap();
        let desktop = ScreenRect::new(-1920, -240, 3840, 1320);
        selection.dispatch(&board, desktop).unwrap();
        fixture.observer.wait_for_commands(1);
        fixture
            .controller
            .inject_native_event_for_test(VisualOverlayEvent::RectangleConfirmed {
                operation_id: selection.identity().operation_id.get(),
                purpose: RectanglePurpose::PinboardCapture,
                rect: ScreenRect::new(-2, -3, 8, 9),
            });
        selection.cancel();
        assert!(board.cancel_capture(selection.identity()));
        assert!(!selection.finish(&board));
        assert_eq!(selection.poll(), Some(Ok(None)));
        assert!(selection.finish(&board));
        assert!(!overlay.has_pending_selector());
    }

    #[test]
    fn pinboard_terminals_survive_editor_polling_and_stale_duplicates_are_quarantined() {
        let desktop = ScreenRect::new(-1_920, -240, 3_840, 1_320);
        let terminal_events = [
            VisualOverlayEvent::Cancelled { operation_id: 0 },
            VisualOverlayEvent::Expired { operation_id: 0 },
            VisualOverlayEvent::Error {
                operation_id: 0,
                error: VisualOverlayError {
                    kind: OverlayErrorKind::Platform,
                    message: "native selector failed".into(),
                },
            },
            VisualOverlayEvent::RectangleConfirmed {
                operation_id: 0,
                purpose: RectanglePurpose::PinboardCapture,
                rect: ScreenRect::new(-1_800, -100, 1_200, 700),
            },
        ];

        for template in terminal_events {
            let fixture = SharedVisualOverlayController::test_fixture();
            let controller = &fixture.controller;
            let operation_id = controller.reserve_pinboard_rectangle_pick().unwrap();
            controller
                .begin_reserved_pinboard_rectangle_pick(operation_id, desktop)
                .unwrap();
            fixture.observer.wait_for_commands(1);
            assert!(matches!(
                fixture.observer.commands.lock().unwrap()[0],
                VisualOverlayCommand::BeginRectanglePick {
                    operation_id: actual,
                    purpose: RectanglePurpose::PinboardCapture,
                    virtual_desktop,
                } if actual == operation_id && virtual_desktop == desktop
            ));

            // A concurrent editor request receives its own failure and cannot
            // replace the already reserved native selector.
            let competing_id =
                controller.begin_rectangle_pick(RectanglePurpose::SearchRegion, desktop);
            assert!(controller.poll().iter().any(|event| matches!(
                event,
                VisualOverlayEvent::Error { operation_id, error }
                    if *operation_id == competing_id
                        && error.message.contains("pinboard capture owns")
            )));
            assert_eq!(controller.operation_id(), Some(operation_id));

            let event = match template {
                VisualOverlayEvent::Cancelled { .. } => {
                    VisualOverlayEvent::Cancelled { operation_id }
                }
                VisualOverlayEvent::Expired { .. } => VisualOverlayEvent::Expired { operation_id },
                VisualOverlayEvent::Error { error, .. } => VisualOverlayEvent::Error {
                    operation_id,
                    error,
                },
                VisualOverlayEvent::RectangleConfirmed { purpose, rect, .. } => {
                    VisualOverlayEvent::RectangleConfirmed {
                        operation_id,
                        purpose,
                        rect,
                    }
                }
                VisualOverlayEvent::PointConfirmed { .. } => unreachable!(),
            };
            controller.inject_native_event_for_test(event.clone());
            assert!(controller.poll().is_empty());
            assert_eq!(
                controller.poll_pinboard_rectangle_event(operation_id),
                Some(event.clone())
            );
            assert!(!controller.finish_pinboard_rectangle_pick(operation_id));
            assert!(controller.acknowledge_pinboard_rectangle_closed(operation_id));
            assert!(controller.finish_pinboard_rectangle_pick(operation_id));

            // Both a duplicate while retired and a duplicate delivered after
            // release must stay out of the editor's untyped event queue.
            controller.inject_native_event_for_test(event);
            assert!(controller.poll().is_empty());
        }

        let fixture = SharedVisualOverlayController::test_fixture();
        let controller = &fixture.controller;
        let mut oldest_terminal = None;
        for _ in 0..=PINBOARD_RETIRED_OPERATION_LIMIT {
            let operation_id = controller.reserve_pinboard_rectangle_pick().unwrap();
            let event = VisualOverlayEvent::Cancelled { operation_id };
            if oldest_terminal.is_none() {
                oldest_terminal = Some(event.clone());
            }
            controller.inject_native_event_for_test(event.clone());
            assert_eq!(
                controller.poll_pinboard_rectangle_event(operation_id),
                Some(event)
            );
            assert!(controller.finish_pinboard_rectangle_pick(operation_id));
        }
        controller.inject_native_event_for_test(oldest_terminal.unwrap());
        assert!(controller.poll().is_empty());
    }
}
