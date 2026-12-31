use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision};
use gpui_kit::HitboxBehavior;
mod tolerance;

const MAX_COUNT: u64 = multi_launcher::mkmacro::editor_mutation::MAX_REPEAT_BLOCK_COUNT as u64;
const MAX_DELAY: u64 = multi_launcher::mkmacro::MAX_DELAY_MS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    BlockRepeat,
    DelayFixed,
    DelayMinimum,
    DelayMaximum,
    StepRepeat,
    StepDelay,
    BindingNumber(usize),
    BindingX(usize),
    BindingY(usize),
    VariableNumber,
    VariableX,
    VariableY,
    VisualThreshold,
    Condition(u64, ConditionScalar),
    Mouse(super::mouse_numeric::MouseField),
    Action(super::action_numeric::ActionField),
}

#[derive(Clone, Copy)]
pub(super) struct IntegerSpec {
    pub(super) min: i128,
    pub(super) max: i128,
    pub(super) speed: f64,
}

impl IntegerSpec {
    pub(super) const fn new(min: i128, max: i128) -> Self { Self { min, max, speed: 0.25 } }

    fn parse(self, text: &str) -> Option<i128> {
        text.trim().parse::<i128>().ok().filter(|value| (self.min..=self.max).contains(value))
    }

    fn apply_delta(self, origin: i128, delta: f64) -> String {
        origin.saturating_add(delta.round() as i128).clamp(self.min, self.max).to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConditionScalar {
    Number,
    X,
    Y,
    Visual(super::condition::VisualScalar),
}

#[derive(Clone, Copy)]
pub(super) enum Style {
    Normal,
    Small28,
    Small24,
}

impl Field {
    fn binding_source(editor: &Editor, index: usize) -> Option<&multi_launcher::mkmacro::MkValueSource> {
        match &editor.payload {
            action_draft::Payload::CallMacro(call) => call.arguments.get(index).map(|b| &b.source),
            action_draft::Payload::Return(payload) => payload.outputs.get(index).map(|b| &b.source),
            _ => None,
        }
    }

    fn variable(self) -> bool {
        matches!(self, Self::VariableNumber | Self::VariableX | Self::VariableY)
    }

    fn epoch_current(self, issued: &Rc<()>, current: &Rc<()>) -> bool {
        !self.variable() || Rc::ptr_eq(issued, current)
    }

    fn action_epoch_current(self, issued: &Rc<()>, current: &Rc<()>) -> bool {
        !matches!(self, Self::Mouse(_) | Self::Action(_) | Self::Condition(_, ConditionScalar::Visual(_)))
            || Rc::ptr_eq(issued, current)
    }

    fn integer_spec(self) -> Option<IntegerSpec> {
        match self {
            Self::Mouse(field) => Some(field.integer_spec()),
            Self::Action(field) => Some(field.integer_spec()),
            Self::Condition(_, ConditionScalar::Visual(field)) => Some(field.integer_spec()),
            _ => None,
        }
    }

    fn fractional(self) -> bool {
        matches!(self, Self::BindingNumber(_) | Self::VariableNumber | Self::VisualThreshold
            | Self::Condition(_, ConditionScalar::Number))
    }

    fn axis(self) -> bool {
        matches!(self, Self::BindingX(_) | Self::BindingY(_) | Self::VariableX | Self::VariableY
            | Self::Condition(_, ConditionScalar::X | ConditionScalar::Y))
    }

    fn scalar_limits(self) -> std::ops::RangeInclusive<f64> {
        match self {
            Self::VisualThreshold => 0.01..=100.,
            field if field.fractional() => f64::MIN..=f64::MAX,
            field if field.axis() => f64::from(i32::MIN)..=f64::from(i32::MAX),
            _ => *self.limits().start() as f64..=*self.limits().end() as f64,
        }
    }

    fn scalar_value(self, text: &str) -> Option<f64> {
        if self.fractional() {
            return text.trim().parse::<f64>().ok().filter(|n| n.is_finite() && self.scalar_limits().contains(n));
        }
        if self.axis() {
            return text.trim().parse::<i32>().ok().map(f64::from);
        }
        number_value(text, self).map(|n| n as f64)
    }

    fn scalar_text(self, value: f64) -> String {
        let limits = self.scalar_limits();
        let value = value.clamp(*limits.start(), *limits.end());
        if self.fractional() {
            value.to_string()
        } else if self.axis() {
            (value.round() as i32).to_string()
        } else {
            (value as u64).to_string()
        }
    }

    fn scalar_step(self, text: &str, up: bool) -> Option<String> {
        if let Some(spec) = self.integer_spec() {
            let value = spec.parse(text)?;
            return Some((if up { value.saturating_add(1) } else { value.saturating_sub(1) })
                .clamp(spec.min, spec.max).to_string());
        }
        if !self.fractional() && !self.axis() {
            return step_number(text, self, up).map(|n| n.to_string());
        }
        let value = self.scalar_value(text)?;
        let next = value + if up { 1. } else { -1. };
        next.is_finite().then(|| self.scalar_text(next))
    }

    fn limits(self) -> std::ops::RangeInclusive<u64> {
        match self {
            Self::BlockRepeat | Self::StepRepeat => 1..=MAX_COUNT,
            _ => 0..=MAX_DELAY,
        }
    }

    fn index(self, editor: &Editor) -> Option<usize> {
        if !editor.has_common_fields() {
            return None;
        }
        let index = match (self, &editor.payload) {
            (Self::Mouse(field), _) => field.index(editor)?,
            (Self::Action(field), _) => field.index(editor)?,
            (Self::VisualThreshold, action_draft::Payload::VisualWait(_)) if editor.payload_field_count == 20 => 17,
            (Self::VariableNumber, action_draft::Payload::SetVariable { value: multi_launcher::mkmacro::MkValue::Number(_), .. }) => action_draft::VARIABLE_VALUE_FIELD,
            (Self::VariableX, action_draft::Payload::SetVariable { value: multi_launcher::mkmacro::MkValue::Point(_), .. }) => action_draft::VARIABLE_POINT_X_FIELD,
            (Self::VariableY, action_draft::Payload::SetVariable { value: multi_launcher::mkmacro::MkValue::Point(_), .. }) => action_draft::VARIABLE_POINT_Y_FIELD,
            (Self::BindingNumber(i), _) => {
                matches!(Self::binding_source(editor, i),
                    Some(multi_launcher::mkmacro::MkValueSource::Literal(multi_launcher::mkmacro::MkValue::Number(_))))
                    .then_some(i * 2)?
            }
            (Self::BindingX(i) | Self::BindingY(i), _) => {
                matches!(Self::binding_source(editor, i),
                    Some(multi_launcher::mkmacro::MkValueSource::Literal(multi_launcher::mkmacro::MkValue::Point(_))))
                    .then_some(i * 2 + if matches!(self, Self::BindingY(_)) { 1 } else { 0 })?
            }
            (Self::BlockRepeat, action_draft::Payload::Repeat(_)) => 0,
            (
                Self::DelayFixed,
                action_draft::Payload::Delay {
                    mode: MkDelayMode::Fixed,
                    ..
                },
            ) => 0,
            (
                Self::DelayMinimum,
                action_draft::Payload::Delay {
                    mode: MkDelayMode::RandomRange,
                    ..
                },
            ) => 1,
            (
                Self::DelayMaximum,
                action_draft::Payload::Delay {
                    mode: MkDelayMode::RandomRange,
                    ..
                },
            ) => 2,
            (Self::StepRepeat, _) => editor.payload_field_count + 1,
            (Self::StepDelay, _) => editor.payload_field_count + 2,
            _ => return None,
        };
        (index < editor.fields.len()).then_some(index)
    }

    fn input<'a>(self, editor: &'a Editor, cx: &App) -> Option<&'a Entity<InputState>> {
        if !editor.has_common_fields() { return None; }
        if let Self::Condition(node, scalar) = self {
            return editor.condition.as_ref()?.numeric_input(node, scalar, cx);
        }
        if let Self::Action(field) = self {
            if !field.visible(editor, cx) { return None; }
        }
        editor.fields.get(self.index(editor)?)
    }

