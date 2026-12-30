use super::*;
use gpui_kit::base::Selectable as _;
use multi_launcher::date_arithmetic::{
    DateOffsetRequest, DateOffsetUnit, FoldChoice, LocalResolution, NamedTimeZone, MAX_ZONE_TARGETS,
    apply_offset_request, convert_to_time_zones, parse_anchor, resolve_local_datetime, search_time_zones,
};
use chrono::{Months, Weekday};

const SUGGESTIONS: usize = 8;

#[derive(Clone, Copy)]
enum ZoneAction {
    Source(NamedTimeZone),
    Add(NamedTimeZone),
    Remove(NamedTimeZone),
    Fold(FoldChoice),
}

#[derive(Clone, Copy)]
pub(super) enum CalendarAction { Month(NaiveDate), Day(NaiveDate) }

pub(super) fn calendar_grid(
    jump: &jump::Jump, cx: &App,
    id: &str, label: &'static str, month: NaiveDate, selected: Option<NaiveDate>,
    apply: impl Fn(CalendarAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let navigate = |name: &'static str, next: Option<NaiveDate>| {
        let apply = apply.clone();
        let button=Button::new(format!("{id}-{name}")).small().label(name)
            .accessibility_label(format!("{label} {name}")).disabled(next.is_none())
            .on_click(move |_, window, app| {
                if let Some(next) = next { apply(CalendarAction::Month(next), window, app); }
            });
        if next.is_some() {
            jump.button(&format!("{id}-{name}"), button, cx)
        } else {
            button.into_any_element()
        }
    };
    let mut calendar = div().id(id.to_owned()).flex().flex_col().gap_1()
        .child(div().flex().items_center().flex_wrap().gap_1()
            .child(navigate("Previous month", month.checked_sub_months(Months::new(1))))
            .child(Label::new(month.format("%B %Y").to_string()).id(format!("{id}-month")))
            .child(navigate("Next month", month.checked_add_months(Months::new(1)))));
    let mut headings = div().flex().gap_1();
    for weekday in [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat, Weekday::Sun] {
        headings = headings.child(Label::new(weekday.to_string()).id(format!("{id}-{weekday}")).w(px(36.)));
    }
    calendar = calendar.child(headings);
    let leading = month.weekday().num_days_from_monday();
    let mut week = div().flex().gap_1();
    for _ in 0..leading { week = week.child(div().w(px(36.))); }
    for day in 1..=31 {
        let Some(date) = month.with_day(day) else { break; };
        let apply = apply.clone();
        week = week.child(jump.calendar_or_button(&format!("{id}-{date}"), Button::new(format!("{id}-day-{day}")).small()
            .w(px(36.)).label(day.to_string()).accessibility_label(format!("{label} {date}"))
            .when(selected == Some(date), |button| button.primary())
            .on_click(move |_, window, app| apply(CalendarAction::Day(date), window, app)), cx));
        if (leading + day) % 7 == 0 {
            calendar = calendar.child(week);
            week = div().flex().gap_1();
        }
    }
    calendar.child(week).into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Between,
    Offset,
    Zones,
    Schedule,
}

fn field_visible(mode: Mode, index: usize, include_time: bool) -> bool {
    match mode {
        Mode::Between => false,
        Mode::Schedule => (8..=11).contains(&index),
        Mode::Offset => matches!(index, 0 | 1 | 7) || (index == 2 && include_time),
        Mode::Zones => (3..=6).contains(&index),
    }
}

const UNITS: [(DateOffsetUnit, &str); 10] = [
    (DateOffsetUnit::Day, "days"),
    (DateOffsetUnit::Week, "weeks"),
    (DateOffsetUnit::Month, "months"),
    (DateOffsetUnit::Year, "years"),
    (DateOffsetUnit::Hour, "hours"),
    (DateOffsetUnit::Minute, "minutes"),
    (DateOffsetUnit::Second, "seconds"),
    (DateOffsetUnit::Millisecond, "milliseconds"),
    (DateOffsetUnit::Microsecond, "microseconds"),
    (DateOffsetUnit::Nanosecond, "nanoseconds"),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub(super) mode: Mode,
    // Anchor, amount, anchor time, zone date, zone time, source, target search, anchor date.
    pub(super) fields: [String; 12],
    targets: Vec<String>,
    include_time: bool,
    subtract: bool,
    unit: DateOffsetUnit,
    fold: Option<FoldChoice>,
    pub(super) error: Option<String>,
    calendar: Option<(usize, NaiveDate)>,
    pub(super) schedule: super::schedule::Draft,
}

