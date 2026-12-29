//! Checked QR presentation changes use the same acknowledged utility transfer
//! as Table. Only the editor is window-local. Its selection and payload are
//! copied without rerendering or restarting the QR invocation.
use super::*;
use gpui_kit::base::input::TextareaTransferReceipt;
use multi_launcher::settings::RememberedPresentation;
use utility_host::HostedUtility;
use utility_mount::{MountReceipt, UtilityPopup};

pub(super) struct EditorTransfer {
    source: MountReceipt,
    editor: Entity<TextareaState>,
    prepared: Option<(MountReceipt, TextareaTransferReceipt)>,
}

fn transfer_matches(ticket: Option<u64>, source: &MountReceipt, retained: &MountReceipt) -> bool {
    ticket == Some(source.generation()) && source.matches(retained)
}

fn transfer_ready(
    open: bool,
    rehosting: bool,
    picking: bool,
    copying: bool,
    composing: bool,
) -> bool {
    open && !(rehosting || picking || copying || composing)
}

impl QrGeneratorView {
    fn transfer_for_destination(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        window: &Window,
    ) -> Result<&mut EditorTransfer, String> {
        if !self.rehosting
            || self.fenced()
            || !self.accepts_mount(destination)
            || self.host != window.window_handle().window_id()
        {
            return Err("QR destination changed while moving the editor.".into());
        }
        self.editor_transfer
            .as_mut()
            .filter(|state| transfer_matches(ticket, source, &state.source))
            .ok_or_else(|| "The QR source editor is no longer current.".into())
    }

    pub(in crate::gpui_frontend) fn is_attached(&self, mount: MountIdentity) -> bool {
        !self.popout && self.is_current(mount)
    }

    pub(in crate::gpui_frontend) fn accepts_mount(&self, receipt: &MountReceipt) -> bool {
        self.open && self.mount_receipt.matches(receipt) && receipt.is_current()
    }

    pub(super) fn ready_to_move(&self, cx: &App) -> bool {
        transfer_ready(
            self.is_current(self.mount) && !self.fenced(),
            self.rehosting,
            self.pending_save.is_some(),
            self.clipboard_operation.is_some(),
            self.editor.read(cx).has_active_composition(),
        )
    }

    pub(in crate::gpui_frontend) fn focus_dock_anchor(
        &self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.rehosting
            || window.has_active_prompt()
            || !self.accepts_mount(receipt)
            || !self.mounted(window.window_handle().window_id(), false)
        {
            return false;
        }
        self.focus.focus(window, cx);
        self.dock_anchor_is_focused(window)
    }

    pub(in crate::gpui_frontend) fn dock_anchor_is_focused(&self, window: &Window) -> bool {
        self.rehosting
            && self.host == window.window_handle().window_id()
            && !self.popout
            && !window.has_active_prompt()
            && self.focus.is_focused(window)
    }

    // This runs while the QR entity is borrowed for update. Check its local
    // receipt and root workspace directly, without reading the same entity.
    pub(super) fn host_tracked(&self, root: &RootWindow, mount: MountIdentity) -> bool {
        self.is_current(mount)
            && !self.rehosting
            && if self.popout {
                root.qr_generator_popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == self.host && popup.native == self.native
                })
            } else {
                root.qr_generator_popup.is_none()
                    && root
                        .root_window
                        .is_some_and(|window| window.window_id() == self.host)
                    && root.native_window == self.native
                    && root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                    && root.floating_workspace.focused_window() == Some(FLOATING_KEY)
            }
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_to_move(cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.host != window.window_handle().window_id()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if !self.host_tracked(state, self.mount)
            || !state
                .qr_generator_view
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            || (!self.popout
                && (!state.floating_workspace_host_is_current()
                    || state.floating_workspace.active_capture().is_some()
                    || state.root_menu_or_dialog_open(&window.context_stack())))
        {
            return;
        }
        let Some(source) = self.native.filter(|native| {
            native_window_is_valid(*native)
                && checked_native_window(window).ok().flatten() == Some(*native)
                && current_foreground_identity() == Some(native.identity)
        }) else {
            return;
        };
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: state
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let target = !self.popout;
        let receipt = self.mount_receipt.clone();
        self.rehosting = true;
        self.host_error = None;
        self.transfer_source = Some((self.host, gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost::<QrGeneratorView>(
                    target,
                    Some(gesture),
                    receipt,
                    None,
                    None,
                    cx,
                )
            });
        })
        .detach();
        cx.notify();
    }
}

