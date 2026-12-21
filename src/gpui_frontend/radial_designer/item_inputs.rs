 //! Per-cell input drafts are local to the editor until explicitly accepted.
use super::*;
use multi_launcher::radial::authoring::menu::{edit_cell_input, ItemInputEdit};
use multi_launcher::radial::model::{ClickGesture, HotstringId, ShortcutId, TriggerScope};
use multi_launcher::hotkey::launcher_invocation::exclusive_owners;

#[derive(Clone)]
enum Kind {
    Shortcut(Option<ShortcutId>),
    Hotstring(Option<HotstringId>),
}

#[derive(Clone)]
pub(super) struct Editor {
    selection: StableSelection,
    generation: authoring::DraftGeneration,
    kind: Kind,
    gesture: ClickGesture,
    scope: TriggerScope,
    case_sensitive: bool,
}

impl Editor {
    fn current(&self, session: &RadialAuthoringSession) -> bool {
        session.selection.as_ref() == Some(&self.selection)
            && session.generation == self.generation && session.pending_request.is_none()
    }

    fn edit(&self, text: String) -> ItemInputEdit {
        match &self.kind {
            Kind::Shortcut(id) => ItemInputEdit::Shortcut {
                id: id.clone(), chord: text, gesture: self.gesture, scope: self.scope,
            },
            Kind::Hotstring(id) => ItemInputEdit::Hotstring {
                id: id.clone(), text, gesture: self.gesture,
                case_sensitive: self.case_sensitive, scope: self.scope,
            },
        }
    }

    fn removal(&self) -> Option<ItemInputEdit> {
        match &self.kind {
            Kind::Shortcut(Some(id)) => Some(ItemInputEdit::RemoveShortcut(id.clone())),
            Kind::Hotstring(Some(id)) => Some(ItemInputEdit::RemoveHotstring(id.clone())),
            _ => None,
        }
    }
}

impl Designer {
    pub(in crate::gpui_frontend) fn reveal_directory_shortcut(
        &mut self,
        revision: u64,
        menu_id: &str,
        cell_id: &str,
        shortcut_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.item_input_available(cx) || self.item_input.is_some() || self.session.is_dirty() {
            return Err("Save or discard the current Radial edit first.");
        }
        if self.session.baseline.revision.0 != revision {
            return Err("The Radial document changed after publication.");
        }
        let mut matches = self.session.draft.menus.iter().filter(|menu| menu.id.as_str() == menu_id)
            .flat_map(|menu| menu.rings.iter().flat_map(move |ring| ring.cells.iter()
                .filter(move |cell| cell.id.as_str() == cell_id)
                .flat_map(move |cell| cell.shortcuts.iter().filter(move |shortcut| shortcut.id.as_str() == shortcut_id)
                    .map(move |shortcut| (menu, ring, cell, shortcut)))));
        let (menu, ring, cell, shortcut) = matches.next().ok_or("The Radial shortcut is missing.")?;
        if matches.next().is_some() { return Err("The Radial shortcut is ambiguous."); }
        let selection = StableSelection::Cell { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: cell.id.clone() };
        let editor = Editor { selection: selection.clone(), generation: self.session.generation,
            kind: Kind::Shortcut(Some(shortcut.id.clone())), gesture: shortcut.gesture,
            scope: shortcut.scope, case_sensitive: false };
        let value = shortcut.chord.clone();
        let name = cell.label.clone();
        self.select(selection.clone(), name, false, window, cx);
        let editor = Editor { generation: self.session.generation, ..editor };
        self.open_item_input(editor, value, window, cx);
        if self.item_input.is_none() { return Err("The Radial shortcut editor is unavailable."); }
        Ok(())
    }

    pub(super) fn item_input_available(&self, cx: &Context<Self>) -> bool {
        !self.retired && !self.session.is_closed() && !self.prompt_close
            && self.delete_target.is_none() && self.session.conflict.is_none()
            && self.session.pending_request.is_none() && self.session.pending_native_preview.is_none()
            && !self.session.is_initial_snapshot_pending() && !self.package_blocks_bulk()
            && self.style_picker.is_none() && self.action_picker.is_none()
            && !self.native_preview_active() && !self.session.native_preview_may_be_open
            && !self.admission.is_fenced() && exclusive_owners() == 0
            && self.root.upgrade().is_some_and(|root| root.read(cx).radial_runtime.idle())
    }

