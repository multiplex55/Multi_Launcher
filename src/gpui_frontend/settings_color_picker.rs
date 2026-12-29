//! Retained Screen Color Picker defaults inside the common Settings host.
use super::*;
pub(super) mod popup;
use eframe::egui::Color32;
use multi_launcher::plugin::Plugin as _;
use multi_launcher::plugins::color_picker::ColorPickerPlugin;
use multi_launcher::settings::{
    ScopedSetting, ScopedSettingChange, ScopedSettingValue, ScopedSettingsAcknowledgement,
    ScopedSettingsError, SettingsBooleanSaveToken,
};
use popup::ColorPopupHost as _;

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

/// Applies the canonical sRGBA value through the stock provider's existing
/// Color32 conversion exactly once. It never acquires or publishes clipboard data.
pub(super) fn apply_provider_color(plugin: &mut ColorPickerPlugin, color: [u8; 4]) {
    plugin.apply_settings(&serde_json::json!({ "color": color }));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorPreview {
    Stored([u8; 4]),
    Popup(Color32),
}

impl ColorPreview {
    fn apply(self, plugin: &mut ColorPickerPlugin) {
        match self {
            Self::Stored(bytes) => apply_provider_color(plugin, bytes),
            Self::Popup(color) => plugin.preview_selection(color),
        }
    }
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
    picker: popup::Picker,
    save_focus: FocusHandle,
    discard_focus: FocusHandle,
    colors: popup::projection::PopupColors,
    popup_channels: Option<popup::channels::NumericChannels>,
    channel_subscriptions: Vec<Subscription>,
    pending_channels: Option<[Entity<InputState>; 4]>,
    pending_channel_subscriptions: Option<Vec<Subscription>>,
    pending_picker: Option<popup::Picker>,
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
        let picker = popup::Picker::new(window, cx);
        let channel_subscriptions = Self::subscribe_channels(&mount, &channels, window, cx);
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            channels,
            picker,
            save_focus: cx.focus_handle(),
            discard_focus: cx.focus_handle(),
            colors: popup::projection::PopupColors::for_app(cx),
            popup_channels: None,
            channel_subscriptions,
            pending_channels: None,
            pending_channel_subscriptions: None,
            pending_picker: None,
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
        self.popup_channels = None;
        self.owner.retire();
    }

    pub(super) fn can_focus(&self) -> bool {
        self.input_enabled()
    }

    pub(super) fn popup_focused(&self, window: &Window, cx: &App) -> bool {
        self.picker.focused_popup(window, cx)
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.save_focus.is_focused(window)
            || self.discard_focus.is_focused(window)
            || self.picker.focus.contains_focused(window, cx)
            || self
                .channels
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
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
        self.picker.focus.focus(window, cx);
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
        self.retire_popup_copy();
        let channel_text = self
            .channels
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        let channel_readonly = self
            .channels
            .each_ref()
            .map(|input| input.read(cx).presentation().is_readonly());
        let mut picker = popup::Picker::new(window, cx);
        picker.hsv = self.picker.hsv;
        let channels = std::array::from_fn(|index| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(CHANNELS[index]);
                input.set_value(channel_text[index].clone(), window, cx);
                input.set_readonly(channel_readonly[index], cx);
                input
            })
        });
        let channel_subscriptions = Self::subscribe_channels(&self.mount, &channels, window, cx);
        self.pending_channels = Some(channels.clone());
        self.pending_channel_subscriptions = Some(channel_subscriptions);
        self.pending_picker = Some(picker);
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
        let channels = std::array::from_fn(|index| controls[index].input.clone());
        if self.pending_channels.as_ref().is_none_or(|pending| {
            pending
                .iter()
                .zip(&channels)
                .any(|(a, b)| a.entity_id() != b.entity_id())
        }) {
            return Err("Color Picker channel inputs do not match the staged state.".into());
        }
        let picker = self
            .pending_picker
            .take()
            .ok_or("Color Picker window transfer has no staged picker state.")?;
        let subscriptions = self
            .pending_channel_subscriptions
            .take()
            .ok_or("Color Picker channel subscriptions were not staged.")?;
        self.channels = channels;
        self.popup_channels = None;
        self.picker = picker;
        self.channel_subscriptions = subscriptions;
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

    fn retire_popup_copy(&mut self) {
        if let Some(row) = &mut self.popup_channels {
            row.retire_copy();
        }
    }

    fn set_color(&mut self, color: [u8; 4], window: &mut Window, cx: &mut Context<Self>) {
        self.retire_popup_copy();
        self.channels.iter().enumerate().for_each(|(index, input)| {
            input.update(cx, |input, cx| {
                input.set_value(color[index].to_string(), window, cx)
            });
        });
        self.picker.hsv = self.colors.project(color).into();
    }

    fn channel_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() {
            return;
        }
        let Some(color) = self.current_channels(cx) else {
            self.retire_popup_copy();
            self.status = Some(INVALID_CHANNELS.into());
            cx.notify();
            return;
        };
        self.status = None;
        if self.draft == Some(color) {
            cx.notify();
            return;
        }
        self.retire_popup_copy();
        self.draft = Some(color);
        self.picker.hsv = self.colors.project(color).into();
        self.apply_live_color(ColorPreview::Stored(color), window, cx);
        cx.notify();
    }

    fn picker_changed(&mut self, color: Color32, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = color.to_array();
        // Stock writes the actual selection's channels, then reconstructs the
        // next popup frame from those bytes. The provider sees the selection.
        self.status = None;
        self.draft = Some(bytes);
        self.set_color(bytes, window, cx);
        self.apply_live_color(ColorPreview::Popup(color), window, cx);
        cx.notify();
    }

    fn apply_live_color(&self, color: ColorPreview, window: &mut Window, cx: &mut Context<Self>) {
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
        self.retire_popup_copy();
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

    fn finish_save(
        &mut self,
        desired: [u8; 4],
        result: Result<ScopedSettingsAcknowledgement, SaveFailure>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(ack) if acknowledgement_matches(desired, self.draft, &ack) => {
                // Stored bytes use the provider's conversion, unlike popup previews.
                let _ = self.root.update(cx, |root, cx| {
                    root.apply_color_picker_preview(ColorPreview::Stored(desired), cx);
                });
                self.baseline = Some(desired);
                self.draft = Some(desired);
                self.status = Some("Color Picker Settings saved.".into());
            }
            Ok(_) | Err(SaveFailure::CommittedUnverified) => {
                self.reconciliation = true;
                self.status = Some(RECONCILE.into());
                let _ = self.root.update(cx, |root, cx| {
                    root.color_picker_reconciliation = true;
                    cx.notify();
                });
            }
            Err(SaveFailure::Ordinary(error)) => {
                self.status = Some(format!("Could not save Color Picker Settings: {error}"));
            }
        }
        self.clear_wait(cx);
        cx.notify();
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.reconciliation {
            return Err(RECONCILE.into());
        }
        if !self.dirty(cx) {
            return Ok(None);
        }
        let (baseline, desired) = self.baseline.zip(self.current_channels(cx)).ok_or(INVALID_CHANNELS)?;
        if self.draft != Some(desired) || !self.input_enabled() {
            return Err(INVALID_CHANNELS.into());
        }
        let root = self.root.upgrade().ok_or(WAIT)?;
        let section = cx.entity_id();
        let state = root.read(cx);
        if state.settings_color_picker.as_ref().is_none_or(|view| view.entity_id() != section) {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            section, self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(WAIT)?;
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        Ok(Some(settings_footer::Participant {
            changes: vec![ScopedSettingChange {
                field: ScopedSetting::ColorPickerColor,
                baseline: ScopedSettingValue::Color(baseline),
                desired: ScopedSettingValue::Color(desired),
            }],
            readback: None,
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| {
                    view.retire_popup_copy();
                    view.attempt = attempt;
                    view.pending = Some(token.clone());
                    view.status = None;
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let state = root.read(cx);
                let view = current.read(cx);
                view.pending.as_ref().is_some_and(|token| token.id() == id)
                    && view.draft == Some(desired)
                    && state.settings_color_picker.as_ref().is_some_and(|owner| owner.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, _| {
                settle.update(cx, |view, cx| {
                    if view.attempt == attempt && view.pending.take().is_some() {
                        view.finish_save(desired, result.map_err(classify_save_error), cx);
                    }
                });
            }),
            abort: Box::new(|_| {}),
        }))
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
        self.retire_popup_copy();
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
                view.finish_save(desired, result, cx);
            });
        })
        .detach();
        cx.notify();
    }
}

