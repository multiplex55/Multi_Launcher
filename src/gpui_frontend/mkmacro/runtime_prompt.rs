//! One independent, modeless native prompt per waiting macro worker.
use super::*;
use multi_launcher::mkmacro::{PendingPrompt, PromptResponse, RuntimeState};
use utility_mount::{MountOwner, MountReceipt};

use utility_host::{MacroChildKind, MacroGeometry};

fn prompt_client(
    kind: MacroChildKind, preferred: Option<PreferredWindowSize>, chrome: (f32, f32),
) -> (f32, f32) {
    let (factory, minimum) = kind.sizes();
    let Some(size) = preferred else { return factory; };
    let maximum = if kind == MacroChildKind::Parameters { 720. } else { f32::MAX };
    ((size.width - chrome.0).clamp(minimum.0, maximum),
        (size.height - chrome.1).clamp(minimum.1, maximum))
}

pub(super) fn prepare_native(root: &RootWindow, kind: MacroChildKind, native: NativeWindow) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, WS_EX_TOPMOST,
        },
    };
    let target = checked_geometry_target(native).ok_or("Missing prompt window.")?;
    let key = UtilityToolKey::parse(kind.key()).map_err(|_| "Unregistered Macro prompt size.")?;
    let preferred = match root.utility_size_store.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner).preference(key)
    {
        multi_launcher::settings::UtilitySizePreference::Preferred(size) => Some(size),
        _ => None,
    };
    let metrics = native_window_metrics(target, 1.)?.ok_or("Could not measure the macro prompt.")?;
    let chrome = (
        (metrics.outer.width() - metrics.client_width).max(0) as f32 / metrics.scale_factor,
        (metrics.outer.height() - metrics.client_height).max(0) as f32 / metrics.scale_factor,
    );
    let geometry = utility_host::default_popup_geometry(metrics, prompt_client(kind, preferred, chrome))
        .ok_or("Could not measure the macro prompt.")?;
    let minimum = kind.sizes().1;
    restore_native_window_geometry(target, Some(geometry), (minimum.0 as i32, minimum.1 as i32), 1.)?;
    if !native_window_is_valid(native) {
        return Err("The macro prompt window changed.".into());
    }
    let hwnd = HWND(native.identity.hwnd as *mut _);
    // SAFETY: this GPUI HWND is still owned by the captured process and UI thread.
    unsafe {
        SetWindowPos(
            hwnd, HWND_TOPMOST, 0, 0, 0, 0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        )
    }
    .map_err(|error| format!("Could not keep the macro prompt on top: {error}"))?;
    if !native_window_is_valid(native)
        // SAFETY: the same identity was rechecked after changing the Z order.
        || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0
    {
        return Err("Windows did not keep the macro prompt on top.".into());
    }
    Ok(())
}

#[derive(Clone)]
struct Instance {
    run: u64,
    request: u64,
    mount: MountReceipt,
}

impl Instance {
    fn owns(&self, other: &Self) -> bool {
        self.run == other.run && self.request == other.request
            && self.mount.matches(&other.mount) && self.mount.is_current()
    }
}

pub(super) struct Host {
    owner: MountOwner,
    instance: Instance,
    window: AnyWindowHandle,
    pane: Entity<Pane>,
    closed: Subscription,
    geometry: Option<MacroGeometry>,
}

impl Host {
    fn retire(self, app: &mut App) {
        self.owner.retire();
        // GPUI invokes close observers inline. This path already holds the root
        // lease, including when presentation failed before host installation.
        drop(self.closed);
        self.pane.update(app, |pane, _| pane.cancel());
        let _ = self.window.update(app, |_, window, _| window.remove_window());
    }

