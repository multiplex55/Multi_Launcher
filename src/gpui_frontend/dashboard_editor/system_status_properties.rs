//! Checked settings for System Status dashboard slots.
use super::*;
use multi_launcher::dashboard::checked_editor::SystemStatusProperty as Property;
use multi_launcher::dashboard::widgets::{RefreshMode, SystemStatusConfig};
use multi_launcher::dashboard::checked_editor::{SystemControlsProperty, SystemActionsProperty};

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.system_status_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

#[derive(IntoElement)]
pub(super) struct SystemControlsProperties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for SystemControlsProperties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.system_controls_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

#[derive(IntoElement)]
pub(super) struct SystemActionsProperties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for SystemActionsProperties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.system_actions_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}
impl Editor {
    fn set_system_controls_property(&mut self, token: SlotToken, property: SystemControlsProperty, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_system_controls_property(token, &expected, property).map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify(); true
            }
            Err(error) => { self.status = Some(error); cx.notify(); false }
        }
    }

    fn reset_system_controls(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified || !self.current(window, cx)
            || window.has_active_dialog(cx) { return; }
        let Some(authority) = self.host_authority(cx) else { return; };
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                let accepted = view.selected == Some(token)
                    && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                    && view.review_is_current(&authority, revision, window, cx)
                    && view.set_system_controls_property(token, SystemControlsProperty::Reset, cx);
                if accepted { view.retire_refresh_fields(window, cx); }
                accepted
            }).unwrap_or(false)
        });
    }

    fn system_controls_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        use multi_launcher::dashboard::widgets::SystemControlsConfig;
        use SystemControlsProperty as Prop;
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "system_controls" { return None; }
        let config = if slot.settings.is_null() { Ok(SystemControlsConfig::default()) }
            else { serde_json::from_value::<SystemControlsConfig>(slot.settings) };
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let disabled = disabled || self.rehosting;
        let jump = self.system_bindings(token, &slot.widget, disabled);
        let mut panel = div().id("dashboard-system-controls-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings")).child(Label::new("Widget: system_controls"))
            .child(self.jump_reset(token, &slot.widget, disabled, Button::new("dashboard-system-controls-reset").small().label("Reset to defaults")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&reset_mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.reset_system_controls(token, window, cx);
                    }
                })), cx));
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Invalid System Controls settings.")).into_any_element());
        };
        if let Some(row) = self.refresh_number_row(refresh_fields::Number::Interval, 0, &jump, disabled, cx) {
            panel = panel.child(row);
        }
        let mut controls = Vec::new();
        for mode in [RefreshMode::Auto, RefreshMode::Manual, RefreshMode::Throttled] {
            controls.push((format!("Mode: {mode}{}", if config.refresh_mode == mode { " (selected)" } else { "" }), Prop::Mode(mode)));
        }
        for (index, (label, property)) in controls.into_iter().enumerate() {
            let mount = mount.clone();
            panel = panel.child(jump.button(index + 1, Button::new(SharedString::from(format!("system-controls-property-{index}")))
                .small().label(label).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.set_system_controls_property(token, property, cx);
                    }
                })), cx));
        }
        let mut index = 4;
        if config.refresh_mode == RefreshMode::Throttled {
            if let Some(row) = self.refresh_number_row(refresh_fields::Number::Throttle, index, &jump, disabled, cx) {
                panel = panel.child(row);
            }
            index += 1;
        }
        let property = Prop::Mode(refresh_selection::select_manual(config.refresh_mode, !config.manual_refresh_only).0);
        let mount = mount.clone();
        panel = panel.child(jump.button(index, Button::new("system-controls-manual").small().label(format!("Manual refresh only: {}", config.manual_refresh_only))
            .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                    view.set_system_controls_property(token, property, cx);
                }
            })), cx));
        Some(panel.into_any_element())
    }

    fn set_system_actions_property(&mut self, token: SlotToken, property: SystemActionsProperty, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_system_actions_property(token, &expected, property).map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify(); true
            }
            Err(error) => { self.status = Some(error); cx.notify(); false }
        }
    }

    fn reset_system_actions(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified || !self.current(window, cx)
            || window.has_active_dialog(cx) { return; }
        let Some(authority) = self.host_authority(cx) else { return; };
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                let accepted = view.selected == Some(token)
                    && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                    && view.review_is_current(&authority, revision, window, cx)
                    && view.set_system_actions_property(token, SystemActionsProperty::Reset, cx);
                if accepted { view.retire_refresh_fields(window, cx); }
                accepted
            }).unwrap_or(false)
        });
    }

    fn system_actions_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        use multi_launcher::dashboard::widgets::SystemConfig;
        use SystemActionsProperty as Prop;
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "system" { return None; }
        let config = if slot.settings.is_null() { Ok(SystemConfig::default()) }
            else { serde_json::from_value::<SystemConfig>(slot.settings) };
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let disabled = disabled || self.rehosting;
        let jump = self.system_bindings(token, &slot.widget, disabled);
        let mut panel = div().id("dashboard-system-actions-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings")).child(Label::new("Widget: system"))
            .child(self.jump_reset(token, &slot.widget, disabled, Button::new("dashboard-system-actions-reset").small().label("Reset to defaults")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&reset_mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.reset_system_actions(token, window, cx);
                    }
                })), cx));
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Invalid System Controls settings.")).into_any_element());
        };
        if let Some(row) = self.refresh_number_row(refresh_fields::Number::Interval, 0, &jump, disabled, cx) {
            panel = panel.child(row);
        }
        let mut controls = Vec::new();
        for mode in [RefreshMode::Auto, RefreshMode::Manual, RefreshMode::Throttled] {
            controls.push((format!("Mode: {mode}{}", if config.refresh_mode == mode { " (selected)" } else { "" }), Prop::Mode(mode)));
        }
        for (index, (label, property)) in controls.into_iter().enumerate() {
            let mount = mount.clone();
            panel = panel.child(jump.button(index + 1, Button::new(SharedString::from(format!("system-actions-property-{index}")))
                .small().label(label).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.set_system_actions_property(token, property, cx);
                    }
                })), cx));
        }
        let mut index = 4;
        if config.refresh_mode == RefreshMode::Throttled {
            if let Some(row) = self.refresh_number_row(refresh_fields::Number::Throttle, index, &jump, disabled, cx) {
                panel = panel.child(row);
            }
            index += 1;
        }
        let property = Prop::Mode(refresh_selection::select_manual(config.refresh_mode, !config.manual_refresh_only).0);
        let mount = mount.clone();
        panel = panel.child(jump.button(index, Button::new("system-actions-manual").small().label(format!("Manual refresh only: {}", config.manual_refresh_only))
            .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                    view.set_system_actions_property(token, property, cx);
                }
            })), cx));
        Some(panel.into_any_element())
    }

    fn set_system_status_property(&mut self, token: SlotToken, property: Property, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_system_status_property(token, &expected, property).map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn reset_system_status(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified || !self.current(window, cx)
            || window.has_active_dialog(cx) { return; }
        let Some(authority) = self.host_authority(cx) else { return; };
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                let accepted = view.selected == Some(token)
                    && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                    && view.review_is_current(&authority, revision, window, cx)
                    && view.set_system_status_property(token, Property::Reset, cx);
                if accepted { view.retire_refresh_fields(window, cx); }
                accepted
            }).unwrap_or(false)
        });
    }

    fn system_status_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        let volume = slot.widget == "volume";
        if !volume && slot.widget != "system_status" { return None; }
        let config = if volume {
            let volume = if slot.settings.is_null() { Ok(multi_launcher::dashboard::widgets::VolumeConfig::default()) } else { serde_json::from_value(slot.settings.clone()) };
            volume.map(|config| { let config: multi_launcher::dashboard::widgets::VolumeConfig = config; SystemStatusConfig { refresh_interval_secs: config.refresh_interval_secs, refresh_mode: config.refresh_mode, refresh_throttle_secs: config.refresh_throttle_secs, manual_refresh_only: config.manual_refresh_only, ..Default::default() } })
        } else if slot.settings.is_null() { Ok(SystemStatusConfig::default()) }
            else { serde_json::from_value::<SystemStatusConfig>(slot.settings) };
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let disabled = disabled || self.rehosting;
        let jump = self.system_bindings(token, &slot.widget, disabled);
        let mut panel = div().id("dashboard-system-status-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings")).child(Label::new(if volume { "Widget: volume" } else { "Widget: system_status" }))
            .child(self.jump_reset(token, &slot.widget, disabled, Button::new("dashboard-system-status-reset").small().label("Reset to defaults")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&reset_mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.reset_system_status(token, window, cx);
                    }
                })), cx));
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Invalid System Status settings.")).into_any_element());
        };
        if let Some(row) = self.refresh_number_row(refresh_fields::Number::Interval, 0, &jump, disabled, cx) {
            panel = panel.child(row);
        }
        let mut controls = Vec::new();
        for mode in [RefreshMode::Auto, RefreshMode::Manual, RefreshMode::Throttled] {
            controls.push((format!("Mode: {mode}{}", if config.refresh_mode == mode { " (selected)" } else { "" }), Property::Mode(mode)));
        }
        let throttle = config.refresh_mode == RefreshMode::Throttled;
        controls.push((format!("Manual refresh only: {}", config.manual_refresh_only),
            Property::Mode(refresh_selection::select_manual(config.refresh_mode, !config.manual_refresh_only).0)));
        for (label, show, property) in [
            ("CPU usage", config.show_cpu, Property::Cpu(!config.show_cpu)),
            ("Memory usage", config.show_memory, Property::Memory(!config.show_memory)),
            ("Disk usage", config.show_disk, Property::Disk(!config.show_disk)),
            ("Network throughput", config.show_network, Property::Network(!config.show_network)),
            ("Volume level", config.show_volume, Property::Volume(!config.show_volume)),
            ("Brightness level", config.show_brightness, Property::Brightness(!config.show_brightness)),
        ] {
            if !volume { controls.push((format!("{label}: {}", if show { "Shown" } else { "Hidden" }), property)); }
        }
        for (index, (label, property)) in controls.into_iter().enumerate() {
            let mount = mount.clone();
            let target = index + 1 + usize::from(throttle && index >= 3);
            if throttle && index == 3 {
                if let Some(row) = self.refresh_number_row(refresh_fields::Number::Throttle, 4, &jump, disabled, cx) {
                    panel = panel.child(row);
                }
            }
            panel = panel.child(jump.button(target, Button::new(SharedString::from(format!("system-status-property-{index}")))
                .small().label(label).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.set_system_status_property(token, property, cx);
                    }
                })), cx));
        }
        Some(panel.into_any_element())
    }
}
