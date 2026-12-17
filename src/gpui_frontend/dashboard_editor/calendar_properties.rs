//! Calendar widget properties staged through the canonical checked Dashboard draft.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::dashboard::checked_editor::{
    CalendarProperty, CalendarSettings,
};

const DEFAULT_DATE: usize = 0;
const RANGE_DAYS: usize = 1;
const MAX_ITEMS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum CalendarControl {
    Mode,
    Date,
    Range,
    Limit,
    Completed,
    Tags,
    Compact,
}

impl CalendarControl {
    pub(super) const ALL: [Self; 7] = [
        Self::Mode, Self::Date, Self::Range, Self::Limit,
        Self::Completed, Self::Tags, Self::Compact,
    ];

    pub(super) fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Checkbox, ComboBox, Slider, TextEntry};
        match self {
            Self::Mode => ("calendar/mode", "Calendar mode", ComboBox),
            Self::Date => ("calendar/default-date", "Default date", TextEntry),
            Self::Range => ("calendar/range-days", "Calendar range", Slider),
            Self::Limit => ("calendar/max-items", "Calendar item limit", Slider),
            Self::Completed => ("calendar/include-completed", "Include completed events", Checkbox),
            Self::Tags => ("calendar/show-tags", "Show tags", Checkbox),
            Self::Compact => ("calendar/compact", "Compact layout", Checkbox),
        }
    }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 3],
    pub(super) valid: bool,
    pub(super) mode_focus: FocusHandle,
    pub(super) mode_popup: FocusHandle,
    pub(super) mode_above: Rc<std::cell::Cell<bool>>,
    toggles: [FocusHandle; 3],
    _events: Vec<Subscription>,
}

impl Fields {
    fn receipt(&self, cx: &App) -> Receipt {
        Receipt {
            inputs: self.identity(),
            text: self.inputs.each_ref().map(|input| input.read(cx).value()),
            composing: self.composing(cx),
        }
    }

    fn composing(&self, cx: &App) -> bool {
        self.inputs.iter().any(|input| input.read(cx).has_active_composition())
    }

    pub(super) fn identity(&self) -> [EntityId; 3] {
        self.inputs.each_ref().map(|input| input.entity_id())
    }

    pub(super) fn focus(&self, role: CalendarControl, cx: &App) -> FocusHandle {
        match role {
            CalendarControl::Mode => self.mode_focus.clone(),
            CalendarControl::Date => self.inputs[DEFAULT_DATE].focus_handle(cx),
            CalendarControl::Range => self.inputs[RANGE_DAYS].focus_handle(cx),
            CalendarControl::Limit => self.inputs[MAX_ITEMS].focus_handle(cx),
            CalendarControl::Completed => self.toggles[0].clone(),
            CalendarControl::Tags => self.toggles[1].clone(),
            CalendarControl::Compact => self.toggles[2].clone(),
        }
    }
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                if editor.current_calendar_fields().is_none()
                    && !self.disabled
                    && editor.calendar_edit_allowed(window, cx)
                {
                    editor.schedule_recent_notes_fields(window, cx);
                }
                editor.render_calendar_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

fn values_for(config: &CalendarSettings) -> [String; 3] {
    [
        config.default_date.clone().unwrap_or_default(),
        config.range_days.to_string(),
        config.max_items.to_string(),
    ]
}

fn values_for_mount(
    config: &CalendarSettings,
    previous: Option<[String; 3]>,
) -> [String; 3] {
    previous.unwrap_or_else(|| values_for(config))
}

fn parse_calendar_number(text: &str, min: u32, max: u32) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}

fn edited_date(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Receipt {
    inputs: [EntityId; 3],
    text: [SharedString; 3],
    composing: bool,
}

impl Receipt {
    fn pending(&self, config: &CalendarSettings) -> bool {
        self.text.iter().zip(values_for(config)).any(|(text, saved)| text.as_str() != saved)
    }

    fn settle(&self, mut config: CalendarSettings) -> Result<CalendarSettings, &'static str> {
        if self.composing {
            return Err("Finish composing the Calendar property before continuing.");
        }
        let date = self.text[DEFAULT_DATE].as_str();
        if date != config.default_date.as_deref().unwrap_or_default() {
            config.default_date = edited_date(date);
        }
        config.range_days = parse_calendar_number(self.text[RANGE_DAYS].as_str(), 1, 30)
            .ok_or("Range days must be between 1 and 30.")?;
        config.max_items = parse_calendar_number(self.text[MAX_ITEMS].as_str(), 1, 50)
            .ok_or("Max items must be between 1 and 50.")? as usize;
        Ok(config)
    }
}

