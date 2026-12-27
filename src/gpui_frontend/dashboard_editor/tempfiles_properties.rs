//! Numeric Tempfiles settings belong to the selected checked Dashboard draft.
use super::jump::TempfilesControl;
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::TempfilesProperty;
use multi_launcher::dashboard::widgets::{RefreshMode, TempfilesConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Number {
    Limit,
    Interval,
    Throttle,
}
const NUMBERS: [Number; 3] = [Number::Limit, Number::Interval, Number::Throttle];

impl Number {
    pub(super) fn visible(self, mode: RefreshMode) -> bool {
        self != Self::Throttle || mode == RefreshMode::Throttled
    }

    fn value(self, config: &TempfilesConfig) -> f64 {
        match self {
            Self::Limit => config.limit as f64,
            Self::Interval => f64::from(config.refresh_interval_secs),
            Self::Throttle => f64::from(config.refresh_throttle_secs),
        }
    }

    pub(super) fn text(self, value: f64) -> String {
        match self {
            Self::Limit => (value as usize).to_string(),
            _ => format!("{:?}", value as f32),
        }
    }

    pub(super) fn parse(self, text: &str, fallback: f64) -> f64 {
        if self == Self::Limit {
            return placement_fields::parse_dimension(text)
                .map(|limit| limit.clamp(1, 50) as f64)
                .unwrap_or(fallback);
        }
        let text: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == '−' { '-' } else { c })
            .collect();
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| f64::from(value.clamp(1., 300.) as f32))
            .unwrap_or(fallback)
    }

    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Limit => ("Show up to", "Temporary file limit", "files"),
            Self::Interval => ("Refresh every", "Refresh interval", "seconds"),
            Self::Throttle => ("Minimum interval", "Refresh throttle", "seconds"),
        }
    }
}

fn edit(config: &TempfilesConfig, mode: RefreshMode, values: [f64; 3]) -> TempfilesProperty {
    let [limit, interval, throttle] = values;
    TempfilesProperty::Edit {
        limit: limit as usize,
        interval: interval as f32,
        mode,
        throttle: Number::Throttle
            .visible(config.refresh_mode)
            .then_some(throttle as f32),
    }
}

