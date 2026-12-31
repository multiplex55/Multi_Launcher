//! A separate input window keeps the originating hotkey and target bound to one request.
use super::*;
use utility_host::{MacroChildKind, MacroGeometry};
use super::super::super::invocation_parameters::Field;
use multi_launcher::mkmacro::invocation_prompt::CheckedPromptLease;
use multi_launcher::mkmacro::{MkInvocationValues, MkParameterInputKind, MkValueType, prepare_parameters};

pub(in crate::gpui_frontend::mkmacro::playback) struct Host {
    token: Arc<()>,
    edge: Edge,
    flight: Flight,
    lease: CheckedPromptLease,
    window: AnyWindowHandle,
    closed: Subscription,
    mount: utility_mount::MountReceipt,
    geometry: Option<MacroGeometry>,
}

struct Pane {
    root: WeakEntity<RootWindow>,
    token: Arc<()>,
    native: Option<NativeWindow>,
    window: AnyWindowHandle,
    fields: Vec<Field>,
    focus: FocusHandle,
    error: Option<String>,
}

impl Host {
    pub(super) fn open(launcher: &RootWindow, mut edge: Edge, flight: Flight, lease: CheckedPromptLease,
        cx: &mut Context<RootWindow>) -> Result<Self, String> {
        let origin = edge.origin.filter(|origin| origin.process_id != std::process::id())
            .ok_or("The original external window is unavailable.")?;
        if !native_window_is_valid(NativeWindow { identity: origin }) {
            return Err("The original external window was closed.".into());
        }
        edge.foreground = Some(origin);
        let item = edge.document.macros.iter().find(|item| item.id == edge.id)
            .ok_or("The macro was removed.")?;
        let parameters = item.signature.parameters.clone();
        let title = format!("Macro parameters — {}", item.name);
        let token = Arc::new(());
        let local = token.clone();
        let root = cx.entity().downgrade();
        let kind = MacroChildKind::Parameters;
        let (client, minimum) = kind.sizes();
        let (window, pane) = gpui_kit::open_window(WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(client.0), px(client.1)), cx)),
            window_min_size: Some(size(px(minimum.0), px(minimum.1))),
            titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
            show: false, focus: false, ..Default::default()
        }, cx, move |window, app| {
            window.set_window_title(&title);
            let fields = parameters.into_iter().map(|parameter| Field::new(parameter, window, app)).collect();
            app.new(|cx| Pane {
                root, token: local, native: checked_native_window(window).ok().flatten(),
                window: window.window_handle(), fields, focus: cx.focus_handle(), error: None,
            })
        }).map_err(|error| format!("Could not open macro parameters: {error}"))?;
        let id = window.window_id();
        let expected = token.clone();
        let root = cx.entity().downgrade();
        let closed = cx.on_window_closed(move |app, closed| {
            if closed == id {
                let _ = root.update(app, |root, _| root.cancel_hotkey_prompt(&expected));
            }
        });
        let shown = window.update(cx, |_, window, app| {
            let (native, focus) = {
                let pane = pane.read(app);
                let native = pane.native.ok_or("Missing native macro prompt.")?;
                let focus = pane.fields.first().map(|field| field.input.focus_handle(app))
                    .unwrap_or_else(|| pane.focus.clone());
                (native, focus)
            };
            super::super::super::runtime_prompt::prepare_native(launcher, kind, native)?;
            set_native_window_visible(native, true)?;
            activate_native_window(native)?;
            if current_foreground_identity() != Some(native.identity) {
                return Err("Could not activate macro parameters.".to_owned());
            }
            focus.focus(window, app);
            Ok(native)
        }).map_err(|error| error.to_string()).and_then(|result| result);
        let native = match shown {
            Ok(native) => native,
            Err(error) => {
                drop(closed);
                let _ = window.update(cx, |_, window, _| window.remove_window());
                return Err(error);
            }
        };
        let mount = utility_mount::MountOwner::default().attach();
        let geometry = match MacroGeometry::attach(launcher, kind, native, mount.clone(), mount.clone()) {
            Ok(geometry) => Some(geometry),
            Err(error) => {
                tracing::warn!(%error, "could not observe Macro parameters geometry");
                None
            }
        };
        Ok(Self { token, edge, flight, lease, window, closed, mount, geometry })
    }

    fn matches(&self, token: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.token, token) && self.lease.is_current()
    }

    pub(super) fn current_route(&self, owner: &Owner) -> bool {
        self.lease.is_current() && owner.route_current(&self.edge)
            && self.origin().is_some()
    }

    fn origin(&self) -> Option<ForegroundIdentity> {
        self.edge.origin.filter(|origin| {
            if origin.process_id == std::process::id()
                || !native_window_is_valid(NativeWindow { identity: *origin }) { return false; }
            match PreparedExplicitRun::required_kind(&self.edge.document, self.edge.id) {
                Ok(ExplicitRunKind::Keyboard) => self.edge.target.is_some_and(|target|
                    target.window() == (origin.hwnd, origin.process_id, origin.thread_id)),
                Ok(_) => true,
                Err(_) => false,
            }
        })
    }

    pub(super) fn retire(self, app: &mut App) {
        drop(self.closed);
        let _ = self.window.update(app, |_, window, _| window.remove_window());
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn mkmacro_parameters_geometry(&self) -> Option<(&MacroGeometry, AnyWindowHandle)> {
        let host = self.mkmacro_playback.hotkey_prompt.as_ref()?;
        let geometry = host.geometry.as_ref()?;
        (host.current_route(&self.mkmacro_playback.lifetime.hotkeys)
            && geometry.current(MacroChildKind::Parameters, &host.mount, &host.mount))
            .then_some((geometry, host.window))
    }

    pub(in crate::gpui_frontend) fn with_mkmacro_parameters_geometry<R>(
        &mut self, f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        Some(f(&mut self.mkmacro_playback.hotkey_prompt.as_mut()?.geometry))
    }

    fn cancel_hotkey_prompt(&mut self, token: &Arc<()>) {
        if self.mkmacro_playback.hotkey_prompt.as_ref().is_some_and(|host| Arc::ptr_eq(&host.token, token)) {
            self.mkmacro_playback.hotkey_prompt = None;
        }
    }

    fn submit_hotkey_prompt(&mut self, token: &Arc<()>, values: MkInvocationValues, cx: &mut Context<Self>) -> bool {
        let valid = self.mkmacro_playback.hotkey_prompt.as_ref().is_some_and(|host|
            host.matches(token) && host.current_route(&self.mkmacro_playback.lifetime.hotkeys)
                && self.mkmacro_playback.lifetime.hotkeys.current(&host.edge)
                && prompt_target_admitted(
                    PreparedExplicitRun::required_kind(&host.edge.document, host.edge.id).ok(),
                    host.edge.target.is_some_and(|target| target.is_current())));
        if !valid {
            self.cancel_hotkey_prompt(token);
            self.launcher_search_error = Some("The original macro target or hotkey changed.".into());
            return false;
        }
        let host = self.mkmacro_playback.hotkey_prompt.take().unwrap();
        drop(host.closed);
        self.start_hotkey_edge(host.edge, host.flight, Some(values), Some(host.lease), cx);
        true
    }
}

