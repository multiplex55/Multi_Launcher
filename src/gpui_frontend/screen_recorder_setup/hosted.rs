//! A presentation change keeps the draft but replaces every window-bound
//! control and subscription. The old mount cannot authorize a picker result.
use super::*;
use utility_mount::{MountReceipt, UtilityPopup};
use multi_launcher::settings::RememberedPresentation;

impl ScreenRecorderSetup {
    pub(in crate::gpui_frontend) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.mount.is_current() && self.host == id && self.popout == popout
    }

    pub(in crate::gpui_frontend) fn presentation_current(
        &self, root: &RootWindow, window: &Window, cx: &App,
    ) -> bool {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || self.rehosting || checked_native_window(window).ok().flatten() != self.native
        {
            return false;
        }
        if self.popout {
            root.screen_recorder.popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host && popup.native == self.native
            }) && json_utility::native_host_current(
                &root.root_visibility, root.root_visibility.request_revision.load(Ordering::Acquire),
                self.native, true,
            )
        } else {
            root.root_window.is_some_and(|host| host.window_id() == self.host)
                && root.native_window == self.native
                && self.mount().is_some_and(|mount| root.floating_workspace.is_mounted(screen_recorder::KEY, mount))
                && root.floating_workspace.focused_window() == Some(screen_recorder::KEY)
                && root.floating_workspace_host_is_current()
                && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        }
    }

    pub(in crate::gpui_frontend) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocks_escape(cx) || !self.current(window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native.filter(|native| native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)) else { return; };
        let gesture = hash_dock::Gesture {
            source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire),
        };
        let target = !self.popout;
        let receipt = self.mount.clone();
        self.rehosting = true;
        self.cancel_region_preview();
        self.transfer_source = Some((self.host, gesture, self.popout));
        self.host_error = None;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost::<Self>(target, Some(gesture), receipt, None, None, cx)
            });
        }).detach();
        cx.notify();
    }
}

impl utility_host::HostedUtility for ScreenRecorderSetup {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::ScreenRecorderSetup;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "screen-recording";
    const TITLE: &'static str = "Screen Recorder";
    const INITIAL: (f32, f32) = (screen_recorder::DEFAULT_SIZE.width, screen_recorder::DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (screen_recorder::MIN_SIZE.width, screen_recorder::MIN_SIZE.height);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.screen_recorder.view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.screen_recorder.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.screen_recorder.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.screen_recorder.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.screen_recorder.view {
            view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(screen_recorder::KEY);
        } else {
            root.sync_screen_recorder_mount(cx);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.screen_recorder.view.as_ref().is_some_and(|view| destination.matches(&view.read(cx).mount))
            && root.sync_screen_recorder_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(screen_recorder::KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_screen_recorder_mount(cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.retire_screen_recorder_setup(cx);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.mount.is_current() }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popout)| {
            !modal && !window.has_active_prompt() && host == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(gesture.source)
                && current_foreground_identity() == Some(gesture.source.identity)
                && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
                && !root.restart_admission.is_fenced() && self.editor_rehost_ready(cx)
        })
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.popout && self.rehosting && self.mount.is_current()
            && Self::popup(root).is_some_and(|popup| popup.window.window_id() == self.host && popup.native == self.native)
            && self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity))
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.is_busy() && !self.has_active_composition(cx)
    }
    fn close_blocked(&self, cx: &App) -> bool { self.blocks_escape(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        Self::workspace(root).is_some_and(|view| view.read(cx).is_mounted_in(id, true))
            && Self::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() || self.root.upgrade().is_none() }
    fn receipt(&self) -> MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = Self::new(self.root.clone(), self.owner.clone(), self.admission.clone(), self.draft(), window, cx);
        next.host_handle = host;
        next.native = native;
        next.rehosting = self.rehosting;
        next.transfer_source = self.transfer_source;
        next.popout = self.popout;
        next.apply_catalog(self.catalog_generation, self.windows.clone(), window, cx);
        next.apply_displays(Ok(self.displays.clone()), window, cx);
        next.selection_revision = self.selection_revision;
        next.picker_message = self.picker_message.take();
        next.catalog_error = self.catalog_error.take();
        next.run_active = self.run_active;
        next.run_message = self.run_message.take();
        next.host_error = self.host_error.take();
        next.geometry_error = self.geometry_error.take();
        *self = next;
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.transfer_source = None; }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.host_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) {
        self.cancel_region_preview();
        self.owner.retire();
    }
    fn pinned(_: &RootWindow) -> bool { false }
}
