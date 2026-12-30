//! Retained fractional refresh values for the shared Dashboard property panels.
use super::tempfiles_properties::{ActiveDrag, DragScale, refresh_number_capture};
use super::*;
use multi_launcher::dashboard::checked_editor::{
    BrowserTabsProperty, LayoutsProperty, StopwatchProperty, SystemActionsProperty,
    SystemControlsProperty, SystemStatusProperty,
};
use multi_launcher::dashboard::widgets::{
    BrowserTabsConfig, LayoutsConfig, RefreshMode, StopwatchConfig, SystemConfig,
    SystemControlsConfig, SystemStatusConfig, VolumeConfig,
};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Number {
    Interval,
    Throttle,
}

const NUMBERS: [Number; 2] = [Number::Interval, Number::Throttle];

impl Number {
    fn index(self) -> usize {
        match self {
            Self::Interval => 0,
            Self::Throttle => 1,
        }
    }

    fn value(self, settings: Settings) -> f32 {
        match self {
            Self::Interval => settings.interval,
            Self::Throttle => settings.throttle,
        }
    }

    fn visible(self, settings: Settings) -> bool {
        self == Self::Interval || settings.mode == RefreshMode::Throttled
    }

    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Interval => ("Refresh every", "Refresh interval"),
            Self::Throttle => ("Minimum interval", "Refresh throttle"),
        }
    }

    fn text(value: f32) -> String {
        format!("{value:?}")
    }

    fn parse(text: &str, fallback: f32) -> f32 {
        let text: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == '−' { '-' } else { c })
            .collect();
        text.parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(1., 300.))
            .unwrap_or(fallback)
    }
}

#[derive(Clone, Copy)]
struct Settings {
    interval: f32,
    throttle: f32,
    mode: RefreshMode,
    manual: bool,
    limit: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Mode(RefreshMode),
    ToggleManual,
    Limit(usize),
}

fn settings(widget: &str, value: serde_json::Value) -> Option<Settings> {
    macro_rules! read {
        ($ty:ty) => {{
            let config: $ty = if value.is_null() {
                <$ty>::default()
            } else {
                serde_json::from_value(value).ok()?
            };
            Settings {
                interval: config.refresh_interval_secs,
                throttle: config.refresh_throttle_secs,
                mode: config.refresh_mode,
                manual: config.manual_refresh_only,
                limit: 0,
            }
        }};
    }
    Some(match widget {
        "system" => read!(SystemConfig),
        "system_controls" => read!(SystemControlsConfig),
        "system_status" => read!(SystemStatusConfig),
        "volume" => read!(VolumeConfig),
        "stopwatch" => read!(StopwatchConfig),
        "browser_tabs" => {
            let config: BrowserTabsConfig = if value.is_null() {
                Default::default()
            } else {
                serde_json::from_value(value).ok()?
            };
            Settings {
                interval: config.refresh_interval_secs,
                throttle: config.refresh_throttle_secs,
                mode: config.refresh_mode,
                manual: config.manual_refresh_only,
                limit: config.limit,
            }
        }
        "layouts" => {
            let config: LayoutsConfig = if value.is_null() {
                Default::default()
            } else {
                serde_json::from_value(value).ok()?
            };
            Settings {
                interval: config.refresh_interval_secs,
                throttle: config.refresh_throttle_secs,
                mode: config.refresh_mode,
                manual: false,
                limit: 0,
            }
        }
        _ => return None,
    })
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    widget: String,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 2],
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 2],
    base: [f32; 2],
    settled: Option<(u64, u64)>,
    _events: Vec<Subscription>,
}

impl Editor {
    fn refresh_settings(&self, token: SlotToken) -> Option<(String, Settings)> {
        let (slot, _) = self.slot_metadata(token)?;
        let config = settings(&slot.widget, slot.settings)?;
        Some((slot.widget, config))
    }

    pub(super) fn current_refresh_fields(&self) -> Option<&Fields> {
        let fields = self.refresh_fields.as_ref()?;
        (self.selected == Some(fields.token)
            && self.mount_is_current(&fields.mount)
            && self
                .slot_metadata(fields.token)
                .is_some_and(|(slot, _)| slot.widget == fields.widget))
        .then_some(fields)
    }

