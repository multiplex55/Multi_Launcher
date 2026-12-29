//! Calendar occurrence operations shared by both frontends.
use super::*;
use chrono::Timelike;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecurrenceScope {
    This,
    ThisAndFollowing,
    All,
}

impl RecurrenceScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::This => "This",
            Self::ThisAndFollowing => "This & Following",
            Self::All => "All",
        }
    }
}

pub fn calendar_occurrence_stamp(value: NaiveDateTime) -> NaiveDateTime {
    value.with_nanosecond(0).expect("whole seconds are valid")
}

pub fn calendar_occurrence_is_current(
    event: &CalendarEvent,
    start: NaiveDateTime,
    expected_end: Option<NaiveDateTime>,
) -> bool {
    let start = calendar_occurrence_stamp(start);
    let expected_end = expected_end.map(calendar_occurrence_stamp);
    let Some(range_end) = start.checked_add_signed(Duration::seconds(1)) else {
        return false;
    };
    expand_instances(std::slice::from_ref(event), start, range_end, 64)
        .iter()
        .any(|instance| {
            calendar_occurrence_stamp(instance.start) == start
                && expected_end.is_none_or(|end| calendar_occurrence_stamp(instance.end) == end)
        })
}

fn next_occurrence(event: &CalendarEvent, after: NaiveDateTime) -> Option<NaiveDateTime> {
    let start = after.checked_add_signed(Duration::seconds(1))?;
    let interval = event.recurrence.as_ref()?.interval.max(1) as i64;
    let days = interval.checked_mul(366)?.checked_add(14)?;
    let end = after.checked_add_signed(Duration::try_days(days)?)?;
    expand_instances(std::slice::from_ref(event), start, end, 4096)
        .into_iter()
        .find(|instance| instance.start > after)
        .map(|instance| instance.start)
}

pub(crate) fn apply_delete_scope(
    events: &mut Vec<CalendarEvent>,
    event: &CalendarEvent,
    occurrence_start: NaiveDateTime,
    scope: RecurrenceScope,
) {
    let index = occurrence_index(event, occurrence_start);
    match (event.recurrence.clone(), scope) {
        (_, RecurrenceScope::All) | (None, _) => events.retain(|e| e.id != event.id),
        (Some(rule), RecurrenceScope::ThisAndFollowing) => {
            if index == Some(0) || occurrence_start <= event.start {
                events.retain(|e| e.id != event.id);
            } else {
                let mut updated = event.clone();
                updated.recurrence = Some(RecurrenceRule {
                    end: RecurrenceEnd::OnDate {
                        date: occurrence_start.date() - Duration::days(1),
                    },
                    ..rule
                });
                events.retain(|e| e.id != event.id);
                events.push(updated);
            }
        }
        (Some(rule), RecurrenceScope::This) => {
            if index == Some(0) || occurrence_start <= event.start {
                if let Some(next) = next_occurrence(event, occurrence_start) {
                    let mut updated = event.clone();
                    shift_start(&mut updated, next);
                    shorten_count(&mut updated, index.unwrap_or(0).saturating_add(1));
                    events.retain(|e| e.id != event.id);
                    events.push(updated);
                } else {
                    events.retain(|e| e.id != event.id);
                }
            } else {
                let mut updated = event.clone();
                updated.recurrence = Some(RecurrenceRule {
                    end: RecurrenceEnd::OnDate {
                        date: occurrence_start.date() - Duration::days(1),
                    },
                    ..rule
                });
                events.retain(|e| e.id != event.id);
                events.push(updated);
                if let Some(next) = next_occurrence(event, occurrence_start) {
                    let mut next_event = event.clone();
                    next_event.id = new_event_id();
                    shift_start(&mut next_event, next);
                    shorten_count(&mut next_event, index.unwrap_or(0).saturating_add(1));
                    next_event.updated_at = Some(chrono::Local::now().naive_local());
                    events.push(next_event);
                }
            }
        }
    }
}

pub(crate) fn occurrence_index(event: &CalendarEvent, start: NaiveDateTime) -> Option<u32> {
    let end = start.checked_add_signed(Duration::seconds(1))?;
    expand_instances(std::slice::from_ref(event), start, end, 64)
        .into_iter()
        .find(|instance| instance.start == start)
        .and_then(|instance| instance.recurrence.map(|r| r.occurrence_index))
}

