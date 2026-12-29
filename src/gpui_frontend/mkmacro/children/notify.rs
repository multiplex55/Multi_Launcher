use super::*;
use action_draft::Payload;
use multi_launcher::mkmacro::{MkNotificationDuration as Duration, MkNotificationKind as Kind};
use multi_launcher::mkmacro::ResolvedNotification;

// The preview callback captures both text fields. Refresh it on description-only edits too.
pub(super) fn observe_description<T: 'static>(
    payload: &Payload,
    text: Option<&Entity<TextareaState>>,
    cx: &mut Context<T>,
) -> Option<Subscription> {
    if !matches!(payload, Payload::Notify(_)) { return None; }
    Some(cx.observe(text?, |_, _, cx| cx.notify()))
}

fn production_preview(notification: &ResolvedNotification) -> Result<(), String> {
    #[cfg(windows)]
    {
        use multi_launcher::mkmacro::{NotificationBackend, WindowsNotificationBackend};
        WindowsNotificationBackend::new().notify(notification).map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = notification;
        multi_launcher::mkmacro::initialize_desktop_notifications().map_err(|error| error.to_string())
    }
}

fn dispatch_preview<T>(
    current_editor: bool,
    rendered: &ResolvedNotification,
    live: ResolvedNotification,
    dispatch: impl FnOnce(ResolvedNotification) -> T,
) -> Option<T> {
    (current_editor && *rendered == live).then(|| dispatch(live))
}

fn finish_preview(active: &mut Option<Rc<()>>, request: &Rc<()>) -> bool {
    active.take_if(|current| Rc::ptr_eq(current, request)).is_some()
}

fn notification_snapshot(editor: &Editor, cx: &App) -> Option<ResolvedNotification> {
    let Payload::Notify(payload) = &editor.payload else { return None; };
    // Preview uses literal editor text, without Apply validation or macro interpolation.
    Some(ResolvedNotification {
        title: editor.fields.first()?.read(cx).value().to_string(),
        description: editor.text.as_ref()?.read(cx).value().to_string(),
        kind: payload.kind,
        duration: payload.duration,
        show_symbol: payload.show_symbol,
    })
}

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
        let preview_mount = mount.clone();
        let Some(rendered) = notification_snapshot(editor, cx) else {
            return Empty.into_any_element();
        };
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
            .child(Button::new("mkmacro-notify-preview")
                .label("Preview Notification").small().disabled(!enabled).tab_stop(enabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !enabled || pane.receipt != receipt
                        || !preview_mount.is_current() || !preview_mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx)
                        || !window.is_window_active() || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                    { return; }
                    let Some(editor) = &pane.editor else { return; };
                    let Some(live) = notification_snapshot(editor, cx) else { return; };
                    // The Windows backend initializes a multithreaded WinRT apartment.
                    let Some(task) = dispatch_preview(
                        editor.comment.entity_id() == draft, &rendered, live,
                        |notification| cx.background_executor().spawn(async move {
                            production_preview(&notification)
                        }),
                    ) else { return; };
                    let previous_error = editor.error.clone();
                    let request = Rc::new(());
                    pane.notification_preview = Some(request.clone());
                    let mount = preview_mount.clone();
                    let snapshot = rendered.clone();
                    cx.spawn(async move |pane, cx| {
                        let result = task.await;
                        let _ = pane.update(cx, |pane, cx| {
                            if !finish_preview(&mut pane.notification_preview, &request) {
                                return;
                            }
                            if pane.receipt == receipt && mount.is_current() && mount.matches(&pane.mount)
                                && pane.interactive(cx)
                                && let Some(editor) = pane.editor.as_mut()
                                && editor.comment.entity_id() == draft
                                && editor.error == previous_error
                                && notification_snapshot(editor, cx).as_ref() == Some(&snapshot)
                            {
                                editor.error = result.err();
                                cx.notify();
                            }
                        });
                    }).detach();
                })))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DURATIONS, KINDS, MkAction, Payload, action_draft, repeat_authoring, step_fields};
    use multi_launcher::mkmacro::MkNotifyPayload;

    #[::core::prelude::v1::test]
    fn mkmacro_notify_description_only_edit_refreshes_preview() {
        use super::*;

        struct Host {
            description: Entity<TextareaState>,
            _observer: Subscription,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let mut app = gpui_test::TestAppContext::single();
        let (host, visual) = app.add_window_view(|window, cx| {
            let payload = Payload::Notify(MkNotifyPayload::default());
            let description = cx.new(|cx| TextareaState::new(window, cx).default_value("before".to_owned()));
            Host {
                _observer: observe_description(&payload, Some(&description), cx).unwrap(),
                description,
            }
        });
        let rendered = Rc::new(std::cell::RefCell::new(ResolvedNotification {
            title: "Unchanged".into(), description: "before".into(),
            kind: Kind::Information, duration: Duration::Short, show_symbol: true,
        }));
        let snapshot = rendered.clone();
        let _subscription = visual.update(|_, app| {
            app.observe(&host, move |host, app| {
                snapshot.borrow_mut().description =
                    host.read(app).description.read(app).value().to_string();
            })
        });
        visual.update(|window, app| {
            let description = host.read(app).description.clone();
            description.update(app, |input, cx| input.set_value("after", window, cx));
        });
        let live = ResolvedNotification { description: "after".into(), ..rendered.borrow().clone() };
        assert_eq!(
            dispatch_preview(true, &rendered.borrow(), live, |preview| preview.description),
            Some("after".to_owned()),
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_notify_preview_only_latest_request_can_complete_once() {
        use std::rc::Rc;
        let previous = Rc::new(());
        let latest = Rc::new(());
        let mut active = Some(latest.clone());
        assert!(!super::finish_preview(&mut active, &previous));
        assert!(super::finish_preview(&mut active, &latest));
        assert!(!super::finish_preview(&mut active, &latest));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_notify_preview_preserves_literals_and_reports_only_live_dispatch() {
        let rendered = super::ResolvedNotification {
            title: "  ${name} ✓ ".into(),
            description: "line one\n  line two\n".into(),
            kind: super::Kind::Warning,
            duration: super::Duration::Long,
            show_symbol: false,
        };
        let mut calls = Vec::new();
        let mut fake = |notification| {
            calls.push(notification);
            Err::<(), _>("preview unavailable".to_owned())
        };
        let mut changed = rendered.clone();
        changed.show_symbol = true;
        assert_eq!(super::dispatch_preview(false, &rendered, rendered.clone(), &mut fake), None);
        assert_eq!(super::dispatch_preview(true, &rendered, changed, &mut fake), None);
        let result = super::dispatch_preview(true, &rendered, rendered.clone(), &mut fake);
        assert_eq!(result, Some(Err("preview unavailable".into())));
        assert_eq!(calls, [rendered]);
    }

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
