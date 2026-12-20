use super::*;
use multi_launcher::dashboard::widgets::{TodoFocusConfig, TodoFocusWidget};

pub(super) fn selected(config: &TodoFocusConfig, entries: &[TodoEntry]) -> Option<(usize, TodoEntry)> {
    TodoFocusWidget::new(config.clone()).focused_entry(entries)
}

pub(super) fn visible_id(config: &TodoFocusConfig, entries: &[TodoEntry], id: &str) -> bool {
    !id.trim().is_empty()
        && entries.iter().filter(|entry| entry.id == id).count() == 1
        && selected(config, entries).is_some_and(|(_, entry)| entry.id == id)
}

pub(super) fn build(
    root: &mut RootWindow,
    slot: &Slot,
    origin: &Origin,
    config: &TodoFocusConfig,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let card = root.dashboard_ui.todo.slots.entry(origin.slot.clone())
        .or_insert_with(|| CardState::new(origin, &TodoWidgetConfig::default(), window, cx));
    if card.generation != origin.generation {
        *card = CardState::new(origin, &TodoWidgetConfig::default(), window, cx);
    }
    card.focus_config = Some(config.clone());
    let focus = card.focus.clone();
    let feedback = card.feedback.clone();
    let title = match &slot.identity {
        SlotIdentity::Id { id, .. } => id.clone(),
        _ => format!("todo focus ({}, {})", slot.row, slot.col),
    };
    let mut panel = div().id("dashboard-todo-focus").track_focus(&focus)
        .flex().flex_col().gap_1().min_h(px(0.)).child(Label::new(title));
    if let Some(feedback) = feedback {
        panel = panel.child(Label::new(feedback));
    }
    let owner = root.todo_owner.lock().ok().and_then(|slot| slot.clone());
    let owner = match owner {
        Some(Ok(owner)) => owner,
        Some(Err(error)) => return panel.child(Label::new(format!("Could not load Todos: {error}"))).into_any_element(),
        None => return panel.child(Label::new("Loading Todos…")).into_any_element(),
    };
    let snapshot = owner.snapshot();
    if let Some(status) = &snapshot.status {
        panel = panel.child(Label::new(status.clone()));
    }
    let Some((index, entry)) = selected(config, &snapshot.entries) else {
        return panel.child(Label::new("No todos to focus on.")).into_any_element();
    };
    let can_toggle = root.dashboard_ui.todo.pending.is_none()
        && owner.receipt(&snapshot, &todo_action(index, &entry)).is_some();
    let can_open = root.dashboard_ui.todo.pending.is_none() && snapshot.actionable
        && visible_id(config, &snapshot.entries, &entry.id);
    let weak = cx.weak_entity();
    let toggle_origin = origin.clone();
    let toggle_snapshot = snapshot.clone();
    let open_origin = origin.clone();
    let open_snapshot = snapshot.clone();
    let open_id = entry.id.clone();
    let done = entry.done;
    let colors = appearance::current(cx).palette;
    let mut title = entry.text.clone();
    if entry.priority > 0 {
        title.push_str(&format!(" (p{})", entry.priority));
    }
    let label = Label::new(title).when(done, |label| label.line_through());
    panel = panel.child(div().flex().items_center().gap_1()
        .child(Checkbox::new("dashboard-todo-focus-toggle")
            .accessibility_label(format!("Complete {}", entry.text))
            .checked(done).disabled(!can_toggle)
            .on_change(move |state, _, window, app| {
                if (state == CheckboxState::Checked) != done {
                    let _ = weak.update(app, |root, cx| {
                        root.toggle_dashboard_todo(&toggle_origin, &toggle_snapshot, index, window, cx);
                    });
                }
            })
            .child(CheckboxIndicator::new().checked(done).size(px(16.)).rounded(px(3.))
                .border_1().border_color(appearance::to_hsla(colors.control_border))
                .when(done, |indicator| indicator.bg(appearance::to_hsla(colors.accent)))))
        .child(label)
        .child(Button::new("dashboard-todo-focus-open").small().label("Open")
            .disabled(!can_open)
            .on_click(cx.listener(move |root, _, window, cx| {
                root.open_dashboard_todo(open_origin.clone(), owner.clone(), open_snapshot.clone(), open_id.clone(), window, cx);
            }))));
    if !entry.tags.is_empty() {
        panel = panel.child(Label::new(format!("#{}", entry.tags.join(" #"))).text_sm());
    }
    panel.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::dashboard::widgets::TodoFocusStatusFilter;

    #[::core::prelude::v1::test]
    fn focused_id_must_remain_unique_and_selected() {
        let a = TodoEntry { id: "a".into(), text: "A".into(), done: false, priority: 2, tags: vec![], entity_refs: vec![] };
        let b = TodoEntry { id: "b".into(), priority: 3, ..a.clone() };
        let config = TodoFocusConfig::default();
        assert!(visible_id(&config, &[a.clone(), b.clone()], "b"));
        assert!(!visible_id(&config, &[a.clone(), b.clone()], "a"));
        assert!(!visible_id(&config, &[b.clone(), b], "b"));
        let done = TodoFocusConfig { status: TodoFocusStatusFilter::Done, ..config };
        assert!(!visible_id(&done, &[a], "a"));
    }
}
