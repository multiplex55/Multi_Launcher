//! Attached first-pass Screen Recorder setup for the G19-C Window → GIF flow.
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
    FrameRate, OutputScale, RecordingDurationLimit, RecordingFormat, RecordingOptions,
};
use multi_launcher::window_catalog::{WindowDescriptor, WindowTargetIdentity};
use std::sync::Arc;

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
    pub(super) frames_per_second: String,
    pub(super) duration_seconds: String,
    pub(super) scale: OutputScale,
    pub(super) include_cursor: bool,
}

impl Default for SetupDraft {
    fn default() -> Self {
        Self {
            target: None,
            frames_per_second: RecordingFormat::Gif.default_frame_rate().to_string(),
            duration_seconds: "30".into(),
            scale: OutputScale::Fit,
            include_cursor: false,
        }
    }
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
    RefreshWindows {
        ticket: SetupTicket,
    },
    ChooseOutputAndRecord {
        ticket: SetupTicket,
        target: WindowTargetIdentity,
        options: RecordingOptions,
        scale: OutputScale,
    },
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
    mount: utility_mount::MountReceipt,
    host: WindowId,
    pub(super) focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    draft: SetupDraft,
    selection_revision: u64,
    catalog_generation: u64,
    windows: Arc<Vec<WindowDescriptor>>,
    window_select: Entity<SelectState<Vec<WindowChoice>>>,
    scale_select: Entity<SelectState<Vec<ScaleChoice>>>,
    duration_input: Entity<InputState>,
    fps_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
    refresh_pending: bool,
    picker_ticket: Option<SetupTicket>,
    picker_message: Option<String>,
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
        mount: utility_mount::MountReceipt,
        draft: SetupDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = window.window_handle().window_id();
        let choices = Vec::new();
        let window_select = cx.new(|cx| SelectState::new(choices, None, window, cx));
        let scales = scale_choices();
        let selected_scale = scales
            .iter()
            .position(|choice| choice.0 == draft.scale)
            .map(IndexPath::new);
        let scale_select = cx.new(|cx| SelectState::new(scales, selected_scale, window, cx));
        let duration_input =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.duration_seconds.clone()));
        let fps_input =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.frames_per_second.clone()));

        let mut subscriptions = Vec::new();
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
            mount,
            host,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            draft,
            selection_revision: 0,
            catalog_generation: 0,
            windows: Arc::new(Vec::new()),
            window_select,
            scale_select,
            duration_input,
            fps_input,
            _subscriptions: subscriptions,
            refresh_pending: false,
            picker_ticket: None,
            picker_message: None,
            run_active: false,
            run_message: None,
            catalog_error: None,
        }
    }

    pub(super) fn draft(&self) -> SetupDraft {
        self.draft.clone()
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
            self.window_select.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn has_active_composition(&self, cx: &App) -> bool {
        self.duration_input.read(cx).has_active_composition()
            || self.fps_input.read(cx).has_active_composition()
    }

    pub(super) fn blocks_escape(&self, cx: &App) -> bool {
        self.is_busy() || self.has_active_composition(cx)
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
        target: &WindowTargetIdentity,
        options: RecordingOptions,
        scale: OutputScale,
    ) -> bool {
        self.accepts(ticket)
            && self
                .picker_ticket
                .as_ref()
                .is_some_and(|picker| picker.matches(ticket))
            && !self.run_active
            && self.draft.target.as_ref() == Some(target)
            && self.draft.scale == scale
            && self.options() == Ok(options)
    }

    pub(super) fn set_run_status(
        &mut self,
        active: bool,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_active = active;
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
        let Some(mount) = self.mount() else {
            return false;
        };
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root
                        .screen_recorder
                        .view
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && root
                        .floating_workspace
                        .is_mounted(super::screen_recorder::KEY, mount)
                    && root.floating_workspace.focused_window() == Some(super::screen_recorder::KEY)
                    && root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn is_busy(&self) -> bool {
        self.refresh_pending || self.picker_ticket.is_some()
    }

    fn selection_changed(&mut self) {
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.picker_message = None;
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
        let current = match field {
            NumericField::Duration => match parse_duration(&self.draft.duration_seconds) {
                Ok(value) => i64::from(value),
                Err(_) => return,
            },
            NumericField::FramesPerSecond => self
                .draft
                .frames_per_second
                .parse::<i64>()
                .ok()
                .unwrap_or(i64::from(RecordingFormat::Gif.default_frame_rate())),
        };
        let step = if matches!(field, NumericField::Duration) {
            25
        } else {
            1
        };
        let value = match *action {
            StepAction::Increment => current.saturating_add(step),
            StepAction::Decrement => current.saturating_sub(step),
        }
        .clamp(
            if matches!(field, NumericField::Duration) {
                0
            } else {
                1
            },
            if matches!(field, NumericField::Duration) {
                1000
            } else {
                60
            },
        )
        .to_string();
        if self.numeric_value(field) != value {
            *self.numeric_value_mut(field) = value.clone();
            editor.update(cx, |input, cx| input.set_value(value, window, cx));
            self.selection_changed();
            cx.notify();
        }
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
            RecordingFormat::Gif,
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
        let Some(target) = &self.draft.target else {
            return Some("Select a window before recording.");
        };
        if !self.windows.iter().any(|window| target.matches(window)) {
            return Some(
                "The selected window is unavailable. Refresh targets and select a current window.",
            );
        }
        None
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
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.picker_message = None;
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
        let Some(target) = self
            .draft
            .target
            .as_ref()
            .filter(|target| self.windows.iter().any(|window| target.matches(window)))
            .cloned()
        else {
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }
        let busy = self.is_busy();
        let ticket = self.ticket();
        let validation = self.validation_error();
        let has_window = self.window_choice().is_some();
        let can_choose = !busy && !self.run_active && validation.is_none() && has_window;

        let refresh_ticket = ticket.clone();
        let refresh = Button::new(REFRESH_ID)
            .label("Refresh")
            .small()
            .compact()
            .disabled(busy)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.request_refresh(&refresh_ticket, window, cx);
            }));

        let mut body = div()
            .id(BODY_ID)
            .role(Role::Group)
            .aria_label("Screen Recorder setup")
            .key_context("ScreenRecorderSetupPane")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_2()
            .overflow_y_scroll()
            .child(Label::new("Screen Recorder").text_size(px(16.0)))
            .child(
                div()
                    .id("screen-recorder-setup-target-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("Source")))
                    .child(
                        Select::new(&self.window_select)
                            .id(WINDOW_ID)
                            .accessibility_label("Window")
                            .placeholder("Select window")
                            .w(px(276.0))
                            .small()
                            .disabled(busy),
                    )
                    .child(refresh),
            )
            .child(
                div()
                    .id("screen-recorder-setup-format-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Label::new("Format")))
                    .child(Label::new("GIF").id(FORMAT_ID)),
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
                            NumberInput::new(&self.fps_input)
                                .small()
                                .accessibility_label("Frames per second")
                                .disabled(busy),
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
                        Select::new(&self.scale_select)
                            .id(SCALE_ID)
                            .accessibility_label("Output scale")
                            .w(px(156.0))
                            .small()
                            .disabled(busy),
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
                    .child(
                        div().w(px(116.0)).child(
                            NumberInput::new(&self.duration_input)
                                .small()
                                .accessibility_label("Duration in seconds; zero is unlimited")
                                .disabled(busy),
                        ),
                    ),
            );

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
        body = body.child(cursor);

        if self.refresh_pending {
            body = body.child(Label::new("Refreshing windows…").id(STATUS_ID));
        } else if self.windows.is_empty() {
            body = body.child(
                Label::new("No windows loaded. Choose Refresh to load available windows.")
                    .id(STATUS_ID),
            );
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
            Button::new(START_ID)
                .label("Choose output and record…")
                .small()
                .compact()
                .disabled(!can_choose)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.request_output(&ticket, window, cx);
                })),
        );

        if self.picker_ticket.is_some() {
            body = body.child(
                Label::new("Choose an output location…").id("screen-recorder-setup-picker-busy"),
            );
        }
        body.into_any_element()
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

fn parse_duration(text: &str) -> Result<u32, &'static str> {
    let value = text.parse::<u32>().map_err(|_| DURATION_ERROR)?;
    (value <= 1000).then_some(value).ok_or(DURATION_ERROR)
}

#[cfg(test)]
mod tests {
    use super::{
        DURATION_ERROR, FPS_ERROR, SetupDraft, parse_duration, scale_choices, scale_label,
        window_choices,
    };
    use multi_launcher::recording::{
        FrameRate, OutputScale, RecordingDurationLimit, RecordingFormat, RecordingOptions,
    };
    use multi_launcher::window_catalog::{WindowDescriptor, WindowTargetIdentity};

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
