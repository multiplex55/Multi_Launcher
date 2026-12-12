use super::*;
use multi_launcher::gui::mkmacro_dialog::recorder_controller::{
    RecordingControlState, decide_recording_controls,
};

mod annotation;
use multi_launcher::mkmacro::{
    NormalizationConfig, PlaybackRecorderPair, RecorderRuntimeState, RecordingTarget, RuntimeState,
};
use multi_launcher::mkmacro::recorder_runtime::RecorderSnapshot;
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
pub(super) struct State {
    active: Option<ActiveRecording>,
    annotation: Option<annotation::Session>,
    polling: bool,
    transition: Option<PendingTransition>,
    stop_request: Option<Arc<()>>,
    last_snapshot: Option<(Arc<PlaybackRecorderPair>, Arc<RecorderSnapshot>)>,
}

struct PendingTransition {
    token: Arc<()>,
    kind: TransitionKind,
}

#[derive(Clone, Copy)]
enum TransitionKind {
    Starting,
    Pausing,
    Resuming,
    Marking,
    OpeningAnnotation,
    FinishingAnnotation,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.transition.is_some() || self.stop_request.is_some()
    }
}

#[derive(Clone)]
struct ActiveRecording {
    pair: Arc<PlaybackRecorderPair>,
    target: Option<RecordingTarget>,
    recording_id: u64,
    pause_id: Option<u64>,
}

#[derive(Clone)]
struct StartReceipt {
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    field_host: WindowId,
    store: Arc<MkMacroStore>,
    selected: u64,
    draft_revision: Arc<()>,
    selection_epoch: Arc<()>,
    target: RecordingTarget,
}

fn availability(
    playback: RuntimeState,
    recorder: RecorderRuntimeState,
    has_target: bool,
    has_review: bool,
    modal_open: bool,
    stop_pending: bool,
    has_recording_id: bool,
) -> RecordingControlState {
    let mut controls = decide_recording_controls(
        playback,
        recorder,
        has_target,
        has_review,
        modal_open,
    );
    controls.record &= !stop_pending;
    controls.stop &= has_recording_id && !stop_pending;
    controls
}

fn recorder_pair(manager: &Manager) -> Option<Arc<PlaybackRecorderPair>> {
    manager
        .recording_controls
        .active
        .as_ref()
        .map(|active| active.pair.clone())
        .or_else(|| {
            manager.store.as_ref().map(|store| {
                playback::runtime_for_store(&manager.playback_lifetime, store.clone())
            })
        })
}

fn current_target(manager: &Manager) -> Option<RecordingTarget> {
    let macro_id = manager.selected?;
    let anchor = manager.step_selection.primary.filter(|step_id| {
        manager
            .selected()
            .is_some_and(|item| item.steps.iter().any(|step| step.id == *step_id))
    });
    manager.draft.recording_target(macro_id, anchor)
}

fn modal_open(manager: &Manager, cx: &App) -> bool {
    manager.recording_controls.annotation.is_some()
        || manager.action_editor.is_some()
        || manager.close_prompt
        || manager.authoring_confirmation.is_some()
        || manager.folder_operation.is_some()
        || manager.child_blocks_manager(cx)
        || manager.preserves_numeric_text(cx)
        || manager.pending_playback_value(cx)
}

fn review_pending(manager: &Manager) -> bool {
    manager.has_recording_review()
        || !matches!(multi_launcher::mkmacro::runtime::recording_review_pending(), Ok(false))
}

fn stop_waits_for_control_ack(state: &State) -> bool {
    state.transition.as_ref().is_some_and(|transition| {
        !matches!(transition.kind, TransitionKind::Starting)
    })
}

