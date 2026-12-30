//! Retained Screen Recorder setup shared by attached and native presentations.
//!
//! RootWindow owns catalog enumeration, setup lifetime, the native chooser,
//! recording admission, and the recorder controller. This presenter owns only
//! a revisioned editing draft and emits checked typed requests to that host.

use super::*;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{NumberInput, NumberInputEvent, StepAction};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use multi_launcher::recording::{
    CaptureTarget, FrameRate, OutputScale, RecordingDisplayTarget, RecordingDurationLimit, RecordingFormat, RecordingOptions,
};
use multi_launcher::mkmacro::ScreenRect;
use multi_launcher::window_catalog::{WindowDescriptor, WindowTargetIdentity};
use std::sync::Arc;

mod hosted;
mod jump;

use multi_launcher::gui::mkmacro_dialog::visual_capture_workflow::RecordingRegionPreview;

const BODY_ID: &str = "screen-recorder-setup-body";
const WINDOW_ID: &str = "screen-recorder-setup-window";
const REFRESH_ID: &str = "screen-recorder-setup-refresh";
const FORMAT_ID: &str = "screen-recorder-setup-format";
const FPS_ID: &str = "screen-recorder-setup-fps";
const SCALE_ID: &str = "screen-recorder-setup-scale";
const DURATION_ID: &str = "screen-recorder-setup-duration";
const CURSOR_ID: &str = "screen-recorder-setup-cursor";
const START_ID: &str = "screen-recorder-setup-choose-output";
const VALIDATION_ID: &str = "screen-recorder-setup-validation";
const STATUS_ID: &str = "screen-recorder-setup-status";
const FPS_ERROR: &str = "Enter a whole number from 1 to 60 frames per second.";
const DURATION_ERROR: &str = "Enter a whole number from 0 to 1000 seconds.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SetupDraft {
    pub(super) target: Option<WindowTargetIdentity>,
    pub(super) source: SourceKind,
    pub(super) display: Option<CaptureTarget>,
    pub(super) region: Option<ScreenRect>,
    pub(super) format: RecordingFormat,
    pub(super) frames_per_second: String,
    pub(super) duration_seconds: String,
    pub(super) scale: OutputScale,
    pub(super) include_cursor: bool,
}

impl Default for SetupDraft {
    fn default() -> Self {
        Self {
            target: None,
            source: SourceKind::Display,
            display: None,
            region: None,
            format: RecordingFormat::Gif,
            frames_per_second: RecordingFormat::Gif.default_frame_rate().to_string(),
            duration_seconds: "30".into(),
            scale: OutputScale::Fit,
            include_cursor: false,
        }
    }
}

