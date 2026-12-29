//! Window-local controls are recreated on transfer. The result stays in the
//! same session and must be concealed before either destination can paint.
use super::*;
use multi_launcher::settings::{RememberedPresentation, UtilityToolKey};
use utility_mount::UtilityPopup;

impl RootWindow {
    #[cfg(windows)]
    pub(super) fn reveal_gesture_password_popup(
        &mut self,
        receipt: gesture_query::GesturePasswordGeneratorReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(popup), Some(view), Some(session)) = (
            self.password_generator.popup.as_ref(),
            self.password_generator.view.clone(),
            self.password_generator.active.as_ref(),
        ) else {
            return false;
        };
        let Some(native) = popup.native else {
            return false;
        };
        let host = popup.window;
        let mount = view.read(cx).mount.clone();
        let owner = view.entity_id();
        if !Arc::ptr_eq(session, &view.read(cx).session)
            || self.floating_workspace.mounted_identity(KEY).is_some()
            || !update_kit_window_content(host, &view, cx, |view, window, cx| {
                view.gesture_popup_ready(&mount, native, window, cx)
            })
            .unwrap_or(false)
            || !receipt.current(self, cx)
            || !self.query.focus_handle(cx).is_focused(window)
            || self.root_menu_or_dialog_open(&window.context_stack())
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            return false;
        }
        let claimed = self
            .restart_admission
            .claim_if_unfenced(|| {
                self.root_visibility.claim_without_visibility_request(|| {
                    receipt.claim_admitted(&self.root_visibility)
                })
            })
            .flatten();
        if claimed != Some(true) {
            return false;
        }
        let visibility = self.root_visibility.clone();
        let worker = receipt.clone();
        let source = mount.clone();
        self.reveal_hosted_popup_if_with_guard::<PasswordGeneratorPresenter>(
            window,
            cx,
            true,
            Some(Arc::new(move || worker.worker_current(&visibility))),
            move |root, cx| {
                receipt.current(root, cx)
                    && root
                        .password_generator
                        .popup
                        .as_ref()
                        .is_some_and(|popup| popup.window == host && popup.native == Some(native))
                    && root
                        .password_generator
                        .view
                        .as_ref()
                        .is_some_and(|current| {
                            current.entity_id() == owner
                                && current.read(cx).accepts_mount(&source)
                                && !current.read(cx).rehosting
                                && !current.read(cx).composing(cx)
                        })
            },
            move |view, window, cx| {
                if view.gesture_popup_ready(&mount, native, window, cx) && window.is_window_active()
                {
                    view.focus_generate(window, cx);
                }
            },
        )
    }

    pub(super) fn password_prefers_popup(&self) -> bool {
        UtilityToolKey::parse("password-generator")
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            })
    }

    pub(in crate::gpui_frontend) fn sync_password_generator_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let view = self.password_generator.view.as_ref()?.read(cx);
        if view.popout {
            return None;
        }
        let mount = view.mount()?;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace
                .mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        Some(mount)
    }
}

impl PasswordGeneratorPresenter {
    #[cfg(windows)]
    fn gesture_popup_ready(
        &self,
        mount: &MountReceipt,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let contexts = window.context_stack();
        self.accepts_mount(mount)
            && self.popout
            && !self.rehosting
            && !self.composing(cx)
            && self.host == window.window_handle().window_id()
            && self.native == Some(native)
            && checked_native_window(window).ok().flatten() == Some(native)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !["PopupMenu", "Dialog", "AlertDialog"]
                .iter()
                .any(|name| context_stack_has_primary(&contexts, name))
            && self
                .session
                .lock()
                .is_ok_and(|session| session.gesture_reveal_allowed(mount))
    }

    pub(in crate::gpui_frontend) fn composing(&self, cx: &App) -> bool {
        self.length.read(cx).has_active_composition()
            || self.word_count.read(cx).has_active_composition()
    }

