use super::*;
pub(super) use multi_launcher::settings::mkmacro_properties::Disclosure;
use multi_launcher::settings::mkmacro_properties::AllSections;
use multi_launcher::settings::{MkMacroPropertiesPreferences, Settings};

pub(super) struct Presentation {
    path: String,
    pub(super) preferences: MkMacroPropertiesPreferences,
    before_reveal: Option<MkMacroPropertiesPreferences>,
}

impl Presentation {
    pub(super) fn reveal_activation(&mut self) {
        self.before_reveal.get_or_insert_with(|| self.preferences.clone());
        self.preferences.master_open = true;
        self.preferences.focus_steps = false;
        self.preferences.activation_open = true;
    }

    pub(super) fn load(path: String) -> Self {
        let preferences = Settings::read_current(&path)
            .map(|settings| settings.mkmacro_properties)
            .unwrap_or_default();
        Self { path, preferences, before_reveal: None }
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

    pub(super) fn signature_open(&self) -> bool {
        self.show_sections() && self.preferences.reusable_signature_open
    }

    fn group_visible(&self, group: Disclosure, selected: Option<u64>) -> bool {
        self.show_sections() && (selected.is_some() || matches!(group, Disclosure::Recording))
    }

    fn recording_open(&self) -> bool {
        self.show_sections() && self.preferences.recording_open
    }

    fn baseline(&self) -> &MkMacroPropertiesPreferences {
        self.before_reveal.as_ref().unwrap_or(&self.preferences)
    }
}

impl Manager {
    fn property_current(&self, selection: &Arc<()>, window: &mut Window, cx: &mut App) -> bool {
        Arc::ptr_eq(selection, &self.description_epoch)
            && self.authoring_unblocked(cx)
            && self.field_host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
    }