impl SetupDraft {
    fn set_format(&mut self, format: RecordingFormat) -> bool {
        if self.format == format { return false; }
        self.format = format;
        self.frames_per_second = format.default_frame_rate().to_string();
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceKind {
    Display,
    Window,
}

#[derive(Clone)]
struct SourceChoice(SourceKind);
impl SelectItem for SourceChoice {
    type Value = SourceKind;
    fn value(&self) -> &Self::Value { &self.0 }
    fn title(&self) -> SharedString {
        match self.0 { SourceKind::Display => "Display / region", SourceKind::Window => "Window" }.into()
    }
}

#[derive(Clone)]
struct FormatChoice(RecordingFormat);
impl SelectItem for FormatChoice {
    type Value = RecordingFormat;
    fn value(&self) -> &Self::Value { &self.0 }
    fn title(&self) -> SharedString {
        match self.0 { RecordingFormat::Gif => "GIF", RecordingFormat::Mp4 => "MP4" }.into()
    }
}

#[derive(Clone)]
struct DisplayChoice(RecordingDisplayTarget);
impl SelectItem for DisplayChoice {
    type Value = CaptureTarget;
    fn value(&self) -> &Self::Value { &self.0.target }
    fn title(&self) -> SharedString { self.0.device_name.clone().into() }
}

#[derive(Clone)]
pub(super) struct SetupTicket {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
    pub(super) selection_revision: u64,
    pub(super) catalog_generation: u64,
}

impl SetupTicket {
    fn matches(&self, other: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&other.mount)
            && self.host == other.host
            && self.selection_revision == other.selection_revision
            && self.catalog_generation == other.catalog_generation
    }
}

#[derive(Clone)]
pub(super) enum ScreenRecorderSetupEvent {
    PickRegion { ticket: SetupTicket },
    ShowRegion { ticket: SetupTicket },
    RefreshWindows {
        ticket: SetupTicket,
    },
    ChooseOutputAndRecord {
        ticket: SetupTicket,
        target: SetupTarget,
        options: RecordingOptions,
        scale: OutputScale,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SetupTarget {
    Window(WindowTargetIdentity),
    Display { target: CaptureTarget, region: Option<ScreenRect> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowChoiceValue {
    target: WindowTargetIdentity,
    catalog_generation: u64,
}

#[derive(Clone)]
struct WindowChoice {
    value: WindowChoiceValue,
    title: SharedString,
}

impl SelectItem for WindowChoice {
    type Value = WindowChoiceValue;

    fn value(&self) -> &Self::Value {
        &self.value
    }

    fn title(&self) -> SharedString {
        self.title.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScaleChoice(OutputScale);

impl SelectItem for ScaleChoice {
    type Value = OutputScale;

    fn value(&self) -> &Self::Value {
        &self.0
    }

    fn title(&self) -> SharedString {
        scale_label(self.0).into()
    }
}

pub(super) struct ScreenRecorderSetup {
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    admission: Arc<RestartAdmission>,
    pub(super) host_handle: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    host_error: Option<String>,
    geometry_error: Option<String>,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    pub(super) focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    draft: SetupDraft,
    selection_revision: u64,
    catalog_generation: u64,
    windows: Arc<Vec<WindowDescriptor>>,
    window_select: Entity<SelectState<Vec<WindowChoice>>>,
    source_select: Entity<SelectState<Vec<SourceChoice>>>,
    format_select: Entity<SelectState<Vec<FormatChoice>>>,
    display_select: Entity<SelectState<Vec<DisplayChoice>>>,
    displays: Vec<RecordingDisplayTarget>,
    scale_select: Entity<SelectState<Vec<ScaleChoice>>>,
    duration_input: Entity<InputState>,
    fps_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
    refresh_pending: bool,
    picker_ticket: Option<SetupTicket>,
    picker_message: Option<String>,
    region_preview: Option<RecordingRegionPreview>,
    preview_revision: u64,
    scroll: ScrollHandle,
    jump: Option<std::rc::Rc<std::cell::RefCell<jump::Panel>>>,
    run_active: bool,
    run_message: Option<String>,
    catalog_error: Option<String>,
}

#[derive(Clone, Copy)]
enum NumericField {
    Duration,
    FramesPerSecond,
}

impl EventEmitter<ScreenRecorderSetupEvent> for ScreenRecorderSetup {}

impl ScreenRecorderSetup {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        owner: utility_mount::MountOwner,
        admission: Arc<RestartAdmission>,
        draft: SetupDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount = owner.attach();
        let host = window.window_handle().window_id();
        let choices = Vec::new();
        let window_select = cx.new(|cx| SelectState::new(choices, None, window, cx));
        let sources = vec![SourceChoice(SourceKind::Display), SourceChoice(SourceKind::Window)];
        let source_index = sources.iter().position(|item| item.0 == draft.source).map(IndexPath::new);
        let source_select = cx.new(|cx| SelectState::new(sources, source_index, window, cx));
        let formats = vec![FormatChoice(RecordingFormat::Gif), FormatChoice(RecordingFormat::Mp4)];
        let format_index = formats.iter().position(|item| item.0 == draft.format).map(IndexPath::new);
        let format_select = cx.new(|cx| SelectState::new(formats, format_index, window, cx));
        let display_select = cx.new(|cx| SelectState::new(Vec::<DisplayChoice>::new(), None, window, cx));
        let scales = scale_choices();
        let selected_scale = scales
            .iter()
            .position(|choice| choice.0 == draft.scale)
            .map(IndexPath::new);
        let scale_select = cx.new(|cx| SelectState::new(scales, selected_scale, window, cx));
        let duration_input = cx.new(|cx| {
            // Keep incomplete edits intact and route arrow keys to the recorder's 25-second step.
            let mut input = InputState::new(window, cx)
                .mask_pattern(gpui_kit::base::input::MaskPattern::None)
                .character_limit(16)
                .default_value(draft.duration_seconds.clone());
            input.set_step(None, window, cx);
            input
        });
        let fps_input =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.frames_per_second.clone()));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &source_select, window,
            |view, selector: &Entity<SelectState<Vec<SourceChoice>>>, event: &SelectEvent<Vec<SourceChoice>>, window, cx| {
                if view.source_select != *selector || !view.current(window, cx) || view.is_busy() { return; }
                if let SelectEvent::Confirm(Some(source)) = event {
                    if view.draft.source != *source {
                        view.draft.source = *source;
                        view.selection_changed();
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &format_select, window,
            |view, selector: &Entity<SelectState<Vec<FormatChoice>>>, event: &SelectEvent<Vec<FormatChoice>>, window, cx| {
                if view.format_select != *selector || !view.current(window, cx) || view.is_busy() { return; }
                if let SelectEvent::Confirm(Some(format)) = event {
                    if view.draft.set_format(*format) {
                        let value = view.draft.frames_per_second.clone();
                        view.fps_input.update(cx, |input, cx| input.set_value(value, window, cx));
                        view.selection_changed();
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &display_select, window,
            |view, selector: &Entity<SelectState<Vec<DisplayChoice>>>, event: &SelectEvent<Vec<DisplayChoice>>, window, cx| {
                if view.display_select != *selector || !view.current(window, cx) || view.is_busy() { return; }
                if let SelectEvent::Confirm(Some(target)) = event
                    && view.displays.iter().any(|display| &display.target == target)
                    && view.draft.display.as_ref() != Some(target)
                {
                    view.draft.display = Some(target.clone());
                    view.draft.region = None;
                    view.selection_changed();
                    cx.notify();
                }
            },
        ));
        for (input, field) in [
            (&duration_input, NumericField::Duration),
            (&fps_input, NumericField::FramesPerSecond),
        ] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.edit_numeric(field, editor, window, cx);
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |view, editor, event: &NumberInputEvent, window, cx| {
                    view.step_numeric(field, editor, event, window, cx);
                },
            ));
        }

        let mount_for_window_select = mount.clone();
        subscriptions.push(cx.subscribe_in(
            &window_select,
            window,
            move |view,
                  selector: &Entity<SelectState<Vec<WindowChoice>>>,
                  event: &SelectEvent<Vec<WindowChoice>>,
                  window,
                  cx| {
                if !mount_for_window_select.is_current()
                    || !mount_for_window_select.matches(&view.mount)
                    || view.window_select != *selector
                {
                    return;
                }
                if let SelectEvent::Confirm(Some(choice)) = event
                    && choice.catalog_generation == view.catalog_generation
                    && view.current(window, cx)
                    && !view.is_busy()
                    && view
                        .windows
                        .iter()
                        .any(|candidate| choice.target.matches(candidate))
                {
                    view.draft.target = Some(choice.target.clone());
                    view.selection_changed();
                } else {
                    view.sync_window_selector(window, cx);
                }
                cx.notify();
            },
        ));

        let mount_for_scale_select = mount.clone();
        subscriptions.push(cx.subscribe_in(
            &scale_select,
            window,
            move |view,
                  selector: &Entity<SelectState<Vec<ScaleChoice>>>,
                  event: &SelectEvent<Vec<ScaleChoice>>,
                  window,
                  cx| {
                if !mount_for_scale_select.is_current()
                    || !mount_for_scale_select.matches(&view.mount)
                    || view.scale_select != *selector
                {
                    return;
                }
                if let SelectEvent::Confirm(Some(scale)) = event
                    && view.current(window, cx)
                    && !view.is_busy()
                    && scale_choices().iter().any(|choice| choice.0 == *scale)
                {
                    view.draft.scale = *scale;
                    view.selection_changed();
                } else {
                    view.sync_scale_selector(window, cx);
                }
                cx.notify();
            },
        ));

        Self {
            root,
            owner,
            admission,
            host_handle: window.window_handle(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transfer_source: None,
            host_error: None,
            geometry_error: None,
            mount,
            host,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            draft,
            selection_revision: 0,
            catalog_generation: 0,
            windows: Arc::new(Vec::new()),
            window_select,
            source_select,
            format_select,
            display_select,
            displays: Vec::new(),
            scale_select,
            duration_input,
            fps_input,
            _subscriptions: subscriptions,
            refresh_pending: false,
            picker_ticket: None,
            picker_message: None,
            region_preview: None,
            preview_revision: 0,
            scroll: ScrollHandle::new(),
            jump: None,
            run_active: false,
            run_message: None,
            catalog_error: None,
        }
    }

    pub(super) fn draft(&self) -> SetupDraft {
        self.draft.clone()
    }

    pub(super) fn display_bounds(&self) -> Option<ScreenRect> {
        let first = self.displays.first()?.target.target_bounds();
        let (left, top, right, bottom) = self.displays.iter().skip(1).fold(
            (i64::from(first.x), i64::from(first.y), first.right(), first.bottom()),
            |(l, t, r, b), display| {
                let bounds = display.target.target_bounds();
                (l.min(i64::from(bounds.x)), t.min(i64::from(bounds.y)), r.max(bounds.right()), b.max(bounds.bottom()))
            },
        );
        Some(ScreenRect::new(i32::try_from(left).ok()?, i32::try_from(top).ok()?,
            u32::try_from(right - left).ok()?, u32::try_from(bottom - top).ok()?))
    }

    pub(super) fn display_snapshot(&self) -> Vec<RecordingDisplayTarget> {
        self.displays.clone()
    }

    pub(super) fn ticket(&self) -> SetupTicket {
        SetupTicket {
            mount: self.mount.clone(),
            host: self.host,
            selection_revision: self.selection_revision,
            catalog_generation: self.catalog_generation,
        }
    }

    pub(super) fn accepts(&self, ticket: &SetupTicket) -> bool {
        self.ticket().matches(ticket)
    }

    pub(super) fn mount(&self) -> Option<floating_workspace::MountIdentity> {
        self.mount
            .is_current()
            .then(|| floating_workspace::MountIdentity {
                generation: self.mount.generation(),
                session_epoch: self.mount.owner_identity(),
            })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx)
                || self.resize_focus.is_focused(window)
                || self.window_select.focus_handle(cx).is_focused(window)
                || self.source_select.focus_handle(cx).is_focused(window)
                || self.format_select.focus_handle(cx).is_focused(window)
                || self.display_select.focus_handle(cx).is_focused(window)
                || self.scale_select.focus_handle(cx).is_focused(window)
                || self.duration_input.focus_handle(cx).is_focused(window)
                || self.fps_input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
        {
            self.source_select.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn has_active_composition(&self, cx: &App) -> bool {
        self.duration_input.read(cx).has_active_composition()
            || self.fps_input.read(cx).has_active_composition()
    }

    pub(super) fn blocks_escape(&self, cx: &App) -> bool {
        setup_host_busy(self.rehosting, self.refresh_pending, self.picker_ticket.is_some(), self.has_active_composition(cx))
    }

    /// RootWindow calls this only for the current mount and accepted catalog
    /// refresh. Old popup rows carry the previous generation and are rejected.
    pub(super) fn apply_catalog(
        &mut self,
        generation: u64,
        windows: Arc<Vec<WindowDescriptor>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mount.is_current() || self.picker_ticket.is_some() {
            return;
        }
        if self.catalog_generation == generation
            && self.windows.as_ref() == windows.as_ref()
            && !self.refresh_pending
        {
            return;
        }
        if self.draft.target.is_none()
            && let Some(first) = windows.first()
        {
            self.draft.target = Some(WindowTargetIdentity::from_descriptor(first));
        }
        self.catalog_generation = generation;
        self.windows = windows;
        self.refresh_pending = false;
        self.catalog_error = None;
        self.selection_changed();
        // Choices belong to a catalog publication. Editing duration, scale or
        // another field retires chooser tickets without invalidating this list.
        let choices = window_choices(generation, &self.windows);
        let selected = choices
            .iter()
            .find(|choice| {
                self.draft
                    .target
                    .as_ref()
                    .is_some_and(|target| target == &choice.value.target)
            })
            .map(|choice| choice.value.clone());
        self.window_select.update(cx, |state, cx| {
            state.set_items(choices, window, cx);
            if let Some(selected) = selected.as_ref() {
                state.set_selected_value(selected, window, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn accepts_output(
        &self,
        ticket: &SetupTicket,
        target: &SetupTarget,
        options: RecordingOptions,
        scale: OutputScale,
    ) -> bool {
        self.accepts(ticket)
            && self
                .picker_ticket
                .as_ref()
                .is_some_and(|picker| picker.matches(ticket))
            && !self.run_active
            && self.selected_target().as_ref() == Some(target)
            && self.draft.scale == scale
            && self.options() == Ok(options)
    }

    pub(super) fn apply_displays(
        &mut self,
        result: Result<Vec<RecordingDisplayTarget>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mount.is_current() || self.picker_ticket.is_some() { return; }
        let displays = match result {
            Ok(displays) => displays,
            Err(error) => {
                self.displays.clear();
                self.catalog_error = Some(error);
                self.selection_changed();
                cx.notify();
                return;
            }
        };
        if self.displays == displays { return; }
        if self.draft.display.is_none() {
            self.draft.display = displays.first().map(|display| display.target.clone());
        }
        let choices = displays.iter().cloned().map(DisplayChoice).collect();
        let selected = self.draft.display.clone();
        self.display_select.update(cx, |state, cx| {
            state.set_items(choices, window, cx);
            if let Some(target) = selected.as_ref().filter(|target| displays.iter().any(|d| &d.target == *target)) {
                state.set_selected_value(target, window, cx);
            } else {
                state.set_selected_index(None, window, cx);
            }
        });
        self.displays = displays;
        self.selection_changed();
        cx.notify();
    }

    pub(super) fn region_result(
        &mut self,
        ticket: &SetupTicket,
        result: Result<Option<ScreenRect>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(ticket) || !self.picker_ticket.as_ref().is_some_and(|t| t.matches(ticket)) {
            return;
        }
        let message = match result {
            Ok(Some(region)) => match unique_region_display(&self.displays, region) {
                Some(target) => {
                    self.draft.source = SourceKind::Display;
                    self.draft.display = Some(target.clone());
                    self.draft.region = Some(region);
                    let selected = target.clone();
                    self.display_select.update(cx, |state, cx| state.set_selected_value(&selected, window, cx));
                    None
                }
                None => Some("The selected region must lie on exactly one display.".into()),
            },
            Ok(None) => None,
            Err(error) => Some(error),
        };
        self.set_picker(ticket, false, message, cx);
    }

    fn selected_target(&self) -> Option<SetupTarget> {
        match self.draft.source {
            SourceKind::Window => self.draft.target.as_ref()
                .filter(|target| self.windows.iter().any(|window| target.matches(window)))
                .cloned().map(SetupTarget::Window),
            SourceKind::Display => {
                let target = self.draft.display.as_ref()?;
                if !self.displays.iter().any(|display| &display.target == target) { return None; }
                if let Some(region) = self.draft.region
                    && unique_region_display(&self.displays, region) != Some(target) { return None; }
                Some(SetupTarget::Display { target: target.clone(), region: self.draft.region })
            }
        }
    }

    pub(super) fn set_run_status(
        &mut self,
        active: bool,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_active = active;
        if active { self.cancel_region_preview(); }
        self.run_message = message;
        cx.notify();
    }

    pub(super) fn set_picker(
        &mut self,
        ticket: &SetupTicket,
        busy: bool,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(ticket) {
            return false;
        }
        if busy {
            if self
                .picker_ticket
                .as_ref()
                .is_some_and(|pending| pending.matches(ticket))
            {
                return true;
            }
            self.picker_ticket = Some(ticket.clone());
            self.picker_message = None;
            cx.notify();
            return true;
        }
        if !self
            .picker_ticket
            .as_ref()
            .is_some_and(|pending| pending.matches(ticket))
        {
            return false;
        }
        self.picker_ticket = None;
        self.selection_changed();
        self.picker_message = message;
        cx.notify();
        true
    }

    pub(super) fn set_catalog_error(
        &mut self,
        ticket: &SetupTicket,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(ticket) || self.picker_ticket.is_some() {
            return false;
        }
        self.refresh_pending = false;
        self.catalog_error = message;
        self.selection_changed();
        cx.notify();
        true
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.rehosting
            && !self.admission.is_fenced()
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.screen_recorder.view.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
                    && self.presentation_current(root, window, cx)
            })
    }

    pub(super) fn refresh_pending(&self) -> bool { self.refresh_pending }

    fn is_busy(&self) -> bool {
        self.refresh_pending || self.picker_ticket.is_some()
    }

    fn selection_changed(&mut self) {
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.picker_message = None;
        self.cancel_region_preview();
    }

    fn cancel_region_preview(&mut self) {
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.region_preview = None;
    }

    pub(super) fn region_preview_selection(&self, ticket: &SetupTicket) -> Option<(CaptureTarget, ScreenRect)> {
        preview_selection(self.accepts(ticket), self.is_busy(), self.run_active, self.selected_target())
    }

    pub(super) fn show_region_preview(&mut self, ticket: &SetupTicket, visibility: u64, result: Result<ScreenRect, String>, cx: &mut Context<Self>) {
        let Some((target, selected)) = self.region_preview_selection(ticket) else { return; };
        self.cancel_region_preview();
        let preview = result.and_then(|rect| {
            if rect != selected { return Err("The selected region changed.".into()); }
            let options = self.options().map_err(str::to_owned)?;
            multi_launcher::recording::RecordingRequest::new_with_scale(target, rect, options, self.draft.scale)
                .map_err(|error| error.to_string())?;
            RecordingRegionPreview::show(rect)
        });
        match preview {
            Ok(preview) => {
                self.region_preview = Some(preview);
                self.picker_message = None;
                let revision = self.preview_revision;
                cx.spawn(async move |view, cx| {
                    loop {
                        let state = view.update(cx, |view, cx| {
                            if view.preview_revision != revision { return false; }
                            let current = view.mount.is_current() && !view.rehosting && !view.run_active
                                && view.root.upgrade().is_some_and(|root| {
                                    let root = root.read(cx);
                                    root.screen_recorder.view.as_ref().is_some_and(|owner| owner.entity_id() == cx.entity_id())
                                        && !root.restart_admission.is_fenced()
                                        && json_utility::native_host_current(&root.root_visibility, visibility, view.native, view.popout)
                                        && root.recorder_screen_available(cx)
                                });
                            if !current { view.cancel_region_preview(); cx.notify(); return false; }
                            let Some(preview) = view.region_preview.as_ref() else { return false; };
                            if let Some(result) = preview.poll() {
                                view.cancel_region_preview();
                                view.picker_message = result.err().map(|error| format!("Region preview unavailable: {error}"));
                                cx.notify();
                                false
                            } else { true }
                        }).unwrap_or(false);
                        if !state { break; }
                        cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    }
                }).detach();
            }
            Err(error) => self.picker_message = Some(format!("Region preview unavailable: {error}")),
        }
        cx.notify();
    }

    fn edit_numeric(
        &mut self,
        field: NumericField,
        editor: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = editor.read(cx).value().to_string();
        if !self.current(window, cx) || self.is_busy() {
            let accepted = self.numeric_value(field).to_owned();
            if value != accepted {
                editor.update(cx, |input, cx| input.set_value(accepted, window, cx));
            }
            return;
        }
        if self.numeric_value(field) != value {
            *self.numeric_value_mut(field) = value;
            self.selection_changed();
            cx.notify();
        }
    }

    fn step_numeric(
        &mut self,
        field: NumericField,
        editor: &Entity<InputState>,
        event: &NumberInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(window, cx) || self.is_busy() {
            return;
        }
        if editor.read(cx).has_active_composition() {
            return;
        }
        let NumberInputEvent::Step(action) = event;
        let value = match field {
            NumericField::Duration => {
                let Some(value) = stepped_duration(&self.draft.duration_seconds, *action) else {
                    return;
                };
                value.to_string()
            }
            NumericField::FramesPerSecond => {
                let current = self.draft.frames_per_second.parse::<i64>()
                    .unwrap_or(i64::from(self.draft.format.default_frame_rate()));
                match action {
                    StepAction::Increment => current.saturating_add(1),
                    StepAction::Decrement => current.saturating_sub(1),
                }.clamp(1, 60).to_string()
            }
        };
        if self.numeric_value(field) != value {
            *self.numeric_value_mut(field) = value.clone();
            editor.update(cx, |input, cx| input.set_value(value, window, cx));
            self.selection_changed();
            cx.notify();
        }
    }

    fn step_duration(&mut self, action: StepAction, window: &mut Window, cx: &mut Context<Self>) {
        self.step_numeric(
            NumericField::Duration,
            &self.duration_input.clone(),
            &NumberInputEvent::Step(action),
            window,
            cx,
        );
    }

    fn numeric_value(&self, field: NumericField) -> &str {
        match field {
            NumericField::Duration => &self.draft.duration_seconds,
            NumericField::FramesPerSecond => &self.draft.frames_per_second,
        }
    }

    fn numeric_value_mut(&mut self, field: NumericField) -> &mut String {
        match field {
            NumericField::Duration => &mut self.draft.duration_seconds,
            NumericField::FramesPerSecond => &mut self.draft.frames_per_second,
        }
    }

    fn sync_window_selector(&self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.window_choice();
        self.window_select.update(cx, |state, cx| {
            if let Some(selected) = selected.as_ref() {
                state.set_selected_value(selected, window, cx);
            } else {
                state.set_selected_index(None, window, cx);
            }
        });
    }

    fn window_choice(&self) -> Option<WindowChoiceValue> {
        let target = self.draft.target.as_ref()?;
        self.windows
            .iter()
            .find(|window| target.matches(window))
            .map(|window| WindowChoiceValue {
                target: WindowTargetIdentity::from_descriptor(window),
                catalog_generation: self.catalog_generation,
            })
    }

    fn sync_scale_selector(&self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.draft.scale;
        self.scale_select.update(cx, |state, cx| {
            state.set_selected_value(&selected, window, cx);
        });
    }

    fn options(&self) -> Result<RecordingOptions, &'static str> {
        let seconds = parse_duration(&self.draft.duration_seconds)?;
        let frames_per_second = self
            .draft
            .frames_per_second
            .parse::<u8>()
            .ok()
            .filter(|value| (1..=60).contains(value))
            .ok_or(FPS_ERROR)?;
        let duration =
            RecordingDurationLimit::from_seconds(u64::from(seconds)).map_err(|_| DURATION_ERROR)?;
        RecordingOptions::new(
            self.draft.format,
            FrameRate::new(frames_per_second).map_err(|_| FPS_ERROR)?,
            duration,
            self.draft.include_cursor,
        )
        .map_err(|_| DURATION_ERROR)
    }

    fn validation_error(&self) -> Option<&'static str> {
        if let Err(error) = self.options() {
            return Some(error);
        }
        if self.selected_target().is_none() {
            return Some("The selected source is unavailable. Refresh and select a current source.");
        }
        None
    }

    fn request_region(&mut self, ticket: &SetupTicket, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts(ticket) || !self.current(window, cx) || self.is_busy()
            || self.run_active || self.has_active_composition(cx) || self.displays.is_empty()
        { return; }
        self.selection_changed();
        let ticket = self.ticket();
        self.picker_ticket = Some(ticket.clone());
        cx.emit(ScreenRecorderSetupEvent::PickRegion { ticket });
        cx.notify();
    }

    fn request_show_region(&mut self, ticket: &SetupTicket, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.has_active_composition(cx)
            || self.region_preview_selection(ticket).is_none() { return; }
        cx.emit(ScreenRecorderSetupEvent::ShowRegion { ticket: ticket.clone() });
    }

    fn request_refresh(
        &mut self,
        ticket: &SetupTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(ticket)
            || !self.current(window, cx)
            || self.is_busy()
            || self.run_active
            || self.has_active_composition(cx)
        {
            return;
        }
        self.selection_changed();
        self.refresh_pending = true;
        self.catalog_error = None;
        let ticket = self.ticket();
        cx.emit(ScreenRecorderSetupEvent::RefreshWindows { ticket });
        cx.notify();
    }

    fn request_output(
        &mut self,
        ticket: &SetupTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(ticket)
            || !self.current(window, cx)
            || self.is_busy()
            || self.has_active_composition(cx)
        {
            return;
        }
        let Some(target) = self.selected_target() else {
            return;
        };
        let Ok(options) = self.options() else {
            return;
        };
        self.selection_changed();
        let ticket = self.ticket();
        self.picker_ticket = Some(ticket.clone());
        cx.emit(ScreenRecorderSetupEvent::ChooseOutputAndRecord {
            ticket,
            target,
            options,
            scale: self.draft.scale,
        });
        cx.notify();
    }
}

impl Render for ScreenRecorderSetup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }
        let busy = self.rehosting || self.is_busy();
        let ticket = self.ticket();
        let validation = self.validation_error();
        let can_choose = !busy && !self.run_active && validation.is_none();
        let (jump, publisher) = self.prepare_jump(window, cx);

        let refresh_ticket = ticket.clone();
        let refresh = Button::new(REFRESH_ID)
            .label("Refresh")
            .small()
            .compact()
            .disabled(busy || self.run_active)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.request_refresh(&refresh_ticket, window, cx);
            }));
        let refresh = jump.button(refresh, "refresh", "Refresh", 2, !busy && !self.run_active, cx);

        let duration_disabled = busy || parse_duration(&self.draft.duration_seconds).is_err();
        let [duration_minus, duration_plus] = [
            ("duration-minus", "−", StepAction::Decrement),
            ("duration-plus", "+", StepAction::Increment),
        ].map(|(id, label, action)| {
            let button = Button::new(id)
                .label(label)
                .accessibility_label(match action {
                    StepAction::Decrement => "Decrement duration",
                    StepAction::Increment => "Increment duration",
                })
                .small()
                .compact()
                .disabled(duration_disabled)
                .on_click(cx.listener(move |view, _, window, cx| view.step_duration(action, window, cx)));
            match action {
                StepAction::Decrement => jump.button(button, "duration-minus", "Decrement duration", 7, !duration_disabled, cx),
                StepAction::Increment => jump.button(button, "duration-plus", "Increment duration", 9, !duration_disabled, cx),
            }
        });
        let duration_editor = div()
            .w(px(56.0))
            .child(
                jump.input(NumberInput::new(&self.duration_input)
                    .stepper(false)
                    .small()
                    .accessibility_label("Duration in seconds; zero is unlimited")
                    .disabled(busy), &self.duration_input, "input/duration", "Duration", 8, !busy, cx),
            )
            .on_scroll(cx.listener(|view, event: &gpui::ScrollEvent, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height()).y.as_f32();
                if let Some(action) = duration_wheel_step(delta)
                    && !view.is_busy()
                    && view.current(window, cx)
                {
                    // The hovered editor owns vertical wheel input even while the draft is invalid.
                    cx.stop_propagation();
                    view.step_duration(action, window, cx);
                }
            }));

