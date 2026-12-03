//! Retained Screen Color Picker defaults inside the common Settings host.
use super::*;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use multi_launcher::plugin::Plugin as _;
use multi_launcher::plugins::color_picker::ColorPickerPlugin;
use multi_launcher::settings::{
    ScopedSetting, ScopedSettingChange, ScopedSettingValue, ScopedSettingsAcknowledgement,
    ScopedSettingsError, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Color Picker Settings to finish.";
const RECONCILE: &str = "Color Picker Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.";
const INVALID_CHANNELS: &str = "Each sRGBA channel must be a whole number from 0 to 255.";
const CHANNELS: [&str; 4] = ["R", "G", "B", "A"];
const DEFAULT_COLOR: [u8; 4] = [255, 0, 0, 255];

#[derive(Debug, PartialEq, Eq)]
enum SaveFailure {
    Ordinary(String),
    CommittedUnverified,
}

fn classify_save_error(error: ScopedSettingsError) -> SaveFailure {
    match error {
        ScopedSettingsError::CommittedUnverified(_) => SaveFailure::CommittedUnverified,
        other => SaveFailure::Ordinary(other.to_string()),
    }
}

fn rgba_to_hsla([red, green, blue, alpha]: [u8; 4]) -> Hsla {
    gpui::Rgba {
        r: red as f32 / 255.0,
        g: green as f32 / 255.0,
        b: blue as f32 / 255.0,
        a: alpha as f32 / 255.0,
    }
    .into()
}

fn hsla_to_rgba(color: Hsla) -> [u8; 4] {
    let rgba = gpui::Rgba::from(color);
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b),
        channel(rgba.a),
    ]
}

/// Applies the canonical sRGBA value through the stock provider's existing
/// Color32 conversion exactly once. It never acquires or publishes clipboard data.
pub(super) fn apply_provider_color(plugin: &mut ColorPickerPlugin, color: [u8; 4]) {
    plugin.apply_settings(&serde_json::json!({ "color": color }));
}

pub(super) struct ColorPickerSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<[u8; 4]>,
    draft: Option<[u8; 4]>,
    channels: [Entity<InputState>; 4],
    color_picker: Entity<ColorPickerState>,
    channel_subscriptions: Vec<Subscription>,
    picker_subscription: Subscription,
    pending_channels: Option<[Entity<InputState>; 4]>,
    pending_channel_subscriptions: Option<Vec<Subscription>>,
    pending_color_picker: Option<Entity<ColorPickerState>>,
    pending_picker_subscription: Option<Subscription>,
    reading: bool,
    reconciliation: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
}

