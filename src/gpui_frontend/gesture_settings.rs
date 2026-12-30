//! Retained Mouse Gesture Settings form and checked work coordination.
use super::*;
use super::settings_color_picker::popup::{ColorPopupHost, Picker as TrailPicker};
use fields::{Edit, EditHandler, Fields};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugins::mouse_gestures::{
    GpuiGestureCapture, GpuiGestureOwner, MouseGestureSettings,
};
use multi_launcher::settings::Settings;
use session::{LiveEdit, Session};
use std::{collections::VecDeque, rc::Rc};

mod fields;
mod jump;
mod choices;
pub(super) use jump::dispatch_settings_jump;
pub(super) mod host;
mod navigation;
pub(super) use navigation::GestureTarget;
use settings_navigation::{GestureOpenRequest, GestureRequest};

mod picker;
mod session;
mod trail_color;
mod trail_channels;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::MouseGestureSettings;
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.0,
    height: 480.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.0,
    height: 260.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1200.0,
    height: 1000.0,
};
const ATTACHED_TITLE_HEIGHT: f32 = 42.0;
const ATTACHED_COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 260.0,
    height: ATTACHED_TITLE_HEIGHT,
};

enum Work {
    Reload,
    Live(Box<LiveEdit>, Option<String>),
    Save {
        baseline: Box<MouseGestureSettings>,
        desired: Box<MouseGestureSettings>,
    },
}

enum Outcome {
    Loaded(MouseGestureSettings, MouseGestureSettings),
    Edited(
        Box<LiveEdit>,
        MouseGestureSettings,
        GpuiGestureCapture,
        Option<String>,
    ),
    Saved,
}

impl Work {
    fn run(
        self,
        path: &str,
        owner: &GpuiGestureOwner,
        current: impl Fn() -> bool,
    ) -> Result<Outcome, String> {
        if !current() {
            return Err("Mouse Gesture Settings window is no longer current.".into());
        }
        match self {
            Self::Reload => {
                let durable = Settings::read_mouse_gesture_settings(path)
                    .map_err(|error| format!("Could not load settings: {error}"))?;
                let live = owner.live_settings(current)?;
                Ok(Outcome::Loaded(durable, live))
            }
            Self::Live(edit, submitted_title) => {
                let (live, capture) =
                    owner.apply_live_settings(&edit.baseline, &edit.desired, current)?;
                Ok(Outcome::Edited(edit, live, capture, submitted_title))
            }
            Self::Save { baseline, desired } => {
                // Confirm the retained runtime owner before issuing the write. The
                // restart permit and busy host keep this issued write owned until settled.
                owner.live_settings(&current)?;
                if !current() {
                    return Err("Mouse Gesture Settings window is no longer current.".into());
                }
                Settings::save_mouse_gesture_settings_checked(path, &baseline, &desired)
                    .map_err(|error| format!("Could not save settings: {error}"))?;
                Ok(Outcome::Saved)
            }
        }
    }
}

pub(super) struct GestureSettingsEditor {
    pub(super) root: WeakEntity<RootWindow>,
    owner: Arc<GpuiGestureOwner>,
    mount_owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    open: bool,
    transition_generation: u64,
    transition: Option<host::Transition>,
    transfer_focus: Option<host::FocusTarget>,
    navigation: Option<navigation::Pending>,
    fields: Fields,
    jump: jump::Paint,
    choice: Option<choices::Choice>,
    subscriptions: Vec<Subscription>,
    session: Option<Session>,
    focus: FocusHandle,
    collapse_focus: FocusHandle,
    collapsed: bool,
    resize_focus: FocusHandle,
    scroll: ScrollHandle,
    busy: bool,
    applying_live: bool,
    queued_edits: VecDeque<Edit>,
    sync_fields: bool,
    message: Option<String>,
    error: Option<String>,
    trail_picker: TrailPicker,
    trail_colors: trail_color::TrailColors,
    trail_channels: Option<trail_channels::Channels>,
    picker: Option<picker::Picker>,
    picker_epoch: u64,
}

