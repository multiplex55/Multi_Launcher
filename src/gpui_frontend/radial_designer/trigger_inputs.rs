//! Custom trigger edits stay local until accepted into the authoring session.
use super::*;
use multi_launcher::radial::model::{MenuId, TriggerDefinition, TriggerId, TriggerScope};

#[derive(Clone)]
pub(super) struct Editor {
    generation: authoring::DraftGeneration,
    id: Option<TriggerId>,
    original_menu: Option<MenuId>,
    menu: MenuId,
    scope: TriggerScope,
}

// Resolve both identities before changing the document. A moved or deleted
// trigger must never cause an edit to another row.
fn trigger_index(document: &RadialDocument, id: &TriggerId, menu: &MenuId) -> Option<usize> {
    let mut found = document.custom_triggers.iter().enumerate().filter(|(_, t)| &t.id == id);
    let (index, trigger) = found.next()?;
    (found.next().is_none() && &trigger.menu_id == menu).then_some(index)
}

fn edit_candidate(
    document: &RadialDocument,
    editor: &Editor,
    new_id: Option<TriggerId>,
    chord: String,
    remove: bool,
) -> Result<RadialDocument, String> {
    let mut next = document.clone();
    let index = match &editor.id {
        Some(id) => Some(trigger_index(document, id, editor.original_menu.as_ref().ok_or("The original menu is missing.")?).ok_or("The trigger changed or was removed.")?),
        None => None,
    };
    if remove {
        next.custom_triggers.remove(index.ok_or("The trigger does not exist.")?);
        return validate_candidate(next);
    }
    if !document.menus.iter().any(|menu| menu.id == editor.menu) {
        return Err("Choose an existing menu.".into());
    }
    if multi_launcher::hotkey::parse_hotkey(&chord).is_none() {
        return Err("Enter a valid trigger chord.".into());
    }
    if let Some(index) = index {
        let trigger = &mut next.custom_triggers[index];
        trigger.chord = chord;
        trigger.menu_id = editor.menu.clone();
        trigger.scope = editor.scope;
    } else {
        let id = new_id.ok_or("Could not allocate a trigger ID.")?;
        if next.custom_triggers.iter().any(|trigger| trigger.id == id) {
            return Err("The trigger ID is already in use.".into());
        }
        next.custom_triggers.push(TriggerDefinition {
            id, chord, menu_id: editor.menu.clone(), scope: editor.scope,
        });
    }
    validate_candidate(next)
}

fn validate_candidate(next: RadialDocument) -> Result<RadialDocument, String> {
    if let Err(errors) = multi_launcher::radial::validation::validate(&next) {
        let message = errors.0.first().map(|issue| format!("{}: {}", issue.path, issue.message))
            .unwrap_or_else(|| errors.to_string());
        return Err(message);
    }
    Ok(next)
}

impl Designer {
    pub(in crate::gpui_frontend) fn reveal_directory_trigger(
        &mut self, revision: u64, menu_id: &str, trigger_id: &str,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.item_input_available(cx) || self.item_input.is_some()
            || self.trigger_input.is_some() || self.session.is_dirty()
        {
            return Err("Save or discard the current Radial edit first.");
        }
        if self.session.baseline.revision.0 != revision {
            return Err("The Radial document changed after publication.");
        }
        let mut matches = self.session.draft.custom_triggers.iter().filter(|t| t.id.as_str() == trigger_id);
        let trigger = matches.next().ok_or("The Radial trigger is missing.")?;
        if matches.next().is_some() || trigger.menu_id.as_str() != menu_id {
            return Err("The Radial trigger is ambiguous or changed.");
        }
        let editor = Editor { generation: self.session.generation, id: Some(trigger.id.clone()), original_menu: Some(trigger.menu_id.clone()),
            menu: trigger.menu_id.clone(), scope: trigger.scope };
        let chord = trigger.chord.clone();
        self.open_trigger_input(editor, chord, window, cx);
        self.trigger_input.as_ref().map(|_| ()).ok_or("The Radial trigger editor is unavailable.")
    }

    fn open_trigger_input(&mut self, mut editor: Editor, chord: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.item_input_available(cx) || self.item_input.is_some() || self.trigger_input.is_some()
            || editor.generation != self.session.generation || !self.apply_name(cx)
        { return; }
        editor.generation = self.session.generation;
        self.retire_test_authority();
        self.item_input_text.update(cx, |input, cx| input.set_value(chord, window, cx));
        self.trigger_input = Some(editor);
        self.status = None;
        self.item_input_text.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_trigger_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trigger_input = None;
        self.status = None;
        self.designer_focus.focus(window, cx);
        cx.notify();
    }

    fn finish_trigger_input(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.trigger_input.clone() else { return; };
        if !self.item_input_available(cx) || editor.generation != self.session.generation {
            self.status = Some("The Radial draft changed. Cancel and reopen the trigger editor.".into());
            cx.notify();
            return;
        }
        let chord = self.item_input_text.read(cx).value().to_string().trim().to_owned();
        let id = if editor.id.is_none() && !remove { Some(self.session.allocate_trigger_id("trigger")) } else { None };
        match edit_candidate(&self.session.draft, &editor, id, chord, remove) {
            Ok(document) => match self.session.replace_document_atomic(document) {
                Ok(()) => self.cancel_trigger_input(window, cx),
                Err(error) => { self.status = Some(format!("{error:?}")); cx.notify(); }
            },
            Err(error) => { self.status = Some(error); cx.notify(); }
        }
    }

