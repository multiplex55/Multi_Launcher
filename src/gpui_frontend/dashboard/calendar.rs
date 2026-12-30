//! Calendar cards share the profile's checked owner and one bounded projection.
use super::*;
use chrono::{Datelike, Local, Months, NaiveDate, NaiveDateTime};
use gpui_kit::base::Selectable;
use multi_launcher::dashboard::widgets::{
    CalendarWidget, CalendarWidgetConfig, CalendarWidgetMode as Mode, calendar_event_identity,
};
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::plugins::calendar::{
    CalendarSnapshot, CheckedCalendarSnapshot, build_snapshot_from_events, parse_calendar_add,
};

#[derive(Clone, Debug)]
pub(in crate::gpui_frontend) struct Config {
    pub(super) settings: serde_json::Value,
    pub(super) valid: bool,
    pub(super) runtime: Arc<CalendarWidgetConfig>,
}

impl Config {
    pub(super) fn new(settings: &serde_json::Value) -> Self {
        let config = serde_json::from_value::<CalendarWidgetConfig>(settings.clone());
        Self {
            settings: settings.clone(),
            valid: config.is_ok(),
            runtime: Arc::new(config.unwrap_or_default()),
        }
    }
}

pub(super) fn enabled(snapshot: &Snapshot) -> bool {
    snapshot.slots.iter().any(|slot| matches!(slot.widget, Widget::Calendar(_)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    day: NaiveDate,
    month: NaiveDate,
}

impl Selection {
    fn add_request(self, now: NaiveDateTime) -> Result<multi_launcher::plugins::calendar::CalendarAddRequest, String> {
        parse_calendar_add(&format!("{} all-day New event", self.day), now)
    }

    fn new(widget: &CalendarWidget, today: NaiveDate) -> Self {
        let day = widget.resolve_default_date(today);
        Self { day, month: day.with_day(1).unwrap_or(day) }
    }

    fn navigate(&mut self, control: &Control) {
        match control {
            Control::Previous => self.month = self.month.checked_sub_months(Months::new(1)).unwrap_or(self.month),
            Control::Next => self.month = self.month.checked_add_months(Months::new(1)).unwrap_or(self.month),
            Control::Date(date) if date.with_day(1) == Some(self.month) => self.day = *date,
            _ => {}
        }
    }
}

struct Card {
    config: Arc<CalendarWidgetConfig>,
    selection: Selection,
    focuses: HashMap<String, FocusHandle>,
    feedback: Option<String>,
}

struct Projection {
    source: Arc<CheckedCalendarSnapshot>,
    at: NaiveDateTime,
    data: CalendarSnapshot,
}

struct Pending {
    lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

fn add_success_query(preserve: bool) -> (&'static str, bool) {
    (if preserve { "cal add " } else { "" }, true)
}

#[derive(Default)]
pub(super) struct UiState {
    cards: HashMap<SlotIdentity, Card>,
    projection: Option<Arc<Projection>>,
    refreshing: bool,
    pending: Option<Pending>,
}

impl UiState {
    pub(super) fn retain(&mut self, live: &HashSet<SlotIdentity>) {
        self.cards.retain(|key, _| live.contains(key));
        if self.cards.is_empty() {
            self.projection = None;
        }
    }

    pub(super) fn cancel_pending(&self) {
        if let Some(pending) = &self.pending {
            pending.lease.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct OpenOrigin {
    source: Arc<Source>,
    snapshot: Arc<CheckedCalendarSnapshot>,
    generation: u64,
    slot: SlotIdentity,
    epoch: u64,
    revision: u64,
    selection: Selection,
}

impl OpenOrigin {
    pub(in crate::gpui_frontend) fn source_current(&self, snapshot: &Arc<CheckedCalendarSnapshot>) -> bool {
        snapshot.actionable && Arc::ptr_eq(&self.snapshot, snapshot)
            && self.source.claim(|layout| current_slot(layout, self.generation, &self.slot))
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        root.dashboard_body_owned(cx)
            && root.dashboard_epoch == self.epoch
            && root.dashboard_ui.calendar.cards.get(&self.slot)
                .is_some_and(|card| card.selection == self.selection)
            && root.calendar_owner.lock().ok().and_then(|slot| slot.clone())
                .and_then(Result::ok).is_some_and(|owner| self.source_current(&owner.snapshot()))
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Control {
    Open,
    Add,
    Previous,
    Next,
    Date(NaiveDate),
    Event { index: usize, identity: String, focus_key: String },
}

impl Control {
    fn metadata(&self, version: u64) -> (String, &'static str, TargetKind, u64) {
        match self {
            Self::Open => ("calendar:open".into(), "Open calendar", TargetKind::Button, 1),
            Self::Add => ("calendar:add".into(), "+ Add", TargetKind::Button, 0),
            Self::Previous => ("calendar:month-navigation:previous".into(), "Previous calendar month", TargetKind::Button, 0),
            Self::Next => ("calendar:month-navigation:next".into(), "Next calendar month", TargetKind::Button, 1),
            Self::Date(date) => (
                format!("calendar:date:{date}/view:{}/snapshot:{version}", date.format("%Y-%m")),
                "Calendar date", TargetKind::Selectable, date.day() as u64,
            ),
            Self::Event { index, identity, .. } => (identity.clone(), "Calendar event", TargetKind::Button, *index as u64),
        }
    }
}

#[derive(Clone)]
pub(super) struct Target {
    origin: Rc<OpenOrigin>,
    control: Control,
}

impl Target {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let origin = &self.origin;
        if root.dashboard_ui.calendar.pending.is_some()
            || !root.dashboard_action_current(origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx)
            || !origin.current(root, cx)
        {
            return false;
        }
        let Control::Event { index, identity, .. } = &self.control else { return true; };
        let state = &root.dashboard_ui.calendar;
        let Some(projection) = &state.projection else { return false; };
        let Some(card) = state.cards.get(&origin.slot) else { return false; };
        let now = Local::now().naive_local();
        Arc::ptr_eq(&projection.source, &origin.snapshot) && projection.at.date() == now.date()
            && rows(&card.config, origin.selection.day, &projection.data, origin.snapshot.revision, now)
                .and_then(|list| list.get(*index).map(|row| &row.identity == identity)).unwrap_or(false)
    }
}

struct Row {
    identity: String,
    focus_key: String,
    title: String,
    tags: Option<String>,
}

fn rows(config: &CalendarWidgetConfig, day: NaiveDate, data: &CalendarSnapshot, version: u64, now: NaiveDateTime) -> Option<Vec<Row>> {
    let widget = CalendarWidget::new(config.clone());
    let (start, end) = widget.date_range(day);
    let mut occurrences = HashMap::new();
    Some(widget.displayed_events(data, day, now)?.into_iter().map(|event| {
        let count = occurrences.entry((&event.source_event_id, event.start, event.end)).or_insert(0);
        let identity = calendar_event_identity(event, *count, version, start, end);
        // Native focus follows an occurrence, not the changing Jump receipt.
        let focus_key = calendar_event_identity(event, *count, 0, start, end);
        *count += 1;
        let title = data.event_titles.get(&event.source_event_id).map(String::as_str).unwrap_or("Event");
        let time = if event.all_day {
            "All day".to_owned()
        } else {
            format!("{} - {}", event.start.format("%H:%M"), event.end.format("%H:%M"))
        };
        let tags = data.event_tags.get(&event.source_event_id)
            .filter(|tags| config.show_tags && !tags.is_empty())
            .map(|tags| format!("#{}", tags.join(" #")));
        Row { identity, focus_key, title: format!("{title} ({} • {time})", event.start.date()), tags }
    }).collect())
}

impl RootWindow {
    #[inline(never)]
    pub(super) fn dashboard_calendar_tile(
        &mut self, slot: &Slot, config: &Config, generation: u64, epoch: u64, revision: u64,
        jump: Option<DashboardJumpDraft>, cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = match self.calendar_owner.lock().ok().and_then(|slot| slot.clone()) {
            Some(Ok(owner)) => owner,
            Some(Err(error)) => return Label::new(format!("Could not load Calendar: {error}")).into_any_element(),
            None => return Label::new("Loading Calendar…").into_any_element(),
        };
        let snapshot = owner.snapshot();
        let now = Local::now().naive_local();
        let state = &mut self.dashboard_ui.calendar;
        let widget = CalendarWidget::new(config.runtime.as_ref().clone());
        let fresh = || Card {
            config: config.runtime.clone(),
            selection: Selection::new(&widget, now.date()),
            focuses: HashMap::new(),
            feedback: None,
        };
        let card = state.cards.entry(slot.identity.clone()).or_insert_with(fresh);
        if !Arc::ptr_eq(&card.config, &config.runtime) { *card = fresh(); }
        let selection = card.selection;
        let config = card.config.as_ref();
        let (start, end) = widget.date_range(selection.day);
        let caption = match config.mode {
            Mode::Day => format!("Day view • {}", selection.day),
            Mode::Week => format!("Week view • {}", selection.day),
            Mode::Month => format!("Month view • {}", selection.day.format("%B %Y")),
        };
        let data = state.projection.as_ref()
            .filter(|projection| Arc::ptr_eq(&projection.source, &snapshot) && projection.at.date() == now.date())
            .map(|projection| &projection.data);
        let origin = Rc::new(OpenOrigin {
            source: self.dashboard_source.clone(), snapshot: snapshot.clone(), generation,
            slot: slot.identity.clone(), epoch, revision, selection,
        });
        let pending = state.pending.is_some();
        let mut previous = std::mem::take(&mut card.focuses);
        let mut button = |control: Control, caption: String| {
            let (local, label, kind, order) = control.metadata(snapshot.revision);
            let key = match &control {
                Control::Event { focus_key, .. } => focus_key.clone(),
                Control::Date(date) => format!("calendar:date:{date}"),
                _ => local.clone(),
            };
            let focus = previous.remove(&key).unwrap_or_else(|| cx.focus_handle());
            card.focuses.insert(key.clone(), focus.clone());
            let selected = matches!(control, Control::Date(date) if date == selection.day);
            let compact = config.compact && matches!(control, Control::Event { .. });
            let target = Target { origin: origin.clone(), control };
            let click = target.clone();
            let click_focus = focus.clone();
            let button = Button::new(SharedString::from(key))
                .small().max_w_full().px(px(3.)).h(px(if compact { 20. } else { 24. }))
                .when(compact, |button| button.text_size(px(11.)))
                .label(caption.clone()).accessibility_label(caption)
                .selected(selected).track_focus(&focus)
                .disabled(!snapshot.actionable).tab_stop(snapshot.actionable)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_calendar_card(&click, &click_focus, window, cx);
                }));
            if let Some(draft) = jump.clone().filter(|_| snapshot.actionable && !pending) {
                self.dashboard_ui.pinned_commands.wrap_calendar(
                    button, &slot.identity, target, focus, &local, label, kind, order, draft, cx,
                )
            } else {
                button.into_any_element()
            }
        };
        let mut tile = div().id(SharedString::from(format!("dashboard-calendar-{:?}", slot.identity)))
            .flex().flex_col().flex_shrink_0().gap_1()
            .child(div().flex().flex_wrap().items_center().justify_between().gap_1()
                .child(Label::new(format!("{caption} • {start} → {end}")))
                .child(div().flex().gap_1()
                    .child(button(Control::Open, "Open".into()))
                    .child(button(Control::Add, "+ Add".into()))));
        if let Some(status) = snapshot.status.as_ref().or(card.feedback.as_ref()) {
            tile = tile.child(Label::new(status.clone()));
        }
        if config.mode == Mode::Month {
            let month = selection.month;
            tile = tile.child(div().flex().items_center().gap_1()
                .child(button(Control::Previous, "<".into()))
                .child(button(Control::Next, ">".into()))
                .child(Label::new(month.format("%B %Y").to_string())));
            let gap = px(if config.compact { 2. } else { 4. });
            let cell = || div().flex_1().min_w(px(0.)).flex().justify_center();
            let mut grid = div().flex().flex_col().gap(gap)
                .child(div().flex().gap(gap).children(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
                    .into_iter().enumerate().map(|(index, name)| cell().id(("calendar-weekday", index)).child(Label::new(name)))));
            let offset = month.weekday().num_days_from_sunday();
            for week in 0..6 {
                let mut row = div().flex().gap(gap);
                for col in 0..7 {
                    let date = (week * 7 + col + 1u32).checked_sub(offset).and_then(|day| month.with_day(day));
                    row = row.child(cell().when_some(date, |cell, date| {
                        let marked = data.is_some_and(|data| data.month_markers.contains(&date));
                        let label = format!("{}{}", date.day(), if marked { "•" } else { "" });
                        cell.child(button(Control::Date(date), label))
                    }));
                }
                grid = grid.child(row);
            }
            tile = tile.child(grid);
        }
        let Some(data) = data else {
            card.focuses.extend(previous.into_iter().filter(|(key, _)| key.starts_with("calendar:event:")));
            return tile.child(Label::new("Loading Calendar…")).into_any_element();
        };
        let Some(events) = rows(config, selection.day, data, snapshot.revision, now) else {
            return tile.child(Label::new("No calendar snapshot data for this range.")).into_any_element();
        };
        for (index, row) in events.into_iter().enumerate() {
            tile = tile.child(div().id(("dashboard-calendar-event", index)).flex().flex_col().items_start().min_w(px(0.))
                .pb(px(if config.compact { 2. } else { 6. }))
                .child(button(Control::Event { index, identity: row.identity, focus_key: row.focus_key }, row.title))
                .when_some(row.tags, |item, tags| item.child(Label::new(tags).text_size(px(11.)))));
        }
        tile.into_any_element()
    }

    pub(super) fn refresh_dashboard_calendar(&mut self, layout: &Snapshot, cx: &mut Context<Self>) {
        if !enabled(layout) || !self.root_visibility.visible.load(Ordering::Acquire) { return; }
        if !self.dashboard_source.reduce_work_when_unfocused() || self.root_visibility.active.load(Ordering::Acquire) {
            self.dashboard_tick(cx);
        }
        let Some(Ok(owner)) = self.calendar_owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let source = owner.snapshot();
        let at = Local::now().naive_local();
        let state = &mut self.dashboard_ui.calendar;
        if state.refreshing || state.projection.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(&cached.source, &source) && cached.at.date() == at.date()
                && (0..60).contains(&(at - cached.at).num_seconds())
        }) { return; }
        state.refreshing = true;
        let task = cx.background_executor().spawn(async move {
            let data = build_snapshot_from_events(&source.events, at);
            Arc::new(Projection { source, at, data })
        });
        cx.spawn(async move |weak, cx| {
            let projection = task.await;
            let _ = weak.update(cx, |root, cx| {
                root.dashboard_ui.calendar.refreshing = false;
                if Arc::ptr_eq(&owner.snapshot(), &projection.source) && root.dashboard_source.snapshot().is_some_and(|layout| enabled(&layout)) {
                    root.dashboard_ui.calendar.projection = Some(projection);
                }
                cx.notify();
            });
        }).detach();
    }

    fn activate_calendar_card(&mut self, target: &Target, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !target.current(self, window, cx) { return; }
        let origin = target.origin.as_ref().clone();
        match &target.control {
            Control::Open | Control::Event { .. } => self.check_dashboard_calendar_open(target.clone(), focus, window, cx),
            Control::Add => self.add_dashboard_event(origin, focus, window, cx),
            control => {
                if let Some(card) = self.dashboard_ui.calendar.cards.get_mut(&origin.slot) {
                    card.selection.navigate(control);
                    card.feedback = None;
                    cx.notify();
                }
            }
        }
    }

    fn check_dashboard_calendar_open(&mut self, target: Target, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(owner)) = self.calendar_owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let lease = self.begin_calendar_action(focus, window, cx);
        let focus = focus.clone();
        let host = window.window_handle();
        let snapshot = target.origin.snapshot.clone();
        let worker_owner = owner.clone();
        // A watcher notification can trail the file replacement. Check the
        // painted source before changing the retained view, focus or scroll.
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            worker_owner.snapshot_is_current(&snapshot)
        });
        cx.spawn(async move |weak, cx| {
            let disk_current = task.await;
            let Some(root) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                root.dashboard_ui.calendar.pending = None;
                cx.notify();
                if !lease.load(Ordering::Acquire) || !focus.is_focused(window) || window.has_active_dialog(cx)
                    || !target.current(root, window, cx)
                {
                    return;
                }
                let dispatched = disk_current && owner.dispatch_if_current(&target.origin.snapshot, || {
                    root.open_dashboard_calendar(target.origin.as_ref().clone(), window, cx);
                });
                if !dispatched && let Some(card) = root.dashboard_ui.calendar.cards.get_mut(&target.origin.slot) {
                    card.feedback = Some("Calendar data changed or is unavailable.".into());
                }
            });
        }).detach();
    }

    fn begin_calendar_action(&mut self, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Arc<AtomicBool> {
        focus.focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let activation = lease.clone();
        self.dashboard_ui.calendar.pending = Some(Pending {
            lease: lease.clone(),
            _blur: cx.on_focus_out(focus, window, move |_, _, _, _| blur.store(false, Ordering::Release)),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() { activation.store(false, Ordering::Release); }
            }),
        });
        lease
    }

    fn add_dashboard_event(&mut self, origin: OpenOrigin, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(owner)) = self.calendar_owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let (Some(native), Some(permit)) = (self.native_window, self.restart_admission.admit()) else { return; };
        let now = Local::now().naive_local();
        let request = match origin.selection.add_request(now) {
            Ok(request) => request,
            Err(error) => {
                if let Some(card) = self.dashboard_ui.calendar.cards.get_mut(&origin.slot) {
                    card.feedback = Some(error);
                }
                cx.notify();
                return;
            }
        };
        let lease = self.begin_calendar_action(focus, window, cx);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let worker = origin.clone();
        let live = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.add_if_current(&worker.snapshot, request, now, || {
                live.load(Ordering::Acquire) && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, worker.revision, Some(native), false)
                    && worker.source_current(&worker.snapshot)
            })
        });
        let host = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let Some(root) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                root.dashboard_ui.calendar.pending = None;
                if lease.load(Ordering::Acquire) && root.dashboard_action_current(
                    origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx,
                ) {
                    let success = result.is_ok();
                    if let Some(card) = root.dashboard_ui.calendar.cards.get_mut(&origin.slot) {
                        card.feedback = Some(match result {
                            Ok(()) => "Added New event".into(),
                            Err(error) => format!("Calendar add failed: {error}"),
                        });
                    }
                    if success {
                        let (query, focus) = add_success_query(root.external_launch_preferences.preserve_command);
                        root.set_launcher_query_and_local_focus(query.into(), focus, window, cx);
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CalendarSnapshot, CalendarWidget, CalendarWidgetConfig, Control, DashboardLayout, Mode,
        NaiveDate, Selection, Slot, Widget, WidgetRegistry, add_success_query, project,
        retain_widget_runtime_config, rows,
    };
    use multi_launcher::plugins::calendar::EventInstance;
    use chrono::Datelike;
    use std::{collections::HashMap, sync::Arc};

    #[test]
    fn dashboard_calendar_add_success_replaces_query_and_refocuses_in_both_modes() {
        assert_eq!(add_success_query(true), ("cal add ", true));
        assert_eq!(add_success_query(false), ("", true));
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 30).unwrap()
    }

    #[test]
    fn dashboard_calendar_projection_retains_only_reusable_runtime() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"widget":"calendar","row":0,"col":0,"settings":{"mode":"month","default_date":"tomorrow","compact":true}},{"widget":"timers","row":1,"col":0}]}"#).unwrap();
        let mut layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let before = project(&layout);
        let runtime = |slots: &[Slot]| {
            let Widget::Calendar(config) = &slots[0].widget else { panic!("calendar missing") };
            config.runtime.clone()
        };
        let initial = runtime(&before);
        assert_eq!(initial.mode, Mode::Month);
        assert!(initial.compact);
        assert!(matches!(before[1].widget, Widget::Timers(_)));
        let mut same = project(&layout);
        retain_widget_runtime_config(&before, &mut same);
        assert!(Arc::ptr_eq(&initial, &runtime(&same)));
        layout.slots[0].settings = serde_json::json!({"mode":"invalid"});
        let mut bad = project(&layout);
        retain_widget_runtime_config(&same, &mut bad);
        assert!(Arc::ptr_eq(&initial, &runtime(&bad)));
        layout.slots[0].settings = serde_json::json!({"mode":"day"});
        let mut updated = project(&layout);
        retain_widget_runtime_config(&bad, &mut updated);
        assert_eq!(runtime(&updated).mode, Mode::Day);
        assert!(!Arc::ptr_eq(&initial, &runtime(&updated)));
    }

    #[test]
    fn dashboard_calendar_browsing_does_not_change_add_until_date_selected() {
        let widget = CalendarWidget::new(CalendarWidgetConfig {
            mode: Mode::Month, default_date: Some("tomorrow".into()), ..Default::default()
        });
        let now = today().and_hms_opt(12, 0, 0).unwrap();
        let mut selection = Selection::new(&widget, today());
        selection.navigate(&Control::Next);
        assert_eq!(selection.month.to_string(), "2026-02-01");
        assert_eq!(selection.add_request(now).unwrap().date.to_string(), "2026-01-31");
        selection.navigate(&Control::Date(today()));
        assert_eq!(selection.day.day(), 31);
        selection.navigate(&Control::Date(selection.month.with_day(18).unwrap()));
        selection.navigate(&Control::Previous);
        let request = selection.add_request(now).unwrap();
        assert_eq!(request.date.to_string(), "2026-02-18");
        assert!(request.all_day && request.title == "New event");
        assert_eq!(widget.date_range(selection.day).1.day(), 28);
        assert_eq!(Control::Open.metadata(1).0, "calendar:open");
        assert_ne!(Control::Date(selection.day).metadata(1).0, Control::Date(selection.day).metadata(2).0);
    }

    #[test]
    fn dashboard_calendar_rows_use_stock_windows_limits_and_private_occurrence_ids() {
        let now = today().and_hms_opt(12, 0, 0).unwrap();
        let event = |day: NaiveDate, hour, all_day| EventInstance {
            instance_id: "private-instance".into(), source_event_id: "private-source".into(),
            start: day.and_hms_opt(hour, 0, 0).unwrap(), end: day.and_hms_opt(hour + 1, 0, 0).unwrap(),
            all_day, recurrence: None,
        };
        let tomorrow = today().succ_opt().unwrap();
        let data = CalendarSnapshot {
            events_today: vec![event(today(), 11, false), event(today(), 8, false)],
            events_next_7_days: vec![event(tomorrow, 0, true), event(today(), 14, false), event(today(), 14, false)],
            event_titles: HashMap::from([("private-source".into(), "Meeting".into())]),
            event_tags: HashMap::from([("private-source".into(), vec!["one".into(), "two".into()])]),
            ..Default::default()
        };
        let mut config = CalendarWidgetConfig { mode: Mode::Day, show_completed: false, ..Default::default() };
        let shown = rows(&config, today(), &data, 1, now).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].title, "Meeting (2026-01-30 • 11:00 - 12:00)");
        assert_eq!(shown[0].tags.as_deref(), Some("#one #two"));
        assert!(rows(&config, today(), &data, 1, now + chrono::Duration::seconds(1)).is_none());
        config.mode = Mode::Week;
        config.range_days = 2;
        config.show_tags = false;
        let shown = rows(&config, today(), &data, 1, now).unwrap();
        assert_eq!(shown.len(), 3);
        assert!(shown[2].title.ends_with("• All day)") && shown[2].tags.is_none());
        assert_ne!(shown[0].identity, shown[1].identity);
        assert!(!shown[0].identity.contains("private"));
        config.max_items = 1;
        let refreshed = rows(&config, today(), &data, 2, now).unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_ne!(shown[0].identity, refreshed[0].identity);
        assert_eq!(shown[0].focus_key, refreshed[0].focus_key);
        config.max_items = 0;
        assert!(rows(&config, today(), &data, 2, now).unwrap().is_empty());
        assert!(rows(&config, tomorrow.succ_opt().unwrap(), &data, 2, now).is_none());
    }
}