    fn open(
        launcher: &RootWindow,
        run: u64,
        pending: PendingPrompt,
        cx: &mut Context<RootWindow>,
    ) -> Result<Self, String> {
        let owner = MountOwner::default();
        let instance = Instance { run, request: pending.request.id, mount: owner.attach() };
        let local = instance.clone();
        let title = pending.request.title.clone();
        let kind = MacroChildKind::RuntimePrompt;
        let (client, _) = kind.sizes();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(client.0), px(client.1)), cx)),
            titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
            show: false,
            focus: false,
            ..Default::default()
        };
        let (window, pane) = gpui_kit::open_window(options, cx, move |window, app| {
            window.set_window_title(&title);
            let input = app.new(|cx| InputState::new(window, cx)
                .placeholder("Enter a value")
                .default_value(pending.request.default_value.clone()));
            let pane = app.new(|cx| Pane {
                host: window.window_handle(),
                native: checked_native_window(window).ok().flatten(),
                instance: local,
                pending: Some(pending),
                input,
                focus: cx.focus_handle(),
            });
            let close = pane.downgrade();
            window.on_window_should_close(app, move |window, app| {
                let _ = close.update(app, |pane, _| {
                    if pane.host == window.window_handle() {
                        pane.cancel();
                    }
                });
                true
            });
            pane
        }).map_err(|error| format!("Could not open the macro prompt: {error}"))?;
        let id = window.window_id();
        let expected = instance.clone();
        let root = cx.entity().downgrade();
        let closed = cx.on_window_closed(move |app, closed| {
            if id != closed || !expected.mount.is_current() { return; }
            let _ = root.update(app, |root, cx| {
                let slot = &mut root.mkmacro_playback.prompt;
                if slot.as_ref().is_some_and(|host|
                    host.window.window_id() == closed && host.instance.owns(&expected))
                    && let Some(host) = slot.take()
                {
                    host.owner.retire();
                    host.pane.update(cx, |pane, _| pane.cancel());
                }
            });
        });
        let mut host = Self { owner, instance, window, pane, closed, geometry: None };
        let shown = window.update(cx, |_, window, app| {
            let pane = host.pane.read(app);
            let native = pane.native.ok_or("Missing native macro prompt.")?;
            prepare_native(launcher, kind, native)?;
            if !pane.live() || !pane.current(window) {
                return Err("The macro prompt was withdrawn.".to_owned());
            }
            let focus = pane.input.focus_handle(app);
            set_native_window_visible(native, true)?;
            activate_native_window(native)?;
            focus.focus(window, app);
            Ok(native)
        }).map_err(|error| error.to_string()).and_then(|result| result);
        let native = match shown {
            Ok(native) => native,
            Err(error) => {
                host.retire(cx);
                return Err(error);
            }
        };
        let mount = host.instance.mount.clone();
        match MacroGeometry::attach(launcher, kind, native, mount.clone(), mount) {
            Ok(geometry) => host.geometry = Some(geometry),
            Err(error) => tracing::warn!(%error, "could not observe macro prompt geometry"),
        }
        Ok(host)
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn mkmacro_runtime_geometry(&self, app: &App) -> Option<(&MacroGeometry, AnyWindowHandle)> {
        let host = self.mkmacro_playback.prompt.as_ref()?;
        let pane = host.pane.read(app);
        let geometry = host.geometry.as_ref()?;
        let mount = &host.instance.mount;
        (self.mkmacro_playback.active_id() == Some(host.instance.run)
            && pane.live() && host.instance.owns(&pane.instance) && pane.host == host.window
            && geometry.current(MacroChildKind::RuntimePrompt, mount, mount))
            .then_some((geometry, host.window))
    }

    pub(in crate::gpui_frontend) fn with_mkmacro_runtime_geometry<R>(
        &mut self, f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        Some(f(&mut self.mkmacro_playback.prompt.as_mut()?.geometry))
    }

    pub(in crate::gpui_frontend) fn drain_mkmacro_prompt(&mut self, cx: &mut Context<Self>) {
        let playback = &mut self.mkmacro_playback;
        let run = playback.active_id();
        if playback.prompt.as_ref().is_some_and(|host|
            Some(host.instance.run) != run || !host.pane.read(cx).live())
            && let Some(host) = playback.prompt.take()
        {
            host.retire(cx);
        }
        let Some(pending) = playback.lifetime.prompts.take_pending() else { return; };
        if !pending.is_live() { return; }
        let (Some(run), Some(_permit), None, Some(RuntimeState::Running | RuntimeState::Paused)) =
            (run, self.restart_admission.admit(), playback.prompt.as_ref(), playback.active_state())
        else {
            pending.respond(PromptResponse::Cancelled);
            return;
        };
        match Host::open(self, run, pending, cx) {
            Ok(host) => self.mkmacro_playback.prompt = Some(host),
            Err(error) => tracing::warn!(%error, "could not present the macro input prompt"),
        }
    }
}

struct Pane {
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    instance: Instance,
    pending: Option<PendingPrompt>,
    input: Entity<InputState>,
    focus: FocusHandle,
}

impl Pane {
    fn live(&self) -> bool {
        self.instance.mount.is_current() && self.pending.as_ref().is_some_and(|pending|
            pending.request.id == self.instance.request && pending.is_live())
    }

    fn current(&self, window: &Window) -> bool {
        self.host == window.window_handle() && self.native.is_some_and(|native|
            native_window_is_valid(native) && checked_native_window(window) == Ok(Some(native)))
    }

    fn cancel(&mut self) {
        if let Some(pending) = self.pending.take().filter(PendingPrompt::is_live) {
            pending.respond(PromptResponse::Cancelled);
        }
    }

    fn handle_key(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if (submit && !self.input.focus_handle(cx).is_focused(window))
            || self.input.read(cx).has_active_composition()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        self.finish(submit, window, cx);
    }