impl ColorPickerSettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        reconciliation: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let channels = std::array::from_fn(|index| {
            cx.new(|cx| InputState::new(window, cx).placeholder(CHANNELS[index]))
        });
        let color_picker = cx
            .new(|cx| ColorPickerState::new(window, cx).default_value(rgba_to_hsla(DEFAULT_COLOR)));
        let channel_subscriptions = Self::subscribe_channels(&mount, &channels, window, cx);
        let picker_subscription = Self::subscribe_picker(&color_picker, window, cx);
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            channels,
            color_picker,
            channel_subscriptions,
            picker_subscription,
            pending_channels: None,
            pending_channel_subscriptions: None,
            pending_color_picker: None,
            pending_picker_subscription: None,
            reading: false,
            reconciliation,
            pending: None,
            status: None,
        }
    }

    fn subscribe_channels(
        mount: &utility_mount::MountReceipt,
        channels: &[Entity<InputState>; 4],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        channels
            .iter()
            .map(|input| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::Change)
                            && mount.is_current()
                            && mount.matches(&view.mount)
                        {
                            view.channel_changed(window, cx);
                        }
                    },
                )
            })
            .collect()
    }

    fn subscribe_picker(
        color_picker: &Entity<ColorPickerState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            color_picker,
            window,
            |view, _, event: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    view.picker_changed(hsla_to_rgba(*color), window, cx);
                }
            },
        )
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }

    fn input_enabled(&self) -> bool {
        !self.busy()
            && !self.reconciliation
            && self.mount.is_current()
            && self.baseline.is_some()
            && self.draft.is_some()
    }

    fn current_channels(&self, cx: &App) -> Option<[u8; 4]> {
        Some([
            parse_channel(self.channels[0].read(cx).value().as_str())?,
            parse_channel(self.channels[1].read(cx).value().as_str())?,
            parse_channel(self.channels[2].read(cx).value().as_str())?,
            parse_channel(self.channels[3].read(cx).value().as_str())?,
        ])
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.baseline
            .zip(self.draft)
            .is_some_and(|(baseline, draft)| {
                baseline != draft || self.current_channels(cx) != Some(draft)
            })
    }

    pub(super) fn restart_draft(&self, cx: &App) -> Option<([u8; 4], [u8; 4])> {
        self.dirty(cx)
            .then(|| self.baseline.zip(self.draft))
            .flatten()
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    pub(super) fn can_focus(&self) -> bool {
        self.input_enabled()
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.color_picker.focus_handle(cx).is_focused(window)
            || self
                .color_picker
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
            || self
                .channels
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
            || self
                .color_picker
                .read(cx)
                .hex_input()
                .focus_handle(cx)
                .is_focused(window)
    }

    pub(super) fn focus_control(
        &self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_focus() || target != settings_navigation::Target::ColorPickerColor {
            return false;
        }
        self.color_picker.focus_handle(cx).focus(window, cx);
        true
    }

    pub(super) fn native_transfer_controls(&self, cx: &App) -> Vec<settings_host::InputControl> {
        self.channels
            .iter()
            .enumerate()
            .map(|(index, input)| settings_host::InputControl {
                slot: settings_host::InputSlot::ColorPickerChannel(index as u8),
                input: input.clone(),
                readonly: input.read(cx).presentation().is_readonly(),
            })
            .collect()
    }

    pub(super) fn stage_native_transfer_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<settings_host::InputControl> {
        let channel_text = self
            .channels
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        let channel_readonly = self
            .channels
            .each_ref()
            .map(|input| input.read(cx).presentation().is_readonly());
        let (color, preview, open, active_tab, hex_text, readonly_hex) = {
            let state = self.color_picker.read(cx);
            let hex_input = state.hex_input();
            (
                state
                    .value()
                    .or_else(|| self.draft.map(rgba_to_hsla))
                    .unwrap_or_else(|| rgba_to_hsla(DEFAULT_COLOR)),
                state.preview(),
                state.is_open(),
                state.active_tab(),
                hex_input.read(cx).value().to_string(),
                hex_input.read(cx).presentation().is_readonly(),
            )
        };
        let color_picker = cx.new(|cx| {
            let mut state = ColorPickerState::new(window, cx).default_value(color);
            state.set_active_tab(active_tab, cx);
            state.set_open(open, cx);
            if let Some(preview) = preview.filter(|preview| *preview != color) {
                state.preview_color(preview, window, cx);
            }
            // The Kit hex input has its own typed-pattern policy. Recreate its
            // raw draft with the picker instead of transferring it as generic text.
            state.hex_input().update(cx, |input, cx| {
                input.set_value(hex_text, window, cx);
                input.set_readonly(readonly_hex, cx);
            });
            state
        });
        let channels = std::array::from_fn(|index| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(CHANNELS[index]);
                input.set_value(channel_text[index].clone(), window, cx);
                input.set_readonly(channel_readonly[index], cx);
                input
            })
        });
        let channel_subscriptions = Self::subscribe_channels(&self.mount, &channels, window, cx);
        let picker_subscription = Self::subscribe_picker(&color_picker, window, cx);
        self.pending_channels = Some(channels.clone());
        self.pending_channel_subscriptions = Some(channel_subscriptions);
        self.pending_color_picker = Some(color_picker.clone());
        self.pending_picker_subscription = Some(picker_subscription);
        channels
            .iter()
            .enumerate()
            .map(|(index, input)| settings_host::InputControl {
                slot: settings_host::InputSlot::ColorPickerChannel(index as u8),
                input: input.clone(),
                readonly: channel_readonly[index],
            })
            .collect()
    }

    pub(super) fn install_native_transfer_controls(
        &mut self,
        controls: &[settings_host::InputControl],
    ) -> Result<(), String> {
        if controls.len() != 4
            || !controls.iter().enumerate().all(|(index, control)| {
                control.slot == settings_host::InputSlot::ColorPickerChannel(index as u8)
            })
        {
            return Err("Color Picker controls changed during Settings window transfer.".into());
        }
        let color_picker = self
            .pending_color_picker
            .take()
            .ok_or("Color Picker window transfer has no staged picker state.")?;
        let channels = std::array::from_fn(|index| controls[index].input.clone());
        if self.pending_channels.as_ref().is_none_or(|pending| {
            pending
                .iter()
                .zip(&channels)
                .any(|(a, b)| a.entity_id() != b.entity_id())
        }) {
            self.pending_color_picker = Some(color_picker);
            return Err("Color Picker channel inputs do not match the staged state.".into());
        }
        self.channels = channels;
        self.color_picker = color_picker;
        self.channel_subscriptions = self
            .pending_channel_subscriptions
            .take()
            .ok_or("Color Picker channel subscriptions were not staged.")?;
        self.picker_subscription = self
            .pending_picker_subscription
            .take()
            .ok_or("Color Picker event subscription was not staged.")?;
        self.pending_channels = None;
        Ok(())
    }

    fn clear_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.settings_editor.status.as_deref() == Some(WAIT) {
                root.settings_editor.status = None;
            }
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
            cx.notify();
        });
    }

    fn set_color(&mut self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        self.channels.iter().enumerate().for_each(|(index, input)| {
            input.update(cx, |input, cx| {
                input.set_value(color[index].to_string(), window, cx)
            });
        });
        self.color_picker.update(cx, |picker, cx| {
            picker.set_value(rgba_to_hsla(color), window, cx)
        });
    }

    fn channel_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() {
            return;
        }
        let Some(color) = self.current_channels(cx) else {
            self.status = Some(INVALID_CHANNELS.into());
            cx.notify();
            return;
        };
        self.status = None;
        if self.draft == Some(color) {
            cx.notify();
            return;
        }
        self.draft = Some(color);
        self.color_picker.update(cx, |picker, cx| {
            picker.set_value(rgba_to_hsla(color), window, cx)
        });
        self.apply_live_color(color, window, cx);
        cx.notify();
    }

    fn picker_changed(&mut self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() || self.draft == Some(color) {
            return;
        }
        self.status = None;
        self.draft = Some(color);
        self.channels.iter().enumerate().for_each(|(index, input)| {
            input.update(cx, |input, cx| {
                input.set_value(color[index].to_string(), window, cx)
            });
        });
        self.apply_live_color(color, window, cx);
        cx.notify();
    }

    fn apply_live_color(&self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let section = cx.entity_id();
        let mount = self.mount.clone();
        let _ = root.update(cx, |root, cx| {
            if !root.settings_editor.open
                || root.restart_admission.is_fenced()
                || !root.settings_interaction_current(window, cx)
                || root
                    .settings_color_picker
                    .as_ref()
                    .is_none_or(|current| current.entity_id() != section)
                || !mount.is_current()
            {
                return;
            }
            root.apply_color_picker_preview(color, cx);
        });
    }

    pub(super) fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            visibility_revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        let receiver = match workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.status = Some(error);
                return;
            }
        };
        self.reading = true;
        self.status = None;
        let host_window = window.window_handle();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Color Picker Settings reader ended without a snapshot.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading
                {
                    return;
                }
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    ) && root
                        .root_window
                        .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                        && root.settings_path == path
                        && root
                            .settings_color_picker
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let ScopedSettingValue::Color(color) =
                            ScopedSetting::ColorPickerColor.value(&settings)
                        else {
                            view.status = Some(
                                "Color Picker Settings returned an invalid color value.".into(),
                            );
                            view.clear_wait(cx);
                            cx.notify();
                            return;
                        };
                        view.set_color(color, window, cx);
                        view.draft = Some(color);
                        view.baseline = Some(color);
                        view.status = view.reconciliation.then(|| RECONCILE.to_owned());
                    }
                    Err(error) => {
                        view.status =
                            Some(format!("Could not read Color Picker Settings: {error}"));
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.reconciliation {
            return;
        }
        let Some(color) = self.baseline else {
            return;
        };
        self.set_color(color, window, cx);
        self.draft = Some(color);
        self.status = Some("Color Picker Settings draft discarded.".into());
        // Stock behavior intentionally leaves the already-applied provider color live.
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() {
            return;
        }
        let (Some(baseline), Some(desired)) = (self.baseline, self.current_channels(cx)) else {
            self.status = Some(INVALID_CHANNELS.into());
            cx.notify();
            return;
        };
        if self.draft != Some(desired) {
            self.status = Some(INVALID_CHANNELS.into());
            cx.notify();
            return;
        }
        if baseline == desired {
            self.status = Some("No Color Picker Settings changes to save.".into());
            cx.notify();
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        if window.has_active_dialog(cx) {
            return;
        }
        let state = root_entity.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_editor.open
            || state.restart_admission.is_fenced()
            || !window.is_window_active()
            || !state.settings_interaction_current(window, cx)
            || !state
                .settings_editor
                .shell_receipt()
                .is_some_and(|shell| state.settings_shell_host_current(&shell, window_id, cx))
            || state
                .settings_color_picker
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return;
        }
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window_id,
            cx,
        ) else {
            return;
        };
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
        let change = ScopedSettingChange {
            field: ScopedSetting::ColorPickerColor,
            baseline: ScopedSettingValue::Color(baseline),
            desired: ScopedSettingValue::Color(desired),
        };
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), vec![change]) {
                Ok(value) => value,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.channels.iter().for_each(|input| {
            input.update(cx, |input, cx| input.set_readonly(true, cx));
        });
        self.status = None;
        let workers_done = workers.clone();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let section = cx.entity_id();
        let host_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result.map_err(classify_save_error),
                    Err(TryRecvError::Disconnected) => {
                        break Err(SaveFailure::CommittedUnverified);
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            workers_done.acknowledge_boolean_preference_save(token.id());
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let mut reconciliation_required = false;
            let _ = update_kit_window_content(host_window, &entity, cx, |view, _, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view
                        .pending
                        .as_ref()
                        .is_none_or(|pending| pending.id() != token.id())
                {
                    return;
                }
                view.pending = None;
                view.channels.iter().for_each(|input| {
                    input.update(cx, |input, cx| input.set_readonly(false, cx));
                });
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    ) && root
                        .settings_color_picker
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == section)
                });
                if !valid {
                    return;
                }
                match result {
                    Ok(ack) if acknowledgement_matches(desired, &ack) => {
                        view.baseline = Some(desired);
                        view.draft = Some(desired);
                        view.status = Some("Color Picker Settings saved.".into());
                    }
                    Ok(_) | Err(SaveFailure::CommittedUnverified) => {
                        view.reconciliation = true;
                        view.status = Some(RECONCILE.into());
                        reconciliation_required = true;
                    }
                    Err(SaveFailure::Ordinary(error)) => {
                        view.status =
                            Some(format!("Could not save Color Picker Settings: {error}"));
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
            if reconciliation_required {
                if let Some(root) = root.upgrade() {
                    let _ = root.update(cx, |root, cx| {
                        root.color_picker_reconciliation = true;
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }
}

fn parse_channel(text: &str) -> Option<u8> {
    let value = text.trim().parse::<u16>().ok()?;
    u8::try_from(value).ok()
}

fn acknowledgement_matches(expected: [u8; 4], actual: &ScopedSettingsAcknowledgement) -> bool {
    actual.values.iter().any(|(field, value)| {
        *field == ScopedSetting::ColorPickerColor && *value == ScopedSettingValue::Color(expected)
    })
}

impl Render for ColorPickerSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::current(cx).palette;
        let enabled = self.input_enabled();
        let color = self.draft.unwrap_or(DEFAULT_COLOR);
        let picker = if enabled {
            ColorPicker::new(&self.color_picker)
                .label("Selected color")
                .accessibility_label("Color Picker default sRGBA")
                .into_any_element()
        } else {
            div()
                .id("color-picker-settings-swatch")
                .w(px(42.0))
                .h(px(28.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(appearance::to_hsla(palette.control_border))
                .bg(rgba(u32::from_be_bytes(color)))
                .into_any_element()
        };
        let mut panel = div()
            .id("settings-color-picker")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Default sRGBA color"))
            .child(div().flex().items_center().gap_2().child(picker))
            .child(Label::new("Exact channel values, 0–255"))
            .child(div().flex().items_center().gap_2().children(
                CHANNELS.into_iter().enumerate().map(|(index, channel)| {
                    let input = self.channels[index].clone();
                    div()
                        .id(("color-picker-settings-channel", index))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Label::new(channel))
                        .child(
                            Input::new(&input)
                                .aria_label(format!("{channel} color channel, 0 to 255"))
                                .disabled(!enabled)
                                .w(px(68.0)),
                        )
                }),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("color-picker-settings-save")
                            .label("Save Color Picker")
                            .disabled(
                                !enabled || !self.dirty(cx) || self.current_channels(cx).is_none(),
                            )
                            .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    )
                    .child(
                        Button::new("color-picker-settings-discard")
                            .label("Discard")
                            .disabled(!enabled || !self.dirty(cx))
                            .on_click(cx.listener(|view, _, window, cx| view.discard(window, cx))),
                    ),
            );
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if self.reading {
            panel = panel.child(Label::new("Loading Color Picker Settings…"));
        }
        let _ = window;
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_color_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_color_picker.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let reconciliation = self.color_picker_reconciliation;
        let view = cx.new(|cx| ColorPickerSettings::new(root, host, reconciliation, window, cx));
        self.settings_color_picker = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        view.update(cx, |view, cx| {
            view.read(path, workers, permit, revision, window, cx)
        });
    }

    pub(super) fn apply_color_picker_preview(&mut self, color: [u8; 4], cx: &mut Context<Self>) {
        apply_provider_color(&mut self.search_catalog.providers.color_picker, color);
        let query = self.query.read(cx).value().to_string();
        if query.trim().eq_ignore_ascii_case("color") {
            let effective = plugin_editor::effective_membership(
                self.enabled_plugins.as_ref(),
                self.plugin_membership_pending,
            );
            let rows = search_providers::search_routed(
                self.search_catalog.providers.plugins(),
                &query,
                effective.as_deref(),
                self.enabled_capabilities.as_ref(),
            );
            self.publish_launcher_provider_results(query, rows, false);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{hsla_to_rgba, rgba_to_hsla};

    #[test]
    fn translucent_srgba_round_trips_without_channel_premultiplication() {
        let color = [40, 80, 120, 128];
        assert_eq!(hsla_to_rgba(rgba_to_hsla(color)), color);
    }
}
