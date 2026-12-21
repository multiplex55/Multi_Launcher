//! Retained Between mode for the G16 Date & Time Studio.
use super::*;
use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::date_arithmetic::{
    DateBetweenEndpoint, DateBetweenRequest, DateBetweenResult, DateValue, evaluate_between,
};

mod offset_zones;
mod schedule;
pub(super) use schedule::ScheduleReceipt;

const DESCRIPTION: &str = "Compare two calendar dates or local date-times. The calendar span uses clipped complete months plus an exact remainder.";
const BETWEEN_BODY: &str = "date-time-studio-between";
const START_DATE_ROW: &str = "date-time-studio-between-start-date";
const END_DATE_ROW: &str = "date-time-studio-between-end-date";
const INCLUDE_TIMES_ID: &str = "date-time-studio-between-include-times";
const START_TIME_ROW: &str = "date-time-studio-between-start-time";
const END_TIME_ROW: &str = "date-time-studio-between-end-time";
const DURATION_ID: &str = "date-time-studio-between-duration";
const DAYS_WEEKS_ID: &str = "date-time-studio-between-days-weeks";
const CALENDAR_SPAN_ID: &str = "date-time-studio-between-calendar-span";
const VALIDATION_ID: &str = "date-time-studio-between-validation";

fn refresh_current(receipt: &utility_mount::MountReceipt, mounted: &utility_mount::MountReceipt, authorized: bool) -> bool {
    authorized && receipt.is_current() && receipt.matches(mounted)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BetweenDraft {
    start_date: String,
    end_date: String,
    include_times: bool,
    start_time: String,
    end_time: String,
}

#[derive(Clone, Copy)]
enum Field {
    StartDate,
    EndDate,
    StartTime,
    EndTime,
}

impl BetweenDraft {
    fn field(&mut self, field: Field) -> &mut String {
        match field {
            Field::StartDate => &mut self.start_date,
            Field::EndDate => &mut self.end_date,
            Field::StartTime => &mut self.start_time,
            Field::EndTime => &mut self.end_time,
        }
    }
}

/// Durable draft and current calculated result, retained by RootWindow across
/// warm remounts. A remounted body recreates only its window-local inputs.
#[derive(Clone, Debug, PartialEq)]
struct BetweenSession {
    reference: NaiveDateTime,
    reference_refreshed: bool,
    draft: BetweenDraft,
    result: Result<DateBetweenResult, String>,
    extra: offset_zones::Draft,
}

impl BetweenSession {
    pub(super) fn from_reference(reference: NaiveDateTime) -> Self {
        let date = reference.date().format("%Y-%m-%d").to_string();
        let time = format_time(reference.time());
        let draft = BetweenDraft {
            start_date: date.clone(),
            end_date: date,
            include_times: false,
            start_time: time.clone(),
            end_time: time,
        };
        let result = calculate_between(&draft);
        Self {
            reference,
            reference_refreshed: false,
            draft,
            result,
            extra: offset_zones::Draft::new(reference),
        }
    }

    fn update(&mut self, draft: BetweenDraft) {
        self.reference_refreshed = false;
        self.result = calculate_between(&draft);
        self.draft = draft;
    }

    fn refresh_reference(&mut self, reference: NaiveDateTime) {
        self.reference = reference;
        self.reference_refreshed = true;
    }

    // Commit only the editor that raised this event. A rejected or hidden input
    // cannot leak into a later accepted edit through another editor's snapshot.
    fn edit(&mut self, field: Field, text: String, authorized: bool) -> Option<String> {
        let hidden =
            !self.draft.include_times && matches!(field, Field::StartTime | Field::EndTime);
        let accepted = self.draft.field(field);
        if *accepted == text {
            return None;
        }
        if !authorized || hidden {
            return Some(accepted.clone());
        }
        *accepted = text;
        self.reference_refreshed = false;
        self.result = calculate_between(&self.draft);
        None
    }
}

impl Default for BetweenSession {
    fn default() -> Self {
        Self::from_reference(Local::now().naive_local())
    }
}

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::DateTimeStudio;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 900.,
    height: 720.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.,
    height: 360.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

#[derive(Default)]
pub(super) struct Host {
    owner: utility_mount::MountOwner,
    session: Option<Arc<Mutex<BetweenSession>>>,
    pub(super) view: Option<Entity<BetweenPresenter>>,
}

impl Host {
    // Freeze the reference only on the first open. Each later attachment gets
    // fresh window-local inputs and a new receipt for that same accepted draft.
    fn begin_mount(&mut self) -> (Arc<Mutex<BetweenSession>>, utility_mount::MountReceipt) {
        let session = self
            .session
            .get_or_insert_with(|| Arc::new(Mutex::new(BetweenSession::default())));
        (session.clone(), self.owner.attach())
    }

    fn retire(&mut self) {
        self.owner.retire();
        self.view = None;
    }
}

impl RootWindow {
    pub(super) fn open_date_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let view = if let Some(view) = &self.date_time_studio.view {
            view.clone()
        } else {
            let (session, receipt) = self.date_time_studio.begin_mount();
            let root = cx.weak_entity();
            let view = cx.new(|cx| BetweenPresenter::new(root, session, receipt, window, cx));
            self.date_time_studio.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.update(cx, |view, cx| view.focus_start(window, cx));
        cx.notify();
    }

    pub(super) fn focus_date_studio(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.date_time_studio.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_date_studio(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.date_time_studio.view.as_ref() else {
            return false;
        };
        let presenter = view.read(cx);
        if !presenter.accepts_mount(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.date_time_studio.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_date_studio_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self
            .date_time_studio
            .view
            .as_ref()
            .map(|view| view.read(cx))
        else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || [
                &view.start_date,
                &view.end_date,
                &view.start_time,
                &view.end_time,
            ]
            .iter()
            .any(|input| input.read(cx).has_active_composition())
            || view.extra.has_composition(cx)
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_date_studio(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) struct BetweenPresenter {
    root: WeakEntity<RootWindow>,
    host: WindowId,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    session: Arc<Mutex<BetweenSession>>,
    mount: utility_mount::MountReceipt,
    start_date: Entity<InputState>,
    end_date: Entity<InputState>,
    start_time: Entity<InputState>,
    end_time: Entity<InputState>,
    _subscriptions: [Subscription; 4],
    extra: offset_zones::Inputs,
    _extra_subscriptions: Vec<Subscription>,
}

impl BetweenPresenter {
    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<Mutex<BetweenSession>>,
        mount: utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = session
            .lock()
            .map(|session| session.draft.clone())
            .unwrap_or_else(|_| empty_draft());
        let start_date = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD")
                .default_value(draft.start_date.clone())
        });
        let end_date = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD")
                .default_value(draft.end_date.clone())
        });
        let start_time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(draft.start_time.clone())
        });
        let end_time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(draft.end_time.clone())
        });
        let subscriptions = [
            (&start_date, Field::StartDate),
            (&end_date, Field::EndDate),
            (&start_time, Field::StartTime),
            (&end_time, Field::EndTime),
        ]
        .map(|(input, field)| {
            cx.subscribe_in(
                input,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.update_session(field, editor, window, cx);
                    }
                },
            )
        });
        let extra = offset_zones::Inputs::new(&session, window, cx);
        let extra_subscriptions = extra.subscribe(window, cx);
        Self {
            root,
            host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            session,
            mount,
            start_date,
            end_date,
            start_time,
            end_time,
            _subscriptions: subscriptions,
            extra,
            _extra_subscriptions: extra_subscriptions,
        }
    }

    pub(super) fn accepts_mount(&self, mount: &utility_mount::MountReceipt) -> bool {
        self.mount.is_current() && self.mount.matches(mount)
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if self.extra.focus_first(&self.session, window, cx) {
                return;
            }
            self.start_date.focus_handle(cx).focus(window, cx);
        }
    }

    // Only input delivery can read RootWindow. The host can already hold a
    // mutable root lease while attaching, focusing or rendering this presenter.
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && !root.restart_admission.is_fenced()
                    && root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn refresh_reference_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let receipt = self.mount.clone();
        Button::new("date-studio-refresh").small().label("Refresh now")
            .on_click(move |_, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !refresh_current(&receipt, &view.mount, view.current(window, cx)) { return; }
                    let now = Local::now().naive_local();
                    if let Ok(mut session) = view.session.lock() { session.refresh_reference(now); }
                    cx.notify();
                });
            })
    }

    fn update_session(
        &mut self,
        field: Field,
        editor: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mount.is_current() || self.host != window.window_handle().window_id() {
            return;
        }
        let text = editor.read(cx).value().to_string();
        let authorized = self.current(window, cx);
        let restore = self
            .session
            .lock()
            .ok()
            .and_then(|mut session| {
                let between = self.extra.between(&session);
                session.edit(field, text, authorized && between)
            });
        if let Some(accepted) = restore {
            editor.update(cx, |state, cx| state.set_value(accepted, window, cx));
        }
        cx.notify();
    }
}

