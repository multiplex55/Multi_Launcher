//! GPUI presentation for the MkMacro recorder settings menu.
//!
//! The Manager owns the canonical recorder settings, slider entities, section
//! disclosure state and edit admission. This module renders a snapshot and
//! returns typed edits so that the Manager can update its existing draft.

use std::{ops::RangeInclusive, rc::Rc};

use super::gpui::{
    AnyElement, App, FocusHandle, IntoElement, ParentElement, ScrollHandle, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::{
    InteractiveElement, StatefulInteractiveElement,
    base::{
        Checkbox, CheckboxIndicator, CheckboxState, Disableable as _, Slider, SliderIndicator,
        SliderThumb, SliderTrack,
    },
    component::{
        Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        input::{Input, InputState},
        label::Label,
        radio::{Radio, RadioGroup},
        scroll::ScrollableElement as _,
        slider::{SliderEvent, SliderState, SliderValue},
    },
};
use multi_launcher::{
    gui::theme::SemanticPalette,
    mkmacro::{
        MkRecorderSettings, MovementMode, REPEATED_CLICK_MINIMUM_MAX, REPEATED_CLICK_MINIMUM_MIN,
    },
};

use crate::gpui_frontend::appearance;

pub(super) type EditHandler = Rc<dyn Fn(Edit, &mut Window, &mut App)>;
pub(super) type SectionHandler = Rc<dyn Fn(Section, bool, &mut Window, &mut App)>;

const COMPACT_CONTENT_WIDTH: f32 = 130.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Keyboard,
    Input,
    MouseMovement,
    Timing,
    WindowContext,
    SmartCleanup,
    RecorderHotkeys,
    Advanced,
}

impl Section {
    const ALL: [Self; 8] = [
        Self::Keyboard,
        Self::Input,
        Self::MouseMovement,
        Self::Timing,
        Self::WindowContext,
        Self::SmartCleanup,
        Self::RecorderHotkeys,
        Self::Advanced,
    ];