fn shorten_count(event: &mut CalendarEvent, consumed: u32) {
    if let Some(RecurrenceRule {
        end: RecurrenceEnd::AfterCount { count },
        ..
    }) = &mut event.recurrence
    {
        *count = count.saturating_sub(consumed);
    }
}

// An explicit end is absolute, so moving the start must move it by the same amount.
fn shift_start(event: &mut CalendarEvent, start: NaiveDateTime) {
    let delta = start - event.start;
    event.end = event.end.and_then(|end| end.checked_add_signed(delta));
    event.start = start;
}

pub(crate) fn duplicate_occurrence(
    source: &CalendarEvent,
    start: NaiveDateTime,
    now: NaiveDateTime,
) -> anyhow::Result<CalendarEvent> {
    let mut duplicate = source.clone();
    let duration = source.resolved_end() - source.start;
    duplicate.id = new_event_id();
    duplicate.start = start;
    duplicate.end = if source.end.is_some() {
        Some(
            start
                .checked_add_signed(duration)
                .ok_or_else(|| anyhow::anyhow!("Calendar end is out of range"))?,
        )
    } else {
        None
    };
    duplicate.recurrence = None;
    duplicate.created_at = now;
    duplicate.updated_at = None;
    Ok(duplicate)
}

// Details snoozes the source series, even when opened on a later occurrence.
pub(super) fn snooze_source(
    event: &mut CalendarEvent,
    duration: Duration,
    now: NaiveDateTime,
) -> anyhow::Result<()> {
    let start = event
        .start
        .checked_add_signed(duration)
        .ok_or_else(|| anyhow::anyhow!("Calendar start is out of range"))?;
    let end = if let Some(end) = event.end {
        Some(
            end.checked_add_signed(duration)
                .ok_or_else(|| anyhow::anyhow!("Calendar end is out of range"))?,
        )
    } else {
        let minutes = event
            .duration_minutes
            .unwrap_or(if event.all_day { 1440 } else { 0 });
        anyhow::ensure!(
            Duration::try_minutes(minutes)
                .and_then(|span| start.checked_add_signed(span))
                .is_some(),
            "Calendar end is out of range"
        );
        None
    };
    event.start = start;
    event.end = end;
    event.updated_at = Some(now);
    Ok(())
}

#[derive(Clone, Debug)]
pub enum CalendarMutation {
    Create(CalendarEvent),
    Edit {
        occurrence: EventInstance,
        scope: RecurrenceScope,
        event: CalendarEvent,
    },
    Delete {
        occurrence: EventInstance,
        scope: RecurrenceScope,
    },
    Duplicate {
        occurrence: EventInstance,
    },
    Snooze {
        occurrence: EventInstance,
        minutes: i64,
    },
}

