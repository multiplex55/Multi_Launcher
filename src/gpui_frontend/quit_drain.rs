//! Terminal requests run cleanup before GPUI stops dispatching foreground tasks.
use super::{App, QuitMode, Subscription, gpui};
use std::{cell::Cell, future::Future, pin::Pin, rc::Rc};

type Drain = Pin<Box<dyn Future<Output = ()>>>;
type Prepare = Box<dyn FnOnce(&mut App, Path) -> Drain>;

struct Shutdown {
    prepare: Option<Prepare>,
    driver: Option<gpui::Task<()>>,
    receipt: Receipt,
    interrupted: Vec<gpui::Task<()>>,
}

impl gpui::Global for Shutdown {}

/// The restart ticket outlives App, including when a platform exit interrupts
/// the drain. Only the requested driver's completion admits a successor.
#[derive(Clone, Default)]
pub(super) struct Receipt(Rc<Cell<bool>>);

impl Receipt {
    pub(super) fn ensure_restart_ready(&self) -> Result<(), String> {
        self.0.get().then_some(()).ok_or_else(|| {
            "GPUI shutdown was interrupted before cleanup completed. No egui process was started.".into()
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Path {
    Requested,
    Platform,
}

impl Path {
    pub(super) fn foreground<const N: usize>(
        self,
        app: &mut App,
        tasks: [Option<gpui::Task<()>>; N],
    ) -> [Option<gpui::Task<()>>; N] {
        if self == Self::Requested {
            return tasks;
        }
        // A forced platform exit (e.g. end-session) cannot drive local tasks.
        // Keep their handles alive through the independently runnable cleanup.
        let interrupted = &mut app.global_mut::<Shutdown>().interrupted;
        interrupted.extend(tasks.into_iter().flatten());
        if !interrupted.is_empty() {
            tracing::warn!(
                count = interrupted.len(),
                "Platform exit interrupted foreground shutdown"
            );
        }
        std::array::from_fn(|_| None)
    }
}

pub(super) fn install<F: Future<Output = ()> + 'static>(
    app: &mut App,
    receipt: Receipt,
    prepare: impl FnOnce(&mut App, Path) -> F + 'static,
) -> Subscription {
    // The root's close observer owns last-window retirement, including Alt+F4.
    app.set_quit_mode(QuitMode::Explicit);
    app.set_global(Shutdown {
        prepare: Some(Box::new(move |app, path| Box::pin(prepare(app, path)))),
        driver: None,
        receipt,
        interrupted: Vec::new(),
    });
    app.on_app_quit(|app| {
        let state = app.global_mut::<Shutdown>();
        let fallback = state.prepare.take();
        if fallback.is_none() && !state.receipt.0.get() {
            tracing::warn!("Platform exit interrupted the pending launcher drain");
        }
        let drain = fallback.map(|prepare| prepare(app, Path::Platform));
        async move {
            if let Some(drain) = drain {
                drain.await;
            }
        }
    })
}

/// Only called after close checks or terminal restart admission.
pub(super) fn request(app: &mut App) {
    let Some(prepare) = app.global_mut::<Shutdown>().prepare.take() else {
        return;
    };
    // Finish the originating window update (and its close observers) before
    // retiring the remaining hosts. Taking the callback first fences reentry.
    app.defer(move |app| start(app, prepare));
}

/// Application::run invokes the startup callback outside an App update. A
/// failed first window may leave no later event to flush a deferred callback.
pub(super) fn startup_failed(app: &mut App) {
    if let Some(prepare) = app.global_mut::<Shutdown>().prepare.take() {
        start(app, prepare);
    }
}

fn start(app: &mut App, prepare: Prepare) {
    let drain = prepare(app, Path::Requested);
    for handle in app.windows() {
        let _ = handle.update(app, |_, window, _| window.remove_window());
    }
    let driver = app.spawn(async move |cx| {
        drain.await;
        cx.update(|app| {
            app.global::<Shutdown>().receipt.0.set(true);
            app.quit();
        });
    });
    app.global_mut::<Shutdown>().driver = Some(driver);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpui_frontend::HashWakeSignal;
    use std::sync::Arc;

    #[test]
    fn quit_drain_keeps_dispatching_until_the_entered_driver_completes() {
        let mut app = gpui_test::TestAppContext::single();
        let first = app.add_window(|_, _| gpui::Empty);
        let _second = app.add_window(|_, _| gpui::Empty);
        let entered = Rc::new(Cell::new(false));
        let completed = Rc::new(Cell::new(false));
        let release = Arc::new(HashWakeSignal::default());
        let worker = app.update({
            let entered = entered.clone();
            let release = release.clone();
            move |cx| {
                cx.spawn(async move |_| {
                    entered.set(true);
                    release.wait().await;
                })
            }
        });
        app.run_until_parked();
        assert!(entered.get());
        let pending_restart = Receipt::default();
        let _quit = app.update({
            let receipt = pending_restart.clone();
            let completed = completed.clone();
            move |cx| {
                install(cx, receipt, move |app, path| {
                    let [driver] = path.foreground(app, [Some(worker)]);
                    async move {
                        driver.expect("requested exit must join the driver").await;
                        completed.set(true);
                    }
                })
            }
        });
        // Both the originating close and the second window's retirement ask
        // for shutdown. Neither may bypass the in-flight driver.
        let _closed = app.update(|cx| cx.on_window_closed(|app, _| request(app)));
        first
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        app.update(|cx| {
            assert!(cx.windows().is_empty());
            assert!(pending_restart.ensure_restart_ready().is_err());
            request(cx);
        });
        assert!(!completed.get());
        release.close();
        app.run_until_parked();
        assert!(completed.get());
        assert!(pending_restart.ensure_restart_ready().is_ok());
    }

    #[test]
    fn quit_drain_interrupted_restart_rejects_successor_after_app_teardown() {
        let receipt = Receipt::default();
        {
            let app = gpui_test::TestAppContext::single();
            let _quit = app
                .update(|app| install(app, receipt.clone(), |_, _| std::future::pending::<()>()));
            app.update(request);
            app.run_until_parked();
            assert!(app.read(|cx| cx.global::<Shutdown>().driver.is_some()));
        }
        let error = receipt.ensure_restart_ready().unwrap_err();
        assert!(error.contains("No egui process was started"));
    }

    #[test]
    fn quit_drain_handles_startup_failure_without_a_window_or_drivers() {
        let app = gpui_test::TestAppContext::single();
        let _quit = app.update(|app| {
            install(app, Receipt::default(), |_, path| {
                assert!(path == Path::Requested);
                std::future::ready(())
            })
        });
        app.update(|app| {
            startup_failed(app);
            assert!(app.global::<Shutdown>().driver.is_some());
        });
        app.run_until_parked();
        assert!(app.read(|cx| {
            cx.global::<Shutdown>()
                .receipt
                .ensure_restart_ready()
                .is_ok()
        }));
    }

    #[test]
    fn quit_drain_platform_fallback_retains_local_handles_without_waiting_for_dispatch() {
        let app = gpui_test::TestAppContext::single();
        let _quit =
            app.update(|app| install(app, Receipt::default(), |_, _| std::future::ready(())));
        app.update(|app| {
            let task = app.spawn(async |_| std::future::pending::<()>().await);
            let [wait] = Path::Platform.foreground(app, [Some(task)]);
            assert!(wait.is_none());
            assert_eq!(app.global::<Shutdown>().interrupted.len(), 1);
        });
    }
}