        let mut body = div()
            .id(BODY_ID)
            .role(Role::Group)
            .aria_label("Screen Recorder setup")
            .key_context("ScreenRecorderSetupPane")
            .when(self.popout, |body| body.track_focus(&self.focus))
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                jump.button(Button::new("screen-recorder-setup-presentation")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .small()
                    .compact()
                    .disabled(self.blocks_escape(cx))
                    .on_click(cx.listener(|view, _, window, cx| view.request_rehost(window, cx))),
                    "presentation", "Dock or pop out", 0, !self.blocks_escape(cx), cx),
            )
            .children(self.host_error.clone().map(|text| Label::new(text).id("recorder-host-error")))
            .children(self.geometry_error.clone().map(|text| Label::new(text).id("recorder-geometry-error")))
            .child(
                div()
                    .id("screen-recorder-setup-target-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("Source")))
                    .child(
                        jump.selector(Select::new(&self.source_select)
                            .id("screen-recorder-setup-source")
                            .accessibility_label("Source")
                            .w(px(156.0))
                            .small()
                            .disabled(busy), self.source_select.focus_handle(cx), "source", "Source", 1, !busy, cx),
                    )
                    .child(refresh),
            )
            .child(
                div().id("screen-recorder-setup-source-target").flex().items_center().gap_2()
                    .child(div().w(px(72.0)).child(Label::new(if self.draft.source == SourceKind::Window { "Window" } else { "Display" })))
                    .child(if self.draft.source == SourceKind::Window {
                        jump.selector(Select::new(&self.window_select).id(WINDOW_ID).accessibility_label("Window")
                            .placeholder("Select window").w(px(276.0)).small().disabled(busy),
                            self.window_select.focus_handle(cx), "window", "Window", 3, !busy, cx)
                    } else {
                        jump.selector(Select::new(&self.display_select).id("screen-recorder-setup-display").accessibility_label("Display")
                            .placeholder("Select display").w(px(276.0)).small().disabled(busy),
                            self.display_select.focus_handle(cx), "display", "Display", 3, !busy, cx)
                    }),
            )
            .child(
                div()
                    .id("screen-recorder-setup-format-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("Format")))
                    .child(jump.selector(Select::new(&self.format_select).id(FORMAT_ID)
                        .accessibility_label("Format").w(px(156.0)).small().disabled(busy),
                        self.format_select.focus_handle(cx), "format", "Format", 4, !busy, cx)),
            )
            .child(
                div()
                    .id(FPS_ID)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("FPS")))
                    .child(
                        div().w(px(156.0)).child(
                            jump.input(NumberInput::new(&self.fps_input)
                                .small()
                                .accessibility_label("Frames per second")
                                .disabled(busy), &self.fps_input, "input/fps", "Frames per second", 5, !busy, cx),
                        ),
                    ),
            )
            .child(
                div()
                    .id("screen-recorder-setup-scale-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("Output scale")))
                    .child(
                        jump.selector(Select::new(&self.scale_select)
                            .id(SCALE_ID)
                            .accessibility_label("Output scale")
                            .w(px(156.0))
                            .small()
                            .disabled(busy), self.scale_select.focus_handle(cx), "scale", "Output scale", 6, !busy, cx),
                    ),
            )
            .child(
                div()
                    .id(DURATION_ID)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(186.0))
                            .child(Label::new("Duration (seconds; 0 = Unlimited)")),
                    )
                    .child(duration_minus)
                    .child(duration_editor)
                    .child(duration_plus),
            );

        if self.draft.source == SourceKind::Display {
            let region_ticket = ticket.clone();
            let region_enabled = !busy && !self.run_active && !self.displays.is_empty();
            body = body.child(
                jump.button(Button::new("screen-recorder-select-region").label("Select region…").small()
                    .disabled(!region_enabled)
                    .on_click(cx.listener(move |view, _, window, cx| view.request_region(&region_ticket, window, cx))),
                    "select-region", "Select region", 10, region_enabled, cx),
            );
            if let Some(region) = self.draft.region {
                let full_ticket = ticket.clone();
                let show_ticket = ticket.clone();
                body = body.child(Label::new(format!("Region: {} × {} at {}, {}", region.width, region.height, region.x, region.y)));
                body = body.child(
                    jump.button(Button::new("screen-recorder-show-region").label("Show region").small()
                        .disabled(busy || self.run_active || self.region_preview_selection(&ticket).is_none())
                        .on_click(cx.listener(move |view, _, window, cx| view.request_show_region(&show_ticket, window, cx))),
                        "show-region", "Show region", 11, self.region_preview_selection(&ticket).is_some() && !busy, cx),
                );
                body = body.child(
                    jump.button(Button::new("screen-recorder-full-display").label("Use full display").small().disabled(busy)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.accepts(&full_ticket) && view.current(window, cx) && !view.is_busy() {
                                view.draft.region = None;
                                view.selection_changed();
                                cx.notify();
                            }
                        })), "full-display", "Use full display", 12, !busy, cx),
                );
            }
        }

        let owner = cx.weak_entity();
        let cursor_ticket = ticket.clone();
        let cursor_checked = self.draft.include_cursor;
        let palette = appearance::current(cx).palette;
        let cursor = Checkbox::new(CURSOR_ID)
            .checked(cursor_checked)
            .disabled(busy)
            .accessibility_label("Include cursor")
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.accepts(&cursor_ticket) && view.current(window, cx) && !view.is_busy() {
                        view.draft.include_cursor = state == CheckboxState::Checked;
                        view.selection_changed();
                    }
                    cx.notify();
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        CheckboxIndicator::new()
                            .checked(cursor_checked)
                            .size(px(16.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(appearance::to_hsla(palette.control_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if cursor_checked { "✓" } else { "" }),
                    )
                    .child(Label::new("Include cursor").id("screen-recorder-setup-cursor-label")),
            );
        body = body.child(jump.checkbox(cursor, "cursor", "Include cursor", 13, !busy, cx));

        if self.refresh_pending {
            body = body.child(Label::new("Refreshing windows…").id(STATUS_ID));
        } else if self.draft.source == SourceKind::Window && self.windows.is_empty() {
            body = body.child(
                Label::new("No windows loaded. Choose Refresh to load available windows.")
                    .id(STATUS_ID),
            );
        } else if self.draft.source == SourceKind::Display && self.displays.is_empty() {
            body = body.child(Label::new("No displays loaded. Choose Refresh to load available displays.").id(STATUS_ID));
        }
        if let Some(error) = self.catalog_error.as_ref() {
            body = body.child(
                Label::new(error.clone())
                    .id("screen-recorder-setup-catalog-error")
                    .text_color(cx.theme().danger),
            );
        }
        if let Some(error) = validation {
            body = body.child(
                Label::new(error)
                    .id(VALIDATION_ID)
                    .text_color(cx.theme().danger),
            );
        }
        if let Some(message) = self.picker_message.as_ref() {
            body =
                body.child(Label::new(message.clone()).id("screen-recorder-setup-picker-message"));
        }
        if self.run_active {
            body = body.child(
                Label::new("Recording is active. Use the Recording window to stop or discard.")
                    .id("screen-recorder-setup-active"),
            );
        } else if let Some(message) = &self.run_message {
            body = body.child(Label::new(message.clone()).id("screen-recorder-setup-outcome"));
        }
        body = body.child(
            jump.button(Button::new(START_ID)
                .label("Choose output and record…")
                .small()
                .compact()
                .disabled(!can_choose)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.request_output(&ticket, window, cx);
                })), "record", "Choose output and record", 14, can_choose, cx),
        );

        if self.picker_ticket.is_some() {
            body = body.child(
                Label::new("Choose an output location…").id("screen-recorder-setup-picker-busy"),
            );
        }
        body.children(publisher).into_any_element()
    }
}

