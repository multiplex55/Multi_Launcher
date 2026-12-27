//! Clipboard authority for one rendered Diagnostics report.
use super::*;

#[derive(Default)]
pub(super) struct CopyState {
    pub(super) revision: u64,
    pub(super) feedback: Option<&'static str>,
    lease: Option<Arc<AtomicBool>>,
}

impl CopyState {
    pub(super) fn pending(&self) -> bool {
        self.lease.is_some()
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.feedback = None;
        if let Some(lease) = self.lease.take() {
            lease.store(false, Ordering::Release);
        }
    }

    fn begin(&mut self, section: Section, revision: u64) -> Option<Arc<AtomicBool>> {
        if section != Section::Diagnostics || self.revision != revision || self.pending() {
            return None;
        }
        self.invalidate();
        let lease = Arc::new(AtomicBool::new(true));
        self.lease = Some(lease.clone());
        Some(lease)
    }

    fn finish(&mut self, lease: &Arc<AtomicBool>, feedback: Option<&'static str>) {
        if self
            .lease
            .as_ref()
            .is_some_and(|live| Arc::ptr_eq(live, lease))
        {
            self.lease = None;
            if lease.swap(false, Ordering::AcqRel) {
                self.feedback = feedback;
            }
        }
    }
}

impl Drop for CopyState {
    fn drop(&mut self) {
        self.invalidate();
    }
}

