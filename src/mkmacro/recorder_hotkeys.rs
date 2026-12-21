//! One global polling worker for all recorder controls.
use super::{
    MkHotkey, MkKey, MkMacroDocument, MkMacroStore,
    hotkeys::{KeyStateBackend, MacroHotkeyAction, MacroHotkeyReceipt, MacroHotkeyRoute,
        MacroRouteState, canonical_hotkey, compile_hotkey, next_route_generation},
};
use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecorderControlAction {
    Toggle,
    PauseResume,
    Marker,
}
type Callback<'a> = dyn Fn(RecorderControlAction) + Send + Sync + 'a;
type EdgeCallback<'a> = dyn Fn(RecorderControlAction, &Arc<MkMacroDocument>) + Send + Sync + 'a;
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    modifiers: BTreeSet<String>,
    primary: MkKey,
    triggered: bool,
}
impl Binding {
    fn compile(hotkey: &MkHotkey, backend: &dyn KeyStateBackend) -> Option<Self> {
        let (modifiers, primary) = compile_hotkey(hotkey)?;
        let triggered = chord_down(&primary, &modifiers, backend);
        Some(Self {
            modifiers,
            primary,
            triggered,
        })
    }
}
struct State {
    snapshot: Arc<MkMacroDocument>,
    bindings: [Option<Binding>; 3],
    generation: u64,
}
pub struct RecorderHotkeyService {
    store: Arc<MkMacroStore>,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
    shutdown_receipt: super::checked_shutdown::CheckedShutdown,
}
impl RecorderHotkeyService {
    pub fn new(
        store: Arc<MkMacroStore>,
        backend: Arc<dyn KeyStateBackend>,
        toggle: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self::with_controls(
            store,
            backend,
            Arc::new(move |action| {
                if action == RecorderControlAction::Toggle {
                    toggle()
                }
            }),
        )
    }
    pub fn with_controls(
        store: Arc<MkMacroStore>,
        backend: Arc<dyn KeyStateBackend>,
        callback: Arc<Callback<'static>>,
    ) -> Self {
        Self::with_edges(store, backend, Arc::new(move |action, _| callback(action)))
    }

    /// A frontend with its own recorder must be able to reject a queued edge
    /// after settings change. Carry the exact document used by the poller.
    pub fn system_with_edges(store: Arc<MkMacroStore>, callback: Arc<EdgeCallback<'static>>) -> Self {
        Self::with_edges(store, Arc::new(super::hotkeys::SystemKeyStateBackend), callback)
    }

