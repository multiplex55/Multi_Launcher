//! Bulk cell edits use the shared atomic authoring operation.
use super::*;
use authoring::menu::{self, BulkAfterActionSlot, BulkCellEdit, BulkCellEditRequest};
use authoring::skin::{self, StyleScope, StyleControlKind};
use multi_launcher::radial::model::{AfterActionPolicy, MediaKind};
use multi_launcher::radial::skin::StyleField;
use multi_launcher::hotkey::launcher_invocation::exclusive_owners;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BulkInputScope {
    request: BulkCellEditRequest,
    selection: StableSelection,
    field: Option<(String, String)>,
}

#[derive(Default)]
struct BulkAdmission {
    retired_or_closed: bool,
    prompt_or_delete: bool,
    conflict_or_pending: bool,
    package_or_picker: bool,
    native_or_owner: bool,
    fenced: bool,
}

impl BulkInputScope {
    fn matches(&self, session: &RadialAuthoringSession, field: Option<(&str, &str)>) -> bool {
        session.selection.as_ref() == Some(&self.selection) && current(session, &self.request)
            && self.field.as_ref().map(|(section, field)| (section.as_str(), field.as_str())) == field
    }

    fn style_matches(&self, field: StyleField) -> bool {
        self.field.as_ref().and_then(|(section, name)| skin::style_field(section, name)) == Some(field)
    }
}

impl BulkAdmission {
    fn allowed(&self) -> bool {
        !(self.retired_or_closed || self.prompt_or_delete || self.conflict_or_pending
            || self.package_or_picker || self.native_or_owner || self.fenced)
    }
}

fn current(session: &RadialAuthoringSession, request: &BulkCellEditRequest) -> bool {
    BulkCellEditRequest::capture(session).as_ref() == Ok(request)
}

fn mixed<T: PartialEq>(values: impl IntoIterator<Item = T>) -> bool {
    let mut values = values.into_iter();
    let Some(first) = values.next() else { return false; };
    values.any(|value| value != first)
}

fn target_scope(target: &authoring::AuthoredCellTarget) -> StyleScope {
    StyleScope::Cell { menu_id: target.menu_id.clone(), ring_id: target.ring_id.clone(), cell_id: target.cell_id.clone() }
}

impl Designer {
    fn bulk_admitted(&self, cx: &Context<Self>) -> bool {
        self.bulk_available(cx, false)
    }

    fn bulk_available(&self, cx: &Context<Self>, allow_own_picker: bool) -> bool {
        let own_picker = allow_own_picker && self.style_picker.as_ref().zip(self.bulk_picker_token.as_ref())
            .is_some_and(|(active, token)| Arc::ptr_eq(active, token));
        BulkAdmission {
            retired_or_closed: self.retired || self.session.is_closed(),
            prompt_or_delete: self.prompt_close || self.delete_target.is_some(),
            conflict_or_pending: self.session.conflict.is_some() || self.session.pending_request.is_some()
                || self.session.pending_native_preview.is_some() || self.session.is_initial_snapshot_pending(),
            package_or_picker: self.package_blocks_bulk() || (self.style_picker.is_some() && !own_picker) || self.action_picker.is_some(),
            native_or_owner: self.native_preview_active() || self.session.native_preview_may_be_open
                || exclusive_owners() != 0 || !self.root.upgrade().is_some_and(|root| root.read(cx).radial_runtime.idle()),
            fenced: self.admission.is_fenced(),
        }.allowed()
    }

    fn bulk_scope_current(&self, scope: &BulkInputScope) -> bool {
        self.bulk_input_scope.as_ref() == Some(scope)
            && self.bulk_field.as_ref().is_none_or(|(request, _, _)| request == &scope.request)
            && scope.matches(&self.session, self.bulk_field.as_ref().map(|(_, section, field)| (section.as_str(), field.as_str())))
    }