    fn finish(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.live() || !self.current(window) || !window.is_window_active()
            || self.native.map(|native| native.identity) != current_foreground_identity()
        {
            return;
        }
        if submit {
            if let Some(pending) = self.pending.take() {
                pending.respond(PromptResponse::Submitted(self.input.read(cx).value().to_string()));
            }
        } else {
            self.cancel();
        }
        window.remove_window();
    }
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = self.pending.as_ref() else { return Empty.into_any_element(); };
        let metrics = appearance::current(cx).metrics;
        div().id("mkmacro-runtime-prompt").role(Role::Group)
            .aria_label(pending.request.title.clone()).track_focus(&self.focus)
            .size_full().flex().flex_col().p_2().gap(px(4.)).overflow_y_scroll()
            // Bound input actions run before the raw key-down listener.
            .capture_action(cx.listener(|pane, action: &gpui_kit::base::input::Enter, window, cx| {
                if !action.secondary && !action.shift { pane.handle_key(true, window, cx); }
            }))
            .capture_action(cx.listener(|pane, _: &gpui_kit::base::input::Escape, window, cx| {
                pane.handle_key(false, window, cx);
            }))
            .capture_key_down(cx.listener(|pane, event: &KeyDownEvent, window, cx| {
                if event.is_held || event.keystroke.modifiers != Modifiers::default() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => pane.handle_key(true, window, cx),
                    "escape" => pane.handle_key(false, window, cx),
                    _ => {}
                }
            }))
            .child(Label::new(pending.request.prompt.clone()).text_size(px(metrics.body_text_size)))
            .child(Styled::h(Input::new(&self.input).small().aria_label("Enter a value")
                .text_size(px(metrics.body_text_size)), px(24.)))
            .child(div().flex().items_center().gap(px(metrics.item_spacing_x)).flex_shrink_0()
                .child(Button::new("mkmacro-prompt-ok").label("OK").small().h(px(28.))
                    .tab_stop(true).on_click(cx.listener(|pane, _, window, cx| pane.finish(true, window, cx))))
                .child(Button::new("mkmacro-prompt-cancel").label("Cancel").small().h(px(28.))
                    .tooltip("Cancel stops the running macro").tab_stop(true)
                    .on_click(cx.listener(|pane, _, window, cx| pane.finish(false, window, cx)))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::{PromptBackend, PromptRequest, RunControl};

    #[::core::prelude::v1::test]
    fn mkmacro_prompt_clients_use_distinct_factories_and_convert_outer_sizes_once() {
        let chrome = (16., 40.);
        let parameters = MacroChildKind::Parameters;
        let runtime = MacroChildKind::RuntimePrompt;
        assert_eq!(prompt_client(parameters, None, chrome), (460., 440.));
        assert_eq!(prompt_client(runtime, None, chrome), (420., 150.));
        let preferred = Some(PreferredWindowSize { width: 540., height: 400. });
        assert_eq!(prompt_client(parameters, preferred, chrome), (524., 360.));
        assert_eq!(prompt_client(runtime, preferred, chrome), (524., 360.));
        let wide = Some(PreferredWindowSize { width: 940., height: 220. });
        assert_eq!(prompt_client(parameters, wide, chrome), (720., 240.));
        assert_eq!(prompt_client(runtime, wide, chrome), (924., 180.));
    }

    #[::core::prelude::v1::test]
    fn prompt_close_requires_exact_live_mount_run_and_request() {
        let owner = MountOwner::default();
        let first = Instance { run: 1, request: 3, mount: owner.attach() };
        assert!(first.owns(&first.clone()));
        assert!(!first.owns(&Instance { request: 4, ..first.clone() }));
        assert!(!first.owns(&Instance { run: 2, ..first.clone() }));
        let replacement = Instance { mount: MountOwner::default().attach(), ..first.clone() };
        assert!(!replacement.owns(&first));
        owner.retire();
        assert!(!first.owns(&first));
        assert!(replacement.owns(&replacement));
    }

    #[::core::prelude::v1::test]
    fn prompt_event_pump_wakes_for_publication_and_stop_after_take() {
        let services = playback::Lifetime::default();
        let (tx, rx) = std::sync::mpsc::channel();
        services.bind_wake(tx);
        let control = Arc::new(RunControl::default());
        control.reset();
        let worker = control.clone();
        let broker = services.prompts.clone();
        let task = std::thread::spawn(move || broker.prompt(PromptRequest {
            id: 7, title: "Title".into(), prompt: "Question".into(), default_value: "seed".into(),
        }, &worker));
        let timeout = std::time::Duration::from_secs(3);
        rx.recv_timeout(timeout).unwrap();
        assert!(services.take_prompt_wake());
        assert!(!services.take_prompt_wake());
        let pending = services.prompts.take_pending().unwrap();
        assert!(pending.is_live());
        control.stop();
        rx.recv_timeout(timeout).unwrap();
        assert!(services.take_prompt_wake());
        assert!(!pending.is_live());
        assert!(task.join().unwrap().is_err());
    }
}
