//! Checked Plugin Home settings, including retained text composition.
use super::*;
use multi_launcher::dashboard::checked_editor::PluginHomeProperty as Property;
use multi_launcher::dashboard::widgets::{PluginHomeConfig, PluginHomeMode};

pub(super) struct Fields {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    inputs: [Entity<InputState>; 2],
    _events: Vec<Subscription>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |view, cx| view.plugin_home_properties(self.disabled, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    fn plugin_home_known(&self, name: &str, cx: &App) -> bool {
        name.is_empty() || self.root.upgrade().is_some_and(|root|
            root.read(cx).search_catalog.command_help_providers.iter().any(|provider| provider.name == name))
    }

    fn plugin_home_config(&self, token: SlotToken) -> Option<Result<PluginHomeConfig, serde_json::Error>> {
        let (slot, _) = self.slot_metadata(token)?;
        (slot.widget == "plugin_home").then(|| if slot.settings.is_null() { Ok(PluginHomeConfig::default()) }
            else { serde_json::from_value(slot.settings) })
    }

    pub(super) fn plugin_home_composing(&self, cx: &App) -> bool {
        self.plugin_home_fields.as_ref().is_some_and(|fields| self.selected == Some(fields.token)
            && self.mount_is_current(&fields.mount) && fields.inputs.iter().any(|input| input.read(cx).has_active_composition()))
    }

    fn set_plugin_home_property(&mut self, token: SlotToken, property: Property, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_plugin_home_property(token, &expected, property).map_err(|e| e.to_string()));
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
            Err(error) => { self.status = Some(error); cx.notify(); false }
        }
    }

    pub(super) fn settle_plugin_home_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(fields) = self.plugin_home_fields.as_ref().filter(|fields|
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)) else { return true; };
        let token = fields.token;
        if fields.inputs.iter().any(|input| input.read(cx).has_active_composition()) { return false; }
        let values = fields.inputs.each_ref().map(|input| input.read(cx).value().to_string());
        let Some(Ok(config)) = self.plugin_home_config(token) else { return false; };
        let plugin = (!values[0].is_empty()).then(|| values[0].clone());
        let seed = (!values[1].trim().is_empty()).then(|| values[1].clone());
        if plugin == config.plugin && seed == config.query_seed { return true; }
        if plugin != config.plugin && !self.plugin_home_known(&values[0], cx) {
            self.status = Some("Choose an installed plugin name or leave it empty.".into());
            cx.notify();
            return false;
        }
        if self.busy || self.unverified || self.rehosting || !self.current(window, cx) || window.has_active_dialog(cx) { return false; }
        if plugin != config.plugin && !self.set_plugin_home_property(token, Property::Plugin(plugin), cx) { return false; }
        seed == config.query_seed || self.set_plugin_home_property(token, Property::QuerySeed(seed), cx)
    }

    fn plugin_home_properties(&mut self, disabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.plugin_home_config(token)?;
        let mount = self.mount.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let mut panel = div().flex().flex_col().gap_1().child(Label::new("Plugin Home settings"));
        let revision = self.revision;
        let reset_mount = mount.clone();
        panel = panel.child(Button::new("plugin-home-reset").small().label("Reset to defaults").disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.selected != Some(token) || view.revision != revision || !view.mount_is_current(&reset_mount)
                    || view.plugin_home_composing(cx) || !view.current(window, cx) || window.has_active_dialog(cx) { return; }
                let Some(authority) = view.host_authority(cx) else { return; };
                let Some((expected, _)) = view.slot_metadata(token) else { return; };
                let weak = cx.weak_entity();
                view.open_widget_reset_confirmation(window, cx, move |window, app| {
                    weak.update(app, |view, cx| {
                        if view.selected == Some(token) && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                            && view.review_is_current(&authority, revision, window, cx)
                            && view.set_plugin_home_property(token, Property::Reset, cx) {
                            view.plugin_home_fields = None;
                            true
                        } else { false }
                    }).unwrap_or(false)
                });
            })));
        let Ok(config) = config else { return Some(panel.child(Label::new("Invalid Plugin Home settings.")).into_any_element()); };
        if self.plugin_home_fields.as_ref().is_none_or(|f| f.token != token || !f.mount.matches(&mount)) {
            let inputs = [config.plugin.clone().unwrap_or_default(), config.query_seed.clone().unwrap_or_default()]
                .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
            let mut events = Vec::new();
            for (index, input) in inputs.iter().enumerate() {
                let receipt = mount.clone();
                events.push(cx.subscribe_in(input, window, move |view, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change | InputEvent::Blur) || input.read(cx).has_active_composition()
                        || !view.mount_is_current(&receipt) || view.selected != Some(token)
                        || view.busy || view.unverified || view.rehosting || !view.current(window, cx)
                        || window.has_active_dialog(cx) || !view.plugin_home_fields.as_ref().is_some_and(|fields|
                            fields.token == token && fields.inputs[index] == *input) { return; }
                    let value = input.read(cx).value().to_string();
                    if index == 0 && !view.plugin_home_known(&value, cx) { return; }
                    let property = if index == 0 { Property::Plugin((!value.is_empty()).then_some(value)) }
                        else { Property::QuerySeed((!value.trim().is_empty()).then_some(value)) };
                    view.set_plugin_home_property(token, property, cx);
                }));
            }
            self.plugin_home_fields = Some(Fields { token, mount: mount.clone(), inputs, _events: events });
        }
        let fields = self.plugin_home_fields.as_ref()?;
        panel = panel.child(Label::new("Plugin name (empty selects the first)"))
            .child(Input::new(&fields.inputs[0]).disabled(disabled))
            .child(Label::new("Query seed")).child(Input::new(&fields.inputs[1]).disabled(disabled));
        for (index, mode) in [PluginHomeMode::Commands, PluginHomeMode::Search].into_iter().enumerate() {
            let receipt = mount.clone();
            panel = panel.child(Button::new(SharedString::from(format!("plugin-home-mode-{index}"))).small()
                .label(format!("{mode:?}{}", if config.mode == mode { " ✓" } else { "" })).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.revision == revision && view.mount_is_current(&receipt)
                        && !view.plugin_home_composing(cx) && view.current(window, cx) && !window.has_active_dialog(cx)
                        && view.settle_plugin_home_fields(window, cx) {
                        view.set_plugin_home_property(token, Property::Mode(mode), cx);
                    }
                })));
        }
        for (index, delta) in [-1isize, 1].into_iter().enumerate() {
            let receipt = mount.clone();
            let next = config.limit.saturating_add_signed(delta).clamp(1, 25);
            panel = panel.child(Button::new(SharedString::from(format!("plugin-home-limit-{index}"))).small()
                .label(format!("Limit {} {}", config.limit, if delta < 0 { "−" } else { "+" })).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.revision == revision && view.mount_is_current(&receipt)
                        && !view.plugin_home_composing(cx) && view.current(window, cx) && !window.has_active_dialog(cx)
                        && view.settle_plugin_home_fields(window, cx) {
                        view.set_plugin_home_property(token, Property::Limit(next), cx);
                    }
                })));
        }
        Some(panel.into_any_element())
    }
}
