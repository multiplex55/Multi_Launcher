use super::*;
use super::offset_zones::Mode;
use multi_launcher::date_arithmetic::{
    FoldChoice, LocalResolution, NamedTimeZone, ScheduleCadence, ScheduleOccurrence,
    SchedulePreviewRequest, preview_schedule,
};
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};
use chrono::{Offset as _, TimeZone as _};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub(super) cadence: ScheduleCadence,
    selected: Option<usize>,
    fold: Option<FoldChoice>,
    revision: u64,
}

impl Default for Draft {
    fn default() -> Self {
        Self { cadence: ScheduleCadence::Daily, selected: None, fold: None, revision: 0 }
    }
}

impl Draft {
    pub(super) fn set_cadence(&mut self, cadence: ScheduleCadence) {
        if self.cadence != cadence {
            self.cadence = cadence;
            self.clear_selection();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
        self.fold = None;
        self.revision = self.revision.wrapping_add(1);
    }

    fn select(&mut self, index: usize) {
        if self.selected != Some(index) {
            self.selected = Some(index);
            self.fold = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn occurrences(&self, fields: &[String; 12]) -> Result<Vec<ScheduleOccurrence>, String> {
        let date = parse_date(&fields[8]).map_err(|e| format!("First date: {e}"))?;
        let time = parse_time(&fields[9]).map_err(|e| format!("First time: {e}"))?;
        let zone = NamedTimeZone::parse(&fields[10]).map_err(|e| e.to_string())?;
        let count = fields[11].trim().parse::<usize>().map_err(|_| "Enter an occurrence count from 1 to 32.".to_owned())?;
        preview_schedule(SchedulePreviewRequest { first_local: date.and_time(time), zone, cadence: self.cadence, count })
            .map_err(|e| e.to_string())
    }

    fn selected_value(&self, fields: &[String; 12]) -> Result<multi_launcher::date_arithmetic::ZonedDateTime, String> {
        let occurrences = self.occurrences(fields)?;
        let occurrence = self.selected.and_then(|index| occurrences.get(index))
            .ok_or_else(|| "Select an occurrence.".to_owned())?;
        occurrence.resolution.select(self.fold).map_err(|e| e.to_string())
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct ScheduleReceipt {
    session: Arc<Mutex<BetweenSession>>,
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    host: WindowId,
    popout: bool,
    visibility_revision: u64,
    schedule_revision: u64,
    local: NaiveDateTime,
}

fn calendar_local(instant: chrono::DateTime<chrono::Utc>) -> Result<NaiveDateTime, String> {
    let utc = instant.naive_utc();
    utc.checked_add_offset(Local.offset_from_utc_datetime(&utc).fix())
        .ok_or_else(|| "The selected instant is outside the local calendar range.".into())
}

fn minute_local(instant: chrono::DateTime<chrono::Utc>) -> Result<NaiveDateTime, String> {
    let local = calendar_local(instant)?;
    if local.second() != 0 || local.nanosecond() != 0 {
        return Err("The Calendar editor accepts minute-aligned local times.".into());
    }
    Ok(local)
}

fn source_focus_current(focused: Option<FloatingWindowKey>, owner_current: bool) -> bool {
    focused == Some(KEY) && owner_current
}

fn reveal_source_current(source: bool, selection: bool, revision: bool, foreground: bool) -> bool {
    source && selection && revision && foreground
}

fn reveal_revision_current(expected: u64, actual: u64, visible: bool) -> bool {
    expected == actual && visible
}

#[cfg(windows)]
fn rollback_studio_reveal(visibility: &RootVisibility, revision: u64, native: NativeWindow, was_visible: bool) {
    if was_visible { return; }
    let _ = visibility.claim_without_visibility_request(|| {
        if reveal_revision_current(revision, visibility.request_revision.load(Ordering::Acquire), visibility.visible.load(Ordering::Acquire)) {
            visibility.set_visible(false);
            let _ = set_native_window_visible(native, false);
        }
        revision
    });
}

fn resolution_summary(resolution: &LocalResolution) -> &'static str {
    match resolution {
        LocalResolution::Single(_) => "resolved",
        LocalResolution::Ambiguous { .. } => "repeated local time; choose earlier or later",
        LocalResolution::Nonexistent { .. } => "nonexistent local time",
    }
}

impl ScheduleReceipt {
    fn selection_current(&self) -> bool {
        self.session.lock().ok().is_some_and(|session| session.extra.mode == Mode::Schedule
            && session.extra.schedule.revision == self.schedule_revision
            && session.extra.schedule.selected_value(&session.extra.fields).ok()
                .and_then(|value| minute_local(value.instant_utc).ok()) == Some(self.local))
    }

    pub(in crate::gpui_frontend) fn source_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.mount.is_current() && self.selection_current() && !root.restart_admission.is_fenced()
            && root.date_time_studio.view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.accepts_mount(&self.mount) && !view.rehosting && view.host == self.host && view.popout == self.popout
                    && Arc::ptr_eq(&view.session, &self.session)
            })
            && if self.popout {
                root.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host && popup.native == Some(self.native))
                    && native_window_is_valid(self.native)
                    && root.root_visibility.request_revision.load(Ordering::Acquire) == self.visibility_revision
            } else {
                root.native_window == Some(self.native) && root.root_window.is_some_and(|host| host.window_id() == self.host)
            }
    }

