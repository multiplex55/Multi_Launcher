#![allow(clippy::field_reassign_with_default)]

use multi_launcher::gui::register_event_sender;
use multi_launcher::mouse_gestures::db::{
    BindingEntry, BindingKind, GestureDb, GestureEntry, SCHEMA_VERSION,
};
use multi_launcher::mouse_gestures::engine::DirMode;
use multi_launcher::mouse_gestures::overlay::OverlayBackend;
use multi_launcher::mouse_gestures::service::{
    CancelBehavior, CursorPositionProvider, HookEvent, MockHookBackend, MouseGestureConfig,
    MouseGestureService, NoMatchBehavior, OverlayFactory, RightClickBackend,
    should_ignore_window_title,
};
use once_cell::sync::Lazy;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::tempdir;

static TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

#[derive(Default)]
struct TestOverlayState {
    trail_clears: AtomicUsize,
    hint_hides: AtomicUsize,
}

#[derive(Clone)]
struct TestOverlayBackend {
    state: Arc<TestOverlayState>,
}

impl OverlayBackend for TestOverlayBackend {
    fn draw_trail_segment(
        &mut self,
        _from: (f32, f32),
        _to: (f32, f32),
        _color: [u8; 4],
        _width: f32,
    ) {
    }

    fn clear_trail(&mut self) {
        self.state.trail_clears.fetch_add(1, Ordering::SeqCst);
    }

    fn show_hint(&mut self, _text: &str, _position: (f32, f32)) {}

    fn hide_hint(&mut self) {
        self.state.hint_hides.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct TestOverlayFactory {
    state: Arc<TestOverlayState>,
}

impl OverlayFactory for TestOverlayFactory {
    fn trail_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(TestOverlayBackend {
            state: Arc::clone(&self.state),
        })
    }

    fn hint_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(TestOverlayBackend {
            state: Arc::clone(&self.state),
        })
    }
}

#[derive(Default)]
struct HintRecordingState {
    hints: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct RecordingHintBackend {
    state: Arc<HintRecordingState>,
}

impl OverlayBackend for RecordingHintBackend {
    fn draw_trail_segment(
        &mut self,
        _from: (f32, f32),
        _to: (f32, f32),
        _color: [u8; 4],
        _width: f32,
    ) {
    }

    fn clear_trail(&mut self) {}

    fn show_hint(&mut self, text: &str, _position: (f32, f32)) {
        if let Ok(mut guard) = self.state.hints.lock() {
            guard.push(text.to_string());
        }
    }

    fn hide_hint(&mut self) {}
}

#[derive(Clone)]
struct HintRecordingFactory {
    state: Arc<HintRecordingState>,
}

impl OverlayFactory for HintRecordingFactory {
    fn trail_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(TestOverlayBackend {
            state: Arc::new(TestOverlayState::default()),
        })
    }

    fn hint_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(RecordingHintBackend {
            state: Arc::clone(&self.state),
        })
    }
}

#[derive(Default)]
struct TestRightClickBackend {
    clicks: AtomicUsize,
}

impl RightClickBackend for TestRightClickBackend {
    fn send_right_click(&self) {
        self.clicks.fetch_add(1, Ordering::SeqCst);
    }
}

struct TestCursorProvider {
    position: Mutex<Option<(f32, f32)>>,
    reads: AtomicUsize,
}

impl TestCursorProvider {
    fn new(pos: (f32, f32)) -> Self {
        Self {
            position: Mutex::new(Some(pos)),
            reads: AtomicUsize::new(0),
        }
    }

    fn set_position(&self, pos: (f32, f32)) {
        if let Ok(mut guard) = self.position.lock() {
            *guard = Some(pos);
        }
    }

    fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    fn wait_for_read_after(&self, previous: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.read_count() > previous {
                return true;
            }
            sleep(Duration::from_millis(1));
        }
        false
    }
}

impl CursorPositionProvider for TestCursorProvider {
    fn cursor_position(&self) -> Option<(f32, f32)> {
        let position = self.position.lock().ok().and_then(|guard| *guard);
        self.reads.fetch_add(1, Ordering::SeqCst);
        position
    }
}

fn wait_for_hint(state: &HintRecordingState, timeout: Duration) -> Option<String> {
    wait_for_hint_matching(state, timeout, |_| true)
}

fn wait_for_hint_matching(
    state: &HintRecordingState,
    timeout: Duration,
    matches: impl Fn(&str) -> bool,
) -> Option<String> {
    let start = Instant::now();
    loop {
        if let Ok(guard) = state.hints.lock()
            && let Some(hit) = guard.iter().rev().find(|hint| matches(hint))
        {
            return Some(hit.clone());
        }
        if start.elapsed() >= timeout {
            return None;
        }
        sleep(Duration::from_millis(5));
    }
}