impl Render for BetweenPresenter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }

        if let Some(body) = self.render_studio_modes(cx) {
            return body.into_any_element();
        }

        let (checked, result, reference, refreshed) = self
            .session
            .lock()
            .map(|session| {
                (
                    session.draft.include_times,
                    Some(session.result.clone()),
                    Some(session.reference),
                    session.reference_refreshed,
                )
            })
            .unwrap_or((false, None, None, false));
        let owner = cx.weak_entity();
        let include_times = Checkbox::new(INCLUDE_TIMES_ID)
            .checked(checked)
            .accessibility_label("Include local times")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(checkbox_indicator(checked, cx))
                    .child(
                        Label::new("Include local times").id(format!("{INCLUDE_TIMES_ID}-label")),
                    ),
            )
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.current(window, cx)
                        && let Ok(mut session) = view.session.lock()
                        && session.draft.include_times == checked
                    {
                        let mut draft = session.draft.clone();
                        draft.include_times = state == CheckboxState::Checked;
                        session.update(draft);
                    }
                    cx.notify();
                });
            });

        let mut body = div()
            .id(BETWEEN_BODY)
            .role(Role::Group)
            .aria_label("Date & Time Studio Between")
            .key_context("DateTimeStudioBetween")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .child(self.studio_mode_buttons(cx))
            .child(Label::new("Between").text_size(px(16.)))
            .when_some(reference, |body, reference| {
                body.child(Label::new(format!(
                    "Frozen reference: {}",
                    reference.format("%Y-%m-%d %H:%M:%S%.f")
                )))
            })
            .child(self.refresh_reference_button(cx))
            .when(refreshed, |body| body.child(Label::new("Reference refreshed. Existing inputs are unchanged.")))
            .child(
                Label::new(DESCRIPTION)
                    .id("date-time-studio-between-description")
                    .text_color(cx.theme().muted_foreground),
            )
            .child(input_row(START_DATE_ROW, "Start date", &self.start_date))
            .child(input_row(END_DATE_ROW, "End date", &self.end_date))
            .child(include_times);

        if checked {
            body = body
                .child(input_row(START_TIME_ROW, "Start time", &self.start_time))
                .child(input_row(END_TIME_ROW, "End time", &self.end_time));
        }

        match result {
            Some(Ok(result)) => {
                body = body
                    .child(
                        Label::new(format_signed_duration(result.exact_duration))
                            .id(DURATION_ID)
                            .text_size(px(16.0)),
                    )
                    .child(
                        Label::new(format!(
                            "{} days · {} weeks",
                            format_number(result.days),
                            format_number(result.weeks),
                        ))
                        .id(DAYS_WEEKS_ID),
                    )
                    .child(
                        Label::new(format_calendar_span(result.calendar_span)).id(CALENDAR_SPAN_ID),
                    );
            }
            Some(Err(error)) => {
                body = body.child(
                    Label::new(error)
                        .id(VALIDATION_ID)
                        .text_color(cx.theme().danger),
                );
            }
            None => {
                body = body.child(
                    Label::new("The Between result is temporarily unavailable.")
                        .id(VALIDATION_ID)
                        .text_color(cx.theme().danger),
                );
            }
        }
        div()
            .id("date-time-studio-scroll")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .child(body)
            .into_any_element()
    }
}