impl HostedUtility for QrGeneratorView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::QrGenerator;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "qr-generator";
    const TITLE: &'static str = super::TITLE;
    const INITIAL: (f32, f32) = (DEFAULT_SIZE.width, DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (MIN_SIZE.width, MIN_SIZE.height);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.qr_generator_view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.qr_generator_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.qr_generator_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.qr_generator_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = Self::workspace(root) {
            view.update(cx, |view, cx| {
                view.set_geometry_error(message);
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(FLOATING_KEY);
        } else {
            root.sync_qr_generator_mount(cx);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        root.qr_generator_view
            .as_ref()
            .is_some_and(|view| view.read(cx).accepts_mount(destination))
            && root.sync_qr_generator_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_qr_generator_mount(cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = Self::workspace(root) {
            view.update(cx, |view, cx| view.shutdown(cx));
        }
        if let Some(popup) = root.qr_generator_popup.take() {
            root.qr_generator_retiring.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
        root.floating_workspace.unmount(FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn transfer_requires_activation(&self) -> bool {
        true
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        self.pending_save.is_none()
            && self.clipboard_operation.is_none()
            && !self.editor.read(cx).has_active_composition()
    }
    fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popout)| {
            !modal
                && self.editor_rehost_ready(cx)
                && !window.has_active_prompt()
                && host == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(gesture.source)
                && current_foreground_identity() == Some(gesture.source.identity)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    gesture.visibility_revision,
                    Some(gesture.source),
                    popout,
                )
                && !root.restart_admission.is_fenced()
        })
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.rehosting
            && self.mounted(self.host, true)
            && root.qr_generator_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host && popup.native == self.native
            })
            && self.native.is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.rehosting || !self.editor_rehost_ready(cx)
    }
    fn close_observer_current(
        root: &RootWindow,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        root.qr_generator_view
            .as_ref()
            .is_some_and(|view| view.read(cx).mounted(id, true))
            && root
                .qr_generator_popup
                .as_ref()
                .is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced() || self.root.upgrade().is_none()
    }
    fn receipt(&self) -> MountReceipt {
        self.mount_receipt.clone()
    }
    fn begin_editor_transfer(
        &mut self,
        source: &MountReceipt,
        _: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if !self.accepts_mount(source)
            || !self.rehosting
            || self.editor_transfer.is_some()
            || self.fenced()
            || !self.editor_rehost_ready(cx)
        {
            return Err("The QR editor changed before its move began.".into());
        }
        self.editor_transfer = Some(EditorTransfer {
            source: source.clone(),
            editor: self.editor.clone(),
            prepared: None,
        });
        Ok(Some(source.generation()))
    }

    fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        _: bool,
        _: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = self.editor.clone();
        let state = self.transfer_for_destination(ticket, source, destination, window)?;
        let prepared = state
            .editor
            .read(cx)
            .preflight_transfer_to(target.read(cx))
            .map_err(|_| "Could not prepare the QR editor for transfer.")?;
        state.prepared = Some((destination.clone(), prepared));
        Ok(())
    }

    fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.popout != popout || self.native != native {
            return Err("The QR editor destination changed.".into());
        }
        let target = self.editor.clone();
        let state = self.transfer_for_destination(ticket, source, destination, window)?;
        let (_, prepared) = state
            .prepared
            .take()
            .filter(|(receipt, _)| receipt.matches(destination))
            .ok_or("The current QR editor destination was not prepared.")?;
        let validated = state
            .editor
            .read(cx)
            .validate_transfer_to(target.read(cx), prepared)
            .map_err(|_| "The QR editor changed before transfer.")?;
        state
            .editor
            .update(cx, |input, cx| {
                target.update(cx, |editor, cx| {
                    editor.apply_prevalidated_transfer_from(input, validated, cx)
                })
            })
            .map_err(|_| "Could not transfer QR editor history.")?;
        self.editor_transfer = None;
        Ok(())
    }

    fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        restored: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_editor_transfer(
            ticket,
            source,
            restored,
            self.popout,
            self.native,
            window,
            cx,
        )?;
        self.commit_editor_transfer(
            ticket,
            source,
            restored,
            self.popout,
            self.native,
            window,
            cx,
        )
    }

    fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        _: bool,
        _: Option<NativeWindow>,
        _: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.restore_editor_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }

    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &MountReceipt) {
        if self
            .editor_transfer
            .as_ref()
            .is_some_and(|state| transfer_matches(ticket, source, &state.source))
        {
            self.editor_transfer = None;
        }
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.host == id && self.popout == popout && self.is_current(self.mount)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Rollback also starts from the retained original, never from the uncommitted destination.
        let editor = self
            .editor_transfer
            .as_ref()
            .map_or(&self.editor, |state| &state.editor)
            .read(cx);
        let value = editor.value().to_string();
        self.revoke_save();
        self.mount_receipt = self.mount_owner.attach();
        self.mount = mount_identity(&self.mount_receipt);
        self.host = host.window_id();
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.replace_editor(&value, window, cx);
        cx.notify();
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        if value { self.jump = None; }
        self.rehosting = value;
        if !value {
            self.transfer_source = None;
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.host_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if value.is_some() {
            self.host_error = value;
        }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.close(self.mount);
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}

impl RootWindow {
    pub(super) fn close_issued_qr(
        &mut self,
        id: gpui::EntityId,
        issued: Invocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.qr_generator_view.as_ref().is_some_and(|entity| {
            entity.entity_id() == id && entity.read(cx).accepts_action(issued, window)
        }) {
            self.close_qr_generator(id, issued.mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn sync_qr_generator_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let state = self.qr_generator_view.as_ref()?.read(cx);
        if !state.is_attached(state.mount) || self.root_window?.window_id() != state.host {
            return None;
        }
        let mount = state.mount;
        if !self.floating_workspace.is_mounted(FLOATING_KEY, mount) {
            self.floating_workspace.mount_at_initial_position(
                FLOATING_KEY,
                mount,
                Some(INITIAL_POSITION),
            );
        }
        Some(mount)
    }

    pub(in crate::gpui_frontend) fn blocks_qr_root_close(&self, cx: &App) -> bool {
        self.qr_generator_view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            state.open && state.close_blocked(cx)
        }) || self
            .qr_generator_retiring
            .iter()
            .any(|item| item.native_window.is_none_or(native_window_is_valid))
    }

    pub(in crate::gpui_frontend) fn reopen_qr_popup(
        &mut self,
        initial: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blocks_qr_root_close(cx) || window.has_active_prompt() {
            return true;
        }
        if self.qr_generator_popup.is_none() {
            return false;
        }
        let initial = initial.map(str::to_owned);
        let query = self.query.read(cx).value().to_string();
        let generation = self.launcher_results.generation;
        let epoch = self.search_command_epoch;
        let invocation = self
            .qr_generator_view
            .as_ref()
            .map(|view| view.read(cx).invocation);
        let accepted = self.reveal_hosted_popup_if::<QrGeneratorView>(
            window,
            cx,
            move |root, cx| {
                root.launcher_results.generation == generation
                    && epoch == root.search_command_epoch
                    && root.query.read(cx).value().as_str() == query
                    && !root
                        .plugin_membership_pending
                        .is_some_and(|plugin| plugin.id() == "qr")
                    && !root.pending_search_save.pending_for("qr")
                    && root
                        .enabled_plugins
                        .as_ref()
                        .is_none_or(|plugins| plugins.contains("qr"))
                    && multi_launcher::settings::provider_search_capability_enabled(
                        root.enabled_capabilities.as_ref(),
                        "qr",
                    )
            },
            move |view, window, cx| {
                if Some(view.invocation) == invocation
                    && view.ready_to_move(cx)
                    && !window.has_active_prompt()
                {
                    view.reset_fresh(initial.as_deref(), window, cx);
                }
            },
        );
        if !accepted {
            self.launcher_search_error = Some(
                "QR Generator could not be activated. Restore its window and try again.".into(),
            );
            cx.notify();
        }
        true
    }

    pub(in crate::gpui_frontend) fn restore_qr_presentation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !UtilityToolKey::parse(QrGeneratorView::KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            })
        {
            return;
        }
        let Some(view) = self.qr_generator_view.as_ref() else {
            return;
        };
        let receipt = view.read(cx).mount_receipt.clone();
        let weak = view.downgrade();
        window.defer(cx, move |window, app| {
            if receipt.is_current() {
                let _ = weak.update(app, |view, cx| {
                    if view.accepts_mount(&receipt) && !view.popout && view.owns_focus(window, cx) {
                        view.request_rehost(window, cx);
                    }
                });
            }
        });
    }

    pub(in crate::gpui_frontend) fn close_qr_popup(
        &mut self,
        id: gpui::EntityId,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            return true;
        }
        let Some(entity) = self
            .qr_generator_view
            .as_ref()
            .filter(|view| view.entity_id() == id)
        else {
            return true;
        };
        let view = entity.read(cx);
        if !view.is_current(mount)
            || view.host != window.window_handle().window_id()
            || view.close_blocked(cx)
        {
            return true;
        }
        if !view.popout {
            return false;
        }
        if view.host_tracked(self, mount)
            && view.native.is_some_and(|native| {
                checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
            })
        {
            self.drain_host_geometry::<QrGeneratorView>(cx, false);
            window.remove_window();
        }
        true
    }

    pub(in crate::gpui_frontend) fn qr_result_host_current(
        &self,
        id: gpui::EntityId,
        mount: MountIdentity,
        host: AnyWindowHandle,
        native: NativeWindow,
        cx: &App,
    ) -> bool {
        let Some(entity) = self
            .qr_generator_view
            .as_ref()
            .filter(|view| view.entity_id() == id)
        else {
            return false;
        };
        let view = entity.read(cx);
        if view.rehosting
            || !view.is_current(mount)
            || view.native != Some(native)
            || view.host != host.window_id()
        {
            return false;
        }
        if view.popout {
            view.host_tracked(self, mount)
        } else {
            self.qr_generator_popup.is_none()
                && self.root_window == Some(host)
                && self.native_window == Some(native)
                && self.floating_workspace.is_mounted(FLOATING_KEY, mount)
        }
    }

    pub(in crate::gpui_frontend) fn qr_popup_owner_current(
        &self,
        id: gpui::EntityId,
        mount: MountIdentity,
        host: AnyWindowHandle,
        native: NativeWindow,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.qr_generator_popup.is_some()
            && self.qr_result_host_current(id, mount, host, native, cx)
            && host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && !self.restart_admission.is_fenced()
            && checked_native_window(window).ok().flatten() == Some(native)
            && json_utility::native_host_current(
                &self.root_visibility,
                revision,
                Some(native),
                true,
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn qr_invocation_rejects_old_callbacks_even_when_popup_mount_is_retained() {
        use super::{Invocation, mount_identity, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let popup = mount_identity(&owner.attach());
        let issued = Invocation {
            mount: popup,
            serial: 7,
        };
        assert!(issued.matches(popup, 7));
        assert!(!issued.matches(popup, 8));
        assert!(!issued.matches(mount_identity(&owner.attach()), 7));
    }

    #[test]
    fn qr_editor_move_requires_original_mount_and_ticket_through_rollback() {
        use super::{transfer_matches, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let source = owner.attach();
        let ticket = Some(source.generation());
        let destination = owner.attach();
        let restored = owner.attach();
        assert!(transfer_matches(ticket, &source, &source));
        assert!(!transfer_matches(ticket, &source, &destination));
        assert!(!transfer_matches(ticket, &source, &restored));
        assert!(!transfer_matches(
            Some(restored.generation()),
            &source,
            &source
        ));
        assert!(!transfer_matches(
            ticket,
            &source,
            &MountOwner::default().attach()
        ));
    }

    #[test]
    fn qr_editor_changed_destination_refuses_transfer_and_rollback_keeps_reversed_selection() {
        use super::gpui::AppContext as _;
        use super::{Context, IntoElement, Render, Window, WindowOptions, div, new_editor};
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx: &mut Context<Host>| {
                    let text = "β\neditor";
                    let source = new_editor(text, window, cx);
                    source.update(cx, |editor, cx| {
                        editor.set_selected_range_with_direction(0..3, true, cx)
                    });
                    let candidate = new_editor(text, window, cx);
                    let receipt = source
                        .read(cx)
                        .preflight_transfer_to(candidate.read(cx))
                        .unwrap();
                    candidate.update(cx, |editor, cx| editor.set_value("changed", window, cx));
                    assert!(
                        source
                            .read(cx)
                            .validate_transfer_to(candidate.read(cx), receipt)
                            .is_err()
                    );
                    let restored = new_editor(text, window, cx);
                    let receipt = source
                        .read(cx)
                        .preflight_transfer_to(restored.read(cx))
                        .unwrap();
                    let transfer = source
                        .read(cx)
                        .validate_transfer_to(restored.read(cx), receipt)
                        .unwrap();
                    source.update(cx, |editor, cx| {
                        restored
                            .update(cx, |target, cx| {
                                target.apply_prevalidated_transfer_from(editor, transfer, cx)
                            })
                            .unwrap();
                    });
                    assert_eq!(restored.read(cx).value().as_str(), text);
                    assert_eq!(restored.read(cx).selected_range(), 0..3);
                    assert!(restored.read(cx).is_selection_reversed());
                    Host
                })
            })
            .unwrap()
        });
    }

    #[test]
    fn qr_transfer_requires_live_idle_mount_and_committed_input() {
        use super::transfer_ready;
        assert!(transfer_ready(true, false, false, false, false));
        for mask in 1..32 {
            assert!(!transfer_ready(
                mask & 1 == 0,
                mask & 2 != 0,
                mask & 4 != 0,
                mask & 8 != 0,
                mask & 16 != 0
            ));
        }
    }
}