impl Draft {
    pub(super) fn new(reference: NaiveDateTime) -> Self {
        Self {
            mode: Mode::Between,
            fields: [
                "now".into(), "1".into(), format_time(reference.time()),
                reference.date().to_string(), format_time(reference.time()),
                "UTC".into(), String::new(), reference.date().to_string(),
                reference.date().to_string(), format_time(reference.time()), "UTC".into(), "7".into(),
            ],
            targets: vec!["Europe/London".into()],
            include_time: true,
            subtract: false,
            unit: DateOffsetUnit::Day,
            fold: None,
            error: None,
            calendar: None,
            schedule: super::schedule::Draft::default(),
        }
    }

    pub(super) fn edit(&mut self, index: usize, value: String, reference: NaiveDateTime) {
        if self.fields[index] == value {
            return;
        }
        self.fields[index] = value;
        if matches!(index, 3 | 7 | 8) && let Some((active, _)) = self.calendar
            && active == index && let Ok(date) = parse_date(&self.fields[index])
            && let Some(month) = date.with_day(1) {
            self.calendar = Some((index, month));
        }
        if index >= 8 { self.schedule.clear_selection(); }
        if index == 0 {
            self.sync_anchor(reference);
        } else if index == 2 || index == 7 {
            self.write_anchor();
        }
        if (3..=5).contains(&index) {
            self.fold = None;
        }
        self.error = None;
    }

    fn apply_calendar(&mut self, index: usize, month: NaiveDate, source: &str, action: CalendarAction, reference: NaiveDateTime) -> bool {
        if self.calendar != Some((index, month)) || self.fields[index] != source { return false; }
        match action {
            CalendarAction::Month(next) => {
                self.calendar = Some((index, next));
                false
            }
            CalendarAction::Day(date) if date.with_day(1) == Some(month) => {
                let value = date.to_string();
                let changed = value != source;
                // The stock calendar remains expanded after choosing a day.
                self.edit(index, value, reference);
                changed
            }
            _ => false,
        }
    }

    fn sync_anchor(&mut self, reference: NaiveDateTime) {
        if let Ok(anchor) = parse_anchor(&self.fields[0], reference) {
            match anchor {
                DateValue::Date(date) => {
                    self.fields[7] = date.to_string();
                    self.include_time = false;
                }
                DateValue::DateTime(value) => {
                    self.fields[7] = value.date().to_string();
                    self.fields[2] = format_time(value.time());
                    self.include_time = true;
                }
            }
            if self.calendar.is_some_and(|(index, _)| index == 7)
                && let Ok(date) = parse_date(&self.fields[7]) && let Some(month) = date.with_day(1) {
                self.calendar = Some((7, month));
            }
        }
    }

    fn write_anchor(&mut self) {
        self.fields[0] = if self.include_time {
            format!("{} {}", self.fields[7], self.fields[2])
        } else {
            self.fields[7].clone()
        };
        self.error = None;
    }

    fn offset(&self, reference: NaiveDateTime) -> Result<(String, String), String> {
        let anchor = parse_anchor(&self.fields[0], reference).map_err(|e| e.to_string())?;
        let anchor = match (anchor, self.include_time) {
            (DateValue::Date(date), true) => DateValue::DateTime(
                date.and_time(parse_time(&self.fields[2]).map_err(|e| format!("Anchor time: {e}"))?),
            ),
            (DateValue::DateTime(value), false) => DateValue::Date(value.date()),
            (value, _) => value,
        };
        let magnitude = self.fields[1].trim().parse::<i64>().ok()
            .filter(|value| *value >= 0)
            .ok_or_else(|| "Enter a nonnegative whole-number amount.".to_owned())?;
        let amount = if self.subtract { -magnitude } else { magnitude };
        let result = apply_offset_request(anchor, DateOffsetRequest { amount, unit: self.unit })
            .map_err(|e| e.to_string())?;
        let display = match result {
            DateValue::Date(date) => format!("{} ({})", date.format("%Y-%m-%d"), date.weekday()),
            DateValue::DateTime(value) => format!("{} {} ({})", value.date(), format_time(value.time()), value.weekday()),
        };
        let anchor = match anchor {
            DateValue::Date(date) => date.format("%A, %B %-d, %Y").to_string(),
            DateValue::DateTime(value) => format!("{} {}", value.date().format("%A, %B %-d, %Y"), format_time(value.time())),
        };
        let unit = UNITS.iter().find(|(unit, _)| *unit == self.unit).map_or("days", |(_, label)| *label).to_ascii_lowercase();
        let (verb, preposition) = if self.subtract { ("Subtract", "from") } else { ("Add", "to") };
        let copy = format!("{verb} {magnitude} {unit} {preposition} {anchor} = {display}");
        Ok((display, copy))
    }

    fn resolution(&self) -> Result<LocalResolution, String> {
        let date = parse_date(&self.fields[3]).map_err(|e| format!("Local date: {e}"))?;
        let time = parse_time(&self.fields[4]).map_err(|e| format!("Local time: {e}"))?;
        let zone = NamedTimeZone::parse(&self.fields[5]).map_err(|e| e.to_string())?;
        resolve_local_datetime(date.and_time(time), zone).map_err(|e| e.to_string())
    }