fn setup_host_busy(rehosting: bool, refreshing: bool, picking: bool, composing: bool) -> bool {
    rehosting || refreshing || picking || composing
}

fn preview_selection(current: bool, busy: bool, running: bool, target: Option<SetupTarget>) -> Option<(CaptureTarget, ScreenRect)> {
    if !current || busy || running { return None; }
    match target? {
        SetupTarget::Display { target, region: Some(region) } => Some((target, region)),
        _ => None,
    }
}

fn scale_choices() -> Vec<ScaleChoice> {
    vec![
        ScaleChoice(OutputScale::Fit),
        ScaleChoice(OutputScale::Half),
        ScaleChoice(OutputScale::Quarter),
    ]
}

fn scale_label(scale: OutputScale) -> &'static str {
    match scale {
        OutputScale::Fit => "Fit",
        OutputScale::Half => "Half",
        OutputScale::Quarter => "Quarter",
    }
}

fn window_choices(generation: u64, windows: &[WindowDescriptor]) -> Vec<WindowChoice> {
    windows
        .iter()
        .map(|window| {
            let target = WindowTargetIdentity::from_descriptor(window);
            WindowChoice {
                value: WindowChoiceValue {
                    target: target.clone(),
                    catalog_generation: generation,
                },
                title: format!(
                    "{} · PID {} · HWND 0x{:X}",
                    if window.title.is_empty() {
                        "Untitled window"
                    } else {
                        window.title.as_str()
                    },
                    target.pid,
                    target.hwnd,
                )
                .into(),
            }
        })
        .collect()
}