fn input_row(
    id: &'static str,
    label: &'static str,
    input: &Entity<InputState>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(64.0))
                .child(Label::new(label).id(format!("{id}-label"))),
        )
        .child(
            div()
                .w(px(120.0))
                .max_w_full()
                .child(Input::new(input).small().h(px(24.0)).aria_label(label)),
        )
}

fn checkbox_indicator(checked: bool, cx: &App) -> CheckboxIndicator {
    let palette = appearance::current(cx).palette;
    CheckboxIndicator::new()
        .checked(checked)
        .size(px(16.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .when(checked, |indicator| {
            indicator
                .bg(appearance::to_hsla(palette.accent))
                .text_color(appearance::to_hsla(palette.primary_text))
        })
        .flex()
        .items_center()
        .justify_center()
        .child(if checked { "✓" } else { "" })
}

fn empty_draft() -> BetweenDraft {
    BetweenDraft {
        start_date: String::new(),
        end_date: String::new(),
        include_times: false,
        start_time: "09:00".to_owned(),
        end_time: "10:00".to_owned(),
    }
}

fn calculate_between(draft: &BetweenDraft) -> Result<DateBetweenResult, String> {
    let start_date =
        parse_date(&draft.start_date).map_err(|error| format!("Start date: {error}"))?;
    let end_date = parse_date(&draft.end_date).map_err(|error| format!("End date: {error}"))?;
    let (start_time, end_time) = if draft.include_times {
        (
            Some(parse_time(&draft.start_time).map_err(|error| format!("Start time: {error}"))?),
            Some(parse_time(&draft.end_time).map_err(|error| format!("End time: {error}"))?),
        )
    } else {
        (None, None)
    };
    evaluate_between(DateBetweenRequest {
        first: DateBetweenEndpoint {
            value: DateValue::Date(start_date),
            explicit_time: start_time,
        },
        second: DateBetweenEndpoint {
            value: DateValue::Date(end_date),
            explicit_time: end_time,
        },
    })
    .map_err(|error| error.to_string())
}

fn parse_date(input: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(input.trim(), "%Y-%m-%d")
        .map_err(|_| "Use a valid YYYY-MM-DD date.".to_owned())
}

fn parse_time(input: &str) -> Result<NaiveTime, String> {
    ["%H:%M", "%H:%M:%S%.f", "%H:%M:%S"]
        .into_iter()
        .find_map(|format| NaiveTime::parse_from_str(input.trim(), format).ok())
        .ok_or_else(|| "Use HH:MM or HH:MM:SS[.fraction].".to_owned())
}

fn format_time(time: NaiveTime) -> String {
    if time.second() == 0 && time.nanosecond() == 0 {
        return time.format("%H:%M").to_string();
    }
    let value = time.format("%H:%M:%S%.f").to_string();
    let Some((whole, fraction)) = value.split_once('.') else {
        return value;
    };
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{fraction}")
    }
}

fn format_number(value: f64) -> String {
    multi_launcher::common::number_format::format_number(value)
        .unwrap_or_else(|| "unavailable".to_owned())
}

fn format_signed_duration(duration: chrono::Duration) -> String {
    let negative = duration < chrono::Duration::zero();
    let total_seconds = duration.num_seconds().unsigned_abs();
    let nanos = duration.subsec_nanos().unsigned_abs();
    let days = total_seconds / 86_400;
    let remainder = total_seconds % 86_400;
    let hours = remainder / 3_600;
    let minutes = (remainder % 3_600) / 60;
    let seconds = remainder % 60;
    let seconds = if nanos == 0 {
        format!("{seconds}s")
    } else {
        let fraction = format!("{nanos:09}").trim_end_matches('0').to_owned();
        format!("{seconds}.{fraction}s")
    };
    let sign = if negative { "−" } else { "" };
    if days > 0 {
        format!("{sign}{days}d {hours:02}:{minutes:02}:{seconds}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds}")
    }
}

fn format_calendar_span(span: multi_launcher::date_arithmetic::CalendarSpan) -> String {
    let sign = if span.sign < 0 { "−" } else { "" };
    let months = if span.complete_months == 1 {
        "month"
    } else {
        "months"
    };
    format!(
        "Calendar span: {sign}{} complete clipped {months}, then {}",
        span.complete_months,
        format_signed_duration(span.remaining),
    )
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.date_time_studio.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Date & Time Studio";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("date-time-studio-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("date-time-studio-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("date-time-studio-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_date_studio(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("date-time-studio-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("DateTimeStudioResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "date-time-studio-frame".into(),
            title_text,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("DateTimeStudioPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        BetweenDraft, BetweenSession, Field, calculate_between, format_calendar_span,
        format_number, format_signed_duration,
    };
    use chrono::{NaiveDate, NaiveTime};
    use std::sync::{Arc, Mutex};

    #[::core::prelude::v1::test]
    fn refresh_changes_only_the_frozen_reference_across_modes() {
        use super::offset_zones::Mode;
        let first = NaiveDate::from_ymd_opt(2024, 1, 10).unwrap().and_hms_opt(8, 30, 0).unwrap();
        let next = NaiveDate::from_ymd_opt(2025, 3, 2).unwrap().and_hms_opt(14, 15, 0).unwrap();
        for mode in [Mode::Between, Mode::Offset, Mode::Zones, Mode::Schedule] {
            let mut session = BetweenSession::from_reference(first);
            session.draft.start_date = "2023-12-31".into();
            session.draft.end_time = "unfinished".into();
            session.extra.mode = mode;
            session.extra.fields[0] = "2024-02-01 12:00".into();
            session.extra.fields[3] = "2024-11-03".into();
            let draft = session.draft.clone();
            let extra = session.extra.clone();
            session.refresh_reference(next);
            assert_eq!(session.reference, next);
            assert_eq!(session.draft, draft);
            assert_eq!(session.extra, extra);
            assert!(session.reference_refreshed);
            assert_eq!(session.clone().reference, next); // Retained session on reopen.
        }
    }

    #[::core::prelude::v1::test]
    fn retired_mount_cannot_refresh_reference() {
        let owner = super::utility_mount::MountOwner::default();
        let old = owner.attach();
        assert!(super::refresh_current(&old, &old, true));
        assert!(!super::refresh_current(&old, &old, false));
        let new = owner.attach();
        assert!(!super::refresh_current(&old, &new, true));
    }

    fn draft(start_date: &str, end_date: &str) -> BetweenDraft {
        BetweenDraft {
            start_date: start_date.to_owned(),
            end_date: end_date.to_owned(),
            include_times: false,
            start_time: "09:00".to_owned(),
            end_time: "10:00".to_owned(),
        }
    }

    #[test]
    fn rejected_between_edits_restore_the_accepted_field_and_never_leak_to_the_next_change() {
        let reference = NaiveDate::from_ymd_opt(2024, 1, 10)
            .unwrap()
            .and_hms_opt(8, 30, 0)
            .unwrap();
        let mut session = BetweenSession::from_reference(reference);
        let before = session.clone();
        assert_eq!(
            session.edit(Field::StartDate, "2024-02-03".into(), false),
            Some("2024-01-10".into())
        );
        assert_eq!(
            session.edit(Field::EndTime, "27:00".into(), true),
            Some("08:30".into())
        );
        assert_eq!(session, before);
        assert_eq!(
            session.edit(Field::EndDate, "2024-01-13".into(), true),
            None
        );
        assert_eq!(
            session.result.unwrap().exact_duration,
            chrono::Duration::days(3)
        );
    }

    #[test]
    fn between_date_only_matches_the_stock_calendar_span() {
        let result = calculate_between(&draft("2024-01-10", "2024-01-13")).unwrap();
        assert_eq!(format_signed_duration(result.exact_duration), "3d 00:00:0s");
        assert_eq!(format_number(result.days), "3");
        assert_eq!(format_number(result.weeks), "0.428571");
        assert_eq!(
            format_calendar_span(result.calendar_span),
            "Calendar span: 0 complete clipped months, then 3d 00:00:0s",
        );
    }

    #[test]
    fn between_local_times_keep_signed_output_and_exact_validation() {
        let mut values = draft("2024-01-10", "2024-01-09");
        values.include_times = true;
        values.start_time = "08:30:00".to_owned();
        values.end_time = "07:00:00".to_owned();
        let result = calculate_between(&values).unwrap();
        assert_eq!(
            format_signed_duration(result.exact_duration),
            "−1d 01:30:0s"
        );
        assert_eq!(format_number(result.days), "-1.0625");
        assert_eq!(format_number(result.weeks), "-0.151786");
        assert_eq!(
            format_calendar_span(result.calendar_span),
            "Calendar span: −0 complete clipped months, then 1d 01:30:0s",
        );

        values.end_time = "27:00:00".to_owned();
        assert_eq!(
            calculate_between(&values).unwrap_err(),
            "End time: Use HH:MM or HH:MM:SS[.fraction].",
        );
    }

    #[test]
    fn attached_date_studio_close_revokes_input_and_preserves_the_frozen_session() {
        let mut host = super::Host::default();
        let (first, receipt) = host.begin_mount();
        let mut retained = first.lock().unwrap();
        retained.update(draft("2024-01-10", "2024-01-13"));
        let expected = retained.clone();
        drop(retained);
        host.retire();
        assert!(!receipt.is_current());
        let (second, new_receipt) = host.begin_mount();
        assert!(!new_receipt.matches(&receipt));
        assert!(new_receipt.is_current());
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(*second.lock().unwrap(), expected);
    }

    #[test]
    fn session_keeps_current_draft_and_result_across_warm_remounts() {
        let reference = NaiveDate::from_ymd_opt(2024, 1, 10)
            .unwrap()
            .and_time(NaiveTime::from_hms_opt(8, 30, 0).unwrap());
        let session = Arc::new(Mutex::new(BetweenSession::from_reference(reference)));
        {
            let mut retained = session.lock().unwrap();
            let mut values = retained.draft.clone();
            values.end_date = "2024-01-09".to_owned();
            values.include_times = true;
            values.start_time = "08:30:00".to_owned();
            values.end_time = "07:00:00".to_owned();
            retained.update(values);
        }

        let warm_remount = Arc::clone(&session);
        let retained = warm_remount.lock().unwrap();
        assert_eq!(retained.draft.start_date, "2024-01-10");
        assert_eq!(retained.draft.end_date, "2024-01-09");
        assert!(retained.draft.include_times);
        assert_eq!(
            retained.result.as_ref().map(|result| result.exact_duration),
            Ok(chrono::Duration::hours(-25) - chrono::Duration::minutes(30)),
        );
    }
}