    fn apply_zone(&mut self, expected: &Self, action: ZoneAction) {
        if self.mode != Mode::Zones || &*self != expected { return; }
        match action {
            ZoneAction::Source(zone) => self.edit(5, zone.name().into(), NaiveDateTime::MIN),
            ZoneAction::Add(zone) if self.targets.len() < MAX_ZONE_TARGETS
                && !self.targets.iter().any(|name| name == zone.name())
                && search_time_zones(&self.fields[6], SUGGESTIONS).is_ok_and(|zones| zones.contains(&zone)) =>
                self.targets.push(zone.name().into()),
            ZoneAction::Remove(zone) => self.targets.retain(|name| name != zone.name()),
            ZoneAction::Fold(choice) if matches!(self.resolution(), Ok(LocalResolution::Ambiguous { .. })) =>
                self.fold = Some(choice),
            _ => return,
        }
        self.error = None;
    }

    fn zones(&self) -> Result<String, String> {
        let resolution = self.resolution()?;
        if let LocalResolution::Nonexistent { explanation, .. } = &resolution {
            return Err(explanation.clone());
        }
        let source = resolution.select(self.fold).map_err(|e| e.to_string())?;
        if self.targets.is_empty() { return Ok(source.display_label()); }
        let targets = self.targets.iter().map(|name| NamedTimeZone::parse(name))
            .collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        let converted = convert_to_time_zones(&source, &targets).map_err(|e| e.to_string())?;
        Ok(std::iter::once(format!("Source — {}", source.display_label())).chain(converted.iter().map(|zone| zone.display_label()))
            .collect::<Vec<_>>().join("\n"))
    }

    fn zone_output(&self) -> Result<String, String> {
        if (self.fold.is_none() || self.targets.is_empty())
            && let LocalResolution::Ambiguous { earlier, later, .. } = self.resolution()?
        {
            return Ok(format!("Earlier — {}\nLater — {}", earlier.display_label(), later.display_label()));
        }
        self.zones()
    }
}

pub(super) struct Inputs {
    pub(super) fields: Vec<Entity<InputState>>,
}

impl Inputs {
    pub(super) fn flush(&self, session: &mut BetweenSession, cx: &App) {
        let accepted = session.extra.fields.clone();
        for (index, input) in self.fields.iter().enumerate() {
            if field_visible(session.extra.mode, index, session.extra.include_time) {
                let text = input.read(cx).value().to_string();
                if accepted[index] != text {
                    let reference = session.reference;
                    session.reference_refreshed = false;
                    session.extra.edit(index, text, reference);
                }
            }
        }
    }

    pub(super) fn between(&self, session: &BetweenSession) -> bool {
        session.extra.mode == Mode::Between
    }

    pub(super) fn has_composition(&self, cx: &App) -> bool {
        self.fields.iter().any(|input| input.read(cx).has_active_composition())
    }

    pub(super) fn focus_first(&self, session: &Arc<Mutex<BetweenSession>>, window: &mut Window, cx: &mut Context<BetweenPresenter>) -> bool {
        let index = session.lock().ok().and_then(|session| match session.extra.mode {
            Mode::Between => None,
            Mode::Offset => Some(0),
            Mode::Zones => Some(3),
            Mode::Schedule => Some(8),
        });
        if let Some(input) = index.and_then(|index| self.fields.get(index)) {
            input.focus_handle(cx).focus(window, cx);
            return true;
        }
        false
    }

    pub(super) fn new(session: &Arc<Mutex<BetweenSession>>, window: &mut Window, cx: &mut Context<BetweenPresenter>) -> Self {
        let fields = session.lock().map(|s| s.extra.fields.clone()).unwrap_or_default();
        Self { fields: fields.into_iter().map(|value| cx.new(|cx| {
            InputState::new(window, cx).default_value(value)
        })).collect() }
    }

    pub(super) fn subscribe(&self, window: &mut Window, cx: &mut Context<BetweenPresenter>) -> Vec<Subscription> {
        self.fields.iter().enumerate().map(|(index, input)| {
            cx.subscribe_in(input, window, move |view, editor, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) || !editor_current(view.extra.fields.get(index), editor)
                    || !view.mount.is_current() || view.host != window.window_handle().window_id() {
                    return;
                }
                let authorized = view.current(window, cx);
                let text = editor.read(cx).value().to_string();
                let restore = view.session.lock().ok().and_then(|mut session| {
                    let visible = field_visible(session.extra.mode, index, session.extra.include_time);
                    if authorized && visible {
                        let reference = session.reference;
                        if session.extra.fields[index] != text { session.reference_refreshed = false; }
                        session.extra.edit(index, text, reference);
                        None
                    } else {
                        Some(session.extra.fields[index].clone())
                    }
                });
                if let Some(value) = restore {
                    editor.update(cx, |state, cx| state.set_value(value, window, cx));
                }
                view.sync_extra_inputs(index, window, cx);
                cx.notify();
            })
        }).collect()
    }
}

