use super::{WidgetAction, WidgetSettingsContext, WidgetSettingsUiResult};
use crate::actions::Action;
use crate::dashboard::dashboard::DashboardContext;
use crate::mouse_gestures::engine::DirMode;
use crate::mouse_gestures::selection::{GestureFocusArgs, GestureToggleArgs};
use eframe::egui;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Widget-owned capacity-one loader for work that must not run on egui's render thread.
pub(crate) struct BackgroundLoader<R: Send + 'static, T: Send + 'static> {
    requests: Option<SyncSender<(R, egui::Context)>>,
    results: Receiver<Result<T, &'static str>>,
    worker: Option<JoinHandle<()>>,
    in_flight: bool,
    failure: Option<&'static str>,
}

impl<R: Send + 'static, T: Send + 'static> BackgroundLoader<R, T> {
    pub(crate) fn new(mut load: impl FnMut(R) -> T + Send + 'static) -> Self {
        let (request_tx, request_rx) = mpsc::sync_channel::<(R, egui::Context)>(1);
        let (result_tx, result_rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("dashboard-widget-loader".into())
            .spawn(move || {
                while let Ok((request, repaint)) = request_rx.recv() {
                    let result = catch_unwind(AssertUnwindSafe(|| load(request)));
                    let panicked = result.is_err();
                    let result =
                        result.map_err(|_| "background loader workload panicked unexpectedly");
                    if result_tx.send(result).is_err() {
                        break;
                    }
                    repaint.request_repaint();
                    if panicked {
                        break;
                    }
                }
            })
            .expect("failed to start dashboard widget loader");
        Self {
            requests: Some(request_tx),
            results: result_rx,
            worker: Some(worker),
            in_flight: false,
            failure: None,
        }
    }

    pub(crate) fn request(&mut self, request: R, repaint: &egui::Context) -> bool {
        if self.in_flight {
            return false;
        }
        let Some(requests) = self.requests.as_ref() else {
            return false;
        };
        match requests.try_send((request, repaint.clone())) {
            Ok(()) => {
                self.in_flight = true;
                true
            }
            Err(TrySendError::Full(_)) => false,
            Err(TrySendError::Disconnected(_)) => {
                self.in_flight = false;
                self.requests.take();
                self.failure = Some("background loader stopped unexpectedly");
                false
            }
        }
    }

    pub(crate) fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    pub(crate) fn poll(&mut self) -> Option<T> {
        match self.results.try_recv() {
            Ok(Ok(result)) => {
                self.in_flight = false;
                Some(result)
            }
            Ok(Err(failure)) => {
                self.in_flight = false;
                self.requests.take();
                self.failure = Some(failure);
                None
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.in_flight = false;
                if self.requests.take().is_some() {
                    self.failure = Some("background loader stopped unexpectedly");
                }
                None
            }
        }
    }

    pub(crate) fn take_failure(&mut self) -> Option<&'static str> {
        self.failure.take()
    }
}

impl<R: Send + 'static, T: Send + 'static> Drop for BackgroundLoader<R, T> {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            } else {
                // Providers used by production widgets are bounded. Reap an active worker away
                // from egui so removing a widget never blocks the render thread.
                let _ = thread::Builder::new()
                    .name("dashboard-widget-reaper".into())
                    .spawn(move || {
                        let _ = worker.join();
                    });
            }
        }
    }
}

pub(crate) fn submit_background_refresh<R: Send + 'static, T: Send + 'static>(
    loader: &mut BackgroundLoader<R, T>,
    request: R,
    repaint: &egui::Context,
    refresh_pending: &mut bool,
    last_refresh: &mut Instant,
) -> bool {
    if loader.request(request, repaint) {
        // Submission, rather than publication, advances the schedule so a slow provider does not
        // cause the automatic scheduler to immediately enqueue duplicate work after publication.
        *last_refresh = Instant::now();
        true
    } else {
        // An explicit request arriving in flight is retained for exactly one follow-up attempt.
        *refresh_pending = true;
        false
    }
}

pub(crate) fn observe_search_generation(
    generation: u64,
    last_generation: &mut u64,
    refresh_pending: &mut bool,
) -> bool {
    if generation == *last_generation {
        return false;
    }
    *last_generation = generation;
    *refresh_pending = true;
    true
}