    pub(super) fn sync_bulk_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bulk_available(cx, true) {
            if self.bulk_input_scope.take().is_some() || self.bulk_field.is_some() {
                self.bulk_field = None;
                self.bulk_input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            return;
        }
        let request = match self.session.selection.as_ref() {
            Some(StableSelection::CellSet(_)) => BulkCellEditRequest::capture(&self.session).ok(),
            _ => None,
        };
        if self.bulk_input_scope.as_ref().is_some_and(|scope| !current(&self.session, &scope.request)
            || self.session.selection.as_ref() != Some(&scope.selection)) {
            self.bulk_field = None;
        }
        if self.bulk_field.as_ref().is_some_and(|(field_request, _, _)| Some(field_request) != request.as_ref()) {
            self.bulk_field = None;
        }
        let scope = request.zip(self.session.selection.clone()).map(|(request, selection)| BulkInputScope {
            request, selection, field: self.bulk_field.as_ref().map(|(_, section, field)| (section.clone(), field.clone())),
        });
        if self.bulk_input_scope != scope {
            self.bulk_input_scope = scope;
            self.bulk_input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn apply_bulk(&mut self, scope: &BulkInputScope, edit: BulkCellEdit, cx: &mut Context<Self>) {
        self.apply_bulk_resource(scope, edit, None, cx);
    }

    fn apply_bulk_resource(&mut self, scope: &BulkInputScope, edit: BulkCellEdit, resource: Option<skin::ResourceChoice>, cx: &mut Context<Self>) {
        if !self.bulk_admitted(cx) || !self.bulk_scope_current(scope) || !self.apply_name(cx)
            || !self.bulk_scope_current(scope) { return; }
        let request = &scope.request;
        self.retire_test_authority();
        let result = if let Some(resource) = resource {
            let mut assets = self.session.pending_assets.clone();
            resource.stage(&mut assets);
            let records = match resource { skin::ResourceChoice::Managed { record, .. } => vec![record], _ => vec![] };
            menu::apply_bulk_cell_edit_with_assets(&mut self.session, request, edit, assets, records)
        } else {
            menu::apply_bulk_cell_edit(&mut self.session, request, edit)
        };
        if result.is_ok() {
            self.bulk_field = None;
            self.bulk_input_scope = None;
        }
        self.status = result.err().map(|error| format!("{error:?}"));
        cx.notify();
    }

    fn pick_bulk_resource(&mut self, target: BulkInputScope, field: StyleField, sound: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bulk_admitted(cx) || !self.bulk_scope_current(&target) || !target.style_matches(field)
            || !self.apply_name(cx) || !self.bulk_scope_current(&target) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let kind = if sound { MediaKind::Sound } else { MediaKind::Image };
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let token = Arc::new(());
        self.retire_test_authority();
        self.style_picker = Some(token.clone());
        self.bulk_picker_token = Some(token.clone());
        let task = cx.background_executor().spawn(async move { appearance::read_resource_choice(picker, kind) });
        let owner = cx.entity().clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let choice = task.await;
            owner.update(cx, |view, cx| {
                if view.bulk_picker_token.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) {
                    view.bulk_picker_token = None;
                }
                if !view.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) { return; }
                view.style_picker = None;
                if !view.bulk_admitted(cx) || !view.bulk_scope_current(&target) || !target.style_matches(field) {
                    cx.notify(); return;
                }
                match choice {
                    Ok(Some(choice)) => {
                        match serde_json::to_value(choice.media_reference()) {
                            Ok(value) => view.apply_bulk_resource(&target, BulkCellEdit::SetStyleOverride { field, value: skin::with_payload(value) }, Some(choice), cx),
                            Err(error) => view.status = Some(error.to_string()),
                        }
                    }
                    Err(error) => view.status = Some(error),
                    _ => {}
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn bulk_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_1().child(Label::new("Bulk cell editing"));
        let Ok(request) = BulkCellEditRequest::capture(&self.session) else { return panel; };
        let Some(scope) = self.bulk_input_scope.as_ref().filter(|scope| self.bulk_scope_current(scope)).cloned() else { return panel; };
        panel = panel.child(Label::new(format!("{} cells selected", request.targets.len())))
            .child(Input::new(&self.bulk_input).aria_label("Bulk label or style value"));
        let labels = request.targets.iter().filter_map(|target| self.session.draft.menus.iter()
            .find(|menu| menu.id == target.menu_id).and_then(|menu| menu.rings.iter().find(|ring| ring.id == target.ring_id))
            .and_then(|ring| ring.cells.iter().find(|cell| cell.id == target.cell_id)).map(|cell| cell.label.clone()));
        if mixed(labels) { panel = panel.child(Label::new("Labels · Mixed")); }
        if scope.field.is_none() {
            let label_scope = scope.clone();
            panel = panel.child(Button::new("bulk-label").label("Set labels").on_click(cx.listener(move |view, _, _, cx| {
                if !view.bulk_scope_current(&label_scope) { return; }
                let label = view.bulk_input.read(cx).value().to_string();
                view.apply_bulk(&label_scope, BulkCellEdit::SetLabel(label), cx);
            })));
        } else {
            let label_scope = scope.clone();
            panel = panel.child(Button::new("bulk-label-mode").label("Edit labels").on_click(cx.listener(move |view, _, _, cx| {
                if view.bulk_admitted(cx) && view.bulk_scope_current(&label_scope) { view.bulk_field = None; cx.notify(); }
            })));
        }
        for (slot, slot_name) in [(BulkAfterActionSlot::Primary, "Primary"), (BulkAfterActionSlot::Secondary, "Secondary")] {
            for (index, policy) in [AfterActionPolicy::Inherit, AfterActionPolicy::KeepOpen,
                AfterActionPolicy::CloseCurrentMenu, AfterActionPolicy::CloseTree].into_iter().enumerate() {
                let target = scope.clone();
                panel = panel.child(Button::new(format!("bulk-policy-{slot_name}-{index}"))
                    .label(format!("{slot_name}: {policy:?}")).on_click(cx.listener(move |view, _, _, cx| {
                        view.apply_bulk(&target, BulkCellEdit::SetAfterAction { slot, policy }, cx);
                    })));
            }
        }
        let first = &request.targets[0];
        let style_scope = StyleScope::Cell { menu_id: first.menu_id.clone(), ring_id: first.ring_id.clone(), cell_id: first.cell_id.clone() };
        if let Ok(rows) = skin::rows(&self.session.draft, &style_scope) {
            for row in rows {
                let Some(field) = skin::style_field(&row.section, &row.field) else { continue; };
                if !menu::supports_bulk_cell_style_field(field) || skin::control_kind(&row.section, &row.field).is_none() { continue; }
                let target = scope.clone();
                let section = row.section;
                let field_name = row.field;
                panel = panel.child(Button::new(format!("bulk-field-{section}-{field_name}"))
                    .label(format!("{section}.{field_name}")).on_click(cx.listener(move |view, _, _, cx| {
                        if view.bulk_admitted(cx) && view.bulk_scope_current(&target) {
                            view.bulk_field = Some((target.request.clone(), section.clone(), field_name.clone()));
                            cx.notify();
                        }
                    })));
            }
        }
        if let Some((target, section, field_name)) = self.bulk_field.as_ref().filter(|(target, _, _)| current(&self.session, target)) {
            let Some(field) = skin::style_field(section, field_name) else { return panel; };
            let Some(kind) = skin::control_kind(section, field_name) else { return panel; };
            panel = panel.child(Label::new(format!("{section}.{field_name}")));
            let values = target.targets.iter().filter_map(|cell| skin::rows(&self.session.draft, &target_scope(cell)).ok()
                .and_then(|rows| rows.into_iter().find(|row| row.section == *section && row.field == *field_name))
                .map(|row| row.current));
            if mixed(values) { panel = panel.child(Label::new("Override · Mixed")); }
            if kind == StyleControlKind::Resource {
                let target = scope.clone();
                let sound = section == "sounds";
                panel = panel.child(Button::new("bulk-import-media").label("Import managed file")
                    .on_click(cx.listener(move |view, _, window, cx| view.pick_bulk_resource(target.clone(), field, sound, window, cx))));
            }
            for (mode, label) in [(0, "Inherit"), (1, "Clear"), (2, "Set value")] {
                let target = scope.clone();
                panel = panel.child(Button::new(format!("bulk-style-mode-{mode}")).label(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.bulk_admitted(cx) || !view.bulk_scope_current(&target) { return; }
                        let value = match mode {
                            0 => Ok(skin::inherit_value()),
                            1 => Ok(skin::clear_value()),
                            _ => appearance::parse_value(kind, &view.bulk_input.read(cx).value().to_string()).map(skin::with_payload),
                        };
                        match value {
                            Ok(value) => view.apply_bulk(&target, BulkCellEdit::SetStyleOverride { field, value }, cx),
                            Err(error) => { view.status = Some(error); cx.notify(); }
                        }
                    })));
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn captured_bulk_request_expires_when_selection_changes_without_editing() {
        let document = RadialDocument::starter();
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let target = |index: usize| authoring::AuthoredCellTarget { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[index].id.clone() };
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document.clone()), "test"));
        session.select_authored_cell(target(0), false, false);
        session.select_authored_cell(target(1), true, false);
        let request = BulkCellEditRequest::capture(&session).unwrap();
        assert!(current(&session, &request));
        session.select_authored_cell(target(2), false, false);
        assert!(!current(&session, &request));
    }

    #[::core::prelude::v1::test]
    fn mixed_values_include_override_state() {
        assert!(!mixed(["inherit", "inherit"]));
        assert!(mixed(["inherit", "clear"]));
        assert!(mixed(["clear", "value"]));
    }

    #[::core::prelude::v1::test]
    fn admission_rejects_every_blocking_state() {
        assert!(BulkAdmission::default().allowed());
        for blocked in [
            BulkAdmission { retired_or_closed: true, ..Default::default() },
            BulkAdmission { prompt_or_delete: true, ..Default::default() },
            BulkAdmission { conflict_or_pending: true, ..Default::default() },
            BulkAdmission { package_or_picker: true, ..Default::default() },
            BulkAdmission { native_or_owner: true, ..Default::default() },
            BulkAdmission { fenced: true, ..Default::default() },
        ] { assert!(!blocked.allowed()); }
    }

    #[::core::prelude::v1::test]
    fn input_scope_binds_primary_field_and_generation() {
        let document = RadialDocument::starter();
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let target = |index: usize| authoring::AuthoredCellTarget { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[index].id.clone() };
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document.clone()), "test"));
        session.select_authored_cell(target(0), false, false);
        session.select_authored_cell(target(1), true, false);
        let scope = BulkInputScope {
            request: BulkCellEditRequest::capture(&session).unwrap(),
            selection: session.selection.clone().unwrap(),
            field: Some(("text".into(), "color".into())),
        };
        assert!(scope.matches(&session, Some(("text", "color"))));
        assert!(!scope.matches(&session, None));
        assert!(!scope.matches(&session, Some(("text", "shadow_color"))));
        assert!(scope.style_matches(skin::style_field("text", "color").unwrap()));
        if let Some(StableSelection::CellSet(cells)) = session.selection.as_mut() {
            cells.primary = target(1);
        } else { panic!("Expected a cell set"); }
        assert!(!scope.matches(&session, Some(("text", "color"))));
        session.selection = Some(scope.selection.clone());
        session.generation = authoring::DraftGeneration(session.generation.0 + 1);
        assert!(!scope.matches(&session, Some(("text", "color"))));
    }
}
