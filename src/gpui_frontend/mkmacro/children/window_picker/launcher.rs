//! Saved Launcher actions for the Action Editor's checked Program/query picker.
use super::*;
use multi_launcher::actions::Action as SavedAction;
use multi_launcher::gui::mkmacro_dialog::launcher_action_picker::{
    LauncherQuerySuggestion, apply_program_action, is_direct_program, launcher_query_suggestion,
    matching_action_indices,
};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const STALE: &str = "Launcher actions changed. Reopen Choose Launcher Command.";
const STALE_PROGRAM: &str = "Launcher actions changed. Reopen Choose Launcher Action.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Process,
    LauncherCommand,
}

#[derive(Clone)]
pub(super) struct Source {
    actions: Arc<[SavedAction]>,
    revision: u64,
    epoch: Arc<AtomicU64>,
    pub(super) purpose: Purpose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProcessChoice {
    Program,
    ConvertToLauncherQuery,
    Unsupported,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Delivery {
    Process([String; action_draft::PROCESS_FIELD_COUNT]),
    LauncherQuery(String),
    Convert(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeliveryError {
    Retired,
    Stale,
    WrongDraft,
    ConversionRequired,
    Unsupported,
}

impl DeliveryError {
    pub(super) fn message(self, purpose: Purpose) -> &'static str {
        match self {
            Self::Retired => "The Launcher action picker request is no longer current.",
            Self::Stale => match purpose {
                Purpose::Process => STALE_PROGRAM,
                Purpose::LauncherCommand => STALE,
            },
            Self::WrongDraft => {
                "The action draft changed. Reopen Choose Launcher Action."
            }
            Self::ConversionRequired => {
                "Choose Use Launcher Query instead or keep Run Program."
            }
            Self::Unsupported => {
                "Choose a saved Program or a safe Launcher query to convert."
            }
        }
    }
}

impl Source {
    fn current(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision
    }

    fn stale_message(&self) -> &'static str {
        match self.purpose {
            Purpose::Process => STALE_PROGRAM,
            Purpose::LauncherCommand => STALE,
        }
    }

    fn query(&self, index: usize) -> Option<String> {
        if !self.current() {
            return None;
        }
        let suggestion = launcher_query_suggestion(self.actions.get(index)?)?;
        Some(match suggestion {
            LauncherQuerySuggestion::Query(text) | LauncherQuerySuggestion::Application(text) => {
                text
            }
        })
    }

    fn process_choice(&self, index: usize) -> Option<ProcessChoice> {
        if self.purpose != Purpose::Process || !self.current() {
            return None;
        }
        let action = self.actions.get(index)?;
        Some(if is_direct_program(&action.action) {
            ProcessChoice::Program
        } else if self.query(index).is_some() {
            ProcessChoice::ConvertToLauncherQuery
        } else {
            ProcessChoice::Unsupported
        })
    }

    // Selection changes only this checked local draft. The shared resolver and
    // execution owners remain outside the picker.
    pub(super) fn deliver(
        &self,
        index: usize,
        convert: bool,
        working_directory: Option<&str>,
        payload: &mut action_draft::Payload,
    ) -> Result<Delivery, DeliveryError> {
        if !self.current() {
            return Err(DeliveryError::Stale);
        }
        let action = self.actions.get(index).ok_or(DeliveryError::Unsupported)?;
        match self.purpose {
            Purpose::LauncherCommand => {
                if !matches!(payload, action_draft::Payload::LauncherCommand(_)) {
                    return Err(DeliveryError::WrongDraft);
                }
                let query = self.query(index).ok_or(DeliveryError::Unsupported)?;
                payload.mark_launcher_query_edited();
                Ok(Delivery::LauncherQuery(query))
            }
            Purpose::Process => {
                let action_draft::Payload::Process {
                    payload: process,
                    arguments_edited,
                } = payload
                else {
                    return Err(DeliveryError::WrongDraft);
                };
                match (self.process_choice(index), convert) {
                    (Some(ProcessChoice::Program), false) => {
                        let Some(working_directory) = working_directory else {
                            return Err(DeliveryError::WrongDraft);
                        };
                        process.working_directory = (!working_directory.trim().is_empty())
                            .then(|| working_directory.to_owned());
                        apply_program_action(process, action);
                        // The selected saved action supplies the canonical argument
                        // vector; keep it intact until the user edits this field.
                        *arguments_edited = false;
                        Ok(Delivery::Process([
                            process.program.clone(),
                            action_draft::editable_arguments(&process.arguments),
                            process.working_directory.clone().unwrap_or_default(),
                        ]))
                    }
                    (Some(ProcessChoice::ConvertToLauncherQuery), false) => {
                        Err(DeliveryError::ConversionRequired)
                    }
                    (Some(ProcessChoice::ConvertToLauncherQuery), true) => {
                        self.query(index)
                            .map(Delivery::Convert)
                            .ok_or(DeliveryError::Unsupported)
                    }
                    (Some(ProcessChoice::Program), true) | (Some(ProcessChoice::Unsupported), _) => {
                        Err(DeliveryError::Unsupported)
                    }
                    (None, _) => Err(DeliveryError::Stale),
                }
            }
        }
    }

    fn visible(&self, search: &str) -> Vec<usize> {
        if !self.current() {
            return Vec::new();
        }
        let matching = matching_action_indices(&self.actions, search);
        match self.purpose {
            Purpose::Process => matching,
            Purpose::LauncherCommand => matching
                .into_iter()
                .filter(|&index| self.query(index).is_some())
                .collect(),
        }
    }
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro::children) fn open_launcher_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_launcher_action_picker(Purpose::LauncherCommand, window, cx);
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn open_launcher_program_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_launcher_action_picker(Purpose::Process, window, cx);
    }

