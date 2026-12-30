//! Compact controls for the dedicated gesture settings body.
use super::super::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use super::super::*;
use super::{GestureTarget, choices::ChoiceOwner, navigation::Measure, jump::Paint};
use gpui_kit::component::{
    Sizable as _, Size,
};
use multi_launcher::mouse_gestures::service::{CancelBehavior, NoMatchBehavior, WheelCycleGate};
use multi_launcher::plugins::mouse_gestures::{MouseGestureSettings, add_ignore_window_title};
use std::{
    cell::{Cell, RefCell},
    ops::RangeInclusive,
    rc::Rc,
};

#[derive(Clone)]
pub(super) enum Edit {
    Enabled(bool),
    DebugLogging(bool),
    ShowTrail(bool),
    TrailColor([u8; 4]),
    TrailWidth(f32),
    TrailInterval(u64),
    RecognitionInterval(u64),
    ShowHint(bool),
    HintX(f32),
    HintY(f32),
    Wheel(WheelCycleGate),
    Cancel(CancelBehavior),
    NoMatch(NoMatchBehavior),
    AddTitle(String),
    RemoveTitle(String),
}

impl Edit {
    pub(super) fn is_text_change(&self) -> bool {
        matches!(
            self,
            Self::TrailColor(_)
                | Self::TrailWidth(_)
                | Self::TrailInterval(_)
                | Self::RecognitionInterval(_)
                | Self::HintX(_)
                | Self::HintY(_)
        )
    }

    pub(super) fn apply(self, settings: &mut MouseGestureSettings) -> bool {
        match self {
            Self::Enabled(value) => replace(&mut settings.enabled, value),
            Self::DebugLogging(value) => replace(&mut settings.debug_logging, value),
            Self::ShowTrail(value) => replace(&mut settings.show_trail, value),
            Self::TrailColor(value) => replace(&mut settings.trail_color, value),
            Self::TrailWidth(value) => replace(&mut settings.trail_width, value),
            Self::TrailInterval(value) => replace(&mut settings.trail_interval_ms, value),
            Self::RecognitionInterval(value) => {
                replace(&mut settings.recognition_interval_ms, value)
            }
            Self::ShowHint(value) => replace(&mut settings.show_hint, value),
            Self::HintX(value) => replace(&mut settings.hint_offset.0, value),
            Self::HintY(value) => replace(&mut settings.hint_offset.1, value),
            Self::Wheel(value) => replace(&mut settings.wheel_cycle_gate, value),
            Self::Cancel(value) => replace(&mut settings.cancel_behavior, value),
            Self::NoMatch(value) => replace(&mut settings.no_match_behavior, value),
            Self::AddTitle(title) => {
                add_ignore_window_title(&mut settings.ignore_window_titles, &title)
            }
            Self::RemoveTitle(title) => {
                if let Some(index) = settings
                    .ignore_window_titles
                    .iter()
                    .position(|value| *value == title)
                {
                    settings.ignore_window_titles.remove(index);
                    true
                } else {
                    false
                }
            }
        }
    }
}

fn replace<T: PartialEq>(field: &mut T, value: T) -> bool {
    if *field == value {
        return false;
    }
    *field = value;
    true
}

pub(super) type EditHandler = Rc<dyn Fn(Edit, &mut Window, &mut App)>;