fn prompt_target_admitted(kind: Option<ExplicitRunKind>, target_current: bool) -> bool {
    match kind {
        None => false,
        Some(ExplicitRunKind::Keyboard) => target_current,
        Some(_) => true,
    }
}

impl Pane {
    fn numeric_current(&self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(native) = self.native.filter(|native| native_window_is_valid(*native)) else { return false; };
        Arc::ptr_eq(token, &self.token)
            && window.window_handle() == self.window
            && checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity)
            && !self.fields.iter().any(|field| field.composing(cx))
            && self.root.update(cx, |root, _| {
                root.mkmacro_playback.hotkey_prompt.as_ref().is_some_and(|host| {
                    host.mount.is_current() && host.window == self.window && host.matches(token)
                        && host.current_route(&root.mkmacro_playback.lifetime.hotkeys)
                })
            }).unwrap_or(false)
    }

    fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    fn retire(&mut self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, _| root.cancel_hotkey_prompt(token));
        window.remove_window();
    }

    fn browse(&mut self, index: usize, folder: bool, cx: &mut Context<Self>) {
        let host = self.window;
        let native = self.native;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !folder, directories: folder, multiple: false,
            prompt: Some(if folder { "Choose a folder" } else { "Choose a file" }.into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = picker.await else { return; };
            let Some(path) = paths.into_iter().next().and_then(|path| path.to_str().map(str::to_owned)) else { return; };
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |pane, cx| {
                    if pane.window != window.window_handle() || pane.native != native
                        || native.is_none_or(|native| !native_window_is_valid(native)) { return; }
                    let Some(field) = pane.fields.get(index) else { return; };
                    let expected = if folder { MkParameterInputKind::Folder } else { MkParameterInputKind::File };
                    if field.parameter.input_kind != expected { return; }
                    field.input.update(cx, |input, cx| input.set_value(path, window, cx));
                    cx.notify();
                });
            });
        }).detach();
    }

    fn finish(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native.filter(|native| native_window_is_valid(*native)) else { return; };
        if window.window_handle() != self.window || checked_native_window(window) != Ok(Some(native))
            || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        let token = self.token.clone();
        if !submit {
            self.retire(&token, window, cx);
            return;
        }
        let origin = self.root.update(cx, |root, _|
            root.mkmacro_playback.hotkey_prompt.as_ref()
                .filter(|host| host.matches(&token) && host.current_route(&root.mkmacro_playback.lifetime.hotkeys))
                .and_then(Host::origin))
            .ok().flatten();
        let Some(origin) = origin else {
            self.retire(&token, window, cx);
            return;
        };
        let mut values = MkInvocationValues::new();
        let mut parameters = Vec::new();
        for field in &self.fields {
            let value = match field.value(cx) {
                Ok(value) => value,
                Err(error) => {
                    let message = format!("{}: {error}", field.parameter.name);
                    self.fail(message, cx);
                    return;
                }
            };
            values.insert(field.parameter.id, value);
            parameters.push(field.parameter.clone());
        }
        let prepared = match prepare_parameters(&parameters, &[], &values) {
            Ok(prepared) => prepared,
            Err(error) => { self.fail(error.to_string(), cx); return; }
        };
        if !prepared.missing.is_empty() {
            self.fail("Complete all required parameters.", cx);
            return;
        }
        // Hand back only to the original live external window. The root checks
        // the route and exact keyboard control again after activation.
        let target = NativeWindow { identity: origin };
        if let Err(error) = activate_native_window(target) {
            if !native_window_is_valid(target) {
                self.retire(&token, window, cx);
                return;
            }
            self.fail(format!("Could not return focus to the original window: {error}"), cx);
            return;
        }
        if current_foreground_identity() != Some(origin) {
            self.fail("Windows has not restored the original window. Try again.", cx);
            return;
        }
        let _ = self.root.update(cx, |root, cx| root.submit_hotkey_prompt(&token, prepared.values, cx));
        window.remove_window();
    }
}

