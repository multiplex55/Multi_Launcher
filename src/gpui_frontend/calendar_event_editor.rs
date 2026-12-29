//! Retained Calendar event draft. Parsing is independent of the view.
use super::*;
use gpui_kit::base::Selectable;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use multi_launcher::plugins::calendar::{
    CalendarEvent, CalendarMutation, CheckedCalendarSnapshot, CustomRecurrenceUnit, EventInstance,
    RecurrenceEnd, RecurrenceFrequency, RecurrenceRule, RecurrenceScope, Reminder, new_event_id,
};

fn toggle_row_height(metrics: multi_launcher::gui::theme::ThemeMetrics) -> f32 {
    jump_mode::jump_badge_height(metrics).ceil() + 1.
}

const LABELS: [&str; 10] = [
    "Title",
    "Start date (YYYY-MM-DD)",
    "Start time (HH:MM)",
    "End date (optional)",
    "End time (optional)",
    "Duration in minutes (optional)",
    "Tags (comma separated)",
    "Reminders in minutes (comma separated)",
    "Repeat interval",
    "Repeat end date (YYYY-MM-DD)",
];
const DAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Frequency {
    None,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    Custom,
}
impl Frequency {
    fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
            Self::Monthly => "Monthly",
            Self::Yearly => "Yearly",
            Self::Custom => "Custom",
        }
    }
    fn enabled(self, remembered: Self, enabled: bool) -> Self {
        if !enabled { Self::None }
        else if self != Self::None { self }
        else if remembered != Self::None { remembered }
        else { Self::Daily }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EndMode {
    Never,
    Date,
    Count,
}
impl EndMode {
    fn label(self) -> &'static str {
        match self {
            Self::Never => "Never",
            Self::Date => "On date",
            Self::Count => "After count",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Days,
    Weeks,
    Months,
    Years,
}
impl Unit {
    fn label(self) -> &'static str {
        match self {
            Self::Days => "Days",
            Self::Weeks => "Weeks",
            Self::Months => "Months",
            Self::Years => "Years",
        }
    }
    fn rule(self) -> CustomRecurrenceUnit {
        match self {
            Self::Days => CustomRecurrenceUnit::Days,
            Self::Weeks => CustomRecurrenceUnit::Weeks,
            Self::Months => CustomRecurrenceUnit::Months,
            Self::Years => CustomRecurrenceUnit::Years,
        }
    }
}

pub(super) struct Editor {
    pub snapshot: Arc<CheckedCalendarSnapshot>,
    pub day: NaiveDate,
    pub mode: AgendaMode,
    pub mount: utility_mount::MountReceipt,
    pub occurrence: Option<EventInstance>,
    pub scope: RecurrenceScope,
    pub lease: Arc<AtomicBool>,
    pub error: Option<String>,
    pub confirming_discard: bool,
    keep_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    form_scroll: ScrollHandle,
    inputs: [Entity<InputState>; 10],
    notes: Entity<TextareaState>,
    count: Entity<InputState>,
    all_day: bool,
    frequency: Frequency,
    remembered_frequency: Frequency,
    end_mode: EndMode,
    unit: Unit,
    weekdays: Vec<Weekday>,
    baseline: Draft,
    source: Option<CalendarEvent>,
    initial_start: NaiveDateTime,
    initial_end: Option<NaiveDateTime>,
}

#[derive(Clone, PartialEq)]
struct Draft {
    fields: [String; 10],
    notes: String,
    count: String,
    all_day: bool,
    frequency: Frequency,
    end_mode: EndMode,
    unit: Unit,
    weekdays: Vec<Weekday>,
}

fn enter_discard_review(
    mut fields: impl Iterator<Item = FocusHandle>,
    keep: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<FocusHandle> {
    let previous = fields.find(|field| field.is_focused(window));
    keep.focus(window, cx);
    previous
}

impl Editor {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.inputs.iter().any(|input| input.read(cx).has_active_composition())
            || self.notes.read(cx).has_active_composition() || self.count.read(cx).has_active_composition()
    }
    pub(super) fn rebind(&mut self, window: &mut Window, cx: &mut Context<CalendarView>) {
        let draft = self.draft(cx);
        self.lease.store(false, Ordering::Release);
        self.lease = Arc::new(AtomicBool::new(true));
        self.inputs = draft.fields.map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        self.notes = cx.new(|cx| TextareaState::new(window, cx).default_value(draft.notes).auto_grow(3, 8));
        self.count = cx.new(|cx| InputState::new(window, cx).default_value(draft.count));
    }
    pub(super) fn new(
        snapshot: Arc<CheckedCalendarSnapshot>,
        day: NaiveDate,
        mode: AgendaMode,
        mount: utility_mount::MountReceipt,
        source: Option<CalendarEvent>,
        occurrence: Option<EventInstance>,
        scope: RecurrenceScope,
        window: &mut Window,
        cx: &mut Context<CalendarView>,
    ) -> Self {
        Self::new_at(snapshot, day, mode, mount, source, occurrence, scope, None, window, cx)
    }

    pub(super) fn new_at(
        snapshot: Arc<CheckedCalendarSnapshot>,
        day: NaiveDate,
        mode: AgendaMode,
        mount: utility_mount::MountReceipt,
        source: Option<CalendarEvent>,
        occurrence: Option<EventInstance>,
        scope: RecurrenceScope,
        prepared_start: Option<NaiveDateTime>,
        window: &mut Window,
        cx: &mut Context<CalendarView>,
    ) -> Self {
        let now = Local::now().naive_local();
        let start = if scope != RecurrenceScope::All {
            occurrence.as_ref().map(|i| i.start)
        } else {
            source.as_ref().map(|e| e.start)
        }
        .or(prepared_start)
        .unwrap_or_else(|| {
            day.and_time(
                now.time()
                    .with_second(0)
                    .unwrap_or(now.time())
                    .with_nanosecond(0)
                    .unwrap_or(now.time()),
            )
        });
        let end = source.as_ref().and_then(|e| e.end).and_then(|end| {
            source
                .as_ref()
                .and_then(|e| start.checked_add_signed(end - e.start))
        });
        let rule = source
            .as_ref()
            .and_then(|e| e.recurrence.as_ref())
            .filter(|_| scope != RecurrenceScope::This);
        let frequency = match rule.map(|r| &r.frequency) {
            None => Frequency::None,
            Some(RecurrenceFrequency::Daily) => Frequency::Daily,
            Some(RecurrenceFrequency::Weekly) => Frequency::Weekly,
            Some(RecurrenceFrequency::Monthly) => Frequency::Monthly,
            Some(RecurrenceFrequency::Yearly) => Frequency::Yearly,
            Some(RecurrenceFrequency::Custom) => Frequency::Custom,
        };
        let end_mode = match rule.map(|r| &r.end) {
            Some(RecurrenceEnd::OnDate { .. }) => EndMode::Date,
            Some(RecurrenceEnd::AfterCount { .. }) => EndMode::Count,
            _ => EndMode::Never,
        };
        let unit = match rule.and_then(|r| r.custom_unit.as_ref()) {
            Some(CustomRecurrenceUnit::Weeks) => Unit::Weeks,
            Some(CustomRecurrenceUnit::Months) => Unit::Months,
            Some(CustomRecurrenceUnit::Years) => Unit::Years,
            _ => Unit::Days,
        };
        let fields = [
            source.as_ref().map(|e| e.title.clone()).unwrap_or_default(),
            start.format("%Y-%m-%d").to_string(),
            start.format("%H:%M").to_string(),
            end.map(|v| v.format("%Y-%m-%d").to_string())
                .unwrap_or_default(),
            end.map(|v| v.format("%H:%M").to_string())
                .unwrap_or_default(),
            source
                .as_ref()
                .and_then(|e| e.duration_minutes)
                .map(|v| v.to_string())
                .unwrap_or_default(),
            source
                .as_ref()
                .map(|e| e.tags.join(", "))
                .unwrap_or_default(),
            source
                .as_ref()
                .map(|e| {
                    e.reminders
                        .iter()
                        .map(|r| r.minutes_before.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default(),
            rule.map(|r| r.interval.to_string())
                .unwrap_or_else(|| "1".into()),
            match rule.map(|r| &r.end) {
                Some(RecurrenceEnd::OnDate { date }) => date.to_string(),
                _ => String::new(),
            },
        ];
        let notes_value = source
            .as_ref()
            .and_then(|e| e.notes.clone())
            .unwrap_or_default();
        let count_value = match rule.map(|r| &r.end) {
            Some(RecurrenceEnd::AfterCount { count }) => {
                let consumed = if scope == RecurrenceScope::ThisAndFollowing {
                    occurrence
                        .as_ref()
                        .and_then(|i| i.recurrence.as_ref())
                        .map_or(0, |r| r.occurrence_index)
                } else {
                    0
                };
                count.saturating_sub(consumed).max(1).to_string()
            }
            _ => "1".into(),
        };
        let weekdays = rule.map(|r| r.weekly_days.clone()).unwrap_or_default();
        let all_day = source.as_ref().is_some_and(|e| e.all_day);
        let baseline = Draft {
            fields: fields.clone(),
            notes: notes_value.clone(),
            count: count_value.clone(),
            all_day,
            frequency,
            end_mode,
            unit,
            weekdays: weekdays.clone(),
        };
        Self {
            snapshot,
            day,
            mode,
            mount,
            occurrence,
            scope,
            source,
            initial_start: start,
            initial_end: end,
            lease: Arc::new(AtomicBool::new(true)),
            error: None,
            confirming_discard: false,
            keep_focus: cx.focus_handle(),
            return_focus: None,
            form_scroll: ScrollHandle::new(),
            inputs: fields.map(|v| cx.new(|cx| InputState::new(window, cx).default_value(v))),
            notes: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(notes_value)
                    .auto_grow(3, 8)
            }),
            count: cx.new(|cx| InputState::new(window, cx).default_value(count_value)),
            all_day,
            frequency,
            remembered_frequency: frequency,
            end_mode,
            unit,
            weekdays,
            baseline,
        }
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            fields: self
                .inputs
                .each_ref()
                .map(|input| input.read(cx).value().to_string()),
            notes: self.notes.read(cx).value().to_string(),
            count: self.count.read(cx).value().to_string(),
            all_day: self.all_day,
            frequency: self.frequency,
            end_mode: self.end_mode,
            unit: self.unit,
            weekdays: self.weekdays.clone(),
        }
    }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.draft(cx) != self.baseline
    }
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window, cx);
    }
    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.confirming_discard { self.keep_focus.clone() } else { self.inputs[0].focus_handle(cx) }
    }

    pub(super) fn confirm_discard(&mut self, window: &mut Window, cx: &mut App) {
        let fields = self.inputs.iter().chain([&self.count])
            .map(|field| field.focus_handle(cx))
            .chain([self.notes.focus_handle(cx)]).collect::<Vec<_>>();
        self.return_focus = enter_discard_review(fields.into_iter(), &self.keep_focus, window, cx);
        self.confirming_discard = true;
    }

    pub(super) fn keep_editing(&mut self, window: &mut Window, cx: &mut App) {
        self.confirming_discard = false;
        self.return_focus.take().unwrap_or_else(|| self.focus_handle(cx)).focus(window, cx);
    }

    pub(super) fn mutation(&self, cx: &App) -> Result<CalendarMutation, String> {
        let draft = self.draft(cx);
        let mut event = draft.event(self.source.as_ref())?;
        // The controls display whole minutes. Preserve the original precision
        // when the corresponding values were left untouched.
        if !draft.all_day && !self.baseline.all_day && draft.fields[1..3] == self.baseline.fields[1..3] {
            event.start = self.initial_start;
        }
        if draft.fields[3..5] == self.baseline.fields[3..5] {
            event.end = self.initial_end;
        }
        Ok(match &self.occurrence {
            Some(occurrence) => CalendarMutation::Edit {
                occurrence: occurrence.clone(),
                scope: self.scope,
                event,
            },
            None => CalendarMutation::Create(event),
        })
    }

    pub(super) fn jump_mode(&self) -> child_jump::Mode {
        if self.confirming_discard {child_jump::Mode::Discard}
        else {child_jump::Mode::Editor(self.frequency,self.unit,self.end_mode)}
    }

    pub(super) fn render(&self, busy: bool, paint: &child_jump::Paint<'_>, cx: &mut Context<CalendarView>) -> impl IntoElement {
        if self.confirming_discard {
            let keep = self.lease.clone();
            let discard = self.lease.clone();
            return div().id("calendar-discard-review").flex().flex_col().gap_2()
                .child(Label::new("Discard this event draft?"))
                .child(paint.target("Keep editing", self.keep_focus.clone(),multi_launcher::launcher::jump_mode::TargetKind::Button, Button::new("calendar-keep").label("Keep editing").track_focus(&self.keep_focus)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.editor_action(&keep, EditorAction::Keep, window, cx)
                    })), cx))
                .child(paint.button("Discard", Button::new("calendar-discard").label("Discard")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.editor_action(&discard, EditorAction::Discard, window, cx)
                    })), cx));
        }
        let mut form = div()
            .id("calendar-event-editor")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new(if self.occurrence.is_some() {
                "Edit event"
            } else {
                "New event"
            }));
        let field = |i: usize| {
            div().id(("calendar-field", i)).flex().flex_col().min_w(px(0.))
                .child(Label::new(LABELS[i]).id(("calendar-field-label", i)))
                .child(paint.input(LABELS[i],self.inputs[i].focus_handle(cx),Input::new(&self.inputs[i]).aria_label(LABELS[i]).disabled(busy),cx))
        };
        let pair = |i| div().flex().flex_wrap().gap_2()
            .child(field(i).flex_basis(px(146.)).flex_grow(1.))
            .child(field(i + 1).flex_basis(px(126.)).flex_grow(1.));
        let toggle = |id: &'static str, label: &'static str, checked: bool, action: fn(bool) -> EditorAction| {
            let lease = self.lease.clone();
            let owner = cx.entity().downgrade();
            let focus = paint.focus(label, cx);
            let checkbox = Checkbox::new(id).track_focus(&focus).checked(checked).disabled(busy).accessibility_label(label)
                    .child(settings_editor::checkbox_content(label, checked, cx))
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.editor_action(&lease, action(state == CheckboxState::Checked), window, cx);
                        });
                    });
            // The stock checkbox content is shorter than a Jump badge. Measure a full
            // row while leaving the checkbox itself in charge of focus and clicks.
            let row = div().flex().items_center().w_full()
                .min_h(px(toggle_row_height(appearance::current(cx).metrics)))
                .child(checkbox);
            paint.target(label, focus, multi_launcher::launcher::jump_mode::TargetKind::Checkbox, row, cx)
        };
        form = form.child(field(0)).child(pair(1))
            .child(toggle("calendar-all-day", "All day", self.all_day, EditorAction::AllDay))
            .child(pair(3)).child(field(5))
            .child(Label::new("Notes").id("calendar-notes-label"))
            .child(paint.input("Notes",self.notes.focus_handle(cx),Textarea::new(&self.notes).aria_label("Notes").readonly(busy),cx))
            .child(toggle("calendar-repeat", "Enable recurrence", self.frequency != Frequency::None, EditorAction::Repeat));
        let choice = |id: &'static str, label: &'static str, selected, action| {
            let lease = self.lease.clone();
            paint.button(&format!("{id} {label}"), Button::new(format!("calendar-{id}-{label}")).small().label(label)
                .selected(selected).disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.editor_action(&lease, action, window, cx);
                })),cx)
        };
        if self.frequency != Frequency::None {
            let mut row = div().flex().flex_wrap().gap_1();
            for frequency in [Frequency::Daily, Frequency::Weekly, Frequency::Monthly, Frequency::Yearly, Frequency::Custom] {
                row = row.child(choice("frequency", frequency.label(), frequency == self.frequency, EditorAction::Frequency(frequency)));
            }
            form = form.child(row);
            form = form.child(field(8));
            if self.frequency == Frequency::Custom {
                let mut row = div().flex().flex_wrap().gap_1();
                for unit in [Unit::Days, Unit::Weeks, Unit::Months, Unit::Years] {
                    row = row.child(choice("unit", unit.label(), unit == self.unit, EditorAction::Unit(unit)));
                }
                form = form.child(Label::new("Repeat unit").id("calendar-unit-label")).child(row);
            }
            if self.frequency == Frequency::Weekly
                || (self.frequency == Frequency::Custom && self.unit == Unit::Weeks)
            {
                let mut row = div().flex().flex_wrap().gap_1();
                for day in DAYS {
                    let lease = self.lease.clone();
                    let label = format!(
                        "{}{}",
                        if self.weekdays.contains(&day) {
                            "✓ "
                        } else {
                            ""
                        },
                        day
                    );
                    row = row.child(
                        paint.button(&format!("Weekday {day}"), Button::new(format!("calendar-weekday-{day}"))
                            .label(label)
                            .disabled(busy)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.editor_action(&lease, EditorAction::Weekday(day), window, cx)
                            })), cx),
                    );
                }
                form = form.child(row);
            }
            let mut ends = div().flex().flex_wrap().gap_1();
            for end in [EndMode::Never, EndMode::Date, EndMode::Count] {
                ends = ends.child(choice("end", end.label(), end == self.end_mode, EditorAction::EndMode(end)));
            }
            form = form.child(Label::new("Ends").id("calendar-ends-label")).child(ends);
            if self.end_mode == EndMode::Date {
                form = form.child(field(9));
            } else if self.end_mode == EndMode::Count {
                form = form.child(Label::new("Repeat count").id("calendar-count-label")).child(
                    paint.input("Repeat count",self.count.focus_handle(cx),Input::new(&self.count)
                        .aria_label("Repeat count")
                        .disabled(busy),cx),
                );
            }
        }
        form = form.child(field(7)).child(field(6));
        let mut form = div().id("calendar-event-form").flex().flex_col().min_h(px(0.)).gap_2()
            .child(form.min_h(px(0.)).max_h(px(420.)).overflow_y_scroll().track_scroll(&self.form_scroll));
        if let Some(error) = &self.error {
            form = form.child(Label::new(error.clone()));
        }
        {
            let save = self.lease.clone();
            let cancel = self.lease.clone();
            form = form.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        paint.button("Save", Button::new("calendar-save-event")
                            .label("Save")
                            .disabled(busy)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.save_editor(&save, window, cx)
                            })), cx),
                    )
                    .child(
                        paint.button("Cancel", Button::new("calendar-cancel-event")
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.editor_action(&cancel, EditorAction::Cancel, window, cx)
                            })), cx),
                    ),
            );
        }
        form
    }

    pub(super) fn action(&mut self, action: EditorAction) {
        match action {
            EditorAction::AllDay(value) => self.all_day = value,
            EditorAction::Repeat(enabled) => {
                if self.frequency != Frequency::None { self.remembered_frequency = self.frequency; }
                self.frequency = self.frequency.enabled(self.remembered_frequency, enabled);
            }
            EditorAction::Frequency(value) if self.frequency != Frequency::None => self.frequency = value,
            EditorAction::Unit(value) if self.frequency == Frequency::Custom => self.unit = value,
            EditorAction::EndMode(value) if self.frequency != Frequency::None => self.end_mode = value,
            EditorAction::Weekday(day) => {
                if self.weekdays.contains(&day) {
                    self.weekdays.retain(|d| *d != day);
                } else {
                    self.weekdays.push(day);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum EditorAction {
    AllDay(bool),
    Repeat(bool),
    Frequency(Frequency),
    Unit(Unit),
    EndMode(EndMode),
    Weekday(Weekday),
    Cancel,
    Discard,
    Keep,
}

impl Draft {
    fn event(&self, source: Option<&CalendarEvent>) -> Result<CalendarEvent, String> {
        let f = &self.fields;
        let date = |s: &str| {
            NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| "Use YYYY-MM-DD".to_owned())
        };
        let time = |s: &str| {
            NaiveTime::parse_from_str(s.trim(), "%H:%M").map_err(|_| "Use HH:MM".to_owned())
        };
        if f[0].trim().is_empty() {
            return Err("Title is required".into());
        }
        let start = date(&f[1])?.and_time(if self.all_day {
            NaiveTime::MIN
        } else {
            time(&f[2])?
        });
        let end = if f[3].trim().is_empty() {
            if !f[4].trim().is_empty() {
                return Err("End date required".into());
            }
            None
        } else {
            Some(date(&f[3])?.and_time(if f[4].trim().is_empty() {
                NaiveTime::MIN
            } else {
                time(&f[4])?
            }))
        };
        if end.is_some_and(|end| end < start) {
            return Err("End must be after start".into());
        }
        let duration_minutes = if f[5].trim().is_empty() {
            None
        } else {
            let value = f[5]
                .trim()
                .parse::<i64>()
                .map_err(|_| "Duration must be positive".to_owned())?;
            if value <= 0
                || chrono::Duration::try_minutes(value)
                    .and_then(|d| start.checked_add_signed(d))
                    .is_none()
            {
                return Err("Duration must be positive and within range".into());
            }
            Some(value)
        };
        let reminders = f[7]
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| {
                v.parse::<i64>()
                    .map(|minutes_before| Reminder { minutes_before })
                    .map_err(|_| "Reminders must be minutes".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let frequency = match self.frequency {
            Frequency::None => None,
            Frequency::Daily => Some(RecurrenceFrequency::Daily),
            Frequency::Weekly => Some(RecurrenceFrequency::Weekly),
            Frequency::Monthly => Some(RecurrenceFrequency::Monthly),
            Frequency::Yearly => Some(RecurrenceFrequency::Yearly),
            Frequency::Custom => Some(RecurrenceFrequency::Custom),
        };
        let recurrence = if let Some(frequency) = frequency {
            let interval = f[8]
                .trim()
                .parse::<u32>()
                .map_err(|_| "Repeat interval must be 1–365".to_owned())?;
            if !(1..=365).contains(&interval) {
                return Err("Repeat interval must be 1–365".into());
            }
            let end = match self.end_mode {
                EndMode::Never => RecurrenceEnd::Never,
                EndMode::Date => RecurrenceEnd::OnDate { date: date(&f[9])? },
                EndMode::Count => {
                    let count = self
                        .count
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "Repeat count must be 1–999".to_owned())?;
                    if !(1..=999).contains(&count) {
                        return Err("Repeat count must be 1–999".into());
                    }
                    RecurrenceEnd::AfterCount { count }
                }
            };
            Some(RecurrenceRule {
                nth_weekday: source
                    .and_then(|e| e.recurrence.as_ref())
                    .filter(|r| r.frequency == frequency)
                    .and_then(|r| r.nth_weekday.clone()),
                custom_unit: (frequency == RecurrenceFrequency::Custom).then(|| self.unit.rule()),
                frequency,
                interval,
                weekly_days: self.weekdays.clone(),
                end,
            })
        } else {
            None
        };
        let now = Local::now().naive_local();
        Ok(CalendarEvent {
            id: source.map(|e| e.id.clone()).unwrap_or_else(new_event_id),
            title: f[0].trim().to_owned(),
            start,
            end,
            duration_minutes,
            all_day: self.all_day,
            notes: (!self.notes.trim().is_empty()).then(|| self.notes.clone()),
            recurrence,
            reminders,
            tags: f[6]
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect(),
            category: source.and_then(|e| e.category.clone()),
            created_at: source.map(|e| e.created_at).unwrap_or(now),
            updated_at: Some(now),
            entity_refs: source.map(|e| e.entity_refs.clone()).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, EndMode, Frequency, RecurrenceEnd, Unit, Weekday};

    #[::core::prelude::v1::test]
    fn calendar_child_jump_checkbox_rows_fit_badges_but_respect_scroll_clipping() {
        use super::*;
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let core = scoped_jump::ScopedJump::new("calendar-child",
            JumpModeController::new(true, Default::default(), Default::default()));
        let height = toggle_row_height(metrics);
        for label in ["All day", "Enable recurrence"] {
            let id = core.id(label);
            for (visible, expected) in [(height, true), (jump_mode::jump_badge_height(metrics) - 1., false)] {
                let mut draft = JumpGeometryDraft::new(core.generation);
                let bounds = |h| Bounds::new(point(px(0.), px(0.)), size(px(180.), px(h)));
                let meta = TargetMetadata::new(id.clone(), label, TargetKind::Checkbox, 0);
                draft.targets.push(clipped_jump_geometry(meta, bounds(height), bounds(visible)).unwrap());
                let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
                assert_eq!(frame.has_target(&id), expected);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn calendar_discard_review_focuses_keep_and_remembers_only_the_edited_field() {
        use super::*;
        struct Form;
        impl Render for Form {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, _) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Form)).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            let title = cx.focus_handle();
            let duration = cx.focus_handle();
            let keep = cx.focus_handle();
            let outside = cx.focus_handle();
            let fields = || [title.clone(), duration.clone()].into_iter();
            duration.focus(window, cx);
            let previous = enter_discard_review(fields(), &keep, window, cx).unwrap();
            assert!(keep.is_focused(window));
            previous.focus(window, cx);
            assert!(duration.is_focused(window));
            outside.focus(window, cx);
            assert!(enter_discard_review(fields(), &keep, window, cx).is_none());
            assert!(keep.is_focused(window));
        });
    }

    #[test]
    fn calendar_recurrence_toggle_restores_previous_frequency_and_draft() {
        let mut draft = draft();
        let previous = draft.frequency;
        let original = draft.event(None).unwrap().recurrence;
        draft.frequency = previous.enabled(previous, false);
        assert!(draft.event(None).unwrap().recurrence.is_none());
        draft.frequency = draft.frequency.enabled(previous, true);
        assert_eq!(draft.event(None).unwrap().recurrence, original);
        assert!(Frequency::None.enabled(Frequency::None, true) == Frequency::Daily);
    }

    fn draft() -> Draft {
        Draft {
            fields: [
                "Meeting", "2026-09-06", "09:30", "2026-09-06", "10:00", "30",
                "work, team", "5, 15", "2", "2026-10-01",
            ].map(str::to_owned),
            notes: "Agenda".into(), count: "4".into(), all_day: false,
            frequency: Frequency::Weekly, end_mode: EndMode::Count, unit: Unit::Days,
            weekdays: vec![Weekday::Mon, Weekday::Wed],
        }
    }

    #[test]
    fn draft_validates_fields_and_preserves_recurrence_settings() {
        let original = draft();
        let event = original.event(None).unwrap();
        assert_eq!(event.title, "Meeting");
        assert_eq!(event.duration_minutes, Some(30));
        assert_eq!(event.tags, ["work", "team"]);
        assert_eq!(event.reminders[1].minutes_before, 15);
        assert!(matches!(event.recurrence.unwrap().end, RecurrenceEnd::AfterCount { count: 4 }));
        let mut changed = original.clone();
        changed.fields[3].clear();
        assert!(changed.event(None).is_err());
        changed = original.clone();
        changed.fields[5] = "0".into();
        assert!(changed.event(None).is_err());
        changed = original.clone();
        changed.count = "1000".into();
        assert!(changed.event(None).is_err());
        changed = original.clone();
        changed.fields[0].clear();
        assert!(changed.event(None).is_err());
        assert!(changed != original);
        changed = original.clone();
        assert!(changed == original);
    }

    #[::core::prelude::v1::test]
    fn retained_draft_keeps_incomplete_text_and_recurrence() {
        let mut draft = draft();
        draft.fields[1] = "2026-".into();
        draft.notes = "Unfinished notes".into();
        let rebound = draft.clone();
        assert!(rebound == draft);
        assert_eq!(rebound.fields[1], "2026-");
        assert_eq!(rebound.weekdays, [Weekday::Mon, Weekday::Wed]);
        assert!(rebound.event(None).is_err());
    }
}