    fn open_item_input(&mut self, editor: Editor, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.item_input.is_some() || !self.item_input_available(cx) || !editor.current(&self.session)
            || !self.apply_name(cx) { return; }
        // A pending name edit can advance the generation without changing the target.
        if self.session.selection.as_ref() != Some(&editor.selection) { return; }
        let editor = Editor { generation: self.session.generation, ..editor };
        self.item_input_text.update(cx, |input, cx| input.set_value(value, window, cx));
        self.item_input = Some(editor);
        self.status = None;
        self.item_input_text.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_item_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.item_input = None;
        self.status = None;
        self.designer_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn item_input_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap_1();
        let Some(selection @ StableSelection::Cell { menu_id, ring_id, cell_id }) = self.session.selection.as_ref() else {
            return list;
        };
        let Some(cell) = self.session.draft.menus.iter().find(|menu| &menu.id == menu_id)
            .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
            .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id)) else { return list; };
        list = list.child(Label::new("Shortcuts and hotstrings"));
        let base = Editor {
            selection: selection.clone(), generation: self.session.generation,
            kind: Kind::Shortcut(None), gesture: ClickGesture::Primary,
            scope: TriggerScope::MenuLocal, case_sensitive: false,
        };
        for shortcut in &cell.shortcuts {
            let editor = Editor { kind: Kind::Shortcut(Some(shortcut.id.clone())),
                gesture: shortcut.gesture, scope: shortcut.scope, ..base.clone() };
            let value = shortcut.chord.clone();
            list = list.child(Button::new(format!("shortcut-{}", shortcut.id.as_str()))
                .label(format!("Edit shortcut {} · {:?} · {:?}", value, shortcut.gesture, shortcut.scope))
                .on_click(cx.listener(move |view, _, window, cx| view.open_item_input(editor.clone(), value.clone(), window, cx))));
        }
        for hotstring in &cell.hotstrings {
            let editor = Editor { kind: Kind::Hotstring(Some(hotstring.id.clone())),
                gesture: hotstring.gesture, scope: hotstring.scope,
                case_sensitive: hotstring.case_sensitive, ..base.clone() };
            let value = hotstring.text.clone();
            list = list.child(Button::new(format!("hotstring-{}", hotstring.id.as_str()))
                .label(format!("Edit hotstring {} · {:?} · {:?}", value, hotstring.gesture, hotstring.scope))
                .on_click(cx.listener(move |view, _, window, cx| view.open_item_input(editor.clone(), value.clone(), window, cx))));
        }
        let shortcut = base.clone();
        list = list.child(Button::new("add-item-shortcut").label("Add shortcut")
            .on_click(cx.listener(move |view, _, window, cx| view.open_item_input(shortcut.clone(), "Ctrl+Alt+1".into(), window, cx))));
        let hotstring = Editor { kind: Kind::Hotstring(None), ..base };
        list.child(Button::new("add-item-hotstring").label("Add hotstring")
            .on_click(cx.listener(move |view, _, window, cx| view.open_item_input(hotstring.clone(), ";radial".into(), window, cx))))
    }

    fn finish_item_input(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.item_input.clone() else { return; };
        if !self.item_input_available(cx) || !editor.current(&self.session) {
            self.status = Some("Selection or draft changed. Cancel and reopen the input editor.".into());
            cx.notify();
            return;
        }
        let edit = if remove {
            let Some(edit) = editor.removal() else { return; };
            edit
        } else {
            editor.edit(self.item_input_text.read(cx).value().to_string())
        };
        self.retire_test_authority();
        match edit_cell_input(&mut self.session, &editor.selection, editor.generation, edit) {
            Ok(()) => { self.cancel_item_input(window, cx); }
            Err(authoring::menu::MenuEditError::InvalidItemInput(message)) => self.status = Some(message),
            Err(error) => self.status = Some(format!("{error:?}")),
        }
        cx.notify();
    }

    pub(super) fn item_input_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(editor) = self.item_input.as_ref() else { return panel; };
        let shortcut = matches!(editor.kind, Kind::Shortcut(_));
        panel = panel.child(Label::new(if shortcut { "Edit shortcut" } else { "Edit hotstring" }))
            .child(Input::new(&self.item_input_text).aria_label(if shortcut { "Shortcut chord" } else { "Hotstring text" }));
        for (label, scope) in [("Menu local", TriggerScope::MenuLocal), ("Global", TriggerScope::Global)] {
            let label = if editor.scope == scope { format!("✓ {label}") } else { label.into() };
            panel = panel.child(Button::new(("input-scope", scope as usize)).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(editor) = view.item_input.as_mut() { editor.scope = scope; cx.notify(); }
                })));
        }
        panel = panel.child(Label::new("Gesture"));
        for (index, gesture) in [ClickGesture::Primary, ClickGesture::Secondary, ClickGesture::CtrlPrimary,
            ClickGesture::ShiftPrimary, ClickGesture::AltPrimary].into_iter().enumerate() {
            let label = format!("{}{:?}", if editor.gesture == gesture { "✓ " } else { "" }, gesture);
            panel = panel.child(Button::new(("input-gesture", index)).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(editor) = view.item_input.as_mut() { editor.gesture = gesture; cx.notify(); }
                })));
        }
        if !shortcut {
            panel = panel.child(Button::new("input-case").label(if editor.case_sensitive { "Case sensitive: yes" } else { "Case sensitive: no" })
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(editor) = view.item_input.as_mut() { editor.case_sensitive = !editor.case_sensitive; cx.notify(); }
                })));
        }
        let enabled = self.item_input_available(cx) && editor.current(&self.session);
        panel = panel.child(Button::new("accept-item-input").label("Update draft").disabled(!enabled)
            .on_click(cx.listener(|view, _, window, cx| view.finish_item_input(false, window, cx))));
        if editor.removal().is_some() {
            panel = panel.child(Button::new("remove-item-input").label("Remove input").disabled(!enabled)
                .on_click(cx.listener(|view, _, window, cx| view.finish_item_input(true, window, cx))));
        }
        panel.child(Button::new("cancel-item-input").label("Cancel")
            .on_click(cx.listener(|view, _, window, cx| view.cancel_item_input(window, cx))))
    }
}