impl GestureSettingsEditor {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        owner: Arc<GpuiGestureOwner>,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = Fields::new(&MouseGestureSettings::default(), window, cx);
        let subscriptions = fields.subscribe(window, cx, Self::edit);
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        Self {
            root,
            owner,
            mount_owner,
            mount,
            host,
            native,
            popout: false,
            rehosting: false,
            open: true,
            transition_generation: 0,
            transition: None,
            transfer_focus: None,
            navigation: None,
            fields,
            jump: jump::Paint::default(),
            choice: None,
            subscriptions,
            session: None,
            focus: cx.focus_handle(),
            collapse_focus: cx.focus_handle(),
            collapsed: false,
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            busy: false,
            applying_live: false,
            queued_edits: VecDeque::new(),
            sync_fields: false,
            message: None,
            error: None,
            trail_picker: TrailPicker::new(window, cx),
            trail_colors: trail_color::TrailColors::for_app(cx),
            trail_channels: None,
            picker: None,
            picker_epoch: 0,
        }
    }

    pub(super) fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() {
            self.run(Work::Reload, window, cx);
        }
    }

    pub(super) fn inputs(&self) -> [&Entity<InputState>; 7] {
        self.fields.inputs()
    }

    pub(super) fn busy(&self) -> bool {
        self.busy || !self.queued_edits.is_empty()
    }

    pub(super) fn open(&self) -> bool {
        self.open
    }

    pub(super) fn popout(&self) -> bool {
        self.popout
    }

    pub(super) fn rehosting(&self) -> bool {
        self.rehosting
    }

    pub(super) fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        if value {
            self.close_color_popup(cx);
        }
        self.rehosting = value;
        if !value {
            self.transition = None;
        }
        cx.notify();
    }

    pub(super) fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }

    pub(super) fn mount(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout
    }

    pub(super) fn replace_host(
        &mut self,
        mount: utility_mount::MountReceipt,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        inputs: [Entity<InputState>; 7],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.retire_picker(cx);
        self.choice = None;
        self.jump = jump::Paint::default();
        self.mount = mount;
        self.host = host;
        self.native = native;
        self.subscriptions.clear();
        self.fields.replace_inputs(inputs, cx);
        self.remount_trail_picker(window, cx);
        self.subscriptions = self.fields.subscribe(window, cx, Self::edit);
        cx.notify();
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.retire_picker(cx);
        self.choice = None;
        self.jump = jump::Paint::default();
        self.close_color_popup(cx);
        self.navigation = None;
        self.open = false;
        self.mount_owner.retire();
        self.transition = None;
        self.subscriptions.clear();
        self.queued_edits.clear();
        cx.notify();
    }

    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open
            && !self.popout
            && !self.rehosting
            && self.mount.is_current()
            && self.floating_mount() == mount
    }

    pub(super) fn floating_mount(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }

    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_focus(window, cx) {
            self.mounted_panel_focus().focus(window, cx);
        }
    }

    fn mounted_panel_focus(&self) -> &FocusHandle {
        if !self.popout && self.collapsed {
            &self.collapse_focus
        } else {
            &self.focus
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        if !self.popout && self.collapsed {
            return self.collapse_focus.is_focused(window);
        }
        self.focus.contains_focused(window, cx)
            || !self.popout && (self.collapse_focus.is_focused(window) || self.resize_focus.is_focused(window))
    }

    pub(super) fn focus_pointer(
        &self,
        kind: floating_workspace::PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            floating_workspace::PointerKind::Resize if !self.popout && !self.collapsed => {
                self.resize_focus.focus(window, cx)
            }
            _ => self.mounted_panel_focus().focus(window, cx),
        }
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        !self.popout && !self.collapsed && self.resize_focus.is_focused(window)
    }

    fn close_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.picker.is_some()
            || !self.current_window(window)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let mount = self.floating_mount();
        self.close(cx);
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root.gesture_settings.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open() && view.floating_mount() == mount
                }) {
                    root.gesture_settings = None;
                    root.floating_workspace.unmount(FLOATING_KEY);
                    root.focus_focused_floating_window(window, cx);
                    cx.notify();
                }
            });
        });
    }

    pub(super) fn set_host_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.set_error_from_host(error);
        cx.notify();
    }

    pub(super) fn set_error_from_host(&mut self, error: Option<String>) {
        self.error = error;
    }

    fn current_window(&self, window: &Window) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && !self.rehosting
            && self.native.is_some()
            && checked_native_window(window).ok().flatten() == self.native
    }

    fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() || !self.current_window(window) {
            return;
        }
        if self.busy {
            if self.applying_live && edit.is_text_change() {
                trail_color::queue_edit(&mut self.queued_edits, edit);
            }
            return;
        }
        let Some(session) = &self.session else { return };
        let Some(staged) = session.stage_live_edit(|settings| {
            edit.clone().apply(settings);
        }) else {
            return;
        };
        let submitted_title = match edit {
            Edit::AddTitle(title) => Some(title),
            _ => None,
        };
        self.run(Work::Live(Box::new(staged), submitted_title), window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        if self.busy() || self.fields.has_unapplied_draft(session.shown(), cx) {
            return;
        }
        let Some((baseline, desired)) = session.pending_save() else {
            return;
        };
        self.run(
            Work::Save {
                baseline: Box::new(baseline.clone()),
                desired: Box::new(desired.clone()),
            },
            window,
            cx,
        );
    }

    fn run(&mut self, work: Work, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_with_picker(work, None, window, cx)
    }

    fn run_with_picker(
        &mut self,
        work: Work,
        picker_epoch: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy || !window.is_window_active() {
            return false;
        }
        let picker_authority = match picker_epoch {
            Some(epoch) => match self.picker_operation(epoch, window, cx) {
                Some(authority) => authority,
                None => return false,
            },
            None if self.picker.is_none()
                && self.current_window(window)
                && !window.has_active_dialog(cx) =>
            {
                None
            }
            None => return false,
        };
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return false;
        };
        let root = root.read(cx);
        if !self.tracked_host(root, self.host.window_id(), native, self.popout) {
            return false;
        }
        let Some(permit) = root.restart_admission.admit() else {
            return false;
        };
        let path = root.settings_path.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let host = self.host;
        let popout = self.popout;
        let owner = self.owner.clone();
        if matches!(work, Work::Reload) {
            self.close_color_popup(cx);
        }
        self.applying_live = matches!(work, Work::Live(..));
        self.busy = true;
        self.error = None;
        self.message = None;
        window.refresh();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                mount.is_current()
                    && picker_authority.as_ref().map_or_else(
                        || current_foreground_identity() == Some(native.identity),
                        picker::PickerAuthority::current,
                    )
                    && if popout {
                        checked_hash_popup_visible(native)
                    } else {
                        #[cfg(windows)]
                        {
                            visibility.is_current_visible_revision(revision, native)
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = (&visibility, revision);
                            false
                        }
                    }
            };
            work.run(&path, &owner, current)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let submitted_title = weak
                .update(cx, |view, cx| {
                    let title = view.finish(result, cx);
                    view.refresh_picker(cx);
                    title
                })
                .ok()
                .flatten();
            if let Some(view) = weak.upgrade() {
                let delivered = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.current_window(window) {
                        view.queued_edits.clear();
                        cx.notify();
                        return;
                    }
                    if let Some(title) = submitted_title {
                        view.fields.clear_submitted_title(&title, window, cx);
                    }
                    while !view.busy
                        && let Some(edit) = view.queued_edits.pop_front()
                    {
                        view.edit(edit, window, cx);
                    }
                    cx.notify();
                });
                if delivered.is_err() {
                    let root = cx.update(|app| view.read(app).root.clone());
                    let _ = root.update(cx, |root, cx| root.recover_gesture_settings_popup(cx));
                }
            }
        })
        .detach();
        cx.notify();
        true
    }

    fn finish(
        &mut self,
        result: Result<Outcome, String>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.busy = false;
        self.applying_live = false;
        match result {
            Ok(Outcome::Loaded(durable, live)) => {
                if let Some(session) = &mut self.session {
                    session.reload(durable, live);
                } else {
                    self.session = Some(Session::new(durable, live));
                }
                self.sync_fields = true;
            }
            Ok(Outcome::Edited(edit, live, capture, submitted_title)) => {
                if let Some(session) = &mut self.session {
                    session.finish_live_edit(*edit, live);
                    if let Some(picker) = &mut self.picker {
                        picker.ignore_basis = session.shown().ignore_window_titles.clone();
                    }
                }
                if let GpuiGestureCapture::Failed(error) = capture {
                    self.error = Some(format!("Settings applied, but capture failed: {error}"));
                }
                cx.notify();
                return submitted_title;
            }
            Ok(Outcome::Saved) => {
                if let Some(session) = &mut self.session {
                    session.finish_save();
                }
                self.message = Some("Mouse Gesture Settings saved.".into());
            }
            Err(error) => {
                self.navigation = None;
                self.queued_edits.clear();
                self.error = Some(error);
            }
        }
        cx.notify();
        None
    }
}