fn unique_region_display(displays: &[RecordingDisplayTarget], region: ScreenRect) -> Option<&CaptureTarget> {
    let mut matches = displays.iter().filter(|display| display.target.target_bounds().contains(region));
    let target = &matches.next()?.target;
    matches.next().is_none().then_some(target)
}

fn duration_wheel_step(delta: f32) -> Option<StepAction> {
    if delta > 0.0 {
        Some(StepAction::Increment)
    } else if delta < 0.0 {
        Some(StepAction::Decrement)
    } else {
        None
    }
}

fn stepped_duration(text: &str, action: StepAction) -> Option<u32> {
    let value = parse_duration(text).ok()?;
    Some(match action {
        StepAction::Increment => (value + 25).min(1000),
        StepAction::Decrement => value.saturating_sub(25),
    })
}

fn parse_duration(text: &str) -> Result<u32, &'static str> {
    let value = text.parse::<u32>().map_err(|_| DURATION_ERROR)?;
    (value <= 1000).then_some(value).ok_or(DURATION_ERROR)
}

#[cfg(test)]
mod tests {
    use super::{
        DURATION_ERROR, FPS_ERROR, SetupDraft, parse_duration, scale_choices, scale_label,
        window_choices, unique_region_display,
    };
    use multi_launcher::recording::{
        CaptureTarget, FrameRate, OutputScale, RecordingDisplayTarget, RecordingDurationLimit, RecordingFormat, RecordingOptions,
    };
    use multi_launcher::mkmacro::ScreenRect;
    use multi_launcher::window_catalog::{WindowDescriptor, WindowTargetIdentity};