    fn content_width(self) -> f32 {
        match self {
            Self::Keyboard | Self::Input => COMPACT_CONTENT_WIDTH,
            Self::MouseMovement | Self::Timing | Self::SmartCleanup | Self::Advanced => 314.0,
            Self::WindowContext => 240.0,
            Self::RecorderHotkeys => 286.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Sections {
    keyboard: bool,
    input: bool,
    mouse_movement: bool,
    timing: bool,
    window_context: bool,
    smart_cleanup: bool,
    recorder_hotkeys: bool,
    advanced: bool,
}

impl Sections {
    pub(super) fn is_open(self, section: Section) -> bool {
        match section {
            Section::Keyboard => self.keyboard,
            Section::Input => self.input,
            Section::MouseMovement => self.mouse_movement,
            Section::Timing => self.timing,
            Section::WindowContext => self.window_context,
            Section::SmartCleanup => self.smart_cleanup,
            Section::RecorderHotkeys => self.recorder_hotkeys,
            Section::Advanced => self.advanced,
        }
    }

    pub(super) fn with_open(mut self, section: Section, open: bool) -> Self {
        match section {
            Section::Keyboard => self.keyboard = open,
            Section::Input => self.input = open,
            Section::MouseMovement => self.mouse_movement = open,
            Section::Timing => self.timing = open,
            Section::WindowContext => self.window_context = open,
            Section::SmartCleanup => self.smart_cleanup = open,
            Section::RecorderHotkeys => self.recorder_hotkeys = open,
            Section::Advanced => self.advanced = open,
        }
        self
    }

    fn content_width(self) -> f32 {
        Section::ALL
            .into_iter()
            .filter(|section| self.is_open(*section))
            .map(Section::content_width)
            .fold(COMPACT_CONTENT_WIDTH, f32::max)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    RecordKeyboard(bool),
    RecordMouseButtons(bool),
    RecordMouseWheel(bool),
    RecordInjectedInput(bool),
    MovementMode(MovementMode),
    MovementDistancePx(i32),
    MovementIntervalMs(u64),
    ClickMaxMs(u64),
    ClickDistancePx(i32),
    MultiClickMs(u64),
    MinimumIdleDelayMs(u64),
    DelayRoundingMs(u64),
    KeyTapMaxMs(u64),
    TextRunGapMs(u64),
    RecordWindowContext(bool),
    DetectApplicationLaunches(bool),
    InspectClickedControls(bool),
    SmartKeyboardCleanup(bool),
    SmartMouseCleanup(bool),
    SmartWindowCleanup(bool),
    SmartRepeatedClickCleanup(bool),
    RepeatedClickMinimum(u32),
    RepeatedClickIntervalToleranceMs(u64),
    CaptureTextPasteForFreezeSuggestion(bool),
}

impl Edit {
    /// Applies one recorder option to the canonical Manager draft.
    pub(super) fn apply(self, settings: &mut MkRecorderSettings) -> bool {
        let before = settings.clone();
        match self {
            Self::RecordKeyboard(value) => settings.record_keyboard = value,
            Self::RecordMouseButtons(value) => settings.record_mouse_buttons = value,
            Self::RecordMouseWheel(value) => settings.record_mouse_wheel = value,
            Self::RecordInjectedInput(value) => settings.record_injected_input = value,
            Self::MovementMode(value) => settings.movement_mode = value,
            Self::MovementDistancePx(value) => settings.movement_distance_px = value,
            Self::MovementIntervalMs(value) => settings.movement_interval_ms = value,
            Self::ClickMaxMs(value) => settings.click_max_ms = value,
            Self::ClickDistancePx(value) => settings.click_distance_px = value,
            Self::MultiClickMs(value) => settings.multi_click_ms = value,
            Self::MinimumIdleDelayMs(value) => settings.minimum_idle_delay_ms = value,
            Self::DelayRoundingMs(value) => settings.delay_rounding_ms = value,
            Self::KeyTapMaxMs(value) => settings.key_tap_max_ms = value,
            Self::TextRunGapMs(value) => settings.text_run_gap_ms = value,
            Self::RecordWindowContext(value) => settings.record_window_context = value,
            Self::DetectApplicationLaunches(value) => settings.detect_application_launches = value,
            Self::InspectClickedControls(value) => settings.inspect_clicked_controls = value,
            Self::SmartKeyboardCleanup(value) => settings.smart_keyboard_cleanup = value,
            Self::SmartMouseCleanup(value) => settings.smart_mouse_cleanup = value,
            Self::SmartWindowCleanup(value) => settings.smart_window_cleanup = value,
            Self::SmartRepeatedClickCleanup(value) => {
                settings.smart_repeated_click_cleanup = value;
            }
            Self::RepeatedClickMinimum(value) => settings.repeated_click_minimum = value,
            Self::RepeatedClickIntervalToleranceMs(value) => {
                settings.repeated_click_interval_tolerance_ms = value;
            }
            Self::CaptureTextPasteForFreezeSuggestion(value) => {
                settings.capture_text_paste_for_freeze_suggestion = value;
            }
        }
        settings.clamp();
        *settings != before
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NumericField {
    MovementDistance,
    MovementInterval,
    ClickMax,
    ClickDistance,
    MultiClick,
    MinimumIdleDelay,
    DelayRounding,
    KeyTapMax,
    TextRunGap,
    RepeatedClickMinimum,
    RepeatedClickTolerance,
}

impl NumericField {
    pub(super) const ALL: [Self; 11] = [
        Self::MovementDistance,
        Self::MovementInterval,
        Self::ClickMax,
        Self::ClickDistance,
        Self::MultiClick,
        Self::MinimumIdleDelay,
        Self::DelayRounding,
        Self::KeyTapMax,
        Self::TextRunGap,
        Self::RepeatedClickMinimum,
        Self::RepeatedClickTolerance,
    ];

    pub(super) fn range(self) -> RangeInclusive<f32> {
        let (min, max) = match self {
            Self::MovementDistance => (1.0, 500.0),
            Self::MovementInterval => (1.0, 5_000.0),
            Self::ClickMax => (1.0, 10_000.0),
            Self::ClickDistance => (0.0, 100.0),
            Self::MultiClick => (1.0, 5_000.0),
            Self::MinimumIdleDelay => (0.0, 60_000.0),
            Self::DelayRounding => (1.0, 10_000.0),
            Self::KeyTapMax => (1.0, 10_000.0),
            Self::TextRunGap => (1.0, 60_000.0),
            Self::RepeatedClickMinimum => (
                REPEATED_CLICK_MINIMUM_MIN as f32,
                REPEATED_CLICK_MINIMUM_MAX as f32,
            ),
            Self::RepeatedClickTolerance => (0.0, 10_000.0),
        };
        min..=max
    }

    pub(super) fn current(self, settings: &MkRecorderSettings) -> f32 {
        match self {
            Self::MovementDistance => settings.movement_distance_px as f32,
            Self::MovementInterval => settings.movement_interval_ms as f32,
            Self::ClickMax => settings.click_max_ms as f32,
            Self::ClickDistance => settings.click_distance_px as f32,
            Self::MultiClick => settings.multi_click_ms as f32,
            Self::MinimumIdleDelay => settings.minimum_idle_delay_ms as f32,
            Self::DelayRounding => settings.delay_rounding_ms as f32,
            Self::KeyTapMax => settings.key_tap_max_ms as f32,
            Self::TextRunGap => settings.text_run_gap_ms as f32,
            Self::RepeatedClickMinimum => settings.repeated_click_minimum as f32,
            Self::RepeatedClickTolerance => settings.repeated_click_interval_tolerance_ms as f32,
        }
    }

    pub(super) fn edit(self, value: f32) -> Edit {
        let range = self.range();
        let value = if value.is_finite() {
            value.clamp(*range.start(), *range.end())
        } else {
            *range.start()
        };
        let rounded = value.round();
        match self {
            Self::MovementDistance => Edit::MovementDistancePx(rounded as i32),
            Self::MovementInterval => Edit::MovementIntervalMs(rounded as u64),
            Self::ClickMax => Edit::ClickMaxMs(rounded as u64),
            Self::ClickDistance => Edit::ClickDistancePx(rounded as i32),
            Self::MultiClick => Edit::MultiClickMs(rounded as u64),
            Self::MinimumIdleDelay => Edit::MinimumIdleDelayMs(rounded as u64),
            Self::DelayRounding => Edit::DelayRoundingMs(rounded as u64),
            Self::KeyTapMax => Edit::KeyTapMaxMs(rounded as u64),
            Self::TextRunGap => Edit::TextRunGapMs(rounded as u64),
            Self::RepeatedClickMinimum => Edit::RepeatedClickMinimum(rounded as u32),
            Self::RepeatedClickTolerance => Edit::RepeatedClickIntervalToleranceMs(rounded as u64),
        }
    }

    pub(super) fn parse(self, text: &str) -> Option<Edit> {
        let normalized = text.trim().replace('−', "-");
        let value = normalized.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        let range = self.range();
        Some(self.edit(value.clamp(f64::from(*range.start()), f64::from(*range.end())) as f32))
    }

    fn label(self) -> &'static str {
        match self {
            Self::MovementDistance => "Distance (px)",
            Self::MovementInterval => "Interval (ms)",
            Self::ClickMax => "Click max (ms)",
            Self::ClickDistance => "Click distance (px)",
            Self::MultiClick => "Multi-click (ms)",
            Self::MinimumIdleDelay => "Minimum idle delay (ms)",
            Self::DelayRounding => "Delay rounding (ms)",
            Self::KeyTapMax => "Key tap max (ms)",
            Self::TextRunGap => "Text run gap (ms)",
            Self::RepeatedClickMinimum => "Repeat minimum",
            Self::RepeatedClickTolerance => "Interval tolerance (ms)",
        }
    }

    pub(super) fn disabled_when(self, settings: &MkRecorderSettings) -> bool {
        !matches!(settings.movement_mode, MovementMode::SampledMovement)
            && matches!(self, Self::MovementDistance | Self::MovementInterval)
    }
}

pub(super) fn slider_edit(field: NumericField, event: &SliderEvent) -> Option<Edit> {
    match event {
        SliderEvent::Change(SliderValue::Single(value))
        | SliderEvent::Release(SliderValue::Single(value)) => Some(field.edit(*value)),
        SliderEvent::Change(SliderValue::Range(_, _))
        | SliderEvent::Release(SliderValue::Range(_, _)) => None,
    }
}

#[derive(Clone)]
pub(super) struct SliderBinding {
    pub(super) state: super::gpui::Entity<SliderState>,
    pub(super) focus: FocusHandle,
    pub(super) input: super::gpui::Entity<InputState>,
}

#[derive(Clone)]
pub(super) struct NumericControls {
    pub(super) movement_distance: SliderBinding,
    pub(super) movement_interval: SliderBinding,
    pub(super) click_max: SliderBinding,
    pub(super) click_distance: SliderBinding,
    pub(super) multi_click: SliderBinding,
    pub(super) minimum_idle_delay: SliderBinding,
    pub(super) delay_rounding: SliderBinding,
    pub(super) key_tap_max: SliderBinding,
    pub(super) text_run_gap: SliderBinding,
    pub(super) repeated_click_minimum: SliderBinding,
    pub(super) repeated_click_tolerance: SliderBinding,
}

impl NumericControls {
    pub(super) fn binding(&self, field: NumericField) -> &SliderBinding {
        match field {
            NumericField::MovementDistance => &self.movement_distance,
            NumericField::MovementInterval => &self.movement_interval,
            NumericField::ClickMax => &self.click_max,
            NumericField::ClickDistance => &self.click_distance,
            NumericField::MultiClick => &self.multi_click,
            NumericField::MinimumIdleDelay => &self.minimum_idle_delay,
            NumericField::DelayRounding => &self.delay_rounding,
            NumericField::KeyTapMax => &self.key_tap_max,
            NumericField::TextRunGap => &self.text_run_gap,
            NumericField::RepeatedClickMinimum => &self.repeated_click_minimum,
            NumericField::RepeatedClickTolerance => &self.repeated_click_tolerance,
        }
    }
}

pub(super) type HotkeyRows = Rc<dyn Fn(bool, &App) -> [AnyElement; 3]>;

pub(super) fn render(
    settings: &MkRecorderSettings,
    sections: Sections,
    sliders: &NumericControls,
    focus: &FocusHandle,
    scroll: &ScrollHandle,
    hotkeys: HotkeyRows,
    disabled: bool,
    on_edit: EditHandler,
    on_section: SectionHandler,
    cx: &App,
) -> AnyElement {
    let palette = appearance::current(cx).palette;
    let [record_toggle, pause_resume, marker] = hotkeys(disabled, cx);
    let mut controls = div()
        .id("mkmacro-recorder-options")
        .track_focus(focus)
        .flex()
        .flex_col()
        .gap(px(0.0))
        .min_h(px(0.0))
        .max_h(px(480.0))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .vertical_scrollbar(scroll)
        .w(px(sections.content_width()));

    controls = controls
        .child(section(
            Section::Keyboard,
            "Keyboard",
            sections.keyboard,
            disabled,
            checkbox(
                "mkmacro-recorder-keyboard",
                "Keyboard",
                settings.record_keyboard,
                disabled,
                Edit::RecordKeyboard,
                &on_edit,
                palette,
            ),
            &on_section,
        ))
        .child(section(
            Section::Input,
            "Input",
            sections.input,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(checkbox(
                    "mkmacro-recorder-mouse-buttons",
                    "Mouse buttons",
                    settings.record_mouse_buttons,
                    disabled,
                    Edit::RecordMouseButtons,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-mouse-wheel",
                    "Mouse wheel",
                    settings.record_mouse_wheel,
                    disabled,
                    Edit::RecordMouseWheel,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-injected-input",
                    "Injected input",
                    settings.record_injected_input,
                    disabled,
                    Edit::RecordInjectedInput,
                    &on_edit,
                    palette,
                )),
            &on_section,
        ))
        .child(section(
            Section::MouseMovement,
            "Mouse Movement",
            sections.mouse_movement,
            disabled,
            mouse_movement(settings, sliders, disabled, on_edit.clone(), cx),
            &on_section,
        ))
        .child(section(
            Section::Timing,
            "Timing",
            sections.timing,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(numeric_row(
                    NumericField::MinimumIdleDelay,
                    sliders,
                    settings,
                    disabled,
                    cx,
                ))
                .child(numeric_row(
                    NumericField::DelayRounding,
                    sliders,
                    settings,
                    disabled,
                    cx,
                ))
                .child(numeric_row(
                    NumericField::KeyTapMax,
                    sliders,
                    settings,
                    disabled,
                    cx,
                ))
                .child(numeric_row(
                    NumericField::TextRunGap,
                    sliders,
                    settings,
                    disabled,
                    cx,
                )),
            &on_section,
        ))
        .child(section(
            Section::WindowContext,
            "Window Context",
            sections.window_context,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(checkbox(
                    "mkmacro-recorder-window-context",
                    "Record active and target windows",
                    settings.record_window_context,
                    disabled,
                    Edit::RecordWindowContext,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-detect-launches",
                    "Detect application launches",
                    settings.detect_application_launches,
                    disabled,
                    Edit::DetectApplicationLaunches,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-inspect-controls",
                    "Inspect clicked controls",
                    settings.inspect_clicked_controls,
                    disabled,
                    Edit::InspectClickedControls,
                    &on_edit,
                    palette,
                )),
            &on_section,
        ))
        .child(section(
            Section::SmartCleanup,
            "Smart Cleanup",
            sections.smart_cleanup,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(checkbox(
                    "mkmacro-recorder-smart-keyboard",
                    "Keyboard cleanup",
                    settings.smart_keyboard_cleanup,
                    disabled,
                    Edit::SmartKeyboardCleanup,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-smart-mouse",
                    "Mouse cleanup",
                    settings.smart_mouse_cleanup,
                    disabled,
                    Edit::SmartMouseCleanup,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-smart-window",
                    "Window cleanup",
                    settings.smart_window_cleanup,
                    disabled,
                    Edit::SmartWindowCleanup,
                    &on_edit,
                    palette,
                ))
                .child(checkbox(
                    "mkmacro-recorder-smart-repeat-click",
                    "Repeated-click cleanup",
                    settings.smart_repeated_click_cleanup,
                    disabled,
                    Edit::SmartRepeatedClickCleanup,
                    &on_edit,
                    palette,
                ))
                .child(numeric_row(
                    NumericField::RepeatedClickMinimum,
                    sliders,
                    settings,
                    disabled,
                    cx,
                ))
                .child(numeric_row(
                    NumericField::RepeatedClickTolerance,
                    sliders,
                    settings,
                    disabled,
                    cx,
                )),
            &on_section,
        ))
        .child(section(
            Section::RecorderHotkeys,
            "Recorder Hotkeys",
            sections.recorder_hotkeys,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(record_toggle)
                .child(pause_resume)
                .child(marker),
            &on_section,
        ))
        .child(section(
            Section::Advanced,
            "Advanced",
            sections.advanced,
            disabled,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(checkbox(
                    "mkmacro-recorder-capture-paste",
                    "Capture paste for freeze suggestion",
                    settings.capture_text_paste_for_freeze_suggestion,
                    disabled,
                    Edit::CaptureTextPasteForFreezeSuggestion,
                    &on_edit,
                    palette,
                ))
                .child(
                    Label::new(
                        "Clipboard observations are transient and clear when Review closes.",
                    )
                    .id("mkmacro-recorder-paste-note")
                    .text_sm(),
                ),
            &on_section,
        ));

    let chrome = appearance::current(cx);
    controls
        .text_size(px(chrome.metrics.body_text_size * (13.0 / 14.0)))
        .into_any_element()
}

fn mouse_movement(
    settings: &MkRecorderSettings,
    sliders: &NumericControls,
    disabled: bool,
    on_edit: EditHandler,
    cx: &App,
) -> AnyElement {
    const MODES: [(MovementMode, &str); 4] = [
        (MovementMode::Off, "Off"),
        (MovementMode::ClicksOnly, "Clicks Only"),
        (MovementMode::SampledMovement, "Sampled Movement"),
        (MovementMode::DetailedMovement, "Detailed Movement"),
    ];
    let selected = MODES
        .iter()
        .position(|(mode, _)| *mode == settings.movement_mode);
    let mode_group = RadioGroup::vertical("mkmacro-recorder-movement-mode").children(
        MODES.iter().enumerate().map(|(index, (mode, label))| {
            let checked = selected == Some(index);
            let mode = *mode;
            let on_edit = on_edit.clone();
            Radio::new(format!("mkmacro-recorder-movement-mode-{index}"))
                .accessibility_label(*label)
                .checked(checked)
                .disabled(disabled)
                .on_change(move |_, window, cx| on_edit(Edit::MovementMode(mode), window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .min_h(px(26.0))
                        .child(
                            Label::new(if checked { "◉" } else { "○" })
                                .id(format!("mkmacro-recorder-mode-marker-{index}")),
                        )
                        .child(
                            Label::new(*label).id(format!("mkmacro-recorder-mode-label-{index}")),
                        ),
                )
        }),
    );

    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(mode_group)
        .child(numeric_row(
            NumericField::MovementDistance,
            sliders,
            settings,
            disabled,
            cx,
        ))
        .child(numeric_row(
            NumericField::MovementInterval,
            sliders,
            settings,
            disabled,
            cx,
        ))
        .child(numeric_row(
            NumericField::ClickMax,
            sliders,
            settings,
            disabled,
            cx,
        ))
        .child(numeric_row(
            NumericField::ClickDistance,
            sliders,
            settings,
            disabled,
            cx,
        ))
        .child(numeric_row(
            NumericField::MultiClick,
            sliders,
            settings,
            disabled,
            cx,
        ))
        .into_any_element()
}

fn numeric_row(
    field: NumericField,
    sliders: &NumericControls,
    settings: &MkRecorderSettings,
    disabled: bool,
    cx: &App,
) -> AnyElement {
    let binding = sliders.binding(field);
    let min = *field.range().start();
    let max = *field.range().end();
    let palette = appearance::current(cx).palette;
    let track_color = appearance::to_hsla(palette.control_border);
    let fill_color = appearance::to_hsla(palette.control_fill);
    let thumb_color = appearance::to_hsla(palette.accent);
    let disabled = disabled || field.disabled_when(settings);
    let progress = super::gpui::relative(binding.state.read(cx).percentage().end);
    let element = Slider::new(&binding.state)
        .track_focus(&binding.focus)
        .accessibility_label(field.label())
        .disabled(disabled)
        .w(px(142.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .child(
            SliderTrack::new(&binding.state)
                .disabled(disabled)
                .w_full()
                .h(px(24.0))
                .flex()
                .items_center()
                .child(
                    SliderIndicator::new(&binding.state)
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .rounded(px(4.0))
                        .bg(track_color)
                        .child(
                            SliderThumb::new(&binding.state)
                                .absolute()
                                .left(progress)
                                .top(px(-7.0))
                                .ml(px(-8.0))
                                .w(px(16.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(thumb_color)
                                .bg(fill_color),
                        ),
                ),
        );

    div()
        .id(format!("mkmacro-recorder-range-{field:?}"))
        .flex()
        .flex_wrap()
        .flex_col()
        .items_start()
        .gap(px(2.0))
        .child(Label::new(field.label()).text_sm())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(element)
                .child(
                    Input::new(&binding.input)
                        .aria_label(format!(
                            "{} ({} to {})",
                            field.label(),
                            min as u32,
                            max as u32
                        ))
                        .with_size(Size::Small)
                        .w(px(76.0))
                        .disabled(disabled),
                )
                .child(Label::new(format!("{min:.0}–{max:.0}")).text_xs()),
        )
        .into_any_element()
}

fn checkbox(
    id: &'static str,
    label: &'static str,
    checked: bool,
    disabled: bool,
    edit: fn(bool) -> Edit,
    on_edit: &EditHandler,
    palette: SemanticPalette,
) -> AnyElement {
    let on_edit = on_edit.clone();
    let ring = appearance::to_hsla(palette.focus);
    Checkbox::new(id)
        .accessibility_label(label)
        .checked(checked)
        .disabled(disabled)
        .rounded(px(3.0))
        .border_1()
        .border_color(super::gpui::transparent_black())
        .focus_visible(move |style| style.border_color(ring))
        .on_change(move |state, _, window, cx| {
            on_edit(edit(state == CheckboxState::Checked), window, cx)
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .min_h(px(28.0))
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
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if checked { "✓" } else { "" }),
                )
                .child(Label::new(label).id(format!("{id}-caption"))),
        )
        .into_any_element()
}

fn section(
    section: Section,
    label: &'static str,
    open: bool,
    disabled: bool,
    content: impl IntoElement,
    on_section: &SectionHandler,
) -> AnyElement {
    let on_section = on_section.clone();
    let id = section_id(section);
    let disclosure = if open { "▼" } else { "▶" };
    let header = Button::new(format!("mkmacro-recorder-section-{id}"))
        .small()
        .ghost()
        .w_full()
        .h(px(32.0))
        .px(px(0.0))
        .disabled(disabled)
        .accessibility_label(label)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_start()
                .gap(px(4.0))
                .child(
                    Label::new(disclosure)
                        .id(format!("mkmacro-recorder-section-disclosure-{id}"))
                        .text_xs(),
                )
                .child(
                    Label::new(label)
                        .id(format!("mkmacro-recorder-section-label-{id}"))
                        .text_sm(),
                ),
        )
        .on_click(move |_, window, cx| on_section(section, !open, window, cx));

    div()
        .id(format!("mkmacro-recorder-section-container-{id}"))
        .flex()
        .flex_col()
        .gap_0()
        .child(header)
        .when(open, |section| {
            section.child(div().flex().flex_col().gap_1().pl(px(16.0)).child(content))
        })
        .into_any_element()
}

fn section_id(section: Section) -> &'static str {
    match section {
        Section::Keyboard => "keyboard",
        Section::Input => "input",
        Section::MouseMovement => "mouse-movement",
        Section::Timing => "timing",
        Section::WindowContext => "window-context",
        Section::SmartCleanup => "smart-cleanup",
        Section::RecorderHotkeys => "recorder-hotkeys",
        Section::Advanced => "advanced",
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, MkRecorderSettings, MovementMode, NumericField, Section, Sections};

    #[test]
    fn numeric_editor_clamps_typed_values_to_each_stock_range() {
        for field in NumericField::ALL {
            let range = field.range();
            let minimum = *range.start();
            let maximum = *range.end();

            let mut below_minimum = MkRecorderSettings::default();
            let edit = field.parse("-100000").unwrap();
            edit.apply(&mut below_minimum);
            assert_eq!(field.current(&below_minimum), minimum);

            let mut above_maximum = MkRecorderSettings::default();
            let edit = field.parse("1000000").unwrap();
            assert!(edit.apply(&mut above_maximum));
            assert_eq!(field.current(&above_maximum), maximum);
        }
    }

    #[test]
    fn numeric_editor_preserves_zero_idle_delay_and_rejects_invalid_text() {
        let mut settings = MkRecorderSettings::default();
        assert!(Edit::MinimumIdleDelayMs(0).apply(&mut settings));
        assert_eq!(settings.minimum_idle_delay_ms, 0);

        assert!(NumericField::MovementDistance.parse("invalid").is_none());
        assert!(NumericField::MovementDistance.parse("NaN").is_none());
    }

    #[test]
    fn movement_numeric_fields_follow_the_current_mode() {
        let mut settings = MkRecorderSettings::default();
        assert!(!NumericField::MovementDistance.disabled_when(&settings));
        assert!(!NumericField::MovementInterval.disabled_when(&settings));

        settings.movement_mode = MovementMode::ClicksOnly;
        assert!(NumericField::MovementDistance.disabled_when(&settings));
        assert!(NumericField::MovementInterval.disabled_when(&settings));
        assert!(!NumericField::ClickMax.disabled_when(&settings));
    }

    #[test]
    fn option_menu_width_tracks_the_expanded_content() {
        let collapsed = Sections::default();
        assert_eq!(collapsed.content_width(), 130.0);

        let keyboard = collapsed.with_open(Section::Keyboard, true);
        assert_eq!(keyboard.content_width(), collapsed.content_width());

        let timing = collapsed.with_open(Section::Timing, true);
        assert_eq!(timing.content_width(), 314.0);
    }
}
