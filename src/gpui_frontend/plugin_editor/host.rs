//! Checked native hosting for the retained Plugin Settings editor.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};

pub(in crate::gpui_frontend) const KEY: &str = "plugin-settings";

#[derive(Clone)]
struct Source {
    mount: utility_mount::MountReceipt,
    window: WindowId,
    native: NativeWindow,
    popout: bool,
    revision: u64,
}

#[derive(Clone, Copy)]
pub(super) enum FocusTarget {
    Panel,
    Resize,
    Filter,
    Reload,
    Exact,
    InitialExact,
}

pub(super) struct Transition {
    ticket: u64,
    source: Source,
    popout: bool,
    focus: FocusTarget,
    prepared: Option<Destination>,
    accepted_revision: Option<u64>,
}

struct Destination {
    mount: utility_mount::MountReceipt,
    window: WindowId,
    native: NativeWindow,
    inputs: PreparedInputs,
    scroll: ScrollHandle,
}

struct PreparedInputs {
    source: Entity<InputState>,
    destination: Entity<InputState>,
    receipt: InputTransferReceipt,
}

impl PreparedInputs {
    fn new(source: Entity<InputState>, window: &mut Window, cx: &mut App) -> Result<Self, String> {
        let value = source.read(cx).value();
        let readonly = source.read(cx).presentation().is_readonly();
        let destination = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder("Filter plugins")
                .default_value(value);
            input.set_readonly(readonly, cx);
            input
        });
        let receipt = source
            .read(cx)
            .preflight_transfer_to(destination.read(cx))
            .map_err(input_error)?;
        Ok(Self {
            source,
            destination,
            receipt,
        })
    }

    fn commit(self, cx: &mut App) -> Result<Entity<InputState>, String> {
        let receipt = self
            .source
            .read(cx)
            .validate_transfer_to(self.destination.read(cx), self.receipt)
            .map_err(input_error)?;
        transfer_pair(&self.source, &self.destination, receipt, cx)?;
        Ok(self.destination)
    }
}

fn transfer_pair(
    source: &Entity<InputState>,
    destination: &Entity<InputState>,
    receipt: ValidatedInputTransfer,
    cx: &mut App,
) -> Result<(), String> {
    source
        .update(cx, |source, cx| {
            destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, receipt, cx)
            })
        })
        .map_err(input_error)
}

fn input_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish the active field composition before changing windows."
        }
        TextareaTransferError::NonPlainTextContent => {
            "The Plugin Settings filter cannot be moved to the other window."
        }
        TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
            "The Plugin Settings filter changed before the new window was ready. Try again."
        }
    }
    .into()
}

const SUPERSEDED: &str = "The Plugin Settings window transition was superseded.";