#[cfg(test)]
mod tests {
    use super::{ExplicitRunKind, prompt_target_admitted};

    #[::core::prelude::v1::test]
    fn keyboard_prompt_requires_original_current_target() {
        assert!(!prompt_target_admitted(None, true));
        assert!(!prompt_target_admitted(Some(ExplicitRunKind::Keyboard), false));
        assert!(prompt_target_admitted(Some(ExplicitRunKind::Keyboard), true));
        assert!(prompt_target_admitted(Some(ExplicitRunKind::NoInput), false));
    }
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut content = div().id("macro-hotkey-parameters").track_focus(&self.focus).size_full().flex().flex_col().p_2().gap_2()
            .overflow_y_scroll().capture_action(cx.listener(|pane, _: &gpui_kit::base::actions::Cancel, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                pane.finish(false, window, cx);
            }));
        for (index, field) in self.fields.iter().enumerate() {
            let typed_input = |input: &Entity<InputState>, label, cx: &mut Context<Self>| {
                let token = self.token.clone();
                field.typed_input(input, label, true, false, token.clone(),
                    move |pane: &Pane, window, cx| pane.numeric_current(&token, window, cx), cx)
            };
            content = content.child(Label::new(format!("{} ({})", field.parameter.name, field.parameter.value_type.label())));
            let choices = match &field.parameter.input_kind {
                MkParameterInputKind::Choice(choices) => Some(choices.clone()),
                _ if field.parameter.value_type == MkValueType::Boolean => Some(vec!["true".into(), "false".into()]),
                _ => None,
            };
            if let Some(choices) = choices {
                let input = field.input.clone();
                for (choice_index, choice) in choices.into_iter().enumerate() {
                    let value = choice.clone();
                    let input = input.clone();
                    content = content.child(Button::new(format!("macro-hotkey-choice-{index}-{choice_index}")).label(choice).small()
                        .on_click(cx.listener(move |_, _, window, cx| {
                            input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                            cx.notify();
                        })));
                }
                content = content.child(Label::new(field.input.read(cx).value().to_string()));
            } else {
                content = content.child(typed_input(&field.input, field.parameter.name.clone(), cx));
                if matches!(field.parameter.input_kind, MkParameterInputKind::File | MkParameterInputKind::Folder) {
                    let folder = field.parameter.input_kind == MkParameterInputKind::Folder;
                    content = content.child(Button::new(("macro-hotkey-browse", index)).label("Browse…").small()
                        .on_click(cx.listener(move |pane, _, _, cx| pane.browse(index, folder, cx))));
                }
            }
            if let Some(y) = &field.y { content = content.child(typed_input(y, "Y coordinate".into(), cx)); }
            if !field.parameter.description.is_empty() { content = content.child(Label::new(field.parameter.description.clone())); }
        }
        if let Some(error) = &self.error {
            content = content.child(Label::new(error.clone()).text_color(cx.theme().danger));
        }
        content.child(div().flex().gap_2()
            .child(Button::new("macro-hotkey-run").label("Run").on_click(cx.listener(|pane, _, window, cx| pane.finish(true, window, cx))))
            .child(Button::new("macro-hotkey-cancel").label("Cancel").on_click(cx.listener(|pane, _, window, cx| pane.finish(false, window, cx)))))
    }
}
