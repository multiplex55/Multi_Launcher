use super::*;
use super::super::jump::TodoFocusControl as Control;

#[derive(IntoElement)]
pub(in crate::gpui_frontend::dashboard_editor) struct FocusProperties {
    pub(in crate::gpui_frontend::dashboard_editor) editor: WeakEntity<Editor>,
    pub(in crate::gpui_frontend::dashboard_editor) disabled: bool,
}

impl RenderOnce for FocusProperties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.render_todo_focus_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn todo_focus_config(&self, token: SlotToken) -> Option<Result<TodoFocusConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "todo_focus").then(|| {
            if slot.settings.is_null() { Ok(TodoFocusConfig::default()) }
            else { serde_json::from_value(slot.settings.clone()) }
        })
    }

    pub(super) fn set_todo_focus_property(&mut self, token: SlotToken, property: TodoFocusProperty, cx: &mut Context<Self>) -> bool {
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_todo_focus_property(token, property).map_err(|error| error.to_string()));
        let accepted = match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                    self.status = None;
                }
                true
            }
            Err(error) => { self.status = Some(error); false }
        };
        cx.notify();
        accepted
    }

    pub(super) fn apply_todo_focus_property(
        &mut self, token: SlotToken, mount: &utility_mount::MountReceipt,
        property: TodoFocusProperty, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.busy || self.unverified || self.selected != Some(token)
            || !self.mount_is_current(mount) || !self.current(window, cx)
            || window.has_active_dialog(cx)
        { return false; }
        self.set_todo_focus_property(token, property, cx)
    }

    fn render_todo_focus_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let result = self.todo_focus_config(token)?;
        let mount = self.mount.clone();
        let revision = self.revision;
        let disabled = disabled || self.rehosting;
        let reset = Button::new("todo-focus-properties-reset").small().label("Reset to defaults")
            .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&mount) && view.revision == revision {
                    view.reset_todo_properties(token, window, cx);
                }
            }));
        let mut panel = div().id("todo-focus-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings"))
            .child(div().flex().items_center().gap_2().child(Label::new("Widget: todo_focus"))
                .child(settings_available(cx)).child(self.jump_reset(token, "todo_focus", disabled, reset, cx)));
        let Ok(config) = result else {
            return Some(panel.child(Label::new("Todo Focus settings are invalid. Reset to defaults to edit this widget.")).into_any_element());
        };
        let config = TodoFocusWidget::normalized_config(config);
        let Some(fields) = self.todo_fields.as_ref().filter(|fields| fields.token == token && self.mount_is_current(&fields.mount))
            else { return Some(panel.into_any_element()); };
        panel = panel.child(Label::new("Status"));
        let mut status_row = div().flex().gap_1();
        let jump = self.todo_focus_bindings(token, disabled);
        for (role, status, label) in [
            (Control::All, TodoStatusFilter::All, "All"),
            (Control::Open, TodoStatusFilter::Open, "Open"),
            (Control::Done, TodoStatusFilter::Done, "Done"),
        ] {
            let mount = fields.mount.clone();
            let button = Button::new(SharedString::from(format!("todo-focus-status-{label}")))
                .small().label(label).disabled(disabled || role.selected(config.status))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply_todo_property(token, &mount, TodoProperty::Status(status), window, cx);
                }));
            status_row = status_row.child(jump.button(role, button, cx));
        }
        panel = panel.child(status_row)
            .child(div().flex().items_center().gap_1().child(Label::new("Min priority"))
                .child(jump.todo_focus_input(Control::Priority,
                    todo_number(fields, PRIORITY, "Minimum priority", f64::from(config.min_priority), disabled, cx), cx)))
            .child(div().flex().items_center().gap_1().child(Label::new("Filter tags"))
                .child(jump.todo_focus_input(Control::Tags,
                    Input::new(&fields.inputs[TAGS]).with_size(Size::Small).aria_label("Todo filter tags").readonly(disabled), cx)))
            .child(div().flex().items_center().gap_1().child(Label::new("Query override"))
                .child(jump.todo_focus_input(Control::Query,
                    Input::new(&fields.inputs[QUERY]).with_size(Size::Small).aria_label("Todo query override").readonly(disabled), cx)));
        Some(panel.into_any_element())
    }
}