impl BetweenPresenter {
    pub(super) fn extra_date_row(&self, mode: Mode, index: usize, id: &'static str, label: &'static str, cx: &Context<Self>) -> AnyElement {
        let Some((draft, reference)) = self.session.lock().ok().map(|s| (s.extra.clone(), s.reference)) else {
            return Empty.into_any_element();
        };
        let source = draft.fields[index].clone();
        let calendar = draft.calendar.filter(|(active, _)| *active == index);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let expected = source.clone();
        let mut row = div().flex().flex_col().gap_1().w_full().min_w_0()
            .child(input_row(&self.jump, cx, id, label, &self.extra.fields[index]))
            .child(self.jump.button(&format!("{id}-toggle"), Button::new(format!("{id}-toggle")).small().label("Choose date…")
                .accessibility_label(format!("Choose {label}")).on_click(move |_, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if !refresh_current(&mount, &view.mount, view.current(window, cx)) || view.composing(cx) { return; }
                        view.extra_change(mode, window, cx, |draft| {
                            if draft.fields[index] != expected { return; }
                            draft.calendar = if draft.calendar.is_some_and(|(active, _)| active == index) { None }
                                else { parse_date(&draft.fields[index]).ok().unwrap_or(reference.date()).with_day(1).map(|month| (index, month)) };
                        });
                    });
                }), cx));
        if let Some((_, month)) = calendar {
            let owner = cx.weak_entity();
            let mount = self.mount.clone();
            row = row.child(calendar_grid(&self.jump, cx, &format!("{id}-calendar"), label, month, parse_date(&source).ok(),
                move |action, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if !refresh_current(&mount, &view.mount, view.current(window, cx)) || view.composing(cx)
                            || view.extra.fields[index].read(cx).value().as_str() != source.as_str() { return; }
                        let mut changed = false;
                        view.extra_change(mode, window, cx, |draft| {
                            changed = draft.apply_calendar(index, month, &source, action, reference);
                        });
                        if changed { view.sync_extra_inputs(usize::MAX, window, cx); }
                    });
                }));
        }
        row.into_any_element()
    }

    pub(super) fn extra_time_row(&self, mode: Mode, index: usize, id: &'static str, label: &'static str, cx: &Context<Self>) -> AnyElement {
        let input = &self.extra.fields[index];
        let source = input.read(cx).value().to_string();
        let expected = source.clone();
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        time_row(&self.jump, cx, id, label, input, &source, move |value, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !refresh_current(&mount, &view.mount, view.current(window, cx)) || view.composing(cx)
                    || view.extra.fields[index].read(cx).value().as_str() != expected.as_str() { return; }
                let changed = view.session.lock().ok().is_some_and(|mut session| {
                    if session.extra.mode != mode || !field_visible(mode, index, session.extra.include_time)
                        || session.extra.fields[index] != expected { return false; }
                    let reference = session.reference;
                    session.reference_refreshed = false;
                    session.extra.edit(index, value.clone(), reference);
                    true
                });
                if changed { view.sync_extra_inputs(usize::MAX, window, cx); }
                cx.notify();
            });
        })
    }

    fn zone_button(&self, draft: &Draft, id: String, label: String, action: ZoneAction, cx: &Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let expected = draft.clone();
        let mount = self.mount.clone();
        let accessibility = match action {
            ZoneAction::Add(zone) => format!("Add {}", zone.name()),
            ZoneAction::Remove(zone) => format!("Remove {}", zone.name()),
            _ => label.clone(),
        };
        self.jump.button(&id, Button::new(id.clone()).small().label(label).accessibility_label(accessibility).on_click(move |_, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !refresh_current(&mount, &view.mount, view.current(window, cx))
                    || !view.zone_inputs_current(&expected, cx)
                    || !view.session.lock().is_ok_and(|session| session.extra == expected) { return; }
                view.extra_change(Mode::Zones, window, cx, |draft| draft.apply_zone(&expected, action));
                if matches!(action, ZoneAction::Source(_)) { view.sync_extra_inputs(usize::MAX, window, cx); }
            });
        }), cx)
    }

    fn zone_inputs_current(&self, expected: &Draft, cx: &App) -> bool {
        !self.extra.has_composition(cx) && (3..=6).all(|index| {
            self.extra.fields[index].read(cx).value().as_str() == expected.fields[index].as_str()
        })
    }

    pub(super) fn sync_extra_inputs(&self, edited: usize, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self.session.lock().ok().map(|s| s.extra.fields.clone());
        if let Some(fields) = fields {
            for (index, value) in fields.into_iter().enumerate() {
                let input = &self.extra.fields[index];
                if index != edited && input.read(cx).value().as_str() != value {
                    input.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
        }
    }

    pub(super) fn studio_mode_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.session.lock().map(|s| s.extra.mode).unwrap_or(Mode::Between);
        let mut row = div().flex().w_full().min_w_0().flex_wrap().gap_2();
        for (target, label) in [(Mode::Between, "Between"), (Mode::Offset, "Add / Subtract"), (Mode::Zones, "Time zones"), (Mode::Schedule, "Schedule preview")] {
            let owner = cx.weak_entity();
            row = row.child(self.jump.button(&format!("date-studio-mode-{label}"), Button::new(format!("date-studio-mode-{label}")).small()
                .label(label).selected(mode == target).on_click(move |_, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current(window, cx) && let Ok(mut session) = view.session.lock()
                            && session.extra.mode == mode {
                            if target != mode { session.extra.schedule.invalidate(); }
                            session.extra.mode = target;
                            session.extra.error = None;
                        }
                        cx.notify();
                    });
                }), cx));
        }
        row
    }

    pub(super) fn extra_change(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Draft)) {
        if self.current(window, cx) && let Ok(mut session) = self.session.lock()
            && session.extra.mode == mode {
            session.reference_refreshed = false;
            change(&mut session.extra);
        }
        cx.notify();
    }

    pub(super) fn render_studio_modes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (draft, reference) = self.session.lock().ok().map(|s| (s.extra.clone(), s.reference))?;
        let mode = draft.mode;
        if mode == Mode::Between {
            return None;
        }
        if mode == Mode::Schedule {
            let mut body = div().flex().flex_col().gap_2().p_2().w_full().min_w_0()
                .child(self.studio_mode_buttons(cx))
                .child(Label::new(format!("Frozen reference: {}", reference.format("%Y-%m-%d %H:%M:%S%.f"))))
                .child(self.refresh_reference_button(cx))
                .child(self.studio_help(cx));
            if self.session.lock().is_ok_and(|s| s.reference_refreshed) {
                body = body.child(Label::new("Reference refreshed. Existing inputs are unchanged."));
            }
            return Some(div().size_full().min_h_0().min_w_0().overflow_y_scrollbar()
                .child(body.child(self.render_schedule(cx))).into_any_element());
        }
        let mut body = div().flex().flex_col().gap_2().p_2().w_full()
            .child(self.studio_mode_buttons(cx))
            .child(Label::new(format!("Frozen reference: {}", reference.format("%Y-%m-%d %H:%M:%S%.f"))));
        body = body.child(self.refresh_reference_button(cx)).child(self.studio_help(cx));
        if self.session.lock().is_ok_and(|s| s.reference_refreshed) {
            body = body.child(Label::new("Reference refreshed. Existing inputs are unchanged."));
        }
        if mode == Mode::Offset {
            body = body.child(Label::new("Apply one checked calendar or elapsed-time offset to an explicit anchor.").id("studio-offset-description"))
                .child(input_row(&self.jump, cx, "studio-anchor", "Anchor", &self.extra.fields[0]));
            let owner = cx.weak_entity();
            body = body.child(self.jump.button("studio-use-frozen-now", Button::new("studio-use-frozen-now").small().label("Use frozen now")
                .on_click(move |_, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current(window, cx) && let Ok(mut session) = view.session.lock()
                            && session.extra.mode == Mode::Offset {
                            session.extra.fields[0] = "now".into();
                            let reference = session.reference;
                            session.extra.sync_anchor(reference);
                        }
                        view.sync_extra_inputs(usize::MAX, window, cx);
                        cx.notify();
                    });
                }), cx));
            body = body.child(self.extra_date_row(mode, 7, "studio-anchor-date", "Anchor date", cx));
            {
                let owner = cx.weak_entity();
                let value = !draft.include_time;
                body = body.child(self.jump.button("studio-offset-time", Button::new("studio-offset-time").small()
                    .label("Use a local time").selected(draft.include_time)
                    .on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| view.extra_change(mode, window, cx, |draft| {
                            draft.include_time = value;
                            if value && draft.fields[2].trim().is_empty() { draft.fields[2] = format_time(reference.time()); }
                            draft.write_anchor();
                        }));
                        let _ = owner.update(app, |view, cx| view.sync_extra_inputs(usize::MAX, window, cx));
                    }), cx));
            }
            if draft.include_time { body = body.child(self.extra_time_row(mode, 2, "studio-anchor-time", "Anchor time", cx)); }
            body = body.child(input_row(&self.jump, cx, "studio-amount", "Amount", &self.extra.fields[1]));
            let mut operations = div().flex().flex_wrap().gap_1();
            for (subtract, label) in [(false, "Add"), (true, "Subtract")] {
                let owner = cx.weak_entity();
                operations = operations.child(self.jump.button(&format!("studio-offset-{label}"), Button::new(format!("studio-offset-{label}")).small()
                    .label(label).selected(draft.subtract == subtract)
                    .on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| view.extra_change(mode, window, cx, |draft| draft.subtract = subtract));
                    }), cx));
            }
            let unit_label = UNITS.iter().find(|(unit, _)| *unit == draft.unit).map_or("days", |(_, label)| *label);
            let owner = cx.weak_entity();
            let mount = self.mount.clone();
            let current_unit = draft.unit;
            let focus = self.jump.focus("studio-offset-unit", cx);
            let button = Button::new("studio-offset-unit").small().label(unit_label).track_focus(&focus)
                .accessibility_label(format!("Offset unit: {unit_label}"))
                .dropdown_menu(move |mut menu, _, _| {
                    for (unit, label) in UNITS {
                        let owner = owner.clone();
                        let mount = mount.clone();
                        menu = menu.item(PopupMenuItem::new(label).checked(unit == current_unit).on_click(move |_, window, app| {
                            let owner = owner.clone();
                            let mount = mount.clone();
                            window.defer(app, move |window, app| {
                                let _ = owner.update(app, |view, cx| {
                                    if !refresh_current(&mount, &view.mount, view.current(window, cx)) { return; }
                                    view.extra_change(mode, window, cx, |draft| {
                                        if draft.unit == current_unit { draft.unit = unit; }
                                    });
                                });
                            });
                        }));
                    }
                    menu
                });
            operations = operations.child(self.jump.wrap("studio-offset-unit", multi_launcher::launcher::jump_mode::TargetKind::ComboBox,
                focus, div().pr(self.jump.gutter(cx)).child(button), cx));
            body = body.child(operations);
        } else {
            body = body.child(Label::new(format!("Offline IANA rules {} · compare the same UTC instant in each target zone.",
                multi_launcher::date_arithmetic::ZONE_DATABASE_VERSION)).id("studio-zones-description"))
                .child(self.extra_date_row(mode, 3, "studio-zone-date", "Local date", cx))
                .child(self.extra_time_row(mode, 4, "studio-zone-time", "Local time", cx))
                .child(input_row(&self.jump, cx, "studio-zone-source", "Source zone", &self.extra.fields[5]));
            let mut sources = div().flex().flex_wrap().gap_1();
            if let Ok(zones) = search_time_zones(&draft.fields[5], SUGGESTIONS) {
                for zone in zones {
                    sources = sources.child(self.zone_button(&draft, format!("studio-zone-5-{}", zone.name()),
                        zone.name().into(), ZoneAction::Source(zone), cx));
                }
            }
            body = body.child(sources).child(input_row(&self.jump, cx, "studio-zone-targets", "Search target zones", &self.extra.fields[6]));
            if draft.targets.len() >= MAX_ZONE_TARGETS {
                body = body.child(Label::new(format!("Target limit: {MAX_ZONE_TARGETS} zones.")));
            } else if let Ok(zones) = search_time_zones(&draft.fields[6], SUGGESTIONS) {
                let mut suggestions = div().flex().flex_wrap().gap_1();
                for zone in zones {
                    if draft.targets.iter().any(|name| name == zone.name()) { continue; }
                    suggestions = suggestions.child(self.zone_button(&draft, format!("studio-zone-add-{}", zone.name()),
                        format!("+ {}", zone.name()), ZoneAction::Add(zone), cx));
                }
                body = body.child(suggestions);
            }
            let mut targets = div().flex().flex_wrap().gap_2();
            for name in &draft.targets {
                if let Ok(zone) = NamedTimeZone::parse(name) {
                    targets = targets.child(div().id(SharedString::from(format!("studio-zone-row-{name}")))
                        .flex().items_center().gap_1().child(Label::new(name.clone()))
                        .child(self.zone_button(&draft, format!("studio-zone-remove-{name}"),
                            "Remove".into(), ZoneAction::Remove(zone), cx)));
                }
            }
            body = body.child(targets);
            if let Ok(LocalResolution::Ambiguous { earlier, later, .. }) = draft.resolution() {
                body = body.child(Label::new("This local wall time occurs twice. Choose a specific instant."));
                for (choice, label) in [(FoldChoice::Earlier, earlier.display_label()), (FoldChoice::Later, later.display_label())] {
                    body = body.child(self.zone_button(&draft, format!("studio-fold-{choice:?}"),
                        format!("{} {choice:?} — {label}", if draft.fold == Some(choice) { "✓" } else { "" }),
                        ZoneAction::Fold(choice), cx));
                }
            }
        }
        let result = if mode == Mode::Offset { draft.offset(reference) } else { draft.zone_output().map(|text| (text.clone(), text)) };
        match result {
            Ok((display, text)) => {
                let shown_by_fold_buttons = mode == Mode::Zones && (draft.fold.is_none() || draft.targets.is_empty())
                    && matches!(draft.resolution(), Ok(LocalResolution::Ambiguous { .. }));
                if !shown_by_fold_buttons {
                    body = body.child(Label::new(display).id("studio-extra-result"));
                }
                let owner = cx.weak_entity();
                let expected = draft.clone();
                let mount = self.mount.clone();
                let label = if mode == Mode::Zones { "Copy current resolution" } else { "Copy result" };
                body = body.child(self.jump.button("studio-extra-copy", Button::new("studio-extra-copy").small().label(label)
                    .on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if !refresh_current(&mount, &view.mount, view.current(window, cx))
                                || view.composing(cx)
                                || (mode == Mode::Zones && !view.zone_inputs_current(&expected, cx)) { return; }
                            if let Ok(mut session) = view.session.lock() && session.extra == expected {
                                let current = if mode == Mode::Offset { session.extra.offset(session.reference).map(|(_, copy)| copy) } else { session.extra.zone_output() };
                                if let Ok(current) = current && current == text {
                                    session.extra.error = ArboardClipboardBackend.write_text(&current).err().map(|e| e.to_string());
                                }
                            }
                            cx.notify();
                        });
                    }), cx));
            }
            Err(error) => body = body.child(Label::new(error).text_color(cx.theme().danger)),
        }
        if let Some(error) = draft.error {
            body = body.child(Label::new(error).text_color(cx.theme().danger));
        }
        Some(div().size_full().min_h_0().min_w_0().overflow_y_scrollbar().child(body).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, DateOffsetUnit, FoldChoice, Mode, NaiveDate, NaiveDateTime, field_visible};

    #[test]
    fn field_visibility_matches_rendered_mode_and_time_controls() {
        for index in 0..8 {
            assert!(!field_visible(Mode::Between, index, true));
            assert_eq!(field_visible(Mode::Offset, index, true), matches!(index, 0 | 1 | 2 | 7));
            assert_eq!(field_visible(Mode::Offset, index, false), matches!(index, 0 | 1 | 7));
            assert_eq!(field_visible(Mode::Zones, index, true), (3..=6).contains(&index));
        }
    }

    fn reference() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 1, 31).unwrap().and_hms_opt(9, 0, 0).unwrap()
    }

    #[test]
    fn open_calendar_follows_valid_edits_to_its_own_date() {
        let mut draft = Draft::new(reference());
        let january = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let april = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
        draft.calendar = Some((3, january));
        draft.edit(3, "invalid".into(), reference());
        assert_eq!(draft.calendar, Some((3, january)));
        draft.edit(8, "2026-06-15".into(), reference());
        assert_eq!(draft.calendar, Some((3, january)));
        draft.edit(3, "2026-04-15".into(), reference());
        assert_eq!(draft.calendar, Some((3, april)));
    }

    #[test]
    fn calendar_day_selection_stays_open_and_rejects_stale_choices() {
        use super::CalendarAction;
        let mut draft = Draft::new(reference());
        let january = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let first = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        let second = NaiveDate::from_ymd_opt(2026, 1, 16).unwrap();
        let february = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        draft.calendar = Some((3, january));
        let original = draft.fields[3].clone();
        assert!(draft.apply_calendar(3, january, &original, CalendarAction::Day(first), reference()));
        assert_eq!(draft.calendar, Some((3, january)));
        assert_eq!(draft.fields[3], "2026-01-15");
        assert!(!draft.apply_calendar(3, january, &original, CalendarAction::Day(second), reference()));
        assert!(draft.apply_calendar(3, january, "2026-01-15", CalendarAction::Day(second), reference()));
        assert_eq!(draft.calendar, Some((3, january)));
        assert!(!draft.apply_calendar(3, january, "2026-01-16", CalendarAction::Month(february), reference()));
        assert_eq!(draft.calendar, Some((3, february)));
    }

    #[test]
    fn offset_uses_frozen_reference_and_checked_calendar_units() {
        let mut draft = Draft::new(reference());
        draft.unit = DateOffsetUnit::Month;
        assert_eq!(draft.offset(reference()).unwrap(), (
            "2026-02-28 09:00 (Sat)".into(),
            "Add 1 months to Saturday, January 31, 2026 09:00 = 2026-02-28 09:00 (Sat)".into(),
        ));
        let refreshed = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap().and_hms_opt(10, 0, 0).unwrap();
        assert_eq!(draft.offset(refreshed).unwrap().0, "2026-03-01 10:00 (Sun)");
        draft.edit(1, "-1".into(), reference());
        assert!(draft.offset(reference()).is_err());
        draft.edit(1, "1".into(), reference());
        draft.include_time = false;
        draft.unit = DateOffsetUnit::Hour;
        assert!(draft.offset(reference()).is_err());
    }

    #[test]
    fn zone_fold_requires_choice_and_source_edits_clear_it() {
        let mut draft = Draft::new(reference());
        draft.edit(3, "2026-11-01".into(), reference());
        draft.edit(4, "01:30".into(), reference());
        draft.edit(5, "America/New_York".into(), reference());
        assert!(draft.zones().is_err());
        draft.fold = Some(FoldChoice::Later);
        assert!(draft.zones().is_ok());
        draft.edit(3, "2026-03-08".into(), reference());
        draft.edit(4, "02:30".into(), reference());
        assert_eq!(draft.fold, None);
        assert!(draft.zones().is_err());
        draft.edit(4, "03:30".into(), reference());
        assert!(draft.zones().is_ok());
        draft.edit(6, "invalid/zone".into(), reference());
        assert!(draft.zones().is_ok(), "unsubmitted target search cannot change conversion");
        draft.targets.push("invalid/zone".into());
        assert!(draft.zones().is_err());
    }

    #[test]
    fn zone_copy_formats_both_fold_instants_then_selected_source_and_targets() {
        let mut draft = Draft::new(reference());
        draft.mode = Mode::Zones;
        draft.edit(3, "2026-11-01".into(), reference());
        draft.edit(4, "01:30".into(), reference());
        draft.edit(5, "America/New_York".into(), reference());
        let super::LocalResolution::Ambiguous { earlier, later, .. } = draft.resolution().unwrap() else { panic!() };
        let both = format!("Earlier — {}\nLater — {}", earlier.display_label(), later.display_label());
        assert_eq!(draft.zone_output().unwrap(), both);
        draft.apply_zone(&draft.clone(), super::ZoneAction::Fold(FoldChoice::Later));
        let london = super::NamedTimeZone::parse("Europe/London").unwrap();
        let converted = super::convert_to_time_zones(&later, &[london]).unwrap();
        assert_eq!(draft.zone_output().unwrap(), format!("Source — {}\n{}", later.display_label(), converted[0].display_label()));
        draft.targets.clear();
        assert_eq!(draft.zone_output().unwrap(), both);
        draft.edit(3, "2026-03-08".into(), reference());
        draft.edit(4, "02:30".into(), reference());
        assert!(draft.zone_output().is_err());
    }

    #[test]
    fn zone_targets_require_current_search_exact_identity_and_capacity() {
        use super::{NamedTimeZone, ZoneAction, MAX_ZONE_TARGETS};
        let mut draft = Draft::new(reference());
        draft.mode = Mode::Zones;
        let tokyo = NamedTimeZone::parse("Asia/Tokyo").unwrap();
        let before = draft.clone();
        draft.edit(6, "tokyo".into(), reference());
        draft.apply_zone(&before, ZoneAction::Add(tokyo));
        assert_eq!(draft.targets, ["Europe/London"]);
        draft.apply_zone(&draft.clone(), ZoneAction::Add(tokyo));
        draft.apply_zone(&draft.clone(), ZoneAction::Add(tokyo));
        assert_eq!(draft.targets, ["Europe/London", "Asia/Tokyo"]);
        let stale = draft.clone();
        draft.edit(6, "london".into(), reference());
        draft.apply_zone(&stale, ZoneAction::Remove(tokyo));
        assert_eq!(draft.targets.len(), 2);
        draft.apply_zone(&draft.clone(), ZoneAction::Remove(tokyo));
        assert_eq!(draft.targets, ["Europe/London"]);
        draft.targets = super::search_time_zones("", MAX_ZONE_TARGETS).unwrap()
            .into_iter().map(|zone| zone.name().to_owned()).collect();
        draft.edit(6, "tokyo".into(), reference());
        let full = draft.clone();
        draft.apply_zone(&full, ZoneAction::Add(tokyo));
        assert_eq!(draft, full);
    }

    #[test]
    fn editing_anchor_time_pins_now_and_explicit_datetime() {
        let mut draft = Draft::new(reference());
        draft.edit(2, "12:30".into(), reference());
        assert_eq!(draft.fields[0], "2026-01-31 12:30");
        let refreshed = reference() + chrono::Duration::days(1);
        assert_eq!(draft.offset(refreshed).unwrap().0, "2026-02-01 12:30 (Sun)");
        draft.edit(0, "2026-04-02 16:15".into(), reference());
        assert_eq!(draft.fields[7], "2026-04-02");
        assert_eq!(draft.fields[2], "16:15");
        draft.edit(2, "17:45".into(), reference());
        assert_eq!(draft.offset(reference()).unwrap().0, "2026-04-03 17:45 (Fri)");
        draft.edit(2, "invalid".into(), reference());
        assert!(draft.offset(reference()).is_err());
    }
}
