//! Month selection changes only the anchor of the retained Day or Week agenda.
use super::*;
use chrono::{Datelike, Months};
use gpui_kit::base::Selectable;
use multi_launcher::plugins::calendar::build_snapshot_from_events;

struct Markers {
    source: Arc<CheckedCalendarSnapshot>,
    first: NaiveDate,
    dates: Vec<NaiveDate>,
}

pub(super) struct Picker {
    pub(super) focus: FocusHandle,
    pub(super) selected_event: Option<AgendaReceipt>,
    loading: bool,
    markers: Option<Markers>,
}

impl Picker {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            selected_event: None,
            loading: false,
            markers: None,
        }
    }

    fn dates(
        &mut self,
        source: Arc<CheckedCalendarSnapshot>,
        first: NaiveDate,
        cx: &mut Context<CalendarView>,
    ) -> &[NaiveDate] {
        if let Some(markers) = self
            .markers
            .as_ref()
            .filter(|markers| markers.first == first && Arc::ptr_eq(&markers.source, &source))
        {
            return &markers.dates;
        }
        // Coalesce rapid month changes. A completed worker only supplies markers
        // for its exact source and month, never a selection or a new agenda.
        if !self.loading && source.actionable {
            self.loading = true;
            let task = cx.background_executor().spawn(async move {
                let dates = marker_dates(&source.events, first);
                Markers {
                    source,
                    first,
                    dates,
                }
            });
            cx.spawn(async move |weak, cx| {
                let markers = task.await;
                let _ = weak.update(cx, |view, cx| {
                    view.month.loading = false;
                    view.month.markers = Some(markers);
                    cx.notify();
                });
            })
            .detach();
        }
        &[]
    }
}

pub(super) fn marker_dates(events: &[CalendarEvent], first: NaiveDate) -> Vec<NaiveDate> {
    build_snapshot_from_events(events, first.and_time(NaiveTime::MIN)).month_markers
}

fn grid_date(first: NaiveDate, index: u32) -> Option<NaiveDate> {
    first.with_day((index + 1).checked_sub(first.weekday().num_days_from_sunday())?)
}

fn key_destination(day: NaiveDate, key: &str) -> Option<NaiveDate> {
    match key {
        "left" => day.pred_opt(),
        "right" => day.succ_opt(),
        "up" => day.checked_sub_signed(ChronoDuration::days(7)),
        "down" => day.checked_add_signed(ChronoDuration::days(7)),
        "pageup" => day.checked_sub_months(Months::new(1)),
        "pagedown" => day.checked_add_months(Months::new(1)),
        _ => None,
    }
}

#[derive(Clone)]
struct Selection {
    mount: MountIdentity,
    source: OpenAuthority,
    day: NaiveDate,
    mode: AgendaMode,
}

pub(super) fn editor_source(
    snapshot: &Arc<CheckedCalendarSnapshot>,
    day: NaiveDate,
    mode: AgendaMode,
    selection: Option<&AgendaReceipt>,
) -> Result<Option<(CalendarEvent, EventInstance)>, &'static str> {
    let Some(receipt) = selection else {
        return Ok(None);
    };
    let stale = "Calendar changed. Select the event again.";
    if !details_receipt_is_current(snapshot, day, mode, receipt) {
        return Err(stale);
    }
    let event = unique_event(snapshot, &receipt.instance).ok_or(stale)?;
    Ok(Some((event.clone(), receipt.instance.clone())))
}

impl Selection {
    fn current(
        &self,
        view: &CalendarView,
        window: &mut Window,
        cx: &mut Context<CalendarView>,
    ) -> bool {
        view.mount_identity() == self.mount
            && view.day == self.day
            && view.mode == self.mode
            && view.transfer_ready()
            && view.mode_change_current(window, cx)
            && Arc::ptr_eq(&self.source.slot, &view.owner)
            && self.source.current()
    }