    fn with_edges(
        store: Arc<MkMacroStore>,
        backend: Arc<dyn KeyStateBackend>,
        callback: Arc<EdgeCallback<'static>>,
    ) -> Self {
        let snapshot = store.snapshot();
        let bindings = compile_bindings(&snapshot, backend.as_ref());
        let state = Arc::new(Mutex::new(State { snapshot, bindings, generation: next_route_generation() }));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker_store = store.clone();
        let worker_state = state.clone();
        let worker = thread::Builder::new()
            .name("mkmacro-recorder-hotkeys".into())
            .spawn(move || {
                while !worker_stop.load(Ordering::SeqCst) {
                    if tick(&worker_store, &worker_state, backend.as_ref(), callback.as_ref()) {
                        super::runtime::notify_shared_hotkey_routes_changed();
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            })
            .expect("spawn recorder hotkey service");
        Self {
            store,
            state,
            stop,
            worker: Mutex::new(Some(worker)),
            shutdown_receipt: super::checked_shutdown::CheckedShutdown::default(),
        }
    }
    pub fn system(store: Arc<MkMacroStore>) -> Self {
        Self::with_controls(
            store,
            Arc::new(super::hotkeys::SystemKeyStateBackend),
            Arc::new(super::runtime::recorder_control),
        )
    }
    pub fn route_receipt(&self) -> Result<MacroHotkeyReceipt, String> {
        let document = self.store.snapshot();
        let state = self.state.lock().map_err(|_| "recorder hotkey state is poisoned".to_owned())?;
        let current = Arc::ptr_eq(&document, &state.snapshot);
        let stopped = self.stop.load(Ordering::SeqCst);
        let routes = [
            (RecorderControlAction::Toggle, Some(&document.settings.record_toggle_hotkey)),
            (RecorderControlAction::PauseResume, document.settings.recorder.pause_resume_hotkey.as_ref()),
            (RecorderControlAction::Marker, document.settings.recorder.marker_hotkey.as_ref()),
        ].into_iter().enumerate().map(|(index, (action, hotkey))| {
            let status = if stopped {
                MacroRouteState::Unavailable
            } else if hotkey.is_none() {
                MacroRouteState::Disabled
            } else if hotkey.and_then(compile_hotkey).is_none() {
                MacroRouteState::InvalidChord
            } else if !current {
                MacroRouteState::Pending
            } else if state.bindings[index].is_some() {
                MacroRouteState::Active
            } else {
                MacroRouteState::OmittedByAmbiguity
            };
            MacroHotkeyRoute {
                action: MacroHotkeyAction::Recorder(action),
                chord: hotkey.map(canonical_hotkey),
                state: status,
            }
        }).collect::<Vec<_>>();
        Ok(MacroHotkeyReceipt { document, generation: state.generation, routes: routes.into() })
    }
    pub fn shutdown(&self) {
        if let Err(error) = self.shutdown_checked() {
            tracing::error!(%error, "MkMacro recorder hotkey poller did not shut down cleanly");
        }
    }
    pub fn shutdown_checked(&self) -> Result<(), String> {
        self.shutdown_receipt.run(
            "MkMacro recorder hotkey poller shutdown panicked",
            || {
                self.stop.store(true, Ordering::SeqCst);
                let worker = self
                    .worker
                    .lock()
                    .map_err(|_| "MkMacro recorder hotkey worker handle is unavailable".to_owned())?
                    .take();
                if let Some(worker) = worker
                    && worker.join().is_err()
                {
                    return Err(
                        "MkMacro recorder hotkey poller panicked during shutdown".to_owned(),
                    );
                }
                super::runtime::notify_shared_hotkey_routes_changed();
                Ok(())
            },
        )
    }
}
impl Drop for RecorderHotkeyService {
    fn drop(&mut self) {
        self.shutdown();
    }
}
fn compile_bindings(doc: &MkMacroDocument, backend: &dyn KeyStateBackend) -> [Option<Binding>; 3] {
    let toggle_name = super::hotkeys::canonical_hotkey(&doc.settings.record_toggle_hotkey);
    let pause_name = doc
        .settings
        .recorder
        .pause_resume_hotkey
        .as_ref()
        .map(super::hotkeys::canonical_hotkey);
    let marker_name = doc
        .settings
        .recorder
        .marker_hotkey
        .as_ref()
        .map(super::hotkeys::canonical_hotkey);
    let pause_conflict = pause_name.as_ref().is_some_and(|name| *name == toggle_name);
    let marker_conflict = marker_name.as_ref().is_some_and(|name| {
        *name == toggle_name || pause_name.as_ref().is_some_and(|pause| pause == name)
    });
    [
        Binding::compile(&doc.settings.record_toggle_hotkey, backend),
        (!pause_conflict)
            .then_some(doc.settings.recorder.pause_resume_hotkey.as_ref())
            .flatten()
            .and_then(|h| Binding::compile(h, backend)),
        (!marker_conflict)
            .then_some(doc.settings.recorder.marker_hotkey.as_ref())
            .flatten()
            .and_then(|h| Binding::compile(h, backend)),
    ]
}
fn tick(
    store: &MkMacroStore,
    state: &Mutex<State>,
    backend: &dyn KeyStateBackend,
    callback: &EdgeCallback<'_>,
) -> bool {
    let snapshot = store.snapshot();
    let mut fired = Vec::new();
    let mut refreshed = false;
    {
        let mut s = state.lock().unwrap();
        if !Arc::ptr_eq(&snapshot, &s.snapshot) {
            let next = compile_bindings(&snapshot, backend);
            for (index, new) in next.into_iter().enumerate() {
                let changed = s.bindings[index]
                    .as_ref()
                    .map(|b| (&b.modifiers, &b.primary))
                    != new.as_ref().map(|b| (&b.modifiers, &b.primary));
                if changed {
                    s.bindings[index] = new;
                }
            }
            s.snapshot = snapshot.clone();
            s.generation = next_route_generation();
            refreshed = true;
        }
        for (index, binding) in s.bindings.iter_mut().enumerate() {
            if let Some(binding) = binding {
                let down = chord_down(&binding.primary, &binding.modifiers, backend);
                if down && !binding.triggered {
                    fired.push(match index {
                        0 => RecorderControlAction::Toggle,
                        1 => RecorderControlAction::PauseResume,
                        _ => RecorderControlAction::Marker,
                    });
                }
                binding.triggered = down;
            }
        }
    }
    for action in fired {
        callback(action, &snapshot)
    }
    refreshed
}
fn chord_down(
    primary: &MkKey,
    modifiers: &BTreeSet<String>,
    backend: &dyn KeyStateBackend,
) -> bool {
    backend.is_down(primary)
        && (!modifiers.contains("CONTROL") || backend.is_down(&MkKey::Control))
        && (!modifiers.contains("SHIFT") || backend.is_down(&MkKey::Shift))
        && (!modifiers.contains("ALT") || backend.is_down(&MkKey::Alt))
        && (!modifiers.contains("META") || backend.is_down(&MkKey::Meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::RwLock;
    struct Fake(RwLock<Vec<MkKey>>);
    impl KeyStateBackend for Fake {
        fn is_down(&self, key: &MkKey) -> bool {
            self.0.read().unwrap().contains(key)
        }
    }
    #[test]
    fn controls_have_independent_rising_edges() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let mut doc = (*store.snapshot()).clone();
        doc.settings.recorder.pause_resume_hotkey = Some(MkHotkey {
            key: MkKey::Function(8),
            modifiers: vec![],
        });
        store.save(doc).unwrap();
        let fake = Fake(RwLock::new(vec![]));
        let snapshot = store.snapshot();
        let state = Mutex::new(State {
            bindings: compile_bindings(&snapshot, &fake),
            snapshot,
            generation: next_route_generation(),
        });
        let seen = Mutex::new(Vec::new());
        fake.0.write().unwrap().push(MkKey::Function(9));
        tick(&store, &state, &fake, &|a, snapshot| {
            assert!(Arc::ptr_eq(snapshot, &store.snapshot()));
            seen.lock().unwrap().push(a)
        });
        fake.0.write().unwrap().push(MkKey::Function(8));
        tick(&store, &state, &fake, &|a, _| seen.lock().unwrap().push(a));
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                RecorderControlAction::Toggle,
                RecorderControlAction::PauseResume
            ]
        );
    }

    #[test]
    fn recorder_shortcut_shutdown_joins_the_poller_and_retains_its_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let service = RecorderHotkeyService::with_edges(
            Arc::new(store),
            Arc::new(Fake(RwLock::new(vec![]))),
            Arc::new(|_, _| panic!("no key is down")),
        );
        service.shutdown_checked().unwrap();
        assert!(service.worker.lock().unwrap().is_none());
        service.shutdown_checked().unwrap();
    }

