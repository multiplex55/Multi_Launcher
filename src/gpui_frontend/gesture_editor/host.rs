//! Checked editor and native window transitions for Mouse Gestures.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};

pub(in crate::gpui_frontend) const KEY: &str = "mouse-gestures";
const INPUT_COUNT: usize = 7;
type Inputs = [Entity<InputState>; INPUT_COUNT];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolFocus {
    Panel,
    Input(usize),
    RowEnabled(CatalogRow),
    Title,
    Collapse,
    Close,
    Resize,
}

pub(super) struct Transition {
    ticket: u64,
    source: GestureHostReceipt,
    target_popout: bool,
    focus: ToolFocus,
    prepared: Option<Destination>,
    accepted_revision: Option<u64>,
}

struct Destination {
    mount: utility_mount::MountReceipt,
    window: WindowId,
    native: NativeWindow,
    editors: EditorTransfer,
    scroll: ScrollHandle,
}

struct InputPair<T> {
    source: Entity<InputState>,
    destination: Entity<InputState>,
    receipt: T,
}

struct EditorTransfer {
    inputs: Inputs,
    pairs: [InputPair<InputTransferReceipt>; INPUT_COUNT],
}

pub(super) fn input_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish the active Mouse Gestures field composition before changing windows."
        }
        TextareaTransferError::NonPlainTextContent => {
            "A Mouse Gestures field cannot be moved to the other window."
        }
        TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
            "A Mouse Gestures field changed while preparing the other window. Try again."
        }
    }
    .into()
}

fn prepare_inputs(source: &Inputs, window: &mut Window, cx: &mut App) -> Inputs {
    std::array::from_fn(|index| {
        let old = source[index].read(cx);
        let value = old.value();
        let presentation = old.presentation();
        cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder(presentation.placeholder().clone())
                .default_value(value);
            input.set_readonly(presentation.is_readonly(), cx);
            input
        })
    })
}

impl EditorTransfer {
    fn prepare(source: Inputs, inputs: Inputs, cx: &App) -> Result<Self, String> {
        let mut pairs = Vec::with_capacity(INPUT_COUNT);
        for (source, destination) in source.into_iter().zip(&inputs) {
            let receipt = source
                .read(cx)
                .preflight_transfer_to(&destination.read(cx))
                .map_err(input_error)?;
            pairs.push(InputPair {
                source,
                destination: destination.clone(),
                receipt,
            });
        }
        let pairs = pairs
            .try_into()
            .map_err(|_| "Mouse Gestures input inventory is incomplete.")?;
        Ok(Self { inputs, pairs })
    }

    fn apply(self, cx: &mut App) -> Result<Inputs, String> {
        let mut validated = Vec::with_capacity(INPUT_COUNT);
        for InputPair {
            source,
            destination,
            receipt,
        } in self.pairs
        {
            let receipt = source
                .read(cx)
                .validate_transfer_to(&destination.read(cx), receipt)
                .map_err(input_error)?;
            validated.push(InputPair {
                source,
                destination,
                receipt,
            });
        }

        // A stale input receipt must never leave a partially transferred editor.
        let mut applied: Vec<(Entity<InputState>, Entity<InputState>)> =
            Vec::with_capacity(INPUT_COUNT);
        for InputPair {
            source,
            destination,
            receipt,
        } in validated
        {
            if let Err(error) = apply_pair(&source, &destination, receipt, cx) {
                for (source, destination) in applied.into_iter().rev() {
                    let rollback = destination
                        .read(cx)
                        .preflight_transfer_to(&source.read(cx))
                        .and_then(|receipt| {
                            destination
                                .read(cx)
                                .validate_transfer_to(&source.read(cx), receipt)
                        })
                        .map_err(input_error)
                        .and_then(|receipt| apply_pair(&destination, &source, receipt, cx));
                    if let Err(rollback) = rollback {
                        return Err(format!(
                            "{error} Restoring the previous editor also failed: {rollback}"
                        ));
                    }
                }
                return Err(error);
            }
            applied.push((source, destination));
        }
        Ok(self.inputs)
    }
}