pub(crate) fn observe_owned_search_publication(
    mode: RefreshMode,
    generation: u64,
    last_generation: &mut u64,
    request_resolved: bool,
    awaiting_ticket: &mut Option<u64>,
    refresh_pending: &mut bool,
) -> bool {
    if mode != RefreshMode::Manual {
        return observe_search_generation(generation, last_generation, refresh_pending);
    }
    let Some(_) = *awaiting_ticket else {
        return false;
    };
    if !request_resolved {
        return false;
    }
    *awaiting_ticket = None;
    *last_generation = generation;
    *refresh_pending = true;
    true
}

pub(crate) fn merge_json(base: &Value, updates: &Value) -> Value {
    match (base, updates) {
        (Value::Object(a), Value::Object(b)) => {
            let mut merged = a.clone();
            for (k, v) in b {
                merged.insert(k.clone(), v.clone());
            }
            Value::Object(merged)
        }
        _ => updates.clone(),
    }
}

pub(crate) fn plugin_names(ctx: &WidgetSettingsContext<'_>) -> Vec<String> {
    if let Some(infos) = ctx.plugin_infos {
        let mut names: Vec<String> = infos
            .iter()
            .filter(|(name, _, _)| {
                ctx.enabled_plugins
                    .map(|set| set.contains(name))
                    .unwrap_or(true)
            })
            .map(|(name, _, _)| name.clone())
            .collect();
        names.sort();
        names.dedup();
        return names;
    }
    if let Some(manager) = ctx.plugins {
        let mut names = manager.plugin_names();
        if let Some(enabled) = ctx.enabled_plugins {
            names.retain(|name| enabled.contains(name));
        }
        names.sort();
        names
    } else {
        Vec::new()
    }
}

pub(crate) fn find_plugin<'a>(
    ctx: &'a DashboardContext<'a>,
    name: &str,
) -> Option<std::sync::RwLockReadGuard<'a, Box<dyn crate::plugin::Plugin>>> {
    ctx.plugins.iter().find(|plugin| plugin.name() == name)
}

pub(crate) fn gesture_focus_action(
    label: &str,
    tokens: &str,
    dir_mode: DirMode,
    binding_idx: Option<usize>,
) -> WidgetAction {
    let args = GestureFocusArgs {
        label: label.to_string(),
        tokens: tokens.to_string(),
        dir_mode,
        binding_idx,
    };
    WidgetAction {
        action: Action {
            label: label.to_string(),
            desc: "Mouse gestures".into(),
            action: "mg:dialog:focus".into(),
            args: serde_json::to_string(&args).ok(),
        },
        query_override: None,
    }
}

pub(crate) fn gesture_toggle_action(
    label: &str,
    tokens: &str,
    dir_mode: DirMode,
    enabled: bool,
) -> WidgetAction {
    let args = GestureToggleArgs {
        label: label.to_string(),
        tokens: tokens.to_string(),
        dir_mode,
        enabled,
    };
    WidgetAction {
        action: Action {
            label: format!("Toggle {label}"),
            desc: "Mouse gestures".into(),
            action: "mg:toggle".into(),
            args: serde_json::to_string(&args).ok(),
        },
        query_override: None,
    }
}

