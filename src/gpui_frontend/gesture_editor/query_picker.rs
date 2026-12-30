//! Checked command and saved application choices for Bind Action drafts.
use super::*;
use gpui_kit::component::select::SelectState;
use super::bind_action::Jump;
use multi_launcher::mouse_gestures::selection::{append_query_args, picked_execute_args};

#[derive(Clone)]
pub(super) struct QueryPicker {
    pub(super) category: Entity<SelectState<Vec<String>>>,
    pub(super) saved_category: Entity<SelectState<Vec<String>>>,
    pub(super) filter: Entity<InputState>,
    pub(super) args: Entity<InputState>,
    result_scroll: ScrollHandle,
    categories: Vec<String>,
    root: WeakEntity<RootWindow>,
}

fn query_from_command(action: &Action) -> Option<&str> {
    action.action.strip_prefix("query:").filter(|query| {
        !query.trim().is_empty() && !query.contains(['\r', '\n'])
    })
}

fn matches_filter(action: &Action, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    [&action.label, &action.desc, &action.action]
        .iter()
        .any(|value| value.to_lowercase().contains(&filter))
}

#[derive(PartialEq, Eq)]
pub(super) struct ChoiceState {
    category: String,
    filter: String,
    args: String,
    kind: BindingKind,
    type_revision: u64,
    enabled: bool,
    label: String,
    action: String,
    execute_args: String,
    saved_revision: Option<u64>,
    source_rows: Option<Vec<Action>>,
}

