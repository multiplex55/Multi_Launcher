//! Per-note native host ownership and checked presentation receipts.
use super::*;
#[path = "note_editor_geometry.rs"]
mod geometry;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Presentation {
    Docked,
    Popout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TransitionReceipt {
    pub key: floating_workspace::NoteEditorWindowId,
    pub mount: floating_workspace::MountIdentity,
    pub transition: u64,
    pub source_presentation: u64,
    pub source_window: WindowId,
    pub destination_window: WindowId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HostReceipt {
    pub key: floating_workspace::NoteEditorWindowId,
    pub mount: floating_workspace::MountIdentity,
    pub transition: u64,
    pub presentation: u64,
    pub window: WindowId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct InheritedSource {
    pub key: floating_workspace::NoteEditorWindowId,
    pub native: NativeWindow,
    pub host: HostReceipt,
}

#[derive(Clone, Copy)]
pub(super) enum FocusSource {
    Popup(InheritedSource),
    ClosedHost {
        receipt: HostReceipt,
        expected_foreground: Option<ForegroundIdentity>,
    },
}

#[derive(Clone, Copy)]
pub(super) struct FocusTarget {
    pub key: floating_workspace::NoteEditorWindowId,
    pub mount: floating_workspace::MountIdentity,
    pub transition: u64,
    pub presentation: u64,
    pub source: FocusSource,
}

pub(super) struct FocusReveal {
    pub target: FocusTarget,
    pub visibility_revision: u64,
    pub acknowledgement: DockAcknowledgement,
}

#[cfg(test)]
pub(super) fn focus_target_current(
    target: FocusTarget,
    key: floating_workspace::NoteEditorWindowId,
    mount: floating_workspace::MountIdentity,
    transition: u64,
    presentation: u64,
    attached_owner_current: bool,
    source_current: bool,
    foreground_current: bool,
) -> bool {
    target.key == key
        && target.mount == mount
        && target.transition == transition
        && target.presentation == presentation
        && attached_owner_current
        && source_current
        && foreground_current
}

pub(super) fn focus_visibility_revision_current(
    issued_visibility_revision: u64,
    current_visibility_revision: u64,
) -> bool {
    issued_visibility_revision == current_visibility_revision
}

pub(super) fn closed_host_recovery_current(
    issued: HostReceipt,
    current: HostReceipt,
    closed_window: WindowId,
    current_mount: floating_workspace::MountIdentity,
    presentation: Presentation,
    transition_pending: bool,
    native_liveness: bool,
) -> bool {
    issued == current
        && issued.window == closed_window
        && issued.mount == current_mount
        && presentation == Presentation::Popout
        && !transition_pending
        && !native_liveness
}

pub(super) fn transition_receipt_current(
    issued: TransitionReceipt,
    key: floating_workspace::NoteEditorWindowId,
    transition: u64,
    presentation: u64,
    source_window: WindowId,
    destination_window: WindowId,
    mount: floating_workspace::MountIdentity,
) -> bool {
    issued.key == key
        && issued.mount == mount
        && issued.transition == transition
        && issued.source_presentation == presentation
        && issued.source_window == source_window
        && issued.destination_window == destination_window
}

pub(super) fn host_receipt_current(
    issued: HostReceipt,
    key: floating_workspace::NoteEditorWindowId,
    transition: u64,
    presentation: u64,
    window: WindowId,
    mount: floating_workspace::MountIdentity,
) -> bool {
    issued.key == key
        && issued.mount == mount
        && issued.transition == transition
        && issued.presentation == presentation
        && issued.window == window
}

pub(super) fn switch_commit_current(
    receipt: TransitionReceipt,
    current_key: floating_workspace::NoteEditorWindowId,
    current_transition: u64,
    current_presentation: u64,
    current_source_window: WindowId,
    destination_window: WindowId,
    prepared_window: Option<WindowId>,
    current_mount: floating_workspace::MountIdentity,
    source_host_current: bool,
    destination_host_current: bool,
) -> bool {
    transition_receipt_current(
        receipt,
        current_key,
        current_transition,
        current_presentation,
        current_source_window,
        destination_window,
        current_mount,
    ) && prepared_window == Some(destination_window)
        && source_host_current
        && destination_host_current
}

pub(super) fn positive_dock_ack_current(
    accepted_revision: u64,
    current_revision: u64,
    has_newer_request: bool,
    root_visible: bool,
    root_foreground: bool,
    source_valid: bool,
    admission_open: bool,
) -> bool {
    accepted_revision != 0
        && accepted_revision == current_revision
        && !has_newer_request
        && root_visible
        && root_foreground
        && source_valid
        && admission_open
}

pub(super) struct NativeHost {
    pub geometry: Option<geometry::NativeGeometry>,
    pub window: AnyWindowHandle,
    pub native: NativeWindow,
    pub view: Entity<NoteEditorNativeWindow>,
    pub receipt: HostReceipt,
    pub liveness: Arc<AtomicBool>,
    pub pending_reveal: Option<utility_host::ForegroundDelivery>,
    pub _window_closed_subscription: Subscription,
}

#[derive(Clone, Copy)]
pub(super) struct RetiringWindow {
    pub window: AnyWindowHandle,
    pub native: NativeWindow,
}

#[derive(Default)]
pub(super) struct HostOwner {
    hosts: HashMap<floating_workspace::NoteEditorWindowId, NativeHost>,
}

impl HostOwner {
    pub fn set_reveal(
        &mut self, expected: InheritedSource, reveal: Option<utility_host::ForegroundDelivery>,
    ) {
        if self.current(expected.key, expected.host, expected.host.window)
            .is_some_and(|host| host.native == expected.native)
            && let Some(host) = self.hosts.get_mut(&expected.key)
        {
            host.pending_reveal = reveal;
        }
    }

    pub fn get(&self, key: floating_workspace::NoteEditorWindowId) -> Option<&NativeHost> {
        self.hosts.get(&key)
    }

    pub fn current(
        &self,
        key: floating_workspace::NoteEditorWindowId,
        receipt: HostReceipt,
        window: WindowId,
    ) -> Option<&NativeHost> {
        self.hosts
            .get(&key)
            .filter(|host| host_receipt_current(host.receipt, key, receipt.transition, receipt.presentation, window, receipt.mount)
                && host.receipt == receipt
                && host.liveness.load(Ordering::Acquire)
                && host.window.window_id() == window)
    }

    pub fn mark_lost(
        &mut self,
        key: floating_workspace::NoteEditorWindowId,
        receipt: HostReceipt,
        window: WindowId,
        native: NativeWindow,
    ) -> bool {
        let Some(host) = self.hosts.get_mut(&key).filter(|host| {
            host.receipt == receipt && host.window.window_id() == window && host.native == native
        }) else { return false; };
        host.liveness.store(false, Ordering::Release);
        host.pending_reveal = None;
        true
    }

    pub fn insert(&mut self, host: NativeHost) -> Option<NativeHost> {
        let mut replaced = self.hosts.insert(host.receipt.key, host);
        if let Some(replaced) = &mut replaced {
            replaced.liveness.store(false, Ordering::Release);
            replaced.pending_reveal = None;
        }
        replaced
    }

    pub fn remove_current(
        &mut self,
        key: floating_workspace::NoteEditorWindowId,
        receipt: HostReceipt,
    ) -> Option<NativeHost> {
        let mut removed = self.hosts
            .get(&key)
            .is_some_and(|host| host.receipt == receipt)
            .then(|| self.hosts.remove(&key))
            .flatten();
        if let Some(host) = &mut removed {
            host.liveness.store(false, Ordering::Release);
            host.pending_reveal = None;
        }
        removed
    }

    pub fn iter(&self) -> impl Iterator<Item = (&floating_workspace::NoteEditorWindowId, &NativeHost)> {
        self.hosts.iter()
    }
}

pub(super) struct NoteEditorNativeWindow {
    pub key: floating_workspace::NoteEditorWindowId,
    pub transition: u64,
    pub native: Option<NativeWindow>,
    pub setup_error: Option<String>,
    pub editor: Option<Entity<note_editor::NoteEditor>>,
}

impl NoteEditorNativeWindow {
    pub fn set_editor(&mut self, editor: Option<Entity<note_editor::NoteEditor>>) {
        self.editor = editor;
    }
}

impl Render for NoteEditorNativeWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let host = div()
            .id(SharedString::from(format!("note-editor-native-host-{}-{}", self.key.0, self.transition)))
            .key_context("NoteEditorWindow")
            // Kit mounts the view in a block parent. Give the editor a
            // definite client height so Details can shrink and scroll.
            .size_full()
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .min_w(px(0.0));
        if let Some(editor) = self.editor.clone() {
            host.child(editor)
        } else {
            host.child(Label::new("Preparing Note Editor…"))
        }
    }
}

pub(super) struct DockAcknowledgement {
    pub signal: Arc<HashWakeSignal>,
    pub accepted_revision: Arc<AtomicU64>,
}

impl DockAcknowledgement {
    pub fn accept(&self, revision: u64) {
        self.accepted_revision.store(revision, Ordering::Release);
        self.signal.notify();
    }
}

impl Drop for DockAcknowledgement {
    fn drop(&mut self) {
        if self.accepted_revision.load(Ordering::Acquire) == 0 {
            self.signal.close();
        }
    }
}

pub(super) struct DockReveal {
    pub target: DockTarget,
    pub acknowledgement: DockAcknowledgement,
}

#[derive(Clone, Copy)]
pub(super) struct DockTarget {
    pub gesture: hash_dock::Gesture,
    pub receipt: TransitionReceipt,
    pub focus: Option<note_editor::EditorFocus>,
}

#[cfg(test)]
mod tests {
    use super::{
        FocusSource, FocusTarget, HostReceipt, InheritedSource, Presentation, TransitionReceipt,
        closed_host_recovery_current, focus_target_current, focus_visibility_revision_current, host_receipt_current, positive_dock_ack_current,
        switch_commit_current, transition_receipt_current,
    };
    use crate::gpui_frontend::floating_workspace::NoteEditorWindowId;
    use gpui_kit::WindowId;