impl RootWindow {
    pub(super) fn copy_diagnostics(
        &mut self,
        receipt: &MountReceipt,
        report_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(focus), Some(native), Some(permit)) = (
            window.focused(cx),
            self.native_window,
            self.restart_admission.admit(),
        ) else {
            return;
        };
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&visibility, revision, Some(native), false)
            || current_foreground_identity() != Some(native.identity)
            || folder_visibility_pending(&visibility)
            || self.root_menu_or_dialog_open(&window.context_stack())
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        let report = &mut view.report;
        let Some(lease) = report.copy.begin(report.section, report_revision) else {
            return;
        };
        if self.clipboard_modify_startup.pending
            || self
                .clipboard_modify_view
                .as_ref()
                .is_some_and(|editor| editor.read(cx).blocks_close())
            || !self
                .external_launch
                .begin_auxiliary_effect(lease.clone(), true)
        {
            report
                .copy
                .finish(&lease, Some("Another clipboard action is still active."));
            return;
        }
        let payload = data_health_view::diagnostics_text(
            &self.app_data_root,
            &self.data_health.startup_diagnostics,
            &report.rows,
            &report.snapshots.rows,
            report.diagnostic_backup.as_deref(),
            view.recovery.diagnostic_status(),
        );
        if let Some(editor) = &self.clipboard_modify_view {
            editor.update(cx, |editor, cx| {
                editor.retire_read_for_effect();
                cx.notify();
            });
        }
        let blur_lease = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| {
            blur_lease.store(false, Ordering::Release);
        });
        let inactive = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        });
        let worker = lease.clone();
        let mount = receipt.clone();
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            external_launch::copy_if_current(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                &payload,
                &|| {
                    worker.load(Ordering::Acquire)
                        && mount.is_current()
                        && !admission.is_fenced()
                        && !folder_visibility_pending(&visibility)
                        && json_utility::native_host_current(
                            &visibility,
                            revision,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity)
                        && worker.load(Ordering::Acquire)
                },
            )
        });
        let receipt = receipt.clone();
        let host = window.window_handle();
        cx.spawn(async move |root, cx| {
            let _guards = (permit, blur, activation);
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if root.launcher_search_error.as_deref()
                    == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT)
                {
                    root.launcher_search_error = None;
                }
                if let Some(editor) = &root.clipboard_modify_view {
                    editor.update(cx, |editor, cx| editor.launcher_effect_settled(cx));
                }
                if root.restart_status.as_deref() == Some(file_search_preview::WAIT) {
                    root.restart_status = None;
                }
                cx.notify();
            });
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let current = receipt.is_current()
                        && root.data_health_allowed()
                        && root.data_health_host_current(window, cx)
                        && !root.restart_admission.is_fenced()
                        && root.floating_workspace.focused_window() == Some(KEY)
                        && focus.is_focused(window)
                        && root
                            .native_window
                            .is_some_and(|live| live.identity == native.identity)
                        && !folder_visibility_pending(&root.root_visibility)
                        && json_utility::native_host_current(
                            &root.root_visibility,
                            revision,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity);
                    if let Some(view) = root.data_health.view.as_mut()
                        && view.mount.matches(&receipt)
                    {
                        let message = if result.is_ok() {
                            "Copied to clipboard."
                        } else {
                            "Could not copy diagnostics."
                        };
                        view.report.copy.finish(&lease, current.then_some(message));
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DataRequestId, DataServiceCompletion, DataServiceResult, MountOwner};
    use super::{CopyState, Report, Section, external_launch};
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct MockClipboard(AtomicUsize);

    impl ClipboardBackend for MockClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> {
            panic!("diagnostics must never read the clipboard")
        }
        fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
            assert_eq!(text, "safe fixture");
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn write_text_acquired_if(
            &self,
            text: &str,
            current: &dyn Fn() -> bool,
        ) -> Result<bool, ClipboardError> {
            self.write_text_if(text, current)
        }
    }

    #[test]
    fn data_health_copy_diagnostics_rejects_stale_clicks_and_completions() {
        let mut copy = CopyState::default();
        assert!(copy.begin(Section::Health, 0).is_none());
        let first = copy.begin(Section::Diagnostics, 0).unwrap();
        assert!(copy.begin(Section::Diagnostics, copy.revision).is_none());
        copy.invalidate();
        assert!(!first.load(Ordering::Acquire));
        assert!(copy.begin(Section::Diagnostics, 0).is_none());
        let rendered = copy.revision;
        let second = copy.begin(Section::Diagnostics, rendered).unwrap();
        copy.finish(&first, Some("stale"));
        assert!(copy.pending());
        assert!(copy.feedback.is_none());
        copy.finish(&second, Some("accepted"));
        assert_eq!(copy.feedback, Some("accepted"));
        assert!(copy.begin(Section::Diagnostics, rendered).is_none());
        let closed = copy.begin(Section::Diagnostics, copy.revision).unwrap();
        drop(copy);
        assert!(!closed.load(Ordering::Acquire));
    }

    #[test]
    fn data_health_copy_diagnostics_invalidates_on_publication_and_tab_change() {
        let clipboard = MockClipboard::default();
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        report.open();
        report.select_section(Section::Diagnostics);
        for (index, result) in [
            DataServiceResult::Health(vec![]),
            DataServiceResult::Snapshots(vec![]),
        ]
        .into_iter()
        .enumerate()
        {
            let lease = report
                .copy
                .begin(report.section, report.copy.revision)
                .unwrap();
            let request_id = DataRequestId(index as u64 + 1);
            let mut request = None;
            report.submit_next(|kind| {
                request = Some(kind);
                Ok(request_id)
            });
            assert!(report.accept(
                &mount,
                DataServiceCompletion {
                    request_id,
                    request: request.unwrap(),
                    result: Ok(result)
                }
            ));
            assert!(
                external_launch::copy_if_current(&clipboard, "safe fixture", &|| lease
                    .load(Ordering::Acquire))
                .is_err()
            );
        }
        let lease = report
            .copy
            .begin(report.section, report.copy.revision)
            .unwrap();
        report.select_section(Section::Recovery);
        assert!(!lease.load(Ordering::Acquire));
        assert_eq!(clipboard.0.load(Ordering::Relaxed), 0);
        report.select_section(Section::Diagnostics);
        let lease = report
            .copy
            .begin(report.section, report.copy.revision)
            .unwrap();
        external_launch::copy_if_current(&clipboard, "safe fixture", &|| {
            lease.load(Ordering::Acquire)
        })
        .unwrap();
        report.copy.finish(&lease, Some("done"));
        assert_eq!(clipboard.0.load(Ordering::Relaxed), 1);
    }
}