fn state_snapshot(
    manager: &Manager,
) -> (
    Option<Arc<PlaybackRecorderPair>>,
    Option<Arc<RecorderSnapshot>>,
    bool,
) {
    let pair = recorder_pair(manager);
    let current = pair
        .as_ref()
        .and_then(|pair| pair.recorder().try_snapshot());
    let snapshot = current.clone().or_else(|| {
        pair.as_ref().and_then(|pair| {
            manager
                .recording_controls
                .last_snapshot
                .as_ref()
                .filter(|(owner, snapshot)| {
                    Arc::ptr_eq(owner, pair)
                        && manager
                            .recording_controls
                            .active
                            .as_ref()
                            .is_none_or(|active| {
                                Arc::ptr_eq(&active.pair, pair)
                                    && snapshot.recording_id == Some(active.recording_id)
                            })
                })
                .map(|(_, snapshot)| snapshot.clone())
        })
    });
    (pair, snapshot, current.is_some())
}

fn interaction_current(
    manager: &Manager,
    mount: &utility_mount::MountReceipt,
    host: AnyWindowHandle,
    field_host: WindowId,
    window: &Window,
) -> bool {
    manager.live(mount, window)
        && manager.host == host
        && manager.field_host == field_host
        && window.window_handle() == host
        && window.window_handle().window_id() == field_host
}

impl State {
    pub(super) fn toolbar(
        &self,
        manager: &Manager,
        cx: &mut Context<Manager>,
    ) -> (AnyElement, Option<AnyElement>) {
        let target = current_target(manager);
        let store = manager.store.clone();
        let (pair, snapshot, snapshot_current) = state_snapshot(manager);
        let stop_pending = self.stop_request.is_some()
            || (!stop_waits_for_control_ack(self)
                && multi_launcher::mkmacro::runtime::record_stop_pending());
        let active = self.active.as_ref().filter(|active| {
            pair.as_ref().is_some_and(|pair| Arc::ptr_eq(&active.pair, pair))
        });
        let recorder_state = if stop_pending {
            RecorderRuntimeState::Stopping
        } else if snapshot_current {
            snapshot
                .as_ref()
                .map_or(RecorderRuntimeState::Idle, |snapshot| snapshot.state)
        } else if let Some(active) = active {
            if active.pause_id.is_some() {
                RecorderRuntimeState::Paused
            } else {
                RecorderRuntimeState::Recording
            }
        } else {
            snapshot
                .as_ref()
                .map_or(RecorderRuntimeState::Idle, |snapshot| snapshot.state)
        };
        let playback_state = pair
            .as_ref()
            .map_or(RuntimeState::Idle, |pair| pair.playback().snapshot().state);
        let has_recording_id = active.is_some();
        let availability = availability(
            playback_state,
            recorder_state,
            target.is_some()
                && store.is_some()
                && manager.baseline.is_some()
                && active.is_none()
                && snapshot_current,
            review_pending(manager),
            modal_open(manager, cx),
            stop_pending,
            has_recording_id,
        );
        let mount = manager.mount.clone();
        let host = manager.host;
        let field_host = manager.field_host;

        let metrics = appearance::current(cx).metrics;
        let button = |id: &'static str, label: &'static str| {
            Button::new(id)
                .label(label)
                .small()
                .h(px(28.))
                .tab_stop(true)
        };
        let mut record = button("mkmacro-record", "Record").disabled(!availability.record
            || manager.busy()
            || manager.fenced());
        if let (Some(target), Some(store)) = (target, store) {
            let receipt = StartReceipt {
                mount: mount.clone(),
                host,
                field_host,
                store,
                selected: target.macro_id,
                draft_revision: manager.draft.revision().clone(),
                selection_epoch: manager.step_selection_epoch.clone(),
                target,
            };
            record = record.on_click(cx.listener(move |view, _, window, cx| {
                view.start_recording(receipt.clone(), window, cx);
            }));
        }
        let status = multi_launcher::mkmacro::runtime::recording_status();
        if recorder_state == RecorderRuntimeState::Idle && self.transition.is_none() && status.is_none() {
            return (record.into_any_element(), None);
        }
        let mut controls = div()
            .id("mkmacro-recording-controls")
            .role(Role::Group)
            .aria_label("Macro recording controls")
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(metrics.item_spacing_x))
            .text_size(px(metrics.body_text_size));