    #[test]
    fn note_host_receipts_are_scoped_to_exact_note_transition_and_window() {
        let key = NoteEditorWindowId(3);
        let other = NoteEditorWindowId(4);
        let source = WindowId::from(7);
        let target = WindowId::from(8);
        let receipt = TransitionReceipt {
            key,
            mount: crate::gpui_frontend::floating_workspace::MountIdentity { generation: 2, session_epoch: 0 },
            transition: 9,
            source_presentation: 11,
            source_window: source,
            destination_window: target,
        };
        assert!(transition_receipt_current(receipt, key, 9, 11, source, target, receipt.mount));
        assert!(!transition_receipt_current(receipt, other, 9, 11, source, target, receipt.mount));
        assert!(!transition_receipt_current(receipt, key, 10, 11, source, target, receipt.mount));
        assert!(!transition_receipt_current(receipt, key, 9, 12, source, target, receipt.mount));
        assert!(!transition_receipt_current(receipt, key, 9, 11, target, source, receipt.mount));
        assert!(!transition_receipt_current(receipt, key, 9, 11, source, target, crate::gpui_frontend::floating_workspace::MountIdentity { generation: 3, session_epoch: 0 }));

        let host = HostReceipt { key, mount: receipt.mount, transition: 9, presentation: 12, window: target };
        assert!(host_receipt_current(host, key, 9, 12, target, receipt.mount));
        assert!(!host_receipt_current(host, other, 9, 12, target, receipt.mount));
        assert!(!host_receipt_current(host, key, 9, 12, source, receipt.mount));
        assert!(!host_receipt_current(
            host,
            key,
            9,
            12,
            target,
            crate::gpui_frontend::floating_workspace::MountIdentity { generation: 3, session_epoch: 0 },
        ));
    }

