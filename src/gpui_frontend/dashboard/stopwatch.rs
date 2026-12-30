use super::*;
use multi_launcher::plugins::stopwatch::{
    self, DashboardStopwatchAction, STOPWATCHES, StopwatchMutation,
};
use multi_launcher::commands::{ActivationSource, CommandBus, LauncherRunPreferences, TimerCommand};
use multi_launcher::dashboard::widgets::{RefreshMode, StopwatchConfig};
use multi_launcher::plugins::stopwatch::StopwatchEntry;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct UiState {
    rows: HashMap<SlotIdentity, (u64, Instant, Vec<StopwatchEntry>, bool)>,
}

impl UiState {
    pub(super) fn retain(&mut self, snapshot: &Snapshot) {
        self.rows.retain(|identity, _| snapshot.slots.iter().any(|slot|
            &slot.identity == identity && matches!(slot.widget, Widget::Stopwatch(_))));
    }
}

pub(super) fn needs_tick(snapshot: &Snapshot) -> bool {
    snapshot.slots.iter().any(|slot| match &slot.widget {
        Widget::Stopwatch(config) => {
            refresh_mode(config) != RefreshMode::Manual
                || STOPWATCHES.lock().is_ok_and(|watches| watches.values().any(|watch| !watch.paused))
        }
        _ => false,
    })
}

fn refresh_mode(config: &StopwatchConfig) -> RefreshMode {
    if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
        RefreshMode::Manual
    } else {
        config.refresh_mode
    }
}

fn throttle_seconds(config: &StopwatchConfig) -> f32 {
    if config.refresh_mode == RefreshMode::Throttled && config.refresh_throttle_secs.is_finite() {
        config.refresh_throttle_secs.max(0.0)
    } else { 0.0 }
}

fn refresh_tooltip(config: &StopwatchConfig) -> String {
    match refresh_mode(config) {
        RefreshMode::Manual => "Manual refresh only.".into(),
        RefreshMode::Throttled => format!("Minimum refresh interval {:.0}s.", throttle_seconds(config)),
        RefreshMode::Auto => format!(
            "Refreshes every {:.0}s unless you refresh manually.", config.refresh_interval_secs
        ),
    }
}

fn watch_row_id(slot: &SlotIdentity, id: u64, generation: u64) -> String {
    pinned_commands::stock_target_name(slot, "body", &format!("stopwatch:{id}:{generation}"))
}

fn refresh_due(config: &StopwatchConfig, elapsed: Duration, pending: bool) -> bool {
    let throttle = throttle_seconds(config);
    if pending {
        return elapsed.as_secs_f64() >= f64::from(throttle);
    }
    if refresh_mode(config) == RefreshMode::Manual {
        return false;
    }
    let interval = if config.refresh_interval_secs.is_finite() {
        config.refresh_interval_secs.max(1.0)
    } else { 1.0 };
    elapsed.as_secs_f64() >= f64::from(interval.max(throttle))
}

pub(super) fn render(
    state: &mut UiState,
    slot: &Slot,
    generation: u64,
    epoch: u64,
    revision: u64,
    _slot_index: usize,
    config: &StopwatchConfig,
    cx: &Context<RootWindow>,
) -> AnyElement {
    let identity = slot.identity.clone();
    let refresh = state.rows.get(&identity).is_none_or(|(layout, last, _, pending)|
        *layout != generation || refresh_due(config, last.elapsed(), *pending));
    if refresh && let Ok(watches) = STOPWATCHES.lock() {
        state.rows.insert(identity.clone(), (generation, Instant::now(), watches.values().cloned().collect(), false));
    }
    let mut rows = state.rows.get(&identity).map(|(_, _, rows, _)| rows.clone()).unwrap_or_default();
    rows.sort_by(|a, b| a.label.cmp(&b.label).then(a.id.cmp(&b.id)));
    let refresh_identity = slot.identity.clone();
    let refresh = Button::new(SharedString::from(
        pinned_commands::stock_target_name(&identity, "header", "stopwatch-refresh"),
    ))
        .label("Refresh").small().tooltip(refresh_tooltip(config))
        .on_click(cx.listener(move |root, _, window, cx| {
            if !window.has_active_dialog(cx)
                && root.dashboard_action_current(generation, &refresh_identity, epoch, revision, window, cx)
            {
                if let Some((_, _, _, pending)) = root.dashboard_ui.stopwatch.rows.get_mut(&refresh_identity) {
                    *pending = true;
                }
                cx.notify();
            }
        }));
    let mut content = div().flex().flex_col().gap_1()
        .child(div().flex().items_center().gap_2()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size))).child(refresh));
    if rows.is_empty() {
        content = content.child(Label::new("No stopwatches running"));
    }
    for watch in rows {
        let elapsed = elapsed_label(watch.id);
        let mut row = div()
            .id(SharedString::from(watch_row_id(&identity, watch.id, watch.generation)))
            .flex().items_center().gap_2()
            .child(Label::new(watch.label.clone()).id("watch-label"))
            .child(Label::new(elapsed).id("watch-elapsed"))
            .child(Label::new(if watch.paused { "Paused" } else { "Running" }).id("watch-status"));
        for (operation, caption) in [
            if watch.paused {
                (DashboardStopwatchAction::Resume, "Resume")
            } else {
                (DashboardStopwatchAction::Pause, "Pause")
            },
            (DashboardStopwatchAction::Stop, "Stop"),
        ] {
            let identity = slot.identity.clone();
            let id = watch.id;
            let watch_generation = watch.generation;
            let paused = watch.paused;
            row = row.child(Button::new(caption).label(caption).small().on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx)
                    || !root.dashboard_action_current(generation, &identity, epoch, revision, window, cx)
                {
                    return;
                }
                let Some(_permit) = root.restart_admission.admit() else { return; };
                if !root.dashboard_source.claim(|snapshot| {
                    current_slot(snapshot, generation, &identity)
                        && snapshot.slots.iter().any(|slot| slot.identity == identity
                            && matches!(slot.widget, Widget::Stopwatch(_)))
                }) {
                    return;
                }
                let command = match operation {
                    DashboardStopwatchAction::Pause => TimerCommand::StopwatchPause(id),
                    DashboardStopwatchAction::Resume => TimerCommand::StopwatchResume(id),
                    DashboardStopwatchAction::Stop => TimerCommand::StopwatchStop(id),
                };
                let action = Action {
                    label: format!("{caption} stopwatch {id}"),
                    desc: "Stopwatch".into(),
                    action: format!("stopwatch:{}:{id}", caption.to_lowercase()),
                    args: None,
                };
                let result = match stopwatch::checked_dashboard_stopwatch_action(
                    id, watch_generation, paused, operation,
                ) {
                    StopwatchMutation::Updated => Ok(()),
                    _ => Err(anyhow::anyhow!("Stopwatch changed; choose the current row again")),
                };
                let outcome = CommandBus.complete_checked_stopwatch_search_action(
                    command, &action, ActivationSource::Click,
                    LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false },
                    result,
                );
                if outcome.is_ok() {
                    if let Some((_, _, _, pending)) = root.dashboard_ui.stopwatch.rows.get_mut(&identity) {
                        *pending = true;
                    }
                    let query = root.query.read(cx).value().to_string();
                    root.refresh_launcher_results(query, cx);
                }
                cx.notify();
            })));
        }
        content = content.child(row);
    }
    content.into_any_element()
}

