use super::*;
pub(super) use multi_launcher::settings::mkmacro_properties::Disclosure;
use multi_launcher::settings::{MkMacroPropertiesPreferences, Settings};

pub(super) struct Presentation {
    path: String,
    preferences: MkMacroPropertiesPreferences,
}

impl Presentation {
    pub(super) fn reveal_playback(&mut self) {
        self.preferences.master_open = true;
        self.preferences.focus_steps = false;
        self.preferences.playback_open = true;
    }

    pub(super) fn load(path: String) -> Self {
        let preferences = Settings::read_current(&path)
            .map(|settings| settings.mkmacro_properties)
            .unwrap_or_default();
        Self { path, preferences }
    }

    pub(super) fn show_sections(&self) -> bool {
        self.preferences.master_open && !self.preferences.focus_steps
    }

    pub(super) fn identity_open(&self) -> bool {
        self.preferences.identity_open
    }

    pub(super) fn playback_open(&self) -> bool {
        self.preferences.playback_open
    }
}

impl Manager {
    pub(super) fn change_property_disclosure(
        &mut self,
        disclosure: Disclosure,
        expected: bool,
        desired: bool,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.live(mount, window)
            || !self.authoring_unblocked(cx)
            || self.field_host != window.window_handle().window_id()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || disclosure.value(&self.property_presentation.preferences) != expected
        {
            return;
        }
        match disclosure.persist(&self.property_presentation.path, expected, desired) {
            Ok(preferences) => self.property_presentation.preferences = preferences,
            Err(error) => self.status = Some(format!("Could not save Macro Properties: {error}")),
        }
        cx.notify();
    }

    pub(super) fn properties_heading(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("mkmacro-properties-heading")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new("Macro Properties").id("mkmacro-properties-title"))
            .child(self.property_checkbox(
                Disclosure::Sections,
                "mkmacro-show-sections",
                "Show sections",
                cx,
            ))
            .child(self.property_checkbox(
                Disclosure::FocusSteps,
                "mkmacro-focus-steps",
                "Focus Steps",
                cx,
            ))
            .into_any_element()
    }

    fn property_checkbox(
        &self,
        disclosure: Disclosure,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let checked = disclosure.value(&self.property_presentation.preferences);
        let theme = cx.theme();
        let ring = theme.ring;
        let indicator = CheckboxIndicator::new()
            .checked(checked)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.border)
            .when(checked, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .items_center()
            .justify_center()
            .child(if checked { "✓" } else { "" });
        let owner = cx.weak_entity();
        Checkbox::new(id)
            .checked(checked)
            .disabled(!self.authoring_unblocked(cx))
            .accessibility_label(label)
            .rounded(px(3.))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    view.change_property_disclosure(
                        disclosure,
                        checked,
                        state == CheckboxState::Checked,
                        &mount,
                        window,
                        cx,
                    );
                });
            })
            .child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(indicator)
                    .child(Label::new(label).id("caption")),
            )
            .into_any_element()
    }

    pub(super) fn identity_disclosure(&self, cx: &mut Context<Self>) -> AnyElement {
        let expanded = self.property_presentation.identity_open();
        let mount = self.mount.clone();
        Button::new("mkmacro-identity-disclosure")
            .small()
            .self_start()
            .h(px(28.))
            .label(if expanded {
                "▼ Identity"
            } else {
                "▶ Identity"
            })
            .when(expanded, |button| button.primary())
            .when(!expanded, |button| button.ghost())
            .accessibility_label("Identity")
            .disabled(!self.authoring_unblocked(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.property_presentation.show_sections() {
                    view.change_property_disclosure(
                        Disclosure::Identity,
                        expanded,
                        !expanded,
                        &mount,
                        window,
                        cx,
                    );
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_focus_steps_preserves_saved_disclosures() {
    let mut presentation = Presentation {
        path: String::new(),
        preferences: MkMacroPropertiesPreferences {
            master_open: true,
            identity_open: false,
            playback_open: true,
            ..Default::default()
        },
    };
    assert!(presentation.show_sections());
    presentation.preferences.focus_steps = true;
    assert!(!presentation.show_sections());
    assert!(presentation.preferences.master_open);
    presentation.preferences.focus_steps = false;
    assert!(presentation.show_sections() && presentation.playback_open());
    assert!(!presentation.identity_open());
    presentation.preferences.master_open = false;
    assert!(!presentation.show_sections());
    assert!(presentation.playback_open());
}
