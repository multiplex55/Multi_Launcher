//! Cell tooltip and icon overrides share the draft transaction and resource picker.
use super::*;
use multi_launcher::radial::{
    authoring::{menu::set_cell_media, skin::ResourceChoice},
    model::{MediaKind, MediaReference, Override},
};

#[derive(Clone, Copy)]
enum TextKind { Tooltip, External, Search, IconResource }

#[derive(Clone)]
pub(super) struct Editor {
    selection: StableSelection,
    generation: authoring::DraftGeneration,
    kind: TextKind,
    binding: Arc<()>,
}

impl Editor {
    fn current(&self, session: &RadialAuthoringSession) -> bool {
        session.selection.as_ref() == Some(&self.selection) && session.generation == self.generation
            && session.pending_request.is_none() && session.conflict.is_none()
    }

    fn same_editor(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.binding, &other.binding)
    }
}

fn parse_text(kind: TextKind, text: &str) -> Result<(Option<Override<MediaReference>>, Option<Override<String>>), String> {
    if matches!(kind, TextKind::Tooltip) { return Ok((None, Some(Override::Value(text.into())))); }
    let reference = match kind {
        TextKind::External => MediaReference::ExternalFile { path: text.into() },
        TextKind::Search => MediaReference::SearchPath { file_name: text.into() },
        TextKind::IconResource => {
            let (path, index) = text.rsplit_once('#').ok_or("Enter a resource path and index as path#index.")?;
            let index = index.parse().map_err(|_| "Invalid icon index.")?;
            MediaReference::IconResource { path: path.into(), index }
        }
        TextKind::Tooltip => unreachable!(),
    };
    Ok((Some(Override::Value(reference)), None))
}

impl Designer {
    fn cell_media_edit_allowed(&self, target: &Editor, cx: &Context<Self>) -> bool {
        target.current(&self.session) && self.item_input_available(cx)
    }

    fn update_cell_media(&mut self, target: &Editor, icon: Option<Override<MediaReference>>,
        tooltip: Option<Override<String>>, choice: Option<&ResourceChoice>, cx: &mut Context<Self>) {
        let Some(_permit) = self.admission.admit() else { return; };
        if !self.cell_media_edit_allowed(target, cx) || !self.apply_name(cx)
            || !self.cell_media_edit_allowed(target, cx) { return; }
        self.retire_test_authority();
        self.status = set_cell_media(&mut self.session, &target.selection, target.generation, icon, tooltip, choice).err();
        if self.status.is_none() { self.cell_media_edit = None; }
        cx.notify();
    }

