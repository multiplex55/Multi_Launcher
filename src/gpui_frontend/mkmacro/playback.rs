use super::*;
use multi_launcher::mkmacro::{
    executor::Backends,
    runtime::{ExplicitDelayRun, MacroRuntime, PreparedDelayRun, RuntimeSnapshot, RuntimeState},
};

pub(in crate::gpui_frontend) type Lifetime = Arc<std::sync::OnceLock<Arc<MacroRuntime>>>;

pub(in crate::gpui_frontend) fn shutdown(lifetime: &Lifetime) -> Result<(), String> {
    lifetime
        .get()
        .map_or(Ok(()), |runtime| runtime.shutdown_checked())
}

pub(in crate::gpui_frontend) struct Owner {
    pub(in crate::gpui_frontend) lifetime: Lifetime,
    active: Option<ExplicitDelayRun>,
    status: Option<String>,
}

impl Owner {
    pub(in crate::gpui_frontend) fn new(lifetime: Lifetime) -> Self {
        Self {
            lifetime,
            active: None,
            status: None,
        }
    }

    pub(super) fn active_id(&self) -> Option<u64> {
        self.active.as_ref().map(ExplicitDelayRun::id)
    }

    pub(super) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }
    pub(super) fn snapshot(&self) -> Option<Arc<RuntimeSnapshot>> {
        self.lifetime.get().map(|runtime| runtime.snapshot())
    }

    fn start(&mut self, id: PreparedDelayRun) -> anyhow::Result<u64> {
        anyhow::ensure!(self.active.is_none(), "A macro is already running.");
        let runtime = self
            .lifetime
            .get()
            .ok_or_else(|| anyhow::anyhow!("The macro runtime is unavailable."))?;
        let admitted = runtime.start_explicit_delay(id)?;
        let id = admitted.id();
        self.active = Some(admitted);
        self.status = Some("Macro running.".into());
        Ok(id)
    }

    fn stop(&mut self, id: u64) {
        if self
            .active
            .as_ref()
            .is_some_and(|run| run.id() == id && run.stop())
        {
            self.status = Some("Stopping macro…".into());
        }
    }

    fn poll(&mut self, id: u64) -> bool {
        let Some(run) = self.active.as_ref().filter(|run| run.id() == id) else {
            return false;
        };
        self.status = Some(match run.poll() {
            Ok(None) => {
                if let Some(snapshot) = self.snapshot().filter(|snapshot| {
                    snapshot.run_id == id && snapshot.state == RuntimeState::Running
                }) && let Some(name) = snapshot.root_macro_name.as_deref()
                {
                    let step = snapshot
                        .completed_steps
                        .saturating_add(1)
                        .min(snapshot.total_steps);
                    self.status = Some(format!(
                        "Running: {name} — step {step}/{}",
                        snapshot.total_steps
                    ));
                }
                return true;
            }
            Ok(Some(RuntimeState::Completed)) => "Macro completed.".into(),
            Ok(Some(RuntimeState::Stopped)) => "Macro stopped.".into(),
            Ok(Some(_)) => self
                .snapshot()
                .filter(|snapshot| snapshot.run_id == id)
                .and_then(|snapshot| snapshot.latest_failure.as_ref().map(ToString::to_string))
                .unwrap_or_else(|| "Macro failed.".into()),
            Err(_) => "Macro completion could not be confirmed.".into(),
        });
        self.active = None;
        false
    }
}