    pub(in crate::gpui_frontend) fn local(&self) -> NaiveDateTime { self.local }

    pub(in crate::gpui_frontend) fn report_error(&self, root: &RootWindow, cx: &mut Context<RootWindow>, error: String) {
        if let Some(view) = root.date_time_studio.view.as_ref() {
            view.update(cx, |view, cx| {
                if view.accepts_mount(&self.mount)
                    && let Ok(mut session) = view.session.lock()
                    && session.extra.schedule.revision == self.schedule_revision
                {
                    session.extra.error = Some(error);
                    cx.notify();
                }
            });
        }
    }

    // The Calendar may take focus after admission. The source mount and exact
    // selected occurrence must still be current when its editor is prepared.
    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        if self.popout {
            return self.source_current(root, cx)
                && window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                && json_utility::native_host_current(&root.root_visibility, self.visibility_revision, root.native_window, false)
                && self.session.lock().ok().is_some_and(|session| session.extra.mode == Mode::Schedule
                    && session.extra.schedule.revision == self.schedule_revision
                    && session.extra.schedule.selected_value(&session.extra.fields).ok()
                        .and_then(|value| minute_local(value.instant_utc).ok()) == Some(self.local));
        }
        self.mount.is_current()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && source_focus_current(
                root.floating_workspace.focused_window(),
                root.external_owner_is_current(window.focused(cx).as_ref(), window, cx),
            )
            && root.native_window == Some(self.native)
            && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(&root.root_visibility, self.visibility_revision, Some(self.native), false)
            && root.date_time_studio.view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.accepts_mount(&self.mount)
                    && view.mount().is_some_and(|mount| root.floating_workspace.is_mounted(KEY, mount))
                    && Arc::ptr_eq(&view.session, &self.session)
            })
            && self.session.lock().ok().is_some_and(|session| {
                session.extra.mode == Mode::Schedule
                    && session.extra.schedule.revision == self.schedule_revision
                    && session.extra.schedule.selected_value(&session.extra.fields).ok()
                        .and_then(|value| minute_local(value.instant_utc).ok()) == Some(self.local)
            })
    }
}

