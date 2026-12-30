//! The session and checked scan survive window changes. Only window-owned
//! input states, focus handles and callback leases are replaced.
use super::*;
use gpui_kit::base::input::InputTransferReceipt;
use multi_launcher::settings::RememberedPresentation;
use utility_host::HostedUtility;
use utility_mount::{MountOwner, MountReceipt, UtilityPopup};

pub(super) struct Presentation {
    owner: MountOwner,
    pub(super) mount: MountReceipt,
    pub(super) host: Option<AnyWindowHandle>,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) error: Option<String>,
    gesture: Option<(WindowId, hash_dock::Gesture, bool)>,
    prepared: Option<Prepared>,
    transfer_source: Option<MountReceipt>,
    pending_handoff: bool,
    focus_search: bool,
}

impl Default for Presentation {
    fn default() -> Self {
        let owner = MountOwner::default();
        Self {
            mount: owner.attach(),
            owner,
            host: None,
            native: None,
            popout: false,
            rehosting: false,
            error: None,
            gesture: None,
            prepared: None,
            transfer_source: None,
            pending_handoff: false,
            focus_search: false,
        }
    }
}

impl Presentation {
    pub(super) fn attach(&mut self, window: &Window) {
        self.mount = self.owner.attach();
        self.host = Some(window.window_handle());
        self.native = checked_native_window(window).ok().flatten();
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
        self.host = None;
        self.native = None;
        self.popout = false;
        self.rehosting = false;
        self.prepared = None;
        self.transfer_source = None;
        self.gesture = None;
        self.pending_handoff = false;
        self.error = None;
    }
    pub(super) fn tracks(
        &self,
        root: &RootWindow,
        host: AnyWindowHandle,
        native: NativeWindow,
    ) -> bool {
        self.mount.is_current()
            && self.host == Some(host)
            && self.native == Some(native)
            && !self.rehosting
            && if self.popout {
                root.downloads_triage_popup
                    .as_ref()
                    .is_some_and(|popup| popup.window == host && popup.native == Some(native))
            } else {
                root.root_window == Some(host)
                    && root.native_window == Some(native)
                    && root.downloads_triage_popup.is_none()
            }
    }
}

fn allow_control(receipt: &MountReceipt, current: &MountReceipt, active: bool, busy: bool) -> bool {
    active && !busy && receipt.is_current() && receipt.matches(current)
}

struct Prepared {
    destination: MountReceipt,
    search: (Entity<InputState>, InputTransferReceipt),
    rename: Option<(Entity<InputState>, InputTransferReceipt)>,
}

fn prepare_input(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<DownloadsTriageView>,
) -> Result<(Entity<InputState>, InputTransferReceipt), String> {
    let value = input.read(cx).value();
    let target = cx.new(|cx| InputState::new(window, cx).default_value(value));
    let receipt = input
        .read(cx)
        .preflight_transfer_to(target.read(cx))
        .map_err(|_| "Finish editing before moving Downloads Triage.")?;
    Ok((target, receipt))
}

impl DownloadsTriageView {
    pub(in crate::gpui_frontend) fn attached(&self) -> bool {
        self.open && !self.presentation.popout && self.presentation.mount.is_current()
    }

    pub(in crate::gpui_frontend) fn accepts_dock(
        &self,
        receipt: &MountReceipt,
        host: WindowId,
    ) -> bool {
        self.mounted(host, false) && self.presentation.mount.matches(receipt)
    }

    pub(in crate::gpui_frontend) fn dock_anchor_is_focused(&self, window: &Window) -> bool {
        self.presentation.rehosting
            && self.mounted(window.window_handle().window_id(), false)
            && self.focus.is_focused(window)
            && !window.has_active_prompt()
    }

    pub(super) fn busy_for_move(&self, cx: &App) -> bool {
        self.changing_root
            || self.picker.is_some()
            || self.inspect_cancel.is_some()
            || self.mutation.is_some()
            || self.presentation.pending_handoff
            || self
                .search
                .as_ref()
                .is_some_and(|search| search.read(cx).has_active_composition())
            || self
                .rename_edit
                .as_ref()
                .is_some_and(|(_, input)| input.read(cx).has_active_composition())
    }

