use super::*;
use action_draft::Payload;
use multi_launcher::mkmacro::{MkNotificationDuration as Duration, MkNotificationKind as Kind};

const KINDS: &[(&str, Kind)] = &[
    ("Information", Kind::Information),
    ("Success", Kind::Success),
    ("Warning", Kind::Warning),
    ("Error", Kind::Error),
];
const DURATIONS: &[(&str, Duration)] = &[("Short", Duration::Short), ("Long", Duration::Long)];

impl Pane {
    pub(super) fn notify_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let (Payload::Notify(payload), Some(description)) = (&editor.payload, &editor.text) else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let kind = payload.kind;
        let duration = payload.duration;
        let checked = payload.show_symbol;
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(checked)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.input)
            .when(checked, |square| square.bg(theme.accent).text_color(theme.accent_foreground))
            .items_center()
            .justify_center()
            .child(if checked { "✓" } else { "" });
        div()
            .id("mkmacro-notify-fields")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Notify").id("mkmacro-notify-heading").text_size(px(18.)))
            .child(Label::new("Title").id("mkmacro-notify-title-label"))
            .child(div().id("mkmacro-notify-title").w(px(280.)).max_w_full()
                .child(Input::new(&editor.fields[0]).aria_label("Title").disabled(!enabled)))
            .when(editor.notify_title_empty(cx), |form| {
                form.child(Label::new(action_draft::EMPTY_NOTIFY_TITLE)
                    .id("mkmacro-notify-title-error")
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error)))
            })
            .child(Label::new("Description").id("mkmacro-notify-description-label"))
            .child(div().id("mkmacro-notify-description").w(px(280.)).max_w_full()
                .child(Textarea::new(description).aria_label("Description").disabled(!enabled)))
            .child(self.editor_choice("mkmacro-notify-kind", "Kind", kind, KINDS, false,
                move |editor, choice| {
                    if let Payload::Notify(value) = &mut editor.payload && value.kind == kind {
                        value.kind = choice;
                    }
                }, cx))
            .child(self.editor_choice("mkmacro-notify-duration", "Duration", duration, DURATIONS, false,
                move |editor, choice| {
                    if let Payload::Notify(value) = &mut editor.payload && value.duration == duration {
                        value.duration = choice;
                    }
                }, cx))
            .child(Checkbox::new("mkmacro-notify-show-symbol")
                .checked(checked)
                .disabled(!enabled)
                .accessibility_label("Show symbol")
                .on_change(move |state, _, window, app| {
                    let _ = owner.update(app, |pane, cx| {
                        if pane.receipt == receipt && pane.mount.matches(&mount)
                            && pane.in_host(window) && pane.interactive(cx)
                            && let Some(editor) = pane.editor.as_mut()
                            && editor.comment.entity_id() == draft
                            && let Payload::Notify(value) = &mut editor.payload
                            && value.show_symbol == checked
                        {
                            value.show_symbol = state == CheckboxState::Checked;
                            cx.notify();
                        }
                    });
                })
                .child(div().flex().items_center().gap_1().child(indicator)
                    .child(Label::new("Show symbol").id("mkmacro-notify-symbol-label"))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DURATIONS, KINDS, MkAction, Payload, action_draft, repeat_authoring, step_fields};
    use multi_launcher::mkmacro::MkNotifyPayload;

    #[test]
    fn mkmacro_notify_catalog_defaults_search_and_roundtrip() {
        let kind = action_draft::Kind::Notify;
        assert_eq!(kind.name(), "Notify");
        assert_eq!(kind.category(), "Notifications");
        assert!(action_draft::Kind::ALL.contains(&kind));
        for term in ["notify", "notifications", "silent windows", "toast", "message", "alert"] {
            assert!(kind.matches_query(term));
        }
        assert!(!kind.matches_query("sound"));
        assert_eq!(kind.default_action(), MkAction::Notify(MkNotifyPayload::default()));
        for &(label, notification_kind) in KINDS {
            assert_eq!(label, notification_kind.label());
            for &(_, duration) in DURATIONS {
                for show_symbol in [true, false] {
                    let action = MkAction::Notify(MkNotifyPayload {
                        kind: notification_kind, duration, show_symbol, ..Default::default()
                    });
                    assert_eq!(action_draft::Kind::of(&action), Some(kind));
                    let draft = Payload::from_action(action.clone()).unwrap();
                    let Payload::Notify(value) = &draft else { panic!("expected Notify") };
                    let title = draft.values();
                    assert_eq!(title, ["Macro Notification"]);
                    assert_eq!(value.description, "Macro completed");
                    assert_eq!(draft.compose([title[0].as_str(), &value.description]), Ok(action));
                }
            }
        }
    }

    #[test]
    fn mkmacro_notify_draft_cancel_discards_edits_and_apply_authors_exact_fields() {
        use super::{Child, Receipt, utility_mount::MountOwner};

        let owner = MountOwner::default();
        let mount = owner.attach();
        let active = Child::Editor { editor: 1, step: Some(23) };
        let receipt = Receipt::Manager { macro_id: 7, origin: active };
        assert!(receipt.admits(Some(7), active, true, &mount));
        let original = action_draft::Kind::Notify.default_action();
        let edit = || {
            let mut draft = Payload::from_action(original.clone()).unwrap();
            let Payload::Notify(value) = &mut draft else { panic!("expected Notify") };
            value.kind = super::Kind::Warning;
            value.duration = super::Duration::Long;
            value.show_symbol = false;
            draft
        };
        let cancelled = edit();
        assert!(cancelled.compose([" \t ", "description"]).is_err());
        assert!(cancelled.compose(["missing description field"]).is_err());
        drop(cancelled);
        assert!(!receipt.admits(Some(7), active.after_dismissal(false), true, &mount));
        assert!(!receipt.admits(Some(7), active.after_dismissal(true), true, &mount));
        let next = Child::Editor { editor: 2, step: Some(23) };
        assert!(!receipt.admits(Some(7), next, true, &mount));
        let reopened = Payload::from_action(original.clone()).unwrap();
        assert_eq!(reopened.compose(["Macro Notification", "Macro completed"]), Ok(original.clone()));

        let title = "  ${name} ✓ ";
        let description = "line one\n  line two\n";
        let action = edit().compose([title, description]).unwrap();
        let current = Receipt::Manager { macro_id: 7, origin: next };
        assert!(current.admits(Some(7), next, true, &mount));
        assert!(super::action_edit_matches(&original, &action));
        let step = repeat_authoring::authored_step(
            action, step_fields::Common::parse("2", "35").unwrap(), Default::default(),
        );
        assert_eq!((step.repeat, step.delay_after_ms), (2, 35));
        assert_eq!(step.action, MkAction::Notify(MkNotifyPayload {
            title: title.into(), description: description.into(),
            kind: super::Kind::Warning, duration: super::Duration::Long, show_symbol: false,
        }));
        assert!(edit().compose([title, ""]).is_ok());
    }
}
