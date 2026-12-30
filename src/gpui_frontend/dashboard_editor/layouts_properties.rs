//! Checked Layouts slot settings.
use super::*;
use super::jump::MediaControl as Role;
use multi_launcher::dashboard::{checked_editor::LayoutsProperty as Prop, widgets::{LayoutsConfig, RefreshMode}};

pub(super) fn config(settings: serde_json::Value) -> Result<LayoutsConfig, serde_json::Error> {
    if settings.is_null() { Ok(LayoutsConfig::default()) } else { serde_json::from_value(settings) }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}
impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.layouts_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}
impl Editor {
    fn set_layouts_property(&mut self, token: SlotToken, property: Prop, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_layouts_property(token, &expected, property).map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None; self.dirty = true;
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
    fn reset_layouts(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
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
                    && view.set_layouts_property(token, Prop::Reset, cx);
                if accepted { view.retire_refresh_fields(window, cx); }
                accepted
            }).unwrap_or(false)
        });
    }
    fn layouts_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "layouts" { return None; }
        let config = config(slot.settings);
        let disabled = disabled || self.rehosting;
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let mut panel = div().id("dashboard-layouts-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings")).child(Label::new("Widget: layouts"))
            .child(self.jump_reset(token, "layouts", disabled, Button::new("dashboard-layouts-reset").small().label("Reset to defaults")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&reset_mount) && view.refresh_action_current(token, revision, window, cx) { view.reset_layouts(token, window, cx); }
                })), cx));
        let Ok(config) = config else { return Some(panel.child(Label::new("Invalid Layouts settings.")).into_any_element()); };
        let jump = self.media_bindings(token, "layouts", disabled);
        if let Some(row) = self.refresh_number_row(refresh_fields::Number::Interval, Role::Interval, &jump, disabled, cx) {
            panel = panel.child(row);
        }
        let mut controls = Vec::new();
        for mode in [RefreshMode::Auto, RefreshMode::Manual, RefreshMode::Throttled] {
            controls.push((Role::mode(mode), format!("Mode: {mode}{}", if config.refresh_mode == mode { " (selected)" } else { "" }), Prop::Mode(mode)));
        }
        controls.push((Role::Health, format!("Show health indicator: {}", config.show_health_indicator), Prop::Health(!config.show_health_indicator)));
        controls.push((Role::Autosave, format!("Autosave on change: {}", config.autosave_on_change), Prop::Autosave(!config.autosave_on_change)));
        for (index, (role, label, property)) in controls.into_iter().enumerate() {
            if index == 3 {
                if let Some(row) = self.refresh_number_row(refresh_fields::Number::Throttle, Role::Throttle, &jump, disabled, cx) {
                    panel = panel.child(row);
                }
            }
            let mount = mount.clone();
            panel = panel.child(jump.button(role, Button::new(SharedString::from(format!("layouts-property-{index}")))
                .small().label(label).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&mount) && view.refresh_action_current(token, revision, window, cx) {
                        view.set_layouts_property(token, property, cx);
                    }
                })), cx));
        }
        Some(panel.into_any_element())
    }
}