    pub(super) fn host_listener<F>(
        &self,
        cx: &Context<Self>,
        action: F,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    {
        let receipt = self.presentation.mount.clone();
        let owner = cx.entity().downgrade();
        move |event, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !allow_control(
                    &receipt,
                    &view.presentation.mount,
                    view.open && window.is_window_active(),
                    view.presentation.rehosting
                        || view.presentation.pending_handoff
                        || view.admission.is_fenced(),
                ) || !inspect_modal_clear(window, cx)
                {
                    return;
                }
                let Some(root) = view.root.upgrade() else {
                    return;
                };
                let root = root.read(cx);
                if !root
                    .downloads_triage
                    .as_ref()
                    .is_some_and(|entity| entity.entity_id() == cx.entity_id())
                    || view.current_native(root, window).is_none()
                {
                    return;
                }
                action(view, event, window, cx);
            });
        }
    }

    pub(super) fn current_native(
        &self,
        root: &RootWindow,
        window: &Window,
    ) -> Option<NativeWindow> {
        let native = checked_native_window(window).ok().flatten()?;
        (self
            .presentation
            .tracks(root, window.window_handle(), native)
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(
                &root.root_visibility,
                root.root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
                Some(native),
                self.presentation.popout,
            ))
        .then_some(native)
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self.presentation.rehosting
            || self.busy_for_move(cx)
            || self.fenced()
            || !window.is_window_active()
            || !inspect_modal_clear(window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let Some(source) = self.current_native(state, window) else {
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
        let target = !self.presentation.popout;
        let receipt = self.presentation.mount.clone();
        self.presentation.focus_search = self
            .search
            .as_ref()
            .is_some_and(|search| search.read(cx).focus_handle(cx).is_focused(window));
        self.presentation.rehosting = true;
        self.presentation.error = None;
        self.presentation.gesture = Some((
            window.window_handle().window_id(),
            gesture,
            self.presentation.popout,
        ));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost::<DownloadsTriageView>(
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

    fn focus_after_move(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, rename)) = &self.rename_edit {
            rename.read(cx).focus_handle(cx).focus(window, cx);
        } else if self.presentation.focus_search
            && let Some(search) = &self.search
        {
            search.read(cx).focus_handle(cx).focus(window, cx);
        } else if self.recycle_confirmation.is_some() {
            self.focus.focus(window, cx);
        } else {
            self.focus_host(window, cx);
        }
    }
}

impl HostedUtility for DownloadsTriageView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DownloadsTriage;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "downloads-triage";
    const TITLE: &'static str = "Downloads Triage";
    const INITIAL: (f32, f32) = (860., 680.);
    const MINIMUM: (f32, f32) = (440., 340.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.downloads_triage.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.downloads_triage_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.downloads_triage_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.downloads_triage_retiring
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
        root.remember_host_presentation(Self::KEY, mode, cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = Self::workspace(root) {
            view.update(cx, |view, cx| {
                view.shutdown();
                cx.notify();
            });
        }
        if let Some(popup) = root.downloads_triage_popup.take() {
            root.downloads_triage_retiring.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.presentation.rehosting
    }
    fn transfer_requires_activation(&self) -> bool {
        true
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.busy_for_move(cx)
    }
    fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        self.presentation
            .gesture
            .is_some_and(|(host, gesture, popout)| {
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
        self.rehosting()
            && root.downloads_triage_popup.as_ref().is_some_and(|popup| {
                self.mounted(popup.window.window_id(), true)
                    && popup.native == self.presentation.native
            })
            && self.presentation.native.is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.rehosting() || self.busy_for_move(cx)
    }
    fn allow_native_close(&mut self, _: WindowId, cx: &mut Context<Self>) -> bool {
        if self.cancel_recycle_before_close(cx) { return false; }
        !self.close_blocked(cx)
    }
    fn close_observer_current(
        root: &RootWindow,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        root.downloads_triage
            .as_ref()
            .is_some_and(|view| view.read(cx).mounted(id, true))
            && root
                .downloads_triage_popup
                .as_ref()
                .is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool {
        self.presentation.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced() || self.root.upgrade().is_none()
    }
    fn receipt(&self) -> MountReceipt {
        self.presentation.mount.clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open
            && self
                .presentation
                .host
                .is_some_and(|host| host.window_id() == id)
            && self.popout() == popout
            && self.presentation.mount.is_current()
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inspect_owner.retire();
        self.selection_revision = self.selection_revision.wrapping_add(1).max(1);
        if let Some((review, _)) = &mut self.rename_edit {
            review.revision = self.selection_revision;
        }
        if let Some(review) = &mut self.recycle_confirmation {
            review.revision = self.selection_revision;
        }
        self.presentation.mount = self.presentation.owner.attach();
        self.presentation.host = Some(host);
        self.presentation.native = native;
        self.presentation.prepared = None;
        self.focus = cx.focus_handle();
        self.refresh_focus = cx.focus_handle();
        self.inspect_focus = cx.focus_handle();
        self.zip_focus = cx.focus_handle();
        cx.notify();
    }
    fn begin_editor_transfer(
        &mut self,
        source: &MountReceipt,
        _: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if self.presentation.transfer_source.is_some()
            || !self.rehosting()
            || !self.editor_rehost_ready(cx)
            || !self.presentation.mount.matches(source)
            || !source.is_current()
        {
            return Err("Finish the pending Downloads operation before moving.".into());
        }
        self.presentation.transfer_source = Some(source.clone());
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
        if ticket != Some(source.generation())
            || !self
                .presentation
                .transfer_source
                .as_ref()
                .is_some_and(|original| original.matches(source))
            || !self.rehosting()
            || !self.presentation.mount.matches(destination)
            || !destination.is_current()
            || self.presentation.host != Some(window.window_handle())
        {
            return Err("Downloads presentation changed.".into());
        }
        self.presentation.prepared = Some(Prepared {
            destination: destination.clone(),
            search: prepare_input(
                self.search.as_ref().ok_or("Downloads search is closed.")?,
                window,
                cx,
            )?,
            rename: self
                .rename_edit
                .as_ref()
                .map(|(_, input)| prepare_input(input, window, cx))
                .transpose()?,
        });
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
        if ticket != Some(source.generation())
            || !self
                .presentation
                .transfer_source
                .as_ref()
                .is_some_and(|original| original.matches(source))
            || !self.rehosting()
            || !self.presentation.mount.matches(destination)
            || !self.mounted(window.window_handle().window_id(), popout)
            || self.presentation.native != native
        {
            return Err("Downloads destination changed.".into());
        }
        let prepared = self
            .presentation
            .prepared
            .take()
            .filter(|state| state.destination.matches(destination))
            .ok_or("Downloads input transfer expired.")?;
        let previous = self.search.clone().ok_or("Downloads search is closed.")?;
        let (search, ticket) = prepared.search;
        let search_transfer = previous
            .read(cx)
            .validate_transfer_to(search.read(cx), ticket)
            .map_err(|_| "Downloads search changed.")?;
        let rename = match (&self.rename_edit, prepared.rename) {
            (Some((receipt, input)), Some((target, ticket))) => {
                let validated = input
                    .read(cx)
                    .validate_transfer_to(target.read(cx), ticket)
                    .map_err(|_| "Rename draft changed.")?;
                Some((receipt.clone(), input.clone(), target, validated))
            }
            (None, None) => None,
            _ => return Err("Rename confirmation changed.".into()),
        };
        previous
            .update(cx, |input, cx| {
                search.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(input, search_transfer, cx)
                })
            })
            .map_err(|_| "Could not transfer Downloads search.")?;
        self.bind_search(Some(search), window, cx);
        if let Some((receipt, input, target, validated)) = rename {
            input
                .update(cx, |input, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(input, validated, cx)
                    })
                })
                .map_err(|_| "Could not transfer the rename draft.")?;
            self.rename_edit = Some((receipt, target));
        }
        if let (Some(review), Some(native)) = (&mut self.recycle_confirmation, native) {
            review.host = native;
        }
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
            self.popout(),
            self.presentation.native,
            window,
            cx,
        )?;
        self.commit_editor_transfer(
            ticket,
            source,
            restored,
            self.popout(),
            self.presentation.native,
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
        if ticket == Some(source.generation())
            && self
                .presentation
                .transfer_source
                .as_ref()
                .is_some_and(|original| original.matches(source))
        {
            self.presentation.prepared = None;
            self.presentation.transfer_source = None;
        }
    }
    fn set_popout(&mut self, value: bool) {
        self.presentation.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.presentation.rehosting = value;
        if !value {
            self.presentation.gesture = None;
            self.presentation.transfer_source = None;
            self.presentation.prepared = None;
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation.error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if value.is_some() {
            self.presentation.error = value;
        }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_move(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_move(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_move(window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        DownloadsTriageView::shutdown(self);
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn blocks_downloads_root_close(&self, cx: &App) -> bool {
        self.downloads_triage
            .as_ref()
            .is_some_and(|view| view.read(cx).close_blocked(cx))
            || self
                .downloads_triage_retiring
                .iter()
                .any(|entry| entry.native_window.is_none_or(native_window_is_valid))
    }
    pub(in crate::gpui_frontend) fn focus_downloads_dock(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.downloads_triage.clone() else {
            return false;
        };
        let state = view.read(cx);
        if !state.rehosting()
            || !state.accepts_dock(receipt, window.window_handle().window_id())
            || window.has_active_prompt()
        {
            return false;
        }
        let focus = state.focus.clone();
        let item = self.inline_slots(cx).downloads;
        self.root_scroll.scroll_to_top_of_item(item);
        focus.focus(window, cx);
        cx.notify();
        view.read(cx).dock_anchor_is_focused(window)
    }
    pub(in crate::gpui_frontend) fn reopen_downloads_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blocks_downloads_root_close(cx) || window.has_active_prompt() {
            return true;
        }
        if self.downloads_triage_popup.is_none() {
            return false;
        }
        let generation = self.launcher_results.generation;
        if !self.reveal_hosted_popup_if::<DownloadsTriageView>(
            window,
            cx,
            move |root, _| {
                root.launcher_results.generation == generation
                    && !root.restart_admission.is_fenced()
            },
            |view, window, cx| view.focus_after_move(window, cx),
        ) {
            self.launcher_search_error = Some("Restore Downloads Triage and try again.".into());
            cx.notify();
        }
        true
    }
    pub(in crate::gpui_frontend) fn restore_downloads_presentation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !UtilityToolKey::parse(DownloadsTriageView::KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            })
        {
            return;
        }
        let Some(view) = self.downloads_triage.as_ref() else {
            return;
        };
        let receipt = view.read(cx).presentation.mount.clone();
        let weak = view.downgrade();
        window.defer(cx, move |window, app| {
            if receipt.is_current() {
                let _ = weak.update(app, |view, cx| {
                    if view.attached() && view.owns_focus(window, cx) {
                        view.request_rehost(window, cx);
                    }
                });
            }
        });
    }
}

pub(super) enum Handoff {
    Zip(InspectReceipt),
    Hash(InspectReceipt, PathBuf, EffectPermit),
    Transfer(ReviewReceipt, bool),
}

impl Handoff {
    fn current(&self, view: &DownloadsTriageView, owner: EntityId) -> bool {
        match self {
            Self::Zip(receipt) | Self::Hash(receipt, ..) => view.receipt_is_current(receipt, owner),
            Self::Transfer(receipt, _) => view.review_is_current(receipt, owner),
        }
    }
}

impl RootWindow {
    // These destination helpers own the launcher window. Never install a launcher
    // editor, prompt or focus handle in the Downloads popup.
    pub(super) fn dispatch_downloads_handoff(
        &mut self,
        action: Handoff,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entity) = self.downloads_triage.clone() else {
            return;
        };
        let state = entity.read(cx);
        let Some(native) = state.current_native(self, window) else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        if !state.presentation.popout
            || state.presentation.pending_handoff
            || !action.current(state, entity.entity_id())
            || !inspect_modal_clear(window, cx)
        {
            return;
        }
        let source = window.window_handle();
        let mount = entity.read(cx).presentation.mount.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let destination = self
            .root_window
            .zip(self.native_window)
            .filter(|(_, target)| {
                self.root_visibility
                    .is_current_visible_revision(revision, *target)
                    && self.action_sheet.is_none()
                    && self.context_favorite_popup.is_none()
                    && activate_for_secondary_window_if(
                        &AtomicU64::new(1),
                        1,
                        *target,
                        Some(native.identity),
                        &|| {
                            mount.is_current()
                                && !self.restart_admission.is_fenced()
                                && focus.is_focused(window)
                        },
                    )
            });
        let Some((host, target)) = destination else {
            entity.update(cx, |view, cx| {
                view.report_inspect_error("Restore the launcher and try again.".into(), cx)
            });
            return;
        };
        entity.update(cx, |view, cx| {
            view.presentation.pending_handoff = true;
            cx.notify();
        });
        let root = cx.entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let outcome = update_kit_window_content(host, &root, cx, |root, window, cx| {
                let valid = mount.is_current()
                    && !root.restart_admission.is_fenced()
                    && root.root_window == Some(host)
                    && root.native_window == Some(target)
                    && checked_native_window(window).ok().flatten() == Some(target)
                    && root
                        .root_visibility
                        .is_current_visible_revision(revision, target)
                    && window.is_window_active()
                    && current_foreground_identity() == Some(target.identity)
                    && inspect_modal_clear(window, cx)
                    && root.action_sheet.is_none()
                    && root.context_favorite_popup.is_none()
                    && root.downloads_triage.as_ref() == Some(&entity)
                    && entity.read(cx).presentation.tracks(root, source, native)
                    && checked_hash_popup_visible(native)
                    && source
                        .update(cx, |_, window, app| {
                            checked_native_window(window).ok().flatten() == Some(native)
                                && focus.is_focused(window)
                                && inspect_modal_clear(window, app)
                        })
                        .unwrap_or(false)
                    && action.current(entity.read(cx), entity.entity_id());
                if !valid {
                    return Err("Downloads selection or window changed. Try again.".to_owned());
                }
                let suggestion = entity.read(cx).suggestion.clone();
                match action {
                    Handoff::Zip(receipt) => root
                        .open_zip_extractor_from_downloads(receipt, suggestion, window, cx)
                        .map_err(str::to_owned),
                    Handoff::Transfer(receipt, moving) => root.open_downloads_transfer(
                        receipt.entries,
                        moving,
                        suggestion,
                        window,
                        cx,
                    ),
                    Handoff::Hash(receipt, path, operation) => {
                        root.open_hash_generator_window(
                            HashOpenIntent::File(path),
                            operation,
                            window,
                            cx,
                        )?;
                        root.hash_return = Some(HashReturnReceipt::Downloads(receipt));
                        if root.hash_window.mode() == Some(HashPresentationMode::Docked) {
                            root.floating_workspace
                                .raise(floating_workspace::HASH_GENERATOR_WINDOW);
                        }
                        cx.notify();
                        Ok(())
                    }
                }
            })
            .unwrap_or_else(|_| Err("Launcher is unavailable.".to_owned()));
            let _ = entity.update(cx, |view, cx| {
                if mount.is_current() {
                    view.presentation.pending_handoff = false;
                    if let Err(error) = outcome {
                        view.report_inspect_error(error, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn downloads_transfer_keeps_scan_search_rename_and_selection_without_replaying_effects() {
        use super::*;
        let settings = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let profile =
            AppDataRoot::from_settings_path(settings.path().join("settings.json")).unwrap();
        std::fs::write(folder.path().join("one.txt"), b"one").unwrap();
        std::fs::write(folder.path().join("two.txt"), b"one").unwrap();
        set_profile_root(&profile, Some(folder.path())).unwrap();
        let scan =
            Arc::new(scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap());
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            crate::gpui_frontend::appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            )
        });
        let handle = app.open_window(size(px(800.), px(650.)), |_, cx| {
            DownloadsTriageView::new(
                cx,
                WeakEntity::new_invalid(),
                Arc::new(RestartAdmission::default()),
                profile,
            )
        });
        handle
            .update(&mut app, |view, window, cx| {
                view.open = true;
                view.presentation.attach(window);
                view.query_text = "txt".into();
                view.bind_search(None, window, cx);
                view.search.as_ref().unwrap().update(cx, |input, cx| {
                    input.set_selected_range_with_direction(0..2, true, cx)
                });
                view.generation = 1;
                view.scan = Some(scan.clone());
                view.select_row(0, 1, cx);
                view.verified_pairs.insert((0, 1));
                view.skipped_page = 2;
                let old = view.receipt(cx.entity_id()).unwrap();
                view.begin_rename(old.clone(), window, cx);
                let before = view.rename_edit.as_ref().unwrap().1.clone();
                before.update(cx, |input, cx| input.set_value("new.txt", window, cx));
                let source = view.presentation.mount.clone();
                view.set_rehosting(true, cx);
                view.inspect_cancel = Some(ScanCancellation::new());
                assert!(view.begin_editor_transfer(&source, true, cx).is_err());
                view.inspect_cancel = None;
                let ticket = view.begin_editor_transfer(&source, true, cx).unwrap();
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(true);
                let dest = view.presentation.mount.clone();
                assert!(
                    view.prepare_editor_transfer(ticket, &source, &source, true, None, window, cx)
                        .is_err()
                );
                view.prepare_editor_transfer(ticket, &source, &dest, true, None, window, cx)
                    .unwrap();
                view.commit_editor_transfer(ticket, &source, &dest, true, None, window, cx)
                    .unwrap();
                view.set_rehosting(false, cx);
                assert!(!view.receipt_is_current(&old, cx.entity_id()));
                let (review, draft) = view.rename_edit.as_ref().unwrap();
                assert!(view.receipt_is_current(review, cx.entity_id()));
                assert_ne!(draft.entity_id(), before.entity_id());
                assert_eq!(draft.read(cx).value().as_str(), "new.txt");
                let search = view.search.as_ref().unwrap().read(cx);
                assert_eq!(search.value().as_str(), "txt");
                assert_eq!(search.selected_range(), 0..2);
                assert!(search.is_selection_reversed());
                assert_eq!(view.skipped_page, 2);
                assert!(view.verified_pairs.contains(&(0, 1)));
                assert!(Arc::ptr_eq(view.scan.as_ref().unwrap(), &scan));
                assert!(view.mutation.is_none());
                view.shutdown();
            })
            .unwrap();
        assert!(!folder.path().join("new.txt").exists());
    }

    #[::core::prelude::v1::test]
    fn downloads_transfer_rejects_old_callbacks_after_dock_and_rollback() {
        use super::{MountOwner, allow_control};
        let owner = MountOwner::default();
        let dock = owner.attach();
        assert!(allow_control(&dock, &dock, true, false));
        assert!(!allow_control(&dock, &dock, true, true));
        let popup = owner.attach();
        assert!(!allow_control(&dock, &popup, true, false));
        let restored = owner.attach();
        assert!(!allow_control(&popup, &restored, true, false));
        assert!(!allow_control(&dock, &restored, true, false));
        assert!(!allow_control(&restored, &restored, false, false));
        assert!(allow_control(&restored, &restored, true, false));
        owner.retire();
        assert!(!allow_control(&restored, &restored, true, false));
    }
}