impl Render for GestureSettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let measure = self.prepare_navigation(window, cx);
        let shown = self.session.as_ref().map(Session::shown);
        if self.sync_fields
            && self.current_window(window)
            && let Some(shown) = shown
        {
            self.fields.reload(shown, window, cx);
            self.trail_picker.hsv = self.trail_colors.project(shown.trail_color).into();
            self.sync_fields = false;
        }
        self.retire_stale_choice(window, cx);
        let mut publisher = self.prepare_jump(cx);
        let popup = if self.choice.is_some() { self.render_choice(publisher.take(), window, cx) } else { None };
        let shown = self.session.as_ref().map(Session::shown);
        let disabled = self.rehosting || self.busy() || self.picker.is_some();
        let unapplied_draft = shown.is_some_and(|shown| self.fields.has_unapplied_draft(shown, cx));
        let can_save = self
            .session
            .as_ref()
            .is_some_and(|session| session.pending_save().is_some())
            && !disabled
            && !unapplied_draft;
        let handle = cx.weak_entity();
        let on_edit: EditHandler = Rc::new(move |edit, window, app| {
            let _ = handle.update(app, |view, cx| view.edit(edit, window, cx));
        });
        let open_picker = cx.listener(|view, _: &ClickEvent, window, cx| {
            view.open_window_picker(window, cx);
        });
        let palette = appearance::current(cx).palette;
        let metrics = appearance::current(cx).metrics;
        let border = appearance::to_hsla(palette.control_border);
        let footer = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .pt(px(7.0))
            .border_t_1()
            .border_color(border)
            .child(
                self.jump.button(Button::new("mouse-gesture-settings-reload")
                    .label("Reload")
                    .small()
                    .h(px(28.0))
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.run(Work::Reload, window, cx);
                    })), "Reload mouse gesture settings", u64::MAX - 2, !disabled, cx),
            )
            .child(
                self.jump.button(Button::new("mouse-gesture-settings-save")
                    .label("Save")
                    .small()
                    .h(px(28.0))
                    .disabled(!can_save)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))), "Save mouse gesture settings", u64::MAX - 1, can_save, cx),
            )
            .child(
                self.jump.button(Button::new("mouse-gesture-settings-close")
                    .label("Close")
                    .small()
                    .h(px(28.0))
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| view.request_close(window, cx))), "Close mouse gesture settings", u64::MAX, !disabled, cx),
            )
            .child(
                Button::new("mouse-gesture-settings-rehost")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .small()
                    .h(px(28.0))
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| view.native_rehost(window, cx))),
            );
        div()
            .id("mouse-gesture-settings")
            .key_context("MouseGestureSettings")
            .role(Role::Group)
            .aria_label("Mouse Gesture Settings")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && event.keystroke.key == "escape"
                    && view.trail_picker.focused_popup(window, cx)
                    && view.color_popup_current(window, cx)
                {
                    view.trail_picker.focus.focus(window, cx);
                    view.close_color_popup(cx);
                    cx.stop_propagation();
                } else if view.popout
                    && event.keystroke.modifiers == Modifiers::default()
                    && event.keystroke.key == "escape"
                    && !window.has_active_dialog(cx)
                {
                    view.request_close(window, cx);
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .gap_1()
            .p(px(9.0))
            .child(
                div().flex().flex_col().gap(px(3.0))
                    .child(Label::new("Gesture behavior")
                        .text_size(px(metrics.heading_text_size * (17.0 / 18.0)))
                        .line_height(px(18.0)))
                    .child(Label::new("Changes apply immediately. Save persists them; Close does not undo them.")
                        .text_size(px(metrics.small_text_size * (11.0 / 12.0)))
                        .line_height(px(14.0)).text_color(cx.theme().muted_foreground))
                    .child(Label::new("Saved summaries show committed settings.")
                        .text_size(px(metrics.small_text_size * (11.0 / 12.0)))
                        .line_height(px(14.0)).text_color(cx.theme().muted_foreground)),
            )
            .child(
                div()
                    .id("mouse-gesture-settings-body")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(shown.is_none() && disabled, |body| {
                        body.child(Label::new("Loading gesture settings…"))
                    })
                    .when_some(shown, |body, shown| {
                        body.child(self.fields.render(
                            shown,
                            disabled,
                            disabled && !self.applying_live,
                            on_edit,
                            open_picker,
                            self.swatch(window, cx),
                            measure,
                            self.jump.clone(),
                            choices::ChoiceOwner {
                                editor: cx.weak_entity(),
                                mount: self.mount.clone(),
                            },
                        ))
                    }),
            )
            .when(unapplied_draft && !self.busy(), |form| {
                form.child(Label::new("Finish editing or reload before saving."))
            })
            .when_some(
                self.error.clone().or_else(|| self.message.clone()),
                |form, message| form.child(Label::new(message)),
            )
            .child(footer)
            .children(publisher)
            .children(popup)
    }
}