pub(crate) fn edit_typed_settings<C: DeserializeOwned + Serialize + Default>(
    ui: &mut egui::Ui,
    value: &mut Value,
    ctx: &WidgetSettingsContext<'_>,
    render: impl FnOnce(&mut egui::Ui, &mut C, &WidgetSettingsContext<'_>) -> bool,
) -> WidgetSettingsUiResult {
    let mut changed = false;
    let mut error = None;
    if value.is_null() {
        *value = serde_json::to_value(C::default()).unwrap_or_else(|_| json!({}));
        changed = true;
    }

    let original = value.clone();
    let mut cfg: C = match serde_json::from_value(original.clone()) {
        Ok(cfg) => cfg,
        Err(e) => {
            error = Some(format!("Failed to parse settings: {e}"));
            C::default()
        }
    };

    let before = serde_json::to_value(&cfg).unwrap_or_else(|_| json!({}));
    let ui_changed = render(ui, &mut cfg, ctx);
    changed |= ui_changed;
    let serialized = serde_json::to_value(&cfg).unwrap_or_else(|_| json!({}));
    let merged = merge_json(&original, &serialized);
    if merged != *value {
        *value = merged;
        changed = true;
    } else if ui_changed && serialized != before {
        changed = true;
    }

    WidgetSettingsUiResult { changed, error }
}

#[derive(Debug, Clone)]
pub struct TimedCache<T> {
    pub data: T,
    pub last_refresh: Instant,
    pub interval: Duration,
}

impl<T> TimedCache<T> {
    pub fn new(data: T, interval: Duration) -> Self {
        Self {
            data,
            last_refresh: Instant::now() - interval,
            interval,
        }
    }
    pub fn should_refresh(&self) -> bool {
        self.last_refresh.elapsed() >= self.interval
    }
    pub fn refresh(&mut self, update: impl FnOnce(&mut T)) {
        update(&mut self.data);
        self.last_refresh = Instant::now();
    }
    pub fn touch(&mut self) {
        self.last_refresh = Instant::now();
    }
    pub fn set_interval(&mut self, interval: Duration) {
        self.interval = interval;
    }
    pub fn invalidate(&mut self) {
        self.last_refresh = Instant::now() - self.interval;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RefreshMode {
    #[default]
    Auto,
    Manual,
    Throttled,
}

impl std::fmt::Display for RefreshMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RefreshMode::Auto => write!(f, "Auto"),
            RefreshMode::Manual => write!(f, "Manual"),
            RefreshMode::Throttled => write!(f, "Throttled"),
        }
    }
}