impl Manager {
    pub(super) fn active_run(&self, cx: &App) -> Option<u64> {
        self.root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.active_id())
    }

    pub(super) fn stop_button(&self, active: Option<u64>, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let enabled = active.is_some() && !self.busy() && !self.fenced();
        Button::new("mkmacro-stop")
            .label("Stop")
            .track_focus(&self.stop_focus)
            .tab_stop(enabled)
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if let Some(id) = active
                    && view.live(&mount, window)
                    && !view.busy()
                    && view.active_run(cx) == Some(id)
                {
                    view.stop_run(id, cx);
                }
            }))
    }

    pub(super) fn stop_run(&mut self, id: u64, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            root.mkmacro_playback.stop(id);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn start_run(&mut self, cx: &mut Context<Self>) {
        if !self.authoring_unblocked()
            || !self.rows_valid(cx)
            || self.selected().is_none_or(|item| !item.enabled)
        {
            return;
        }
        let (Some(id), Some(store), Some(root)) =
            (self.selected, self.store.clone(), self.root.upgrade())
        else {
            return;
        };
        if root.read(cx).mkmacro_playback.active_id().is_some() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let dirty = self.dirty();
        let Some(baseline) = self.baseline.take() else {
            return;
        };
        let draft = self.draft.clone();
        let lifetime = root.read(cx).mkmacro_playback.lifetime.clone();
        let root = root.downgrade();
        let mount = self.mount.clone();
        let operation = Arc::new(());
        self.refresh_epoch = Arc::new(());
        self.status = None;
        self.pending = Some(operation.clone());
        cx.spawn(async move |view, cx| {
            let (baseline, saved, prepared) = cx.background_executor().spawn(async move {
                let mut baseline = baseline;
                let mut saved = false;
                let result = (|| -> anyhow::Result<PreparedDelayRun> {
                    if dirty {
                        PreparedDelayRun::check_draft(&draft, id)?;
                        baseline = store.save_authoring(&baseline, draft)?;
                        saved = true;
                    } else {
                        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)?, "The saved macro document changed before Run. Review it and try again.");
                    }
                    let prepared = PreparedDelayRun::compile(&baseline, id)?;
                    // This slice uses the shared runtime clock and control with
                    // no native input, window, clipboard, or prompt backends.
                    lifetime.get_or_init(|| Arc::new(MacroRuntime::new(store.clone(), Backends::unsupported())));
                    Ok(prepared)
                })();
                (baseline, saved, result)
            }).await;
            let ready = view.update(cx, |view, cx| {
                if !view.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &operation)) { return None; }
                view.pending = None;
                if saved {
                    view.draft = baseline.document().as_ref().clone();
                    view.observed = Some(baseline.document().clone());
                }
                view.baseline = Some(baseline);
                let current = view.open && view.mount.matches(&mount) && mount.is_current()
                    && view.authoring_unblocked() && view.selected == Some(id)
                    && view.selected().is_some_and(|item| item.enabled);
                let result = match prepared {
                    Ok(prepared) if current => Some(prepared),
                    Ok(_) => None,
                    Err(error) => { view.status = Some(error.to_string()); None }
                };
                cx.notify();
                result
            }).ok().flatten();
            if let Some(ready) = ready {
                let admitted = root.update(cx, |root, cx| {
                    let entity_current = view.upgrade().is_some_and(|view| root.mkmacro.as_ref().is_some_and(|current| current.entity_id() == view.entity_id()));
                    anyhow::ensure!(entity_current && mount.is_current() && !root.restart_admission.is_fenced(), "The macro editor changed before Run.");
                    let run = root.mkmacro_playback.start(ready)?;
                    root.poll_mkmacro_run(run, cx);
                    Ok::<_, anyhow::Error>(())
                });
                if let Ok(Err(error)) = admitted {
                    let _ = view.update(cx, |view, cx| { view.status = Some(error.to_string()); cx.notify(); });
                } else { let _ = view.update(cx, |_, cx| cx.notify()); }
            }
            drop(permit);
        }).detach();
        cx.notify();
    }
}

impl RootWindow {
    fn poll_mkmacro_run(&mut self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |root, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let alive = root
                    .update(cx, |root, cx| {
                        let current = root.mkmacro_playback.active_id() == Some(id);
                        let prior = root.mkmacro_playback.status.clone();
                        let alive = root.mkmacro_playback.poll(id);
                        if current && (!alive || root.mkmacro_playback.status != prior) {
                            if let Some(view) = &root.mkmacro {
                                view.update(cx, |_, cx| cx.notify());
                            }
                            cx.notify();
                        }
                        alive
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
        })
        .detach();
    }
}
