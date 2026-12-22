//! Checked Scratchpad settings in the Dashboard editor.
use super::*;
use multi_launcher::dashboard::checked_editor::ScratchpadProperty;
use multi_launcher::dashboard::widgets::{RefreshMode, ScratchpadConfig};

pub(super) struct Fields {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    path: Entity<InputState>,
    _events: Subscription,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.scratchpad_properties(self.disabled, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    fn scratchpad_config(&self, token: SlotToken) -> Option<Result<ScratchpadConfig, serde_json::Error>> {
        let (slot, _) = self.slot_metadata(token)?;
        (slot.widget == "scratchpad").then(|| {
            if slot.settings.is_null() { Ok(ScratchpadConfig::default()) }
            else { serde_json::from_value(slot.settings) }
        })
    }

    pub(super) fn scratchpad_composing(&self, cx: &App) -> bool {
        self.scratchpad_fields.as_ref().is_some_and(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
                && fields.path.read(cx).has_active_composition()
        })
    }

    pub(super) fn settle_scratchpad_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(fields) = self.scratchpad_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        }) else { return true; };
        let token = fields.token;
        let path = fields.path.clone();
        if path.read(cx).has_active_composition() { return false; }
        let value = path.read(cx).value().to_string();
        let Some(Ok(config)) = self.scratchpad_config(token) else { return false; };
        let old = config.storage_path.unwrap_or_default();
        if value == old || (value.trim().is_empty() && old.is_empty()) { return true; }
        if self.busy || self.unverified || self.rehosting || !self.current(window, cx) || window.has_active_dialog(cx) { return false; }
        self.set_scratchpad_property(token, ScratchpadProperty::Path(value), cx)
    }

    fn set_scratchpad_property(&mut self, token: SlotToken, property: ScratchpadProperty, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_scratchpad_property(token, &expected, property).map_err(|error| error.to_string()));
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

    fn scratchpad_properties(&mut self, disabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.scratchpad_config(token)?;
        let mount = self.mount.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let mut panel = div().flex().flex_col().gap_1().child(Label::new("Scratchpad settings"));
        let config = match config {
            Ok(config) => config,
            Err(_) => {
                let reset_mount = mount.clone();
                let revision = self.revision;
                return Some(panel.child(Label::new("Invalid Scratchpad settings."))
                    .child(Button::new("scratchpad-reset-invalid").small().label("Reset to defaults").disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.selected == Some(token) && view.revision == revision && view.mount_is_current(&reset_mount)
                                && !view.busy && !view.rehosting && view.current(window, cx) && !window.has_active_dialog(cx) {
                                if view.set_scratchpad_property(token, ScratchpadProperty::Reset, cx) {
                                    view.scratchpad_fields = None;
                                }
                            }
                        }))).into_any_element());
            }
        };
        let needs_input = self.scratchpad_fields.as_ref().is_none_or(|fields| fields.token != token || !fields.mount.matches(&mount));
        if needs_input {
            let path = cx.new(|cx| InputState::new(window, cx).default_value(config.storage_path.clone().unwrap_or_default()));
            let source_mount = mount.clone();
            let events = cx.subscribe_in(&path, window, move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change | InputEvent::Blur)
                    || input.read(cx).has_active_composition() || !view.mount_is_current(&source_mount)
                    || view.selected != Some(token) || view.busy || view.unverified || view.rehosting
                    || !view.current(window, cx) || window.has_active_dialog(cx)
                    || !view.scratchpad_fields.as_ref().is_some_and(|fields| fields.token == token && fields.path == *input)
                { return; }
                let value = input.read(cx).value().to_string();
                let old = view.scratchpad_config(token).and_then(Result::ok).and_then(|config| config.storage_path).unwrap_or_default();
                if value != old && !(value.trim().is_empty() && old.is_empty()) {
                    view.set_scratchpad_property(token, ScratchpadProperty::Path(value), cx);
                }
            });
            self.scratchpad_fields = Some(Fields { token, mount: mount.clone(), path, _events: events });
        }
        let path = self.scratchpad_fields.as_ref()?.path.clone();
        panel = panel.child(Label::new("Storage file")).child(Input::new(&path).disabled(disabled));
        let revision = self.revision;
        let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
            RefreshMode::Manual
        } else { config.refresh_mode };
        let mut actions = vec![
            ("Refresh mode".to_owned(), format!("{mode}"), ScratchpadProperty::Mode(match mode {
                RefreshMode::Auto => RefreshMode::Manual, RefreshMode::Manual => RefreshMode::Throttled, RefreshMode::Throttled => RefreshMode::Auto,
            })),
        ];
        for (label, value, kind, step) in [
            ("Refresh seconds", config.refresh_interval_secs, 0, 0.5),
            ("Throttle seconds", config.refresh_throttle_secs, 1, 0.5),
            ("Save debounce", config.debounce_secs, 2, 0.1),
        ] {
            if kind == 1 && mode != RefreshMode::Throttled { continue; }
            for (symbol, delta) in [("−", -step), ("+", step)] {
                let next = (value + delta).clamp(if kind == 2 { 0.1 } else { 1.0 }, if kind == 2 { 5.0 } else { 300.0 });
                let property = match kind { 0 => ScratchpadProperty::Interval(next), 1 => ScratchpadProperty::Throttle(next), _ => ScratchpadProperty::Debounce(next) };
                actions.push((format!("{label} {symbol}"), format!("{value:.1}"), property));
            }
        }
        actions.push(("Reset to defaults".into(), "Reset".into(), ScratchpadProperty::Reset));
        for (index, (label, value, property)) in actions.into_iter().enumerate() {
            let receipt = mount.clone();
            panel = panel.child(Button::new(SharedString::from(format!("scratchpad-property-{index}")))
                .small().label(format!("{label}: {value}")).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected != Some(token) || view.revision != revision || !view.mount_is_current(&receipt)
                        || view.busy || view.unverified || view.rehosting || view.scratchpad_composing(cx)
                        || !view.current(window, cx) || window.has_active_dialog(cx) { return; }
                    let reset = matches!(property, ScratchpadProperty::Reset);
                    if view.set_scratchpad_property(token, property.clone(), cx) && reset {
                        view.scratchpad_fields = None;
                    }
                })));
        }
        Some(panel.into_any_element())
    }
}