        if recorder_state != RecorderRuntimeState::Idle || self.transition.is_some() {
            let state_label = match self.transition.as_ref().map(|pending| pending.kind) {
                Some(TransitionKind::Starting) => "Starting recording…",
                Some(TransitionKind::Pausing | TransitionKind::OpeningAnnotation) => "Pausing recording…",
                Some(TransitionKind::Resuming) => "Resuming recording…",
                _ if recorder_state == RecorderRuntimeState::Stopping => "Stopping",
                _ if recorder_state == RecorderRuntimeState::Paused => "Paused",
                _ => "Recording",
            };
            let label = snapshot.as_ref().map_or_else(|| state_label.to_owned(), |snapshot| {
                let elapsed = snapshot.elapsed.as_secs();
                format!(
                    "{state_label}: {:02}:{:02} — {} raw events — ~{} actions",
                    elapsed / 60,
                    elapsed % 60,
                    snapshot.raw_event_count,
                    snapshot.estimated_action_count,
                )
            });
            controls = controls
                .child(div().size(px(7.)).rounded_full().bg(cx.theme().foreground))
                .child(Label::new(label).id("mkmacro-recording-status").text_size(px(metrics.body_text_size)));
            if let Some(snapshot) = snapshot.as_ref().filter(|snapshot| snapshot.dropped_event_count > 0) {
                controls = controls.child(
                    Label::new(format!("{} events dropped", snapshot.dropped_event_count))
                        .id("mkmacro-recording-dropped")
                        .text_color(cx.theme().warning),
                );
            }

            let current_recording = active.and_then(|active| {
                let exact_snapshot = snapshot
                    .as_ref()
                    .filter(|snapshot| snapshot.recording_id == Some(active.recording_id));
                if snapshot_current && exact_snapshot.is_none() {
                    None
                } else {
                    Some((
                        active.recording_id,
                        exact_snapshot
                            .and_then(|snapshot| snapshot.pause_id)
                            .or(active.pause_id),
                    ))
                }
            });
            if let (Some(pair), Some((recording_id, captured_pause))) =
                (pair.clone(), current_recording)
            {
                let blocked = manager.busy() || manager.fenced();
                if recorder_state == RecorderRuntimeState::Recording {
                    let action_pair = pair.clone();
                    let action_mount = mount.clone();
                    controls = controls.child(
                        button("mkmacro-record-pause", "Pause Recording")
                            .disabled(!availability.pause || blocked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.pause_recording(
                                    &action_pair,
                                    recording_id,
                                    &action_mount,
                                    host,
                                    field_host,
                                    window,
                                    cx,
                                );
                            })),
                    );
                }
                let expected_pause = if snapshot_current {
                    snapshot.as_ref().and_then(|snapshot| snapshot.pause_id)
                } else {
                    captured_pause
                };
                if recorder_state == RecorderRuntimeState::Paused
                    && let Some(pause_id) = expected_pause
                {
                    let action_pair = pair.clone();
                    let action_mount = mount.clone();
                    controls = controls.child(
                        button("mkmacro-record-resume", "Resume Recording")
                            .disabled(!availability.resume || blocked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.resume_recording(
                                    &action_pair,
                                    recording_id,
                                    pause_id,
                                    &action_mount,
                                    host,
                                    field_host,
                                    window,
                                    cx,
                                );
                            })),
                    );
                }
                let source = annotation::Source {
                    pair: pair.clone(),
                    recording_id,
                    pause_id: expected_pause,
                    mount: mount.clone(),
                    host,
                    field_host,
                };
                let marker = source.clone();
                let can_reveal = self.annotation.is_some() && availability.stop;
                controls = controls
                    .child(
                        button("mkmacro-record-marker", "Marker")
                            .disabled(!availability.marker || blocked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.request_recording_note(&marker, annotation::Action::Marker, window, cx);
                            })),
                    )
                    .child(
                        button("mkmacro-record-annotate", "Annotate")
                            .disabled((!availability.annotate && !can_reveal) || blocked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.request_recording_note(&source, annotation::Action::Annotate, window, cx);
                            })),
                    );
                if availability.stop {
                    let action_pair = pair;
                    controls = controls.child(
                        button("mkmacro-record-stop", "Stop Recording")
                            .disabled(stop_waits_for_control_ack(self))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.stop_recording_for_review(
                                    &action_pair,
                                    recording_id,
                                    &mount,
                                    host,
                                    field_host,
                                    window,
                                    cx,
                                );
                            })),
                    );
                } else if stop_pending || recorder_state == RecorderRuntimeState::Stopping {
                    controls = controls.child(
                        button("mkmacro-record-stop", "Stop Recording")
                            .disabled(true),
                    );
                }
            }
        }

        if let Some(status) = status {
            controls = controls.child(
                div()
                    .id("mkmacro-recording-error")
                    .role(Role::Alert)
                    .child(Label::new(format!("Recording status: {status}"))),
            );
        }

        (record.into_any_element(), Some(controls.into_any_element()))
    }
}