fn parse_channel(text: &str) -> Option<u8> {
    let value = text.trim().parse::<u16>().ok()?;
    u8::try_from(value).ok()
}

fn acknowledgement_matches(
    expected: [u8; 4],
    draft: Option<[u8; 4]>,
    actual: &ScopedSettingsAcknowledgement,
) -> bool {
    draft == Some(expected)
        && actual.values.as_slice()
            == [(
                ScopedSetting::ColorPickerColor,
                ScopedSettingValue::Color(expected),
            )]
}

#[cfg(test)]
mod tests {
    use super::{
        ColorPickerPlugin, ColorPreview, ScopedSetting, ScopedSettingValue,
        ScopedSettingsAcknowledgement, acknowledgement_matches,
        popup::{
            channels::channel_edit,
            projection::{PopupColors, change_blending},
        },
    };
    use eframe::egui::{ecolor::HsvaGamma, style::NumericColorSpace::GammaByte};
    use multi_launcher::plugin::Plugin as _;

    #[test]
    fn popup_previews_the_actual_selection_and_reload_converts_stored_bytes_once() {
        let mut colors = PopupColors::default();
        let mut plugin = ColorPickerPlugin::default();
        let seed = colors.project([252, 72, 24, 255]);
        let hsva = channel_edit(GammaByte, seed, 3, "155").unwrap();
        let selected = colors.select(HsvaGamma::from(hsva).into());
        let bytes = selected.to_array();
        assert_eq!(bytes, [153, 44, 15, 155]);
        ColorPreview::Popup(selected).apply(&mut plugin);
        assert_eq!(
            plugin.default_settings().unwrap()["color"],
            serde_json::json!(bytes)
        );
        assert_eq!(plugin.search("color"), plugin.search("color #992c0f"));
        assert_eq!(colors.project(bytes).to_srgba_unmultiplied(), bytes);

        ColorPreview::Stored(bytes).apply(&mut plugin);
        assert_eq!(
            plugin.default_settings().unwrap()["color"],
            serde_json::json!([93, 27, 9, 155])
        );
        assert_eq!(plugin.search("color"), plugin.search("color #5d1b09"));
    }