    pub(super) fn sync_refresh_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = self.selected else {
            self.refresh_fields = None;
            return;
        };
        let Some((widget, config)) = self.refresh_settings(token) else {
            self.refresh_fields = None;
            return;
        };
        let base = NUMBERS.map(|number| number.value(config));
        if self
            .current_refresh_fields()
            .is_some_and(|fields| fields.widget == widget)
        {
            return;
        }
        if self.busy
            || self.unverified
            || self.rehosting
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let inputs = base.map(|value| {
            cx.new(|cx| InputState::new(window, cx).default_value(Number::text(value)))
        });
        self.install_refresh_fields(token, widget, base, inputs, window, cx);
    }

    pub(super) fn install_refresh_fields(
        &mut self,
        token: SlotToken,
        widget: String,
        base: [f32; 2],
        inputs: [Entity<InputState>; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !view.current_refresh_fields().is_some_and(|fields| {
                            fields.token == token
                                && fields.mount.matches(&mount)
                                && fields.inputs[index] == *input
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
                                if view.settle_refresh_fields(window, cx)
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
        self.refresh_fields = Some(Fields {
            token,
            widget,
            mount,
            inputs,
            drags: Default::default(),
            base,
            settled: None,
            _events: events,
        });
    }

    pub(super) fn refresh_transfer_config(&self, token: SlotToken) -> Option<(String, [f32; 2])> {
        let (widget, config) = self.refresh_settings(token)?;
        Some((widget, NUMBERS.map(|number| number.value(config))))
    }

    pub(super) fn focused_refresh_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_refresh_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn refresh_fields_pending(&self, cx: &App) -> bool {
        self.current_refresh_fields().is_some_and(|fields| {
            let Some((_, config)) = self.refresh_settings(fields.token) else {
                return false;
            };
            NUMBERS.into_iter().any(|number| {
                let index = number.index();
                number.visible(config)
                    && fields.inputs[index].read(cx).value().as_str()
                        != Number::text(fields.base[index])
            })
        })
    }

    pub(super) fn refresh_fields_composing(&self, cx: &App) -> bool {
        self.current_refresh_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn refresh_fields_dragging(&self) -> bool {
        self.current_refresh_fields()
            .is_some_and(|fields| fields.drags.iter().any(|drag| drag.borrow().is_some()))
    }

    fn set_refresh_number(
        &mut self,
        token: SlotToken,
        number: Number,
        value: f32,
        cx: &mut Context<Self>,
    ) -> Option<f32> {
        if self.selected != Some(token)
            || self.busy
            || self.unverified
            || self.rehosting
            || !value.is_finite()
            || !(1. ..=300.).contains(&value)
        {
            return None;
        }
        let (expected, _) = self.slot_metadata(token)?;
        let (widget, config) = self.refresh_settings(token)?;
        let result = self
            .draft
            .as_ref()?
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                let interval = if number == Number::Interval {
                    value
                } else {
                    config.interval
                };
                let throttle = if number == Number::Throttle {
                    value
                } else {
                    config.throttle
                };
                let result = match widget.as_str() {
                    "system" => draft.set_system_actions_property(
                        token,
                        &expected,
                        match number {
                            Number::Interval => SystemActionsProperty::Interval(value),
                            Number::Throttle => SystemActionsProperty::Throttle(value),
                        },
                    ),
                    "system_controls" => draft.set_system_controls_property(
                        token,
                        &expected,
                        match number {
                            Number::Interval => SystemControlsProperty::Interval(value),
                            Number::Throttle => SystemControlsProperty::Throttle(value),
                        },
                    ),
                    "system_status" | "volume" => draft.set_system_status_property(
                        token,
                        &expected,
                        match number {
                            Number::Interval => SystemStatusProperty::Interval(value),
                            Number::Throttle => SystemStatusProperty::Throttle(value),
                        },
                    ),
                    "layouts" => draft.set_layouts_property(
                        token,
                        &expected,
                        match number {
                            Number::Interval => LayoutsProperty::Interval(value),
                            Number::Throttle => LayoutsProperty::Throttle(value),
                        },
                    ),
                    "stopwatch" => draft.set_stopwatch_property(
                        token,
                        &expected,
                        StopwatchProperty::Edit {
                            interval,
                            throttle,
                            mode: config.mode,
                            manual: config.manual,
                        },
                    ),
                    "browser_tabs" => draft.set_browser_tabs_property(
                        token,
                        &expected,
                        BrowserTabsProperty::Edit {
                            limit: config.limit,
                            interval,
                            throttle,
                            mode: config.mode,
                            manual: config.manual,
                        },
                    ),
                    _ => return Err("Dashboard refresh slot changed".to_owned()),
                };
                result.map_err(|error| error.to_string())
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
                if let Some(fields) = &mut self.refresh_fields {
                    if fields.token == token {
                        fields.base[number.index()] = value;
                    }
                }
                cx.notify();
                Some(value)
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                None
            }
        }
    }

    pub(super) fn settle_refresh_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_refresh_fields() else {
            return true;
        };
        if self.refresh_fields_composing(cx) {
            self.status = Some("Finish composing the refresh field before continuing.".into());
            cx.notify();
            return false;
        }
        if !self.refresh_fields_pending(cx) {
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
        let token = fields.token;
        let inputs = fields.inputs.clone();
        let base = fields.base;
        let Some((_, config)) = self.refresh_settings(token) else {
            return false;
        };
        let values = NUMBERS.map(|number| {
            let index = number.index();
            if number.visible(config) {
                Number::parse(inputs[index].read(cx).value().as_str(), base[index])
            } else {
                base[index]
            }
        });
        let previous = self.revision;
        for number in NUMBERS {
            let index = number.index();
            if values[index] != base[index]
                && self
                    .set_refresh_number(token, number, values[index], cx)
                    .is_none()
            {
                return false;
            }
            let text = Number::text(values[index]);
            if inputs[index].read(cx).value().as_str() != text {
                inputs[index].update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        if let Some(fields) = &mut self.refresh_fields {
            if self.revision != previous {
                fields.settled = Some((previous, self.revision));
            }
        }
        true
    }

    pub(super) fn refresh_action_current(
        &mut self,
        token: SlotToken,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let accepts = |view: &Editor| {
            view.revision == revision
                || view
                    .current_refresh_fields()
                    .is_some_and(|fields| fields.settled == Some((revision, view.revision)))
        };
        self.selected == Some(token)
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
            && accepts(self)
            && self.settle_refresh_fields(window, cx)
            && accepts(self)
    }

    pub(super) fn retire_refresh_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_fields = None;
        self.schedule_recent_notes_fields(window, cx);
    }

    pub(super) fn apply_refresh_choice(
        &mut self,
        token: SlotToken,
        choice: Choice,
        cx: &mut Context<Self>,
    ) {
        let Some((widget, config)) = self.refresh_settings(token) else {
            return;
        };
        let (mode, manual) = match choice {
            Choice::Mode(mode) => super::refresh_selection::select_mode(mode),
            Choice::ToggleManual => {
                super::refresh_selection::select_manual(config.mode, !config.manual)
            }
            Choice::Limit(_) => (config.mode, config.manual),
        };
        let limit = match choice {
            Choice::Limit(limit) => limit,
            _ => config.limit,
        };
        match widget.as_str() {
            "stopwatch" => {
                self.set_stopwatch_property(
                    token,
                    StopwatchProperty::Edit {
                        interval: config.interval,
                        mode,
                        throttle: config.throttle,
                        manual,
                    },
                    cx,
                );
            }
            "browser_tabs" => {
                self.set_browser_tabs_property(
                    token,
                    BrowserTabsProperty::Edit {
                        limit,
                        interval: config.interval,
                        mode,
                        throttle: config.throttle,
                        manual,
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    pub(super) fn refresh_number_focus(&self, number: Number, cx: &App) -> Option<FocusHandle> {
        Some(self.current_refresh_fields()?.inputs[number.index()].focus_handle(cx))
    }

    pub(super) fn refresh_number_row<C: Eq + std::hash::Hash>(
        &self,
        number: Number,
        role: C,
        jump: &jump::RowBindings<'_, C>,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.current_refresh_fields()?;
        let token = fields.token;
        let (_, config) = self.refresh_settings(token)?;
        if !number.visible(config) {
            return None;
        }
        let index = number.index();
        let input = fields.inputs[index].clone();
        let origin = input.clone();
        let mount = fields.mount.clone();
        let value = f64::from(number.value(config));
        let current = move |view: &Editor,
                            revision,
                            accepted,
                            window: &mut Window,
                            cx: &mut Context<Editor>| {
            view.revision == revision
                && view.current(window, cx)
                && !window.has_active_dialog(cx)
                && !view.refresh_fields_composing(cx)
                && view.current_refresh_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&mount)
                        && fields.inputs[index] == origin
                })
                && view.refresh_settings(token).is_some_and(|(_, config)| {
                    number.visible(config) && f64::from(number.value(config)) == accepted
                })
        };
        let capture = refresh_number_capture(
            DragScale::Seconds,
            input.clone(),
            fields.drags[index].clone(),
            value,
            self.revision,
            300.,
            disabled,
            current,
            move |view, next, cx| {
                view.set_refresh_number(token, number, next as f32, cx)
                    .map(f64::from)
            },
            cx,
        );
        let (label, name) = number.label();
        let field = placement_fields::numeric_input(name, &input, disabled, capture)
            .w(px(62.))
            .id(("dashboard-refresh-number", index));
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Label::new(label)
                        .id(("dashboard-refresh-label", index))
                        .text_sm(),
                )
                .child(jump.field(role, field, cx))
                .child(
                    Label::new("seconds")
                        .id(("dashboard-refresh-unit", index))
                        .text_sm(),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Number, RefreshMode, settings};

    #[test]
    fn dashboard_refresh_fields_survive_host_transfer_with_other_field_focus() {
        use super::super::{App, DashboardDraft, Editor, FocusHandle, InputState, JumpModeController, WeakEntity, presentation, px, size};
        use gpui_kit::{AppContext as _, Focusable as _};
        use multi_launcher::dashboard::DashboardEditorPresentationStore;
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Copy)]
        enum Focus {
            Refresh,
            Grid,
            Label,
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, br#"{
            "grid":{"rows":3,"cols":3},
            "slots":[
                {"widget":"stopwatch","row":0,"col":0,"settings":{"refresh_interval_secs":2.5,"refresh_throttle_secs":1.5,"refresh_mode":"throttled"}},
                {"widget":"browser_tabs","row":1,"col":0,"settings":{"refresh_interval_secs":2.5,"refresh_throttle_secs":1.5,"refresh_mode":"throttled"}}
            ]
        }"#).unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let tokens = [draft.slots()[0].token, draft.slots()[1].token];
        let grid = draft.grid().clone();
        let presentation = Arc::new(presentation::Lane::new(
            path, DashboardEditorPresentationStore::for_profile(directory.path()),
        ));
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            super::super::appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
        });
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            Editor::new(
                WeakEntity::new_invalid(), window.window_handle(), None, presentation,
                JumpModeController::new(true, Default::default(), Default::default()), cx,
            )
        });
        handle.update(&mut app, |view, window, cx| {
            view.draft = Some(Arc::new(Mutex::new(draft)));
            for token in tokens {
                for focused in [Focus::Refresh, Focus::Grid, Focus::Label] {
                    view.selected = Some(token);
                    let (widget, base) = view.refresh_transfer_config(token).unwrap();
                    let inputs = base.map(|value| {
                        cx.new(|cx| InputState::new(window, cx).default_value(Number::text(value)))
                    });
                    view.install_refresh_fields(token, widget, base, inputs.clone(), window, cx);
                    inputs[0].update(cx, |input, cx| input.set_value("4.5", window, cx));
                    inputs[1].update(cx, |input, cx| input.set_value("2.5", window, cx));
                    view.grid_fields = None;
                    view.grid_field_focused = None;
                    view.slot_labels.clear();
                    view.slot_label_focused = None;
                    view.refresh_focused_field = None;
                    match focused {
                        Focus::Refresh => view.refresh_focused_field = Some(1),
                        Focus::Grid => {
                            let grid_inputs = [grid.rows, grid.cols].map(|value| {
                                cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()))
                            });
                            view.install_grid_fields(grid.clone(), grid_inputs, window, cx);
                            view.grid_field_focused = Some(0);
                        }
                        Focus::Label => {
                            let (_, label) = view.slot_metadata(token).unwrap();
                            let input = cx.new(|cx| InputState::new(window, cx).default_value(label.clone()));
                            view.install_slot_label(token, label, input, window, cx);
                            view.slot_label_focused = Some(token);
                        }
                    }
                    let focused_handle = |view: &Editor, cx: &App| -> FocusHandle {
                        match focused {
                            Focus::Refresh => view.current_refresh_fields().unwrap().inputs[1].focus_handle(cx),
                            Focus::Grid => view.current_grid_fields().unwrap().inputs[0].focus_handle(cx),
                            Focus::Label => view.slot_labels[&token].input.focus_handle(cx),
                        }
                    };
                    let source_focus = focused_handle(view, cx);
                    source_focus.focus(window, cx);
                    assert!(source_focus.is_focused(window));
                    for pass in 0..3 {
                        let source = view.mount.clone();
                        let ticket = view.recent_notes_begin_transfer(&source, cx).unwrap();
                        assert!(ticket.is_some());
                        view.rehosting = true;
                        view.mount = view.owner.attach();
                        let destination = view.mount.clone();
                        view.recent_notes_prepare_transfer(ticket, &source, &destination, window, cx).unwrap();
                        view.recent_notes_commit_transfer(ticket, &source, &destination, window, cx).unwrap();
                        let fields = view.current_refresh_fields().unwrap();
                        assert_eq!(fields.token, token);
                        assert_eq!(fields.inputs[0].read(cx).value().as_str(), "4.5");
                        assert_eq!(fields.inputs[1].read(cx).value().as_str(), "2.5");
                        assert!(focused_handle(view, cx).is_focused(window), "destination retains field focus");
                        if pass == 2 {
                            view.mount = view.owner.attach();
                            let restored = view.mount.clone();
                            view.recent_notes_restore_transfer(ticket, &source, &restored, window, cx).unwrap();
                            let fields = view.current_refresh_fields().unwrap();
                            assert_eq!(fields.inputs[0].read(cx).value().as_str(), "4.5");
                            assert_eq!(fields.inputs[1].read(cx).value().as_str(), "2.5");
                            assert!(focused_handle(view, cx).is_focused(window), "rollback retains field focus");
                        }
                        view.rehosting = false;
                        view.recent_notes_transfer = None;
                    }
                }
            }
        }).unwrap();
    }

    #[test]
    fn dashboard_refresh_fields_preserve_fractional_values_and_reject_nonfinite_text() {
        assert_eq!(Number::parse("12.5", 2.), 12.5);
        assert_eq!(Number::parse(" 1e2 ", 2.), 100.);
        assert_eq!(Number::parse("0.5", 2.), 1.);
        assert_eq!(Number::parse("301", 2.), 300.);
        for invalid in ["", "NaN", "inf", "−"] {
            assert_eq!(Number::parse(invalid, 2.), 2.);
        }
        for widget in [
            "system",
            "system_controls",
            "system_status",
            "volume",
            "stopwatch",
            "browser_tabs",
            "layouts",
        ] {
            let config = settings(widget, serde_json::json!({
                "refresh_interval_secs": 2.5, "refresh_throttle_secs": 1.5, "refresh_mode": "throttled"
            })).unwrap();
            assert_eq!(config.interval, 2.5);
            assert_eq!(config.throttle, 1.5);
            assert!(Number::Throttle.visible(config));
        }
        assert!(!Number::Throttle.visible(settings("layouts", serde_json::Value::Null).unwrap()));
        assert!(settings("system", serde_json::json!({"refresh_mode":"invalid"})).is_none());
        assert!(settings("unknown", serde_json::Value::Null).is_none());
        let _ = RefreshMode::Auto;
    }
}
