//! Checked File Search origins shared by retained child utilities.
use super::*;
use multi_launcher::batch_rename::ExplicitDirectoryRoot;

#[cfg(any(windows, test))]
fn operations_feedback_owner(
    issued: NativeWindow,
    checked: Option<NativeWindow>,
    issued_mount: &utility_mount::MountReceipt,
    current_mount: &utility_mount::MountReceipt,
) -> bool {
    checked == Some(issued) && issued_mount.is_current() && issued_mount.matches(current_mount)
}

#[cfg(any(windows, test))]
fn operations_authority_current(
    issued: NativeWindow,
    checked: Option<NativeWindow>,
    expected_foreground: ForegroundIdentity,
    foreground: Option<ForegroundIdentity>,
    source_active: bool,
) -> bool {
    // Once activation succeeds, the original window must still be the same
    // checked owner, but only the destination should own foreground.
    checked == Some(issued) && foreground == Some(expected_foreground)
        && (expected_foreground != issued.identity || source_active)
}

#[derive(Clone)]
pub(super) enum HandoffTarget {
    FolderSize(ExplicitDirectoryRoot),
    FileLock(PathBuf),
    #[cfg(windows)]
    Operations(file_search::OperationsGesture),
}

#[derive(Clone)]
pub(super) struct FileSearchOrigin {
    pub(super) receipt: super::file_search::SelectionReceipt,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) native: NativeWindow,
    pub(super) focus: FocusHandle,
    pub(super) popout: bool,
    pub(super) root_revision: u64,
    pub(super) target: HandoffTarget,
    pub(super) fresh: bool,
}
impl FileSearchOrigin {
    pub(super) fn folder_root(&self) -> Option<&ExplicitDirectoryRoot> {
        if let HandoffTarget::FolderSize(root) = &self.target { Some(root) } else { None }
    }
}
impl RootWindow {
    #[cfg(windows)]
    fn operations_feedback_current(&self, origin: &FileSearchOrigin, gesture: &file_search::OperationsGesture, cx: &mut Context<Self>) -> bool {
        // Rollback can run while the failed destination or another app is still
        // foreground. Only report to the retained row; never reactivate its host.
        if self.restart_admission.is_fenced() || !native_window_is_valid(origin.native) { return false; }
        let Some(source) = self.file_search.as_ref().filter(|v| v.entity_id() == origin.receipt.owner) else { return false; };
        origin.host.update(cx, |_, window, app| {
            let view = source.read(app);
            let host = window.window_handle().window_id();
            host == origin.host.window_id() && view.is_mounted_in(host, origin.popout)
                && !view.rehosting && self.file_search_host_current(view, host)
                && view.host_native() == Some(origin.native)
                && operations_feedback_owner(origin.native, checked_native_window(window).ok().flatten(),
                    &origin.mount, &view.mount_receipt())
                && gesture.feedback_current(view, &origin.receipt)
        }).unwrap_or(false)
    }