pub(super) struct ActiveDrag {
    gesture: NumberDrag,
    revision: u64,
    accepted: f64,
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 3],
    pub(super) valid: bool,
    pub(super) mode_focus: FocusHandle,
    pub(super) mode_popup: FocusHandle,
    pub(super) mode_above: Rc<std::cell::Cell<bool>>,
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 3],
    pub(super) settled: Option<(u64, u64)>,
    _events: Vec<Subscription>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                // A widget change can first mount the panel while its chooser owns input.
                // Retry initialization only after the editor has regained authority.
                if editor.current_tempfiles_fields().is_none()
                    && !self.disabled
                    && editor.tempfiles_edit_allowed(window, cx)
                {
                    editor.schedule_recent_notes_fields(window, cx);
                }
                editor.render_tempfiles_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn tempfiles_config(&self, token: SlotToken) -> Option<TempfilesConfig> {
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "tempfiles" || !slot.settings.is_object() {
            return None;
        }
        serde_json::from_value(slot.settings).ok()
    }

    pub(super) fn current_tempfiles_fields(&self) -> Option<&Fields> {
        self.tempfiles_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn tempfiles_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 3]> {
        Some(
            self.current_tempfiles_fields()?
                .inputs
                .each_ref()
                .map(|input| (input.clone(), input.read(cx).value())),
        )
    }

    pub(super) fn tempfiles_pending(&self, cx: &App) -> bool {
        self.current_tempfiles_fields()
            .filter(|fields| fields.valid)
            .is_some_and(|fields| {
                self.tempfiles_config(fields.token).is_some_and(|config| {
                    NUMBERS.into_iter().any(|number| {
                        number.visible(config.refresh_mode)
                            && fields.inputs[number as usize].read(cx).value().as_str()
                                != number.text(number.value(&config))
                    })
                })
            })
    }

    pub(super) fn tempfiles_drag_active(&self) -> bool {
        self.current_tempfiles_fields()
            .is_some_and(|fields| fields.drags.iter().any(|drag| drag.borrow().is_some()))
    }

    pub(super) fn tempfiles_composing(&self, cx: &App) -> bool {
        self.current_tempfiles_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_tempfiles_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_tempfiles_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    fn tempfiles_edit_allowed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn sync_tempfiles_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_tempfiles_fields().is_some() {
            return;
        }
        self.tempfiles_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        if !self
            .slot_metadata(token)
            .is_some_and(|(slot, _)| slot.widget == "tempfiles")
            || !self.tempfiles_edit_allowed(window, cx)
        {
            return;
        }
        let config = self.set_tempfiles_property(token, TempfilesProperty::Materialize, cx);
        let valid = config.is_some();
        let config = config.unwrap_or_default();
        let inputs = NUMBERS.map(|number| {
            cx.new(|cx| {
                InputState::new(window, cx).default_value(number.text(number.value(&config)))
            })
        });
        self.install_tempfiles_fields(token, inputs, valid, window, cx);
    }

    pub(super) fn install_tempfiles_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 3],
        valid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !view.current_tempfiles_fields().is_some_and(|fields| {
                            fields.valid
                                && fields.token == token
                                && fields.mount.matches(&mount)
                                && &fields.inputs[index] == input
                        }) {
                            return;
                        }
                        match event {
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                if view.settle_tempfiles_fields(window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && input.focus_handle(cx).is_focused(window)
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.tempfiles_fields = Some(Fields {
            token,
            mount,
            inputs,
            mode_focus: cx.focus_handle(),
            mode_popup: cx.focus_handle(),
            mode_above: Default::default(),
            valid,
            drags: Default::default(),
            settled: None,
            _events: events,
        });
    }

    pub(super) fn settle_tempfiles_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_tempfiles_fields(None, window, cx)
    }

    pub(super) fn apply_tempfiles_fields(
        &mut self,
        selected: Option<RefreshMode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self
            .current_tempfiles_fields()
            .filter(|fields| fields.valid)
        else {
            return true;
        };
        if self.tempfiles_composing(cx) {
            self.status = Some("Finish composing the Tempfiles field before continuing.".into());
            cx.notify();
            return false;
        }
        let token = fields.token;
        let Some(config) = self.tempfiles_config(token) else {
            return false;
        };
        if selected.is_none() && !self.tempfiles_pending(cx) {
            return true;
        }
        // A controlled popup owns input while applying a mode. The same
        // field and draft checks apply, with its exact opening as authority.
        let allowed = if selected.is_some() {
            self.tempfiles_mode_owns_input(window, cx)
        } else {
            self.tempfiles_edit_allowed(window, cx)
        };
        if !allowed {
            return false;
        }
        let inputs = fields.inputs.clone();
        let values = NUMBERS.map(|number| {
            let saved = number.value(&config);
            if number.visible(config.refresh_mode) {
                number.parse(inputs[number as usize].read(cx).value().as_str(), saved)
            } else {
                saved
            }
        });
        let revision = self.revision;
        let property = edit(&config, selected.unwrap_or(config.refresh_mode), values);
        let Some(updated) = self.set_tempfiles_property(token, property, cx) else {
            return false;
        };
        if selected.is_none()
            && self.revision != revision
            && let Some(fields) = &mut self.tempfiles_fields
            && fields.inputs == inputs
        {
            fields.settled = Some((revision, self.revision));
        }
        for (number, input) in NUMBERS.into_iter().zip(&inputs) {
            let value = number.text(number.value(&updated));
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        true
    }

    fn set_tempfiles_property(
        &mut self,
        token: SlotToken,
        property: TempfilesProperty,
        cx: &mut Context<Self>,
    ) -> Option<TempfilesConfig> {
        if self.selected != Some(token) {
            return None;
        }
        let (expected, _) = self.slot_metadata(token)?;
        let result = self
            .draft
            .as_ref()?
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_tempfiles_property(token, &expected, property)
                    .map_err(|error| error.to_string())
            });
        let config = match result {
            Ok(edit) => {
                if edit.changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = edit.parse_error;
                }
                Some(edit.config)
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        };
        cx.notify();
        config
    }

    fn review_tempfiles_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tempfiles_edit_allowed(window, cx) || !self.settle_tempfiles_fields(window, cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.tempfiles_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.tempfiles_composing(cx)
                    || view.tempfiles_receipt(cx) != receipt
                    || view
                        .set_tempfiles_property(token, TempfilesProperty::Reset, cx)
                        .is_none()
                {
                    return false;
                }
                view.tempfiles_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn render_tempfiles_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.current_tempfiles_fields()?;
        let token = fields.token;
        let mount = fields.mount.clone();
        let receipt = fields.receipt(self.revision);
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let reset = Button::new("dashboard-tempfiles-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.current_tempfiles_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&mount)
                        && receipt.accepts(fields.receipt(view.revision), fields.settled)
                }) {
                    view.review_tempfiles_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("dashboard-tempfiles-settings")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: tempfiles"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "tempfiles", disabled, reset, cx)),
            );
        if !fields.valid {
            return Some(
                panel
                    .child(Label::new(
                        "Tempfiles settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        }
        let config = self.tempfiles_config(token)?;
        let mode_button = self.tempfiles_mode_menu(fields, config.refresh_mode, disabled, cx);
        let jump = self.tempfiles_bindings(token, disabled);
        let numeric = |number: Number| {
            numeric_row(
                self,
                fields,
                number,
                number.value(&config),
                self.revision,
                disabled,
                cx,
            )
        };
        Some(
            panel
                .child(numeric(Number::Limit))
                .child(numeric(Number::Interval))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Refresh mode").text_sm())
                        .child(jump.tempfiles_control(TempfilesControl::Mode, mode_button, cx)),
                )
                .when(Number::Throttle.visible(config.refresh_mode), |panel| {
                    panel.child(numeric(Number::Throttle))
                })
                .into_any_element(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ControlReceipt<T = FocusHandle> {
    inputs: [EntityId; 3],
    mode: T,
    revision: u64,
}

impl Fields {
    fn receipt(&self, revision: u64) -> ControlReceipt {
        ControlReceipt {
            inputs: self.inputs.each_ref().map(|input| input.entity_id()),
            mode: self.mode_focus.clone(),
            revision,
        }
    }
}

impl<T: PartialEq> ControlReceipt<T> {
    fn accepts(&self, live: Self, settled: Option<(u64, u64)>) -> bool {
        self.inputs == live.inputs
            && self.mode == live.mode
            && (self.revision == live.revision || settled == Some((self.revision, live.revision)))
    }
}

#[derive(Clone, Copy)]
pub(super) enum DragScale {
    Count,
    Seconds,
    Debounce,
}

impl From<Number> for DragScale {
    fn from(number: Number) -> Self {
        match number {
            Number::Limit => Self::Count,
            Number::Interval | Number::Throttle => Self::Seconds,
        }
    }
}

impl DragScale {
    fn parameters(self, limit_max: f64) -> (f64, Precision, std::ops::RangeInclusive<f64>) {
        match self {
            Self::Count => (1., Precision::Whole, 1. ..=limit_max),
            Self::Seconds => (0.5, Precision::Fractional, 1. ..=300.),
            Self::Debounce => (0.1, Precision::Fractional, 0.1..=5.),
        }
    }

    fn text(self, value: f64) -> String {
        match self {
            Self::Count => Number::Limit.text(value),
            Self::Seconds | Self::Debounce => Number::Interval.text(value),
        }
    }
}

pub(super) fn refresh_number_capture(
    number: impl Into<DragScale>,
    input: Entity<InputState>,
    drag: Rc<RefCell<Option<ActiveDrag>>>,
    value: f64,
    revision: u64,
    limit_max: f64,
    disabled: bool,
    current: impl Fn(&Editor, u64, f64, &mut Window, &mut Context<Editor>) -> bool + Clone + 'static,
    update: impl Fn(&mut Editor, f64, &mut Context<Editor>) -> Option<f64> + 'static,
    cx: &Context<Editor>,
) -> AnyElement {
    let number = number.into();
    let weak = cx.weak_entity();
    let (press, motion, release) = (
        (weak.clone(), current.clone(), drag.clone(), input.clone()),
        (weak.clone(), current.clone(), drag.clone(), input.clone()),
        (weak, current, drag, input.clone()),
    );
    number_drag_area(
        move |event, window, app| {
            let (weak, current, drag, input) = &press;
            if disabled
                || input.focus_handle(app).is_focused(window)
                || !weak
                    .update(app, |view, cx| current(view, revision, value, window, cx))
                    .unwrap_or(false)
            {
                return;
            }
            let (speed, precision, limits) = number.parameters(limit_max);
            *drag.borrow_mut() = Some(ActiveDrag {
                gesture: NumberDrag::new(
                    event.position,
                    value,
                    speed, precision, limits,
                ),
                revision,
                accepted: value,
            });
            window.prevent_default();
            app.stop_propagation();
        },
        move |event, inside, window, app| {
            let (weak, current, drag, input) = &motion;
            let Some(mut active) = drag.borrow_mut().take() else {
                return;
            };
            if disabled || event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let next = active.gesture.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            );
            let valid = weak
                .update(app, |view, cx| {
                    if !current(view, active.revision, active.accepted, window, cx) {
                        return false;
                    }
                    if let Some(next) = next {
                        let Some(accepted) = update(view, next, cx) else { return false; };
                        active.accepted = accepted;
                        active.revision = view.revision;
                        input.update(cx, |input, cx| {
                            input.set_value(number.text(active.accepted), window, cx)
                        });
                    }
                    true
                })
                .unwrap_or(false);
            if valid {
                *drag.borrow_mut() = Some(active);
            }
        },
        move |event, inside, window, app| {
            let (weak, current, drag, input) = &release;
            let Some(active) = drag.borrow_mut().take() else {
                return;
            };
            if !disabled
                && active.gesture.is_click(event.position, inside)
                && weak
                    .update(app, |view, cx| {
                        current(view, active.revision, active.accepted, window, cx)
                    })
                    .unwrap_or(false)
            {
                input.focus_handle(app).focus(window, app);
                input.update(app, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            app.stop_propagation();
        },
    ).into_any_element()
}

fn numeric_row(
    editor: &Editor,
    fields: &Fields,
    number: Number,
    value: f64,
    revision: u64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let index = number as usize;
    let input = fields.inputs[index].clone();
    let token = fields.token;
    let mount = fields.mount.clone();
    let origin = input.clone();
    let current = move |view: &Editor,
                        revision: u64,
                        accepted: f64,
                        window: &mut Window,
                        cx: &mut Context<Editor>| {
        view.revision == revision
            && view.tempfiles_edit_allowed(window, cx)
            && !view.tempfiles_composing(cx)
            && view.current_tempfiles_fields().is_some_and(|fields| {
                fields.token == token
                    && fields.mount.matches(&mount)
                    && fields.inputs[index] == origin
            })
            && view.tempfiles_config(token).is_some_and(|config| {
                number.visible(config.refresh_mode) && number.value(&config) == accepted
            })
    };
    let capture = refresh_number_capture(
        number, input.clone(), fields.drags[index].clone(), value, revision, 50., disabled, current,
        move |view, next, cx| {
            let config = view.tempfiles_config(token)?;
            let mut values = NUMBERS.map(|field| field.value(&config));
            values[index] = next;
            let property = edit(&config, config.refresh_mode, values);
            view.set_tempfiles_property(token, property, cx).map(|updated| number.value(&updated))
        },
        cx,
    );
    let (caption, name, unit) = number.labels();
    let field = placement_fields::numeric_input(name, &input, disabled, capture)
        .when(number != Number::Limit, |field| field.w(px(62.)))
        .id(("tempfiles-number", index))
        .when(number == Number::Interval, |field| field.tooltip(|_, cx| {
            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(
                "Tempfile listing is cached. The widget will skip refreshing until this many seconds have passed. Use Refresh to update immediately."
            )).into()
        }));
    let role = match number {
        Number::Limit => TempfilesControl::Limit,
        Number::Interval => TempfilesControl::Interval,
        Number::Throttle => TempfilesControl::Throttle,
    };
    let jump = editor.tempfiles_bindings(token, disabled);
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            Label::new(caption)
                .id(("tempfiles-caption", index))
                .text_sm(),
        )
        .child(jump.tempfiles_control(role, field, cx))
        .child(Label::new(unit).id(("tempfiles-unit", index)).text_sm())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn refresh_capture_preserves_counts_seconds_and_debounce_scales() {
        use super::{DragScale, Number, Precision};
        for limit in [20., 50.] {
            let scale = DragScale::from(Number::Limit);
            assert!(matches!(scale.parameters(limit), (1., Precision::Whole, range) if range == (1. ..=limit)));
            assert_eq!(scale.text(3.), "3");
        }
        for number in [Number::Interval, Number::Throttle] {
            let scale = DragScale::from(number);
            assert!(matches!(scale.parameters(50.), (0.5, Precision::Fractional, range) if range == (1. ..=300.)));
            assert_eq!(scale.text(2.5), "2.5");
        }
        let scale = DragScale::Debounce;
        assert!(matches!(scale.parameters(50.), (0.1, Precision::Fractional, range) if range == (0.1..=5.)));
        assert_eq!(scale.text(f64::from(0.6_f32)), "0.6");
    }

    use super::{
        ControlReceipt, EntityId, Number, RefreshMode, TempfilesConfig, TempfilesProperty, edit,
    };

    #[test]
    fn retained_seconds_accept_fractions_and_reject_nonfinite_input() {
        assert_eq!(Number::Limit.parse("2.9", 8.), 2.);
        assert_eq!(Number::Limit.parse("51", 8.), 50.);
        assert_eq!(Number::Interval.text(10.), "10.0");
        for number in [Number::Interval, Number::Throttle] {
            assert_eq!(number.parse(" 12.5 ", 5.), 12.5);
            assert_eq!(number.parse("−7", 5.), 1.);
            assert_eq!(number.parse("301", 5.), 300.);
            for invalid in ["NaN", "-inf", "", "named"] {
                assert_eq!(number.parse(invalid, 5.), 5.);
            }
        }
    }

    #[test]
    fn mode_changes_settle_only_the_previously_visible_throttle() {
        let mut config = TempfilesConfig::default();
        let values = [1., 12.5, 7.5];
        for mode in [
            RefreshMode::Manual,
            RefreshMode::Auto,
            RefreshMode::Throttled,
        ] {
            config.refresh_mode = mode;
            let TempfilesProperty::Edit { throttle, .. } = edit(&config, RefreshMode::Auto, values)
            else {
                unreachable!()
            };
            assert_eq!(throttle, (mode == RefreshMode::Throttled).then_some(7.5));
        }
    }

    #[test]
    fn reset_accepts_only_local_settlement_on_the_same_inputs_and_trigger() {
        let start = ControlReceipt {
            inputs: [1u64, 2, 3].map(EntityId::from),
            mode: EntityId::from(4),
            revision: 7,
        };
        let mut live = ControlReceipt {
            revision: 8,
            ..start
        };
        assert!(!start.accepts(live, None));
        assert!(start.accepts(live, Some((7, 8))));
        for index in 0..3 {
            let mut changed = live;
            changed.inputs[index] = EntityId::from(9);
            assert!(!start.accepts(changed, Some((7, 8))));
        }
        live.mode = EntityId::from(10);
        assert!(!start.accepts(live, Some((7, 8))));
    }
}