#[test]
fn start_stop_installs_and_uninstalls_once() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));

    service.start();
    service.start();
    service.stop();
    service.stop();

    assert_eq!(handle.install_count(), 1);
    assert_eq!(handle.uninstall_count(), 1);
}

#[test]
fn should_ignore_window_title_handles_matches() {
    let ignore = vec!["Notepad".to_string(), "  firefox  ".to_string()];
    assert!(should_ignore_window_title(&ignore, "Notepad"));
    assert!(should_ignore_window_title(&ignore, "Mozilla Firefox"));
    assert!(should_ignore_window_title(
        &ignore,
        "FIREFOX - Private Browsing"
    ));
    assert!(!should_ignore_window_title(&ignore, "Terminal"));
}

#[test]
fn should_ignore_window_title_skips_empty_entries() {
    let ignore = vec!["".to_string(), "   ".to_string()];
    assert!(!should_ignore_window_title(&ignore, "Notepad"));
}

#[test]
fn disabling_config_stops_worker_and_blocks_hook_events() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));
    let mut config = MouseGestureConfig::default();

    config.enabled = true;
    service.update_config(config.clone());
    assert!(service.is_running());
    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));

    config.enabled = false;
    service.update_config(config);

    assert!(!service.is_running());
    assert!(!handle.emit(HookEvent::RButtonDown(None, None, None, None)));
}

#[test]
fn runtime_suppressions_are_nested_and_release_is_idempotent() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));
    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    service.update_config(config);
    assert!(handle.emit(HookEvent::SelectBinding(0)));

    let first = service.acquire_runtime_suppression();
    let second = service.acquire_runtime_suppression();

    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert_eq!(handle.uninstall_count(), 0);
    assert!(!handle.emit(HookEvent::SelectBinding(0)));
    assert!(service.release_runtime_suppression(first));
    assert!(!service.release_runtime_suppression(first));
    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert!(!handle.emit(HookEvent::SelectBinding(0)));

    assert!(service.release_runtime_suppression(second));
    assert!(service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert!(handle.emit(HookEvent::SelectBinding(0)));

    service.stop();
    assert_eq!(handle.uninstall_count(), 1);
    assert!(!handle.emit(HookEvent::SelectBinding(0)));
}

#[test]
fn releasing_suppression_does_not_enable_disabled_gestures() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));

    let token = service.acquire_runtime_suppression();
    assert!(service.release_runtime_suppression(token));

    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 0);
    assert_eq!(handle.uninstall_count(), 0);
}

#[test]
fn config_changes_while_suppressed_update_desired_state_only() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));
    let token = service.acquire_runtime_suppression();
    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.trail_width = 7.0;

    service.update_config(config.clone());
    service.update_config(config);

    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 0);
    assert!(service.release_runtime_suppression(token));
    assert!(service.is_running());
    assert_eq!(handle.install_count(), 1);

    service.stop();
}

#[test]
fn disabling_while_suppressed_prevents_final_release_restart() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));
    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    service.update_config(config.clone());
    let token = service.acquire_runtime_suppression();

    config.enabled = false;
    service.update_config(config);
    assert!(service.release_runtime_suppression(token));

    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert_eq!(handle.uninstall_count(), 1);
}