    fn open_launcher_action_picker(
        &mut self,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some() || self.composing_editor_input(cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else { return };
        let catalog = &root.read(cx).search_catalog;
        let source = Source {
            actions: catalog.canonical_saved.clone(),
            revision: catalog.canonical_revision,
            epoch: catalog.canonical_epoch.clone(),
            purpose,
        };
        self.open_window_picker(Slot::Launcher(source), window, cx);
    }
}

impl Editor {
    pub(super) fn deliver_launcher_action(
        &mut self,
        receipt: &EditorDraftReceipt,
        source: &Source,
        index: usize,
        convert: bool,
        window: &mut Window,
        app: &mut App,
    ) -> Result<Delivery, DeliveryError> {
        let field_count = match source.purpose {
            Purpose::Process => action_draft::PROCESS_FIELD_COUNT,
            Purpose::LauncherCommand => 1,
        };
        let correct_payload = match source.purpose {
            Purpose::Process => matches!(&self.payload, action_draft::Payload::Process { .. }),
            Purpose::LauncherCommand => {
                matches!(&self.payload, action_draft::Payload::LauncherCommand(_))
            }
        };
        if self.payload_field_count != field_count
            || !correct_payload
            || self.fields.len() < field_count
        {
            return Err(DeliveryError::WrongDraft);
        }
        let fields = self.fields[..field_count].to_vec();
        if !receipt.matches(self, &fields, app) {
            return Err(DeliveryError::Retired);
        }
        let working_directory = fields
            .get(action_draft::PROCESS_WORKING_DIRECTORY_FIELD)
            .map(|field| field.read(app).value());
        let delivery = source.deliver(
            index,
            convert,
            working_directory.as_deref(),
            &mut self.payload,
        )?;
        match &delivery {
            Delivery::Process(values) => {
                for (field, value) in fields.iter().zip(values) {
                    field.update(app, |input, cx| {
                        input.set_value(value.clone(), window, cx)
                    });
                }
                self.error = None;
            }
            Delivery::LauncherQuery(query) => {
                if let Some(field) = fields.first() {
                    field.update(app, |input, cx| {
                        input.set_value(query.clone(), window, cx)
                    });
                }
                self.error = None;
            }
            Delivery::Convert(_) => {}
        }
        Ok(delivery)
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn convert_process_to_launcher_query(
        &mut self,
        query: String,
        window: &mut Window,
        app: &mut App,
    ) -> bool {
        if self.payload_field_count != action_draft::PROCESS_FIELD_COUNT
            || self.fields.len() < action_draft::PROCESS_FIELD_COUNT
            || !matches!(&self.payload, action_draft::Payload::Process { .. })
        {
            return false;
        }
        let field_value = query.clone();
        let query_field = app.new(|cx| {
            InputState::new(window, cx).default_value(field_value)
        });
        if !self.payload.convert_process_to_launcher_query(query) {
            return false;
        }
        let mut remaining = self.fields.split_off(action_draft::PROCESS_FIELD_COUNT);
        remaining.insert(0, query_field);
        self.fields = remaining;
        self.payload_field_count = 1;
        self.error = None;
        true
    }
}

fn next_position(visible: &[usize], selected: Option<usize>, down: bool) -> Option<usize> {
    let last = visible.len().checked_sub(1)?;
    let position = selected.and_then(|index| visible.iter().position(|&row| row == index));
    Some(if down {
        position.map_or(0, |pos| (pos + 1).min(last))
    } else {
        position.map_or(last, |pos| pos.saturating_sub(1))
    })
}

fn selection_feedback(purpose: Purpose, choice: Option<ProcessChoice>) -> Option<&'static str> {
    (purpose == Purpose::Process && choice == Some(ProcessChoice::Unsupported))
        .then(|| DeliveryError::Unsupported.message(purpose))
}

impl Picker {
    fn select_launcher(&mut self, index: usize, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.input[0].read(cx).has_active_composition() {
            return;
        }
        let choice = {
            let Slot::Launcher(source) = &self.destination.slot else { return };
            if !source
                .visible(&self.input[0].read(cx).value())
                .contains(&index)
            {
                return;
            }
            (source.purpose, source.process_choice(index))
        };
        if self.selected != Some(index) {
            self.conversion_confirmation = None;
        }
        self.selected = Some(index);
        self.error = selection_feedback(choice.0, choice.1).map(|message| message.to_owned());
        if accept {
            match choice {
                (Purpose::LauncherCommand, _) => {
                    self.finish(
                        Some(Selection::LauncherAction {
                            index,
                            convert: false,
                        }),
                        window,
                        cx,
                    );
                }
                (Purpose::Process, Some(ProcessChoice::Program)) => {
                    self.finish(
                        Some(Selection::LauncherAction {
                            index,
                            convert: false,
                        }),
                        window,
                        cx,
                    );
                }
                (Purpose::Process, Some(ProcessChoice::ConvertToLauncherQuery)) => {
                    self.conversion_confirmation = Some(index);
                }
                (Purpose::Process, _) => {
                    self.error = Some(DeliveryError::Unsupported.message(Purpose::Process).into());
                }
            }
        } else {
            self.input[0].focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn launcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Slot::Launcher(source) = &self.destination.slot else { return false };
        let key = event.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "enter")
            || event.keystroke.modifiers != Modifiers::default()
            || !self.input[0].focus_handle(cx).is_focused(window)
            || self.input[0].read(cx).has_active_composition()
            || !self.current(window, cx)
        {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        if key == "enter" {
            if let Some(index) = self.selected && !event.is_held {
                self.select_launcher(index, true, window, cx);
            }
        } else {
            let visible = source.visible(&self.input[0].read(cx).value());
            if let Some(pos) = next_position(&visible, self.selected, key == "down") {
                let index = visible[pos];
                if self.selected != Some(index) {
                    self.conversion_confirmation = None;
                }
                self.selected = Some(index);
                self.scroll.scroll_to_item(pos);
                cx.notify();
            }
        }
        true
    }

    pub(super) fn launcher_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let Slot::Launcher(source) = &self.destination.slot else { return Empty.into_any_element() };
        let search = self.input[0].read(cx).value();
        let visible = source.visible(&search);
        let selected = self.selected.filter(|index| visible.contains(index));
        let (search_label, use_label) = match source.purpose {
            Purpose::Process => (
                "Search saved programs and actions",
                "Use Selected Program",
            ),
            Purpose::LauncherCommand => (
                "Search command/query suggestions",
                "Use Query Suggestion",
            ),
        };
        let mut rows = div()
            .id("mkmacro-launcher-suggestions")
            .flex_1().min_h(px(0.)).flex().flex_col()
            .overflow_y_scroll().track_scroll(&self.scroll);
        if visible.is_empty() {
            let message = if !source.current() {
                source.stale_message()
            } else {
                match source.purpose {
                    Purpose::Process if source.visible("").is_empty() => {
                        "No saved programs or Launcher actions are available."
                    }
                    Purpose::Process => "No saved programs or Launcher actions match this search.",
                    Purpose::LauncherCommand if source.visible("").is_empty() => {
                        "No safe Launcher command/query suggestions are available."
                    }
                    Purpose::LauncherCommand => {
                        "No Launcher command/query suggestions match this search."
                    }
                }
            };
            rows = rows.child(Label::new(message).whitespace_normal());
        }
        for index in visible {
            let mount = self.window_mount.clone();
            let action = &source.actions[index];
            let detail = match source.purpose {
                Purpose::Process => format!(
                    "Program/action: {}{}",
                    action.action,
                    action
                        .args
                        .as_ref()
                        .map(|args| format!("  {args}"))
                        .unwrap_or_default()
                ),
                Purpose::LauncherCommand => {
                    let Some(query) = source.query(index) else { continue };
                    format!("Query suggestion: {query}")
                }
            };
            rows = rows.child(
                Button::new(("mkmacro-launcher-suggestion", index as u64))
                    .accessibility_label(format!("{}, {}, {detail}", action.label, action.desc))
                    .ghost().w_full().h(px(72.)).flex_shrink_0().justify_start()
                    .selected(selected == Some(index))
                    .child(div().flex().flex_col().min_w(px(0.)).overflow_hidden()
                        .child(action.label.clone()).child(action.desc.clone()).child(detail))
                    .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                        if mount.is_current() && mount.matches(&view.window_mount) {
                            view.select_launcher(index, event.click_count() == 2, window, cx);
                        }
                    })),
            );
        }
        let mount = self.window_mount.clone();
        let use_id = match source.purpose {
            Purpose::Process => "use-selected-program",
            Purpose::LauncherCommand => "use-query",
        };
        let can_use = selected.is_some_and(|index| match source.purpose {
            Purpose::Process => source
                .process_choice(index)
                .is_some_and(|choice| choice != ProcessChoice::Unsupported),
            Purpose::LauncherCommand => source.query(index).is_some(),
        });
        let confirmation = self.conversion_confirmation.filter(|index| {
            source.purpose == Purpose::Process
                && selected == Some(*index)
                && source.process_choice(*index)
                    == Some(ProcessChoice::ConvertToLauncherQuery)
        });
        let confirmation_panel = if let Some(index) = confirmation {
            div()
                .id("mkmacro-launcher-conversion-confirmation")
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_1()
                .child(Label::new(
                    "This choice can be stored as a safe Launcher query instead of a program.",
                ).whitespace_normal())
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(self.button(
                            "use-launcher-query-instead",
                            "Use Launcher Query instead",
                            true,
                            cx,
                            move |view, window, cx| {
                                if view.selected == Some(index)
                                    && view.conversion_confirmation == Some(index)
                                {
                                    view.finish(
                                        Some(Selection::LauncherAction {
                                            index,
                                            convert: true,
                                        }),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        ))
                        .child(self.button(
                            "keep-run-program",
                            "Keep Run Program",
                            true,
                            cx,
                            move |view, _, cx| {
                                if view.selected == Some(index)
                                    && view.conversion_confirmation == Some(index)
                                {
                                    view.conversion_confirmation = None;
                                    view.error = None;
                                    cx.notify();
                                }
                            },
                        )),
                )
                .into_any_element()
        } else {
            Empty.into_any_element()
        };
        div().flex().flex_col().flex_1().min_h(px(0.)).gap_1()
            .child(
                Input::new(&self.input[0])
                    .aria_label(search_label)
                    .w_full(),
            )
            .child(rows)
            .child(confirmation_panel)
            .child(self.footer(cx)
                .child(self.button(use_id, use_label, can_use, cx,
                    move |view, window, cx| {
                        if let Some(index) = selected && view.selected == Some(index)
                            && mount.is_current() && mount.matches(&view.window_mount)
                        {
                            view.select_launcher(index, true, window, cx);
                        }
                    }))
                .child(self.button("cancel", "Cancel", true, cx, |view, window, cx| {
                    view.finish(None, window, cx);
                })))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EditorHarness {
        program: Editor,
        replacement: Editor,
        conversion: Editor,
        query: Editor,
        query_replacement: Editor,
    }

    impl gpui::Render for EditorHarness {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
        }
    }

    fn process_editor(
        window: &mut Window,
        app: &mut App,
        payload: multi_launcher::mkmacro::MkProcessPayload,
        label: &str,
        repeat: &str,
        delay: &str,
    ) -> Editor {
        let payload = action_draft::Payload::from_action(
            multi_launcher::mkmacro::MkAction::Process(payload),
        )
        .unwrap();
        editor_for_test(window, app, payload, label, repeat, delay)
    }

    fn editor_for_test(
        window: &mut Window,
        app: &mut App,
        payload: action_draft::Payload,
        label: &str,
        repeat: &str,
        delay: &str,
    ) -> Editor {
        let payload_values = payload.values();
        let payload_field_count = payload_values.len();
        let mut settings = action_draft::StepSettings::default();
        settings.metadata.label = label.into();
        let fields = payload_values
            .into_iter()
            .chain([label.into(), repeat.into(), delay.into()])
            .map(|value| {
                app.new(|cx| InputState::new(window, cx).default_value(value))
            })
            .collect();
        let comment = app.new(|cx| TextareaState::new(window, cx));
        Editor {
            related: Default::default(),
            binding_context: None,
            catalog_source: None,
            payload,
            payload_field_count,
            block_intent: None,
            condition: None,
            fields,
            text: None,
            clipboard_literal_initial: None,
            visual_title_edit: None,
            visual_regions: None,
            comment,
            settings,
            error: None,
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_filters_resolved_targets_and_rechecks_saved_revision() {
        let row = |target: &str| SavedAction {
            label: "Example".into(),
            desc: "Same description".into(),
            action: target.into(),
            args: Some(r#"{"query":"daily"}"#.into()),
        };
        let source = Source {
            actions: vec![row("system:shutdown"), row("query:note open"), row("example.exe")].into(),
            revision: 7,
            epoch: Arc::new(AtomicU64::new(7)),
            purpose: Purpose::LauncherCommand,
        };
        assert_eq!(source.visible("DAILY"), [1, 2]);
        assert_eq!(source.visible(".exe"), [2]);
        assert_eq!(source.query(0), None);
        assert_eq!(source.query(1).as_deref(), Some("note open daily"));
        assert_eq!(source.query(2).as_deref(), Some("Example"));
        source.epoch.store(8, Ordering::Release);
        assert_eq!(source.query(1), None);
        assert!(source.visible("").is_empty());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_query_delivery_rechecks_source_and_query_draft() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::MkLauncherCommandPayload;

        let row = |target: &str| SavedAction {
            label: "Example".into(),
            desc: String::new(),
            action: target.into(),
            args: None,
        };
        let source = Source {
            actions: vec![row("query:"), row("query:  "), row("query:a\nb"), row("query:\0"),
                row("system:shutdown")].into(),
            revision: 1,
            epoch: Arc::new(AtomicU64::new(1)),
            purpose: Purpose::LauncherCommand,
        };
        assert_eq!(source.visible(""), [0, 1, 2, 3]);
        for (index, text) in ["", "  ", "a\nb", "\0"].into_iter().enumerate() {
            assert_eq!(source.query(index).as_deref(), Some(text));
        }
        let original = MkLauncherCommandPayload {
            query: String::new(),
            legacy_resolved_action: Some(row("old.exe")),
        };
        let mut draft = Payload::LauncherCommand(original.clone());
        assert_eq!(
            source.deliver(4, false, None, &mut draft),
            Err(DeliveryError::Unsupported)
        );
        let mut other = Payload::Repeat(2);
        assert_eq!(
            source.deliver(0, false, None, &mut other),
            Err(DeliveryError::WrongDraft)
        );
        assert!(matches!(other, Payload::Repeat(2)));
        assert_eq!(
            source.deliver(0, false, None, &mut draft),
            Ok(Delivery::LauncherQuery(String::new()))
        );
        assert_eq!(draft.compose([""]), Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
            query: String::new(),
            legacy_resolved_action: None,
        })));
        source.epoch.store(2, Ordering::Release);
        let mut draft = Payload::LauncherCommand(original.clone());
        assert_eq!(
            source.deliver(0, false, None, &mut draft),
            Err(DeliveryError::Stale)
        );
        assert_eq!(draft.compose([""]), Ok(MkAction::LauncherCommand(original)));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_program_transfer_preserves_arguments_and_working_directory() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::{MkAction, MkProcessPayload};

        let selected = SavedAction {
            label: "Editor".into(),
            desc: "Saved editor command".into(),
            action: "/opt/tools/run".into(),
            args: Some(r#"--profile "two words" --quiet"#.into()),
        };
        let source = Source {
            actions: vec![selected].into(),
            revision: 3,
            epoch: Arc::new(AtomicU64::new(3)),
            purpose: Purpose::Process,
        };
        let original = MkProcessPayload {
            program: "old-program".into(),
            arguments: vec!["old argument".into()],
            working_directory: Some("/payload working directory".into()),
            wait: true,
        };
        let mut draft = Payload::Process {
            payload: original,
            arguments_edited: true,
        };

        let Delivery::Process(fields) = source
            .deliver(
                0,
                false,
                Some("/chosen working directory"),
                &mut draft,
            )
            .unwrap()
        else {
            panic!("a saved direct Program must transfer into the Run Program draft");
        };
        assert_eq!(
            fields,
            [
                "/opt/tools/run",
                "--profile 'two words' --quiet",
                "/chosen working directory",
            ]
        );
        assert_eq!(
            draft.compose([
                fields[0].as_str(),
                fields[1].as_str(),
                fields[2].as_str(),
            ]),
            Ok(MkAction::Process(MkProcessPayload {
                program: "/opt/tools/run".into(),
                arguments: vec!["--profile".into(), "two words".into(), "--quiet".into()],
                working_directory: Some("/chosen working directory".into()),
                wait: true,
            })),
            "an untouched displayed argument field must retain the parsed selected arguments"
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_editor_delivery_updates_fields_and_rejects_replacement() {
        let mut cx = gpui_test::TestAppContext::single();
        exercise_editor_delivery(&mut cx);
    }

    fn exercise_editor_delivery(cx: &mut gpui_test::TestAppContext) {
        use multi_launcher::mkmacro::{
            MkAction, MkLauncherCommandPayload, MkProcessPayload,
        };

        let program_source = Source {
            actions: vec![SavedAction {
                label: "Editor".into(),
                desc: "Saved editor command".into(),
                action: "/opt/tools/run".into(),
                args: Some(r#"--profile "two words" --quiet"#.into()),
            }]
            .into(),
            revision: 30,
            epoch: Arc::new(AtomicU64::new(30)),
            purpose: Purpose::Process,
        };
        let conversion_source = Source {
            actions: vec![SavedAction {
                label: "Open note".into(),
                desc: "Note query".into(),
                action: "query:note open".into(),
                args: None,
            }]
            .into(),
            revision: 31,
            epoch: Arc::new(AtomicU64::new(31)),
            purpose: Purpose::Process,
        };
        let query_source = Source {
            actions: vec![SavedAction {
                label: "Bookmarks".into(),
                desc: "Saved command".into(),
                action: "query:bm list".into(),
                args: None,
            }]
            .into(),
            revision: 32,
            epoch: Arc::new(AtomicU64::new(32)),
            purpose: Purpose::LauncherCommand,
        };
        let (harness, visual) = cx.add_window_view(|window, app| {
            let program = process_editor(
                window,
                app,
                MkProcessPayload {
                    program: "old-program".into(),
                    arguments: vec!["old argument".into()],
                    working_directory: Some("/payload working directory".into()),
                    wait: true,
                },
                "launch editor",
                "2",
                "17",
            );
            program.fields[action_draft::PROCESS_WORKING_DIRECTORY_FIELD]
                .update(app, |input, cx| {
                    input.set_value("/chosen working directory", window, cx);
                });
            let replacement = process_editor(
                window,
                app,
                MkProcessPayload {
                    program: "replacement.exe".into(),
                    arguments: vec!["replacement argument".into()],
                    working_directory: Some("/replacement".into()),
                    wait: false,
                },
                "replacement label",
                "4",
                "9",
            );
            let conversion = process_editor(
                window,
                app,
                MkProcessPayload {
                    program: "conversion source.exe".into(),
                    arguments: vec!["keep until confirmed".into()],
                    working_directory: Some("/conversion working directory".into()),
                    wait: true,
                },
                "conversion label",
                "3",
                "25",
            );
            let query = editor_for_test(
                window,
                app,
                action_draft::Payload::from_action(MkAction::LauncherCommand(
                    MkLauncherCommandPayload {
                        query: "old query".into(),
                        legacy_resolved_action: Some(SavedAction {
                            label: "Legacy".into(),
                            desc: String::new(),
                            action: "legacy.exe".into(),
                            args: None,
                        }),
                    },
                ))
                .unwrap(),
                "query label",
                "6",
                "11",
            );
            let query_replacement = editor_for_test(
                window,
                app,
                action_draft::Payload::from_action(MkAction::LauncherCommand(
                    MkLauncherCommandPayload {
                        query: "replacement query".into(),
                        legacy_resolved_action: None,
                    },
                ))
                .unwrap(),
                "query replacement",
                "8",
                "13",
            );
            EditorHarness {
                program,
                replacement,
                conversion,
                query,
                query_replacement,
            }
        });

        visual.update(|window, app| {
            let program_receipt = {
                let editor = &harness.read(app).program;
                EditorDraftReceipt::capture(
                    editor,
                    &editor.fields[..action_draft::PROCESS_FIELD_COUNT],
                    app,
                )
            };
            let delivered = harness
                .update(app, |harness, app| {
                    harness.program.deliver_launcher_action(
                        &program_receipt,
                        &program_source,
                        0,
                        false,
                        window,
                        app,
                    )
                })
                .expect("the selected saved Program is current");
            assert_eq!(
                delivered,
                Delivery::Process([
                    "/opt/tools/run".into(),
                    "--profile 'two words' --quiet".into(),
                    "/chosen working directory".into(),
                ])
            );

            let editor = &harness.read(app).program;
            let actual_fields = editor.fields[..action_draft::PROCESS_FIELD_COUNT]
                .iter()
                .map(|field| field.read(app).value().to_string())
                .collect::<Vec<_>>();
            assert_eq!(
                actual_fields,
                [
                    "/opt/tools/run",
                    "--profile 'two words' --quiet",
                    "/chosen working directory",
                ]
            );
            let action = editor
                .payload
                .compose(actual_fields.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap();
            assert_eq!(
                action,
                MkAction::Process(MkProcessPayload {
                    program: "/opt/tools/run".into(),
                    arguments: vec!["--profile".into(), "two words".into(), "--quiet".into()],
                    working_directory: Some("/chosen working directory".into()),
                    wait: true,
                }),
                "the actual editor fields compose to the exact typed selected Program"
            );
            assert_eq!(
                editor.fields[3..]
                    .iter()
                    .map(|field| field.read(app).value().to_string())
                    .collect::<Vec<_>>(),
                ["launch editor", "2", "17"],
                "Program delivery leaves common Action Editor fields intact"
            );

            let replacement_before = {
                let editor = &harness.read(app).replacement;
                editor
                    .fields
                    .iter()
                    .map(|field| field.read(app).value().to_string())
                    .collect::<Vec<_>>()
            };
            let replacement_result = harness
                .update(app, |harness, app| {
                    harness.replacement.deliver_launcher_action(
                        &program_receipt,
                        &program_source,
                        0,
                        false,
                        window,
                        app,
                    )
                });
            assert_eq!(replacement_result, Err(DeliveryError::Retired));
            let editor = &harness.read(app).replacement;
            assert_eq!(
                editor
                    .fields
                    .iter()
                    .map(|field| field.read(app).value().to_string())
                    .collect::<Vec<_>>(),
                replacement_before,
                "a callback captured for a replaced editor cannot change its actual fields"
            );
            assert_eq!(
                editor.payload.compose([
                    "replacement.exe",
                    "replacement argument",
                    "/replacement",
                ]),
                Ok(MkAction::Process(MkProcessPayload {
                    program: "replacement.exe".into(),
                    arguments: vec!["replacement argument".into()],
                    working_directory: Some("/replacement".into()),
                    wait: false,
                }))
            );

            let conversion_receipt = {
                let editor = &harness.read(app).conversion;
                EditorDraftReceipt::capture(
                    editor,
                    &editor.fields[..action_draft::PROCESS_FIELD_COUNT],
                    app,
                )
            };
            let confirmation = harness
                .update(app, |harness, app| {
                    harness.conversion.deliver_launcher_action(
                        &conversion_receipt,
                        &conversion_source,
                        0,
                        false,
                        window,
                        app,
                    )
                });
            assert_eq!(confirmation, Err(DeliveryError::ConversionRequired));
            let accepted = harness
                .update(app, |harness, app| {
                    harness.conversion.deliver_launcher_action(
                        &conversion_receipt,
                        &conversion_source,
                        0,
                        true,
                        window,
                        app,
                    )
                })
                .expect("the confirmed Launcher query is current");
            assert_eq!(accepted, Delivery::Convert("note open".into()));

            let common_field_ids = {
                let editor = &harness.read(app).conversion;
                editor.fields[action_draft::PROCESS_FIELD_COUNT..]
                    .iter()
                    .map(|field| field.entity_id())
                    .collect::<Vec<_>>()
            };
            let converted = harness
                .update(app, |harness, app| {
                    harness
                        .conversion
                        .convert_process_to_launcher_query("note open".into(), window, app)
                });
            assert!(converted);
            let editor = &harness.read(app).conversion;
            assert_eq!(editor.payload_field_count, 1);
            assert_eq!(editor.fields.len(), 4);
            assert_eq!(editor.fields[0].read(app).value(), "note open");
            assert_eq!(
                editor.fields[1..]
                    .iter()
                    .map(|field| field.entity_id())
                    .collect::<Vec<_>>(),
                common_field_ids,
                "conversion replaces only action fields and keeps the same common fields"
            );
            assert_eq!(
                editor.payload.compose(["note open"]),
                Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                    query: "note open".into(),
                    legacy_resolved_action: None,
                }))
            );

            let query_receipt = {
                let editor = &harness.read(app).query;
                EditorDraftReceipt::capture(editor, &editor.fields[..1], app)
            };
            let query_delivery = harness
                .update(app, |harness, app| {
                    harness.query.deliver_launcher_action(
                        &query_receipt,
                        &query_source,
                        0,
                        false,
                        window,
                        app,
                    )
                })
                .expect("the selected query suggestion is current");
            assert_eq!(
                query_delivery,
                Delivery::LauncherQuery("bm list".into())
            );
            let query_editor = &harness.read(app).query;
            assert_eq!(query_editor.fields[0].read(app).value(), "bm list");
            assert_eq!(
                query_editor.payload.compose(["bm list"]),
                Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                    query: "bm list".into(),
                    legacy_resolved_action: None,
                }))
            );

            let query_replacement_before = {
                let editor = &harness.read(app).query_replacement;
                editor.fields[0].read(app).value().to_string()
            };
            let stale_query = harness
                .update(app, |harness, app| {
                    harness.query_replacement.deliver_launcher_action(
                        &query_receipt,
                        &query_source,
                        0,
                        false,
                        window,
                        app,
                    )
                });
            assert_eq!(stale_query, Err(DeliveryError::Retired));
            let query_replacement = &harness.read(app).query_replacement;
            assert_eq!(
                query_replacement.fields[0].read(app).value(),
                query_replacement_before
            );
            assert_eq!(
                query_replacement.payload.compose(["replacement query"]),
                Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                    query: "replacement query".into(),
                    legacy_resolved_action: None,
                }))
            );
        });
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_program_transfer_infers_only_missing_working_directory() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::MkProcessPayload;

        let row = || SavedAction {
            label: "Tool".into(),
            desc: String::new(),
            action: "/opt/tools/run".into(),
            args: None,
        };
        let source = Source {
            actions: vec![row()].into(),
            revision: 5,
            epoch: Arc::new(AtomicU64::new(5)),
            purpose: Purpose::Process,
        };
        let mut inferred = Payload::Process {
            payload: MkProcessPayload {
                program: "old-program".into(),
                arguments: Vec::new(),
                working_directory: None,
                wait: false,
            },
            arguments_edited: false,
        };
        let Delivery::Process(fields) = source
            .deliver(0, false, Some(""), &mut inferred)
            .unwrap()
        else {
            panic!("a direct Program must transfer");
        };
        assert_eq!(fields[2], "/opt/tools");

        let mut explicit = Payload::Process {
            payload: MkProcessPayload {
                program: "old-program".into(),
                arguments: Vec::new(),
                working_directory: Some("/existing".into()),
                wait: false,
            },
            arguments_edited: false,
        };
        let Delivery::Process(fields) = source
            .deliver(0, false, Some("/existing"), &mut explicit)
            .unwrap()
        else {
            panic!("a direct Program must transfer");
        };
        assert_eq!(fields[2], "/existing");
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_program_conversion_requires_explicit_choice() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::{
            MkAction, MkLauncherCommandPayload, MkProcessPayload,
        };

        let source = Source {
            actions: vec![SavedAction {
                label: "Open note".into(),
                desc: "Note query".into(),
                action: "query:note open".into(),
                args: None,
            }]
            .into(),
            revision: 8,
            epoch: Arc::new(AtomicU64::new(8)),
            purpose: Purpose::Process,
        };
        let process = MkProcessPayload {
            program: "old-program".into(),
            arguments: vec!["preserved argument".into()],
            working_directory: Some("/existing".into()),
            wait: true,
        };
        let process_action = MkAction::Process(process.clone());
        let mut draft = Payload::from_action(process_action.clone()).unwrap();

        assert_eq!(
            source.deliver(0, false, None, &mut draft),
            Err(DeliveryError::ConversionRequired)
        );
        assert_eq!(
            draft.compose(["old-program", "preserved argument", "/existing"]),
            Ok(process_action),
            "offering the conversion must leave Run Program unchanged"
        );
        assert_eq!(
            source.deliver(0, true, None, &mut draft),
            Ok(Delivery::Convert("note open".into()))
        );
        assert_eq!(
            draft.compose(["old-program", "preserved argument", "/existing"]),
            Ok(MkAction::Process(process)),
            "accepting a conversion request does not directly mutate the macro draft"
        );
        assert!(draft.convert_process_to_launcher_query("note open".into()));
        assert_eq!(draft.values(), ["note open"]);
        assert_eq!(
            draft.compose(["note open"]),
            Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: "note open".into(),
                legacy_resolved_action: None,
            })),
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_stale_process_sources_leave_drafts_unchanged() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::{MkAction, MkProcessPayload};

        let source = Source {
            actions: vec![SavedAction {
                label: "Tool".into(),
                desc: String::new(),
                action: "/opt/tools/run".into(),
                args: Some("--name \"two words\"".into()),
            }]
            .into(),
            revision: 11,
            epoch: Arc::new(AtomicU64::new(11)),
            purpose: Purpose::Process,
        };
        let replacement_action = MkAction::Process(MkProcessPayload {
            program: "replacement.exe".into(),
            arguments: vec!["replacement argument".into()],
            working_directory: Some("/replacement".into()),
            wait: true,
        });
        let mut replacement = Payload::from_action(replacement_action.clone()).unwrap();

        source.epoch.store(12, Ordering::Release);
        assert_eq!(
            source.deliver(0, false, Some("/replacement"), &mut replacement),
            Err(DeliveryError::Stale)
        );
        assert_eq!(
            replacement.compose([
                "replacement.exe",
                "replacement argument",
                "/replacement",
            ]),
            Ok(replacement_action)
        );

        let conversion_source = Source {
            actions: vec![SavedAction {
                label: "Open note".into(),
                desc: String::new(),
                action: "query:note open".into(),
                args: None,
            }]
            .into(),
            revision: 21,
            epoch: Arc::new(AtomicU64::new(21)),
            purpose: Purpose::Process,
        };
        let mut replacement = Payload::from_action(MkAction::Process(MkProcessPayload {
            program: "replacement.exe".into(),
            arguments: vec!["replacement argument".into()],
            working_directory: Some("/replacement".into()),
            wait: true,
        }))
        .unwrap();
        conversion_source.epoch.store(22, Ordering::Release);
        assert_eq!(
            conversion_source.deliver(0, true, Some("/replacement"), &mut replacement),
            Err(DeliveryError::Stale)
        );
        assert_eq!(
            replacement.compose([
                "replacement.exe",
                "replacement argument",
                "/replacement",
            ]),
            Ok(MkAction::Process(MkProcessPayload {
                program: "replacement.exe".into(),
                arguments: vec!["replacement argument".into()],
                working_directory: Some("/replacement".into()),
                wait: true,
            }))
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_explains_unsupported_process_selection() {
        assert_eq!(
            selection_feedback(Purpose::Process, Some(ProcessChoice::Unsupported)),
            Some("Choose a saved Program or a safe Launcher query to convert.")
        );
        assert_eq!(
            selection_feedback(Purpose::Process, Some(ProcessChoice::Program)),
            None
        );
        assert_eq!(
            selection_feedback(Purpose::LauncherCommand, None),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_moves_by_visible_source_index_without_wrapping() {
        let rows = [8, 2, 6];
        assert_eq!(next_position(&rows, None, false), Some(2));
        assert_eq!(next_position(&rows, Some(8), true), Some(1));
        assert_eq!(next_position(&rows, Some(6), true), Some(2));
        assert_eq!(next_position(&rows, Some(1), true), Some(0));
        assert_eq!(next_position(&[], None, false), None);
    }
}