    #[test]
    fn recorder_receipt_reports_only_compiled_controls_and_retires() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let mut document = (*store.snapshot()).clone();
        document.settings.recorder.pause_resume_hotkey = Some(document.settings.record_toggle_hotkey.clone());
        document.settings.recorder.marker_hotkey = Some(MkHotkey { key: MkKey::Function(8), modifiers: vec![] });
        store.save(document).unwrap();
        let store = Arc::new(store);
        let service = RecorderHotkeyService::with_edges(
            store.clone(), Arc::new(Fake(RwLock::new(vec![]))), Arc::new(|_, _| {}),
        );
        let receipt = service.route_receipt().unwrap();
        assert!(Arc::ptr_eq(&receipt.document, &store.snapshot()));
        assert_eq!(receipt.routes[0].state, MacroRouteState::Active);
        assert_eq!(receipt.routes[1].state, MacroRouteState::OmittedByAmbiguity);
        assert_eq!(receipt.routes[2].state, MacroRouteState::Active);
        service.shutdown_checked().unwrap();
        assert!(service.route_receipt().unwrap().routes.iter().all(|route| route.state == MacroRouteState::Unavailable));
    }

    #[test]
    fn duplicate_recorder_controls_are_not_armed_twice() {
        let mut doc = MkMacroDocument::default();
        doc.settings.recorder.pause_resume_hotkey = Some(doc.settings.record_toggle_hotkey.clone());
        doc.settings.recorder.marker_hotkey = Some(doc.settings.record_toggle_hotkey.clone());
        let fake = Fake(RwLock::new(vec![MkKey::Function(9)]));
        let bindings = compile_bindings(&doc, &fake);
        assert!(bindings[0].is_some());
        assert!(bindings[1].is_none());
        assert!(bindings[2].is_none());
        assert!(
            crate::mkmacro::validate_document(&doc, None)
                .iter()
                .any(|diagnostic| diagnostic.code == "duplicate_recorder_control_hotkey")
        );
    }

    #[test]
    fn refreshed_binding_held_during_configuration_waits_for_a_new_rising_edge() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let fake = Fake(RwLock::new(vec![]));
        let snapshot = store.snapshot();
        let state = Mutex::new(State {
            bindings: compile_bindings(&snapshot, &fake),
            snapshot,
            generation: next_route_generation(),
        });
        let seen = Mutex::new(Vec::new());

        fake.0.write().unwrap().push(MkKey::Function(10));
        let mut doc = (*store.snapshot()).clone();
        doc.settings.record_toggle_hotkey = MkHotkey {
            key: MkKey::Function(10),
            modifiers: vec![],
        };
        store.save(doc).unwrap();
        tick(&store, &state, &fake, &|action, _| {
            seen.lock().unwrap().push(action)
        });
        assert!(seen.lock().unwrap().is_empty());

        fake.0.write().unwrap().clear();
        tick(&store, &state, &fake, &|action, _| {
            seen.lock().unwrap().push(action)
        });
        fake.0.write().unwrap().push(MkKey::Function(10));
        tick(&store, &state, &fake, &|action, _| {
            seen.lock().unwrap().push(action)
        });
        tick(&store, &state, &fake, &|action, _| {
            seen.lock().unwrap().push(action)
        });
        assert_eq!(*seen.lock().unwrap(), vec![RecorderControlAction::Toggle]);
    }
}