pub(super) fn apply_pair(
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

fn positive_dock_ack(accepted: Option<u64>, current: u64, visible: bool, foreground: bool) -> bool {
    accepted == Some(current) && current != 0 && visible && foreground
}

fn lost_host_may_recover(
    source: &GestureHostReceipt,
    current_mount: &utility_mount::MountReceipt,
    window: WindowId,
    native: Option<NativeWindow>,
    transition: u64,
    operation: Option<u64>,
    native_alive: bool,
) -> bool {
    source.popout
        && !native_alive
        && operation.is_none()
        && source.owns_window(current_mount, window, native, transition)
}

impl GestureEditor {
    fn inputs(&self) -> Inputs {
        [
            self.name.clone(),
            self.tokens.clone(),
            self.binding.clone(),
            self.query.clone(),
            self.execute_label.clone(),
            self.execute_target.clone(),
            self.execute_args.clone(),
        ]
    }

    fn install_inputs(&mut self, inputs: Inputs) {
        [
            self.name,
            self.tokens,
            self.binding,
            self.query,
            self.execute_label,
            self.execute_target,
            self.execute_args,
        ] = inputs;
    }

    fn input_is_shown(&self, index: usize) -> bool {
        if index == 0 {
            self.renaming
        } else {
            self.selected_basis.as_ref().is_some_and(|row| {
                row.dir_mode == multi_launcher::mouse_gestures::engine::DirMode::Four
            })
        }
    }

    fn focused_target(&self, window: &Window, cx: &App) -> Option<ToolFocus> {
        for (index, input) in self.inputs().iter().enumerate() {
            if input.focus_handle(cx).is_focused(window) {
                return Some(ToolFocus::Input(index));
            }
        }
        if let Some(row) = self.focused_row(window) {
            return Some(ToolFocus::RowEnabled(row));
        }
        [
            (&self.title_focus, ToolFocus::Title),
            (&self.collapse_focus, ToolFocus::Collapse),
            (&self.close_focus, ToolFocus::Close),
            (&self.resize_focus, ToolFocus::Resize),
            (&self.focus, ToolFocus::Panel),
        ]
        .into_iter()
        .find_map(|(handle, target)| handle.is_focused(window).then_some(target))
    }

    pub(super) fn observe_focus(&mut self, window: &Window, cx: &App) {
        if let Some(target) = self.focused_target(window, cx) {
            self.last_focus = target;
        }
    }

    pub(in crate::gpui_frontend) fn focus_dock_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn focus_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host.window_id() != window.window_handle().window_id()
            || checked_native_window(window).ok().flatten() != self.host_native
            || window.has_active_dialog(cx)
            || !self
                .host_native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            return;
        }
        if self.rehosting && self.transition.is_some() {
            self.focus.focus(window, cx);
            return;
        }
        let expanded = self.host_popout || !self.collapsed;
        let handle = match self.last_focus {
            ToolFocus::Input(index) if expanded && self.input_is_shown(index) => {
                self.inputs()[index].focus_handle(cx)
            }
            ToolFocus::RowEnabled(row) if expanded && self.row_focus_revision == Some(row.revision)
                && self.snapshot.as_ref().is_some_and(|snapshot| snapshot.revision == row.revision
                    && self.owner.editor_snapshot_is_current(snapshot)) => {
                self.row_enabled_focus.get(row.index).cloned().unwrap_or_else(|| self.focus.clone())
            }
            ToolFocus::Title if !self.host_popout => self.title_focus.clone(),
            ToolFocus::Collapse if !self.host_popout => self.collapse_focus.clone(),
            ToolFocus::Close if !self.host_popout => self.close_focus.clone(),
            ToolFocus::Resize if !self.host_popout && expanded => self.resize_focus.clone(),
            _ => self.focus.clone(),
        };
        handle.focus(window, cx);
    }

    pub(super) fn receipt_for(
        &self,
        native: NativeWindow,
        visibility_revision: u64,
    ) -> GestureHostReceipt {
        GestureHostReceipt {
            mount: self.mount.clone(),
            window: self.host.window_id(),
            native,
            popout: self.host_popout,
            effect_authority: self.effect_authority.clone(),
            transition: self.transition_generation,
            visibility_revision,
        }
    }

    pub(super) fn request_rehost(
        &mut self,
        target_popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if (self.busy && !self.initial_snapshot_pending)
            || self.rehosting
            || self.binding_child.is_some()
            || self.recording.is_some()
            || self.renaming
            || self.host_popout == target_popout
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        if self.inputs().iter().any(|input| {
            input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        }) {
            self.status = Some(
                "Finish the active Mouse Gestures field composition before changing windows."
                    .into(),
            );
            cx.notify();
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        if self.pending_add_open.as_ref().is_some_and(|request| {
            request.target_popup != target_popout || !request.mount.matches(&self.mount)
                || !request.origin.current(root, cx, false)
        }) { self.pending_add_open = None; }
        if self.pending_focus_open.as_ref().is_none_or(|request| {
            request.target_popup != target_popout || !request.mount.matches(&self.mount)
                || !request.origin.current(root, cx, false)
        }) { self.revoke_dashboard_focus(); }
        let Some(source_native) = self.host_native else {
            return false;
        };
        let gesture = hash_dock::Gesture {
            source: source_native,
            foreground_authorized: true,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        self.project_pending_row_in_current_host(window, cx);
        self.observe_focus(window, cx);
        let source = self.mount.clone();
        let source_host = self.receipt_for(gesture.source, gesture.visibility_revision);
        self.transition_generation = self.transition_generation.wrapping_add(1).max(1);
        self.transition = Some(Transition {
            ticket: self.transition_generation,
            source: source_host,
            target_popout,
            focus: self.last_focus,
            prepared: None,
            accepted_revision: None,
        });
        let view = cx.entity_id();
        self.rehosting = true;
        self.status = None;
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.gesture_editor.as_ref().is_some_and(|editor| {
                    editor.entity_id() == view
                        && editor.read(cx).mount.matches(&source)
                        && editor.read(cx).rehosting
                }) {
                    root.start_gesture_rehost(target_popout, gesture, source, cx);
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(in crate::gpui_frontend) fn begin_transition(
        &mut self,
        source: &utility_mount::MountReceipt,
        target_popout: bool,
    ) -> Result<Option<u64>, String> {
        self.transition
            .as_ref()
            .filter(|active| {
                self.open
                    && self.rehosting
                    && !self.operation_active()
                    && active.target_popout == target_popout
                    && source.is_current()
                    && source.matches(&self.mount)
                    && source.matches(&active.source.mount)
                    && active.ticket == self.transition_generation
            })
            .map(|active| Some(active.ticket))
            .ok_or_else(|| "Mouse Gestures is already using its current window.".into())
    }

    fn tracked_host(
        &self,
        root: &RootWindow,
        window: WindowId,
        native: NativeWindow,
        popout: bool,
    ) -> bool {
        if popout {
            root.gesture_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == window && popup.native == Some(native)
            })
        } else {
            root.root_window
                .is_some_and(|root| root.window_id() == window)
                && root.native_window == Some(native)
        }
    }

    pub(super) fn host_is_tracked(&self, root: &RootWindow, native: NativeWindow) -> bool {
        self.tracked_host(root, self.host.window_id(), native, self.host_popout)
            && (self.host_popout
                || root
                    .floating_workspace
                    .is_mounted(FLOATING_KEY, self.floating_mount_identity()))
    }

    // Initial loading only reads the retained owner's snapshot. The window may
    // still be acquiring foreground activation after a detached-host transfer.
    // Require the exact installed host and mount without granting effect authority.
    pub(super) fn initial_read_host_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        let (Some(native), Some(root)) = (self.host_native, self.root.upgrade()) else { return false; };
        let root = root.read(cx);
        self.open && !self.rehosting && self.lost_host.is_none() && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id()
            && checked_native_window(window).ok().flatten() == Some(native)
            && native_window_is_valid(native) && self.host_is_tracked(root, native)
            && root.gesture_editor.as_ref().is_some_and(|editor| editor.entity_id() == cx.entity_id())
            && !root.restart_admission.is_fenced()
    }

    pub(in crate::gpui_frontend) fn transition_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        let Some(active) = &self.transition else {
            return false;
        };
        let source = &active.source;
        !modal
            && self.rehosting
            && self.pending_add_open.as_ref().is_none_or(|request| !request.target_popup
                || request.origin.current(root, cx, false))
            && self.pending_focus_open.as_ref().is_none_or(|request| !request.target_popup
                || request.origin.current(root, cx, false))
            && !self.operation_active()
            && self.dock_or_popout_candidate(active)
            && !source.popout
            && source.window == window.window_handle().window_id()
            && window.is_window_active()
            && self.tracked_host(root, source.window, source.native, false)
            && native_current(
                &root.root_visibility,
                source.visibility_revision,
                source.native,
            )
    }

    pub(in crate::gpui_frontend) fn popout_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        let Some(active) = &self.transition else {
            return false;
        };
        let Some(prepared) = &active.prepared else {
            return false;
        };
        let source = &active.source;
        self.rehosting
            && self.pending_add_open.as_ref().is_none_or(|request| !request.target_popup
                || request.origin.current(root, cx, true))
            && self.pending_focus_open.as_ref().is_none_or(|request| !request.target_popup
                || request.origin.current(root, cx, true))
            && !self.operation_active()
            && active.target_popout
            && !source.popout
            && self.dock_or_popout_candidate(active)
            && self.tracked_host(root, source.window, source.native, false)
            && json_utility::native_host_current(
                &root.root_visibility,
                source.visibility_revision,
                Some(source.native),
                false,
            )
            && self.tracked_host(root, prepared.window, prepared.native, true)
            && native_window_is_valid(prepared.native)
            && current_foreground_identity() == Some(prepared.native.identity)
    }

    fn dock_or_popout_candidate(&self, active: &Transition) -> bool {
        active.ticket == self.transition_generation
            && active.prepared.as_ref().is_some_and(|prepared| {
                prepared.mount.is_current()
                    && prepared.mount.matches(&self.mount)
                    && prepared.window == self.host.window_id()
                    && Some(prepared.native) == self.host_native
                    && active.target_popout == self.host_popout
            })
    }

    pub(in crate::gpui_frontend) fn dock_destination_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.open
            && self.rehosting
            && self.is_mounted_in(window, false)
            && self.mount.matches(receipt)
            && self.transition.as_ref().is_some_and(|active| {
                !active.target_popout && self.dock_or_popout_candidate(active)
            })
    }

    pub(in crate::gpui_frontend) fn record_dock_ack(&mut self, revision: u64) {
        if revision != 0
            && self.dock_destination_current(&self.mount, self.host.window_id())
            && let Some(active) = self.transition.as_mut()
        {
            active.accepted_revision = Some(revision);
        }
    }

    pub(in crate::gpui_frontend) fn prepare_transition(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let actual = checked_native_window(window)?;
        let Some(native) = native.filter(|native| Some(*native) == actual) else {
            return Err("The destination Mouse Gestures window cannot be checked.".into());
        };
        let id = window.window_handle().window_id();
        let Some(active) = self.transition.as_ref() else {
            return Err("The Mouse Gestures transition was superseded.".into());
        };
        if Some(active.ticket) != ticket
            || !active.source.mount.matches(source)
            || active.target_popout != target_popout
            || !self.is_mounted_in(id, target_popout)
            || !destination.matches(&self.mount)
            || self.host_native != Some(native)
            || window.has_active_dialog(cx)
        {
            return Err("The Mouse Gestures destination changed during setup.".into());
        }
        let source_inputs = self.inputs();
        let inputs = prepare_inputs(&source_inputs, window, cx);
        let editors = EditorTransfer::prepare(source_inputs, inputs, cx)?;
        let scroll = ScrollHandle::new();
        scroll.set_offset(self.body_scroll.offset());
        if let Some(active) = self.transition.as_mut() {
            active.prepared = Some(Destination {
                mount: destination.clone(),
                window: id,
                native,
                editors,
                scroll,
            });
        }
        Ok(())
    }

    pub(in crate::gpui_frontend) fn commit_transition(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(active) = &self.transition else {
            return Err("The Mouse Gestures transition was superseded.".into());
        };
        if !self.open
            || !self.rehosting
            || self.operation_active()
            || Some(active.ticket) != ticket
            || !active.source.mount.matches(source)
            || !self.dock_or_popout_candidate(active)
            || !self.mount.matches(destination)
            || target_popout != self.host_popout
            || native != self.host_native
            || native != checked_native_window(window)?
            || window.has_active_dialog(cx)
        {
            return Err("The Mouse Gestures transition no longer owns its destination.".into());
        }
        let Some(native) = native else {
            return Err("The destination window cannot be checked.".into());
        };
        let Some(root) = self.root.upgrade() else {
            return Err("The launcher is unavailable.".into());
        };
        let root = root.read(cx);
        // Commit is synchronous with native activation. GPUI's activation
        // observer can still be pending, so use the exact foreground HWND
        // and the positive launcher acknowledgement as authority.
        if target_popout {
            if !self.popout_commit_current(root, cx) {
                return Err("The exact Mouse Gestures popout could not be activated.".into());
            }
        } else {
            let revision = root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire);
            if !self.host_is_tracked(root, native)
                || !positive_dock_ack(
                    active.accepted_revision,
                    revision,
                    json_utility::native_host_current(
                        &root.root_visibility,
                        revision,
                        Some(native),
                        false,
                    ),
                    current_foreground_identity() == Some(native.identity),
                )
            {
                return Err(
                    "The launcher did not acknowledge the Mouse Gestures Dock destination.".into(),
                );
            }
        }
        let add = self.pending_add_open.take().filter(|request| request.target_popup
            && add_transfer_source_matches(&request.mount, source, request.native, active.source.native, target_popout)
            && !self.dirty(cx) && request.origin.current(root, cx, true));
        let focus = self.pending_focus_open.take().filter(|request| request.target_popup
            && add_transfer_source_matches(&request.mount, source, request.native, active.source.native, target_popout)
            && !self.dirty(cx) && request.origin.current(root, cx, true));
        self.apply_prepared(cx)?;
        if let Some(mut request) = add {
            request.mount = self.mount.clone();
            request.native = native;
            self.pending_add_open = Some(request);
        }
        if let Some(mut request) = focus {
            request.mount = self.mount.clone();
            request.native = native;
            self.pending_focus_open = Some(request);
        }
        Ok(())
    }

    fn apply_prepared(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(active) = &mut self.transition else {
            return Err("The Mouse Gestures transition was superseded.".into());
        };
        let Some(prepared) = active.prepared.take() else {
            return Err("The destination editors are unavailable.".into());
        };
        let inputs = prepared.editors.apply(cx)?;
        let focus = active.focus;
        self.install_inputs(inputs);
        self.body_scroll = prepared.scroll;
        self.last_focus = focus;
        self.transition = None;
        self.lost_host = None;
        cx.notify();
        Ok(())
    }

    pub(in crate::gpui_frontend) fn restore_transition(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(active) = self.transition.as_ref() else {
            return Err("The Mouse Gestures rollback was superseded.".into());
        };
        if Some(active.ticket) != ticket
            || !active.source.mount.matches(source)
            || !restored.matches(&self.mount)
            || !restored.is_current()
            || active.source.window != window.window_handle().window_id()
            || Some(active.source.native) != checked_native_window(window)?
        {
            return Err("The exact original Mouse Gestures window could not be restored.".into());
        }
        self.last_focus = active.focus;
        self.transition = None;
        self.lost_host = None;
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        if !self.host_popout {
            let root = self.root.clone();
            let receipt = restored.clone();
            let mount = self.floating_mount_identity();
            let native = self.host_native;
            let id = self.host.window_id();
            let entity = cx.entity_id();
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let attached = root
                    .update(cx, |root, cx| {
                        if !receipt.is_current()
                            || root.native_window != native
                            || root.root_window.is_none_or(|host| host.window_id() != id)
                            || !root
                                .gesture_editor
                                .as_ref()
                                .is_some_and(|editor| editor.entity_id() == entity)
                        {
                            return false;
                        }
                        root.floating_workspace
                            .mount_preserving_focus(FLOATING_KEY, mount);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if attached
                    && native.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    })
                    && !window.has_active_dialog(cx)
                {
                    let _ = weak.update(cx, |view, cx| view.focus_host(window, cx));
                }
            });
        }
        cx.notify();
        Ok(())
    }

    pub(in crate::gpui_frontend) fn cancel_transition(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self.transition.as_ref().is_some_and(|active| {
            Some(active.ticket) == ticket && active.source.mount.matches(source)
        }) {
            self.transition = None;
            self.pending_add_open = None;
            self.revoke_dashboard_focus();
        }
    }

    pub(in crate::gpui_frontend) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        self.effect_authority.store(false, Ordering::Release);
        self.effect_authority = Arc::new(AtomicBool::new(true));
        self.mount = self.mount_owner.attach();
        self.host = host;
        self.host_native = native;
        self.focus = cx.focus_handle();
        self.title_focus = cx.focus_handle();
        self.close_focus = cx.focus_handle();
        self.collapse_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        if let Some(jump) = self.jump.as_mut() { jump.rebind(); }
        self.row_enabled_focus.clear();
        self.sync_row_focus(cx);
    }

    pub(in crate::gpui_frontend) fn is_mounted_in(&self, window: WindowId, popout: bool) -> bool {
        self.open
            && self.mount.is_current()
            && self.host_popout == popout
            && self.host.window_id() == window
    }

    pub(in crate::gpui_frontend) fn outer_scroll_for_window(
        &self,
        window: WindowId,
    ) -> Option<ScrollHandle> {
        if let Some(prepared) = self
            .transition
            .as_ref()
            .and_then(|active| active.prepared.as_ref())
            && prepared.window == window
            && prepared.mount.is_current()
        {
            return Some(prepared.scroll.clone());
        }
        self.is_mounted_in(window, true)
            .then(|| self.body_scroll.clone())
    }

    pub(in crate::gpui_frontend) fn popout_error(&self) -> Option<String> {
        self.status.clone()
    }

    pub(in crate::gpui_frontend) fn host_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value {
            self.transition = None;
            self.wake_lost_recovery(cx);
        }
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn operation_active(&self) -> bool {
        self.active_operation.is_some()
    }

    pub(in crate::gpui_frontend) fn close_native(
        &mut self,
        id: WindowId,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_mounted_in(id, true)
            || self.rehosting
            || self.lost_host.is_some()
            || self.busy
            || self.binding_child.is_some()
            || !self.host_native.is_some_and(|native| {
                native_window_is_valid(native)
                    && self
                        .root
                        .upgrade()
                        .is_some_and(|root| self.host_is_tracked(root.read(cx), native))
            })
        {
            return false;
        }
        if self.dirty(cx) {
            self.status = Some("Save or discard the current draft before closing.".into());
            self.body_scroll.scroll_to_bottom();
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn request_native_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.host_popout
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
            || !self.close_native(window.window_handle().window_id(), cx)
        {
            return;
        }
        let id = window.window_handle().window_id();
        let weak = cx.entity().downgrade();
        let receipt = self.mount.clone();
        // Programmatic removal skips the system title bar's close callback, so take
        // the same checked retirement path before removing the Window.
        window.defer(cx, move |window, app| {
            let approved = weak
                .update(app, |view, cx| {
                    if !receipt.matches(&view.mount)
                        || !view.current(window, cx)
                        || window.has_active_dialog(cx)
                        || !view.close_native(id, cx)
                    {
                        return false;
                    }
                    let _ = view
                        .root
                        .update(cx, |root, cx| root.drain_gesture_geometry(cx, true));
                    view.shutdown_host();
                    true
                })
                .unwrap_or(false);
            if approved {
                window.remove_window();
            }
        });
    }

    pub(in crate::gpui_frontend) fn shutdown_host(&mut self) {
        self.open = false;
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        self.recording = None;
        self.recording_preview = None;
        self.initial_snapshot_pending = false;
        self.busy = false;
        self.mount_owner.retire();
        self.effect_authority.store(false, Ordering::Release);
        self.revoke_enabled_operation();
    }

    pub(in crate::gpui_frontend) fn host_retired(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open || !self.host_popout || self.lost_host.is_some() {
            return false;
        }
        let Some(native) = self.host_native else {
            return false;
        };
        self.effect_authority.store(false, Ordering::Release);
        self.revoke_enabled_operation();
        self.cancel_recording(cx);
        self.pending_add_open = None;
        self.revoke_dashboard_focus();
        if let Some(child) = self.binding_child.take() {
            child.update(cx, |child, cx| child.discard_host(cx));
        }
        if self.renaming {
            if let Some((_, _, label)) = &mut self.rename_draft {
                *label = self.name.read(cx).value().to_string();
            }
            self.renaming = false;
        }
        self.lost_host = Some(self.receipt_for(native, 0));
        cx.notify();
        true
    }

    fn lost_host_ready(&self, receipt: &GestureHostReceipt) -> bool {
        self.open
            && !self.rehosting
            && self.host_popout
            && lost_host_may_recover(
                receipt,
                &self.mount,
                self.host.window_id(),
                self.host_native,
                self.transition_generation,
                self.active_operation,
                native_window_is_valid(receipt.native),
            )
            && self
                .lost_host
                .as_ref()
                .is_some_and(|lost| lost.mount.matches(&receipt.mount))
    }

    pub(in crate::gpui_frontend) fn native_retirement_confirmed(
        &mut self,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        if self.is_mounted_in(id, true) && self.host_native == native {
            if self.lost_host.is_none() {
                self.host_retired(cx);
            }
            self.wake_lost_recovery(cx);
        }
    }

    pub(in crate::gpui_frontend) fn wake_lost_recovery(&self, cx: &mut Context<Self>) {
        let Some(receipt) = self
            .lost_host
            .clone()
            .filter(|receipt| self.lost_host_ready(receipt))
        else {
            return;
        };
        let root = self.root.clone();
        let view = cx.entity();
        cx.spawn(async move |_, cx| {
            let destination = root
                .update(cx, |root, cx| {
                    if root.restart_admission.is_fenced()
                        || root.gesture_popup.is_some()
                        || root
                            .gesture_editor
                            .as_ref()
                            .is_none_or(|current| current.entity_id() != view.entity_id())
                        || !view.read(cx).lost_host_ready(&receipt)
                    {
                        return None;
                    }
                    Some((
                        root.root_window?,
                        root.native_window?,
                        root.restart_admission.admit()?,
                    ))
                })
                .ok()
                .flatten();
            let Some((window, native, _permit)) = destination else {
                return;
            };
            let recovered = update_kit_window_content(window, &view, cx, |view, window, cx| {
                if !view.lost_host_ready(&receipt)
                    || checked_native_window(window).ok().flatten() != Some(native)
                {
                    return None;
                }
                view.rebind_lost_inputs(window, cx);
                view.replace_mount(window.window_handle(), Some(native), cx);
                view.host_popout = false;
                view.lost_host = None;
                view.project_pending_row_in_current_host(window, cx);
                Some(view.floating_mount_identity())
            })
            .ok()
            .flatten();
            if let Some(mount) = recovered {
                let _ = root.update(cx, |root, cx| {
                    if root.gesture_editor.as_ref().is_some_and(|current| {
                        current.entity_id() == view.entity_id()
                            && current.read(cx).floating_mount_is_current(mount)
                    }) && root
                        .root_window
                        .is_some_and(|root| root.window_id() == window.window_id())
                        && root.native_window == Some(native)
                    {
                        root.attach_recovered_gesture_editor(mount, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn rebind_lost_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.inputs();
        let destination = prepare_inputs(&source, window, cx);
        let inputs = EditorTransfer::prepare(source, destination.clone(), cx)
            .and_then(|transfer| transfer.apply(cx));
        let scroll = ScrollHandle::new();
        scroll.set_offset(self.body_scroll.offset());
        self.body_scroll = scroll;
        match inputs {
            Ok(inputs) => self.install_inputs(inputs),
            Err(error) => {
                self.install_inputs(destination);
                let recovery = format!(
                    "The Mouse Gestures window closed unexpectedly. The visible draft was retained, but the previous input history could not be restored. {error}"
                );
                if let Some(status) = &mut self.status {
                    status.push_str(" ");
                    status.push_str(&recovery);
                } else {
                    self.status = Some(recovery);
                }
            }
        }
    }

    pub(in crate::gpui_frontend) fn recover_failed_dock(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        source_lost: bool,
        source_native: Option<NativeWindow>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let valid = source_lost
            && source_native.is_some_and(|native| !native_window_is_valid(native))
            && self.transition.as_ref().is_some_and(|active| {
                Some(active.ticket) == ticket
                    && active.source.popout
                    && Some(active.source.native) == source_native
                    && active.source.mount.matches(source)
            })
            && restored.matches(&self.mount)
            && self.is_mounted_in(window.window_handle().window_id(), false)
            && native.is_some()
            && native == checked_native_window(window)?;
        if !valid {
            return Err("The lost Mouse Gestures Dock source could not be checked.".into());
        }
        self.rebind_lost_inputs(window, cx);
        self.transition = None;
        self.lost_host = None;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ForegroundIdentity, GestureHostReceipt, NativeWindow, WindowId, lost_host_may_recover,
        positive_dock_ack, utility_mount,
    };
    use std::sync::{Arc, atomic::AtomicBool};

    #[test]
    fn gesture_lost_host_waits_for_hwnd_retirement_and_retained_operation() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let window = WindowId::from(12);
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 0x444,
                process_id: 3,
                thread_id: 5,
            },
        };
        let source = GestureHostReceipt {
            mount: mount.clone(),
            window,
            native,
            popout: true,
            effect_authority: Arc::new(AtomicBool::new(false)),
            transition: 4,
            visibility_revision: 0,
        };
        let can_recover = |window, native, transition, operation, alive| {
            lost_host_may_recover(
                &source,
                &mount,
                window,
                Some(native),
                transition,
                operation,
                alive,
            )
        };
        assert!(!can_recover(window, native, 4, None, true));
        assert!(!can_recover(window, native, 4, Some(9), false));
        assert!(can_recover(window, native, 4, None, false));
        assert!(!can_recover(WindowId::from(13), native, 4, None, false));
        assert!(!can_recover(window, native, 5, None, false));
        let recycled = NativeWindow {
            identity: ForegroundIdentity {
                process_id: 6,
                ..native.identity
            },
        };
        assert!(!can_recover(window, recycled, 4, None, false));
        let replacement = owner.attach();
        assert!(!lost_host_may_recover(
            &source,
            &replacement,
            window,
            Some(native),
            4,
            None,
            false
        ));
    }

    #[test]
    fn gesture_dock_requires_exact_positive_visible_foreground_ack() {
        assert!(positive_dock_ack(Some(7), 7, true, true));
        assert!(!positive_dock_ack(None, 7, true, true));
        assert!(!positive_dock_ack(Some(0), 0, true, true));
        assert!(!positive_dock_ack(Some(7), 8, true, true));
        assert!(!positive_dock_ack(Some(7), 7, false, true));
        assert!(!positive_dock_ack(Some(7), 7, true, false));
    }
}