    fn open_editor(
        &self,
        view: &mut CalendarView,
        edit_selected: bool,
        window: &mut Window,
        cx: &mut Context<CalendarView>,
    ) {
        if !self.current(view, window, cx) || !view.child_can_open(child::Kind::Editor, false, cx) {
            return;
        }
        let snapshot = &self.source.snapshot;
        let selected = view.month.selected_event.as_ref().filter(|_| edit_selected);
        let (event, occurrence) = match editor_source(snapshot, self.day, self.mode, selected) {
            Ok(source) => source.unzip(),
            Err(error) => {
                view.month.selected_event = None;
                view.feedback = Some(error.into());
                cx.notify();
                return;
            }
        };
        view.revoke_details();
        view.editor = Some(Editor::new(
            snapshot.clone(),
            self.day,
            self.mode,
            view.mount.clone(),
            event,
            occurrence,
            RecurrenceScope::All,
            window,
            cx,
        ));
        view.feedback = None;
        view.open_child(child::Kind::Editor, window, cx);
        if let Some(editor) = &view.editor {
            editor.focus(window, cx);
        }
        cx.notify();
    }
}

impl CalendarView {
    pub(super) fn select_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.month.selected_event = None;
        if day != self.day && agenda_range(day, self.mode).is_some() {
            self.jump.invalidate();
            self.revoke_details();
            self.day = day;
            self.details = None;
            cx.notify();
        }
    }

    pub(super) fn with_month_picker(
        &mut self,
        panel: Stateful<Div>,
        agenda: Stateful<Div>,
        owner: Arc<CheckedCalendarOwner>,
        snapshot: Arc<CheckedCalendarSnapshot>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let first = self.day.with_day(1).unwrap_or(self.day);
        let today = Local::now().date_naive();
        let enabled = self.transfer_ready() && snapshot.actionable;
        let selection = Selection {
            mount: self.mount_identity(),
            source: OpenAuthority {
                slot: self.owner.clone(),
                owner,
                snapshot: snapshot.clone(),
            },
            day: self.day,
            mode: self.mode,
        };
        let keys = selection.clone();
        let panel =
            panel.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers != Modifiers::default()
                    || !(view.focus.is_focused(window) || view.month.focus.is_focused(window))
                    || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                {
                    return;
                }
                if event.keystroke.key == "enter" {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        keys.open_editor(view, true, window, cx);
                    }
                } else if let Some(day) = key_destination(keys.day, event.keystroke.key.as_str())
                    && keys.current(view, window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    view.select_day(day, cx);
                    view.month.focus.focus(window, cx);
                }
            }));
        let add = selection.clone();
        let agenda = div()
            .flex()
            .flex_col()
            .flex_basis(px(184.))
            .flex_grow(1.)
            .min_w(px(0.))
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Label::new(match self.mode {
                            AgendaMode::Day => "Agenda",
                            AgendaMode::Week => "Week agenda",
                        })
                        .id("calendar-agenda-title"),
                    )
                    .child(self.jump.button(
                        Button::new("calendar-new-event")
                            .small()
                            .label("+ Add")
                            .accessibility_label("Add event")
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                add.open_editor(view, false, window, cx);
                            })),
                        jump::Control::Add, "Add event", None, None, cx,
                    )),
            )
            .child(agenda);
        let mut header = div().flex().items_center().gap_1();
        for (id, caption, label, destination) in [
            (
                "calendar-prev-month",
                "‹".to_string(),
                "Previous month",
                key_destination(self.day, "pageup"),
            ),
            (
                "calendar-next-month",
                "›".to_string(),
                "Next month",
                key_destination(self.day, "pagedown"),
            ),
            (
                "calendar-current-month",
                first.format("%B %Y").to_string(),
                "Go to today",
                Some(today),
            ),
        ] {
            let ticket = selection.clone();
            let button = Button::new(id)
                    .small()
                    .label(caption)
                    .accessibility_label(label)
                    .disabled(!enabled || destination.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let destination = if id == "calendar-current-month" {
                            Some(Local::now().date_naive())
                        } else {
                            destination
                        };
                        if let Some(day) = destination
                            && ticket.current(view, window, cx)
                        {
                            view.select_day(day, cx);
                        }
                    }));
            let control = match id {
                "calendar-prev-month" => jump::Control::Previous,
                "calendar-next-month" => jump::Control::Next,
                _ => jump::Control::Today,
            };
            header = header.child(if enabled && destination.is_some() {
                self.jump.button(button, control, label, None, None, cx)
            } else {
                button.into_any_element()
            });
        }
        let cell = || div().flex_1().min_w(px(0.)).flex().justify_center();
        let mut grid = div()
            .id("calendar-month")
            .flex()
            .flex_col()
            .gap_1()
            .flex_basis(px(272.))
            .max_w_full()
            .child(header)
            .child(
                div().flex().gap_1().children(
                    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, name)| {
                            cell().child(Label::new(name).id(("calendar-weekday", index)))
                        }),
                ),
            );
        let focus = self.month.focus.clone();
        let markers = self.month.dates(snapshot, first, cx);
        for week in 0..6 {
            let mut row = div().flex().gap_1();
            for column in 0..7 {
                let Some(date) = grid_date(first, week * 7 + column) else {
                    row = row.child(cell());
                    continue;
                };
                let selected = date == self.day;
                let marked = markers.contains(&date);
                let label = format!(
                    "{}{}{}",
                    date.format("%A, %B %-d, %Y"),
                    if date == today { ", today" } else { "" },
                    if marked { ", events" } else { "" }
                );
                let ticket = selection.clone();
                let button = Button::new(format!("calendar-date-{date}"))
                    .small()
                    .w_full()
                    .px(px(1.))
                    .h(px(24.))
                    .selected(selected)
                    .label(format!("{}{}", date.day(), if marked { "•" } else { "" }))
                    .accessibility_label(label.clone())
                    .disabled(!enabled)
                    .tab_stop(selected && enabled)
                    .when(selected, |button| button.track_focus(&focus))
                    .when(date == today && !selected, |button| {
                        button.font_weight(FontWeight::BOLD)
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if ticket.current(view, window, cx) {
                            view.select_day(date, cx);
                            view.month.focus.focus(window, cx);
                        }
                    }));
                let button = self.jump.button(button, jump::Control::Date(date), &label,
                    selected.then(|| focus.clone()), None, cx);
                row = row.child(cell().child(div().w_full().child(button)));
            }
            grid = grid.child(row);
        }
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .flex_shrink_0()
                .items_start()
                .gap_2()
                .child(grid)
                .child(agenda),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Datelike, NaiveDate, grid_date, key_destination};

    #[test]
    fn month_grid_starts_sunday_and_keeps_each_date_in_its_own_month() {
        for (year, month, offset, count) in [(2026, 2, 0, 28), (2024, 2, 4, 29), (2026, 8, 6, 31)] {
            let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
            let cells: Vec<_> = (0..42).map(|index| grid_date(first, index)).collect();
            assert_eq!(cells.iter().position(Option::is_some), Some(offset));
            assert_eq!(
                cells.into_iter().flatten().collect::<Vec<_>>(),
                first.iter_days().take(count).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn month_keys_clamp_leap_days_and_move_by_local_day_or_week() {
        let jan = NaiveDate::from_ymd_opt(2024, 1, 31).unwrap();
        let feb = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(key_destination(jan, "pagedown"), Some(feb));
        assert_eq!(
            key_destination(jan, "pageup"),
            NaiveDate::from_ymd_opt(2023, 12, 31)
        );
        assert_eq!(
            key_destination(feb, "right"),
            NaiveDate::from_ymd_opt(2024, 3, 1)
        );
        assert_eq!(key_destination(feb, "left"), feb.pred_opt());
        assert_eq!(key_destination(feb, "up"), feb.with_day(22));
        assert_eq!(
            key_destination(feb, "down"),
            NaiveDate::from_ymd_opt(2024, 3, 7)
        );
        assert_eq!(key_destination(feb, "tab"), None);
        assert_eq!(key_destination(NaiveDate::MIN, "pageup"), None);
        assert_eq!(key_destination(NaiveDate::MAX, "right"), None);
    }
}
