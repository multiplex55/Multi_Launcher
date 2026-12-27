//! Checked Scratchpad settings in the Dashboard editor.
use super::jump::ScratchpadControl;
use super::*;
use multi_launcher::dashboard::checked_editor::ScratchpadProperty;
use multi_launcher::dashboard::widgets::{RefreshMode, ScratchpadConfig};

use super::tempfiles_properties::{ActiveDrag, DragScale, refresh_number_capture};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
    Interval,
    Throttle,
    Debounce,
}
const NUMBERS: [Number; 3] = [Number::Interval, Number::Throttle, Number::Debounce];

fn effective_mode(config: &ScratchpadConfig) -> RefreshMode {
    if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
        RefreshMode::Manual
    } else {
        config.refresh_mode
    }
}

impl Number {
    fn visible(self, config: &ScratchpadConfig) -> bool {
        self != Self::Throttle || effective_mode(config) == RefreshMode::Throttled
    }
    fn value(self, config: &ScratchpadConfig) -> f32 {
        match self {
            Self::Interval => config.refresh_interval_secs,
            Self::Throttle => config.refresh_throttle_secs,
            Self::Debounce => config.debounce_secs,
        }
    }
    fn property(self, value: f32) -> ScratchpadProperty {
        match self {
            Self::Interval => ScratchpadProperty::Interval(value),
            Self::Throttle => ScratchpadProperty::Throttle(value),
            Self::Debounce => ScratchpadProperty::Debounce(value),
        }
    }
    fn step(self, value: f32, up: bool) -> f32 {
        let (speed, min, max) = if self == Self::Debounce {
            (0.1, 0.1, 5.)
        } else {
            (0.5, 1., 300.)
        };
        let next = f64::from(value) + if up { speed } else { -speed };
        ((next * 1_000_000.).round() / 1_000_000.).clamp(min, max) as f32
    }

    fn parse(self, text: &str, fallback: f32) -> f32 {
        let text: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == '−' { '-' } else { c })
            .collect();
        text.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| {
                if self == Self::Debounce {
                    v.clamp(0.1, 5.) as f32
                } else {
                    v.clamp(1., 300.) as f32
                }
            })
            .unwrap_or(fallback)
    }
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) inputs: [Entity<InputState>; 3],
    pub(super) mode_focus: FocusHandle,
    pub(super) mode_popup: FocusHandle,
    pub(super) mode_above: Rc<std::cell::Cell<bool>>,
    pub(super) settled: Option<(u64, u64)>,
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 3],
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) path: Entity<InputState>,
    _events: Vec<Subscription>,
}

