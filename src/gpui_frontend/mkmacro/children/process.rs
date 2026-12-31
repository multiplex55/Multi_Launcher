use super::*;
use action_draft::Payload;
use super::direct_open::Browse;

fn select_wait(wait: &mut bool, expected: bool, selected: bool) -> bool {
    if *wait != expected || *wait == selected {
        return false;
    }
    *wait = selected;
    true
}

impl Pane {
    pub(super) fn process_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let Payload::Process { payload, .. } = &editor.payload else {
            return Empty.into_any_element();
        };
        let Some(fields) = editor.fields.get(..action_draft::PROCESS_FIELD_COUNT)
            .filter(|_| editor.payload_field_count == action_draft::PROCESS_FIELD_COUNT)
        else {
            return Label::new("Run Program fields are unavailable. Reopen the action.").into_any_element();
        };
        let enabled = self.interactive(cx);
        let wait = payload.wait;
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(wait)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.input)
            .when(wait, |square| square.bg(theme.accent).text_color(theme.accent_foreground))
            .items_center()
            .justify_center()
            .child(if wait { "✓" } else { "" });
        let field = |index: usize, label: &'static str| {
            div()
                .id(("mkmacro-process-field", index as u64))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new(label).id(("mkmacro-process-field-label", index as u64)))
                .child(
                    div().w(px(420.)).max_w_full().child(
                        Input::new(&fields[index])
                            .aria_label(label)
                            .disabled(!enabled),
                    ),
                )
                .when(index == action_draft::PROCESS_WORKING_DIRECTORY_FIELD, |row| {
                    row.child(self.browse_button(Browse::WorkingDirectory, editor, cx))
                })
                .into_any_element()
        };
        let program = div()
            .id(("mkmacro-process-field", 0u64))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .w_full()
            .child(Label::new("Program").id(("mkmacro-process-field-label", 0u64)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .max_w(px(420.))
                    .child(
                        Input::new(&fields[0])
                            .aria_label("Program")
                            .disabled(!enabled),
                    ),
            )
            .child(self.browse_button(Browse::Program, editor, cx))
            .child(
                Button::new("mkmacro-choose-launcher-program")
                    .label("Choose From Launcher…")
                    .disabled(!enabled || self.review.is_some())
                    .on_click(cx.listener(|pane, _, window, cx| {
                        pane.open_launcher_program_picker(window, cx);
                    })),
            );

        div()
            .id("mkmacro-run-program-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .p_2()
            .child(
                Label::new("Run Program")
                    .id("mkmacro-run-program-heading")
                    .text_size(px(18.)),
            )
            .child(program)
            .child(field(action_draft::PROCESS_ARGUMENTS_FIELD, "Arguments"))
            .child(field(
                action_draft::PROCESS_WORKING_DIRECTORY_FIELD,
                "Working directory",
            ))
            .child(
                Checkbox::new("mkmacro-run-program-wait")
                    .checked(wait)
                    .disabled(!enabled)
                    .accessibility_label("Wait for completion")
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |pane, cx| {
                            if pane.receipt != receipt
                                || !mount.is_current()
                                || !mount.matches(&pane.mount)
                                || !pane.in_host(window)
                                || !pane.interactive(cx)
                            {
                                return;
                            }
                            if let Some(editor) = pane.editor.as_mut()
                                && editor.comment.entity_id() == draft
                                && let Payload::Process { payload, .. } = &mut editor.payload
                                && select_wait(
                                    &mut payload.wait,
                                    wait,
                                    state == CheckboxState::Checked,
                                )
                            {
                                editor.error = None;
                                cx.notify();
                            }
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(indicator)
                            .child(
                                Label::new("Wait for completion")
                                    .id("mkmacro-run-program-wait-label"),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn convert_process_draft_to_launcher_query(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let converted = self.editor.as_mut().is_some_and(|editor| {
            editor.convert_process_to_launcher_query(query, window, cx)
        });
        if converted {
            self._process_arguments_observer = None;
            self._launcher_query_observer = None;
            self.observe_launcher_query(window, cx);
        }
        converted
    }
}

#[cfg(test)]
mod tests {
    use super::{
        action_draft, action_edit_matches, repeat_authoring, select_wait, step_fields,
        utility_mount::MountOwner,
    };
    use multi_launcher::mkmacro::{MkAction, MkProcessPayload};

    #[test]
    fn mkmacro_run_program_catalog_uses_stock_defaults_and_canonical_payload() {
        let kind = action_draft::Kind::Process;
        assert_eq!(kind.name(), "Run Program");
        assert_eq!(kind.category(), "Programs & Launcher");
        assert_eq!(kind.index(), 24);
        assert!(action_draft::Kind::ALL.contains(&kind));
        assert_eq!(
            action_draft::Kind::ALL
                .into_iter()
                .filter(|candidate| candidate.category() == "Programs & Launcher")
                .collect::<Vec<_>>(),
            [kind, action_draft::Kind::LauncherCommand, action_draft::Kind::OpenFolder, action_draft::Kind::OpenUrl],
        );
        for term in ["run program", "programs", "start a program", "run", "launch"] {
            assert!(kind.matches_query(term), "missing catalog match for {term}");
        }

        let expected = MkAction::Process(MkProcessPayload {
            program: "program".into(),
            arguments: Vec::new(),
            working_directory: None,
            wait: false,
        });
        assert_eq!(kind.default_action(), expected);
        assert_eq!(action_draft::Kind::of(&expected), Some(kind));

        let draft = action_draft::Payload::from_action(expected.clone()).unwrap();
        assert_eq!(draft.values(), ["program", "", ""]);
        assert_eq!(draft.compose(["program", "", ""]), Ok(expected));
    }

    #[test]
    fn mkmacro_run_program_draft_cancel_and_composition_keep_canonical_step_data() {
        use super::{Child, Receipt};

        let owner = MountOwner::default();
        let mount = owner.attach();
        let active = Child::Editor {
            editor: 1,
            step: Some(23),
        };
        let receipt = Receipt::Manager {
            macro_id: 7,
            origin: active,
        };
        assert!(receipt.admits(Some(7), active, true, &mount));

        let original = MkAction::Process(MkProcessPayload {
            program: r"C:\Legacy\tool.exe".into(),
            arguments: vec!["two words".into(), "--quiet".into()],
            working_directory: Some(r"C:\Legacy".into()),
            wait: false,
        });
        let mut cancelled = action_draft::Payload::from_action(original.clone()).unwrap();
        let action_draft::Payload::Process { payload, .. } = &mut cancelled else {
            panic!("expected the Run Program draft");
        };
        payload.wait = true;
        drop(cancelled);
        assert_eq!(
            action_draft::Payload::from_action(original.clone())
                .unwrap()
                .compose([
                    r"C:\Legacy\tool.exe",
                    "'two words' --quiet",
                    r"C:\Legacy",
                ]),
            Ok(original.clone()),
        );
        assert!(!action_edit_matches(
            &original,
            &action_draft::Kind::LauncherCommand.default_action(),
        ));
        assert!(!receipt.admits(Some(7), active.after_dismissal(false), true, &mount));

        let next = Child::Editor {
            editor: 2,
            step: Some(23),
        };
        let current = Receipt::Manager {
            macro_id: 7,
            origin: next,
        };
        assert!(!receipt.admits(Some(7), next, true, &mount));
        assert!(current.admits(Some(7), next, true, &mount));

        let mut draft = action_draft::Payload::from_action(original.clone()).unwrap();
        let action_draft::Payload::Process { payload, .. } = &mut draft else {
            panic!("expected the Run Program draft");
        };
        payload.wait = true;
        assert!(draft.mark_process_arguments_edited());
        let arguments = r#"--profile "two words" --quiet"#;
        let action = draft
            .compose([
                r"C:\Tools\editor.exe",
                arguments,
                r"C:\Working",
            ])
            .unwrap();
        assert!(action_edit_matches(&original, &action));
        assert_eq!(
            action,
            MkAction::Process(MkProcessPayload {
                program: r"C:\Tools\editor.exe".into(),
                arguments: vec!["--profile".into(), "two words".into(), "--quiet".into()],
                working_directory: Some(r"C:\Working".into()),
                wait: true,
            }),
        );

        let mut settings = action_draft::StepSettings::default();
        settings.metadata.label = "launch editor".into();
        let step = repeat_authoring::authored_step(
            action,
            step_fields::Common::parse("2", "35").unwrap(),
            settings,
        );
        assert_eq!(step.action, MkAction::Process(MkProcessPayload {
            program: r"C:\Tools\editor.exe".into(),
            arguments: vec!["--profile".into(), "two words".into(), "--quiet".into()],
            working_directory: Some(r"C:\Working".into()),
            wait: true,
        }));
        assert_eq!((step.repeat, step.delay_after_ms), (2, 35));
        assert_eq!(step.metadata.label, "launch editor");
    }

    #[test]
    fn mkmacro_run_program_arguments_and_working_directory_follow_stock_editing_rules() {
        let mut default = action_draft::Payload::from_action(
            action_draft::Kind::Process.default_action(),
        )
        .unwrap();
        assert!(default.mark_process_arguments_edited());
        assert_eq!(
            default
                .compose(["program", "--label \"unfinished", " \t "])
                .unwrap(),
            MkAction::Process(MkProcessPayload {
                program: "program".into(),
                arguments: vec!["--label \"unfinished".into()],
                working_directory: None,
                wait: false,
            }),
        );
        assert!(default.compose(["program", "args"]).is_err());

        let original = MkAction::Process(MkProcessPayload {
            program: "program".into(),
            arguments: vec!["first".into(), "one two".into()],
            working_directory: Some(r"C:\Existing".into()),
            wait: false,
        });
        let reopened = action_draft::Payload::from_action(original.clone()).unwrap();
        assert_eq!(
            reopened.values(),
            ["program", "first 'one two'", r"C:\Existing"],
            "the editable field quotes arguments that contain spaces",
        );
        assert_eq!(
            reopened.compose(["program", "first 'one two'", r"C:\Existing"]),
            Ok(original.clone()),
            "an unchanged stock argument field must preserve canonical argument boundaries",
        );
        assert_eq!(
            reopened
                .compose(["program", "first 'one two'", " \t "])
                .unwrap(),
            MkAction::Process(MkProcessPayload {
                program: "program".into(),
                arguments: vec!["first".into(), "one two".into()],
                working_directory: None,
                wait: false,
            }),
        );
    }

    #[test]
    fn mkmacro_run_program_argument_edits_parse_same_display_and_clear_empty_arguments() {
        let original = MkAction::Process(MkProcessPayload {
            program: "program".into(),
            arguments: vec![String::new()],
            working_directory: None,
            wait: false,
        });
        let mut draft = action_draft::Payload::from_action(original.clone()).unwrap();
        let values = draft.values();
        assert_eq!(values[action_draft::PROCESS_ARGUMENTS_FIELD], "''");
        assert_eq!(
            draft.compose(["program", "''", ""]),
            Ok(original),
            "untouched arguments retain their canonical vector",
        );

        assert!(draft.mark_process_arguments_edited());
        assert!(!draft.mark_process_arguments_edited());
        assert_eq!(draft.compose(["program", "''", ""]).unwrap(), MkAction::Process(MkProcessPayload {
            program: "program".into(),
            arguments: vec![String::new()],
            working_directory: None,
            wait: false,
        }));
        assert_eq!(
            draft.compose(["program", "", ""]),
            Ok(MkAction::Process(MkProcessPayload {
                program: "program".into(),
                arguments: Vec::new(),
                working_directory: None,
                wait: false,
            })),
            "clearing the field removes the empty argument",
        );
    }

    #[test]
    fn mkmacro_run_program_edit_preserves_quoted_argument_boundaries() {
        let arguments = vec![
            "two words".to_owned(),
            String::new(),
            r"C:\Program Files\tool.exe".to_owned(),
            r#"a"b'c"#.to_owned(),
            r"C:\plain\path".to_owned(),
            "legacy\0argument's value".to_owned(),
        ];
        let display = action_draft::editable_arguments(&arguments);
        assert_eq!(shlex::split(&display), Some(arguments.clone()));
        let original = MkAction::Process(MkProcessPayload {
            program: "program".into(),
            arguments: arguments.clone(),
            working_directory: None,
            wait: false,
        });
        let mut draft = action_draft::Payload::from_action(original).unwrap();
        assert_eq!(draft.values()[action_draft::PROCESS_ARGUMENTS_FIELD], display);
        assert!(draft.mark_process_arguments_edited());
        let mut edited = display;
        edited.push_str(" 9");
        let mut expected = arguments;
        expected.push("9".into());
        assert_eq!(
            draft.compose(["program", &edited, ""]),
            Ok(MkAction::Process(MkProcessPayload {
                program: "program".into(),
                arguments: expected,
                working_directory: None,
                wait: false,
            })),
        );
    }

    #[test]
    fn mkmacro_run_program_wait_checkbox_rejects_stale_changes() {
        let mut wait = false;
        assert!(!select_wait(&mut wait, true, true));
        assert!(select_wait(&mut wait, false, true));
        assert!(wait);
        assert!(!select_wait(&mut wait, false, false));
    }
}