    pub(super) fn for_index(editor: &Editor, index: usize) -> Option<Self> {
        [
            Self::DelayFixed,
            Self::DelayMinimum,
            Self::DelayMaximum,
            Self::StepRepeat,
            Self::StepDelay,
            Self::VisualThreshold,
        ]
        .into_iter()
        .find(|field| field.index(editor) == Some(index))
        .or_else(|| super::action_numeric::ActionField::for_index(editor, index).map(Self::Action))
    }
}

fn number_value(text: &str, field: Field) -> Option<u64> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|value| field.limits().contains(value))
}

fn step_number(text: &str, field: Field, up: bool) -> Option<u64> {
    let value = number_value(text, field)?;
    Some(if up {
        value.saturating_add(1).min(*field.limits().end())
    } else {
        value.saturating_sub(1).max(*field.limits().start())
    })
}

#[derive(Clone)]
struct Control {
    owner: WeakEntity<Pane>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    draft: EntityId,
    input: Entity<InputState>,
    field: Field,
    variable_epoch: Rc<()>,
    action_epoch: Rc<()>,
}

pub(super) struct NumericDrag {
    control: Control,
    motion: NumberDrag,
    integer_origin: Option<i128>,
    text: String,
    _activation: Subscription,
}

impl Control {
    fn same(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.receipt == other.receipt
            && self.draft == other.draft
            && self.input == other.input
            && self.field == other.field
            && self.field.epoch_current(&self.variable_epoch, &other.variable_epoch)
            && self.field.action_epoch_current(&self.action_epoch, &other.action_epoch)
    }

