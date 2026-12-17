//! Checked publication of Duplicate Finder result actions.
use super::*;
use multi_launcher::actions::exec::launch_association_if_current;
use multi_launcher::file_search::actions::reveal_file_search_path_if_current;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ResultAction {
    Open,
    Reveal,
    CopyPaths,
}

impl ResultAction {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Reveal => "Reveal",
            Self::CopyPaths => "Copy Paths",
        }
    }
}

pub(super) struct PendingAction {
    pub(super) lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

#[derive(Clone)]
pub(super) struct RowActionBasis {
    view: WeakEntity<DuplicateFinderView>,
    mount: utility_mount::MountReceipt,
    report: Arc<DuplicateFinderReport>,
    disabled: bool,
}

impl RowActionBasis {
    pub(super) fn new(view: &DuplicateFinderView, report: Arc<DuplicateFinderReport>, cx: &Context<DuplicateFinderView>) -> Self {
        Self {
            view: cx.weak_entity(),
            mount: view.mount.clone(),
            report,
            disabled: view.picker || view.rehosting || view.pending_action.is_some(),
        }
    }

    pub(super) fn button(
        &self,
        row: usize,
        action: ResultAction,
        available: bool,
    ) -> Button {
        let basis = self.clone();
        let label = action.label();
        Button::new(SharedString::from(format!("dff-{label}-{row}")))
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(self.disabled || !available)
            .on_click(move |_, window, app| {
                let _ = basis.view.update(app, |view, cx| {
                    view.start_result_action(&basis, row, action, window, cx);
                });
            })
    }
}

fn run_checked(
    report: &DuplicateFinderReport,
    row: usize,
    action: ResultAction,
    current: &dyn Fn() -> bool,
) -> Result<(), String> {
    let ensure_current = || current().then_some(())
        .ok_or_else(|| "The Duplicate Finder action was superseded.".to_owned());
    ensure_current()?;
    match action {
        ResultAction::Open | ResultAction::Reveal => {
            let proof = report.file_action_target(row)?;
            proof.revalidate()?;
            let validation_error = std::cell::RefCell::new(None);
            let effect_current = || {
                if !current() { return false; }
                if let Err(error) = proof.revalidate() {
                    *validation_error.borrow_mut() = Some(error);
                    return false;
                }
                current()
            };
            let (operation, result) = if action == ResultAction::Open {
                // Normalize a checked local Shell path. Other verified target
                // forms keep their original alias, as with File Search Reveal.
                #[cfg(windows)]
                let target = multi_launcher::file_search::actions::checked_explorer_target(proof.path(), false)
                    .unwrap_or_else(|_| proof.path().to_path_buf());
                #[cfg(not(windows))]
                let target = proof.path().to_path_buf();
                ("open", launch_association_if_current(target.as_os_str(), effect_current))
            } else {
                ("reveal", reveal_file_search_path_if_current(proof.path(), effect_current))
            };
            if let Some(error) = validation_error.into_inner() {
                return Err(error);
            }
            result.map_err(|error| format!("Could not {operation} file: {error:#}"))
        }
        ResultAction::CopyPaths => {
            let paths = report.group_copy_target(row)?;
            let text = paths.revalidated_text(|proof| {
                ensure_current()?;
                proof.revalidate()
            })?;
            super::super::external_launch::copy_if_current(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend, text, current,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ResultAction, run_checked};
    use multi_launcher::duplicate_finder::DuplicateFinder;

    #[test]
    fn revoked_duplicate_result_action_never_resolves_its_row() {
        let session = DuplicateFinder::new(|| {}, multi_launcher::activity::ActivityCenter::default());
        let report = session.view().report();
        for action in [ResultAction::Open, ResultAction::Reveal, ResultAction::CopyPaths] {
            let result = run_checked(&report, 0, action, &|| false);
            assert_eq!(result.unwrap_err(), "The Duplicate Finder action was superseded.");
        }
    }
}

impl DuplicateFinderView {
    fn start_result_action(
        &mut self,
        basis: &RowActionBasis,
        row: usize,
        action: ResultAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker || !basis.mount.matches(&self.mount) || !basis.mount.is_current()
            || !self.current(window, cx) || !self.session.view().matches_report(&basis.report)
        {
            return;
        }
        let Some(native) = self.native else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        if !root.read(cx).external_owner_is_current(window.focused(cx).as_ref(), window, cx) {
            return;
        }
        let focus = if self.owns_focus(window, cx) {
            window.focused(cx).unwrap_or_else(|| self.focus.clone())
        } else {
            self.focus.focus(window, cx);
            self.focus.clone()
        };
        if !focus.is_focused(window) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let clipboard = action == ResultAction::CopyPaths;
        let admitted = root.update(cx, |root, cx| {
            if !root.external_owner_is_current(Some(&focus), window, cx)
                || window.has_active_dialog(cx) || !window.is_window_active()
                || current_foreground_identity() != Some(native.identity)
            {
                return false;
            }
            if clipboard && (root.clipboard_modify_startup.pending
                || root.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close()))
            {
                return false;
            }
            if !root.external_launch.begin_auxiliary_effect(lease.clone(), clipboard) {
                return false;
            }
            if clipboard && let Some(modify) = &root.clipboard_modify_view {
                modify.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !admitted {
            self.message = Some("Another clipboard or utility action is still active.".to_owned());
            cx.notify();
            return;
        }

        let blur = lease.clone();
        let activation = lease.clone();
        self.pending_action = Some(PendingAction {
            lease: lease.clone(),
            _blur: cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() { activation.store(false, Ordering::Release); }
            }),
        });
        self.message = None;
        let basis = basis.clone();
        let worker_mount = basis.mount.clone();
        let worker_report = basis.report.clone();
        let worker_lease = lease.clone();
        let visibility = self.visibility.clone();
        let worker_visibility = visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let session = self.session.clone();
        let host = self.host;
        let popout = self.popout;
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && worker_mount.is_current()
                && !admission.is_fenced() && session.view().matches_report(&worker_report)
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&worker_visibility, revision, Some(native), popout);
            run_checked(&worker_report, row, action, &current)
        });
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if clipboard {
                    if root.launcher_search_error.as_deref() == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT) {
                        root.launcher_search_error = None;
                    }
                    if let Some(view) = &root.clipboard_modify_view {
                        view.update(cx, |view, cx| view.launcher_effect_settled(cx));
                    }
                }
                if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                cx.notify();
            });
            let host_current = host.update(cx, |_, window, app| {
                window.is_window_active() && !window.has_active_dialog(app) && focus.is_focused(window)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout)
                    && root.upgrade().is_some_and(|root| root.read(app).external_owner_is_current(Some(&focus), window, app))
            }).unwrap_or(false);
            let _ = basis.view.update(cx, |view, cx| {
                if !view.pending_action.as_ref().is_some_and(|pending| Arc::ptr_eq(&lease, &pending.lease)) {
                    return;
                }
                view.pending_action = None;
                if view.message.as_deref() == Some(WAIT) { view.message = None; }
                let owns_report = basis.mount.is_current() && basis.mount.matches(&view.mount)
                    && view.is_mounted_in(host.window_id(), popout) && view.native == Some(native)
                    && view.session.view().matches_report(&basis.report);
                if owns_report && (result.is_ok() || (host_current && lease.load(Ordering::Acquire))) {
                    view.message = Some(match result {
                        Ok(()) => match action {
                            ResultAction::Open => "Opened the revalidated file.".to_owned(),
                            ResultAction::Reveal => "Revealed the revalidated file.".to_owned(),
                            ResultAction::CopyPaths => "Copied the revalidated paths.".to_owned(),
                        },
                        Err(error) => error,
                    });
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