type Parser = fn(&str) -> Option<Edit>;
const PARSERS: [Parser; 6] = [
    |value| parse_color(value).map(Edit::TrailColor),
    |value| {
        NumericField::Width
            .parse(value)
            .map(|value| NumericField::Width.edit(value))
    },
    |value| {
        NumericField::TrailInterval
            .parse(value)
            .map(|value| NumericField::TrailInterval.edit(value))
    },
    |value| {
        NumericField::RecognitionInterval
            .parse(value)
            .map(|value| NumericField::RecognitionInterval.edit(value))
    },
    |value| NumericField::HintX.parse(value).map(|value| NumericField::HintX.edit(value)),
    |value| NumericField::HintY.parse(value).map(|value| NumericField::HintY.edit(value)),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumericField {
    Width,
    TrailInterval,
    RecognitionInterval,
    HintX,
    HintY,
}

impl NumericField {
    const ALL: [Self; 5] = [
        Self::Width,
        Self::TrailInterval,
        Self::RecognitionInterval,
        Self::HintX,
        Self::HintY,
    ];

    fn index(self) -> usize {
        match self {
            Self::Width => 0,
            Self::TrailInterval => 1,
            Self::RecognitionInterval => 2,
            Self::HintX => 3,
            Self::HintY => 4,
        }
    }

    fn limits(self) -> RangeInclusive<f64> {
        match self {
            Self::Width => 1.0..=20.0,
            Self::TrailInterval => 4.0..=250.0,
            Self::RecognitionInterval => 4.0..=500.0,
            Self::HintX | Self::HintY => -200.0..=200.0,
        }
    }

    fn fractional(self) -> bool {
        matches!(self, Self::Width | Self::HintX | Self::HintY)
    }

    fn speed(self) -> f64 {
        if self == Self::Width { 0.5 } else { 1.0 }
    }

    fn ticks(self) -> f64 {
        // The shared slider's rounded output is integral. Keep hundredths
        // for fractional trail widths, including the slow Shift drag.
        if self.fractional() { 100.0 } else { 1.0 }
    }

    fn scale_value(self, value: f64, slow: bool, scale: f32) -> f64 {
        let value = value / self.ticks();
        if !self.fractional() {
            return value;
        }
        let aim_radius = 1.0 / f64::from(scale.max(f32::MIN_POSITIVE));
        let decimals =
            (aim_radius / self.speed()).log10().ceil().clamp(0.0, 15.0) as i32 + i32::from(slow);
        let decimal_scale = 10.0_f64.powi(decimals);
        (value * decimal_scale).round() / decimal_scale
    }

    fn normalize(self, value: f64) -> f64 {
        let limits = self.limits();
        let value = value.clamp(*limits.start(), *limits.end());
        if self.fractional() {
            value
        } else {
            value.trunc()
        }
    }

    fn parse(self, raw: &str) -> Option<f64> {
        let value: f64 = raw.trim().parse().ok()?;
        value.is_finite().then(|| self.normalize(value))
    }

    fn current(self, settings: &MouseGestureSettings) -> f64 {
        match self {
            Self::Width => f64::from(settings.trail_width),
            Self::TrailInterval => settings.trail_interval_ms as f64,
            Self::RecognitionInterval => settings.recognition_interval_ms as f64,
            Self::HintX => f64::from(settings.hint_offset.0),
            Self::HintY => f64::from(settings.hint_offset.1),
        }
    }

    fn edit(self, value: f64) -> Edit {
        let value = self.normalize(value);
        match self {
            Self::Width => Edit::TrailWidth(value as f32),
            Self::TrailInterval => Edit::TrailInterval(value as u64),
            Self::RecognitionInterval => Edit::RecognitionInterval(value as u64),
            Self::HintX => Edit::HintX(value as f32),
            Self::HintY => Edit::HintY(value as f32),
        }
    }

    fn text(self, value: f64) -> String {
        let value = self.normalize(value);
        if !self.fractional() {
            return (value as u64).to_string();
        }
        let mut text = (value as f32).to_string();
        if self == Self::Width && !text.contains('.') {
            text.push_str(".0");
        }
        text
    }
}

struct NumericInteraction {
    last_valid: Cell<f64>,
    drag: RefCell<Option<NumberDrag>>,
}

impl NumericInteraction {
    fn new(value: f64) -> Rc<Self> {
        Rc::new(Self {
            last_valid: Cell::new(value),
            drag: RefCell::new(None),
        })
    }
}

#[derive(Clone)]
struct Controls {
    enabled: FocusHandle,
    debug: FocusHandle,
    trail: FocusHandle,
    hint: FocusHandle,
    wheel: FocusHandle,
    cancel: FocusHandle,
    no_match: FocusHandle,
}

impl Controls {
    fn new(cx: &App) -> Self {
        Self {
            enabled: cx.focus_handle(),
            debug: cx.focus_handle(),
            trail: cx.focus_handle(),
            hint: cx.focus_handle(),
            wheel: cx.focus_handle(),
            cancel: cx.focus_handle(),
            no_match: cx.focus_handle(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Fields {
    controls: Controls,
    color: Entity<InputState>,
    width: Entity<InputState>,
    trail_interval: Entity<InputState>,
    recognition_interval: Entity<InputState>,
    hint_x: Entity<InputState>,
    hint_y: Entity<InputState>,
    ignore: Entity<InputState>,
    numerics: [Rc<NumericInteraction>; 5],
}

impl Fields {
    pub(super) fn new(settings: &MouseGestureSettings, window: &mut Window, cx: &mut App) -> Self {
        let [
            color,
            width,
            trail_interval,
            recognition_interval,
            hint_x,
            hint_y,
            ignore,
        ] = field_values(settings)
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        Self {
            controls: Controls::new(cx),
            color,
            width,
            trail_interval,
            recognition_interval,
            hint_x,
            hint_y,
            ignore,
            numerics: NumericField::ALL
                .map(|field| NumericInteraction::new(field.current(settings))),
        }
    }

    pub(super) fn target_focus(&self, target: GestureTarget, swatch: &FocusHandle, cx: &App) -> FocusHandle {
        use GestureTarget::*;
        match target {
            Enabled => self.controls.enabled.clone(),
            DebugLogging => self.controls.debug.clone(),
            ShowTrail => self.controls.trail.clone(),
            TrailColor => swatch.clone(),
            TrailWidth => self.width.focus_handle(cx),
            TrailInterval => self.trail_interval.focus_handle(cx),
            RecognitionInterval => self.recognition_interval.focus_handle(cx),
            ShowHint => self.controls.hint.clone(),
            HintOffsetX => self.hint_x.focus_handle(cx),
            HintOffsetY => self.hint_y.focus_handle(cx),
            WheelCycleGate => self.controls.wheel.clone(),
            CancelBehavior => self.controls.cancel.clone(),
            NoMatchBehavior => self.controls.no_match.clone(),
            IgnoreWindowTitles => self.ignore.focus_handle(cx),
        }
    }

    pub(super) fn inputs(&self) -> [&Entity<InputState>; 7] {
        [
            &self.color,
            &self.width,
            &self.trail_interval,
            &self.recognition_interval,
            &self.hint_x,
            &self.hint_y,
            &self.ignore,
        ]
    }

    pub(super) fn dragging_number(&self) -> bool {
        self.numerics.iter().any(|control| control.drag.borrow().is_some())
    }

    pub(super) fn replace_inputs(
        &mut self,
        [
            color,
            width,
            trail_interval,
            recognition_interval,
            hint_x,
            hint_y,
            ignore,
        ]: [Entity<InputState>; 7],
        cx: &App,
    ) {
        for control in &self.numerics {
            control.drag.borrow_mut().take();
        }
        *self = Self {
            controls: Controls::new(cx),
            color,
            width,
            trail_interval,
            recognition_interval,
            hint_x,
            hint_y,
            ignore,
            numerics: std::array::from_fn(|index| {
                NumericInteraction::new(self.numerics[index].last_valid.get())
            }),
        };
    }

    pub(super) fn reload(
        &self,
        settings: &MouseGestureSettings,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (field, control) in NumericField::ALL.into_iter().zip(&self.numerics) {
            control.drag.borrow_mut().take();
            control.last_valid.set(field.current(settings));
        }
        for (input, value) in self.inputs().into_iter().zip(field_values(settings)) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    pub(super) fn clear_submitted_title(&self, submitted: &str, window: &mut Window, cx: &mut App) {
        self.ignore.update(cx, |input, cx| {
            if input.value().as_str() == submitted {
                input.set_value("", window, cx);
            }
        });
    }

    pub(super) fn has_unapplied_draft(&self, settings: &MouseGestureSettings, cx: &App) -> bool {
        self.inputs()
            .into_iter()
            .zip(PARSERS)
            .zip(field_values(settings))
            .any(|((input, parse), current)| {
                let value = input.read(cx).value();
                value.as_str() != current
                    && parse(value.as_str()).is_none_or(|edit| edit.apply(&mut settings.clone()))
            })
    }

    pub(super) fn subscribe(
        &self,
        window: &Window,
        cx: &mut Context<super::GestureSettingsEditor>,
        on_edit: impl Fn(
            &mut super::GestureSettingsEditor,
            Edit,
            &mut Window,
            &mut Context<super::GestureSettingsEditor>,
        ) + Copy
        + 'static,
    ) -> Vec<Subscription> {
        let mut subscriptions = self
            .inputs()
            .into_iter()
            .zip(PARSERS)
            .enumerate()
            .map(|(index, (input, parse))| {
                let numeric = index
                    .checked_sub(1)
                    .and_then(|index| NumericField::ALL.get(index))
                    .copied();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, source, event: &InputEvent, window, cx| {
                        if view.fields.inputs()[index] != source || !view.current_window(window) {
                            return;
                        }
                        match event {
                            InputEvent::Change => {
                                let value = source.read(cx).value();
                                if let Some(numeric) = numeric
                                    && let Some(value) = numeric.parse(value.as_str())
                                {
                                    view.fields.numerics[numeric.index()].last_valid.set(value);
                                }
                                if let Some(edit) = parse(value.as_str()) {
                                    if let Edit::TrailColor(color) = &edit {
                                        view.sync_trail_picker(*color);
                                    }
                                    on_edit(view, edit, window, cx);
                                }
                                cx.notify();
                            }
                            InputEvent::Blur
                            | InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            } if let Some(numeric) = numeric => {
                                let input = source.read(cx);
                                if input.presentation().is_readonly()
                                    || input.has_active_composition()
                                {
                                    return;
                                }
                                let entered = matches!(event, InputEvent::PressEnter { .. });
                                let parsed = numeric.parse(input.value().as_str());
                                let value = parsed.unwrap_or_else(|| {
                                    view.fields.numerics[numeric.index()].last_valid.get()
                                });
                                let text = numeric.text(value);
                                if input.value().as_str() != text {
                                    source
                                        .update(cx, |input, cx| input.set_value(text, window, cx));
                                }
                                if entered && let Some(value) = parsed {
                                    on_edit(view, numeric.edit(value), window, cx);
                                }
                                if entered && source.focus_handle(cx).is_focused(window) {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        subscriptions.push(cx.subscribe_in(
            &self.ignore,
            window,
            move |view, source, event: &InputEvent, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    }
                ) {
                    let title = source.read(cx).value().to_string();
                    on_edit(view, Edit::AddTitle(title), window, cx);
                }
            },
        ));
        subscriptions
    }

    pub(super) fn trail_color(&self, cx: &App) -> Option<[u8; 4]> {
        let input = self.color.read(cx);
        if input.has_active_composition() {
            return None;
        }
        parse_color(input.value().as_str())
    }

    pub(super) fn set_trail_color(&self, color: [u8; 4], window: &mut Window, cx: &mut App) {
        self.color.update(cx, |input, cx| {
            input.set_value(format!("#{:08X}", u32::from_be_bytes(color)), window, cx);
        });
    }

    pub(super) fn render(
        &self,
        settings: &MouseGestureSettings,
        disabled: bool,
        text_disabled: bool,
        on_edit: EditHandler,
        open_picker: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        trail_swatch: AnyElement,
        measure: Option<Measure>,
        jump: Paint,
        owner: ChoiceOwner,
    ) -> impl IntoElement {
        DeferredFields {
            fields: self.clone(),
            settings: Box::new(settings.clone()),
            disabled,
            text_disabled,
            on_edit,
            open_picker: Rc::new(open_picker),
            measure,
            jump,
            owner,
            trail_swatch,
        }
    }

    #[inline(never)]
    fn build(
        &self,
        settings: &MouseGestureSettings,
        disabled: bool,
        text_disabled: bool,
        on_edit: EditHandler,
        open_picker: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        trail_swatch: AnyElement,
        measure: Option<Measure>,
        jump: Paint,
        owner: ChoiceOwner,
        cx: &App,
    ) -> AnyElement {
        let chrome = appearance::current(cx);
        let palette = chrome.palette;
        let border = appearance::to_hsla(palette.control_border);
        let measured = |target, row: Div| match &measure {
            Some(measure) => measure.observe(target, row),
            None => row,
        };
        let checkbox = |target, id, focus, label, checked, edit| {
            let control = check(id, focus, label, checked, disabled, edit, &on_edit, palette);
            measured(target, div().flex().flex_col().child(jump.field(target, control, cx)))
        };

        div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .text_size(px(chrome.metrics.body_text_size * (13.0 / 14.0)))
            .child(checkbox(
                GestureTarget::Enabled,
                "gesture-settings-enabled",
                &self.controls.enabled,
                "Enable mouse gestures",
                settings.enabled,
                Edit::Enabled,
            ))
            .child(checkbox(
                GestureTarget::DebugLogging,
                "gesture-settings-debug",
                &self.controls.debug,
                "Enable debug logging",
                settings.debug_logging,
                Edit::DebugLogging,
            ))
            .child(rule(border))
            .child(checkbox(
                GestureTarget::ShowTrail,
                "gesture-settings-trail",
                &self.controls.trail,
                "Show trail overlay",
                settings.show_trail,
                Edit::ShowTrail,
            ))
            .child(
                measured(GestureTarget::TrailColor, row("Trail color"))
                    .child(jump.field(GestureTarget::TrailColor, trail_swatch, cx))
                    .child(input(
                        &self.color,
                        "Trail color, hexadecimal RGBA",
                        122.0,
                        text_disabled,
                    )),
            )
            .child(measured(GestureTarget::TrailWidth, numeric_row("Trail width")).child(jump.field(GestureTarget::TrailWidth, numeric_input(
                NumericField::Width,
                &self.width,
                &self.numerics[0],
                "Trail width, 1 to 20",
                text_disabled,
                &on_edit,
            ), cx)))
            .child(rule(border))
            .child(Label::new("Timing / Performance")
                .text_size(px(chrome.metrics.heading_text_size * (17.0 / 18.0)))
                .line_height(px(18.0)))
            .child(
                measured(GestureTarget::TrailInterval, numeric_row("Trail refresh interval (ms)")).child(jump.field(GestureTarget::TrailInterval, numeric_input(
                    NumericField::TrailInterval,
                    &self.trail_interval,
                    &self.numerics[1],
                    "Trail refresh interval, 4 to 250 milliseconds",
                    text_disabled,
                    &on_edit,
                ), cx)),
            )
            .child(
                measured(GestureTarget::RecognitionInterval, numeric_row("Recognition interval (ms)")).child(jump.field(GestureTarget::RecognitionInterval, numeric_input(
                    NumericField::RecognitionInterval,
                    &self.recognition_interval,
                    &self.numerics[2],
                    "Recognition interval, 4 to 500 milliseconds",
                    text_disabled,
                    &on_edit,
                ), cx)),
            )
            .child(
                div()
                    .text_size(px(chrome.metrics.small_text_size * (11.0 / 12.0)))
                    .line_height(px(14.0))
                    .child("Lower intervals update more frequently but may use more CPU."),
            )
            .child(rule(border))
            .child(checkbox(
                GestureTarget::ShowHint,
                "gesture-settings-hint",
                &self.controls.hint,
                "Show hint overlay",
                settings.show_hint,
                Edit::ShowHint,
            ))
            .child(
                measured(GestureTarget::HintOffsetX, row("Hint offset (x, y)"))
                    .child(jump.field(GestureTarget::HintOffsetX, numeric_input(
                        NumericField::HintX,
                        &self.hint_x,
                        &self.numerics[NumericField::HintX.index()],
                        "Horizontal hint offset, −200 to 200",
                        text_disabled,
                        &on_edit,
                    ), cx))
                    .child(jump.field(GestureTarget::HintOffsetY, numeric_input(
                        NumericField::HintY,
                        &self.hint_y,
                        &self.numerics[NumericField::HintY.index()],
                        "Vertical hint offset, −200 to 200",
                        text_disabled,
                        &on_edit,
                    ), cx)),
            )
            .child(measured(GestureTarget::WheelCycleGate, row("Wheel cycling")).child(super::choices::trigger(GestureTarget::WheelCycleGate, owner.clone(), &jump, cx,
                "gesture-settings-wheel",
                &self.controls.wheel,
                settings.wheel_cycle_gate,
                disabled,
                [
                    (WheelCycleGate::Deadzone, "After deadzone"),
                    (WheelCycleGate::Shift, "Shift + wheel"),
                ],
                Edit::Wheel,
            )))
            .child(rule(border))
            .child(measured(GestureTarget::CancelBehavior, row("Cancel behavior")).child(super::choices::trigger(GestureTarget::CancelBehavior, owner.clone(), &jump, cx,
                "gesture-settings-cancel",
                &self.controls.cancel,
                settings.cancel_behavior,
                disabled,
                [
                    (CancelBehavior::DoNothing, "Do nothing"),
                    (CancelBehavior::PassThroughClick, "Pass through right-click"),
                ],
                Edit::Cancel,
            )))
            .child(measured(GestureTarget::NoMatchBehavior, row("No-match behavior")).child(super::choices::trigger(GestureTarget::NoMatchBehavior, owner.clone(), &jump, cx,
                "gesture-settings-no-match",
                &self.controls.no_match,
                settings.no_match_behavior,
                disabled,
                [
                    (NoMatchBehavior::DoNothing, "Do nothing"),
                    (
                        NoMatchBehavior::PassThroughClick,
                        "Pass through right-click",
                    ),
                    (NoMatchBehavior::ShowNoMatchHint, "Show no-match hint"),
                ],
                Edit::NoMatch,
            )))
            .child(
                div()
                    .text_sm()
                    .child("Fallback runs when a gesture does not match; default is pass-through right-click."),
            )
            .child(rule(border))
            .child(self.render_ignored(settings, disabled, text_disabled, on_edit, measure.clone(), &jump, cx))
            .child(
                div().child(
                    jump.button(Button::new("gesture-settings-select-window")
                        .label("Select window...")
                        .with_size(Size::Small)
                        .disabled(disabled || !cfg!(windows))
                        .on_click(open_picker), "Select window", u64::MAX - 3, !disabled && cfg!(windows), cx),
                ),
            )
            .child(div().text_sm().child(
                "Tip: You can also open this window by running `mg settings` in the launcher.",
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn render_ignored(
        &self,
        settings: &MouseGestureSettings,
        disabled: bool,
        text_disabled: bool,
        on_edit: EditHandler,
        measure: Option<Measure>,
        jump: &Paint,
        cx: &App,
    ) -> AnyElement {
        let add_input = self.ignore.clone();
        let on_add = on_edit.clone();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Ignore windows (disable gestures)"))
            .child(div().text_sm().child(
                "Gestures are ignored when the active window title contains one of these entries.",
            ))
            .when(settings.ignore_window_titles.is_empty(), |view| {
                view.child(Label::new("No ignored windows."))
            })
            .children(
                settings
                    .ignore_window_titles
                    .iter()
                    .cloned()
                    .enumerate().map(|(index, title)| ignored_title_row(index, title, disabled, on_edit.clone(), jump, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .when_some(measure, |scope, measure| {
                                scope.on_children_prepainted(move |bounds, _, _| measure.record_ignore(&bounds))
                            })
                            .id("gesture-settings-ignore-input-scope")
                            .accessibility_id("gesture-settings-ignore-input-scope")
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                jump.field(GestureTarget::IgnoreWindowTitles, Input::new(&self.ignore)
                                    .aria_label("Ignored window title")
                                    .with_size(Size::Small)
                                    .readonly(text_disabled), cx),
                            ),
                    )
                    .child(
                        jump.button(Button::new("gesture-settings-ignore-add")
                            .label("Add")
                            .with_size(Size::Small)
                            .disabled(disabled)
                            .on_click(move |_, window, cx| {
                                let title = add_input.read(cx).value().to_string();
                                on_add(Edit::AddTitle(title), window, cx);
                            }), "Add ignored window", u64::MAX - 4, !disabled, cx),
                    ),
            )
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct DeferredFields {
    fields: Fields,
    settings: Box<MouseGestureSettings>,
    disabled: bool,
    text_disabled: bool,
    on_edit: EditHandler,
    trail_swatch: AnyElement,
    measure: Option<Measure>,
    jump: Paint,
    owner: ChoiceOwner,
    open_picker: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
}

impl RenderOnce for DeferredFields {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.fields.build(
            &self.settings,
            self.disabled,
            self.text_disabled,
            self.on_edit,
            move |event, window, app| (self.open_picker)(event, window, app),
            self.trail_swatch,
            self.measure,
            self.jump,
            self.owner,
            cx,
        )
    }
}

#[inline(never)]
fn ignored_title_row(index: usize, title: String, disabled: bool, on_remove: EditHandler, jump: &Paint, cx: &App) -> AnyElement {
    let label_id = SharedString::from(format!("gesture-settings-ignore-title:{title}"));
    let remove_id = SharedString::from(format!("gesture-settings-ignore-remove-{title}"));
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .child(Label::new(title.clone()).id(label_id)),
        )
        .child(
            jump.button(Button::new(remove_id)
                .label("Remove")
                .with_size(Size::Small)
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    on_remove(Edit::RemoveTitle(title.clone()), window, cx)
                }), "Remove ignored window", 13 + index as u64, !disabled, cx),
        )
        .into_any_element()
}

fn field_values(settings: &MouseGestureSettings) -> [String; 7] {
    [
        format!("#{:08X}", u32::from_be_bytes(settings.trail_color)),
        NumericField::Width.text(f64::from(settings.trail_width)),
        settings.trail_interval_ms.to_string(),
        settings.recognition_interval_ms.to_string(),
        settings.hint_offset.0.to_string(),
        settings.hint_offset.1.to_string(),
        String::new(),
    ]
}

fn parse_color(value: &str) -> Option<[u8; 4]> {
    let value = value.trim();
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() != 8 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(u32::to_be_bytes)
}

fn row(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(Label::new(label).id(label))
}

fn numeric_row(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(Label::new(label).id(label))
}

#[inline(never)]
fn numeric_input(
    field: NumericField,
    state: &Entity<InputState>,
    control: &Rc<NumericInteraction>,
    label: &'static str,
    text_disabled: bool,
    on_edit: &EditHandler,
) -> AnyElement {
    let press_state = state.clone();
    let move_state = state.clone();
    let release_state = state.clone();
    let key_state = state.clone();
    let press_control = control.clone();
    let move_control = control.clone();
    let release_control = control.clone();
    let key_control = control.clone();
    let motion_edit = on_edit.clone();
    let key_edit = on_edit.clone();

    let capture = number_drag_area(
        move |event, window, cx| {
            if text_disabled
                || !window.is_window_active()
                || press_state.focus_handle(cx).is_focused(window)
            {
                return;
            }
            let input = press_state.read(cx);
            let value = field
                .parse(input.value().as_str())
                .unwrap_or_else(|| press_control.last_valid.get());
            let ticks = field.ticks();
            let limits = field.limits();
            *press_control.drag.borrow_mut() = Some(NumberDrag::new(
                event.position,
                value * ticks,
                field.speed() * ticks,
                Precision::Whole,
                *limits.start() * ticks..=*limits.end() * ticks,
            ));
            window.prevent_default();
            cx.stop_propagation();
        },
        move |event, inside, window, cx| {
            if text_disabled
                || !window.is_window_active()
                || event.pressed_button != Some(MouseButton::Left)
            {
                move_control.drag.borrow_mut().take();
                return;
            }
            let scale = window.scale_factor();
            let slow = event.modifiers
                == (Modifiers {
                    shift: true,
                    ..Modifiers::default()
                });
            let next = move_control
                .drag
                .borrow_mut()
                .as_mut()
                .and_then(|drag| drag.update(event.position, inside, slow, scale));
            if let Some(next) = next {
                set_numeric_value(
                    field,
                    field.scale_value(next, slow, scale),
                    &move_state,
                    &move_control,
                    &motion_edit,
                    window,
                    cx,
                );
            }
        },
        move |event, inside, window, cx| {
            let Some(drag) = release_control.drag.borrow_mut().take() else {
                return;
            };
            if text_disabled || !window.is_window_active() {
                return;
            }
            if drag.is_click(event.position, inside) {
                release_state.focus_handle(cx).focus(window, cx);
                release_state.update(cx, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        },
    );
    div()
        .id(label)
        .accessibility_id(label)
        .relative()
        .w(px(if matches!(field, NumericField::HintX | NumericField::HintY) {
            68.0
        } else {
            40.0
        }))
        .capture_key_down(move |event, window, cx| {
            if text_disabled
                || event.keystroke.modifiers != Modifiers::default()
                || !key_state.focus_handle(cx).is_focused(window)
                || key_state.read(cx).has_active_composition()
            {
                return;
            }
            let direction = match event.keystroke.key.as_str() {
                "up" => 1.0,
                "down" => -1.0,
                _ => return,
            };
            let value = field
                .parse(key_state.read(cx).value().as_str())
                .unwrap_or_else(|| key_control.last_valid.get());
            set_numeric_value(
                field,
                value + direction * field.speed(),
                &key_state,
                &key_control,
                &key_edit,
                window,
                cx,
            );
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            Styled::h(Input::new(state)
                .aria_label(label)
                .small()
                .px(px(5.0))
                .text_align(gpui::TextAlign::Center)
                .readonly(text_disabled), px(28.0)),
        )
        .child(capture)
        .into_any_element()
}

fn set_numeric_value(
    field: NumericField,
    value: f64,
    state: &Entity<InputState>,
    control: &NumericInteraction,
    on_edit: &EditHandler,
    window: &mut Window,
    cx: &mut App,
) {
    let value = field.normalize(value);
    let text = field.text(value);
    if state.read(cx).value().as_str() != text {
        state.update(cx, |input, cx| input.set_value(text, window, cx));
        control.last_valid.set(value);
        on_edit(field.edit(value), window, cx);
    }
}

fn rule(border: Hsla) -> Div {
    div().my_1().w_full().h(px(1.0)).bg(border)
}

fn input(
    state: &Entity<InputState>,
    label: &'static str,
    width: f32,
    disabled: bool,
) -> impl IntoElement {
    div().id(label).accessibility_id(label).w(px(width)).child(
        Input::new(state)
            .aria_label(label)
            .with_size(Size::Small)
            .readonly(disabled),
    )
}

fn check(
    id: &'static str,
    focus: &FocusHandle,
    label: &'static str,
    checked: bool,
    disabled: bool,
    edit: fn(bool) -> Edit,
    on_edit: &EditHandler,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> impl IntoElement {
    let on_edit = on_edit.clone();
    Checkbox::new(id)
        .track_focus(focus)
        .accessibility_label(label)
        .checked(checked)
        .disabled(disabled)
        .on_change(move |state, _, window, cx| {
            on_edit(edit(state == CheckboxState::Checked), window, cx)
        })
        .child(
            div()
                .flex()
                .items_center()
                .min_h(px(28.0))
                .gap(px(4.0))
                .child(
                    CheckboxIndicator::new()
                        .checked(checked)
                        .size(px(16.0))
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(appearance::to_hsla(palette.control_border))
                        .when(checked, |indicator| {
                            indicator
                                .bg(appearance::to_hsla(palette.control_fill))
                                .text_color(appearance::to_hsla(palette.primary_text))
                        })
                        .items_center()
                        .justify_center()
                        .child(if checked { "✓" } else { "" }),
                )
                .child(Label::new(label).id(label)),
        )
}

#[cfg(test)]
mod tests {
    use super::super::trail_color::{TrailColors, change_blending, queue_edit};
    use super::super::trail_channels::{channel_edit, channel_text};
    use crate::gpui_frontend::settings_color_picker::popup::copy::{copy_values, tests::ColorClipboard};
    use eframe::egui::style::NumericColorSpace::{GammaByte, Linear};
    use super::{Edit, MouseGestureSettings, NumericField, parse_color};
    use eframe::egui::ecolor::{Hsva, HsvaGamma};
    use multi_launcher::clipboard_modify::clipboard::ClipboardError;
    use std::collections::VecDeque;
    use crate::gpui_frontend::{
        note_editor::number_drag::{NumberDrag, Precision},
        point, px,
    };

    #[test]
    fn trail_popup_projects_stored_bytes_and_returns_premultiplied_channels() {
        let seed = [252, 72, 24, 128];
        let mut colors = TrailColors::default();
        assert_eq!(colors.project(seed).to_srgba_unmultiplied(), [251, 72, 24, 128]);
        let red = Hsva::from_srgb([255, 0, 0]);
        assert_eq!(colors.picked(Hsva { a: 0., ..red }), [0; 4]);
        assert_eq!(colors.picked(Hsva { a: 126. / 255., ..red }), [126, 0, 0, 126]);
        assert_eq!(colors.picked(red), [255, 0, 0, 255]);
        let mut settings = MouseGestureSettings::default();
        Edit::TrailColor(seed).apply(&mut settings);
        assert_eq!(settings.trail_color, seed);
    }

    #[test]
    fn trail_popup_quantized_black_resets_seed_hue_but_exact_gray_remembers_it() {
        let mut colors = TrailColors::default();
        let seed = colors.project([252, 72, 24, 128]);
        // Stock native replay on 275 px controls: alpha x=1, then x=136,
        // followed by a saturation/value click at (272, 5).
        let faint = colors.picked(Hsva { a: 1. / 275., ..seed });
        assert_eq!(faint, [1, 0, 0, 1]);
        let black = colors.picked(Hsva { a: 136. / 275., ..colors.project(faint) });
        assert_eq!(black, [0, 0, 0, 126]);
        let mut plane = HsvaGamma::from(colors.project(black));
        plane.s = 272. / 275.;
        plane.v = 1. - 5. / 275.;
        let picked = colors.picked(plane.into());
        assert_eq!(picked, [124, 13, 13, 126]);
        assert_eq!(colors.project(picked).to_srgba_unmultiplied(), [123, 12, 12, 126]);

        let mut gray = HsvaGamma::from(colors.project([128, 128, 128, 255]));
        gray.h = 2. / 3.;
        let unchanged = colors.picked(gray.into());
        assert_eq!(unchanged, [128, 128, 128, 255]);
        assert_eq!(colors.project(unchanged).h, gray.h);
    }

    #[test]
    fn trail_channels_clamp_ignore_noops_and_preserve_linear_alpha() {
        let mut colors = TrailColors::default();
        let seed = colors.project([252, 72, 24, 128]);
        assert_eq!(channel_text(GammaByte, seed), ["251", "72", "24", "128"]);
        assert_eq!(channel_text(Linear, seed), ["0.965", "0.064", "0.009", "0.502"]);
        for bad in ["", "-", "NaN", "inf", "1.2.3"] {
            assert!(channel_edit(Linear, seed, 0, bad).is_none());
        }
        assert!(channel_edit(GammaByte, seed, 0, "251").is_none());
        assert!(channel_edit(Linear, seed, 3, "0.502").is_none());
        assert_eq!(channel_edit(GammaByte, seed, 3, "999").unwrap().a, 1.);
        assert_eq!(channel_edit(Linear, seed, 3, "-1").unwrap().a, 0.);
        let linear = channel_edit(Linear, seed, 3, "0.333").unwrap();
        assert_eq!(linear.a, 0.333);
        assert_ne!(linear.a, 85. / 255.);
        assert_eq!(colors.picked(linear), eframe::egui::Color32::from(linear).to_array());
    }

    #[test]
    fn trail_linear_alpha_then_byte_blue_matches_stock_single_key_edits() {
        let mut colors = TrailColors::default();
        let seed = colors.project([252, 72, 24, 128]);
        let opaque = colors.picked(channel_edit(Linear, seed, 3, "1").unwrap());
        let projected = colors.project(opaque);
        assert_eq!(channel_text(GammaByte, projected), ["251", "72", "24", "255"]);
        let no_blue = channel_edit(GammaByte, projected, 2, "0").unwrap();
        assert_eq!(colors.picked(no_blue), [251, 72, 0, 255]);
    }

    #[test]
    fn trail_additive_reprojects_stored_bytes_through_the_transparent_cache_key() {
        let mut colors = TrailColors::default();
        let seed = colors.project([251, 72, 0, 255]);
        assert!(change_blending(seed, false).is_none());
        let additive = change_blending(seed, true).unwrap();
        assert_eq!(additive.a, -1.);
        let stored = colors.picked(additive);
        assert_eq!(stored, [251, 72, 0, 0]);
        assert_eq!(colors.project(stored), Hsva::default());

        let transparent = Hsva { a: 0., ..Hsva::from_srgb([251, 72, 24]) };
        assert!(change_blending(transparent, true).is_none());
        assert_eq!(colors.picked(transparent), [0; 4]);
        assert_eq!(colors.picked(additive), stored);
        assert_eq!(colors.project(stored).to_srgba_unmultiplied(), [251, 72, 24, 0]);
        assert_eq!(change_blending(additive, false), Some(seed));
    }

    #[test]
    fn trail_additive_rgb_edits_keep_signed_alpha_and_reject_alpha_edits() {
        let mut colors = TrailColors::default();
        let black = Hsva { a: -0.375, ..Hsva::default() };
        assert_eq!(colors.picked(black), [0; 4]);
        let projected = colors.project([0; 4]);
        assert_eq!(projected.a, -0.375);
        for space in [GammaByte, Linear] {
            assert!(channel_edit(space, projected, 3, "1").is_none());
        }
        let gamma = channel_edit(GammaByte, projected, 0, "192").unwrap();
        assert_eq!(gamma.a, projected.a);
        assert_eq!(colors.picked(gamma), [192, 0, 0, 0]);
        let linear = channel_edit(Linear, projected, 2, "1").unwrap();
        assert_eq!(linear.a, projected.a);
        assert_eq!(colors.picked(linear), [0, 0, 255, 0]);
        assert_eq!(change_blending(projected, false).unwrap().a, 0.375);
    }

    #[test]
    fn trail_copy_formats_projected_normal_and_additive_channels_without_reading() {
        let clipboard = ColorClipboard::default();
        let seed = TrailColors::default().project([252, 72, 24, 128]);
        let additive = change_blending(seed, true).unwrap();
        for (space, hsv) in [
            (GammaByte, seed),
            (Linear, seed),
            (GammaByte, additive),
            (Linear, additive),
            (GammaByte, Hsva { a: 0., ..seed }),
        ] {
            copy_values(&clipboard, space, hsv, &|| true).unwrap();
        }
        assert_eq!(clipboard.written.lock().unwrap().as_slice(), [
            "251, 72, 24, 128",
            "0.965, 0.064, 0.009, 0.502",
            "251, 72, 24",
            "0.965, 0.064, 0.009",
            "251, 72, 24, 0",
        ]);
    }

    #[test]
    fn trail_copy_rechecks_authority_after_acquisition_and_reports_failure() {
        let mut clipboard = ColorClipboard::default();
        let seed = Hsva::from_srgb([12, 34, 56]);
        let live = std::cell::Cell::new(true);
        let revoked = copy_values(&clipboard, GammaByte, seed, &|| live.replace(false));
        assert_eq!(revoked.unwrap_err(), "Action was superseded.");
        clipboard.fail = true;
        let failure = copy_values(&clipboard, Linear, seed, &|| true);
        assert_eq!(failure.unwrap_err(), format!("Could not copy: {}", ClipboardError::TimedOut));
        assert!(clipboard.written.lock().unwrap().is_empty());
    }

    #[test]
    fn trail_drag_coalesces_only_adjacent_colors() {
        let mut queue = VecDeque::new();
        for alpha in 0..=255 {
            queue_edit(&mut queue, Edit::TrailColor([1, 2, 3, alpha]));
        }
        queue_edit(&mut queue, Edit::TrailWidth(4.));
        queue_edit(&mut queue, Edit::TrailColor([0; 4]));
        assert!(matches!(
            queue.make_contiguous(),
            [
                Edit::TrailColor([1, 2, 3, 255]),
                Edit::TrailWidth(4.),
                Edit::TrailColor([0, 0, 0, 0])
            ]
        ));
    }

    #[test]
    fn gesture_settings_field_parsing_keeps_alpha_and_rejects_invalid_drafts() {
        assert_eq!(parse_color("#FF00807F"), Some([255, 0, 128, 127]));
        assert_eq!(parse_color("#FF0080"), None);
        assert_eq!(NumericField::HintX.parse("NaN"), None);
        assert_eq!(NumericField::HintY.parse("inf"), None);
    }

    #[test]
    fn gesture_settings_hint_offsets_keep_signed_values_and_independent_drag_ranges() {
        let mut settings = MouseGestureSettings::default();
        let original_width = settings.trail_width;
        for (field, raw, expected) in [
            (NumericField::HintX, "-12.5", -12.5),
            (NumericField::HintY, "250", 200.0),
            (NumericField::HintX, "-250", -200.0),
        ] {
            let value = field.parse(raw).unwrap();
            assert_eq!(value, expected);
            assert_eq!(field.text(value).parse::<f64>().unwrap(), expected);
            field.edit(value).apply(&mut settings);
        }
        assert_eq!(settings.hint_offset, (-200.0, 200.0));
        assert_eq!(settings.trail_width, original_width);

        let field = NumericField::HintY;
        let ticks = field.ticks();
        let mut drag = NumberDrag::new(
            point(px(0.0), px(0.0)),
            -10.0 * ticks,
            field.speed() * ticks,
            Precision::Whole,
            -200.0 * ticks..=200.0 * ticks,
        );
        let moved = drag.update(point(px(9.0), px(0.0)), false, true, 1.0).unwrap();
        let value = field.scale_value(moved, true, 1.0);
        assert!((-10.0..=-8.0).contains(&value));
        assert!(matches!(field.edit(value), Edit::HintY(v) if v == value as f32));
    }

    #[test]
    fn gesture_settings_numeric_fields_clamp_typed_values_and_keep_fractional_drag() {
        let width = NumericField::Width;
        let trail = NumericField::TrailInterval;
        let recognition = NumericField::RecognitionInterval;
        assert_eq!(width.text(2.0), "2.0");
        assert_eq!(
            width.parse("6.5").map(|value| width.text(value)).as_deref(),
            Some("6.5")
        );
        assert!(matches!(
            trail.parse("999").map(|value| trail.edit(value)),
            Some(Edit::TrailInterval(250))
        ));
        assert!(matches!(
            recognition.parse("1").map(|value| recognition.edit(value)),
            Some(Edit::RecognitionInterval(4))
        ));
        assert!(width.parse("NaN").is_none());

        let scale = width.ticks();
        let origin = point(px(0.0), px(0.0));
        let mut drag = NumberDrag::new(
            origin,
            2.0 * scale,
            width.speed() * scale,
            Precision::Whole,
            scale..=20.0 * scale,
        );
        let ticks = drag
            .update(point(px(9.0), px(0.0)), false, false, 1.0)
            .unwrap();
        let value = width.scale_value(ticks, false, 1.0);
        assert!((6.0..=7.0).contains(&value));
        assert_eq!(width.scale_value(650.0, false, 1.0), 6.5);
    }
}