enum GestureOrigin {
    Search,
    Menu,
    Settings(GestureOpenRequest),
}

impl RootWindow {
    pub(super) fn open_gesture_settings_from_settings(
        &mut self, request: GestureOpenRequest, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.open_gesture_settings_for_origin(GestureOrigin::Settings(request), window, cx);
    }

    pub(super) fn open_gesture_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_gesture_settings_for_origin(GestureOrigin::Search, window, cx);
    }

    pub(super) fn open_gesture_settings_from_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_gesture_settings_for_origin(GestureOrigin::Menu, window, cx);
    }

    fn open_gesture_settings_for_origin(
        &mut self,
        origin: GestureOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MouseGestures)
            || (matches!(&origin, GestureOrigin::Search) && !self.gesture_membership_enabled())
        {
            return;
        }
        let origin_current = match &origin {
            GestureOrigin::Search => {
                self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            }
            GestureOrigin::Menu => self.settings_menu_open,
            GestureOrigin::Settings(request) => request.current(self, cx),
        };
        if self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !origin_current
        {
            return;
        }
        let Some(native) = self.native_window.filter(|native| {
            checked_native_window(window).ok().flatten() == Some(*native)
                && current_foreground_identity() == Some(native.identity)
        }) else {
            return;
        };
        let Some(owner) = self.gesture_owner.clone() else {
            self.gesture_status = Some("Mouse Gestures is unavailable.".into());
            cx.notify();
            return;
        };
        let request = match origin {
            GestureOrigin::Settings(request) => Some(request),
            GestureOrigin::Menu => {
                self.root_menu_action_routed_focus = true;
                None
            }
            GestureOrigin::Search => None,
        };
        if let Some(view) = &self.gesture_settings {
            let state = view.read(cx);
            if state.open() {
                if let Some(child) = state.visible_picker_for_parent(self) {
                    let root = cx.weak_entity();
                    window.defer(cx, move |_, app| {
                        let valid = root.upgrade().is_some_and(|root| {
                            let root = root.read(app);
                            current_foreground_identity() == Some(native.identity)
                                && root.gesture_settings.as_ref().is_some_and(|editor| {
                                    editor.read(app).visible_picker_for_parent(root) == Some(child)
                                })
                        });
                        if valid {
                            let _ = activate_native_window(child);
                        }
                    });
                    return;
                }
                if state.rehosting || state.picker.is_some() {
                    return;
                }
                if state.popout() {
                    if self.gesture_settings_popup.is_some() {
                        self.reveal_gesture_settings_popup(request, window, cx);
                    } else {
                        self.recover_gesture_settings_popup(cx);
                    }
                    return;
                }
                let mount = state.floating_mount();
                if !state.current_window(window) || !self.floating_workspace.is_mounted(FLOATING_KEY, mount) {
                    return;
                }
                let view = view.clone();
                self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
                if self.floating_workspace.focused_window() == Some(FLOATING_KEY) {
                    view.update(cx, |editor, cx| {
                        editor.accept_navigation(request.and_then(GestureOpenRequest::into_navigation), Some(self), window, cx);
                    });
                    cx.notify();
                }
                return;
            }
        }
        self.gesture_settings_retiring
            .retain(|popup| popup.native_window.is_none_or(native_window_is_valid));
        if self.gesture_settings_popup.is_some() || !self.gesture_settings_retiring.is_empty() {
            return;
        }
        let root = cx.weak_entity();
        let host = window.window_handle();
        let view =
            cx.new(|cx| GestureSettingsEditor::new(root, owner, host, Some(native), window, cx));
        let mount = view.read(cx).floating_mount();
        self.gesture_settings = Some(view.clone());
        if request.is_some() {
            self.floating_workspace.mount_client_beside(
                FLOATING_KEY, mount, settings_editor::FLOATING_KEY, FLOATING_DEFAULT_SIZE,
            );
        } else {
            self.floating_workspace.mount(FLOATING_KEY, mount);
        }
        self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        let key = multi_launcher::settings::UtilityToolKey::parse(host::KEY).ok();
        let prefers_popup = key.is_some_and(|key| {
            self.utility_presentations.preference(key)
                == Some(multi_launcher::settings::RememberedPresentation::Popout)
        });
        if let Some(key) = key {
            let preferred = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .preference(key);
            if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preferred {
                self.floating_workspace
                    .set_preferred_size(FLOATING_KEY, size);
            }
        }
        let view = view.downgrade();
        window.defer(cx, move |window, app| {
            let _ = view.update(app, |view, cx| {
                if !view.floating_mount_is_current(mount) || !view.current_window(window) {
                    return;
                }
                let Some(root) = view.root.upgrade() else { return; };
                let root = root.read(cx);
                if root.gesture_settings.as_ref().is_none_or(|editor| editor.entity_id() != cx.entity_id())
                    || !root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                {
                    return;
                }
                if request.as_ref().is_some_and(|request| {
                    !request.current(root, cx)
                        || root.floating_workspace.focused_window() != Some(FLOATING_KEY)
                        || current_foreground_identity() != Some(native.identity)
                }) {
                    // The form was already mounted. Finish loading it without
                    // reviving a stale navigation or moving it to another host.
                    view.start(window, cx);
                    return;
                }
                if prefers_popup && view.request_rehost(true, window, cx) {
                    if let Some(transition) = &mut view.transition {
                        transition.navigation = request;
                    }
                } else {
                    if !prefers_popup {
                        view.accept_navigation(request.and_then(GestureOpenRequest::into_navigation), None, window, cx);
                    }
                    view.start(window, cx);
                }
            });
        });
        cx.notify();
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.gesture_settings.as_ref()?.clone();
    let mount = view.read(cx).floating_mount();
    if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
        return None;
    }
    Some(
        FloatingSettings {
            root: cx.weak_entity(),
            view,
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct FloatingSettings {
    root: WeakEntity<RootWindow>,
    view: Entity<GestureSettingsEditor>,
    mount: floating_workspace::MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for FloatingSettings {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx) {
                    self.frame(root, window, cx)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl FloatingSettings {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self {
            view,
            mount,
            metrics,
            palette,
            ..
        } = self;
        let editor = view.read(cx);
        let collapsed = editor.collapsed;
        let chrome_disabled = editor.busy() || editor.picker.is_some();
        let focused = editor.owns_focus(window, cx);
        let resize_focus = editor.resize_focus.clone();
        let collapse_focus = editor.collapse_focus.clone();
        let preferred = root.floating_workspace.preferred_size(FLOATING_KEY, FLOATING_DEFAULT_SIZE);
        let fitted = root
            .floating_workspace
            .fit_client_window_with_compact_title(
                FLOATING_KEY,
                preferred,
                collapsed.then_some(ATTACHED_COMPACT_TITLE),
            )?;
        let movement = root.floating_workspace.reserve_capture(
            FLOATING_KEY,
            mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize = root.floating_workspace.reserve_capture(
            FLOATING_KEY,
            mount,
            floating_workspace::PointerKind::Resize,
        )?;
        let title_drag = div()
            .id("gesture-settings-title-drag")
            .role(Role::Group)
            .aria_label("Mouse Gesture Settings title bar drag region")
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new("Mouse Gesture Settings")
                    .text_size(px(metrics.heading_text_size))
                    .truncate(),
            );
        let title_drag = floating_workspace::pointer_region(
            title_drag,
            movement,
            if collapsed {
                fitted.drag_visible_size()
            } else {
                fitted
            },
            cx,
        );
        let collapse_view = view.clone();
        let frame_close = view.clone();
        let title = div()
            .id("gesture-settings-title")
            .role(Role::Group)
            .aria_label("Mouse Gesture Settings title bar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(ATTACHED_TITLE_HEIGHT))
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(if focused {
                palette.control_active_fill
            } else {
                palette.panel_surface
            }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(
                Button::new("gesture-settings-collapse")
                    .child(Label::new(if collapsed { "▶" } else { "▼" }).text_size(px(14.0)))
                    .accessibility_label(if collapsed {
                        "Expand Mouse Gesture Settings"
                    } else {
                        "Collapse Mouse Gesture Settings"
                    })
                    .small()
                    .ghost()
                    .w(px(28.0))
                    .px_0()
                    .track_focus(&collapse_focus)
                    .tab_stop(true)
                    .disabled(chrome_disabled)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        collapse_view.update(cx, |view, cx| {
                            if !view.busy()
                                && view.picker.is_none()
                                && view.floating_mount_is_current(mount)
                                && view.current_window(window)
                                && !window.has_active_dialog(cx)
                            {
                                view.close_color_popup(cx);
                                view.navigation = None;
                                view.collapsed = !view.collapsed;
                                view.collapse_focus.focus(window, cx);
                                cx.notify();
                            }
                        });
                        cx.notify();
                    })),
            )
            .child(title_drag)
            .child(
                Button::new("gesture-settings-frame-close")
                    .child(Label::new("×").text_size(px(20.0)))
                    .accessibility_label("Close Mouse Gesture Settings")
                    .small()
                    .ghost()
                    .w(px(28.0))
                    .px_0()
                    .disabled(chrome_disabled)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        frame_close.update(cx, |view, cx| {
                            if view.floating_mount_is_current(mount) {
                                view.close_attached(window, cx);
                            }
                        });
                    })),
            );
        let grip = div()
            .id("gesture-settings-resize")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Mouse Gesture Settings")
            .track_focus(&resize_focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        FLOATING_KEY,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let edge = bounds.bottom_right() - point(px(2.0), px(2.0));
                        let color = appearance::to_hsla(palette.control_border);
                        for length in [4.0, 8.0, 12.0] {
                            let mut mark = gpui::PathBuilder::stroke(px(1.0));
                            mark.move_to(edge - point(px(length), px(0.0)));
                            mark.line_to(edge - point(px(0.0), px(length)));
                            if let Ok(mark) = mark.build() {
                                window.paint_path(mark, color);
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        let grip = floating_workspace::pointer_region(grip, resize, fitted, cx);
        let close_view = view.clone();
        let frame = floating_workspace::floating_frame(
            "gesture-settings-frame".into(),
            "Mouse Gesture Settings",
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.window_surface),
            appearance::to_hsla(if focused {
                palette.focus
            } else {
                palette.control_border
            }),
            metrics.corner_radius,
            title,
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_hidden()
                .when(!collapsed, |body| body.child(view).child(grip)),
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FLOATING_KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && event.keystroke.key == "escape"
                && root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                && !window.has_active_dialog(cx)
            {
                close_view.update(cx, |view, cx| view.close_attached(window, cx));
                cx.stop_propagation();
            }
        }))
        .into_any_element();
        Some(frame)
    }
}
