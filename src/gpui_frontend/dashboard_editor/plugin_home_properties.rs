//! Checked Plugin Home settings, including retained text composition.
use super::*;
use super::jump::PluginHomeControl as Role;
use multi_launcher::dashboard::checked_editor::PluginHomeProperty as Property;
use multi_launcher::dashboard::widgets::{PluginHomeConfig, PluginHomeMode};

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 1],
    pub(super) chooser_epoch: u64,
    pub(super) chooser: Option<(u64, Vec<String>)>,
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
    pub(super) fn plugin_home_choices(&self, cx: &App) -> Option<Vec<String>> {
        self.root.upgrade().map(|root| {
            let root = root.read(cx);
            let enabled = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
            super::super::dashboard::plugin_home::chooser_names(&root.search_catalog.providers, enabled.as_deref())
        })
    }

    pub(super) fn plugin_home_config(&self, token: SlotToken) -> Option<Result<PluginHomeConfig, serde_json::Error>> {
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
        let seed = (!values[0].trim().is_empty()).then(|| values[0].clone());
        if seed == config.query_seed { return true; }
        if self.busy || self.unverified || self.rehosting || !self.current(window, cx) || window.has_active_dialog(cx) { return false; }
        self.set_plugin_home_property(token, Property::QuerySeed(seed), cx)
    }

    pub(super) fn prepare_plugin_home_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = self.selected else { return; };
        let Some(Ok(config)) = self.plugin_home_config(token) else { return; };
        let mount = self.mount.clone();
        if self.plugin_home_fields.as_ref().is_none_or(|f| f.token != token || !f.mount.matches(&mount)) {
            let inputs = [config.query_seed.clone().unwrap_or_default()]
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
                    let property = Property::QuerySeed((!value.trim().is_empty()).then_some(value));
                    if view.set_plugin_home_property(token, property, cx)
                        && let Some(fields) = view.plugin_home_fields.as_mut() { fields.chooser = None; }
                }));
            }
            self.plugin_home_fields = Some(Fields { token, mount: mount.clone(), inputs, chooser_epoch: 0, chooser: None, _events: events });
        }
    }

    fn plugin_home_properties(&mut self, disabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.plugin_home_config(token)?;
        let mount = self.mount.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let mut panel = div().flex().flex_col().gap_1().child(Label::new("Plugin Home settings"));
        let revision = self.revision;
        let reset_mount = mount.clone();
        let reset = Button::new("plugin-home-reset").small().label("Reset to defaults").disabled(disabled)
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
            }));
        panel = panel.child(self.jump_reset(token, "plugin_home", disabled, reset, cx));
        let Ok(config) = config else { return Some(panel.child(Label::new("Invalid Plugin Home settings.")).into_any_element()); };
        self.prepare_plugin_home_fields(window, cx);
        let jump = self.plugin_home_bindings(token, disabled, cx);
        let fields = self.plugin_home_fields.as_ref()?;
        let choices = self.plugin_home_choices(cx);
        let selected = match config.plugin.as_deref() {
            Some(name) if choices.as_ref().is_some_and(|names| !names.iter().any(|n| n == name)) =>
                format!("{name} (unavailable)"),
            Some(name) => name.to_owned(),
            None => "First installed".to_owned(),
        };
        let trigger_mount = mount.clone();
        panel = panel.child(Label::new("Plugin"))
            .child(jump.button(Role::Provider, Button::new("plugin-home-choose").small().label(selected)
                .disabled(disabled || choices.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected != Some(token) || view.revision != revision || !view.mount_is_current(&trigger_mount)
                        || !view.current(window, cx) || window.has_active_dialog(cx)
                        || !view.settle_plugin_home_fields(window, cx) { return; }
                    let Some(names) = view.plugin_home_choices(cx) else { return; };
                    let revision = view.revision;
                    if let Some(fields) = view.plugin_home_fields.as_mut() {
                        fields.chooser_epoch = fields.chooser_epoch.wrapping_add(1);
                        fields.chooser = if fields.chooser.is_some() { None } else { Some((revision, names)) };
                        cx.notify();
                    }
                })), cx));
        if let Some((opening_revision, names)) = fields.chooser.as_ref().filter(|(r, names)|
            *r == self.revision && choices.as_ref() == Some(names)) {
            for (index, name) in std::iter::once(None).chain(names.iter().cloned().map(Some)).enumerate() {
                let label = name.clone().unwrap_or_else(|| "First installed".into());
                let receipt = mount.clone();
                let opening_revision = *opening_revision;
                panel = panel.child(jump.button(Role::Choice(index), Button::new(SharedString::from(format!("plugin-home-choice-{index}"))).small()
                    .label(label).disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.selected != Some(token) || view.revision != opening_revision || !view.mount_is_current(&receipt)
                            || !view.current(window, cx) || window.has_active_dialog(cx)
                            || !view.settle_plugin_home_fields(window, cx) { return; }
                        let Some(names) = view.plugin_home_choices(cx) else { return; };
                        let valid = view.plugin_home_fields.as_ref().and_then(|f| f.chooser.as_ref())
                            .is_some_and(|(r, saved)| *r == opening_revision && *saved == names
                                && if index == 0 { name.is_none() } else { saved.get(index - 1) == name.as_ref() });
                        if !valid { return; }
                        if view.set_plugin_home_property(token, Property::Plugin(name.clone()), cx)
                            && let Some(fields) = view.plugin_home_fields.as_mut() { fields.chooser = None; }
                    })), cx));
            }
            let receipt = mount.clone();
            let opening_revision = *opening_revision;
            panel = panel.child(jump.button(Role::Cancel, Button::new("plugin-home-choice-cancel").small().label("Cancel").disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.revision == opening_revision && view.mount_is_current(&receipt)
                        && view.current(window, cx) && !window.has_active_dialog(cx) && view.settle_plugin_home_fields(window, cx)
                        && let Some(fields) = view.plugin_home_fields.as_mut() { fields.chooser = None; cx.notify(); }
                })), cx));
        }
        for (index, mode) in [PluginHomeMode::Commands, PluginHomeMode::Search].into_iter().enumerate() {
            let receipt = mount.clone();
            panel = panel.child(jump.button(Role::Mode(index), Button::new(SharedString::from(format!("plugin-home-mode-{index}"))).small()
                .label(format!("{mode:?}{}", if config.mode == mode { " ✓" } else { "" })).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.revision == revision && view.mount_is_current(&receipt)
                        && !view.plugin_home_composing(cx) && view.current(window, cx) && !window.has_active_dialog(cx)
                        && view.settle_plugin_home_fields(window, cx) {
                        view.set_plugin_home_property(token, Property::Mode(mode), cx);
                    }
                })), cx));
        }
        panel = panel.child(Label::new("Query seed"))
            .child(jump.plugin_home_seed(Input::new(&fields.inputs[0]).disabled(disabled), cx));
        for (index, delta) in [-1isize, 1].into_iter().enumerate() {
            let receipt = mount.clone();
            let next = config.limit.saturating_add_signed(delta).clamp(1, 25);
            panel = panel.child(jump.button(Role::Limit(index), Button::new(SharedString::from(format!("plugin-home-limit-{index}"))).small()
                .label(format!("Limit {} {}", config.limit, if delta < 0 { "−" } else { "+" })).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.revision == revision && view.mount_is_current(&receipt)
                        && !view.plugin_home_composing(cx) && view.current(window, cx) && !window.has_active_dialog(cx)
                        && view.settle_plugin_home_fields(window, cx) {
                        view.set_plugin_home_property(token, Property::Limit(next), cx);
                    }
                })), cx));
        }
        Some(panel.into_any_element())
    }
}