impl QueryPicker {
    pub(super) fn observe<T: 'static>(&self, cx: &mut Context<T>) {
        cx.observe(&self.category, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.saved_category, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.filter, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.args, |_, _, cx| cx.notify()).detach();
    }

    pub(super) fn new(root: WeakEntity<RootWindow>, window: &mut Window, cx: &mut App) -> Self {
        Self::with_category(root, None, false, window, cx)
    }

    pub(super) fn prepare_for_window(&self, window: &mut Window, cx: &mut App) -> Self {
        let selected = self.category.read(cx).selected_value().cloned();
        let saved_selected = self.saved_category.read(cx).selected_value().is_some();
        let mut picker = Self::with_category(self.root.clone(), selected, saved_selected, window, cx);
        picker.filter = super::bind_action::copy_input(&self.filter, "", window, cx);
        picker.args = super::bind_action::copy_input(&self.args, "", window, cx);
        picker.result_scroll = self.result_scroll.clone();
        picker
    }

    fn with_category(root: WeakEntity<RootWindow>, selected: Option<String>, saved_selected: bool, window: &mut Window, cx: &mut App) -> Self {
        let categories = root.upgrade().map(|root| {
            root.read(cx).search_catalog.command_help_providers.iter()
                .filter(|provider| provider.commands.iter().any(|action| query_from_command(action).is_some()))
                .map(|provider| provider.name.clone())
                .collect::<Vec<_>>()
        }).unwrap_or_default();
        let index = selected.and_then(|selected| categories.iter().position(|category| *category == selected))
            .map(|index| IndexPath::default().row(index));
        Self {
            category: cx.new(|cx| SelectState::new(categories.clone(), index, window, cx)),
            saved_category: cx.new(|cx| SelectState::new(
                vec!["app".into()], saved_selected.then(|| IndexPath::default().row(0)), window, cx,
            )),
            filter: cx.new(|cx| InputState::new(window, cx)),
            args: cx.new(|cx| InputState::new(window, cx)),
            result_scroll: ScrollHandle::new(),
            categories,
            root,
        }
    }

    pub(super) fn category_values(&self, execute: bool) -> Vec<String> {
        if execute { vec!["app".into()] } else { self.categories.clone() }
    }

    pub(super) fn category_selected(&self, execute: bool, cx: &App) -> Option<String> {
        (if execute { &self.saved_category } else { &self.category }).read(cx).selected_value().cloned()
    }

    pub(super) fn result_offset(&self) -> Point<Pixels> { self.result_scroll.offset() }

    fn choices(&self, category: &str, kind: BindingKind, cx: &App) -> Vec<Action> {
        if kind == BindingKind::Execute {
            return self.root.upgrade().filter(|_| category == "app")
                .map(|root| root.read(cx).search_catalog.canonical_saved.to_vec())
                .unwrap_or_default();
        }
        self.root.upgrade().map(|root| {
            let root = root.read(cx);
            let enabled = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
            root.search_catalog.providers.gesture_action_choices(
                category, self.filter.read(cx).value().as_str(), &root.todo_owner,
                enabled.as_deref(), root.enabled_capabilities.as_ref(),
            )
        }).unwrap_or_default()
    }

    pub(super) fn render(
        &self,
        fields: QueryFields,
        disabled: bool,
        category: AnyElement,
        jump: Option<&Jump>,
        can_pick: impl Fn(&mut Window, &mut App) -> bool + Clone + 'static,
        cx: &App,
    ) -> Div {
        let execute = fields.kind.read(cx).kind == BindingKind::Execute;
        let input_target = |key: &str, label: &str, input: &Entity<InputState>, element: AnyElement| {
            match jump.filter(|_| !disabled) {
                Some(jump) => jump.wrap(key, label, TargetKind::TextEntry, &input.focus_handle(cx), element, cx),
                None => element,
            }
        };
        let filter = input_target("binding/filter", "Action filter", &self.filter,
            Input::new(&self.filter).aria_label("Filter").readonly(disabled).into_any_element());
        let args = input_target("binding/add-args", "Additional arguments", &self.args,
            Input::new(&self.args).aria_label("Args").readonly(disabled).into_any_element());
        let mut list = div().id("gesture-binding-query-choices")
            .flex().flex_col().gap_1().max_h(px(160.0)).overflow_y_scroll().track_scroll(&self.result_scroll);
        if let Some(state) = fields.state(self, cx) {
            let state = Arc::new(state);
            for (index, action) in self.choices(&state.category, state.kind, cx).into_iter().enumerate() {
                if !matches_filter(&action, &state.filter) {
                    continue;
                }
                let supported = picker_value(&action, state.kind, &state.args).is_some();
                let caption = format!("{} - {}", action.label, action.desc);
                let caption = if supported { caption } else { format!("{caption} (unavailable for binding)") };
                let key = format!("binding/picker/option/{}", choice_identity(&action, index));
                let state = state.clone();
                let fields = fields.clone();
                let picker = self.clone();
                let can_pick = can_pick.clone();
                let button = Button::new(("gesture-binding-query-choice", index))
                    .label(caption).disabled(disabled || !supported)
                    .on_click(move |_, window, app| {
                        if !can_pick(window, app)
                            || fields.state(&picker, app).as_ref() != Some(state.as_ref())
                            || picker.choices(&state.category, state.kind, app).get(index) != Some(&action)
                        {
                            return;
                        }
                        let Some(value) = picker_value(&action, state.kind, &state.args) else { return; };
                        match value {
                            PickerValue::Query(query) => {
                                fields.action.update(app, |input, cx| input.set_value(&query, window, cx));
                                fields.execute_args.update(app, |input, cx| input.set_value("", window, cx));
                            }
                            PickerValue::Execute { target, args } => {
                                fields.kind.update(app, |draft, cx| {
                                    if draft.kind != BindingKind::Execute {
                                        draft.kind = BindingKind::Execute;
                                        draft.revision = draft.revision.wrapping_add(1);
                                        cx.notify();
                                    }
                                });
                                fields.action.update(app, |input, cx| {
                                    input.set_placeholder("Absolute executable path", window, cx);
                                    input.set_value(&target, window, cx);
                                });
                                fields.execute_args.update(app, |input, cx| input.set_value(&args, window, cx));
                            }
                        }
                        fields.label.update(app, |input, cx| input.set_value(&action.label, window, cx));
                        picker.args.update(app, |input, cx| input.set_value("", window, cx));
                    });
                let button = if let Some(jump) = jump.filter(|_| !disabled && supported) {
                    let focus = jump.control(&key, cx);
                    jump.wrap(&key, "Action option", TargetKind::Button, &focus, button.track_focus(&focus), cx)
                } else {
                    button.into_any_element()
                };
                list = list.child(button);
            }
        }
        div().flex().flex_col().gap_2()
            .child(Label::new(if execute { "Pick an action" } else { "Pick a query" }))
            .child(div().flex().items_center().gap_2().child(Label::new("Category"))
                .child(category))
            .child(div().flex().items_center().gap_2().child(Label::new("Filter"))
                .child(filter))
            .child(div().flex().items_center().gap_2().child(Label::new("Args"))
                .child(args))
            .child(list)
    }
}

