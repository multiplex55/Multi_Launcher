//! Retained Weather settings for one selected, mounted Dashboard slot.
use super::*;
use multi_launcher::dashboard::checked_editor::WeatherProperty;
use multi_launcher::dashboard::widgets::WeatherSiteConfig;

pub(super) const LOCATION: usize = 0;
pub(super) const URL: usize = 1;

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 2],
    pub(super) valid: bool,
    _events: Vec<Subscription>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                // A widget change can first mount the panel while its chooser owns input.
                // Retry initialization only after the editor has regained authority.
                if editor.current_weather_fields().is_none()
                    && !self.disabled
                    && editor.weather_edit_allowed(window, cx)
                {
                    editor.schedule_recent_notes_fields(window, cx);
                }
                editor.render_weather_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

fn field_values(config: WeatherSiteConfig) -> [String; 2] {
    [
        config.location.unwrap_or_default(),
        config.url.unwrap_or_default(),
    ]
}

fn pending_edit(config: &WeatherSiteConfig, location: &str, url: &str) -> Option<WeatherProperty> {
    let location =
        (config.location.as_deref().unwrap_or_default() != location).then(|| location.to_owned());
    let url = (config.url.as_deref().unwrap_or_default() != url).then(|| url.to_owned());
    (location.is_some() || url.is_some()).then_some(WeatherProperty::Edit { location, url })
}

impl Editor {
    pub(super) fn weather_config(&self, token: SlotToken) -> Option<WeatherSiteConfig> {
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "weather_site" || !slot.settings.is_object() {
            return None;
        }
        serde_json::from_value(slot.settings).ok()
    }

    pub(super) fn current_weather_fields(&self) -> Option<&Fields> {
        self.weather_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn weather_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 2]> {
        Some(
            self.current_weather_fields()?
                .inputs
                .each_ref()
                .map(|input| (input.clone(), input.read(cx).value())),
        )
    }

    pub(super) fn weather_pending(&self, cx: &App) -> bool {
        self.current_weather_fields()
            .filter(|fields| fields.valid)
            .is_some_and(|fields| {
                self.weather_config(fields.token).is_some_and(|config| {
                    pending_edit(
                        &config,
                        fields.inputs[LOCATION].read(cx).value().as_str(),
                        fields.inputs[URL].read(cx).value().as_str(),
                    )
                    .is_some()
                })
            })
    }

    pub(super) fn weather_composing(&self, cx: &App) -> bool {
        self.current_weather_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_weather_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_weather_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    fn weather_edit_allowed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn sync_weather_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_weather_fields().is_some() {
            return;
        }
        self.weather_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        if !self
            .slot_metadata(token)
            .is_some_and(|(slot, _)| slot.widget == "weather_site")
            || !self.weather_edit_allowed(window, cx)
        {
            return;
        }
        let config = self.set_weather_property(token, WeatherProperty::Materialize, cx);
        let valid = config.is_some();
        let inputs = field_values(config.unwrap_or_default())
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        self.install_weather_fields(token, inputs, valid, window, cx);
    }

