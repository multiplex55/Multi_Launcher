use super::*;
use action_draft::ErrorChoice;
use multi_launcher::mkmacro::{MkErrorPolicy, MkStepAccent};

pub(super) fn repeat_catalog_matches(query: &str, ending: bool) -> bool {
    let name = if ending { "end repeat" } else { "repeat" };
    let description = if ending {
        "end repeat block"
    } else {
        "repeat block"
    };
    [name, description, "logic", "loop"]
        .iter()
        .any(|text| text.contains(query))
}

pub(super) fn while_catalog_matches(query: &str, ending: bool) -> bool {
    let terms = if ending {
        ["end while", "end while loop", "logic", "loop"]
    } else {
        ["while", "conditional loop", "logic", "condition"]
    };
    terms.iter().any(|text| text.contains(query))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Accent(MkStepAccent),
    Error(ErrorChoice),
}

impl Choice {
    fn available(
        self,
        before: &action_draft::StepSettings,
        now: &action_draft::StepSettings,
    ) -> bool {
        match self {
            Self::Accent(_) => before.metadata.accent == now.metadata.accent,
            Self::Error(_) => before.on_error == now.on_error,
        }
    }

    fn apply(self, settings: &mut action_draft::StepSettings) {
        match self {
            Self::Accent(accent) => settings.metadata.accent = accent,
            Self::Error(policy) => settings.select_error_policy(policy),
        }
    }
}

const ACCENTS: &[(&str, Choice)] = &[
    ("Default", Choice::Accent(MkStepAccent::Default)),
    ("Red", Choice::Accent(MkStepAccent::Red)),
    ("Orange", Choice::Accent(MkStepAccent::Orange)),
    ("Yellow", Choice::Accent(MkStepAccent::Yellow)),
    ("Green", Choice::Accent(MkStepAccent::Green)),
    ("Blue", Choice::Accent(MkStepAccent::Blue)),
    ("Purple", Choice::Accent(MkStepAccent::Purple)),
    ("Gray", Choice::Accent(MkStepAccent::Gray)),
];

const ERROR_POLICIES: &[(&str, Choice)] = &[
    ("Stop", Choice::Error(ErrorChoice::Stop)),
    ("Continue", Choice::Error(ErrorChoice::Continue)),
    ("Retry", Choice::Error(ErrorChoice::Retry)),
];

impl Pane {
    pub(super) fn compact_repeat_form(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| matches!(editor.payload, action_draft::Payload::Repeat(_)))
    }

    pub(super) fn compact_repeat_accent(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        self.compact_repeat_choice(
            "mkmacro-repeat-accent",
            "Accent",
            Choice::Accent(editor.settings.metadata.accent),
            ACCENTS,
            cx,
        )
    }

    pub(super) fn compact_repeat_error_policy(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let policy = match editor.settings.on_error {
            MkErrorPolicy::Stop => ErrorChoice::Stop,
            MkErrorPolicy::Continue => ErrorChoice::Continue,
            MkErrorPolicy::Retry(_) => ErrorChoice::Retry,
        };
        self.compact_repeat_choice(
            "mkmacro-repeat-on-error",
            "On error",
            Choice::Error(policy),
            ERROR_POLICIES,
            cx,
        )
    }

    fn compact_repeat_choice(
        &self,
        id: &'static str,
        label: &'static str,
        current: Choice,
        choices: &'static [(&'static str, Choice)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let before = editor.settings.clone();
        self.editor_choice(id, label, current, choices, true, move |editor, choice| {
            if choice.available(&before, &editor.settings) {
                choice.apply(&mut editor.settings);
            }
        }, cx)
    }

    pub(super) fn editor_choice<T: Copy + Eq + 'static>(
        &self,
        id: &'static str,
        label: &'static str,
        current: T,
        choices: &'static [(&'static str, T)],
        show_label: bool,
        apply: impl Fn(&mut Editor, T) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let owner = cx.weak_entity();
        let menu_epoch = self.repeat_form_menu_epoch.clone();
        let selected = choices
            .iter()
            .find_map(|(label, value)| (*value == current).then_some(*label))
            .unwrap_or_default();
        div()
            .id((id, 0u64))
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new(id)
                    .small()
                    .h(px(28.))
                    .w(px(100.))
                    .when(!show_label, |button| button.w(px(130.)))
                    .px(px(6.))
                    .accessibility_label(label)
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(Label::new(selected).id("choice").text_size(px(13.)))
                            .child(Label::new("▼").id("caret").text_size(px(10.))),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        let opening = menu_epoch.get().wrapping_add(1);
                        menu_epoch.set(opening);
                        for &(label, choice) in choices {
                            let owner = owner.clone();
                            let mount = mount.clone();
                            let apply = apply.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(current == choice)
                                    .on_click(move |_, window, app| {
                                        let _ = owner.update(app, |pane, cx| {
                                            if pane.receipt != receipt
                                                || pane.repeat_form_menu_epoch.get() != opening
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
                                            {
                                                apply(editor, choice);
                                                cx.notify();
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .when(show_label, |row| row.child(Label::new(label).id("setting-label").text_size(px(13.))))
            .into_any_element()
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_catalog_repeat_end_matches_stock_search_without_an_authoring_kind() {
    assert!(repeat_catalog_matches("repeat", false));
    assert!(repeat_catalog_matches("repeat", true));
    assert!(repeat_catalog_matches("end repeat", true));
    assert!(!repeat_catalog_matches("end repeat", false));
    assert!(repeat_catalog_matches("loop", true));
    assert!(!repeat_catalog_matches("delay", true));
    assert!(action_draft::Kind::of(&MkAction::RepeatEnd).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_while_catalog_uses_empty_all_and_does_not_author_end_while() {
    assert!(while_catalog_matches("while", false));
    assert!(while_catalog_matches("loop", false));
    assert!(while_catalog_matches("end while", true));
    assert!(!while_catalog_matches("end while", false));
    let default = action_draft::Kind::While.default_action();
    assert!(matches!(default, MkAction::WhileStart {
        condition: multi_launcher::mkmacro::MkCondition::All { conditions },
    } if conditions.is_empty()));
    assert!(action_draft::Kind::of(&MkAction::WhileEnd).is_none());
}