    #[test]
    fn dock_requires_the_exact_positive_visible_acknowledgement() {
        assert!(positive_dock_ack_current(12, 12, false, true, true, true, true));
        assert!(!positive_dock_ack_current(0, 12, false, true, true, true, true));
        assert!(!positive_dock_ack_current(12, 13, false, true, true, true, true));
        assert!(!positive_dock_ack_current(12, 12, true, true, true, true, true));
        assert!(!positive_dock_ack_current(12, 12, false, false, true, true, true));
        assert!(!positive_dock_ack_current(12, 12, false, true, false, true, true));
        assert!(!positive_dock_ack_current(12, 12, false, true, true, false, true));
        assert!(!positive_dock_ack_current(12, 12, false, true, true, true, false));
    }

    #[test]
    fn host_switch_requires_exact_source_destination_and_prepared_receipt() {
        let key = crate::gpui_frontend::floating_workspace::NoteEditorWindowId(21);
        let source = WindowId::from(31);
        let destination = WindowId::from(32);
        let receipt = TransitionReceipt {
            key,
            mount: crate::gpui_frontend::floating_workspace::MountIdentity { generation: 5, session_epoch: 0 },
            transition: 4,
            source_presentation: 8,
            source_window: source,
            destination_window: destination,
        };
        let allows = |current_key, transition, presentation, source_current, destination_current, prepared, mount| {
            switch_commit_current(
                receipt,
                current_key,
                transition,
                presentation,
                source,
                destination,
                prepared,
                mount,
                source_current,
                destination_current,
            )
        };
        assert!(allows(key, 4, 8, true, true, Some(destination), receipt.mount));
        assert!(!allows(crate::gpui_frontend::floating_workspace::NoteEditorWindowId(22), 4, 8, true, true, Some(destination), receipt.mount));
        assert!(!allows(key, 5, 8, true, true, Some(destination), receipt.mount));
        assert!(!allows(key, 4, 9, true, true, Some(destination), receipt.mount));
        assert!(!allows(key, 4, 8, false, true, Some(destination), receipt.mount));
        assert!(!allows(key, 4, 8, true, false, Some(destination), receipt.mount));
        assert!(!allows(key, 4, 8, true, true, Some(source), receipt.mount));
        assert!(!allows(key, 4, 8, true, true, None, receipt.mount));
        assert!(!allows(key, 4, 8, true, true, Some(destination), crate::gpui_frontend::floating_workspace::MountIdentity { generation: 6, session_epoch: 0 }));
    }