    fn finish_disclosure(
        &mut self,
        result: anyhow::Result<MkMacroPropertiesPreferences>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(preferences) => {
                let recording = self.property_presentation.recording_open();
                self.property_presentation.preferences = preferences;
                self.property_presentation.before_reveal = None;
                if recording && !self.property_presentation.recording_open() {
                    self.cancel_property_record_toggle();
                }
            }
            Err(error) => self.status = Some(format!("Could not save Macro Properties: {error}")),
        }
        cx.notify();
    }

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
        let presentation = &self.property_presentation;
        let result = disclosure.persist(&presentation.path, disclosure.value(presentation.baseline()), desired);
        self.finish_disclosure(result, cx);
    }

    fn all_sections_button(&self, action: AllSections, cx: &mut Context<Self>) -> AnyElement {
        let (id, label) = match action {
            AllSections::Expand => ("mkmacro-expand-all-properties", "Expand All"),
            AllSections::Collapse => ("mkmacro-collapse-all-properties", "Collapse All"),
        };
        let expected = self.property_presentation.preferences.clone();
        let selection = self.description_epoch.clone();
        let enabled = self.authoring_unblocked(cx);
        let button = self.button(id, label, !enabled, cx, move |view, window, cx| {
            let presentation = &view.property_presentation;
            if view.property_current(&selection, window, cx) && presentation.preferences == expected {
                let result = action.persist(&presentation.path, presentation.baseline());
                view.finish_disclosure(result, cx);
            }
        }).small();
        self.jump.button(button, id, label, enabled, cx)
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
            .child(self.all_sections_button(AllSections::Expand, cx))
            .child(self.all_sections_button(AllSections::Collapse, cx))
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
        let selection = self.description_epoch.clone();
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
        let enabled = self.authoring_unblocked(cx);
        let focus = self.jump.handle(id, cx).filter(|_| enabled);
        let control = Checkbox::new(id)
            .when_some(focus.as_ref(), |control, focus| control.track_focus(focus).tab_stop(true))
            .checked(checked)
            .disabled(!enabled)
            .accessibility_label(label)
            .rounded(px(3.))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.property_current(&selection, window, cx) { return; }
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
                    .id(format!("{id}-content"))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(indicator)
                    .child(Label::new(label).id("caption")),
            );
        self.jump.target(control, id, label, TargetKind::Checkbox, focus, cx)
    }

    pub(super) fn property_disclosure(
        &self, disclosure: Disclosure, id: &'static str, label: &'static str, cx: &mut Context<Self>,
    ) -> AnyElement {
        let expanded = disclosure.value(&self.property_presentation.preferences);
        let mount = self.mount.clone();
        let selection = self.description_epoch.clone();
        self.jump.button(Button::new(id)
            .small()
            .self_start()
            .h(px(28.))
            .label(format!("{} {label}", if expanded { "▼" } else { "▶" }))
            .when(expanded, |button| button.primary())
            .when(!expanded, |button| button.ghost())
            .accessibility_label(label)
            .disabled(!self.authoring_unblocked(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.property_presentation.group_visible(disclosure, view.selected)
                    && view.property_current(&selection, window, cx)
                {
                    view.change_property_disclosure(
                        disclosure,
                        expanded,
                        !expanded,
                        &mount,
                        window,
                        cx,
                    );
                }
            })), format!("group/{id}"), label, self.authoring_unblocked(cx), cx)
    }

    pub(super) fn activation_properties(&self, item: &MkMacro, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id;
        let selection = self.description_epoch.clone();
        let chord = item.hotkey.as_ref().map(multi_launcher::mkmacro::hotkeys::canonical_hotkey)
            .unwrap_or_else(|| "None".into());
        div().id("mkmacro-activation-properties").flex().flex_col().gap_1()
            .child(self.property_disclosure(Disclosure::Activation, "mkmacro-activation-disclosure", "Activation", cx))
            .when(self.property_presentation.preferences.activation_open, |area| {
                area.child(self.button("mkmacro-playback-hotkey", format!("Hotkey: {chord}"),
                    !self.authoring_unblocked(cx), cx, move |view, window, cx| {
                        if view.property_current(&selection, window, cx)
                            && view.property_presentation.show_sections()
                            && view.property_presentation.preferences.activation_open
                        {
                            view.open_playback_hotkey(id, window, cx);
                        }
                    }).self_start())
            }).into_any_element()
    }

    pub(super) fn signature_properties(&self, item: &MkMacro, locked: bool, cx: &mut Context<Self>) -> AnyElement {
        div().id("mkmacro-signature-properties").flex().flex_col().gap_1()
            .child(self.property_disclosure(Disclosure::ReusableSignature, "mkmacro-signature-disclosure", "Reusable Signature", cx))
            .when(self.property_presentation.signature_open(), |area| {
                area.child(self.signature_editor_view(item, locked, cx))
            }).into_any_element()
    }

    pub(super) fn recording_properties(&self, cx: &mut Context<Self>) -> AnyElement {
        let selection = self.description_epoch.clone();
        let chord = if self.record_toggle_capture_waiting() {
            "Press a key…".to_owned()
        } else {
            multi_launcher::mkmacro::hotkeys::canonical_hotkey(&self.draft.settings.record_toggle_hotkey)
        };
        div().id("mkmacro-recording-properties").flex().flex_col().gap_1()
            .child(self.property_disclosure(Disclosure::Recording, "mkmacro-recording-disclosure", "Recording", cx))
            .when(self.property_presentation.recording_open(), |area| {
                area.child(self.button("mkmacro-record-toggle-property", format!("Record Toggle: {chord}"),
                    !self.authoring_unblocked(cx), cx, move |view, window, cx| {
                        if view.property_current(&selection, window, cx)
                            && view.property_presentation.recording_open()
                            && let Err(error) = view.open_record_shortcut_editor(
                                multi_launcher::hotkey::directory::MacroRecorderSetting::RecordToggle,
                                recording_controls::CaptureOrigin::Properties, window, cx,
                            )
                        {
                            view.status = Some(error.into());
                            cx.notify();
                        }
                    }).self_start())
                    .when(record_toggle_playback_conflict(&self.draft), |area| {
                        area.child(Label::new("hotkey conflicts with an enabled macro")
                            .id("mkmacro-record-toggle-playback-conflict"))
                    })
                    .children(self.recorder_shortcut_conflict().map(|message| {
                        Label::new(message.to_owned()).id("mkmacro-record-toggle-conflict")
                    }))
            }).into_any_element()
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_property_groups_respect_selection_compact_and_directory_reveal() {
    let mut preferences = MkMacroPropertiesPreferences::default();
    preferences.expand_all();
    let mut presentation = Presentation {
        path: String::new(),
        preferences,
        before_reveal: None,
    };
    for group in [Disclosure::Identity, Disclosure::Activation, Disclosure::Playback, Disclosure::ReusableSignature] {
        assert!(!presentation.group_visible(group, None));
        assert!(presentation.group_visible(group, Some(42)));
    }
    assert!(presentation.group_visible(Disclosure::Recording, None));
    assert!(presentation.signature_open() && presentation.recording_open());
    presentation.preferences.focus_steps = true;
    assert!(!presentation.group_visible(Disclosure::Recording, None));
    assert!(!presentation.signature_open() && !presentation.recording_open());
    presentation.preferences.collapse_all();
    let persisted = presentation.preferences.clone();
    presentation.reveal_activation();
    assert!(presentation.group_visible(Disclosure::Activation, Some(42)));
    assert!(presentation.preferences.activation_open);
    assert!(!presentation.playback_open() && !presentation.signature_open());
    assert_eq!(presentation.baseline(), &persisted);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_focus_steps_preserves_saved_disclosures() {
    let mut presentation = Presentation {
        path: String::new(),
        before_reveal: None,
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

fn record_toggle_playback_conflict(document: &MkMacroDocument) -> bool {
    use multi_launcher::mkmacro::hotkeys::{HotkeyDiagnosticSeverity, validate_hotkeys};
    validate_hotkeys(document, &[]).iter().any(|diagnostic| {
        diagnostic.severity == HotkeyDiagnosticSeverity::Error
            && diagnostic.message == "hotkey conflicts with the recording toggle"
    })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_property_record_toggle_conflict_requires_enabled_playback_collision() {
    use multi_launcher::mkmacro::{MkHotkey, MkKey};
    let mut document = MkMacroDocument::default();
    let other = MkHotkey { key: MkKey::Function(5), modifiers: vec![] };
    document.settings.recorder.pause_resume_hotkey = Some(other.clone());
    document.settings.recorder.marker_hotkey = Some(other);
    let id = add_macro(&mut document).unwrap();
    let index = document.macros.iter().position(|item| item.id == id).unwrap();
    document.macros[index].enabled = true;
    document.macros[index].hotkey = document.settings.recorder.marker_hotkey.clone();
    assert!(!record_toggle_playback_conflict(&document));
    document.macros[index].hotkey = Some(document.settings.record_toggle_hotkey.clone());
    assert!(record_toggle_playback_conflict(&document));
    document.macros[index].enabled = false;
    assert!(!record_toggle_playback_conflict(&document));
}