pub(crate) fn default_refresh_throttle_secs() -> f32 {
    5.0
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RefreshSchedule {
    pub interval: Duration,
    pub mode: RefreshMode,
    pub throttle: Duration,
}

impl RefreshSchedule {
    pub(crate) fn wait(&self, elapsed: Duration, requested: bool) -> Option<Duration> {
        let interval = match (requested, self.mode) {
            (true, RefreshMode::Throttled) => self.throttle,
            (true, _) => Duration::ZERO,
            (false, RefreshMode::Manual) => return None,
            (false, _) => self.effective_interval(),
        };
        Some(interval.saturating_sub(elapsed))
    }

    pub fn effective_interval(&self) -> Duration {
        match self.mode {
            RefreshMode::Throttled => self.interval.max(self.throttle),
            _ => self.interval,
        }
    }
}

pub(crate) fn refresh_schedule(
    interval: Duration,
    refresh_mode: RefreshMode,
    manual_refresh_only: bool,
    throttle_secs: f32,
) -> RefreshSchedule {
    let mode = if manual_refresh_only && refresh_mode == RefreshMode::Auto {
        RefreshMode::Manual
    } else {
        refresh_mode
    };
    RefreshSchedule {
        interval,
        mode,
        throttle: Duration::from_secs_f32(throttle_secs.max(0.0)),
    }
}

pub(crate) fn run_refresh_schedule(
    ctx: &DashboardContext<'_>,
    schedule: RefreshSchedule,
    refresh_pending: &mut bool,
    last_refresh: &mut Instant,
) -> bool {
    if ctx.reduce_dashboard_work_when_unfocused
        && (!ctx.dashboard_visible || !ctx.dashboard_focused)
    {
        *last_refresh = Instant::now();
        return false;
    }
    let elapsed = last_refresh.elapsed();
    let should_auto = match schedule.mode {
        RefreshMode::Auto => elapsed >= schedule.interval,
        RefreshMode::Manual => false,
        RefreshMode::Throttled => elapsed >= schedule.effective_interval(),
    };
    let should_refresh = *refresh_pending || should_auto;
    if !should_refresh {
        return false;
    }
    if schedule.mode == RefreshMode::Throttled && elapsed < schedule.throttle {
        return false;
    }
    *refresh_pending = false;
    true
}

pub(crate) fn refresh_settings_ui(
    ui: &mut egui::Ui,
    settings_ctx: &WidgetSettingsContext<'_>,
    identity_prefix: &'static str,
    seconds: &mut f32,
    refresh_mode: &mut RefreshMode,
    throttle_secs: &mut f32,
    manual_refresh_only: Option<&mut bool>,
    tooltip: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Refresh every");
        let resp = ui
            .add(egui::DragValue::new(seconds).range(1.0..=300.0).speed(0.5))
            .on_hover_text(tooltip);
        settings_ctx.register_jump_mode_target(
            ui,
            &resp,
            format!("{identity_prefix}/refresh-interval"),
            "Refresh interval",
            crate::gui::jump_mode::TargetKind::Slider,
        );
        changed |= resp.changed();
        ui.label("seconds");
    });
    ui.horizontal(|ui| {
        ui.label("Refresh mode");
        let selected = refresh_mode.to_string();
        let anchor_identity = format!("{identity_prefix}/refresh-mode");
        let popup_scope = settings_ctx.combo_popup_scope(&anchor_identity);
        let combo = egui::ComboBox::from_id_salt(ui.id().with("refresh_mode"))
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for (mode, value, label) in [
                    ("auto", RefreshMode::Auto, "Auto"),
                    ("manual", RefreshMode::Manual, "Manual"),
                    ("throttled", RefreshMode::Throttled, "Throttled"),
                ] {
                    let response = ui.selectable_value(refresh_mode, value, label);
                    settings_ctx.register_jump_mode_target_in_scope(
                        popup_scope.as_ref(),
                        ui,
                        &response,
                        format!("{identity_prefix}/refresh-mode-option/{mode}"),
                        "Refresh mode option",
                        crate::gui::jump_mode::TargetKind::Selectable,
                    );
                    changed |= response.changed();
                }
            });
        settings_ctx.register_jump_mode_target(
            ui,
            &combo.response,
            anchor_identity,
            "Refresh mode",
            crate::gui::jump_mode::TargetKind::ComboBox,
        );
    });
    if *refresh_mode == RefreshMode::Throttled {
        ui.horizontal(|ui| {
            ui.label("Minimum interval");
            let response = ui.add(
                egui::DragValue::new(throttle_secs)
                    .range(1.0..=300.0)
                    .speed(0.5),
            );
            settings_ctx.register_jump_mode_target(
                ui,
                &response,
                format!("{identity_prefix}/refresh-throttle"),
                "Refresh throttle",
                crate::gui::jump_mode::TargetKind::Slider,
            );
            changed |= response.changed();
            ui.label("seconds");
        });
    }
    if let Some(manual_refresh_only) = manual_refresh_only {
        if *manual_refresh_only && *refresh_mode == RefreshMode::Auto {
            *refresh_mode = RefreshMode::Manual;
            changed = true;
        }
        if *manual_refresh_only != (*refresh_mode == RefreshMode::Manual) {
            *manual_refresh_only = *refresh_mode == RefreshMode::Manual;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::{
        BackgroundLoader, RefreshMode, TimedCache, merge_json, observe_owned_search_publication,
        observe_search_generation, submit_background_refresh,
    };
    use crate::plugin::PluginSearchUpdates;
    use serde_json::json;
    use std::sync::mpsc::{TryRecvError, channel};

    #[test]
    fn merge_json_preserves_unknown_fields() {
        let base = json!({"known": 1, "extra": {"keep": true}});
        let updates = json!({"known": 2});
        let merged = merge_json(&base, &updates);
        assert_eq!(merged["known"], json!(2));
        assert_eq!(merged["extra"], json!({"keep": true}));
    }

    #[test]
    fn background_loader_is_nonblocking_single_flight_and_owned() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let mut loader = BackgroundLoader::new(move |value: usize| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            value * 2
        });
        let repaint = eframe::egui::Context::default();
        assert!(loader.request(21, &repaint));
        started_rx.recv().unwrap();
        assert!(!loader.request(22, &repaint));
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
        release_tx.send(()).unwrap();
        let result = loop {
            if let Some(result) = loader.poll() {
                break result;
            }
            std::thread::yield_now();
        };
        assert_eq!(result, 42);
        drop(loader);
    }

    #[test]
    fn dropping_active_loader_returns_before_provider_finishes() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (finished_tx, finished_rx) = channel();
        let mut loader = BackgroundLoader::new(move |()| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            finished_tx.send(()).unwrap();
        });
        assert!(loader.request((), &eframe::egui::Context::default()));
        started_rx.recv().unwrap();
        drop(loader);
        assert!(matches!(finished_rx.try_recv(), Err(TryRecvError::Empty)));
        release_tx.send(()).unwrap();
        finished_rx.recv().unwrap();
    }

    #[test]
    fn panicking_loader_reports_explicit_failure_and_requests_repaint() {
        let repaint = eframe::egui::Context::default();
        let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let callback_wakes = std::sync::Arc::clone(&wakes);
        repaint.set_request_repaint_callback(move |_| {
            callback_wakes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let mut loader = BackgroundLoader::new(|(): ()| -> () { panic!("controlled panic") });
        assert!(loader.request((), &repaint));
        while loader.is_in_flight() {
            let _ = loader.poll();
            std::thread::yield_now();
        }
        while wakes.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(
            loader.take_failure(),
            Some("background loader workload panicked unexpectedly")
        );
        assert_eq!(wakes.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(loader.take_failure(), None);
        assert!(!loader.request((), &repaint));
    }
    #[test]
    fn successful_submission_advances_schedule_and_inflight_request_queues_followup() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let mut loader = BackgroundLoader::new(move |value: usize| {
            started_tx.send(value).unwrap();
            release_rx.recv().unwrap();
            value
        });
        let repaint = eframe::egui::Context::default();
        let mut cache = TimedCache::new((), std::time::Duration::from_secs(60));
        let mut pending = false;

        assert!(submit_background_refresh(
            &mut loader,
            1,
            &repaint,
            &mut pending,
            &mut cache.last_refresh,
        ));
        assert!(!cache.should_refresh());
        started_rx.recv().unwrap();

        pending = false;
        assert!(!submit_background_refresh(
            &mut loader,
            2,
            &repaint,
            &mut pending,
            &mut cache.last_refresh,
        ));
        assert!(pending);
        release_tx.send(()).unwrap();
        while loader.poll().is_none() {
            std::thread::yield_now();
        }

        pending = false;
        assert!(submit_background_refresh(
            &mut loader,
            2,
            &repaint,
            &mut pending,
            &mut cache.last_refresh,
        ));
        assert_eq!(started_rx.recv().unwrap(), 2);
        release_tx.send(()).unwrap();
    }

    #[test]
    fn plugin_publication_generation_invalidates_cached_query_once() {
        let mut observed = 4;
        let mut pending = false;
        assert!(observe_search_generation(5, &mut observed, &mut pending));
        assert_eq!(observed, 5);
        assert!(pending);
        pending = false;
        assert!(!observe_search_generation(5, &mut observed, &mut pending));
        assert!(!pending);
    }

    #[test]
    fn unrelated_publication_does_not_arm_manual_provider_refresh() {
        let updates = PluginSearchUpdates::default();
        updates.notify("windows");
        let mut observed_browser_generation = 0;
        let mut manual_refresh_pending = false;
        assert!(!observe_search_generation(
            updates.source_generation("browser_tabs"),
            &mut observed_browser_generation,
            &mut manual_refresh_pending,
        ));
        assert!(!manual_refresh_pending);
    }

    #[test]
    fn manual_request_consumes_own_later_publication_exactly_once() {
        let mut observed = 3;
        let mut awaiting = Some(3);
        let mut pending = false;
        assert!(!observe_owned_search_publication(
            RefreshMode::Manual,
            3,
            &mut observed,
            false,
            &mut awaiting,
            &mut pending,
        ));
        assert!(observe_owned_search_publication(
            RefreshMode::Manual,
            4,
            &mut observed,
            true,
            &mut awaiting,
            &mut pending,
        ));
        assert!(pending);
        assert_eq!(awaiting, None);
        pending = false;
        assert!(!observe_owned_search_publication(
            RefreshMode::Manual,
            5,
            &mut observed,
            true,
            &mut awaiting,
            &mut pending,
        ));
        assert!(!pending);
    }
}