impl CalendarMutation {
    pub(super) fn apply(
        self,
        events: &mut Vec<CalendarEvent>,
        now: NaiveDateTime,
    ) -> anyhow::Result<Option<String>> {
        let occurrence = match &self {
            Self::Create(_) => None,
            Self::Edit { occurrence, .. }
            | Self::Delete { occurrence, .. }
            | Self::Snooze { occurrence, .. }
            | Self::Duplicate { occurrence } => Some(occurrence),
        };
        let source = if let Some(occurrence) = occurrence {
            let mut matches = events
                .iter()
                .filter(|event| event.id == occurrence.source_event_id);
            let source = matches
                .next()
                .ok_or_else(|| anyhow::anyhow!("Calendar event was removed"))?;
            anyhow::ensure!(
                matches.next().is_none(),
                "Calendar event identity is ambiguous"
            );
            let range_end = occurrence
                .start
                .checked_add_signed(Duration::seconds(1))
                .ok_or_else(|| anyhow::anyhow!("Calendar occurrence is out of range"))?;
            anyhow::ensure!(
                expand_instances(
                    std::slice::from_ref(source),
                    occurrence.start,
                    range_end,
                    64
                )
                .iter()
                .any(|live| live.instance_id == occurrence.instance_id
                    && live.source_event_id == occurrence.source_event_id
                    && live.start == occurrence.start
                    && live.end == occurrence.end
                    && live.all_day == occurrence.all_day),
                "Calendar occurrence changed"
            );
            Some(source.clone())
        } else {
            None
        };
        match self {
            Self::Create(mut event) => {
                anyhow::ensure!(
                    !events.iter().any(|e| e.id == event.id),
                    "Duplicate Calendar event ID"
                );
                event.created_at = now;
                event.updated_at = Some(now);
                validate_event(&event)?;
                let id = event.id.clone();
                events.push(event);
                Ok(Some(id))
            }
            Self::Edit {
                occurrence,
                scope,
                mut event,
            } => {
                let source = source.expect("checked occurrence has a source");
                event.created_at = source.created_at;
                event.category = source.category.clone();
                event.entity_refs = source.entity_refs.clone();
                event.updated_at = Some(now);
                if source.recurrence.is_none() || scope == RecurrenceScope::All {
                    event.id = source.id.clone();
                    validate_event(&event)?;
                    let existing = events
                        .iter_mut()
                        .find(|e| e.id == source.id)
                        .expect("checked source");
                    *existing = event;
                    Ok(Some(source.id))
                } else {
                    apply_delete_scope(events, &source, occurrence.start, scope);
                    event.id = new_event_id();
                    if scope == RecurrenceScope::This {
                        event.recurrence = None;
                    }
                    validate_event(&event)?;
                    anyhow::ensure!(
                        !events.iter().any(|e| e.id == event.id),
                        "Duplicate Calendar event ID"
                    );
                    let id = event.id.clone();
                    events.push(event);
                    Ok(Some(id))
                }
            }
            Self::Delete { occurrence, scope } => {
                let source = source.expect("checked occurrence has a source");
                apply_delete_scope(events, &source, occurrence.start, scope);
                Ok(None)
            }
            Self::Snooze {
                occurrence,
                minutes,
            } => {
                anyhow::ensure!(
                    (1..=1440).contains(&minutes),
                    "Snooze must be between 1 and 1440 minutes"
                );
                let event = events
                    .iter_mut()
                    .find(|event| event.id == occurrence.source_event_id)
                    .ok_or_else(|| anyhow::anyhow!("Calendar event was removed"))?;
                snooze_source(event, Duration::minutes(minutes), now)?;
                Ok(Some(occurrence.source_event_id))
            }
            Self::Duplicate { occurrence } => {
                let source = source.expect("checked occurrence has a source");
                let duplicate = duplicate_occurrence(&source, occurrence.start, now)?;
                anyhow::ensure!(
                    !events.iter().any(|e| e.id == duplicate.id),
                    "Duplicate Calendar event ID"
                );
                let id = duplicate.id.clone();
                events.push(duplicate);
                Ok(Some(id))
            }
        }
    }
}