impl Fields {
    pub(super) fn all_inputs(&self) -> [Entity<InputState>; 4] {
        let [interval, throttle, debounce] = self.inputs.clone();
        [interval, throttle, debounce, self.path.clone()]
    }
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
                editor.scratchpad_properties(self.disabled, window, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn scratchpad_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<ScratchpadConfig, serde_json::Error>> {
        let (slot, _) = self.slot_metadata(token)?;
        (slot.widget == "scratchpad").then(|| {
            if slot.settings.is_null() {
                Ok(ScratchpadConfig::default())
            } else {
                serde_json::from_value(slot.settings)
            }
        })
    }

    pub(super) fn scratchpad_effective_mode(&self, token: SlotToken) -> Option<RefreshMode> {
        self.scratchpad_config(token)?
            .ok()
            .map(|config| effective_mode(&config))
    }

    pub(super) fn current_scratchpad_fields(&self) -> Option<&Fields> {
        self.scratchpad_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn scratchpad_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 4]> {
        let fields = self.current_scratchpad_fields()?;
        let [a, b, c] = &fields.inputs;
        Some([a, b, c, &fields.path].map(|input| (input.clone(), input.read(cx).value())))
    }

    pub(super) fn scratchpad_composing(&self, cx: &App) -> bool {
        self.current_scratchpad_fields().is_some_and(|fields| {
            fields.path.read(cx).has_active_composition()
                || fields
                    .inputs
                    .iter()
                    .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn scratchpad_drag_active(&self) -> bool {
        self.current_scratchpad_fields()
            .is_some_and(|fields| fields.drags.iter().any(|drag| drag.borrow().is_some()))
    }

    pub(super) fn scratchpad_pending(&self, cx: &App) -> bool {
        let Some(fields) = self.current_scratchpad_fields() else {
            return false;
        };
        let Some(Ok(config)) = self.scratchpad_config(fields.token) else {
            return false;
        };
        let path = fields.path.read(cx).value();
        let old = config.storage_path.as_deref().unwrap_or_default();
        (path.as_str() != old && !(path.trim().is_empty() && old.is_empty()))
            || NUMBERS.into_iter().any(|number| {
                number.visible(&config)
                    && fields.inputs[number as usize].read(cx).value().as_str()
                        != format!("{:?}", number.value(&config))
            })
    }

    pub(super) fn settle_scratchpad_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.scratchpad_composing(cx) {
            return false;
        }
        if !self.scratchpad_pending(cx) {
            return true;
        }
        if self.busy
            || self.unverified
            || self.rehosting
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(fields) = self.current_scratchpad_fields() else {
            return false;
        };
        let token = fields.token;
        let inputs = fields.inputs.clone();
        let path = fields.path.read(cx).value().to_string();
        let Some(Ok(config)) = self.scratchpad_config(token) else {
            return false;
        };
        let revision = self.revision;
        for number in NUMBERS {
            if !number.visible(&config) {
                continue;
            }
            let input = &inputs[number as usize];
            let old = number.value(&config);
            let text = input.read(cx).value();
            let value = number.parse(text.as_str(), old);
            if value != old && !self.set_scratchpad_property(token, number.property(value), cx) {
                return false;
            }
            let normalized = format!("{value:?}");
            if text.as_str() != normalized {
                input.update(cx, |field, cx| field.set_value(normalized, window, cx));
            }
        }
        let old = config.storage_path.unwrap_or_default();
        if path != old
            && !(path.trim().is_empty() && old.is_empty())
            && !self.set_scratchpad_property(token, ScratchpadProperty::Path(path), cx)
        {
            return false;
        }
        if revision != self.revision {
            if let Some(fields) = &mut self.scratchpad_fields {
                fields.settled = Some((revision, self.revision));
            }
        }
        true
    }

    pub(super) fn apply_scratchpad_mode(
        &mut self,
        token: SlotToken,
        requested: RefreshMode,
        cx: &mut Context<Self>,
    ) -> bool {
        !self.scratchpad_pending(cx)
            && self.set_scratchpad_property(token, ScratchpadProperty::Mode(requested), cx)
            && self
                .scratchpad_config(token)
                .and_then(Result::ok)
                .is_some_and(|cfg| effective_mode(&cfg) == requested)
    }

    fn set_scratchpad_property(
        &mut self,
        token: SlotToken,
        property: ScratchpadProperty,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(token) {
            return false;
        }
        let Some((expected, _)) = self.slot_metadata(token) else {
            return false;
        };
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_scratchpad_property(token, &expected, property)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn review_scratchpad_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settle_scratchpad_fields(window, cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.scratchpad_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.scratchpad_composing(cx)
                    || view.scratchpad_receipt(cx) != receipt
                    || !view.set_scratchpad_property(token, ScratchpadProperty::Reset, cx)
                {
                    return false;
                }
                view.scratchpad_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    pub(super) fn focused_scratchpad_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_scratchpad_fields()?
            .all_inputs()
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn sync_scratchpad_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_scratchpad_fields().is_some() || self.rehosting || self.busy {
            return;
        }
        let Some(token) = self.selected else {
            return;
        };
        let Some(Ok(config)) = self.scratchpad_config(token) else {
            return;
        };
        let [interval, throttle, debounce] = NUMBERS.map(|number| {
            cx.new(|cx| {
                InputState::new(window, cx).default_value(format!("{:?}", number.value(&config)))
            })
        });
        let path = cx.new(|cx| {
            InputState::new(window, cx).default_value(config.storage_path.unwrap_or_default())
        });
        self.install_scratchpad_fields(token, [interval, throttle, debounce, path], window, cx);
    }

    pub(super) fn install_scratchpad_fields(
        &mut self,
        token: SlotToken,
        fields: [Entity<InputState>; 4],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [interval, throttle, debounce, path] = fields;
        let inputs = [interval, throttle, debounce];
        let mount = self.mount.clone();
        let mut events: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !view.current_scratchpad_fields().is_some_and(|fields| {
                            fields.token == token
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
                                if view.settle_scratchpad_fields(window, cx)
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
        let source_mount = mount.clone();
        events.push(cx.subscribe_in(
            &path,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change | InputEvent::Blur)
                    || input.read(cx).has_active_composition()
                    || !view.mount_is_current(&source_mount)
                    || view.selected != Some(token)
                    || view.busy
                    || view.unverified
                    || view.rehosting
                    || !view.current(window, cx)
                    || window.has_active_dialog(cx)
                    || !view
                        .scratchpad_fields
                        .as_ref()
                        .is_some_and(|fields| fields.token == token && fields.path == *input)
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                let old = view
                    .scratchpad_config(token)
                    .and_then(Result::ok)
                    .and_then(|config| config.storage_path)
                    .unwrap_or_default();
                if value != old && !(value.trim().is_empty() && old.is_empty()) {
                    view.set_scratchpad_property(token, ScratchpadProperty::Path(value), cx);
                }
            },
        ));
        self.scratchpad_fields = Some(Fields {
            token,
            mount,
            path,
            inputs,
            _events: events,
            drags: Default::default(),
            mode_focus: cx.focus_handle(),
            mode_popup: cx.focus_handle(),
            mode_above: Default::default(),
            settled: None,
        });
    }

    fn scratchpad_properties(
        &mut self,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.scratchpad_config(token)?;
        let mount = self.mount.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let revision = self.revision;
        let reset_mount = mount.clone();
        let reset = Button::new("scratchpad-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.selected == Some(token)
                    && view.mount_is_current(&reset_mount)
                    && (view.revision == revision
                        || view.current_scratchpad_fields().is_some_and(|fields| {
                            fields.settled == Some((revision, view.revision))
                        }))
                    && !view.busy
                    && !view.unverified
                    && !view.rehosting
                    && !view.scratchpad_composing(cx)
                    && view.current(window, cx)
                    && !window.has_active_dialog(cx)
                {
                    view.review_scratchpad_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("dashboard-scratchpad-settings")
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
                    .child(Label::new("Widget: scratchpad"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "scratchpad", disabled, reset, cx)),
            );
        let Ok(config) = config else {
            return Some(
                panel
                    .child(Label::new("Invalid Scratchpad settings."))
                    .into_any_element(),
            );
        };
        if self.current_scratchpad_fields().is_none() && !disabled {
            self.schedule_recent_notes_fields(window, cx);
        }
        let fields = self.current_scratchpad_fields()?;
        let mode = self.scratchpad_mode_menu(fields, effective_mode(&config), disabled, cx);
        let jump = self.scratchpad_bindings(token, disabled);
        let numeric = |number: Number| {
            let index = number as usize;
            let input = fields.inputs[index].clone();
            let origin = input.clone();
            let mount = fields.mount.clone();
            let scale = if number == Number::Debounce {
                DragScale::Debounce
            } else {
                DragScale::Seconds
            };
            let capture = refresh_number_capture(
                scale,
                input.clone(),
                fields.drags[index].clone(),
                f64::from(number.value(&config)),
                revision,
                300.,
                disabled,
                move |view, revision, accepted, window, cx| {
                    view.revision == revision
                        && !view.busy
                        && !view.unverified
                        && !view.rehosting
                        && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                        && !view.scratchpad_composing(cx)
                        && view.current_scratchpad_fields().is_some_and(|fields| {
                            fields.token == token
                                && fields.mount.matches(&mount)
                                && fields.inputs[index] == origin
                        })
                        && view
                            .scratchpad_config(token)
                            .and_then(Result::ok)
                            .is_some_and(|cfg| {
                                number.visible(&cfg) && f64::from(number.value(&cfg)) == accepted
                            })
                },
                move |view, next, cx| {
                    if !view.set_scratchpad_property(token, number.property(next as f32), cx) {
                        return None;
                    }
                    Some(f64::from(
                        number.value(&view.scratchpad_config(token)?.ok()?),
                    ))
                },
                cx,
            );
            let (caption, name, role) = match number {
                Number::Interval => (
                    "Refresh every",
                    "Refresh interval",
                    ScratchpadControl::Interval,
                ),
                Number::Throttle => (
                    "Minimum interval",
                    "Refresh throttle",
                    ScratchpadControl::Throttle,
                ),
                Number::Debounce => (
                    "Save debounce (secs)",
                    "Save debounce",
                    ScratchpadControl::Debounce,
                ),
            };
            let field =
                placement_fields::numeric_input(name, &input, disabled, capture)
                    .w(px(62.))
                    .id(("scratchpad-number", index))
                    .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let up = match event.keystroke.key.as_str() {
                            "up" => true,
                            "down" => false,
                            _ => return,
                        };
                        if disabled
                            || window.default_prevented()
                            || event.keystroke.modifiers != Modifiers::default()
                            || !input.focus_handle(cx).is_focused(window)
                            || !view.current_scratchpad_fields().is_some_and(|fields| {
                                fields.token == token && fields.inputs[index] == input
                            })
                            || view.revision != revision
                            || view.busy
                            || view.unverified
                            || !view.current(window, cx)
                            || window.has_active_dialog(cx)
                            || view.scratchpad_composing(cx)
                            || view.scratchpad_drag_active()
                        {
                            return;
                        }
                        let Some(Ok(config)) = view.scratchpad_config(token) else {
                            return;
                        };
                        if !number.visible(&config) {
                            return;
                        }
                        let value =
                            number.parse(input.read(cx).value().as_str(), number.value(&config));
                        let next = number.step(value, up);
                        if view.set_scratchpad_property(token, number.property(next), cx) {
                            input.update(cx, |field, cx| {
                                field.set_value(format!("{next:?}"), window, cx);
                                field.select_all(window, cx);
                            });
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }))
                    .when(number == Number::Interval, |field| {
                        field.tooltip(|_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(
                        "Scratchpad reloads from disk. Use Refresh to reload immediately."
                    )).into()
                        })
                    });
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    Label::new(caption)
                        .id(("scratchpad-caption", index))
                        .text_sm(),
                )
                .child(jump.scratchpad_control(role, field, cx))
                .when(number != Number::Debounce, |row| {
                    row.child(
                        Label::new("seconds")
                            .id(("scratchpad-unit", index))
                            .text_sm(),
                    )
                })
        };
        Some(
            panel
                .child(numeric(Number::Interval))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Refresh mode").text_sm())
                        .child(jump.scratchpad_control(ScratchpadControl::Mode, mode, cx)),
                )
                .when(Number::Throttle.visible(&config), |panel| {
                    panel.child(numeric(Number::Throttle))
                })
                .child(numeric(Number::Debounce))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Storage file").text_sm())
                        .child(
                            jump.scratchpad_control(
                                ScratchpadControl::Path,
                                div().w(px(280.)).min_w_0().child(
                                    Input::new(&fields.path)
                                        .small()
                                        .aria_label("Scratchpad storage file")
                                        .readonly(disabled),
                                ),
                                cx,
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{NUMBERS, Number, RefreshMode, ScratchpadConfig, effective_mode};

    #[test]
    fn numeric_input_uses_stock_limits_and_preserves_invalid_edits_as_previous_values() {
        for number in [Number::Interval, Number::Throttle] {
            assert_eq!(number.parse(" 2 0.5 ", 7.), 20.5);
            assert_eq!(number.parse("−3", 7.), 1.);
            assert_eq!(number.parse("301", 7.), 300.);
        }
        assert_eq!(Number::Debounce.parse("0.06", 1.), 0.1);
        assert_eq!(Number::Debounce.parse("0.65", 1.), 0.65);
        assert_eq!(Number::Debounce.parse("8", 1.), 5.);
        for number in NUMBERS {
            for text in ["", "NaN", "-inf", "missing"] {
                assert_eq!(number.parse(text, 2.), 2.);
            }
        }
    }

    #[test]
    fn arrow_steps_use_the_same_speeds_as_drag() {
        assert_eq!(Number::Debounce.step(0.6, true), 0.7);
        assert_eq!(Number::Debounce.step(0.1, false), 0.1);
        assert_eq!(Number::Debounce.step(5., true), 5.);
        assert_eq!(Number::Interval.step(30., false), 29.5);
        assert_eq!(Number::Throttle.step(5., true), 5.5);
    }

    #[test]
    fn throttle_requires_throttled_mode_and_legacy_manual_flag_is_respected() {
        let mut cfg = ScratchpadConfig::default();
        cfg.manual_refresh_only = true;
        cfg.refresh_mode = RefreshMode::Auto;
        assert_eq!(effective_mode(&cfg), RefreshMode::Manual);
        assert!(!Number::Throttle.visible(&cfg));
        cfg.refresh_mode = RefreshMode::Throttled;
        assert!(Number::Throttle.visible(&cfg));
        assert!(NUMBERS.into_iter().all(|field| field.visible(&cfg)));
    }
}
