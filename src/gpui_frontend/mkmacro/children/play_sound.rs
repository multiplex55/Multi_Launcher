use super::*;
use action_draft::Payload;
use action_draft::play_sound_supported as sound_supported;
use multi_launcher::sound::SOUND_NAMES;

fn sound_choices() -> impl Iterator<Item = &'static str> {
    SOUND_NAMES
        .iter()
        .copied()
        .filter(|name| *name != "None")
}

fn preview_sound(
    current_editor: bool,
    expected: &str,
    sound: &str,
    play: impl FnOnce(&str),
) {
    if current_editor && sound == expected && sound_supported(sound) {
        play(sound);
    }
}

fn select_sound(sound: &mut String, expected: &str, selected: &'static str) -> bool {
    if sound.as_str() != expected || !sound_supported(selected) {
        return false;
    }
    *sound = selected.to_owned();
    true
}

impl Pane {
    pub(super) fn play_sound_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let Payload::PlaySound(payload) = &editor.payload else {
            return Empty.into_any_element();
        };
        let sound = payload.sound.clone();
        let selected_sound = sound.clone();
        let enabled = self.interactive(cx);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let preview_mount = mount.clone();
        let preview_enabled = enabled && sound_supported(&sound);
        let menu_epoch = self.repeat_form_menu_epoch.clone();
        let error_color = appearance::to_hsla(appearance::current(cx).palette.error);