    #[test]
    fn additive_preview_keeps_output_rgb_but_zero_alpha_storage_reloads_as_black() {
        let mut colors = PopupColors::default();
        let mut plugin = ColorPickerPlugin::default();
        let seed = colors.project([255, 72, 0, 255]);
        let selected = colors.select(change_blending(seed, true).unwrap());
        let bytes = selected.to_array();
        assert_eq!(bytes, [255, 72, 0, 0]);
        ColorPreview::Popup(selected).apply(&mut plugin);
        assert_eq!(plugin.search("color"), plugin.search("color #ff4800"));

        // The output is a different key from the transparent black color
        // reconstructed for the next frame. Neither stores a blending flag.
        let next = colors.project(bytes);
        assert_eq!(next.to_srgba_unmultiplied(), [0; 4]);
        assert_eq!(next.a, 0.);
        assert!(change_blending(next, true).is_none());
        assert_eq!(PopupColors::default().project(bytes), next);
        let ack = ScopedSettingsAcknowledgement {
            values: vec![(
                ScopedSetting::ColorPickerColor,
                ScopedSettingValue::Color(bytes),
            )],
            persisted: true,
        };
        assert!(acknowledgement_matches(bytes, Some(bytes), &ack));
        ColorPreview::Stored(bytes).apply(&mut plugin);
        assert_eq!(plugin.search("color"), plugin.search("color #000000"));
    }

    #[test]
    fn reload_requires_exact_color_acknowledgement_for_the_current_draft() {
        let expected = [64, 18, 6, 129];
        let stale = [32, 9, 3, 129];
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(
                ScopedSetting::ColorPickerColor,
                ScopedSettingValue::Color(expected),
            )],
            persisted: true,
        };
        assert!(acknowledgement_matches(expected, Some(expected), &ack));
        assert!(!acknowledgement_matches(expected, Some(stale), &ack));
        assert!(!acknowledgement_matches(stale, Some(stale), &ack));
        ack.values.push((
            ScopedSetting::ColorPickerColor,
            ScopedSettingValue::Color(stale),
        ));
        assert!(!acknowledgement_matches(expected, Some(expected), &ack));
    }
}

impl Render for ColorPickerSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use settings_editor::{MainSection, jump};
        let enabled = self.input_enabled();
        let discard = enabled && self.dirty(cx);
        let save = discard && self.current_channels(cx).is_some();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let jump = frame.as_ref().filter(|_| enabled && !self.popup_focused(window, cx));
        let section = MainSection::ColorPicker;
        let picker = self.swatch(window, cx);
        let mut panel = div()
            .id("settings-color-picker")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Default sRGBA color"))
            .child(div().flex().items_center().gap_2().child(jump::field(
                jump, section, 1, TargetKind::Button, self.picker.focus.clone(), picker, cx,
            )))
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
                        .child(jump::field(
                            jump, section, 2 + index as u16, TargetKind::TextEntry, input.focus_handle(cx),
                            Input::new(&input)
                                .aria_label(format!("{channel} color channel, 0 to 255"))
                                .disabled(!enabled)
                                .w(px(68.0)),
                            cx,
                        ))
                }),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(jump::field(
                        jump.filter(|_| save), section, 6, TargetKind::Button, self.save_focus.clone(),
                        Button::new("color-picker-settings-save")
                            .label("Save Color Picker")
                            .track_focus(&self.save_focus)
                            .disabled(!save)
                            .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                        cx,
                    ))
                    .child(jump::field(
                        jump.filter(|_| discard), section, 7, TargetKind::Button, self.discard_focus.clone(),
                        Button::new("color-picker-settings-discard")
                            .label("Discard")
                            .track_focus(&self.discard_focus)
                            .disabled(!discard)
                            .on_click(cx.listener(|view, _, window, cx| view.discard(window, cx))),
                        cx,
                    )),
            );
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if self.reading {
            panel = panel.child(Label::new("Loading Color Picker Settings…"));
        }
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

    fn apply_color_picker_preview(&mut self, color: ColorPreview, cx: &mut Context<Self>) {
        color.apply(&mut self.search_catalog.providers.color_picker);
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
            self.publish_launcher_provider_results(query, rows, false, cx);
        }
        cx.notify();
    }
}