    pub(super) fn install_weather_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 2],
        valid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !matches!(
                            event,
                            InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }
                        ) || !view.current_weather_fields().is_some_and(|fields| {
                            fields.valid
                                && fields.token == token
                                && fields.mount.matches(&mount)
                                && &fields.inputs[index] == input
                        }) {
                            return;
                        }
                        if view.weather_composing(cx) || !view.weather_edit_allowed(window, cx) {
                            cx.notify();
                            return;
                        }
                        view.settle_weather_fields(window, cx);
                    },
                )
            })
            .collect();
        self.weather_fields = Some(Fields {
            token,
            mount,
            inputs,
            valid,
            _events: events,
        });
    }

    pub(super) fn settle_weather_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_weather_fields().filter(|fields| fields.valid) else {
            return true;
        };
        if self.weather_composing(cx) {
            self.status = Some("Finish composing the Weather field before continuing.".into());
            cx.notify();
            return false;
        }
        let token = fields.token;
        let Some(config) = self.weather_config(token) else {
            return false;
        };
        let Some(edit) = pending_edit(
            &config,
            fields.inputs[LOCATION].read(cx).value().as_str(),
            fields.inputs[URL].read(cx).value().as_str(),
        ) else {
            return true;
        };
        if !self.weather_edit_allowed(window, cx) {
            return false;
        }
        let Some(updated) = self.set_weather_property(token, edit, cx) else {
            return false;
        };
        self.sync_weather_values(updated, window, cx);
        true
    }

    fn sync_weather_values(
        &self,
        config: WeatherSiteConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = self.current_weather_fields() else {
            return;
        };
        for (input, value) in fields.inputs.iter().zip(field_values(config)) {
            if input.read(cx).value().as_str() != value {
                input.update(cx, |field, cx| field.set_value(value, window, cx));
            }
        }
    }

    fn set_weather_property(
        &mut self,
        token: SlotToken,
        property: WeatherProperty,
        cx: &mut Context<Self>,
    ) -> Option<WeatherSiteConfig> {
        if self.selected != Some(token) {
            return None;
        }
        let (expected, _) = self.slot_metadata(token)?;
        let root = self.root.upgrade()?;
        let default = root
            .read(cx)
            .dashboard_source
            .default_location();
        let result = self
            .draft
            .as_ref()?
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_weather_property(token, &expected, default.as_deref(), property)
                    .map_err(|error| error.to_string())
            });
        let config = match result {
            Ok(edit) => {
                if edit.changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = edit.parse_error;
                }
                Some(edit.config)
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        };
        cx.notify();
        config
    }

    fn review_weather_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.weather_edit_allowed(window, cx) || !self.settle_weather_fields(window, cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.weather_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.weather_composing(cx)
                    || view.weather_receipt(cx) != receipt
                    || view
                        .set_weather_property(token, WeatherProperty::Reset, cx)
                        .is_none()
                {
                    return false;
                }
                view.weather_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn render_weather_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.current_weather_fields()?;
        let token = fields.token;
        let mount = fields.mount.clone();
        let inputs = fields.inputs.clone();
        let revision = self.revision;
        let current = move |editor: &Editor| {
            editor.revision == revision
                && editor.current_weather_fields().is_some_and(|live| {
                    live.token == token && live.mount.matches(&mount) && live.inputs == inputs
                })
        };
        let reset_current = current.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let panel = div()
            .id("dashboard-weather-settings")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: weather_site"))
                    .child(settings_available(cx))
                    .child(
                        self.jump_reset(
                            token,
                            "weather_site",
                            disabled,
                            Button::new("dashboard-weather-reset")
                                .small()
                                .label("Reset to defaults")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if reset_current(view) {
                                        view.review_weather_reset(token, window, cx);
                                    }
                                })),
                            cx,
                        ),
                    ),
            );
        if !fields.valid {
            return Some(
                panel
                    .child(Label::new(
                        "Weather settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        }
        let default_location = self
            .root
            .upgrade()?
            .read(cx)
            .dashboard_source
            .default_location();
        let jump = self.weather_bindings(token, disabled, cx);
        let row = |label: &'static str, index: usize| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Label::new(label)
                        .id(("dashboard-weather-label", index))
                        .text_sm(),
                )
                .child(
                    div().flex_1().min_w_0().max_w(px(280.)).child(
                        jump.weather_input(
                            index,
                            Input::new(&fields.inputs[index])
                                .small()
                                .aria_label(label)
                                .readonly(disabled),
                            cx,
                        ),
                    ),
                )
        };
        Some(
            panel
                .child(row("Location", LOCATION))
                .when_some(default_location, |panel, location| {
                    panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Dashboard default").text_sm())
                            .child(div().font_family("Consolas").text_sm().child(location.clone()))
                            .child(
                                jump.weather_default(
                                    Button::new("dashboard-weather-use-default")
                                        .small()
                                        .label("Use default")
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            if current(view)
                                                && view.weather_edit_allowed(window, cx)
                                                && view.root.upgrade().is_some_and(|root| {
                                                    root.read(cx).dashboard_source.default_location_current(&location)
                                                })
                                                && view.settle_weather_fields(window, cx)
                                                && let Some(config) = view.set_weather_property(
                                                    token,
                                                    WeatherProperty::UseDefault,
                                                    cx,
                                                )
                                            {
                                                view.sync_weather_values(config, window, cx);
                                            }
                                        })),
                                    cx,
                                ),
                            ),
                    )
                })
                .child(row("URL template", URL))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{WeatherProperty, WeatherSiteConfig, field_values, pending_edit};

    #[test]
    fn weather_pending_fields_keep_literal_text_and_only_submit_changed_inputs() {
        let config = WeatherSiteConfig {
            location: Some("Fixture City".into()),
            url: Some("fixture".into()),
        };
        assert!(pending_edit(&config, "Fixture City", "fixture").is_none());
        assert!(matches!(pending_edit(&config, "  x  ", "fixture"),
            Some(WeatherProperty::Edit { location: Some(location), url: None }) if location == "  x  "));
        assert!(matches!(pending_edit(&config, "Fixture City", ""),
            Some(WeatherProperty::Edit { location: None, url: Some(url) }) if url.is_empty()));
        assert!(matches!(pending_edit(&config, "city", "url"),
            Some(WeatherProperty::Edit { location: Some(location), url: Some(url) })
                if location == "city" && url == "url"));
        assert_eq!(field_values(config), ["Fixture City", "fixture"]);
    }
}