    pub(super) fn file_search_origin_current(&self, origin: &FileSearchOrigin, foreground: ForegroundIdentity, cx: &mut Context<Self>) -> bool {
        if self.restart_admission.is_fenced() || !origin.mount.is_current() || !native_window_is_valid(origin.native)
            || (!origin.popout && !json_utility::native_host_current(&self.root_visibility, origin.root_revision, Some(origin.native), false))
            || current_foreground_identity() != Some(foreground) || self.action_sheet.is_some() || self.context_favorite_popup.is_some() { return false; }
        let current = self.file_search.as_ref().is_some_and(|view| view.entity_id() == origin.receipt.owner
            && view.read(cx).is_mounted_in(origin.host.window_id(), origin.popout)
            && !view.read(cx).rehosting && view.read(cx).receipt_is_current(&origin.receipt, view.entity_id())
            && match &origin.target {
                HandoffTarget::FolderSize(_) => true,
                HandoffTarget::FileLock(path) => path == &origin.receipt.path
                    && view.read(cx).eligible_lock_receipt(&origin.receipt, view.entity_id()),
                #[cfg(windows)]
                HandoffTarget::Operations(_) => self.file_search_host_current(view.read(cx), origin.host.window_id())
                    && view.read(cx).host_native() == Some(origin.native)
                    && origin.mount.matches(&view.read(cx).mount_receipt())
                    && checked_hash_popup_visible(origin.native),
            });
        current && origin.host.update(cx, |_, window, app| {
            #[cfg(windows)]
            if let HandoffTarget::Operations(gesture) = &origin.target {
                if window.has_active_prompt()
                    || !operations_authority_current(origin.native, checked_native_window(window).ok().flatten(),
                        foreground, current_foreground_identity(), window.is_window_active())
                    || !self.external_owner_is_current(Some(&origin.focus), window, app)
                    || !self.file_search.as_ref().is_some_and(|view|
                        gesture.current(view.read(app), &origin.receipt, window))
                { return false; }
            }
            let contexts = window.context_stack();
            !window.has_active_dialog(app) && origin.focus.is_focused(window)
                && !context_stack_has_primary(&contexts, "PopupMenu")
                && !context_stack_has_primary(&contexts, "Dialog")
                && !context_stack_has_primary(&contexts, "AlertDialog")
        }).unwrap_or(false)
    }
    pub(super) fn file_search_origin_error(&self, origin: &FileSearchOrigin, message: &str, cx: &mut Context<Self>) {
        let current = match &origin.target {
            #[cfg(windows)]
            HandoffTarget::Operations(gesture) => self.operations_feedback_current(origin, gesture, cx),
            _ => self.file_search_origin_current(origin, origin.native.identity, cx),
        };
        if !current { return; }
        if let Some(view) = self.file_search.clone() { view.update(cx, |view, cx| match &origin.target {
            HandoffTarget::FolderSize(_) => view.report_folder_size_error(message, cx),
            HandoffTarget::FileLock(_) => view.report_file_lock_error(&origin.receipt, message, cx),
            #[cfg(windows)]
            HandoffTarget::Operations(_) => view.report_operations_error(message, cx),
        }); }
    }
    pub(super) fn abort_file_search_handoff(&mut self, origin: &FileSearchOrigin, owner: EntityId,
        expected: &utility_mount::MountReceipt, message: &str, cx: &mut Context<Self>) {
        match &origin.target {
            #[cfg(windows)]
            HandoffTarget::Operations(_) => self.abort_operations_handoff(owner, expected, origin.fresh, cx),
            HandoffTarget::FolderSize(_) => if let Some(view) = self.folder_size_view.clone().filter(|v| v.entity_id() == owner) {
                view.update(cx, |view, cx| { if expected.is_current() && expected.matches(&view.mount) {
                    if origin.fresh { view.staging = false; view.shutdown(); } else { view.rehosting = false; } cx.notify();
                } });
            },
            HandoffTarget::FileLock(_) => if let Some(view) = self.file_lock_view.clone().filter(|v| v.entity_id() == owner) {
                view.update(cx, |view, cx| { if expected.is_current() && expected.matches(&view.mount) {
                    if origin.fresh { view.staging = false; view.shutdown(); } else { view.rehosting = false; } cx.notify();
                } });
            },
        }
        self.file_search_origin_error(origin, message, cx);
    }
    pub(super) fn commit_file_search_handoff(&mut self, origin: &FileSearchOrigin, owner: EntityId,
        host: WindowId, cx: &mut Context<Self>) -> bool {
        let applied = match &origin.target {
            #[cfg(windows)]
            HandoffTarget::Operations(_) => self.commit_operations_handoff(owner, host, &origin.receipt.path, cx),
            HandoffTarget::FolderSize(root) => self.folder_size_view.clone().filter(|v| v.entity_id() == owner).is_some_and(|view|
                view.update(cx, |view, cx| { if !view.is_mounted_in(host, true) || !view.rehosting { return false; }
                    view.prefill(root.clone(), cx); view.staging = false; true })),
            HandoffTarget::FileLock(path) => self.file_lock_view.clone().filter(|v| v.entity_id() == owner).is_some_and(|view|
                view.update(cx, |view, cx| { if !view.is_mounted_in(host, true) || !view.rehosting { return false; }
                    view.prefill(path.clone(), cx); view.staging = false; true })),
        };
        if applied && matches!(&origin.target, HandoffTarget::FileLock(_)) {
            if let Some(source) = self.file_search.clone().filter(|view| view.entity_id() == origin.receipt.owner) {
                source.update(cx, |view, cx| view.clear_file_lock_error(&origin.receipt, cx));
            }
        }
        applied
    }
}

#[cfg(test)]
mod tests {
    use super::{ForegroundIdentity, NativeWindow, operations_authority_current, operations_feedback_owner, utility_mount};

    #[test]
    fn file_search_file_operations_rollback_reports_to_live_background_owner_without_effect_authority() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let source = NativeWindow { identity: ForegroundIdentity { hwnd: 10, thread_id: 4, process_id: 13 } };
        let other = ForegroundIdentity { hwnd: 11, ..source.identity };
        let replaced = NativeWindow { identity: ForegroundIdentity { thread_id: 5, ..source.identity } };
        assert!(!operations_authority_current(source, Some(source), source.identity, Some(other), false));
        assert!(operations_feedback_owner(source, Some(source), &mount, &mount));
        assert!(!operations_feedback_owner(source, Some(replaced), &mount, &mount));
        assert!(!operations_feedback_owner(source, None, &mount, &mount));
        assert!(!operations_feedback_owner(source, Some(source), &mount, &utility_mount::MountOwner::default().attach()));
        let remount = owner.attach();
        assert!(!operations_feedback_owner(source, Some(source), &mount, &remount));
        assert!(!operations_feedback_owner(source, Some(source), &mount, &mount));
    }

    #[test]
    fn file_search_file_operations_popout_rejects_stale_owner_and_foreground_at_both_phases() {
        let identity = |hwnd, thread_id| ForegroundIdentity { hwnd, thread_id, process_id: 13 };
        let source = NativeWindow { identity: identity(10, 4) };
        let replaced = NativeWindow { identity: identity(10, 5) };
        let target = identity(11, 4);
        let other = identity(12, 4);
        let check = |checked, expected, current, active|
            operations_authority_current(source, checked, expected, Some(current), active);
        assert!(check(Some(source), source.identity, source.identity, true));
        assert!(!check(Some(source), source.identity, source.identity, false));
        assert!(!check(Some(source), source.identity, other, true));
        assert!(!check(Some(replaced), source.identity, source.identity, true));
        assert!(check(Some(source), target, target, false));
        assert!(!check(Some(source), target, other, false));
        assert!(!check(Some(replaced), target, target, false));
        assert!(!check(None, target, target, false));
    }
}