    fn current(&self, pane: &Pane, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        self.mount.is_current()
            && self.mount.matches(&pane.mount)
            && self.receipt == pane.receipt
            && pane.in_host(window)
            && pane.field_host == window.window_handle().window_id()
            && !pane.rehosting
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && pane.interactive(cx)
            && !pane.composing_editor_input(cx)
            && self.field.epoch_current(&self.variable_epoch, &pane.variable_value_epoch)
            && self.field.action_epoch_current(&self.action_epoch, &pane.mouse_numeric_epoch)
            && pane
                .native_host
                .is_none_or(|host| current_foreground_identity() == Some(host.identity))
            && pane.editor.as_ref().is_some_and(|editor| {
                editor.comment.entity_id() == self.draft && self.field.input(editor, cx) == Some(&self.input)
            })
    }

    fn fresh_press(&self, event: &MouseDownEvent, hit: bool, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |pane, cx| {
            // Each field retires its own previous gesture on any new press.
            if pane
                .numeric_drag
                .as_ref()
                .is_some_and(|drag| self.same(&drag.control))
            {
                pane.numeric_drag = None;
            }
            if !hit
                || !self.current(pane, window, cx)
                || self.input.focus_handle(cx).is_focused(window)
            {
                return;
            }
            let text = self.input.read(cx).value().to_string();
            let (value, speed, precision, limits, integer_origin) = if let Some(spec) = self.field.integer_spec() {
                let Some(origin) = spec.parse(&text) else { return; };
                // Drag relative to zero so even u64 values beyond f64's exact
                // integer range retain their original low bits.
                (0., spec.speed, Precision::Whole,
                    spec.min.saturating_sub(origin) as f64..=spec.max.saturating_sub(origin) as f64, Some(origin))
            } else {
                let Some(value) = self.field.scalar_value(&text) else { return; };
                (value, if self.field.fractional() { 1. } else { 0.25 },
                    if self.field.fractional() { Precision::Fractional } else { Precision::Whole },
                    self.field.scalar_limits(), None)
            };
            let activation = cx.observe_window_activation(window, |pane, window, cx| {
                if !window.is_window_active() {
                    pane.numeric_drag = None;
                    cx.notify();
                }
            });
            pane.numeric_drag = Some(NumericDrag {
                control: self.clone(),
                motion: NumberDrag::new(
                    event.position,
                    value,
                    speed,
                    precision,
                    limits,
                ),
                integer_origin,
                text,
                _activation: activation,
            });
            window.prevent_default();
            cx.stop_propagation();
        });
    }

    fn take_current(
        &self,
        pane: &mut Pane,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) -> Option<NumericDrag> {
        if !pane
            .numeric_drag
            .as_ref()
            .is_some_and(|drag| self.same(&drag.control))
        {
            return None;
        }
        let drag = pane.numeric_drag.take()?;
        (self.current(pane, window, cx) && self.input.read(cx).value().as_str() == drag.text)
            .then_some(drag)
    }

    fn motion(&self, event: &MouseMoveEvent, inside: bool, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |pane, cx| {
            let Some(mut drag) = self.take_current(pane, window, cx) else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            if let Some(value) = drag.motion.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            ) {
                let value = match (self.field.integer_spec(), drag.integer_origin) {
                    (Some(spec), Some(origin)) => spec.apply_delta(origin, value),
                    _ => self.field.scalar_text(value),
                };
                drag.text = value.clone();
                self.input
                    .update(cx, |input, cx| input.set_value(value, window, cx));
                cx.notify();
            }
            pane.numeric_drag = Some(drag);
        });
    }

    fn release(&self, event: &MouseUpEvent, inside: bool, window: &mut Window, app: &mut App) {
        let _ = self.owner.update(app, |pane, cx| {
            let Some(drag) = self.take_current(pane, window, cx) else {
                return;
            };
            if drag.motion.is_click(event.position, inside) {
                self.input.focus_handle(cx).focus(window, cx);
                self.input
                    .update(cx, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        });
    }
}

// Match the shared number drag hitbox while retiring a lost gesture on the next press.
fn numeric_drag_area(control: Control) -> impl IntoElement {
    let press = control.clone();
    let motion = control.clone();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            let press = press.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    press.fresh_press(
                        event,
                        hitbox.is_hovered_at(event.position, window),
                        window,
                        app,
                    );
                }
            });
            let motion = motion.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                if phase == DispatchPhase::Capture {
                    motion.motion(event, bounds.contains(&event.position), window, app);
                }
            });
            let release = control.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    release.release(event, bounds.contains(&event.position), window, app);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