fn choice_identity(action: &Action, occurrence: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (&action.action, &action.args, &action.label, &action.desc, occurrence).hash(&mut hash);
    hash.finish()
}

#[derive(Debug, PartialEq, Eq)]
enum PickerValue {
    Query(String),
    Execute { target: String, args: String },
}

fn picker_value(action: &Action, kind: BindingKind, extra: &str) -> Option<PickerValue> {
    if kind == BindingKind::Execute {
        external_launch::saved_local_application(action)?;
    }
    if kind != BindingKind::Execute && let Some(query) = query_from_command(action) {
        let value = append_query_args(query, extra);
        return (!value.contains(['\r', '\n'])).then_some(PickerValue::Query(value));
    }
    let args = picked_execute_args(action.args.as_deref(), extra);
    multi_launcher::plugins::mouse_gestures::classify_gesture_target(&action.action, Some(args))?;
    (!action.label.contains(['\r', '\n']) && !args.contains(['\r', '\n'])).then(|| PickerValue::Execute {
        target: action.action.clone(), args: args.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Action, BindingKind, ChoiceState, append_query_args, choice_identity, matches_filter, query_from_command};

    #[::core::prelude::v1::test]
    fn picker_jump_identity_distinguishes_occurrences_and_changed_rows() {
        let mut row = Action {
            label: "Folder".into(), desc: "Saved".into(), action: "folder:one".into(), args: None,
        };
        let original = choice_identity(&row, 0);
        assert_ne!(original, choice_identity(&row, 1));
        row.action = "folder:two".into();
        assert_ne!(original, choice_identity(&row, 0));
    }

    #[test]
    fn gesture_query_picker_admits_only_exact_single_line_queries() {
        let mut action = Action {
            label: "History".into(),
            desc: "Calculator".into(),
            action: "query:= history ".into(),
            args: Some("unused wire args".into()),
        };
        assert!(matches_filter(&action, " HIST "));
        assert!(matches_filter(&action, "calcu"));
        assert!(!matches_filter(&action, "unused"));
        assert_eq!(append_query_args(query_from_command(&action).unwrap(), " 2+2 "), "= history 2+2");
        for invalid in ["launcher:show", "QUERY:abc", "query: ", "query:one\ntwo", "query:one\rtwo"] {
            action.action = invalid.into();
            assert!(query_from_command(&action).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn gesture_query_picker_rechecks_execute_kind_and_enabled_draft() {
        let choice = |kind, enabled, type_revision| ChoiceState {
            category: "hash".into(),
            filter: String::new(),
            args: "  option  ".into(),
            kind,
            type_revision,
            enabled,
            label: "Current draft".into(),
            action: "current action".into(),
            execute_args: String::new(),
            saved_revision: None,
            source_rows: None,
        };
        let execute = BindingKind::SetQueryAndExecute;
        assert!(execute.uses_query());
        assert!(choice(execute, false, 1) == choice(execute, false, 1));
        assert!(choice(execute, false, 1) != choice(BindingKind::SetQueryAndShow, false, 1));
        assert!(choice(execute, false, 1) != choice(execute, true, 1));
        assert!(choice(execute, false, 1) != choice(execute, false, 3));
    }

    #[test]
    fn gesture_query_picker_rejects_changed_provider_rows() {
        let row = Action { label: "Folder".into(), desc: "Saved".into(), action: "folder:one".into(), args: None };
        let state = || ChoiceState {
            category: "folders".into(), filter: String::new(), args: String::new(),
            kind: BindingKind::SetQuery, type_revision: 1, enabled: true,
            label: String::new(), action: String::new(), execute_args: String::new(),
            saved_revision: None, source_rows: Some(vec![row.clone()]),
        };
        let original = state();
        let mut replacement = state();
        replacement.source_rows.as_mut().unwrap()[0].action = "folder:two".into();
        assert!(original != replacement);
    }

    #[cfg(windows)]
    #[test]
    fn gesture_execute_picker_copies_saved_or_override_arguments() {
        use super::{PickerValue, picker_value};
        let mut action = Action {
            label: "Saved tool".into(), desc: String::new(),
            action: r"C:\Tools\sample.exe".into(), args: Some(" fixture.txt ".into()),
        };
        let kind = BindingKind::Execute;
        let target = action.action.clone();
        assert_eq!(picker_value(&action, kind, "  "), Some(PickerValue::Execute {
            target: target.clone(), args: " fixture.txt ".into(),
        }));
        assert_eq!(picker_value(&action, kind, r#"  "different fixture.txt"  "#),
            Some(PickerValue::Execute { target, args: r#""different fixture.txt""#.into() }));
        assert!(picker_value(&action, kind, "one\ntwo").is_none());
        action.action = r"C:\Tools\sample.lnk".into();
        assert!(picker_value(&action, kind, "").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn gesture_query_picker_admits_projected_external_folder_and_bookmark() {
        use super::{PickerValue, picker_value};
        let folder = Action {
            label: "Documents".into(), desc: "Folder".into(),
            action: r"C:\Users\Example\Documents".into(), args: None,
        };
        let bookmark = Action {
            label: "Example".into(), desc: "Bookmark".into(),
            action: "https://example.com/".into(), args: None,
        };
        for row in [folder, bookmark] {
            assert_eq!(picker_value(&row, BindingKind::SetQueryAndShow, ""),
                Some(PickerValue::Execute { target: row.action.clone(), args: String::new() }));
        }
        let internal = Action {
            label: "Copy".into(), desc: "Clipboard".into(),
            action: "clipboard:copy:0".into(), args: None,
        };
        assert!(picker_value(&internal, BindingKind::SetQuery, "").is_none());
    }
}

#[derive(Clone)]
pub(super) struct QueryFields {
    pub label: Entity<InputState>,
    pub action: Entity<InputState>,
    pub execute_args: Entity<InputState>,
    pub kind: Entity<super::bind_action::DraftType>,
    pub enabled: Entity<bool>,
}

impl QueryFields {
    pub(super) fn state(&self, picker: &QueryPicker, cx: &App) -> Option<ChoiceState> {
        let draft = self.kind.read(cx);
        let kind = draft.kind;
        let execute = kind == BindingKind::Execute;
        if !kind.uses_query() && !execute {
            return None;
        }
        let category = if execute { &picker.saved_category } else { &picker.category };
        Some(ChoiceState {
            category: category.read(cx).selected_value()?.clone(),
            filter: picker.filter.read(cx).value().to_string(),
            args: picker.args.read(cx).value().to_string(),
            kind,
            type_revision: draft.revision,
            enabled: *self.enabled.read(cx),
            label: self.label.read(cx).value().to_string(),
            action: self.action.read(cx).value().to_string(),
            execute_args: self.execute_args.read(cx).value().to_string(),
            saved_revision: if execute { Some(picker.root.upgrade()?.read(cx).search_catalog.canonical_revision) } else { None },
            source_rows: (!execute).then(|| picker.choices(category.read(cx).selected_value().unwrap(), kind, cx)),
        })
    }
}