        div()
            .id("mkmacro-play-sound-fields")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new("Play Sound")
                    .id("mkmacro-play-sound-heading")
                    .text_size(px(18.)),
            )
            .child(
                Button::new("mkmacro-play-sound-choice")
                    .small()
                    .h(px(28.))
                    .w(px(180.))
                    .px(px(6.))
                    .accessibility_label("Sound")
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(Label::new(sound.clone()).id("choice").text_size(px(13.)))
                            .child(Label::new("▼").id("caret").text_size(px(10.))),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        let opening = menu_epoch.get().wrapping_add(1);
                        menu_epoch.set(opening);
                        for choice in sound_choices() {
                            let owner = owner.clone();
                            let mount = mount.clone();
                            let expected = selected_sound.clone();
                            menu = menu.item(
                                PopupMenuItem::new(choice)
                                    .checked(selected_sound.as_str() == choice)
                                    .on_click(move |_, window, app| {
                                        let _ = owner.update(app, |pane, cx| {
                                            if pane.receipt != receipt
                                                || pane.repeat_form_menu_epoch.get() != opening
                                                || !mount.is_current()
                                                || !mount.matches(&pane.mount)
                                                || !pane.in_host(window)
                                                || !pane.interactive(cx)
                                                || !window.is_window_active()
                                                || window.has_active_dialog(cx)
                                                || window.has_active_prompt()
                                            {
                                                return;
                                            }
                                            if let Some(editor) = pane.editor.as_mut()
                                                && editor.comment.entity_id() == draft
                                                && let Payload::PlaySound(payload) =
                                                    &mut editor.payload
                                                && select_sound(
                                                    &mut payload.sound,
                                                    &expected,
                                                    choice,
                                                )
                                            {
                                                cx.notify();
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .when(!sound_supported(&sound), |form| {
                form.child(
                    Label::new(format!("Unsupported sound: {sound}"))
                        .id("mkmacro-play-sound-error")
                        .text_sm()
                        .text_color(error_color)
                        .whitespace_normal(),
                )
            })
            .child(
                Button::new("mkmacro-play-sound-preview")
                    .label("Preview Sound")
                    .small()
                    .disabled(!preview_enabled)
                    .tab_stop(preview_enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if !preview_enabled || pane.receipt != receipt
                            || !preview_mount.is_current() || !preview_mount.matches(&pane.mount)
                            || !pane.in_host(window) || !pane.interactive(cx)
                            || !window.is_window_active() || window.has_active_dialog(cx)
                            || window.has_active_prompt()
                        {
                            return;
                        }
                        if let Some(editor) = &pane.editor
                            && let Payload::PlaySound(payload) = &editor.payload
                        {
                            preview_sound(
                                editor.comment.entity_id() == draft,
                                &sound,
                                &payload.sound,
                                multi_launcher::sound::play_sound,
                            );
                        }
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{action_draft, action_edit_matches, select_sound, sound_choices, sound_supported};
    use multi_launcher::mkmacro::{MkAction, MkPlaySoundPayload};
    use multi_launcher::sound::SOUND_NAMES;

    #[::core::prelude::v1::test]
    fn mkmacro_play_sound_preview_only_dispatches_the_live_supported_selection() {
        let mut played = Vec::new();
        for (current, expected, sound) in [
            (false, "Alarm.wav", "Alarm.wav"),
            (true, "Alarm.wav", "Alarm02.wav"),
            (true, "None", "None"),
            (true, "Retired.wav", "Retired.wav"),
            (true, "Alarm07.wav", "Alarm07.wav"),
        ] {
            super::preview_sound(current, expected, sound, |name| played.push(name.to_owned()));
        }
        assert_eq!(played, ["Alarm07.wav"]);
    }

    #[test]
    fn mkmacro_play_sound_catalog_uses_stock_descriptor_default_and_choices() {
        let kind = action_draft::Kind::PlaySound;
        assert_eq!(kind.name(), "Play Sound");
        assert_eq!(kind.category(), "Notifications");
        assert_eq!(kind.index(), 17);
        assert_eq!(
            action_draft::Kind::ALL
                .into_iter()
                .filter(|kind| kind.category() == "Notifications")
                .collect::<Vec<_>>(),
            [action_draft::Kind::Notify, kind],
        );
        for term in [
            "play sound",
            "notifications",
            "start sound playback and continue the macro",
            "audio",
            "sound",
            "alarm",
            "reminder",
        ] {
            assert!(kind.matches_query(term), "missing catalog match for {term}");
        }

        let default = MkAction::PlaySound(MkPlaySoundPayload::default());
        assert_eq!(kind.default_action(), default);
        let MkAction::PlaySound(payload) = &default else {
            panic!("expected the canonical Play Sound payload");
        };
        assert_eq!(payload.sound, "ReminderStart.wav");

        let choices = sound_choices().collect::<Vec<_>>();
        assert_eq!(
            choices,
            SOUND_NAMES
                .iter()
                .copied()
                .filter(|name| *name != "None")
                .collect::<Vec<_>>(),
        );
        assert!(!choices.contains(&"None"));
        assert!(sound_supported("ReminderStart.wav"));
        assert!(!sound_supported("None"));
        assert!(!sound_supported("Retired.wav"));
    }

    #[test]
    fn mkmacro_play_sound_action_draft_preserves_supported_and_unknown_choices() {
        for sound in SOUND_NAMES.iter().copied().chain(["Retired.wav"]) {
            let original = MkAction::PlaySound(MkPlaySoundPayload {
                sound: sound.to_owned(),
            });
            assert_eq!(
                action_draft::Kind::of(&original),
                Some(action_draft::Kind::PlaySound),
            );
            let draft = action_draft::Payload::from_action(original.clone()).unwrap();
            assert!(draft.values().is_empty());
            if sound_supported(sound) {
                assert_eq!(draft.compose([]), Ok(original));
            } else {
                assert!(draft.compose([]).is_err());
                let action_draft::Payload::PlaySound(payload) = draft else {
                    panic!("expected the Play Sound draft");
                };
                assert_eq!(payload.sound, sound, "loading must preserve the saved value");
            }
        }

        let draft = action_draft::Payload::from_action(
            action_draft::Kind::PlaySound.default_action(),
        )
        .unwrap();
        assert!(draft.compose(["unexpected"]).is_err());
    }

    #[test]
    fn mkmacro_play_sound_stale_choice_keeps_unknown_value_until_replaced() {
        let mut sound = "Retired.wav".to_owned();
        assert!(!sound_supported(&sound));
        assert!(!select_sound(&mut sound, "ReminderStart.wav", "Alarm.wav"));
        assert!(!select_sound(&mut sound, "Retired.wav", "None"));
        assert!(!select_sound(&mut sound, "Retired.wav", "Retired.wav"));
        assert_eq!(sound, "Retired.wav");

        assert!(select_sound(&mut sound, "Retired.wav", "Alarm.wav"));
        assert_eq!(sound, "Alarm.wav");
        assert!(sound_supported(&sound));
        assert!(!select_sound(&mut sound, "Retired.wav", "Alarm02.wav"));
        assert_eq!(sound, "Alarm.wav");
    }

    #[test]
    fn mkmacro_play_sound_action_apply_is_exact_and_cancel_keeps_original() {
        let original = MkAction::PlaySound(MkPlaySoundPayload {
            sound: "Retired.wav".into(),
        });
        let mut cancelled = action_draft::Payload::from_action(original.clone()).unwrap();
        let action_draft::Payload::PlaySound(payload) = &mut cancelled else {
            panic!("expected the Play Sound draft");
        };
        assert!(select_sound(&mut payload.sound, "Retired.wav", "Alarm07.wav"));
        drop(cancelled);
        let MkAction::PlaySound(saved) = &original else { panic!("expected saved Play Sound"); };
        assert_eq!(saved.sound, "Retired.wav", "Cancel must preserve the saved value");
        assert!(action_draft::Payload::from_action(original.clone()).unwrap().compose([]).is_err());

        let mut applied = action_draft::Payload::from_action(original.clone()).unwrap();
        let action_draft::Payload::PlaySound(payload) = &mut applied else {
            panic!("expected the Play Sound draft");
        };
        assert!(select_sound(&mut payload.sound, "Retired.wav", "Alarm07.wav"));
        let action = applied.compose([]).unwrap();
        assert!(action_edit_matches(&original, &action));
        assert_eq!(
            action,
            MkAction::PlaySound(MkPlaySoundPayload {
                sound: "Alarm07.wav".into(),
            }),
        );
    }
}