    fn open_cell_media_text(&mut self, target: Editor, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.cell_media_edit_allowed(&target, cx) || !self.apply_name(cx)
            || !self.cell_media_edit_allowed(&target, cx) { return; }
        self.cell_media_text.update(cx, |input, cx| input.set_value(value, window, cx));
        self.cell_media_edit = Some(Editor { binding: Arc::new(()), ..target });
        self.cell_media_text.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn pick_cell_icon(&mut self, target: Editor, managed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else { return; };
        if !self.cell_media_edit_allowed(&target, cx) || !self.apply_name(cx)
            || !self.cell_media_edit_allowed(&target, cx) { return; }
        let token = Arc::new(());
        self.style_picker = Some(token.clone());
        self.retire_test_authority();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if managed { super::appearance::read_resource_choice(picker, MediaKind::Image) }
            else { Ok(picker.pick_file().map(|path| ResourceChoice::External { path: path.to_string_lossy().into_owned() })) }
        });
        let owner = cx.entity().clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            owner.update(cx, |view, cx| {
                if !view.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) { return; }
                view.style_picker = None;
                match result {
                    Ok(Some(choice)) => view.update_cell_media(&target, Some(Override::Value(choice.media_reference())), None, Some(&choice), cx),
                    Ok(None) => {},
                    Err(error) => view.status = Some(error),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn cell_media_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_1();
        let Some(selection) = self.session.selection.as_ref() else { return panel; };
        let StableSelection::Cell { menu_id, ring_id, cell_id } = selection else { return panel; };
        let Some(cell) = self.session.draft.menus.iter().find(|menu| &menu.id == menu_id)
            .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
            .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id)) else { return panel; };
        let target = Editor { selection: selection.clone(), generation: self.session.generation, kind: TextKind::Tooltip, binding: Arc::new(()) };
        if !self.cell_media_edit_allowed(&target, cx) { return panel; }
        panel = panel.child(Label::new("Cell icon and tooltip"));
        for (label, value) in [("Inherit tooltip", Override::Inherit), ("Clear tooltip", Override::Clear)] {
            let target = target.clone();
            panel = panel.child(Button::new(label).label(label).on_click(cx.listener(move |view, _, _, cx| {
                view.update_cell_media(&target, None, Some(value.clone()), None, cx);
            })));
        }
        let tooltip = match &cell.tooltip { Override::Value(value) => value.clone(), _ => cell.label.clone() };
        let text_target = target.clone();
        panel = panel.child(Button::new("edit-cell-tooltip").label("Set tooltip").on_click(cx.listener(move |view, _, window, cx| {
            view.open_cell_media_text(text_target.clone(), tooltip.clone(), window, cx);
        })));
        for (label, value) in [("Inherit icon", Override::Inherit), ("Clear icon", Override::Clear)] {
            let target = target.clone();
            panel = panel.child(Button::new(label).label(label).on_click(cx.listener(move |view, _, _, cx| {
                view.update_cell_media(&target, Some(value.clone()), None, None, cx);
            })));
        }
        for (label, kind, default) in [("External icon path", TextKind::External, ""), ("Search icon path", TextKind::Search, "icon.png"), ("Icon resource", TextKind::IconResource, "shell32.dll#1")] {
            let target = Editor { kind, ..target.clone() };
            let value = match (&cell.icon, kind) {
                (Override::Value(MediaReference::ExternalFile { path }), TextKind::External) => path.clone(),
                (Override::Value(MediaReference::SearchPath { file_name }), TextKind::Search) => file_name.clone(),
                (Override::Value(MediaReference::IconResource { path, index }), TextKind::IconResource) => format!("{path}#{index}"),
                _ => default.into(),
            };
            panel = panel.child(Button::new(label).label(label).on_click(cx.listener(move |view, _, window, cx| {
                view.open_cell_media_text(target.clone(), value.clone(), window, cx);
            })));
        }
        let picker_target = target.clone();
        panel = panel.child(Button::new("managed-icon-import").label("Import managed icon").on_click(cx.listener(move |view, _, window, cx| {
            view.pick_cell_icon(picker_target.clone(), true, window, cx);
        })));
        let external_target = target.clone();
        panel = panel.child(Button::new("external-icon-pick").label("Choose external icon").on_click(cx.listener(move |view, _, window, cx| {
            view.pick_cell_icon(external_target.clone(), false, window, cx);
        })));
        for record in self.session.draft.assets.iter().filter(|record| record.kind == MediaKind::Image) {
            let id = record.id.clone();
            let target = target.clone();
            panel = panel.child(Button::new(format!("managed-cell-icon-{id}")).label(format!("Managed icon {id}"))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_cell_media(&target, Some(Override::Value(MediaReference::Managed { asset_id: id.clone() })), None, None, cx);
                })));
        }
        if let Some(editor) = self.cell_media_edit.clone().filter(|editor| editor.current(&self.session)) {
            let apply = editor.clone();
            panel = panel.child(Input::new(&self.cell_media_text).aria_label("Cell media value"))
                .child(Button::new("apply-cell-media").label("Apply value").on_click(cx.listener(move |view, _, _, cx| {
                    if !view.cell_media_edit.as_ref().is_some_and(|active| active.same_editor(&apply)) { return; }
                    match parse_text(apply.kind, view.cell_media_text.read(cx).value().as_str()) {
                        Ok((icon, tooltip)) => view.update_cell_media(&apply, icon, tooltip, None, cx),
                        Err(error) => { view.status = Some(error); cx.notify(); }
                    }
                })))
                .child(Button::new("cancel-cell-media").label("Cancel value").on_click(cx.listener(move |view, _, _, cx| {
                    if !view.cell_media_edit.as_ref().is_some_and(|active| active.same_editor(&editor)) { return; }
                    view.cell_media_edit = None; cx.notify();
                })));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn replacing_text_editor_retires_same_cell_binding() {
        let document = RadialDocument::starter();
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let selection = StableSelection::Cell {
            menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[0].id.clone(),
        };
        let first = Editor { selection, generation: Default::default(), kind: TextKind::Tooltip, binding: Arc::new(()) };
        let second = Editor { kind: TextKind::Search, binding: Arc::new(()), ..first.clone() };
        assert!(first.same_editor(&first.clone()));
        assert!(!first.same_editor(&second));
    }
}