    #[test]
    fn stale_native_close_cannot_retire_or_recover_a_newer_note_host() {
        let key = NoteEditorWindowId(8);
        let mount = crate::gpui_frontend::floating_workspace::MountIdentity { generation: 14, session_epoch: 0 };
        let current = HostReceipt { key, mount, transition: 21, presentation: 22, window: WindowId::from(23) };
        let older = HostReceipt { transition: 20, presentation: 21, window: WindowId::from(22), ..current };
        assert!(closed_host_recovery_current(current, current, current.window, mount, Presentation::Popout, false, false));
        assert!(!closed_host_recovery_current(older, current, older.window, mount, Presentation::Popout, false, false));
        assert!(!closed_host_recovery_current(current, current, WindowId::from(99), mount, Presentation::Popout, false, false));
        assert!(!closed_host_recovery_current(current, current, current.window, mount, Presentation::Docked, false, false));
        assert!(!closed_host_recovery_current(current, current, current.window, mount, Presentation::Popout, true, false));
        assert!(!closed_host_recovery_current(current, current, current.window, mount, Presentation::Popout, false, true));

        let source = InheritedSource {
            key: NoteEditorWindowId(7),
            native: crate::gpui_frontend::NativeWindow { identity: crate::gpui_frontend::ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
            host: HostReceipt { key: NoteEditorWindowId(7), ..current },
        };
        let focus = FocusTarget { key, mount, transition: 19, presentation: 24, source: FocusSource::Popup(source) };
        assert!(focus_target_current(focus, key, mount, 19, 24, true, true, true));
        assert!(!focus_target_current(focus, key, crate::gpui_frontend::floating_workspace::MountIdentity { generation: 15, session_epoch: 0 }, 19, 24, true, true, true));
        assert!(!focus_target_current(focus, key, mount, 20, 24, true, true, true));
        assert!(!focus_target_current(focus, key, mount, 19, 25, true, true, true));
        assert!(!focus_target_current(focus, key, mount, 19, 24, true, false, true));
        assert!(focus_visibility_revision_current(31, 31));
        assert!(!focus_visibility_revision_current(30, 31));
    }
}