impl PluginEditorView {
    pub(super) fn rebind_closed_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = window.window_handle();
        let native = checked_native_window(window).ok().flatten();
        if self.host.window_id() == host.window_id() && self.native == native {
            return;
        }
        let filter = PreparedInputs::new(self.filter.clone(), window, cx)
            .and_then(|prepared| prepared.commit(cx))
            .unwrap_or_else(|error| {
                tracing::debug!(%error, "retaining Plugin Settings filter text after its window closed");
                let value = self.filter.read(cx).value();
                cx.new(|cx| InputState::new(window, cx).placeholder("Filter plugins").default_value(value))
            });
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.reload_focus = cx.focus_handle();
        self.replace_host(self.mount.clone(), host, native, filter, window, cx);
        self.popout = false;
    }

    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.popout {
            self.close(plugin_mount_identity(&self.mount), window, cx);
            return;
        }
        self.request_popup_close(window, cx, |_| {});
    }

    pub(super) fn request_popup_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_closed: impl FnOnce(&mut App) + 'static,
    ) {
        if !self.popout || !self.current_window(window) || window.has_active_prompt() || window.has_active_dialog(cx) {
            return;
        }
        let id = window.window_handle().window_id();
        let receipt = self.mount.clone();
        let view = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let approved = view
                .update(app, |view, cx| {
                    if !receipt.matches(&view.mount)
                        || !view.current_window(window)
                        || window.has_active_prompt()
                        || window.has_active_dialog(cx)
                        || !view.native_close_current(id, cx)
                    {
                        return false;
                    }
                    let _ = view
                        .root
                        .update(cx, |root, cx| root.drain_plugin_editor_geometry(cx, true));
                    view.shutdown_host(cx);
                    true
                })
                .unwrap_or(false);
            if approved {
                window.remove_window();
                on_closed(app);
            }
        });
    }

    pub(in crate::gpui_frontend) fn native_close_current(&self, id: WindowId, cx: &App) -> bool {
        self.mounted(id, true)
            && !self.native_pending(cx)
            && self.native.is_some_and(|native| {
                native_window_is_valid(native)
                    && self
                        .root
                        .upgrade()
                        .is_some_and(|root| self.tracked_host(root.read(cx), id, native, true))
            })
    }

    pub(in crate::gpui_frontend) fn finish_host_change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_window(window)
            || !window.is_window_active()
            || self
                .native
                .is_none_or(|native| current_foreground_identity() != Some(native.identity))
            || window.has_active_dialog(cx)
        {
            return;
        }
        if self.transfer_focus.is_some() || !self.owns_focus(window, cx) {
            self.restore_transfer_focus(window, cx);
        }
        if self.membership.is_none() && self.status.is_none() {
            self.load_membership(window, cx);
        }
    }

    pub(super) fn native_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_rehost(!self.popout, window, cx);
    }

    pub(in crate::gpui_frontend) fn request_rehost(
        &mut self,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.native_pending(cx)
            || !self.current_window(window)
            || popout == self.popout
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            return false;
        }
        if self.filter.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) {
            self.set_host_error(
                Some(input_error(TextareaTransferError::CompositionActive)),
                cx,
            );
            return false;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return false;
        };
        let root = root.read(cx);
        let revision = root
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if root.restart_admission.is_fenced()
            || current_foreground_identity() != Some(native.identity)
            || !self.tracked_host(root, self.host.window_id(), native, self.popout)
            || if self.popout {
                !checked_hash_popup_visible(native)
            } else {
                !json_utility::native_host_current(
                    &root.root_visibility,
                    revision,
                    Some(native),
                    false,
                )
            }
        {
            return false;
        }
        let focus = self.capture_transfer_focus(window, cx);
        // The opening receipt is retired as soon as request_rehost returns.
        // Only this automatic transition may carry an as-yet undelivered target.
        let focus = if popout && matches!(focus, FocusTarget::Filter)
            && self.exact_reveal.as_ref().is_some_and(|reveal| can_transfer_initial_reveal(
                reveal.source, (self.session, self.request), reveal.delivered,
                root.plugin_editor_initial_entry_pending(self.floating_mount()),
                reveal.filter_before_reveal.as_str(), self.filter.read(cx).value().as_str(),
            ))
        {
            FocusTarget::InitialExact
        } else { focus };
        let mount = self.mount.clone();
        self.transition_generation = self.transition_generation.wrapping_add(1).max(1);
        self.transition = Some(Transition {
            ticket: self.transition_generation,
            source: Source {
                mount: mount.clone(),
                window: self.host.window_id(),
                native,
                popout: self.popout,
                revision,
            },
            popout,
            focus,
            prepared: None,
            accepted_revision: None,
        });
        self.jump = None;
        self.rehosting = true;
        let root = self.root.clone();
        let editor = cx.entity_id();
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized: true,
            visibility_revision: revision,
        };
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.plugin_editor.as_ref().is_some_and(|view| {
                    view.entity_id() == editor && view.read(cx).mount.matches(&mount)
                }) {
                    root.start_plugin_editor_rehost(popout, gesture, mount, cx);
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn capture_transfer_focus(&self, window: &Window, cx: &App) -> FocusTarget {
        if self.resize_focus.is_focused(window) {
            FocusTarget::Resize
        } else if self.reload_focus.is_focused(window) {
            FocusTarget::Reload
        } else if self.filter.focus_handle(cx).is_focused(window) {
            FocusTarget::Filter
        } else if self.exact_reveal_focused(window, cx) {
            FocusTarget::Exact
        } else {
            FocusTarget::Panel
        }
    }

    pub(in crate::gpui_frontend) fn restore_transfer_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self
            .transfer_focus
            .take()
            .or_else(|| self.transition.as_ref().map(|active| active.focus));
        match focus {
            Some(FocusTarget::Exact | FocusTarget::InitialExact) => {
                self.focus_host(window, cx);
                if let Some(reveal) = &mut self.exact_reveal
                    && reveal.delivered == matches!(focus, Some(FocusTarget::Exact))
                    && reveal.source == (self.session, self.request)
                    && reveal.filter_before_reveal == self.filter.read(cx).value()
                {
                    // A new handle invalidates source callbacks. The destination's
                    // render computes its own row and checks host, focus and membership.
                    reveal.focus = cx.focus_handle();
                    reveal.delivered = false;
                    cx.notify();
                }
            }
            Some(FocusTarget::Filter) => {
                let handle = self.filter.focus_handle(cx);
                handle.focus(window, cx);
            }
            Some(FocusTarget::Reload) => self.reload_focus.focus(window, cx),
            Some(FocusTarget::Resize) if !self.popout => self.resize_focus.focus(window, cx),
            _ => self.focus_host(window, cx),
        }
    }

    pub(super) fn tracked_host(
        &self,
        root: &RootWindow,
        id: WindowId,
        native: NativeWindow,
        popout: bool,
    ) -> bool {
        if popout {
            root.plugin_editor_popup
                .as_ref()
                .is_some_and(|popup| popup.window.window_id() == id && popup.native == Some(native))
        } else {
            root.root_window
                .is_some_and(|window| window.window_id() == id)
                && root.native_window == Some(native)
        }
    }

    pub(in crate::gpui_frontend) fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        modal: bool,
    ) -> bool {
        self.transition.as_ref().is_some_and(|active| {
            let source = &active.source;
            self.prepared_current(active)
                && !modal
                && !source.popout
                && source.window == window.window_handle().window_id()
                && window.is_window_active()
                && self.tracked_host(root, source.window, source.native, source.popout)
                && current_foreground_identity() == Some(source.native.identity)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    source.revision,
                    Some(source.native),
                    false,
                )
        })
    }

    pub(in crate::gpui_frontend) fn transfer_commit_current(&self, root: &RootWindow) -> bool {
        self.transition.as_ref().is_some_and(|active| {
            let source = &active.source;
            self.prepared_current(active)
                && active.popout
                && !source.popout
                && self.tracked_host(root, source.window, source.native, false)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    source.revision,
                    Some(source.native),
                    false,
                )
                && active.prepared.as_ref().is_some_and(|destination| {
                    self.tracked_host(root, destination.window, destination.native, true)
                        && checked_hash_popup_visible(destination.native)
                        && current_foreground_identity() == Some(destination.native.identity)
                })
        })
    }

    pub(in crate::gpui_frontend) fn begin_native_transfer(
        &self,
        source: &utility_mount::MountReceipt,
        popout: bool,
    ) -> Result<Option<u64>, String> {
        self.transition
            .as_ref()
            .filter(|active| {
                self.open
                    && self.rehosting
                    && !self.host_operation_pending()
                    && active.popout == popout
                    && source.is_current()
                    && source.matches(&self.mount)
                    && source.matches(&active.source.mount)
            })
            .map(|active| Some(active.ticket))
            .ok_or_else(|| SUPERSEDED.into())
    }

    pub(in crate::gpui_frontend) fn replace_native_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        // Keep the old editors and their subscriptions until commit or rollback.
        self.mount = self.mount_owner.attach();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.reload_focus = cx.focus_handle();
    }

    pub(in crate::gpui_frontend) fn prepare_native_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = window.window_handle().window_id();
        let actual = checked_native_window(window)?;
        let native = native
            .filter(|native| Some(*native) == actual && Some(*native) == self.native)
            .ok_or("Could not check the destination Plugin Settings window.")?;
        if !self.mounted(id, popout)
            || window.has_active_dialog(cx)
            || !destination.matches(&self.mount)
            || !self.transition.as_ref().is_some_and(|active| {
                Some(active.ticket) == ticket
                    && active.source.mount.matches(source)
                    && active.popout == popout
            })
        {
            return Err(SUPERSEDED.into());
        }
        let inputs = PreparedInputs::new(self.filter.clone(), window, cx)?;
        let scroll = ScrollHandle::new();
        scroll.set_offset(self.scroll.offset());
        if let Some(active) = &mut self.transition {
            active.prepared = Some(Destination {
                mount: destination.clone(),
                window: id,
                native,
                inputs,
                scroll,
            });
        }
        Ok(())
    }

    fn prepared_current(&self, active: &Transition) -> bool {
        self.open
            && self.rehosting
            && !self.host_operation_pending()
            && active.ticket == self.transition_generation
            && active.popout == self.popout
            && active.prepared.as_ref().is_some_and(|destination| {
                destination.mount.is_current()
                    && destination.mount.matches(&self.mount)
                    && destination.window == self.host.window_id()
                    && Some(destination.native) == self.native
            })
    }

    pub(in crate::gpui_frontend) fn record_dock_revision(&mut self, revision: u64) {
        if revision != 0
            && self
                .transition
                .as_ref()
                .is_some_and(|active| !active.popout && self.prepared_current(active))
            && let Some(active) = &mut self.transition
        {
            active.accepted_revision = Some(revision);
        }
    }

    pub(in crate::gpui_frontend) fn dock_destination_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.mount.matches(receipt)
            && self.mounted(window, false)
            && self
                .transition
                .as_ref()
                .is_some_and(|active| !active.popout && self.prepared_current(active))
    }

    pub(in crate::gpui_frontend) fn focus_dock_frame(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn commit_native_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(active) = self.transition.as_ref() else {
            return Err(SUPERSEDED.into());
        };
        let native = native
            .filter(|native| Some(*native) == self.native)
            .ok_or("Could not check the destination Plugin Settings window.")?;
        if !self.prepared_current(active)
            || Some(active.ticket) != ticket
            || !active.source.mount.matches(source)
            || !destination.matches(&self.mount)
            || popout != active.popout
            || window.window_handle().window_id() != self.host.window_id()
            || checked_native_window(window)? != Some(native)
            || window.has_active_dialog(cx)
        {
            return Err(SUPERSEDED.into());
        }
        let root = self.root.upgrade().ok_or("The launcher is unavailable.")?;
        let root = root.read(cx);
        let authorized = if popout {
            self.transfer_commit_current(root)
        } else {
            let revision = root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire);
            active.accepted_revision == Some(revision)
                && revision != 0
                && self.tracked_host(root, self.host.window_id(), native, false)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    revision,
                    Some(native),
                    false,
                )
                && current_foreground_identity() == Some(native.identity)
        };
        if !authorized {
            return Err("The new Plugin Settings window did not become active.".into());
        }
        self.apply_prepared(window, cx)
    }

    fn apply_prepared(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let active = self.transition.as_mut().ok_or(SUPERSEDED)?;
        let destination = active.prepared.take().ok_or(SUPERSEDED)?;
        let focus = active.focus;
        let filter = destination.inputs.commit(cx)?;
        self.replace_host(
            destination.mount,
            self.host,
            Some(destination.native),
            filter,
            window,
            cx,
        );
        self.scroll = destination.scroll;
        if !matches!(focus, FocusTarget::Exact | FocusTarget::InitialExact) {
            self.exact_reveal = None;
        }
        self.transfer_focus = Some(focus);
        self.transition = None;
        Ok(())
    }

    pub(in crate::gpui_frontend) fn restore_native_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let active = self.transition.as_ref().ok_or(SUPERSEDED)?;
        if Some(active.ticket) != ticket
            || !active.source.mount.matches(source)
            || !restored.matches(&self.mount)
            || !restored.is_current()
            || active.source.window != window.window_handle().window_id()
            || checked_native_window(window)? != Some(active.source.native)
        {
            return Err(SUPERSEDED.into());
        }
        self.transfer_focus = Some(active.focus);
        self.transition = None;
        if !self.popout {
            self.remount_attached(window, cx);
        }
        Ok(())
    }

    pub(in crate::gpui_frontend) fn recover_lost_native_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        recovered: &utility_mount::MountReceipt,
        lost: bool,
        source_native: Option<NativeWindow>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !lost
            || !source_native.is_some_and(|native| !native_window_is_valid(native))
            || !self
                .transition
                .as_ref()
                .is_some_and(|active| Some(active.source.native) == source_native)
        {
            return Ok(false);
        }
        self.prepare_native_transfer(ticket, source, recovered, false, native, window, cx)?;
        self.apply_prepared(window, cx)?;
        self.remount_attached(window, cx);
        Ok(true)
    }

    fn remount_attached(&self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let receipt = self.mount.clone();
        let mount = plugin_mount_identity(&self.mount);
        let native = self.native;
        let window_id = self.host.window_id();
        let editor = cx.entity_id();
        let view = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let mounted = root
                .update(app, |root, cx| {
                    if !receipt.is_current()
                        || root.native_window != native
                        || !root
                            .root_window
                            .is_some_and(|window| window.window_id() == window_id)
                        || !root
                            .plugin_editor
                            .as_ref()
                            .is_some_and(|view| view.entity_id() == editor)
                    {
                        return false;
                    }
                    root.floating_workspace
                        .mount_preserving_focus(FLOATING_KEY, mount);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if mounted
                && native
                    .is_some_and(|native| current_foreground_identity() == Some(native.identity))
                && !window.has_active_dialog(app)
            {
                let _ = view.update(app, |view, cx| view.restore_transfer_focus(window, cx));
            }
        });
    }

    pub(in crate::gpui_frontend) fn cancel_native_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self.transition.as_ref().is_some_and(|active| {
            Some(active.ticket) == ticket && active.source.mount.matches(source)
        }) {
            self.transition = None;
        }
    }

    fn recover_unexpected_loss(
        &mut self,
        host: AnyWindowHandle,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.open
            || !self.popout
            || self.native_pending(cx)
            || !self.mount.is_current()
            || self.native.is_none_or(native_window_is_valid)
            || host.window_id() != window.window_handle().window_id()
            || checked_native_window(window)? != Some(native)
        {
            return Err(SUPERSEDED.into());
        }
        let old_offset = self.scroll.offset();
        let filter = PreparedInputs::new(self.filter.clone(), window, cx)?.commit(cx)?;
        self.replace_native_mount(host, Some(native), cx);
        self.replace_host(self.mount.clone(), host, Some(native), filter, window, cx);
        self.scroll = ScrollHandle::new();
        self.scroll.set_offset(old_offset);
        self.popout = false;
        self.remount_attached(window, cx);
        self.set_host_error(Some("The native Plugin Settings window closed unexpectedly. The form is attached again.".into()), cx);
        Ok(())
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn recover_plugin_editor_popup(&mut self, cx: &mut Context<Self>) {
        let (Some(view), Some(host), Some(native)) = (
            self.plugin_editor.clone(),
            self.root_window,
            self.native_window,
        ) else {
            return;
        };
        if self.restart_admission.is_fenced() || self.plugin_editor_popup.is_some() {
            return;
        }
        view.update(cx, |editor, cx| {
            if editor.open
                && editor.popout
                && !editor.rehosting
                && editor
                    .native
                    .is_some_and(|native| !native_window_is_valid(native))
            {
                editor.membership_review = None;
                editor.revoke_membership();
                cx.notify();
            }
        });
        let editor = view.read(cx);
        if editor.native_pending(cx)
            || !editor.popout
            || !editor.open
            || editor.native.is_none_or(native_window_is_valid)
        {
            return;
        }
        let receipt = editor.mount.clone();
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let current = root
                .update(cx, |root, cx| {
                    !root.restart_admission.is_fenced()
                        && root.plugin_editor_popup.is_none()
                        && root
                            .plugin_editor
                            .as_ref()
                            .is_some_and(|editor| editor.entity_id() == view.entity_id())
                        && receipt.matches(&view.read(cx).mount)
                        && root.native_window == Some(native)
                })
                .unwrap_or(false);
            if current {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if let Err(error) = view.recover_unexpected_loss(host, native, window, cx) {
                        view.set_host_error(Some(error), cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(in crate::gpui_frontend) fn reveal_plugin_editor_popup(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(popup), Some(root_native)) = (
            self.plugin_editor.clone(),
            &self.plugin_editor_popup,
            self.native_window,
        ) else {
            return;
        };
        let Some(native) = popup.native else { return };
        let host = popup.window;
        let root_window = window.window_handle().window_id();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let source_current = move |root: &RootWindow| {
            root.root_window
                .is_some_and(|window| window.window_id() == root_window)
                && root.native_window == Some(root_native)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    revision,
                    Some(root_native),
                    false,
                )
                && current_foreground_identity() == Some(root_native.identity)
        };
        if !source_current(self)
            || checked_native_window(window).ok().flatten() != Some(root_native)
        {
            return;
        }
        let receipt = view.read(cx).mount.clone();
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let target_current = |root: &RootWindow, cx: &App| {
                let editor = view.read(cx);
                !root.restart_admission.is_fenced()
                    && root
                        .plugin_editor
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == view.entity_id())
                    && editor.tracked_host(root, host.window_id(), native, true)
                    && receipt.matches(&editor.mount)
                    && editor.mounted(host.window_id(), true)
                    && !editor.rehosting
            };
            if !root
                .update(cx, |root, cx| {
                    source_current(root) && target_current(root, cx)
                })
                .unwrap_or(false)
                || !native_window_is_valid(native)
                || set_native_window_visible(native, true).is_err()
                || !root
                    .update(cx, |root, cx| {
                        source_current(root) && target_current(root, cx)
                    })
                    .unwrap_or(false)
                || activate_native_window(native).is_err()
                || current_foreground_identity() != Some(native.identity)
                || !root
                    .update(cx, |root, cx| target_current(root, cx))
                    .unwrap_or(false)
            {
                return;
            }
            let _ = update_kit_window_content(host, &view, cx, |editor, window, cx| {
                if receipt.is_current()
                    && receipt.matches(&editor.mount)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && !window.has_active_dialog(cx)
                {
                    editor.focus_host(window, cx);
                }
            });
        })
        .detach();
    }
}