impl Editor {
    pub(super) fn current_calendar_fields(&self) -> Option<&Fields> {
        self.calendar_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn calendar_config(&self, token: SlotToken) -> Option<CalendarSettings> {
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "calendar" {
            return None;
        }
        if slot.settings.is_null() {
            return Some(CalendarSettings::default());
        }
        serde_json::from_value(slot.settings).ok()
    }

    pub(super) fn focused_calendar_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_calendar_fields()?.inputs.iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn calendar_pending(&self, cx: &App) -> bool {
        self.current_calendar_fields().filter(|fields| fields.valid).is_some_and(|fields| {
            self.calendar_config(fields.token).is_none_or(|config| fields.receipt(cx).pending(&config))
        })
    }

    pub(super) fn calendar_receipt(&self, cx: &App) -> Option<Receipt> {
        let fields = self.current_calendar_fields().filter(|fields| fields.valid)?;
        Some(fields.receipt(cx))
    }

    pub(super) fn calendar_composing(&self, cx: &App) -> bool {
        self.current_calendar_fields().is_some_and(|fields| fields.composing(cx))
    }

    pub(super) fn calendar_edit_allowed(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn sync_calendar_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_calendar_fields().is_some() {
            return;
        }
        let Some(token) = self.selected else {
            self.calendar_fields = None;
            return;
        };
        if !self
            .slot_metadata(token)
            .is_some_and(|(slot, _)| slot.widget == "calendar")
        {
            self.calendar_fields = None;
            return;
        }
        if !self.calendar_edit_allowed(window, cx) {
            return;
        }

        let previous = self
            .calendar_fields
            .as_ref()
            .filter(|fields| fields.valid && fields.token == token)
            .map(|fields| {
                fields
                    .inputs
                    .each_ref()
                    .map(|input| input.read(cx).value().to_string())
            });
        // Retain a reset-only mount on ambiguous raw keys. Otherwise each
        // render would retry the same failed materialization and notify again.
        let config = self.set_calendar_property(token, CalendarProperty::Materialize, cx);
        let valid = config.is_some();
        let inputs = values_for_mount(&config.unwrap_or_default(), previous).map(|value| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        });
        self.install_calendar_fields(token, inputs, valid, window, cx);
    }