    pub(super) fn trigger_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap_1().child(Label::new("Custom triggers"));
        for trigger in &self.session.draft.custom_triggers {
            let editor = Editor { generation: self.session.generation, id: Some(trigger.id.clone()), original_menu: Some(trigger.menu_id.clone()),
                menu: trigger.menu_id.clone(), scope: trigger.scope };
            let chord = trigger.chord.clone();
            list = list.child(Button::new(format!("trigger-{}", trigger.id.as_str()))
                .label(format!("{} · {} · {:?}", chord, trigger.menu_id, trigger.scope))
                .on_click(cx.listener(move |view, _, window, cx| view.open_trigger_input(editor.clone(), chord.clone(), window, cx))));
        }
        if let Some(menu) = self.session.draft.menus.first() {
            let editor = Editor { generation: self.session.generation, id: None, original_menu: None, menu: menu.id.clone(), scope: TriggerScope::MenuLocal };
            list = list.child(Button::new("add-custom-trigger").label("Add custom trigger")
                .on_click(cx.listener(move |view, _, window, cx| view.open_trigger_input(editor.clone(), "Ctrl+Shift+1".into(), window, cx))));
        }
        list
    }

    pub(super) fn trigger_input_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_2().child(Label::new("Edit custom trigger"))
            .child(Input::new(&self.item_input_text).aria_label("Trigger chord"));
        let Some(editor) = self.trigger_input.as_ref() else { return panel; };
        for (label, scope) in [("Menu local", TriggerScope::MenuLocal), ("Global", TriggerScope::Global)] {
            let label = format!("{}{}", if editor.scope == scope { "✓ " } else { "" }, label);
            panel = panel.child(Button::new(("trigger-scope", scope as usize)).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(editor) = view.trigger_input.as_mut() { editor.scope = scope; cx.notify(); }
                })));
        }
        panel = panel.child(Label::new("Menu"));
        for menu in &self.session.draft.menus {
            let id = menu.id.clone();
            let label = format!("{}{}", if editor.menu == id { "✓ " } else { "" }, menu.name);
            panel = panel.child(Button::new(format!("trigger-menu-{}", id.as_str())).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(editor) = view.trigger_input.as_mut() { editor.menu = id.clone(); cx.notify(); }
                })));
        }
        panel = panel.child(Button::new("accept-trigger").label("Update draft")
            .on_click(cx.listener(|view, _, window, cx| view.finish_trigger_input(false, window, cx))));
        if editor.id.is_some() {
            panel = panel.child(Button::new("remove-trigger").label("Remove trigger")
                .on_click(cx.listener(|view, _, window, cx| view.finish_trigger_input(true, window, cx))));
        }
        panel.child(Button::new("cancel-trigger").label("Cancel")
            .on_click(cx.listener(|view, _, window, cx| view.cancel_trigger_input(window, cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn trigger_edits_preserve_identity_and_reject_invalid_or_stale_targets() {
        let mut document = RadialDocument::starter();
        let menu = document.menus[0].id.clone();
        let id = TriggerId::new("test-trigger");
        document.custom_triggers.push(TriggerDefinition {
            id: id.clone(), chord: "Ctrl+F8".into(), menu_id: menu.clone(),
            scope: TriggerScope::MenuLocal,
        });
        let editor = Editor { generation: Default::default(), id: Some(id.clone()),
            original_menu: Some(menu.clone()), menu: menu.clone(), scope: TriggerScope::Global };
        assert!(edit_candidate(&document, &editor, None, "bad chord".into(), false).is_err());
        let next = edit_candidate(&document, &editor, None, "Ctrl+F9".into(), false).unwrap();
        assert_eq!(next.custom_triggers[0].id, id);
        assert_eq!(next.custom_triggers[0].scope, TriggerScope::Global);
        assert_eq!(document.custom_triggers[0].chord, "Ctrl+F8");
        document.custom_triggers.clear();
        assert!(edit_candidate(&document, &editor, None, "Ctrl+F9".into(), false).is_err());
        assert!(edit_candidate(&document, &editor, None, String::new(), true).is_err());
    }

    #[::core::prelude::v1::test]
    fn duplicate_trigger_chords_are_rejected_without_mutating_the_draft() {
        let mut document = RadialDocument::starter();
        let menu = document.menus[0].id.clone();
        document.custom_triggers.push(TriggerDefinition { id: TriggerId::new("first"),
            chord: "Ctrl+F8".into(), menu_id: menu.clone(), scope: TriggerScope::Global });
        let editor = Editor { generation: Default::default(), id: None, original_menu: None,
            menu, scope: TriggerScope::Global };
        assert!(edit_candidate(&document, &editor, Some(TriggerId::new("second")),
            "Ctrl+F8".into(), false).is_err());
        assert_eq!(document.custom_triggers.len(), 1);
    }
}