#[test]
fn db_update_while_suppressed_waits_for_final_release() {
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend(Box::new(backend));
    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    service.update_config(config);
    let token = service.acquire_runtime_suppression();

    service.update_db(Some(Arc::new(Mutex::new(GestureDb::default()))));

    assert!(!service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert_eq!(handle.uninstall_count(), 0);
    assert!(!handle.emit(HookEvent::SelectBinding(0)));
    assert!(service.release_runtime_suppression(token));
    assert!(service.is_running());
    assert_eq!(handle.install_count(), 1);
    assert!(handle.emit(HookEvent::SelectBinding(0)));

    service.stop();
    assert_eq!(handle.uninstall_count(), 1);
    assert!(!handle.emit(HookEvent::SelectBinding(0)));
}

#[test]
fn cancel_event_clears_overlays_and_does_not_click() {
    let (backend, handle) = MockHookBackend::new();
    let overlay_state = Arc::new(TestOverlayState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(TestOverlayFactory {
        state: Arc::clone(&overlay_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        cursor_provider_trait,
    );

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.cancel_behavior = CancelBehavior::DoNothing;
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    sleep(Duration::from_millis(50));
    let clears_before = overlay_state.trail_clears.load(Ordering::SeqCst);
    let hides_before = overlay_state.hint_hides.load(Ordering::SeqCst);

    assert!(handle.emit(HookEvent::Cancel));
    sleep(Duration::from_millis(50));

    let clears_after = overlay_state.trail_clears.load(Ordering::SeqCst);
    let hides_after = overlay_state.hint_hides.load(Ordering::SeqCst);
    assert!(clears_after > clears_before);
    assert!(hides_after >= hides_before);
    assert_eq!(click_backend.clicks.load(Ordering::SeqCst), 0);

    service.stop();
}

#[test]
fn no_match_pass_through_click_sends_right_click() {
    let (backend, handle) = MockHookBackend::new();
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(TestOverlayFactory {
        state: Arc::new(TestOverlayState::default()),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.no_match_behavior = NoMatchBehavior::PassThroughClick;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    // Give the worker time to capture the initial cursor position before moving.
    sleep(Duration::from_millis(50));
    cursor_provider.set_position((50.0, 0.0));
    assert!(handle.emit(HookEvent::RButtonUp(None, None)));
    sleep(Duration::from_millis(50));

    assert_eq!(click_backend.clicks.load(Ordering::SeqCst), 1);

    service.stop();
}

#[test]
fn no_match_noop_does_not_send_right_click() {
    let (backend, handle) = MockHookBackend::new();
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(TestOverlayFactory {
        state: Arc::new(TestOverlayState::default()),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.no_match_behavior = NoMatchBehavior::DoNothing;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    // Give the worker time to capture the initial cursor position before moving.
    sleep(Duration::from_millis(50));
    cursor_provider.set_position((50.0, 0.0));
    assert!(handle.emit(HookEvent::RButtonUp(None, None)));
    sleep(Duration::from_millis(50));

    assert_eq!(click_backend.clicks.load(Ordering::SeqCst), 0);

    service.stop();
}

#[test]
fn hint_text_includes_best_guess_and_match_type() {
    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let db = GestureDb {
        schema_version: SCHEMA_VERSION,
        gestures: vec![GestureEntry {
            label: "Open Browser".into(),
            tokens: "RU".into(),
            dir_mode: DirMode::Four,
            stroke: Vec::new(),
            enabled: true,
            bindings: vec![BindingEntry {
                label: "Open Browser".into(),
                kind: BindingKind::Execute,
                action: "stopwatch:show:1".into(),
                args: None,
                enabled: true,
            }],
        }],
    };
    service.update_db(Some(Arc::new(Mutex::new(db))));

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    // Give the worker time to capture the initial cursor position before moving.
    sleep(Duration::from_millis(50));
    cursor_provider.set_position((50.0, 0.0));
    sleep(Duration::from_millis(50));

    let last = wait_for_hint(&hint_state, Duration::from_millis(500)).expect("hint text");
    assert_eq!(
        last,
        "R\nWheel: cycle • 1-9: select • Release: run • Esc: cancel\nClosest: Open Browser [prefix]"
    );

    service.stop();
}

#[test]
fn practice_mode_suppresses_execute_action() {
    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let db = GestureDb {
        schema_version: SCHEMA_VERSION,
        gestures: vec![GestureEntry {
            label: "Open Browser".into(),
            tokens: "R".into(),
            dir_mode: DirMode::Four,
            stroke: Vec::new(),
            enabled: true,
            bindings: vec![BindingEntry {
                label: "Open Browser".into(),
                kind: BindingKind::Execute,
                action: "stopwatch:show:1".into(),
                args: None,
                enabled: true,
            }],
        }],
    };
    service.update_db(Some(Arc::new(Mutex::new(db))));

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.practice_mode = true;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config);

    let (tx, rx) = std::sync::mpsc::channel();
    let _event_sink = register_event_sender(tx);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    sleep(Duration::from_millis(5));
    cursor_provider.set_position((50.0, 0.0));
    assert!(handle.emit(HookEvent::RButtonUp(None, None)));
    sleep(Duration::from_millis(20));

    assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());

    service.stop();
}

#[test]
fn cheat_sheet_overlay_shows_after_delay_without_tokens() {
    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let db = GestureDb {
        schema_version: SCHEMA_VERSION,
        gestures: vec![
            GestureEntry {
                label: "Open Browser".into(),
                tokens: "R".into(),
                dir_mode: DirMode::Four,
                stroke: Vec::new(),
                enabled: true,
                bindings: vec![BindingEntry {
                    label: "Open Browser".into(),
                    kind: BindingKind::Execute,
                    action: "stopwatch:show:1".into(),
                    args: None,
                    enabled: true,
                }],
            },
            GestureEntry {
                label: "Close Window".into(),
                tokens: "L".into(),
                dir_mode: DirMode::Four,
                stroke: Vec::new(),
                enabled: true,
                bindings: vec![BindingEntry {
                    label: "Close Window".into(),
                    kind: BindingKind::Execute,
                    action: "window:close".into(),
                    args: None,
                    enabled: true,
                }],
            },
        ],
    };
    service.update_db(Some(Arc::new(Mutex::new(db))));

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.deadzone_px = 100.0;
    config.trail_interval_ms = 10;
    config.recognition_interval_ms = 10;
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    sleep(Duration::from_millis(300));

    let last = wait_for_hint(&hint_state, Duration::from_millis(500)).expect("hint text");
    assert!(last.contains("Cheat sheet"));
    assert!(last.contains("Open Browser"));

    service.stop();
}

#[test]
fn selection_persists_across_gesture_sessions() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let dir = tempdir().expect("tempdir");
    std::env::set_current_dir(dir.path()).expect("set current dir");

    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let db = GestureDb {
        schema_version: SCHEMA_VERSION,
        gestures: vec![GestureEntry {
            label: "Open Browser".into(),
            tokens: "R".into(),
            dir_mode: DirMode::Four,
            stroke: Vec::new(),
            enabled: true,
            bindings: vec![
                BindingEntry {
                    label: "Primary".into(),
                    kind: BindingKind::Execute,
                    action: "stopwatch:show:1".into(),
                    args: None,
                    enabled: true,
                },
                BindingEntry {
                    label: "Secondary".into(),
                    kind: BindingKind::Execute,
                    action: "stopwatch:show:2".into(),
                    args: None,
                    enabled: true,
                },
            ],
        }],
    };
    service.update_db(Some(Arc::new(Mutex::new(db.clone()))));

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config.clone());

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    sleep(Duration::from_millis(5));
    cursor_provider.set_position((50.0, 0.0));
    sleep(Duration::from_millis(20));
    assert!(handle.emit(HookEvent::SelectBinding(1)));
    sleep(Duration::from_millis(10));
    assert!(handle.emit(HookEvent::RButtonUp(None, None)));
    sleep(Duration::from_millis(20));

    service.stop();

    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );
    service.update_db(Some(Arc::new(Mutex::new(db))));
    service.update_config(config);

    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    sleep(Duration::from_millis(5));
    cursor_provider.set_position((50.0, 0.0));
    sleep(Duration::from_millis(50));

    let hint_text = wait_for_hint(&hint_state, Duration::from_millis(500)).expect("hint text");
    assert!(hint_text.contains("Secondary"));

    service.stop();
}

#[test]
fn numeric_selection_updates_hint_text() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let dir = tempdir().expect("tempdir");
    std::env::set_current_dir(dir.path()).expect("set current dir");

    let (backend, handle) = MockHookBackend::new();
    let hint_state = Arc::new(HintRecordingState::default());
    let overlay_factory: Arc<dyn OverlayFactory> = Arc::new(HintRecordingFactory {
        state: Arc::clone(&hint_state),
    });
    let click_backend = Arc::new(TestRightClickBackend::default());
    let click_backend_trait: Arc<dyn RightClickBackend> = click_backend.clone();
    let cursor_provider = Arc::new(TestCursorProvider::new((0.0, 0.0)));
    let cursor_provider_trait: Arc<dyn CursorPositionProvider> = cursor_provider.clone();

    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        overlay_factory,
        Arc::clone(&click_backend_trait),
        Arc::clone(&cursor_provider_trait),
    );

    let db = GestureDb {
        schema_version: SCHEMA_VERSION,
        gestures: vec![GestureEntry {
            label: "Open Browser".into(),
            tokens: "R".into(),
            dir_mode: DirMode::Four,
            stroke: Vec::new(),
            enabled: true,
            bindings: vec![
                BindingEntry {
                    label: "First".into(),
                    kind: BindingKind::Execute,
                    action: "stopwatch:show:1".into(),
                    args: None,
                    enabled: true,
                },
                BindingEntry {
                    label: "Second".into(),
                    kind: BindingKind::Execute,
                    action: "stopwatch:show:2".into(),
                    args: None,
                    enabled: true,
                },
            ],
        }],
    };
    service.update_db(Some(Arc::new(Mutex::new(db))));

    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.threshold_px = 1.0;
    config.deadzone_px = 0.1;
    config.trail_interval_ms = 1;
    config.recognition_interval_ms = 1;
    service.update_config(config);

    let reads_before_down = cursor_provider.read_count();
    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    assert!(
        cursor_provider.wait_for_read_after(reads_before_down, Duration::from_secs(2)),
        "worker did not capture the gesture start position"
    );
    cursor_provider.set_position((50.0, 0.0));

    // Wait for recognition to publish the exact gesture before selecting a
    // binding. Fixed sleeps race the worker when the full suite is under load.
    wait_for_hint_matching(&hint_state, Duration::from_secs(2), |hint| {
        hint.lines()
            .next()
            .is_some_and(|first_line| first_line.contains("First"))
    })
    .expect("initial recognized hint text");

    assert!(handle.emit(HookEvent::SelectBinding(1)));

    let last = wait_for_hint_matching(&hint_state, Duration::from_secs(2), |hint| {
        hint.lines()
            .next()
            .is_some_and(|first_line| first_line.contains("Second"))
    })
    .expect("selected hint text");
    let first_line = last.lines().next().expect("first line");
    assert!(first_line.contains("Second"));

    service.stop();
}

#[test]
fn passive_tooltip_gesture_backends_stay_on_the_actual_worker_thread() {
    use std::{
        path::PathBuf,
        rc::Rc,
        sync::mpsc,
        thread::{self, ThreadId},
    };
    let _lock = TEST_MUTEX.lock().unwrap();
    struct RestoreDirectory(PathBuf);
    impl Drop for RestoreDirectory {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }
    let restore = RestoreDirectory(std::env::current_dir().unwrap());
    let directory = tempdir().unwrap();
    std::env::set_current_dir(directory.path()).unwrap();
    type Events = mpsc::Sender<(&'static str, ThreadId)>;
    struct BoundBackend {
        owner: ThreadId,
        events: Events,
        _not_send: Rc<()>,
    }
    impl BoundBackend {
        fn record(&self, event: &'static str) {
            assert_eq!(self.owner, thread::current().id());
            let _ = self.events.send((event, self.owner));
        }
    }
    impl Drop for BoundBackend {
        fn drop(&mut self) {
            self.record("drop");
        }
    }
    impl OverlayBackend for BoundBackend {
        fn draw_trail_segment(&mut self, _: (f32, f32), _: (f32, f32), _: [u8; 4], _: f32) {
            self.record("use");
        }
        fn clear_trail(&mut self) {
            self.record("use");
        }
        fn show_hint(&mut self, _: &str, _: (f32, f32)) {
            self.record("use");
        }
        fn hide_hint(&mut self) {
            self.record("use");
        }
    }
    struct BoundFactory(Events);
    impl BoundFactory {
        fn create(&self) -> Box<dyn OverlayBackend> {
            let owner = thread::current().id();
            self.0.send(("create", owner)).unwrap();
            Box::new(BoundBackend {
                owner,
                events: self.0.clone(),
                _not_send: Rc::new(()),
            })
        }
    }
    impl OverlayFactory for BoundFactory {
        fn trail_backend(&self) -> Box<dyn OverlayBackend> {
            self.create()
        }
        fn hint_backend(&self) -> Box<dyn OverlayBackend> {
            self.create()
        }
    }
    let (send, receive) = mpsc::channel();
    let (backend, handle) = MockHookBackend::new();
    let mut service = MouseGestureService::new_with_backend_and_overlays(
        Box::new(backend),
        Arc::new(BoundFactory(send)),
        Arc::new(TestRightClickBackend::default()),
        Arc::new(TestCursorProvider::new((0.0, 0.0))),
    );
    let mut config = MouseGestureConfig::default();
    config.enabled = true;
    config.cancel_behavior = CancelBehavior::DoNothing;
    service.update_config(config);
    let timeout = Duration::from_secs(2);
    let first = receive.recv_timeout(timeout).unwrap();
    let second = receive.recv_timeout(timeout).unwrap();
    assert_eq!((first.0, second.0), ("create", "create"));
    assert_eq!(first.1, second.1);
    assert_ne!(first.1, thread::current().id());
    assert!(handle.emit(HookEvent::RButtonDown(None, None, None, None)));
    assert_eq!(receive.recv_timeout(timeout).unwrap(), ("use", first.1));
    assert!(handle.emit(HookEvent::Cancel));
    service.stop();
    let events: Vec<_> = receive.try_iter().collect();
    assert!(events.iter().all(|(_, owner)| *owner == first.1));
    assert_eq!(
        events.iter().filter(|(event, _)| *event == "drop").count(),
        2
    );
    assert!(!directory.path().join("mouse_gestures.json").exists());
    drop(service);
    drop(restore);
}
