//! Command-backed choices for the private Bind Action query draft.
use super::*;
use gpui_kit::component::select::{Select, SelectState};
use multi_launcher::mouse_gestures::selection::append_query_args;

#[derive(Clone)]
pub(super) struct QueryPicker {
    pub(super) category: Entity<SelectState<Vec<String>>>,
    pub(super) filter: Entity<InputState>,
    pub(super) args: Entity<InputState>,
    result_scroll: ScrollHandle,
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
struct ChoiceState {
    category: String,
    filter: String,
    args: String,
    kind: BindingKind,
    enabled: bool,
    label: String,
    query: String,
}

impl QueryPicker {
    pub(super) fn observe<T: 'static>(&self, cx: &mut Context<T>) {
        cx.observe(&self.category, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.filter, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.args, |_, _, cx| cx.notify()).detach();
    }

    pub(super) fn new(root: WeakEntity<RootWindow>, window: &mut Window, cx: &mut App) -> Self {
        Self::with_category(root, None, window, cx)
    }

    pub(super) fn prepare_for_window(&self, window: &mut Window, cx: &mut App) -> Self {
        let selected = self.category.read(cx).selected_value().cloned();
        let mut picker = Self::with_category(self.root.clone(), selected, window, cx);
        picker.filter = super::bind_action::copy_input(&self.filter, "", window, cx);
        picker.args = super::bind_action::copy_input(&self.args, "", window, cx);
        picker.result_scroll = self.result_scroll.clone();
        picker
    }

    fn with_category(root: WeakEntity<RootWindow>, selected: Option<String>, window: &mut Window, cx: &mut App) -> Self {
        let categories = root.upgrade().map(|root| {
            root.read(cx).search_catalog.command_help_providers.iter()
                .filter(|provider| provider.commands.iter().any(|action| query_from_command(action).is_some()))
                .map(|provider| provider.name.clone())
                .collect::<Vec<_>>()
        }).unwrap_or_default();
        let index = selected.and_then(|selected| categories.iter().position(|category| *category == selected))
            .map(|index| IndexPath::default().row(index));
        Self {
            category: cx.new(|cx| SelectState::new(categories, index, window, cx)),
            filter: cx.new(|cx| InputState::new(window, cx)),
            args: cx.new(|cx| InputState::new(window, cx)),
            result_scroll: ScrollHandle::new(),
            root,
        }
    }

    fn choices(&self, category: &str, cx: &App) -> Vec<Action> {
        self.root.upgrade().and_then(|root| {
            root.read(cx).search_catalog.command_help_providers.iter()
                .find(|provider| provider.name == category)
                .map(|provider| provider.commands.clone())
        }).unwrap_or_default()
    }

    pub(super) fn render(
        &self,
        fields: QueryFields,
        disabled: bool,
        can_pick: impl Fn(&mut Window, &mut App) -> bool + Clone + 'static,
        cx: &App,
    ) -> Div {
        let mut list = div().id("gesture-binding-query-choices")
            .flex().flex_col().gap_1().max_h(px(160.0)).overflow_y_scroll().track_scroll(&self.result_scroll);
        if let Some(state) = fields.state(self, cx) {
            let state = Arc::new(state);
            for (index, action) in self.choices(&state.category, cx).into_iter().enumerate() {
                if query_from_command(&action).is_none() || !matches_filter(&action, &state.filter) {
                    continue;
                }
                let caption = format!("{} - {}", action.label, action.desc);
                let state = state.clone();
                let fields = fields.clone();
                let picker = self.clone();
                let can_pick = can_pick.clone();
                list = list.child(Button::new(("gesture-binding-query-choice", index))
                    .label(caption).disabled(disabled)
                    .on_click(move |_, window, app| {
                        if !can_pick(window, app)
                            || fields.state(&picker, app).as_ref() != Some(state.as_ref())
                            || picker.choices(&state.category, app).get(index) != Some(&action)
                        {
                            return;
                        }
                        let Some(query) = query_from_command(&action) else { return; };
                        let value = append_query_args(query, &state.args);
                        if value.contains(['\r', '\n']) {
                            return;
                        }
                        fields.label.update(app, |input, cx| input.set_value(&action.label, window, cx));
                        fields.query.update(app, |input, cx| input.set_value(&value, window, cx));
                        picker.args.update(app, |input, cx| input.set_value("", window, cx));
                    }));
            }
        }
        div().flex().flex_col().gap_2()
            .child(Label::new("Pick a query"))
            .child(div().flex().items_center().gap_2().child(Label::new("Category"))
                .child(Select::new(&self.category).accessibility_label("Category").placeholder("Select").disabled(disabled)))
            .child(div().flex().items_center().gap_2().child(Label::new("Filter"))
                .child(Input::new(&self.filter).aria_label("Filter").readonly(disabled)))
            .child(div().flex().items_center().gap_2().child(Label::new("Args"))
                .child(Input::new(&self.args).aria_label("Args").readonly(disabled)))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, BindingKind, ChoiceState, append_query_args, matches_filter, query_from_command};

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
        let choice = |kind, enabled| ChoiceState {
            category: "hash".into(),
            filter: String::new(),
            args: "  option  ".into(),
            kind,
            enabled,
            label: "Current draft".into(),
            query: "current query".into(),
        };
        let execute = BindingKind::SetQueryAndExecute;
        assert!(execute.uses_query());
        assert!(choice(execute, false) == choice(execute, false));
        assert!(choice(execute, false) != choice(BindingKind::SetQueryAndShow, false));
        assert!(choice(execute, false) != choice(execute, true));
    }
}

#[derive(Clone)]
pub(super) struct QueryFields {
    pub label: Entity<InputState>,
    pub query: Entity<InputState>,
    pub kind: Entity<BindingKind>,
    pub enabled: Entity<bool>,
}

impl QueryFields {
    fn state(&self, picker: &QueryPicker, cx: &App) -> Option<ChoiceState> {
        let kind = *self.kind.read(cx);
        if !kind.uses_query() {
            return None;
        }
        Some(ChoiceState {
            category: picker.category.read(cx).selected_value()?.clone(),
            filter: picker.filter.read(cx).value().to_string(),
            args: picker.args.read(cx).value().to_string(),
            kind,
            enabled: *self.enabled.read(cx),
            label: self.label.read(cx).value().to_string(),
            query: self.query.read(cx).value().to_string(),
        })
    }
}