impl RootWindow {
    fn handoff_studio_calendar(&mut self, mut receipt: ScheduleReceipt, cx: &mut Context<Self>) {
        #[cfg(not(windows))]
        { let _ = (receipt, cx); return; }
        #[cfg(windows)]
        {
        let (Some(host), Some(native)) = (self.root_window, self.native_window) else { return; };
        if !reveal_source_current(receipt.source_current(self, cx), receipt.selection_current(),
            self.root_visibility.request_revision.load(Ordering::Acquire) == receipt.visibility_revision,
            json_utility::native_host_current(&self.root_visibility, receipt.visibility_revision, Some(receipt.native), true))
        { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let visibility = self.root_visibility.clone();
        let mut was_visible = true;
        let mut claimed = false;
        let source = receipt.native;
        let Some(revision) = visibility.claim_without_visibility_request(|| {
            if visibility.request_revision.load(Ordering::Acquire) != receipt.visibility_revision
                || !receipt.mount.is_current() || !receipt.selection_current()
                || current_foreground_identity() != Some(source.identity)
                || !json_utility::native_host_current(&visibility, receipt.visibility_revision, Some(source), true)
            { return 0; }
            was_visible = visibility.visible.load(Ordering::Acquire);
            let revision = if was_visible { visibility.request_revision.load(Ordering::Acquire) }
                else { visibility.set_visible(true).0 };
            if set_native_window_visible(native, true).is_err() {
                if !was_visible {
                    visibility.set_visible(false);
                    let _ = set_native_window_visible(native, false);
                }
                return revision;
            }
            claimed = true;
            revision
        }) else { return; };
        if !claimed { return; }
        receipt.visibility_revision = revision;
        if !receipt.source_current(self, cx) || current_foreground_identity() != Some(receipt.native.identity) {
            rollback_studio_reveal(&visibility, revision, native, was_visible);
            return;
        }
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let mount = receipt.mount.clone();
        let session = receipt.session.clone();
        let schedule_revision = receipt.schedule_revision;
        let local = receipt.local;
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let current = root.update(cx, |root, cx| receipt.source_current(root, cx)).unwrap_or(false);
            let guard = AtomicU64::new(1);
            let activated = current && current_foreground_identity() == Some(source.identity)
                && activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                mount.is_current() && !admission.is_fenced()
                    && visibility.is_current(revision, true)
                    && session.lock().ok().is_some_and(|s| s.extra.mode == Mode::Schedule
                        && s.extra.schedule.revision == schedule_revision
                        && s.extra.schedule.selected_value(&s.extra.fields).ok()
                            .and_then(|value| minute_local(value.instant_utc).ok()) == Some(local))
                    && json_utility::native_host_current(&visibility, revision, Some(source), true));
            if activated {
                for _ in 0..100 {
                    if current_foreground_identity() == Some(native.identity) { break; }
                    if !visibility.is_current(revision, true) || !mount.is_current() { break; }
                    cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
                }
            }
            if !activated || current_foreground_identity() != Some(native.identity) {
                rollback_studio_reveal(&visibility, revision, native, was_visible);
                return;
            }
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                root.prepare_studio_calendar(receipt, window, cx);
            });
        }).detach();
        }
    }
}