impl Manager {
    fn start_recording(
        &mut self,
        receipt: StartReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !interaction_current(
            self,
            &receipt.mount,
            receipt.host,
            receipt.field_host,
            window,
        ) || self.selected != Some(receipt.selected)
            || !Arc::ptr_eq(self.draft.revision(), &receipt.draft_revision)
            || !Arc::ptr_eq(&self.step_selection_epoch, &receipt.selection_epoch)
            || self.store.as_ref().is_none_or(|store| !Arc::ptr_eq(store, &receipt.store))
            || current_target(self) != Some(receipt.target)
            || self.draft.recording_target_status(receipt.target).is_err()
            || self.baseline.is_none()
            || self.busy()
            || self.recording_controls.active.is_some()
            || modal_open(self, cx)
            || review_pending(self)
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return;
        }

        let pair = playback::runtime_for_store(&self.playback_lifetime, receipt.store.clone());
        if !Arc::ptr_eq(pair.store(), &receipt.store)
            || matches!(
                pair.playback().snapshot().state,
                RuntimeState::Running | RuntimeState::Paused | RuntimeState::Stopping
            )
            || pair
                .recorder()
                .try_snapshot()
                .is_none_or(|snapshot| snapshot.state != RecorderRuntimeState::Idle)
        {
            self.status = Some("The MkMacro runtime changed before recording started.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.admission.admit() else {
            self.status = Some("The macro editor is closing.".into());
            cx.notify();
            return;
        };
        let operation = Arc::new(());
        self.recording_controls.transition = Some(PendingTransition {
            token: operation.clone(),
            kind: TransitionKind::Starting,
        });
        self.status = Some("Starting recording…".into());
        let config = NormalizationConfig::from(&self.draft.settings.recorder);
        let worker_pair = pair.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_pair.start_recording_target(receipt.target, config, Vec::new())
        });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = worker.await;
            let fallback_recording_id = result.as_ref().ok().copied();
            let updated = owner.update(cx, |view, cx| {
                let owns_operation = view
                    .recording_controls
                    .transition
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.token, &operation));
                if owns_operation {
                    view.recording_controls.transition = None;
                }
                if view.open && owns_operation {
                    match result {
                        Ok(recording_id) => {
                            view.recording_controls.active = Some(ActiveRecording {
                                pair: pair.clone(),
                                target: Some(receipt.target),
                                recording_id,
                                pause_id: None,
                            });
                            view.status = None;
                            view.start_recording_poll(pair.clone(), cx);
                        }
                        Err(error) => {
                            view.status = Some(format!("Command failed: {error}"));
                        }
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if !matches!(updated, Ok(true))
                && let Some(recording_id) = fallback_recording_id
            {
                let fallback_pair = pair.clone();
                let fallback = cx.background_executor().spawn(async move {
                    fallback_pair.request_record_stop_for_review_for(recording_id, Vec::new())
                });
                let _ = fallback.await;
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn pause_recording(
        &mut self,
        pair: &Arc<PlaybackRecorderPair>,
        recording_id: u64,
        mount: &utility_mount::MountReceipt,
        host: AnyWindowHandle,
        field_host: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !interaction_current(self, mount, host, field_host, window)
            || modal_open(self, cx)
            || !pair_is_current(self, pair)
            || self.busy()
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return;
        }
        let Some((state, _)) = recording_state(self, pair, recording_id) else {
            return;
        };
        if state != RecorderRuntimeState::Recording {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            self.status = Some("The macro editor is closing.".into());
            cx.notify();
            return;
        };
        let operation = Arc::new(());
        self.recording_controls.transition = Some(PendingTransition {
            token: operation.clone(),
            kind: TransitionKind::Pausing,
        });
        self.status = Some("Pausing recording…".into());
        let worker_pair = pair.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_pair.pause_recording_for_review(recording_id, Vec::new())
        });
        let owner = cx.weak_entity();
        let pair = pair.clone();
        let target = self
            .recording_controls
            .active
            .as_ref()
            .filter(|active| Arc::ptr_eq(&active.pair, &pair) && active.recording_id == recording_id)
            .and_then(|active| active.target);
        cx.spawn(async move |_, cx| {
            let result = worker.await;
            let fallback_pause_id = result.as_ref().ok().copied();
            let updated = owner.update(cx, |view, cx| {
                let owns_operation = view
                    .recording_controls
                    .transition
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.token, &operation));
                if owns_operation {
                    view.recording_controls.transition = None;
                }
                if view.open && owns_operation {
                    match result {
                        Ok(pause_id) => {
                            view.remember_recording(&pair, recording_id, Some(pause_id), target);
                            view.status = None;
                            view.start_recording_poll(pair.clone(), cx);
                        }
                        Err(error) => view.status = Some(format!("Command failed: {error}")),
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if !matches!(updated, Ok(true))
                && fallback_pause_id.is_some()
            {
                let fallback_pair = pair.clone();
                let fallback = cx.background_executor().spawn(async move {
                    fallback_pair.request_record_stop_for_review_for(recording_id, Vec::new())
                });
                let _ = fallback.await;
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn resume_recording(
        &mut self,
        pair: &Arc<PlaybackRecorderPair>,
        recording_id: u64,
        pause_id: u64,
        mount: &utility_mount::MountReceipt,
        host: AnyWindowHandle,
        field_host: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !interaction_current(self, mount, host, field_host, window)
            || modal_open(self, cx)
            || !pair_is_current(self, pair)
            || self.busy()
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return;
        }
        let Some((state, current_pause)) = recording_state(self, pair, recording_id) else {
            return;
        };
        if state != RecorderRuntimeState::Paused || current_pause != Some(pause_id) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            self.status = Some("The macro editor is closing.".into());
            cx.notify();
            return;
        };
        let operation = Arc::new(());
        self.recording_controls.transition = Some(PendingTransition {
            token: operation.clone(),
            kind: TransitionKind::Resuming,
        });
        self.status = Some("Resuming recording…".into());
        let worker_pair = pair.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_pair.resume_recording_for_review(recording_id, pause_id, Vec::new())
        });
        let owner = cx.weak_entity();
        let pair = pair.clone();
        let target = self
            .recording_controls
            .active
            .as_ref()
            .filter(|active| Arc::ptr_eq(&active.pair, &pair) && active.recording_id == recording_id)
            .and_then(|active| active.target);
        cx.spawn(async move |_, cx| {
            let result = worker.await;
            let resumed = result.is_ok();
            let updated = owner.update(cx, |view, cx| {
                let owns_operation = view
                    .recording_controls
                    .transition
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.token, &operation));
                if owns_operation {
                    view.recording_controls.transition = None;
                }
                if view.open && owns_operation {
                    match result {
                        Ok(()) => {
                            view.remember_recording(&pair, recording_id, None, target);
                            view.status = None;
                            view.start_recording_poll(pair.clone(), cx);
                        }
                        Err(error) => view.status = Some(format!("Command failed: {error}")),
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if !matches!(updated, Ok(true)) && resumed {
                let fallback_pair = pair.clone();
                let fallback = cx.background_executor().spawn(async move {
                    fallback_pair.request_record_stop_for_review_for(recording_id, Vec::new())
                });
                let _ = fallback.await;
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn stop_recording_for_review(
        &mut self,
        pair: &Arc<PlaybackRecorderPair>,
        recording_id: u64,
        mount: &utility_mount::MountReceipt,
        host: AnyWindowHandle,
        field_host: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !interaction_current(self, mount, host, field_host, window)
            || !pair_is_current(self, pair)
            || stop_waits_for_control_ack(&self.recording_controls)
            || self.recording_controls.stop_request.is_some()
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return;
        }
        let Some((state, pause_id)) = recording_state(self, pair, recording_id) else {
            return;
        };
        if !matches!(state, RecorderRuntimeState::Recording | RecorderRuntimeState::Paused) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            self.status = Some("The macro editor is closing.".into());
            cx.notify();
            return;
        };
        let operation = Arc::new(());
        self.recording_controls.stop_request = Some(operation.clone());
        self.status = Some("Stopping recording for Review…".into());
        let target = self
            .recording_controls
            .active
            .as_ref()
            .filter(|active| Arc::ptr_eq(&active.pair, pair) && active.recording_id == recording_id)
            .and_then(|active| active.target);
        let worker_pair = pair.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_pair.request_record_stop_for_review_for(recording_id, Vec::new())
        });
        let owner = cx.weak_entity();
        let pair = pair.clone();
        cx.spawn(async move |_, cx| {
            let result = worker.await;
            let _ = owner.update(cx, |view, cx| {
                let owns_request = view
                    .recording_controls
                    .stop_request
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &operation));
                if owns_request {
                    view.recording_controls.stop_request = None;
                }
                if view.open && owns_request {
                    match result {
                        Ok(true) => {
                            view.retire_recording_annotation(cx);
                            view.remember_recording(&pair, recording_id, pause_id, target);
                            view.status = None;
                            view.start_recording_poll(pair.clone(), cx);
                        }
                        Ok(false) => {
                            view.status = Some(
                                "The recording changed before Stop was accepted.".into(),
                            );
                        }
                        Err(error) => {
                            view.status = Some(format!("Command failed: {error}"));
                        }
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn remember_recording(
        &mut self,
        pair: &Arc<PlaybackRecorderPair>,
        recording_id: u64,
        pause_id: Option<u64>,
        target: Option<RecordingTarget>,
    ) {
        self.recording_controls.active = Some(ActiveRecording {
            pair: pair.clone(),
            target,
            recording_id,
            pause_id,
        });
    }

    fn start_recording_poll(
        &mut self,
        pair: Arc<PlaybackRecorderPair>,
        cx: &mut Context<Self>,
    ) {
        if self.recording_controls.polling {
            return;
        }
        self.recording_controls.polling = true;
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_polling = owner
                    .update(cx, |view, cx| {
                        let Some(snapshot) = pair.recorder().try_snapshot() else {
                            return true;
                        };
                        view.recording_controls.last_snapshot =
                            Some((pair.clone(), snapshot.clone()));
                        let stop_pending =
                            multi_launcher::mkmacro::runtime::record_stop_pending();
                        let pending_local = view.recording_controls.busy();
                        if view.recording_controls.annotation.as_ref().is_some_and(|editor| {
                            !editor.matches_snapshot(&snapshot)
                        }) {
                            view.retire_recording_annotation(cx);
                        }
                        if snapshot.state == RecorderRuntimeState::Idle
                            && !stop_pending
                            && !pending_local
                        {
                            if view
                                .recording_controls
                                .active
                                .as_ref()
                                .is_some_and(|active| Arc::ptr_eq(&active.pair, &pair))
                            {
                                view.recording_controls.active = None;
                            }
                            view.recording_controls.polling = false;
                            cx.notify();
                            false
                        } else {
                            if view
                                .recording_controls
                                .active
                                .as_ref()
                                .is_some_and(|active| {
                                    Arc::ptr_eq(&active.pair, &pair)
                                        && Some(active.recording_id) != snapshot.recording_id
                                })
                            {
                                view.recording_controls.active = None;
                            }
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }
}

fn recording_state(
    manager: &Manager,
    pair: &Arc<PlaybackRecorderPair>,
    recording_id: u64,
) -> Option<(RecorderRuntimeState, Option<u64>)> {
    if let Some(snapshot) = pair.recorder().try_snapshot() {
        return (snapshot.recording_id == Some(recording_id))
            .then_some((snapshot.state, snapshot.pause_id));
    }
    manager
        .recording_controls
        .active
        .as_ref()
        .filter(|active| {
            Arc::ptr_eq(&active.pair, pair) && active.recording_id == recording_id
        })
        .map(|active| {
            (
                if active.pause_id.is_some() {
                    RecorderRuntimeState::Paused
                } else {
                    RecorderRuntimeState::Recording
                },
                active.pause_id,
            )
        })
}

fn pair_is_current(manager: &Manager, pair: &Arc<PlaybackRecorderPair>) -> bool {
    manager
        .playback_lifetime
        .get()
        .is_some_and(|current| Arc::ptr_eq(current, pair))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn recording_control_availability_keeps_stop_reachable_during_modal_editing() {
        let active = availability(
            RuntimeState::Idle,
            RecorderRuntimeState::Recording,
            false,
            false,
            true,
            false,
            true,
        );
        assert!(!active.record && !active.pause && !active.resume);
        assert!(active.stop);
    }

    #[::core::prelude::v1::test]
    fn recording_notes_require_an_active_nonmodal_recorder() {
        for state in [RecorderRuntimeState::Recording, RecorderRuntimeState::Paused] {
            let controls = availability(RuntimeState::Idle, state, false, false, false, false, true);
            assert!(controls.marker && controls.annotate && controls.stop);
            let modal = availability(RuntimeState::Idle, state, false, false, true, false, true);
            assert!(!modal.marker && !modal.annotate && modal.stop);
        }
        for state in [RecorderRuntimeState::Idle, RecorderRuntimeState::Stopping] {
            let controls = availability(RuntimeState::Idle, state, true, false, false, false, true);
            assert!(!controls.marker && !controls.annotate && !controls.stop);
        }
    }

    #[::core::prelude::v1::test]
    fn recording_control_availability_blocks_new_capture_during_playback_or_review() {
        let playing = availability(
            RuntimeState::Running,
            RecorderRuntimeState::Idle,
            true,
            false,
            false,
            false,
            false,
        );
        let reviewing = availability(
            RuntimeState::Idle,
            RecorderRuntimeState::Idle,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(!playing.record && !reviewing.record);
        assert!(!playing.stop && !reviewing.stop);
    }

    #[::core::prelude::v1::test]
    fn stop_waits_for_pause_or_resume_ack_but_not_start() {
        let mut state = State::default();
        state.transition = Some(PendingTransition {
            token: Arc::new(()),
            kind: TransitionKind::Pausing,
        });
        assert!(stop_waits_for_control_ack(&state));

        state.transition.as_mut().unwrap().kind = TransitionKind::Resuming;
        assert!(stop_waits_for_control_ack(&state));

        state.transition.as_mut().unwrap().kind = TransitionKind::Starting;
        assert!(!stop_waits_for_control_ack(&state));
    }
}