    pub(super) fn install_calendar_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 3],
        valid: bool,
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
                        if !view.current_calendar_fields().is_some_and(|fields| {
                            fields.valid && fields.token == token
                                && fields.mount.matches(&mount)
                                && &fields.inputs[index] == input
                        }) {
                            return;
                        }
                        match event {
                            InputEvent::Change => {
                                view.apply_calendar_input(token, index, window, cx);
                            }
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                view.settle_calendar_fields(window, cx);
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.calendar_fields = Some(Fields {
            token,
            mount,
            inputs,
            valid,
            mode_focus: cx.focus_handle(),
            mode_popup: cx.focus_handle(),
            mode_above: Default::default(),
            toggles: std::array::from_fn(|_| cx.focus_handle()),
            _events: events,
        });
    }

    fn apply_calendar_input(
        &mut self,
        token: SlotToken,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.calendar_edit_allowed(window, cx) || self.calendar_composing(cx) {
            return;
        }
        let Some(fields) = self.current_calendar_fields() else {
            return;
        };
        let Some(input) = fields.inputs.get(index) else {
            return;
        };
        let value = input.read(cx).value().to_string();
        let Some(mut config) = self.calendar_config(token) else {
            return;
        };
        match index {
            DEFAULT_DATE => config.default_date = edited_date(&value),
            RANGE_DAYS => {
                let Some(value) = parse_calendar_number(&value, 1, 30) else {
                    return;
                };
                config.range_days = value;
            }
            MAX_ITEMS => {
                let Some(value) = parse_calendar_number(&value, 1, 50) else {
                    return;
                };
                config.max_items = value as usize;
            }
            _ => return,
        }
        self.set_calendar_property(token, CalendarProperty::Edit(config), cx);
    }

    pub(super) fn settle_calendar_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_calendar_fields().filter(|fields| fields.valid) else {
            return true;
        };
        if !self.calendar_edit_allowed(window, cx) {
            return false;
        }
        let token = fields.token;
        let inputs = fields.inputs.clone();
        let Some(config) = self.calendar_config(token) else {
            self.status = Some("Calendar settings are no longer available.".into());
            cx.notify();
            return false;
        };
        let config = match fields.receipt(cx).settle(config) {
            Ok(config) => config,
            Err(message) => {
                self.status = Some(message.into());
                cx.notify();
                return false;
            }
        };
        let Some(updated) =
            self.set_calendar_property(token, CalendarProperty::Edit(config), cx)
        else {
            return false;
        };
        for (input, value) in inputs.iter().zip(values_for(&updated)) {
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        true
    }

    pub(super) fn set_calendar_property(
        &mut self,
        token: SlotToken,
        property: CalendarProperty,
        cx: &mut Context<Self>,
    ) -> Option<CalendarSettings> {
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
                    .set_calendar_property(token, &expected, property)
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
                }
                self.status = edit.parse_error;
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

    fn review_calendar_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.calendar_edit_allowed(window, cx) {
            return;
        }
        if self.calendar_composing(cx) {
            self.status = Some("Finish composing the Calendar property before resetting it.".into());
            cx.notify();
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.calendar_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.calendar_composing(cx)
                    || view.calendar_receipt(cx) != receipt
                    || view
                        .set_calendar_property(token, CalendarProperty::Reset, cx)
                        .is_none()
                {
                    return false;
                }
                view.calendar_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn render_calendar_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "calendar" {
            return None;
        }
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let mount = self.mount.clone();
        let revision = self.revision;
        let reset = Button::new("dashboard-calendar-properties-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.selected == Some(token)
                    && view.mount_is_current(&mount)
                    && view.revision == revision
                {
                    view.review_calendar_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("dashboard-calendar-properties")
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
                    .child(Label::new("Widget: calendar"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "calendar", disabled, reset, cx)),
            );
        let Some(config) = self.calendar_config(token)
            .filter(|_| self.current_calendar_fields().is_none_or(|fields| fields.valid))
        else {
            return Some(
                panel
                    .child(Label::new(
                        "Calendar settings are invalid or ambiguous. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        };
        let Some(fields) = self
            .current_calendar_fields()
            .filter(|fields| fields.token == token)
        else {
            return Some(panel.into_any_element());
        };
        let fields_mount = fields.mount.clone();
        let fields_inputs = fields.inputs.clone();
        let current = move |view: &Editor| {
            view.selected == Some(token)
                && view.mount_is_current(&fields_mount)
                && view.revision == revision
                && view.current_calendar_fields().is_some_and(|fields| {
                    fields.token == token && fields.mount.matches(&fields_mount)
                        && fields.inputs == fields_inputs
                })
        };
        let weak = cx.weak_entity();
        let bindings = self.calendar_bindings(token, disabled);
        let menu = self.calendar_mode_menu(fields, config.mode, disabled, cx);
        let mode_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(Label::new("View").text_sm())
            .child(bindings.calendar_control(CalendarControl::Mode, menu, cx));
        let input_row = |role, label: &'static str, index: usize| {
            let input = Input::new(&fields.inputs[index])
                .small()
                .aria_label(label)
                .readonly(disabled);
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(label).text_sm())
                .child(
                    div()
                        .min_w_0()
                        .when(index == DEFAULT_DATE, |row| row.flex_1().max_w(px(280.)))
                        .when(index != DEFAULT_DATE, |row| row.w(px(72.)))
                        .child(bindings.calendar_control(role, input, cx)),
                )
        };
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.control_border);
        let accent = appearance::to_hsla(palette.accent);
        let foreground = appearance::to_hsla(palette.primary_text);
        let toggle = |role, id: &'static str,
                      label: &'static str,
                      checked: bool,
                      update: fn(&mut CalendarSettings, bool)| {
            let edit_current = current.clone();
            let weak = weak.clone();
            let checkbox = Checkbox::new(id)
                .track_focus(&fields.focus(role, cx))
                .tab_stop(!disabled)
                .checked(checked)
                .disabled(disabled)
                .accessibility_label(label)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            CheckboxIndicator::new()
                                .checked(checked)
                                .size(px(16.))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(border.clone())
                                .when(checked, |indicator| {
                                    indicator
                                        .bg(accent.clone())
                                        .text_color(foreground.clone())
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(Label::new(label).text_sm()),
                )
                .on_change(move |state, _, window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if !edit_current(view)
                            || !view.calendar_edit_allowed(window, cx)
                            || !view.settle_calendar_fields(window, cx)
                        {
                            return;
                        }
                        let Some(mut config) = view.calendar_config(token) else {
                            return;
                        };
                        update(&mut config, state == CheckboxState::Checked);
                        view.set_calendar_property(token, CalendarProperty::Edit(config), cx);
                    });
                });
            div().flex().child(bindings.calendar_control(role, checkbox, cx))
        };
        fn set_show_completed(config: &mut CalendarSettings, value: bool) {
            config.show_completed = value;
        }
        fn set_show_tags(config: &mut CalendarSettings, value: bool) {
            config.show_tags = value;
        }
        fn set_compact(config: &mut CalendarSettings, value: bool) {
            config.compact = value;
        }

        Some(
            panel
                .child(mode_row)
                .child(input_row(CalendarControl::Date, "Default date", DEFAULT_DATE))
                .child(Label::new("Use today, tomorrow, next mon, or YYYY-MM-DD.").text_xs())
                .child(Label::new("List limits").text_sm())
                .child(input_row(CalendarControl::Range, "Range days", RANGE_DAYS))
                .child(input_row(CalendarControl::Limit, "Max items", MAX_ITEMS))
                .child(toggle(
                    CalendarControl::Completed,
                    "dashboard-calendar-show-completed",
                    "Include completed/past",
                    config.show_completed,
                    set_show_completed,
                ))
                .child(Label::new("Display").text_sm())
                .child(toggle(
                    CalendarControl::Tags,
                    "dashboard-calendar-show-tags",
                    "Show tags",
                    config.show_tags,
                    set_show_tags,
                ))
                .child(toggle(
                    CalendarControl::Compact,
                    "dashboard-calendar-compact",
                    "Compact layout",
                    config.compact,
                    set_compact,
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{EntityId, Receipt, SharedString, edited_date, parse_calendar_number, values_for, values_for_mount};
    use multi_launcher::dashboard::checked_editor::{CalendarProperty, CalendarSettings, DashboardDraft};

    #[test]
    fn calendar_editor_discard_receipts_and_settlement_follow_checked_draft_and_rehost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let defaults = CalendarSettings::default();
        let original = serde_json::json!({"slots":[{"widget":"calendar","row":0,"col":0,"settings":defaults}]});
        std::fs::write(&path, original.to_string()).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let expected = draft.slots()[0].slot.clone();
        let initial = draft.set_calendar_property(token, &expected, CalendarProperty::Materialize).unwrap();
        assert!(!initial.changed);
        let clean = Receipt {
            inputs: [EntityId::from(1), EntityId::from(2), EntityId::from(3)],
            text: values_for(&initial.config).map(SharedString::from),
            composing: false,
        };
        assert!(!clean.pending(&initial.config));
        let mut pending = clean.clone();
        for (index, text) in [(1, ""), (1, "31"), (2, "51"), (2, "x")] {
            pending.text = clean.text.clone();
            pending.text[index] = text.into();
            assert!(pending.pending(&initial.config));
            assert!(pending != clean);
            assert!(pending.settle(initial.config.clone()).is_err());
        }
        let composing = Receipt { composing: true, ..clean.clone() };
        assert!(composing != clean);
        assert!(composing.settle(initial.config.clone()).is_err());
        assert_eq!(draft.slots()[0].slot, expected);

        pending.text = [" tomorrow ".into(), "14".into(), "20".into()];
        let edited = pending.settle(initial.config).unwrap();
        let result = draft.set_calendar_property(token, &expected, CalendarProperty::Edit(edited)).unwrap();
        assert!(result.changed);
        assert_eq!(result.config.default_date.as_deref(), Some("tomorrow"));
        let settled = Receipt { text: values_for(&result.config).map(SharedString::from), ..pending };
        let remounted = Receipt {
            inputs: [EntityId::from(4), EntityId::from(5), EntityId::from(6)],
            ..settled.clone()
        };
        assert!(remounted != settled);
        assert!(!remounted.pending(&result.config));
        assert_eq!(remounted.settle(result.config.clone()).unwrap(), result.config);
        assert_eq!(std::fs::read_to_string(path).unwrap(), original.to_string());
    }

    #[test]
    fn calendar_fields_rebuild_from_pending_text_across_editor_mounts() {
        let config = CalendarSettings {
            default_date: Some("next mon".into()),
            range_days: 7,
            max_items: 8,
            ..CalendarSettings::default()
        };
        let pending = ["tomorrow".into(), "12".into(), "17".into()];
        assert_eq!(
            values_for_mount(&config, Some(pending.clone())),
            pending
        );
        assert_eq!(values_for_mount(&config, None), values_for(&config));
    }

    #[test]
    fn calendar_property_text_uses_stock_date_and_numeric_bounds() {
        assert_eq!(edited_date("  next mon  "), Some("next mon".into()));
        assert_eq!(edited_date("  "), None);
        assert_eq!(parse_calendar_number(" 30 ", 1, 30), Some(30));
        assert_eq!(parse_calendar_number("0", 1, 30), None);
        assert_eq!(parse_calendar_number("31", 1, 30), None);
        assert_eq!(parse_calendar_number("12x", 1, 50), None);
    }
}