impl BetweenPresenter {
    pub(super) fn render_schedule(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((fields, draft)) = self.session.lock().ok()
            .map(|s| (s.extra.fields.clone(), s.extra.schedule.clone())) else { return Empty.into_any_element(); };
        let mut body = div().flex().flex_col().gap_2().w_full().min_w_0()
            .child(Label::new("Schedule preview"))
            .child(Label::new("Preview calendar-date occurrences only. This does not create alarms or recurring events."))
            .child(self.extra_date_row(Mode::Schedule, 8, "studio-schedule-date", "First date", cx))
            .child(self.extra_time_row(Mode::Schedule, 9, "studio-schedule-time", "First local time", cx))
            .child(input_row(&self.jump, cx, "studio-schedule-zone", "Named zone", &self.extra.fields[10]));
        if let Ok(zones) = multi_launcher::date_arithmetic::search_time_zones(&fields[10], 5) {
            for zone in zones {
                let name = zone.name().to_owned();
                let expected = fields[10].clone();
                let owner = cx.weak_entity();
                body = body.child(self.jump.button(&format!("studio-schedule-zone-{name}"), Button::new(format!("studio-schedule-zone-{name}")).small()
                    .label(name.clone()).on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.extra_change(Mode::Schedule, window, cx, |extra| {
                                if extra.fields[10] == expected {
                                    extra.edit(10, name.clone(), NaiveDateTime::MIN);
                                }
                            });
                            view.sync_extra_inputs(usize::MAX, window, cx);
                        });
                    }), cx));
            }
        }
        body = body.child(div().flex().items_center().gap_2().child(Label::new("Schedule cadence"))
            .child(self.unit_selector(unit_chooser::Value::Cadence(draft.cadence), cx)));
        body = body.child(input_row(&self.jump, cx, "studio-schedule-count", "Occurrences (1–32)", &self.extra.fields[11]));
        match draft.occurrences(&fields) {
            Err(error) => body = body.child(Label::new(error).text_color(cx.theme().danger)),
            Ok(rows) => {
                for row in &rows {
                    let owner = cx.weak_entity();
                    let index = row.index;
                    let revision = draft.revision;
                    body = body.child(self.jump.button(&format!("studio-schedule-row-{index}"), Button::new(format!("studio-schedule-row-{index}")).small()
                        .label(format!("{} {} · {} · {}", if draft.selected == Some(index) { "✓" } else { "" }, index + 1, row.requested_local, resolution_summary(&row.resolution)))
                        .on_click(move |_, window, app| {
                            let _ = owner.update(app, |view, cx| view.extra_change(Mode::Schedule, window, cx, |extra| {
                                if extra.schedule.revision == revision { extra.schedule.select(index); }
                            }));
                        }), cx));
                }
                if let Some(row) = draft.selected.and_then(|index| rows.get(index))
                    && let LocalResolution::Ambiguous { earlier, later, .. } = &row.resolution {
                    for (choice, value) in [(FoldChoice::Earlier, earlier), (FoldChoice::Later, later)] {
                        let owner = cx.weak_entity();
                        let revision = draft.revision;
                        body = body.child(self.jump.button(&format!("studio-schedule-fold-{choice:?}"), Button::new(format!("studio-schedule-fold-{choice:?}")).small()
                            .label(format!("{choice:?} · {}", value.display_label()))
                            .on_click(move |_, window, app| {
                                let _ = owner.update(app, |view, cx| view.extra_change(Mode::Schedule, window, cx, |extra| {
                                    if extra.schedule.revision == revision {
                                        extra.schedule.fold = Some(choice);
                                        extra.schedule.revision = extra.schedule.revision.wrapping_add(1);
                                    }
                                }));
                            }), cx));
                    }
                }
                if draft.selected.is_some() {
                    match draft.selected_value(&fields) {
                        Err(error) => body = body.child(Label::new(error).text_color(cx.theme().danger)),
                        Ok(value) => {
                            let text = value.display_label();
                            body = body.child(Label::new(text.clone()));
                            let owner = cx.weak_entity();
                            body = body.child(self.jump.button("studio-schedule-copy", Button::new("studio-schedule-copy").small().label("Copy selected occurrence")
                                .on_click(move |_, window, app| {
                                    let _ = owner.update(app, |view, cx| {
                                        if !view.current(window, cx) { return; }
                                        if let Ok(mut session) = view.session.lock()
                                            && session.extra.mode == Mode::Schedule
                                            && session.extra.schedule.selected_value(&session.extra.fields).ok()
                                                .is_some_and(|value| value.display_label() == text) {
                                            session.extra.error = ArboardClipboardBackend.write_text(&text).err().map(|e| e.to_string());
                                        }
                                        cx.notify();
                                    });
                                }), cx));
                            match minute_local(value.instant_utc) {
                                Err(error) => body = body.child(Label::new(error).text_color(cx.theme().danger)),
                                Ok(local) => {
                                    body = body.child(Label::new(format!("Calendar local time · {local}")));
                                    let owner = cx.weak_entity();
                                    let revision = draft.revision;
                                    body = body.child(self.jump.button("studio-schedule-calendar", Button::new("studio-schedule-calendar").small().label("Prepare unsaved calendar entry")
                                        .on_click(move |_, window, app| {
                                            let _ = owner.update(app, |view, cx| {
                                                if !view.current(window, cx) { return; }
                                                let Some(root) = view.root.upgrade() else { return; };
                                                let native = view.native;
                                                let visibility_revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
                                                let Some(native) = native else { return; };
                                                let current = view.session.lock().ok().is_some_and(|session|
                                                    session.extra.mode == Mode::Schedule && session.extra.schedule.revision == revision
                                                        && session.extra.schedule.selected_value(&session.extra.fields).ok()
                                                            .and_then(|value| minute_local(value.instant_utc).ok()) == Some(local));
                                                if !current { return; }
                                                let receipt = ScheduleReceipt { session: view.session.clone(), mount: view.mount.clone(),
                                                    native, host: view.host, popout: view.popout, visibility_revision, schedule_revision: revision, local };
                                                window.defer(cx, move |window, app| {
                                                    let _ = root.update(app, |root, cx| {
                                                        if receipt.popout { root.handoff_studio_calendar(receipt, cx); }
                                                        else { root.prepare_studio_calendar(receipt, window, cx); }
                                                    });
                                                });
                                            });
                                        }), cx));
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(error) = self.session.lock().ok().and_then(|s| s.extra.error.clone()) {
            body = body.child(Label::new(error).text_color(cx.theme().danger));
        }
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn cadence_invalidates_occurrence_and_fold_only_on_change() {
        let mut draft = Draft::default();
        draft.select(1);
        draft.fold = Some(FoldChoice::Later);
        let previous = draft.clone();
        draft.set_cadence(ScheduleCadence::Daily);
        assert_eq!(draft, previous);
        draft.set_cadence(ScheduleCadence::Weekly);
        assert_eq!((draft.selected, draft.fold), (None, None));
        assert_eq!(draft.revision, previous.revision + 1);
    }

    #[::core::prelude::v1::test]
    fn calendar_reveal_accepts_hidden_root_only_for_current_source() {
        // Root visibility is deliberately absent from the source gate. A hidden
        // root is revealed only after these receipts have been accepted.
        assert!(super::reveal_source_current(true, true, true, true));
        assert!(!super::reveal_source_current(false, true, true, true));
        assert!(!super::reveal_source_current(true, false, true, true));
        assert!(!super::reveal_source_current(true, true, false, true));
        assert!(!super::reveal_source_current(true, true, true, false));
        assert!(super::reveal_revision_current(7, 7, true));
        assert!(!super::reveal_revision_current(7, 8, true));
        assert!(!super::reveal_revision_current(7, 7, false));
    }
    use super::{Draft, FoldChoice, LocalResolution, NaiveDateTime, ScheduleCadence, KEY, source_focus_current};

    fn fields() -> [String; 12] {
        let mut fields = std::array::from_fn(|_| String::new());
        fields[8] = "2026-03-07".into();
        fields[9] = "02:30".into();
        fields[10] = "America/New_York".into();
        fields[11] = "3".into();
        fields
    }

    #[test]
    fn schedule_keeps_gaps_and_rejects_invalid_counts() {
        let mut fields = fields();
        let mut draft = Draft::default();
        let rows = draft.occurrences(&fields).unwrap();
        assert!(matches!(rows[1].resolution, LocalResolution::Nonexistent { .. }));
        draft.select(1);
        assert!(draft.selected_value(&fields).is_err());
        fields[11] = "33".into();
        assert!(draft.occurrences(&fields).is_err());
    }

    #[test]
    fn schedule_selection_and_fold_are_bound_to_revision() {
        let mut fields = fields();
        fields[8] = "2026-11-01".into();
        fields[9] = "01:30".into();
        let mut draft = Draft::default();
        draft.select(0);
        assert!(draft.selected_value(&fields).is_err());
        draft.fold = Some(FoldChoice::Later);
        assert!(draft.selected_value(&fields).is_ok());
        let revision = draft.revision;
        draft.select(1);
        assert_eq!(draft.fold, None);
        assert_ne!(draft.revision, revision);
        draft.clear_selection();
        assert!(draft.selected_value(&fields).is_err());
    }

    #[test]
    fn calendar_rejects_subminute_instants() {
        let instant = NaiveDateTime::parse_from_str("2026-01-01 12:00:01", "%Y-%m-%d %H:%M:%S")
            .unwrap().and_utc();
        assert!(super::minute_local(instant).is_err());
    }

    #[test]
    fn calendar_admission_requires_studio_focus_and_current_owner() {
        assert!(source_focus_current(Some(KEY), true));
        assert!(!source_focus_current(None, true));
        assert!(!source_focus_current(Some(KEY), false));
    }
}