fn elapsed_label(id: u64) -> String {
    stopwatch::format_elapsed(id).unwrap_or_else(|| "--".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stopwatch_row_identity_distinguishes_duplicate_slots_and_reused_watch_ids() {
        let slot = |occurrence| SlotIdentity::Id {
            widget: "stopwatch".into(), id: "same".into(), occurrence,
        };
        let first = watch_row_id(&slot(0), 42, 1);
        assert_eq!(first, watch_row_id(&slot(0), 42, 1));
        assert_ne!(first, watch_row_id(&slot(1), 42, 1));
        assert_ne!(first, watch_row_id(&slot(0), 43, 1));
        assert_ne!(first, watch_row_id(&slot(0), 42, 2));
    }

    #[::core::prelude::v1::test]
    fn stopwatch_refresh_tooltip_follows_effective_mode() {
        let mut config = StopwatchConfig::default();
        config.refresh_mode = RefreshMode::Auto;
        config.manual_refresh_only = false;
        config.refresh_interval_secs = 12.;
        assert_eq!(refresh_tooltip(&config), "Refreshes every 12s unless you refresh manually.");
        config.manual_refresh_only = true;
        assert_eq!(refresh_tooltip(&config), "Manual refresh only.");
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 7.;
        assert_eq!(refresh_tooltip(&config), "Minimum refresh interval 7s.");
        config.manual_refresh_only = false;
        config.refresh_mode = RefreshMode::Manual;
        assert_eq!(refresh_tooltip(&config), "Manual refresh only.");
    }

    #[::core::prelude::v1::test]
    fn elapsed_tracks_live_pause_resume_and_removal() {
        let id = stopwatch::start_stopwatch_named(Some("dashboard elapsed test".into()));
        assert_ne!(elapsed_label(id), "--");
        assert_eq!(stopwatch::try_pause_stopwatch(id), StopwatchMutation::Updated);
        assert_eq!(Some(elapsed_label(id)), stopwatch::format_elapsed(id));
        assert_eq!(stopwatch::try_resume_stopwatch(id), StopwatchMutation::Updated);
        assert_ne!(elapsed_label(id), "--");
        assert_eq!(stopwatch::try_stop_stopwatch(id), StopwatchMutation::Updated);
        assert_eq!(elapsed_label(id), "--");
    }

    #[::core::prelude::v1::test]
    fn manual_refresh_respects_throttle_and_auto_interval() {
        let mut config = StopwatchConfig::default();
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_interval_secs = 10.0;
        config.refresh_throttle_secs = 5.0;
        assert!(!refresh_due(&config, Duration::from_secs(4), true));
        assert!(refresh_due(&config, Duration::from_secs(5), true));
        assert!(!refresh_due(&config, Duration::from_secs(5), false));
        assert!(refresh_due(&config, Duration::from_secs(10), false));
        config.refresh_mode = RefreshMode::Manual;
        assert!(!refresh_due(&config, Duration::from_secs(100), false));
        assert!(refresh_due(&config, Duration::ZERO, true));
    }
}