    pub(super) fn popup_current(&self, root: &RootWindow) -> bool {
        self.popout
            && self.mount.is_current()
            && root.password_generator.popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host && popup.native == self.native
            })
            && json_utility::native_host_current(
                &root.root_visibility,
                root.root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
                self.native,
                true,
            )
    }

    pub(super) fn policy_host_current(&self, root: &RootWindow) -> bool {
        if self.rehosting {
            return false;
        }
        if self.popout {
            return self.popup_current(root);
        }
        root.root_window
            .is_some_and(|window| window.window_id() == self.host)
            && self
                .mount()
                .is_some_and(|mount| root.floating_workspace.is_mounted(KEY, mount))
            && root.floating_workspace.focused_window() == Some(KEY)
            && root.floating_workspace_host_is_current()
    }

    pub(super) fn with_host_controls(
        &self,
        body: impl IntoElement,
        publisher: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle = self.mount.clone();
        let close = self.mount.clone();
        let root = self.root.clone();
        let locked = self.rehosting || self.composing(cx);
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(self.popout, |pane| {
                pane.track_focus(&self.focus)
                    .key_context("PasswordGeneratorPane")
            })
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        self.jump.button(
                            "presentation",
                            if self.popout { "Dock" } else { "Pop Out" },
                            Button::new("password-generator-transfer")
                                .small()
                                .label(if self.popout { "Dock" } else { "Pop Out" })
                                .disabled(locked)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.accepts_mount(&toggle) {
                                        view.request_rehost(window, cx);
                                    }
                                })),
                            None,
                            !locked,
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            "close",
                            "Close",
                            Button::new("password-generator-close")
                                .small()
                                .label("Close")
                                .disabled(locked)
                                .on_click(move |_, window, app| {
                                    let _ = root.update(app, |root, cx| {
                                        root.close_password_generator(&close, window, cx)
                                    });
                                }),
                            None,
                            !locked,
                            cx,
                        ),
                    ),
            )
            .child(div().flex_1().min_h_0().min_w_0().child(body))
            .children(publisher)
            .into_any_element()
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) || !self.current_host(window, cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(source) = self.native.filter(|native| {
            checked_native_window(window).ok().flatten() == Some(*native)
                && current_foreground_identity() == Some(native.identity)
        }) else {
            return;
        };
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: root
                .read(cx)
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let mount = self.mount.clone();
        if !self
            .session
            .lock()
            .is_ok_and(|mut state| state.prepare_transfer(&mount))
        {
            return;
        }
        self.clear_copy_guards();
        self.jump.invalidate();
        let target = !self.popout;
        self.rehosting = true;
        self.transfer_source = Some((self.host, gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost::<PasswordGeneratorPresenter>(
                    target,
                    Some(gesture),
                    mount,
                    None,
                    None,
                    cx,
                )
            });
        })
        .detach();
        cx.notify();
    }

    fn replace_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = (
            self.length.read(cx).value().to_string(),
            self.word_count.read(cx).value().to_string(),
        );
        let mount = self.owner.attach();
        self.session
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .bind_mount(mount.clone());
        let mut next = Self::new(
            self.root.clone(),
            self.session.clone(),
            self.owner.clone(),
            mount,
            self.jump.fresh(),
            Some(draft),
            checked_native_window(window).ok().flatten(),
            window,
            cx,
        );
        next.rehosting = self.rehosting;
        next.transfer_source = self.transfer_source;
        next.gesture_transfer = self.gesture_transfer.take();
        next.popout = self.popout;
        *self = next;
        cx.notify();
    }
}

impl PasswordSession {
    #[cfg(any(windows, test))]
    pub(super) fn gesture_reveal_allowed(&self, mount: &MountReceipt) -> bool {
        self.accepts_mount(mount) && !self.revealed && self.copy_authority.is_none()
    }

    pub(super) fn prepare_transfer(&mut self, source: &MountReceipt) -> bool {
        if !self.accepts_mount(source) {
            return false;
        }
        self.revoke_copy();
        self.revealed = false;
        true
    }
}

impl utility_host::HostedUtility for PasswordGeneratorPresenter {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::PasswordGenerator;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "password-generator";
    const TITLE: &'static str = "Password Generator";
    const INITIAL: (f32, f32) = (DEFAULT_SIZE.width, DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (MIN_SIZE.width, MIN_SIZE.height);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.password_generator.view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.password_generator.popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.password_generator.popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.password_generator.retiring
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
            root.floating_workspace.unmount(KEY);
        } else {
            root.sync_password_generator_mount(cx);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        Self::workspace(root).is_some_and(|view| view.read(cx).accepts_mount(destination))
            && root.sync_password_generator_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_password_generator_mount(cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, _: &mut Context<RootWindow>) {
        root.shutdown_password_generator();
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.mount.is_current()
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn transfer_requires_activation(&self) -> bool {
        true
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
                && self
                    .gesture_transfer
                    .as_ref()
                    .is_none_or(|receipt| receipt.current(root, cx))
                && !self.composing(cx)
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
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.rehosting
            && self.popup_current(root)
            && !root.restart_admission.is_fenced()
            && self
                .gesture_transfer
                .as_ref()
                .is_none_or(|receipt| receipt.current(root, cx))
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.composing(cx)
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.rehosting || self.composing(cx)
    }
    fn close_observer_current(
        root: &RootWindow,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        Self::workspace(root).is_some_and(|view| view.read(cx).mounted(id, true))
            && Self::popup(root).is_some_and(|p| p.window.window_id() == id && p.native == native)
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.root.upgrade().is_none()
    }
    fn receipt(&self) -> MountReceipt {
        self.mount.clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.mount.is_current() && self.host == id && self.popout == popout
    }
    fn replace(
        &mut self,
        _: AnyWindowHandle,
        _: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_host(window, cx);
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value {
            self.transfer_source = None;
            self.gesture_transfer = None;
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        if value.is_some()
            && self.mount.is_current()
            && let Ok(mut state) = self.session.lock()
        {
            state.notice = Some("Could not move Password Generator. Try again.");
        }
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if value.is_some()
            && self.mount.is_current()
            && let Ok(mut state) = self.session.lock()
        {
            state.notice = Some("Could not save the Password Generator window size.");
        }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_generate(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_generate(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_generate(window, cx);
    }
    fn shutdown(&mut self, _: &mut Context<Self>) {
        if retire_secret(&self.session, &self.mount) {
            self.owner.retire();
            self.clear_copy_guards();
        }
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}