    #[test]
    fn region_preview_requires_a_current_idle_display_region() {
        use super::{preview_selection, SetupTarget};
        let bounds = ScreenRect::new(-100, 0, 100, 100);
        let region = ScreenRect::new(-80, 10, 20, 30);
        let target = CaptureTarget::display(1, "display-1".into(), bounds).unwrap();
        let selected = SetupTarget::Display { target: target.clone(), region: Some(region) };
        assert_eq!(preview_selection(true, false, false, Some(selected.clone())), Some((target.clone(), region)));
        assert!(preview_selection(false, false, false, Some(selected.clone())).is_none());
        assert!(preview_selection(true, true, false, Some(selected.clone())).is_none());
        assert!(preview_selection(true, false, true, Some(selected)).is_none());
        assert!(preview_selection(true, false, false, Some(SetupTarget::Display { target, region: None })).is_none());
        assert!(preview_selection(true, false, false, None).is_none());
    }

    #[test]
    fn setup_transfer_and_close_wait_for_every_in_flight_owner() {
        use super::setup_host_busy;
        assert!(!setup_host_busy(false, false, false, false));
        assert!(setup_host_busy(true, false, false, false));
        assert!(setup_host_busy(false, true, false, false));
        assert!(setup_host_busy(false, false, true, false));
        assert!(setup_host_busy(false, false, false, true));
    }