fn validate_event(event: &CalendarEvent) -> anyhow::Result<()> {
    anyhow::ensure!(!event.id.trim().is_empty(), "Calendar event ID is required");
    anyhow::ensure!(!event.title.trim().is_empty(), "Title is required");
    anyhow::ensure!(
        event.end.is_none_or(|end| end >= event.start),
        "End must be after start"
    );
    anyhow::ensure!(
        event.duration_minutes.is_none_or(|duration| duration > 0
            && event
                .start
                .checked_add_signed(Duration::try_minutes(duration).unwrap_or(Duration::MAX))
                .is_some()),
        "Duration must be positive and within the supported date range"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> CalendarEvent {
        let start = NaiveDate::from_ymd_opt(2026, 9, 6)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        CalendarEvent {
            id: "series".into(),
            title: "Series".into(),
            start,
            end: Some(start + Duration::minutes(45)),
            duration_minutes: None,
            all_day: false,
            notes: Some("Notes".into()),
            recurrence: Some(RecurrenceRule {
                frequency: RecurrenceFrequency::Daily,
                interval: 1,
                weekly_days: vec![],
                nth_weekday: None,
                end: RecurrenceEnd::AfterCount { count: 4 },
                custom_unit: None,
            }),
            reminders: vec![Reminder { minutes_before: 10 }],
            tags: vec!["tag".into()],
            category: Some("Work".into()),
            created_at: start,
            updated_at: None,
            entity_refs: vec![],
        }
    }

    fn instances(event: &CalendarEvent) -> Vec<EventInstance> {
        expand_instances(
            std::slice::from_ref(event),
            event.start,
            event.start + Duration::days(10),
            64,
        )
    }

    #[test]
    fn snooze_moves_the_source_series_once_and_rejects_stale_or_invalid_requests() {
        let source = event();
        let mut events = vec![source.clone()];
        let occurrence = instances(&source).remove(2);
        let snooze = |minutes| CalendarMutation::Snooze {
            occurrence: occurrence.clone(),
            minutes,
        };
        for minutes in [0, 1441, i64::MAX] {
            assert!(snooze(minutes).apply(&mut events, source.start).is_err());
            assert_eq!(events, [source.clone()]);
        }
        let now = occurrence.start;
        assert_eq!(
            snooze(15).apply(&mut events, now).unwrap(),
            Some(source.id.clone())
        );
        let mut expected = source;
        expected.start += Duration::minutes(15);
        expected.end = Some(expected.end.unwrap() + Duration::minutes(15));
        expected.updated_at = Some(now);
        assert_eq!(events, [expected.clone()]);
        assert!(snooze(15).apply(&mut events, now).is_err());
        assert_eq!(events, [expected]);
    }

    #[test]
    fn snooze_keeps_explicit_and_implicit_end_overflow_atomic() {
        let mut source = event();
        source.start = NaiveDateTime::MAX - Duration::minutes(45);
        source.end = Some(NaiveDateTime::MAX);
        for implicit in [false, true] {
            if implicit {
                source.end = None;
                source.duration_minutes = Some(45);
            }
            let original = source.clone();
            assert!(snooze_source(&mut source, Duration::minutes(1), original.start).is_err());
            assert_eq!(source, original);
        }
    }

    #[test]
    fn snooze_legacy_command_reports_written_and_missing_event_ids() {
        let _guard = calendar_test_guard();
        let original = CALENDAR_DATA.read().unwrap().clone();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("events.json");
        let path = path.to_str().unwrap();
        let source = event();
        std::fs::write(path, serde_json::to_vec(&[&source]).unwrap()).unwrap();
        assert!(!snooze_event_at(path, "missing", Duration::minutes(15)).unwrap());
        assert!(snooze_event_at(path, &source.id, Duration::minutes(15)).unwrap());
        let saved = load_events(path).unwrap();
        restore_calendar_test_data(original);
        assert_eq!(saved[0].start, source.start + Duration::minutes(15));
        assert_eq!(
            saved[0].end,
            Some(source.end.unwrap() + Duration::minutes(15))
        );
    }

    #[test]
    fn delete_first_middle_last_preserves_remaining_count_and_end() {
        for index in [0, 1, 3] {
            let source = event();
            let occurrence = instances(&source).remove(index);
            let mut events = vec![source.clone()];
            CalendarMutation::Delete {
                occurrence: occurrence.clone(),
                scope: RecurrenceScope::This,
            }
            .apply(&mut events, source.start)
            .unwrap();
            let remaining =
                expand_instances(&events, source.start, source.start + Duration::days(10), 64);
            assert_eq!(remaining.len(), 3);
            assert!(
                remaining.iter().all(
                    |i| i.start != occurrence.start && i.end - i.start == Duration::minutes(45)
                )
            );
        }
    }

    #[test]
    fn edit_following_and_duplicate_use_selected_occurrence() {
        let source = event();
        let occurrence = instances(&source).remove(1);
        let mut events = vec![source.clone()];
        CalendarMutation::Duplicate {
            occurrence: occurrence.clone(),
        }
        .apply(&mut events, source.start)
        .unwrap();
        let duplicate = &events[1];
        assert_ne!(duplicate.id, source.id);
        assert_eq!(duplicate.start, occurrence.start);
        assert_eq!(duplicate.end, Some(occurrence.end));
        assert!(duplicate.recurrence.is_none());
        assert_eq!(duplicate.category, source.category);
        let mut edited = source.clone();
        edited.start = occurrence.start;
        edited.end = Some(occurrence.end);
        edited.title = "Changed".into();
        CalendarMutation::Edit {
            occurrence,
            scope: RecurrenceScope::This,
            event: edited,
        }
        .apply(&mut events, source.start)
        .unwrap();
        assert_eq!(events.iter().filter(|e| e.title == "Changed").count(), 1);
        assert!(
            events
                .iter()
                .find(|e| e.title == "Changed")
                .unwrap()
                .recurrence
                .is_none()
        );
    }

    #[test]
    fn rejects_changed_or_ambiguous_occurrence_identity() {
        let source = event();
        let mut occurrence = instances(&source).remove(0);
        occurrence.instance_id.push_str("-stale");
        assert!(
            CalendarMutation::Duplicate { occurrence }
                .apply(&mut vec![source.clone()], source.start)
                .is_err()
        );
        let occurrence = instances(&source).remove(0);
        assert!(
            CalendarMutation::Delete {
                occurrence,
                scope: RecurrenceScope::All
            }
            .apply(&mut vec![source.clone(), source.clone()], source.start)
            .is_err()
        );
    }
}