impl Pane {
    pub(super) fn numeric_field(
        &self,
        field: Field,
        label: &'static str,
        compact: bool,
        disabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let Some(input) = field.input(editor, cx) else {
            return Empty.into_any_element();
        };
        let digits = input.read(cx).value().as_str().chars().take(11).count();
        self.scalar_input(field, label, if compact { 40. + 8. * digits.saturating_sub(3) as f32 } else { 100. },
            if compact { Style::Small28 } else { Style::Normal }, disabled, cx)
    }

    pub(super) fn scalar_input(
        &self, field: Field, label: &'static str, width: f32, style: Style,
        disabled: bool, cx: &Context<Self>,
    ) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let Some(input) = field.input(editor, cx) else { return Empty.into_any_element(); };
        let control = Control {
            owner: cx.weak_entity(),
            mount: self.mount.clone(),
            receipt: self.receipt,
            draft: editor.comment.entity_id(),
            input: input.clone(),
            field,
            variable_epoch: self.variable_value_epoch.clone(),
            action_epoch: self.mouse_numeric_epoch.clone(),
        };
        let keys = control.clone();
        let slider = tolerance::slider(&control, disabled);
        let input_element = Input::new(input).aria_label(label).disabled(disabled);
        let input_element = match style {
            Style::Normal => input_element,
            Style::Small28 => Styled::h(input_element.small().text_size(px(13.)), px(28.)),
            Style::Small24 => Styled::h(input_element.small().text_size(px(13.)), px(24.)),
        };
        let number = div()
            .relative()
            .w(px(if slider.is_some() { 76. } else { width }))
            .capture_key_down(cx.listener(move |pane, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers != Modifiers::default()
                    || !keys.input.focus_handle(cx).is_focused(window)
                    || !keys.current(pane, window, cx)
                {
                    return;
                }
                let up = match event.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    _ => return,
                };
                let Some(value) = field.scalar_step(keys.input.read(cx).value().as_str(), up)
                else {
                    return;
                };
                keys.input.update(cx, |input, cx| {
                    input.set_value(value, window, cx)
                });
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(input_element)
            .when(!disabled, |field| field.child(numeric_drag_area(control)));
        if let Some(slider) = slider {
            div().flex().items_center().gap_2().child(slider).child(number).into_any_element()
        } else {
            number.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ConditionScalar, Field, IntegerSpec, MAX_COUNT, MAX_DELAY, Rc, number_value, step_number};
    use super::super::mouse_numeric::MouseField;
    use super::super::action_draft::ClickTarget;

    #[test]
    fn numeric_steps_preserve_invalid_drafts_and_respect_each_limit() {
        for field in [Field::BlockRepeat, Field::StepRepeat] {
            assert_eq!(step_number("1", field, false), Some(1));
            assert_eq!(
                step_number(&MAX_COUNT.to_string(), field, true),
                Some(MAX_COUNT)
            );
            assert_eq!(step_number(" 42 ", field, true), Some(43));
            assert_eq!(number_value("0", field), None);
            assert_eq!(number_value("1000001", field), None);
        }
        for field in [
            Field::DelayFixed,
            Field::DelayMinimum,
            Field::DelayMaximum,
            Field::StepDelay,
        ] {
            assert_eq!(step_number("0", field, false), Some(0));
            assert_eq!(
                step_number(&MAX_DELAY.to_string(), field, true),
                Some(MAX_DELAY)
            );
            assert_eq!(step_number("0", field, true), Some(1));
            assert_eq!(number_value(&(MAX_DELAY + 1).to_string(), field), None);
        }
        for field in [Field::BlockRepeat, Field::StepDelay] {
            for text in ["", "-", "1.5", "999999999999999999999999"] {
                assert_eq!(step_number(text, field, true), None);
                assert_eq!(step_number(text, field, false), None);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn binding_scalars_preserve_fractional_numbers_signed_axes_and_invalid_text() {
        let number = Field::BindingNumber(0);
        assert_eq!(number.scalar_value("-1.25"), Some(-1.25));
        assert_eq!(number.scalar_step("-1.25", true).as_deref(), Some("-0.25"));
        assert_eq!(number.scalar_text(3.125), "3.125");
        for field in [Field::BindingX(1), Field::BindingY(1)] {
            assert_eq!(field.scalar_step("-2", true).as_deref(), Some("-1"));
            assert_eq!(field.scalar_step(&i32::MIN.to_string(), false), Some(i32::MIN.to_string()));
            assert_eq!(field.scalar_step(&i32::MAX.to_string(), true), Some(i32::MAX.to_string()));
            assert_eq!(field.scalar_value("1.5"), None);
        }
        for field in [number, Field::BindingX(0), Field::BindingY(0)] {
            for text in ["", "-", "NaN", "inf", "invalid"] {
                assert_eq!(field.scalar_step(text, true), None);
                assert_eq!(field.scalar_step(text, false), None);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn variable_and_condition_scalars_share_drag_and_arrow_value_rules() {
        for field in [Field::VariableNumber, Field::Condition(7, ConditionScalar::Number)] {
            assert!(field.fractional());
            assert_eq!(field.scalar_step("-1.25", true).as_deref(), Some("-0.25"));
            assert_eq!(field.scalar_step("3.125", false).as_deref(), Some("2.125"));
            for invalid in ["", "-", "NaN", "inf"] {
                assert!(field.scalar_step(invalid, true).is_none());
            }
        }
        for field in [Field::VariableX, Field::VariableY,
            Field::Condition(7, ConditionScalar::X), Field::Condition(7, ConditionScalar::Y)]
        {
            assert!(field.axis());
            assert_eq!(field.scalar_step("-2", true).as_deref(), Some("-1"));
            assert_eq!(field.scalar_step(&i32::MIN.to_string(), false), Some(i32::MIN.to_string()));
            assert_eq!(field.scalar_step(&i32::MAX.to_string(), true), Some(i32::MAX.to_string()));
            assert!(field.scalar_step("1.5", true).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn variable_type_round_trips_retire_old_numeric_controls() {
        let issued = Rc::new(());
        let replacement = Rc::new(());
        for field in [Field::VariableNumber, Field::VariableX, Field::VariableY] {
            assert!(field.epoch_current(&issued, &issued));
            assert!(!field.epoch_current(&issued, &replacement));
        }
        assert!(Field::Condition(7, ConditionScalar::Number).epoch_current(&issued, &replacement));
    }

    #[::core::prelude::v1::test]
    fn mouse_integer_steps_preserve_full_width_values_and_stock_bounds() {
        let id = Field::Mouse(MouseField::SearchId { start: 0 });
        let duration = Field::Mouse(MouseField::DragDuration);
        assert_eq!(duration.scalar_step("0", false).as_deref(), Some("0"));
        assert_eq!(id.scalar_step("0", true).as_deref(), Some("1"));
        assert_eq!(id.scalar_step("0", false).as_deref(), Some("0"));
        let nested = Field::Condition(7, ConditionScalar::Visual(super::super::condition::VisualScalar::PixelSearchId));
        assert_eq!(nested.scalar_step("0", true).as_deref(), Some("1"));
        for field in [id, duration] {
            assert_eq!(field.scalar_step("9007199254740993", true).as_deref(), Some("9007199254740994"));
            assert_eq!(field.scalar_step(&u64::MAX.to_string(), true), Some(u64::MAX.to_string()));
            for text in ["-1", "1.5", "18446744073709551616", "NaN"] {
                assert!(field.scalar_step(text, true).is_none());
            }
        }
        let coord = Field::Mouse(MouseField::Coordinate { start: 7, target: ClickTarget::Pixel, y: true });
        assert_eq!(coord.scalar_step(&i32::MIN.to_string(), false), Some(i32::MIN.to_string()));
        assert_eq!(coord.scalar_step(&i32::MAX.to_string(), true), Some(i32::MAX.to_string()));
        for (field, minimum, maximum) in [
            (Field::Mouse(MouseField::ClickCount), 1_u64, 1_000_000_u64),
            (Field::Mouse(MouseField::MoveDuration), 1, 86_400_000),
            (Field::Mouse(MouseField::ScrollNotches), 1, u64::from(multi_launcher::mkmacro::editor_mutation::MAX_MOUSE_SCROLL_NOTCHES)),
        ] {
            assert_eq!(field.scalar_step(&minimum.to_string(), false), Some(minimum.to_string()));
            assert_eq!(field.scalar_step(&maximum.to_string(), true), Some(maximum.to_string()));
            assert!(field.scalar_step("0", true).is_none());
            assert!(field.scalar_step(&(maximum + 1).to_string(), false).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn integer_drag_uses_exact_origin_and_clamps_without_float_conversion() {
        let wide = IntegerSpec::new(0, i128::from(u64::MAX));
        let origin = wide.parse("9007199254740993").unwrap();
        assert_eq!(wide.speed, 0.25);
        assert_eq!(wide.apply_delta(origin, 1.), "9007199254740994");
        assert_eq!(wide.apply_delta(i128::from(u64::MAX), 1.), u64::MAX.to_string());
        assert_eq!(wide.apply_delta(0, -1.), "0");
        let signed = IntegerSpec::new(i128::from(i32::MIN), i128::from(i32::MAX));
        assert_eq!(signed.apply_delta(-10, 2.), "-8");
        assert_eq!(signed.apply_delta(i128::from(i32::MIN), -1.), i32::MIN.to_string());
    }

    #[::core::prelude::v1::test]
    fn visual_threshold_bounds_and_action_epochs_are_preserved() {
        let threshold = Field::VisualThreshold;
        assert!(threshold.fractional());
        assert_eq!(threshold.scalar_value("0.01"), Some(0.01));
        assert_eq!(threshold.scalar_value("100"), Some(100.));
        assert_eq!(threshold.scalar_step("99.5", true).as_deref(), Some("100"));
        assert_eq!(threshold.scalar_step("0.01", false).as_deref(), Some("0.01"));
        for value in ["0", "100.01", "NaN", "inf", "-"] {
            assert!(threshold.scalar_step(value, true).is_none());
        }
        let issued = Rc::new(());
        let replacement = Rc::new(());
        for field in [Field::Mouse(MouseField::ClickCount), Field::Mouse(MouseField::MoveDuration)] {
            assert!(field.action_epoch_current(&issued, &issued));
            assert!(!field.action_epoch_current(&issued, &replacement));
        }
    }
}