    #[test]
    fn setup_tickets_cannot_cross_popout_dock_or_rollback_to_the_same_window() {
        use super::{SetupTicket, WindowId, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let attach = |host| SetupTicket {
            mount: owner.attach(), host, selection_revision: 17, catalog_generation: 4,
        };
        let launcher = WindowId::from(11);
        let popup = WindowId::from(12);
        let attached = attach(launcher);
        let native = attach(popup);
        assert!(!attached.matches(&native));
        assert!(!attached.matches(&attached));
        let wrong_host = SetupTicket { host: launcher, ..native.clone() };
        assert!(!native.matches(&wrong_host));
        let staged = attach(launcher);
        let rollback = attach(popup);
        assert!(!native.matches(&rollback));
        assert!(!staged.matches(&rollback));
        assert!(rollback.matches(&rollback));
        let docked = attach(launcher);
        assert!(!rollback.matches(&docked));
        assert!(!attached.matches(&docked));
        owner.retire();
        assert!(!docked.matches(&docked));
    }

    #[test]
    fn duration_steps_by_25_seconds_and_preserves_invalid_edits() {
        use super::{StepAction::*, stepped_duration};
        assert_eq!(stepped_duration("30", Increment), Some(55));
        assert_eq!(stepped_duration("55", Decrement), Some(30));
        assert_eq!(stepped_duration("0", Increment), Some(25));
        assert_eq!(stepped_duration("24", Decrement), Some(0));
        assert_eq!(stepped_duration("999", Increment), Some(1000));
        for invalid in ["", "-1", "1.5", "1001", "1s"] {
            assert_eq!(stepped_duration(invalid, Increment), None);
            assert_eq!(stepped_duration(invalid, Decrement), None);
        }
    }

    #[test]
    fn duration_wheel_steps_once_per_vertical_event() {
        use super::{StepAction::*, duration_wheel_step};
        assert_eq!(duration_wheel_step(0.0), None);
        assert_eq!(duration_wheel_step(0.001), Some(Increment));
        assert_eq!(duration_wheel_step(-240.0), Some(Decrement));
    }

    #[test]
    fn duration_accepts_unlimited_and_whole_second_bounds_only() {
        assert_eq!(parse_duration("0"), Ok(0));
        assert_eq!(parse_duration("1"), Ok(1));
        assert_eq!(parse_duration("1000"), Ok(1000));
        for invalid in ["", "-1", "1.5", "1001", "1s"] {
            assert_eq!(parse_duration(invalid), Err(DURATION_ERROR));
        }
        assert!(
            SetupDraft::default()
                .frames_per_second
                .parse::<u8>()
                .is_ok()
        );
        assert_eq!(
            FPS_ERROR,
            "Enter a whole number from 1 to 60 frames per second."
        );
    }

    #[test]
    fn gif_defaults_and_scale_choices_match_the_stock_first_workflow() {
        let draft = SetupDraft::default();
        assert_eq!(draft.duration_seconds, "30");
        assert_eq!(draft.frames_per_second, "10");
        assert_eq!(draft.scale, OutputScale::Fit);
        assert!(!draft.include_cursor);
        let options = RecordingOptions::new(
            RecordingFormat::Gif,
            FrameRate::new(10).unwrap(),
            RecordingDurationLimit::from_seconds(30).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(options.format(), RecordingFormat::Gif);
        assert_eq!(options.frame_rate().frames_per_second(), 10);
        assert_eq!(
            scale_choices()
                .iter()
                .map(|choice| scale_label(choice.0))
                .collect::<Vec<_>>(),
            vec!["Fit", "Half", "Quarter"]
        );
    }

    #[test]
    fn format_changes_reset_fps_to_stock_defaults() {
        let mut draft = SetupDraft::default();
        draft.frames_per_second = "17".into();
        assert!(!draft.set_format(RecordingFormat::Gif));
        assert_eq!(draft.frames_per_second, "17");
        assert!(draft.set_format(RecordingFormat::Mp4));
        assert_eq!(draft.frames_per_second, "30");
        assert!(draft.set_format(RecordingFormat::Gif));
        assert_eq!(draft.frames_per_second, "10");
    }

    #[test]
    fn region_must_be_on_exactly_one_display_in_physical_coordinates() {
        let display = |id, bounds| RecordingDisplayTarget {
            target: CaptureTarget::display(id, format!("display-{id}"), bounds).unwrap(),
            device_name: format!("display-{id}"),
        };
        let displays = vec![
            display(1, ScreenRect::new(-1920, -100, 1920, 1080)),
            display(2, ScreenRect::new(0, 0, 1920, 1080)),
        ];
        assert_eq!(unique_region_display(&displays, ScreenRect::new(-50, -50, 20, 20)), Some(&displays[0].target));
        assert!(unique_region_display(&displays, ScreenRect::new(-10, 10, 20, 20)).is_none());
        assert!(unique_region_display(&displays, ScreenRect::new(-10, 10, 0, 20)).is_none());
        let mut overlapping = displays.clone();
        overlapping.push(display(3, ScreenRect::new(-1920, -100, 1920, 1080)));
        assert!(unique_region_display(&overlapping, ScreenRect::new(-50, -50, 20, 20)).is_none());
    }

    #[test]
    fn window_choice_carries_immutable_hwnd_pid_identity_and_catalog_generation() {
        let window = WindowDescriptor {
            title: "Disposable Test Window".into(),
            hwnd: 0x1234,
            pid: 42,
            executable: None,
            process_path: None,
            class_name: None,
        };
        let choice = window_choices(7, std::slice::from_ref(&window))
            .pop()
            .unwrap();
        assert_eq!(choice.value.catalog_generation, 7);
        assert_ne!(
            choice.value,
            window_choices(8, std::slice::from_ref(&window))[0].value
        );
        assert_eq!(choice.value.target.hwnd, window.hwnd);
        assert_eq!(choice.value.target.pid, window.pid);
        assert!(choice.value.target.matches(&window));
        let replacement = WindowDescriptor { pid: 43, ..window };
        assert!(!choice.value.target.matches(&replacement));
        let retained = WindowTargetIdentity::from_descriptor(&replacement);
        assert_ne!(retained, choice.value.target);
    }
}
