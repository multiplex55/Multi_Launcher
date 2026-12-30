use super::*;
use super::jump::MediaControl as Role;
use multi_launcher::dashboard::checked_editor::BrowserTabsProperty;
use multi_launcher::dashboard::widgets::{RefreshMode, BrowserTabsConfig};

pub(super) fn config(settings: serde_json::Value) -> Result<BrowserTabsConfig, serde_json::Error> {
    if settings.is_null() { Ok(BrowserTabsConfig::default()) } else { serde_json::from_value(settings) }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.browser_tabs_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    fn reset_browser_tabs_properties(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(authority) = self.host_authority(cx) else { return; };
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                view.selected == Some(token)
                    && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                    && view.review_is_current(&authority, revision, window, cx)
                    && view.set_browser_tabs_property(token, BrowserTabsProperty::Reset, cx)
            }).unwrap_or(false)
        });
    }

    fn set_browser_tabs_property(&mut self, token: SlotToken, property: BrowserTabsProperty, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting {
            return false;
        }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_browser_tabs_property(token, &expected, property).map_err(|error| error.to_string()));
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

    fn browser_tabs_properties(&self, disabled: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "browser_tabs" { return None; }
        let config = config(slot.settings);
        let disabled = disabled || self.rehosting;
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let mut panel = div().id("dashboard-browser-tabs-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings"))
            .child(Label::new("Widget: browser_tabs"))
            .child(self.jump_reset(token, "browser_tabs", disabled, Button::new("dashboard-browser-tabs-reset").small().label("Reset to defaults")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.mount_is_current(&reset_mount) && view.revision == revision {
                        view.reset_browser_tabs_properties(token, window, cx);
                    }
                })), cx));
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Invalid Browser Tabs settings.")).into_any_element());
        };
        let jump = self.media_bindings(token, "browser_tabs", disabled);
        let current_limit = config.limit;
        let mut controls = vec![
            (Role::IntervalDown, "Interval −", (config.refresh_interval_secs - 1.0).max(1.0), config.refresh_mode, config.refresh_throttle_secs, config.manual_refresh_only),
            (Role::IntervalUp, "Interval +", (config.refresh_interval_secs + 1.0).min(300.0), config.refresh_mode, config.refresh_throttle_secs, config.manual_refresh_only),
            (Role::ManualOnly, "Manual refresh only", config.refresh_interval_secs, config.refresh_mode, config.refresh_throttle_secs, !config.manual_refresh_only),
        ];
        for mode in [RefreshMode::Auto, RefreshMode::Manual, RefreshMode::Throttled] {
            let label = match mode {
                RefreshMode::Auto => "Auto",
                RefreshMode::Manual => "Manual",
                RefreshMode::Throttled => "Throttled",
            };
            controls.push((Role::mode(mode), label, config.refresh_interval_secs, mode, config.refresh_throttle_secs, config.manual_refresh_only));
        }
        if config.refresh_mode == RefreshMode::Throttled {
            controls.push((Role::ThrottleDown, "Throttle −", config.refresh_interval_secs, config.refresh_mode, (config.refresh_throttle_secs - 1.0).max(1.0), config.manual_refresh_only));
            controls.push((Role::ThrottleUp, "Throttle +", config.refresh_interval_secs, config.refresh_mode, (config.refresh_throttle_secs + 1.0).min(300.0), config.manual_refresh_only));
        }
        panel = panel.child(Label::new(format!("Tab limit: {}", config.limit)));
        for (role, label, limit) in [(Role::LimitDown, "Limit −", config.limit.saturating_sub(1).max(1)), (Role::LimitUp, "Limit +", config.limit.saturating_add(1).min(50))] {
            let mount = mount.clone();
            panel = panel.child(jump.button(role, Button::new(SharedString::from(format!("browser-tabs-{label}"))).label(label).small().disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.mount_is_current(&mount) && view.revision == revision && view.current(window, cx) && !window.has_active_dialog(cx) {
                        view.set_browser_tabs_property(token, BrowserTabsProperty::Edit { limit, interval: config.refresh_interval_secs, mode: config.refresh_mode, throttle: config.refresh_throttle_secs, manual: config.manual_refresh_only }, cx);
                    }
                })), cx));
        }
        panel = panel.child(Label::new(format!(
            "Refresh interval: {} s · Mode: {} · Throttle: {} s · Manual only: {}",
            config.refresh_interval_secs, config.refresh_mode, config.refresh_throttle_secs, config.manual_refresh_only
        )));
        for (index, (role, label, interval, mode, throttle, manual)) in controls.into_iter().enumerate() {
            let mount = mount.clone();
            panel = panel.child(jump.button(role, Button::new(SharedString::from(format!("browser-tabs-property-{index}")))
                .label(label).small().disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.mount_is_current(&mount)
                        && view.revision == revision && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                    {
                        view.set_browser_tabs_property(token, BrowserTabsProperty::Edit { limit: current_limit, interval, mode, throttle, manual }, cx);
                    }
                })), cx));
        }
        Some(panel.into_any_element())
    }
}
