//! Retained GPUI editor for the shared radial authoring session.
use super::*;
use multi_launcher::radial::authoring::{
    self, AuthoringClient, AuthoringSnapshot, CloseDecision, CommitDisposition,
    ConflictResolution, EditPhase, RadialAuthoringSession, StableSelection,
};
use multi_launcher::radial::model::{ActionBinding, CellContent, Control, DynamicSource, InteractionMode, LayoutKind, QueryRunMode, RadialDocument, SubmenuPresentation};

mod appearance;
mod gallery;
pub(super) mod actions;
mod bulk;
mod cell_media;
mod item_inputs;
mod trigger_inputs;
mod packages;
mod preview;
mod tree;
mod work_area;

pub(super) struct Designer {
    root: WeakEntity<RootWindow>,
    client: AuthoringClient,
    session: RadialAuthoringSession,
    name: Entity<InputState>,
    name_receipt: Option<(StableSelection, authoring::DraftGeneration)>,
    property_receipt: Option<(StableSelection, authoring::DraftGeneration)>,
    query: Entity<InputState>,
    radius: Entity<InputState>,
    execute_first: bool,
    prompt_close: bool,
    delete_target: Option<(StableSelection, authoring::DraftGeneration)>,
    skins: bool,
    retired: bool,
    status: Option<String>,
    style_input: Entity<InputState>,
    simple_input: Entity<InputState>,
    style_field: Option<appearance::FieldSelection>,
    style_widgets: appearance::StyleWidgets,
    style_picker: Option<Arc<()>>,
    style_resource_token: Option<Arc<()>>,
    font_catalog_requested: bool,
    packages: packages::PackageControls,
    preview: preview::Preview,
    gallery: gallery::Gallery,
    action_picker: Option<actions::ActionPicker>,
    test_authority: Option<actions::TestReceipt>,
    contextual_targets: actions::ContextualTestTargets,
    tree_filter: Entity<InputState>,
    bulk_input: Entity<InputState>,
    bulk_field: Option<(authoring::menu::BulkCellEditRequest, String, String)>,
    bulk_input_scope: Option<bulk::BulkInputScope>,
    bulk_picker_token: Option<Arc<()>>,
    item_input: Option<item_inputs::Editor>,
    cell_media_text: Entity<InputState>,
    cell_media_edit: Option<cell_media::Editor>,
    trigger_input: Option<trigger_inputs::Editor>,
    item_input_text: Entity<InputState>,
    item_input_focus: FocusHandle,
    designer_focus: FocusHandle,
    admission: Arc<crate::gpui_restart::RestartAdmission>,
    work_area: work_area::WorkArea,
    bounds_subscription: Option<Subscription>,
}

impl Drop for Designer {
    fn drop(&mut self) { self.retire_test_authority(); }
}

impl Designer {
    pub(super) fn directory_loaded(&self) -> Result<bool, &'static str> {
        if !self.session.is_initial_snapshot_pending() { Ok(true) }
        else if self.session.pending_request.is_none() && self.session.last_error.is_some() {
            Err("The Radial document could not be loaded.")
        } else { Ok(false) }
    }

    pub(super) fn blocks_close(&self) -> bool {
        !self.retired
    }

    fn new(root: WeakEntity<RootWindow>, client: AuthoringClient, skins: bool, admission: Arc<crate::gpui_restart::RestartAdmission>, mut work_area: work_area::WorkArea, contextual_targets: actions::ContextualTestTargets, window: &mut Window, cx: &mut Context<Self>) -> Self {
        work_area.restore(window);
        let bounds_subscription = Some(cx.observe_window_bounds(window, |view, window, _| {
            view.work_area.capture(window);
        }));
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(
            Arc::new(RadialDocument::default()), "",
        ));
        session.require_authoritative_snapshot();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Launcher query"));
        let radius = cx.new(|cx| InputState::new(window, cx).placeholder("Ring radius"));
        let style_input = cx.new(|cx| InputState::new(window, cx).placeholder("Style value"));
        let simple_input = cx.new(|cx| InputState::new(window, cx).placeholder("Accent #RRGGBB"));
        let tree_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter menus and cells"));
        cx.subscribe_in(&tree_filter, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        }).detach();
        let bulk_input = cx.new(|cx| InputState::new(window, cx).placeholder("Bulk value"));
        let item_input_text = cx.new(|cx| InputState::new(window, cx).placeholder("Shortcut or hotstring"));
        let cell_media_text = cx.new(|cx| InputState::new(window, cx).placeholder("Cell tooltip or icon value"));
        for input in [&name, &query, &radius, &style_input, &simple_input, &bulk_input, &item_input_text] {
            cx.subscribe_in(input, window, |view, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { view.retire_test_authority(); }
            }).detach();
        }
        let item_input_focus = cx.focus_handle();
        let designer_focus = cx.focus_handle();
        let skins = skins || work_area.preferences.show_skins;
        Self { root, client, session, name, name_receipt: None, property_receipt: None, query, radius, execute_first: false, prompt_close: false, delete_target: None, skins, retired: false, status: None, style_input, simple_input, style_field: None, style_widgets: Default::default(), style_picker: None, style_resource_token: None, font_catalog_requested: false, packages: Default::default(), preview: Default::default(), gallery: Default::default(), action_picker: None, test_authority: None, contextual_targets, tree_filter, bulk_input, bulk_field: None, bulk_input_scope: None, bulk_picker_token: None, item_input: None, cell_media_text, cell_media_edit: None, trigger_input: None, item_input_text, item_input_focus, designer_focus, admission, work_area, bounds_subscription }
    }

    fn send(&mut self, request: Result<authoring::AuthoringRequest, authoring::AuthoringError>) {
        self.retire_test_authority();
        match request {
            Ok(request) => {
                let pending = self.session.pending_request.or(self.session.pending_native_preview);
                if let Err(error) = self.client.send(request) {
                    if let Some(pending) = pending {
                        self.session.reconcile_request_delivery_failure(pending, format!("{error:?}"));
                    }
                }
            }
            Err(error) => self.status = Some(format!("{error:?}")),
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.client.acquire_resources(self.session.editor_session());
        let request = self.session.request_snapshot();
        self.send(request);
        cx.notify();
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        if self.retired { return false; }
        if let Some(error) = self.work_area.flush_if_due() { self.status = Some(error); cx.notify(); }
        let mut changed = false;
        self.gallery_reply(cx);
        while let Some(reply) = self.client.try_recv() {
            self.retire_test_authority();
            // Preserve an in-progress local name edit before an external publication
            // reconciles the selection and advances the draft generation.
            self.apply_name(cx);
            let receipt = self.package_reply_receipt(&reply);
            let accepted = self.session.accept_reply(reply);
            changed |= accepted;
            if accepted { self.finish_package_reply(receipt, cx); }
        }
        changed |= self.retire_stale_action_picker();
        if !self.font_catalog_requested && self.appearance_available(cx) {
            if let Some(_permit) = self.admission.admit() {
                self.font_catalog_requested = true;
                let request = self.session.request_font_catalog();
                self.send(request);
            }
        }
        if changed {
            let _ = self.root.update(cx, |root, cx| root.refresh_hotkey_directory(cx));
            cx.notify();
        }
        self.poll_preview(cx);
        self.poll_native_preview(cx);
        !self.retired && (!self.session.is_closed() || self.style_picker.is_some() || self.native_preview_active())
    }

    fn retire(&mut self, cx: &mut Context<Self>) {
        self.retire_test_authority();
        if self.retired { return; }
        if let Some(error) = self.work_area.flush() {
            if let Some(root) = self.root.upgrade() {
                root.update(cx, |root, _| root.launcher_search_error = Some(error));
            }
        }
        self.bounds_subscription = None;
        self.retire_embedded_preview();
        self.gallery.retire();
        self.action_picker = None;
        self.retired = true;
        self.stop_package_audition();
        self.client.release_resources(self.session.editor_session());
        if let Some(root) = self.root.upgrade() {
            root.update(cx, |root, cx| {
                root.radial_designer = None;
                cx.notify();
            });
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_test_authority();
        self.work_area.capture(window);
        if self.trigger_input.is_some() {
            self.cancel_trigger_input(window, cx);
            return;
        }
        if self.item_input.take().is_some() {
            self.designer_focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.action_picker = None;
        if self.native_preview_active() {
            self.close_after_native_preview(cx);
            self.status = Some("Stopping native preview before closing.".into());
            return;
        }
        if self.style_picker.is_some() {
            self.status = Some("Wait for the media picker to finish.".into());
            cx.notify();
            return;
        }
        self.retire_embedded_preview();
        if !self.apply_name(cx) { return; }
        match self.session.close_decision() {
            CloseDecision::AwaitingRequest => self.status = Some("Wait for the current operation to finish.".into()),
            CloseDecision::PromptDirty => self.prompt_close = true,
            CloseDecision::CloseClean => self.discard_close(window, cx),
        }
        cx.notify();
    }

    fn discard_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.work_area.capture(window);
        if self.session.pending_request.is_some() || self.style_picker.is_some() || self.native_preview_active() { return; }
        match self.session.request_commit(CommitDisposition::RevertAppliedAndClose) {
            Err(authoring::AuthoringError::NothingToRevert) => {
                self.retire(cx);
                window.remove_window();
            }
            request => {
                self.prompt_close = false;
                self.send(request);
            }
        }
    }

    fn select(&mut self, selection: StableSelection, name: String, skins: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.apply_name(cx) { return; }
        self.retire_test_authority();
        self.session.select(Some(selection));
        self.cell_media_edit = None;
        self.style_field = None;
        self.style_widgets = Default::default();
        self.bulk_field = None;
        self.bulk_input_scope = None;
        self.skins = skins;
        let name = match self.session.selection.as_ref() {
            Some(StableSelection::Menu(id)) => self.session.draft.menus.iter().find(|menu| &menu.id == id).map(|menu| menu.name.clone()),
            Some(StableSelection::Cell { menu_id, ring_id, cell_id }) => self.session.draft.menus.iter()
                .find(|menu| &menu.id == menu_id).and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id)).map(|cell| cell.label.clone()),
            _ => None,
        }.unwrap_or(name);
        self.name_receipt = self.session.selection.clone().map(|selection| (selection, self.session.generation));
        self.name.update(cx, |input, cx| input.set_value(name, window, cx));
        self.refresh_property_fields(window, cx);
        cx.notify();
    }

    fn refresh_property_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.property_receipt = self.session.selection.clone().map(|selection| (selection, self.session.generation));
        let query = match self.session.selection.as_ref() {
            Some(StableSelection::Cell { menu_id, ring_id, cell_id }) => self.session.draft.menus.iter()
                .find(|menu| &menu.id == menu_id).and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id))
                .and_then(|cell| match &cell.content {
                    CellContent::Action { binding: ActionBinding::LauncherQuery { query, mode } } => Some((query.clone(), *mode)),
                    _ => None,
                }),
            _ => None,
        };
        let (query, mode) = query.unwrap_or_default();
        self.execute_first = mode == QueryRunMode::ExecuteFirst;
        self.query.update(cx, |input, cx| input.set_value(query, window, cx));
        let radius = match self.session.selection.as_ref() {
            Some(StableSelection::Ring { menu_id, ring_id }) => self.session.draft.menus.iter()
                .find(|menu| &menu.id == menu_id).and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .map(|ring| ring.radius.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        self.radius.update(cx, |input, cx| input.set_value(radius, window, cx));
    }

    fn properties_current(&self) -> bool {
        name_receipt_current(&self.session, self.property_receipt.as_ref())
    }

    fn update_document(&mut self, document: RadialDocument) {
        self.retire_test_authority();
        match multi_launcher::radial::validation::validate(&document) {
            Ok(()) => self.status = self.session.replace_document_atomic(document).err().map(|error| format!("{error:?}")),
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn commit(&mut self, disposition: CommitDisposition, cx: &mut Context<Self>) {
        if self.native_preview_active() {
            self.stop_native_preview(cx);
            self.status = Some("Stop the native preview before applying or saving.".into());
            return;
        }
        if self.style_picker.is_some() {
            self.status = Some("Wait for the media picker to finish.".into());
            cx.notify();
            return;
        }
        if !self.apply_name(cx) { return; }
        let request = self.session.request_commit(disposition);
        self.send(request);
        cx.notify();
    }

    fn apply_name(&mut self, cx: &mut Context<Self>) -> bool {
        if !name_receipt_current(&self.session, self.name_receipt.as_ref()) {
            return true;
        }
        let name = self.name.read(cx).value().to_string();
        let current = match self.session.selection.as_ref() {
            Some(StableSelection::Menu(id)) => self.session.draft.menus.iter().find(|menu| &menu.id == id).map(|menu| &menu.name),
            Some(StableSelection::Skin(id)) => self.session.draft.skins.iter().find(|skin| &skin.id == id).map(|skin| &skin.name),
            Some(StableSelection::Cell { menu_id, ring_id, cell_id }) => self.session.draft.menus.iter()
                .find(|menu| &menu.id == menu_id).and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id)).map(|cell| &cell.label),
            _ => None,
        };
        if current.is_none_or(|current| current == &name) { return true; }
        self.retire_test_authority();
        let result = match self.session.selection.clone() {
            Some(StableSelection::Menu(id)) => authoring::menu::rename_menu(&mut self.session, id, name, EditPhase::End).map_err(|error| format!("{error:?}")),
            Some(StableSelection::Skin(id)) => authoring::skin::rename_skin(&mut self.session, &id, name, EditPhase::End),
            Some(StableSelection::Cell { menu_id, ring_id, cell_id }) => authoring::menu::set_cell_label(
                &mut self.session, &menu_id, &ring_id, &cell_id, name, EditPhase::End,
            ).map_err(|error| format!("{error:?}")),
            _ => return true,
        };
        let success = result.is_ok();
        if success {
            self.name_receipt = self.session.selection.clone().map(|selection| (selection, self.session.generation));
        }
        self.status = result.err();
        cx.notify();
        success
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some((target, generation)) = self.delete_target.take() else { return; };
        if !delete_target_current(&self.session, &target, generation) {
            self.status = Some("Selection changed. Review the selection before deleting.".into());
            cx.notify();
            return;
        }
        self.retire_test_authority();
        let result = match target {
            StableSelection::Menu(id) => authoring::menu::delete_menu(&mut self.session, &id),
            StableSelection::Ring { menu_id, ring_id } => authoring::menu::delete_ring(&mut self.session, &menu_id, &ring_id),
            StableSelection::Cell { menu_id, ring_id, cell_id } => authoring::menu::delete_cell(&mut self.session, &menu_id, &ring_id, &cell_id),
            _ => return,
        };
        self.status = result.err().map(|error| format!("{error:?}"));
        cx.notify();
    }
}

fn delete_target_current(session: &RadialAuthoringSession, target: &StableSelection, generation: authoring::DraftGeneration) -> bool {
    session.selection.as_ref() == Some(target) && session.generation == generation && session.pending_request.is_none()
}

fn name_receipt_current(session: &RadialAuthoringSession, receipt: Option<&(StableSelection, authoring::DraftGeneration)>) -> bool {
    receipt.is_some_and(|(selection, generation)| {
        session.selection.as_ref() == Some(selection) && session.generation == *generation
    })
}

impl Render for Designer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_test_authority_if_changed(cx);
        if !self.session.is_initial_snapshot_pending() {
            if self.skins && !matches!(self.session.selection, Some(StableSelection::Skin(_))) {
                self.retire_test_authority();
                let skin = self.session.draft.skins.first().map(|skin| StableSelection::Skin(skin.id.clone()));
                self.session.select(skin);
            } else if !self.skins && matches!(self.session.selection, Some(StableSelection::Skin(_))) {
                self.retire_test_authority();
                let menu = self.gallery.destination().and_then(|destination| self.session.draft.menus.iter()
                    .find(|menu| menu.id == destination)
                    .map(|menu| StableSelection::Menu(menu.id.clone())));
                self.session.select(menu);
            }
        }
        if !self.session.is_initial_snapshot_pending() {
            self.synchronize_gallery(window.scale_factor(), cx);
        }
        let receipt = self.session.selection.clone().map(|selection| (selection, self.session.generation));
        if self.name_receipt != receipt {
            let name = match self.session.selection.as_ref() {
                Some(StableSelection::Menu(id)) => self.session.draft.menus.iter().find(|menu| &menu.id == id).map(|menu| menu.name.clone()),
                Some(StableSelection::Skin(id)) => self.session.draft.skins.iter().find(|skin| &skin.id == id).map(|skin| skin.name.clone()),
                Some(StableSelection::Cell { menu_id, ring_id, cell_id }) => self.session.draft.menus.iter()
                    .find(|menu| &menu.id == menu_id).and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                    .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id)).map(|cell| cell.label.clone()),
                _ => None,
            }.unwrap_or_default();
            self.name.update(cx, |input, cx| input.set_value(name, window, cx));
            self.name_receipt = receipt;
        }
        if self.property_receipt != self.session.selection.clone().map(|selection| (selection, self.session.generation)) {
            self.refresh_property_fields(window, cx);
        }
        self.sync_bulk_input(window, cx);
        if self.trigger_input.is_some() {
            let focus = self.item_input_focus.clone();
            return div().id("radial-trigger-editor").size_full().flex().flex_col().gap_2().p_3()
                .track_focus(&self.item_input_focus)
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if focus.contains_focused(window, cx) && event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default() && !event.is_held {
                        window.prevent_default();
                        cx.stop_propagation();
                        view.cancel_trigger_input(window, cx);
                    }
                }))
                .child(self.trigger_input_panel(cx))
                .when_some(self.status.clone(), |panel, status| panel.child(Label::new(status)))
                .into_any_element();
        }
        if self.item_input.is_some() {
            let focus = self.item_input_focus.clone();
            return div().id("radial-designer").size_full().flex().flex_col().gap_2().p_3()
                .track_focus(&self.item_input_focus)
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if !focus.contains_focused(window, cx) || event.keystroke.modifiers != Modifiers::default() { return; }
                    if event.keystroke.key == "escape" && !event.is_held {
                        window.prevent_default();
                        cx.stop_propagation();
                        view.cancel_item_input(window, cx);
                    }
                }))
                .child(self.item_input_panel(cx))
                .when_some(self.status.clone(), |panel, status| panel.child(Label::new(status)))
                .into_any_element();
        }
        let ready = !self.session.is_initial_snapshot_pending() && self.session.pending_request.is_none() && self.style_picker.is_none() && self.action_picker.is_none() && self.item_input.is_none() && !self.admission.is_fenced() && !self.native_preview_active();
        let show_inspector = self.work_area.preferences.inspector_visible
            && self.work_area.preferences.active_mode == multi_launcher::settings::RadialDesignerMode::Design;
        let mut panel = div().id("radial-designer").size_full().flex().flex_col().gap_2().p_3().track_focus(&self.designer_focus)
            .child(Label::new("Radial Designer"))
            .child(div().flex().gap_2()
                .child(Button::new("menus").label("Menus").disabled(!self.layout_switch_allowed()).on_click(cx.listener(|view, _, _, cx| { if view.layout_switch_allowed() && view.apply_name(cx) { view.skins = false; view.work_area.preferences.show_skins = false; view.work_area.changed(); cx.notify(); } })))
                .child(Button::new("skins").label("Skins").disabled(!self.layout_switch_allowed()).on_click(cx.listener(|view, _, _, cx| { if view.layout_switch_allowed() && view.apply_name(cx) { view.skins = true; view.work_area.preferences.show_skins = true; view.work_area.changed(); cx.notify(); } }))));
        panel = panel.child(self.work_area_controls(cx));
        let mut tree = div().id("radial-designer-tree").overflow_y_scroll().flex().flex_col().gap_1();
        if ready && !self.skins {
            tree = tree.child(Input::new(&self.tree_filter).aria_label("Filter menus and cells"))
                .child(Button::new("clear-tree-filter").label("Clear filter").on_click(cx.listener(|view, _, window, cx| {
                    view.tree_filter.update(cx, |input, cx| input.set_value("", window, cx));
                    cx.notify();
                })));
            let filter = self.tree_filter.read(cx).value().to_string().to_lowercase();
            if !filter.trim().is_empty() {
                tree = tree.child(Label::new("Search results"));
                for (selection, label) in tree::search_hits(&self.session.draft, &filter) {
                    let generation = self.session.generation;
                    let query = filter.clone();
                    tree = tree.child(Button::new(format!("designer-search-{selection:?}")).label(label.clone())
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            if view.session.generation != generation || view.tree_filter.read(cx).value().to_string().to_lowercase() != query { return; }
                            match selection.clone() {
                                StableSelection::Cell { menu_id, ring_id, cell_id } => view.select_cell(menu_id, ring_id, cell_id, label.clone(), event, window, cx),
                                other => view.select(other, label.clone(), false, window, cx),
                            }
                            view.tree_filter.update(cx, |input, cx| input.set_value("", window, cx));
                            cx.notify();
                        })));
                }
            }
            for menu in &self.session.draft.menus {
                if !tree::menu_matches(menu, &filter) { continue; }
                let id = menu.id.clone();
                let name = menu.name.clone();
                let label = name.clone();
                tree = tree.child(Button::new(format!("menu-{}", id.as_str())).label(label)
                    .on_click(cx.listener(move |view, _, window, cx| view.select(StableSelection::Menu(id.clone()), name.clone(), false, window, cx))));
                for ring in &menu.rings {
                    let menu_id = menu.id.clone();
                    let ring_id = ring.id.clone();
                    let ring_name = format!("Ring {} · radius {:.0}", ring.id.as_str(), ring.radius);
                    tree = tree.child(Button::new(format!("ring-{}-{}", menu_id.as_str(), ring_id.as_str())).label(ring_name.clone())
                        .on_click(cx.listener(move |view, _, window, cx| view.select(StableSelection::Ring {
                            menu_id: menu_id.clone(), ring_id: ring_id.clone(),
                        }, ring_name.clone(), false, window, cx))));
                    for cell in &ring.cells {
                        if !tree::cell_matches(menu, ring, cell, &filter) { continue; }
                        let menu_id = menu.id.clone();
                        let ring_id = ring.id.clone();
                        let cell_id = cell.id.clone();
                        let name = cell.label.clone();
                        let target = authoring::AuthoredCellTarget { menu_id: menu_id.clone(), ring_id: ring_id.clone(), cell_id: cell_id.clone() };
                        let marker = tree::cell_marker(self.session.selection.as_ref(), &target);
                        let label = format!("    {marker}{name}");
                        tree = tree.child(Button::new(format!("cell-{}-{}-{}", menu_id.as_str(), ring_id.as_str(), cell_id.as_str())).label(label)
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                view.select_cell(menu_id.clone(), ring_id.clone(), cell_id.clone(), name.clone(), event, window, cx);
                            })));
                    }
                }
            }
        } else if ready {
            for skin in &self.session.draft.skins {
                let id = skin.id.clone();
                let name = skin.name.clone();
                tree = tree.child(Button::new(format!("skin-{}", id.as_str())).label(name.clone())
                    .on_click(cx.listener(move |view, _, window, cx| view.select(StableSelection::Skin(id.clone()), name.clone(), true, window, cx))));
            }
        }
        let header = panel;
        let tree = self.work_area.preferences.tree_visible.then(|| tree.w(px(self.work_area.preferences.tree_width)).flex_shrink_0());
        let mut panel = div().id("designer-properties").overflow_y_scroll().flex().flex_col().gap_2();
        if ready && self.skins && show_inspector {
            panel = panel.child(self.section_toggle("Appearance", cx));
            if self.work_area.section_open("Appearance") { panel = panel.child(self.appearance_panel(window, cx)); }
        }
        if ready && !self.skins {
            panel = panel.child(self.trigger_list(cx));
            let menu_id = match self.session.selection.as_ref() {
                Some(StableSelection::Menu(id)) => Some(id),
                Some(StableSelection::Ring { menu_id, .. } | StableSelection::Cell { menu_id, .. }) => Some(menu_id),
                Some(StableSelection::CellSet(cells)) => Some(&cells.primary.menu_id),
                _ => None,
            };
            if let Some(menu) = menu_id.and_then(|id| self.session.draft.menus.iter().find(|menu| &menu.id == id)) {
                panel = panel.child(self.skin_assignment(menu.id.clone(), cx));
                let extent = menu.rings.iter().map(|ring| ring.radius + ring.cell_radius).fold(1.0_f32, f32::max);
                let scale = 112.0 / extent;
                let mut canvas = div().id("radial-menu-canvas").relative().w(px(250.)).h(px(250.)).border_1().rounded_full();
                for ring in &menu.rings {
                    for (index, cell) in ring.cells.iter().enumerate() {
                        let angle = ring.rotation_degrees.to_radians() + std::f32::consts::TAU * index as f32 / ring.cells.len().max(1) as f32;
                        let x = 125.0 + ring.radius * scale * angle.cos();
                        let y = 125.0 + ring.radius * scale * angle.sin();
                        let menu_id = menu.id.clone();
                        let ring_id = ring.id.clone();
                        let cell_id = cell.id.clone();
                        let name = cell.label.clone();
                        let target = authoring::AuthoredCellTarget { menu_id: menu_id.clone(), ring_id: ring_id.clone(), cell_id: cell_id.clone() };
                        let marker = tree::cell_marker(self.session.selection.as_ref(), &target);
                        let label = format!("{marker}{name}");
                        canvas = canvas.child(div().absolute().left(px(x - 22.)).top(px(y - 12.))
                            .child(Button::new(format!("canvas-{}-{}", ring_id.as_str(), cell_id.as_str())).small().label(label)
                                .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                    view.select_cell(menu_id.clone(), ring_id.clone(), cell_id.clone(), name.clone(), event, window, cx);
                                }))));
                    }
                }
                panel = panel.child(canvas);
            }
            if matches!(self.session.selection, Some(StableSelection::CellSet(_))) {
                panel = panel.child(self.bulk_panel(cx));
            }
            if show_inspector {
                panel = panel.child(self.section_toggle("Appearance", cx));
                if self.work_area.section_open("Appearance") { panel = panel.child(self.appearance_panel(window, cx)); }
                panel = panel.child(self.item_input_list(cx));
                panel = panel.child(self.cell_media_panel(cx));
            }
            if show_inspector && !matches!(self.session.selection, Some(StableSelection::CellSet(_))) {
                panel = panel.child(Input::new(&self.name).aria_label("Selected name or cell label"))
                    .child(Button::new("apply-name").label("Update name").on_click(cx.listener(|view, _, _, cx| { view.apply_name(cx); })));
            }
            if let Some(StableSelection::Menu(id)) = self.session.selection.clone() {
                for (index, (label, mode)) in [
                    ("Sticky click", InteractionMode::StickyClick),
                    ("Release to select", InteractionMode::ReleaseToSelect),
                    ("Hold and click", InteractionMode::HoldAndClick),
                ].into_iter().enumerate() {
                    let id = id.clone();
                    panel = panel.child(Button::new(("interaction", index)).label(label).on_click(cx.listener(move |view, _, _, cx| {
                        if !view.apply_name(cx) { return; }
                        let mut document = (*view.session.draft).clone();
                        if let Some(menu) = document.menus.iter_mut().find(|menu| menu.id == id) {
                            menu.interaction = mode;
                            view.update_document(document);
                        }
                        cx.notify();
                    })));
                }
                for (index, (label, layout)) in [("Circular cells", LayoutKind::CircularCells), ("Wedges", LayoutKind::Wedges)].into_iter().enumerate() {
                    let id = id.clone();
                    panel = panel.child(Button::new(("layout", index)).label(label).on_click(cx.listener(move |view, _, _, cx| {
                        if !view.apply_name(cx) { return; }
                        let mut document = (*view.session.draft).clone();
                        if let Some(menu) = document.menus.iter_mut().find(|menu| menu.id == id) {
                            menu.layout = layout;
                            view.update_document(document);
                        }
                        cx.notify();
                    })));
                }
                for (index, (label, presentation)) in [("Cascade", SubmenuPresentation::Cascade), ("Same center", SubmenuPresentation::SameCenter)].into_iter().enumerate() {
                    let id = id.clone();
                    panel = panel.child(Button::new(("submenu-presentation", index)).label(label).on_click(cx.listener(move |view, _, _, cx| {
                        if !view.apply_name(cx) { return; }
                        let mut document = (*view.session.draft).clone();
                        if let Some(menu) = document.menus.iter_mut().find(|menu| menu.id == id) {
                            menu.submenu_presentation = presentation;
                            view.update_document(document);
                        }
                        cx.notify();
                    })));
                }
                panel = panel.child(Button::new("add-ring").label("Add ring").on_click(cx.listener(move |view, _, _, cx| {
                    if !view.apply_name(cx) { return; }
                    view.retire_test_authority();
                    view.status = authoring::menu::add_ring(&mut view.session, &id).err().map(|error| format!("{error:?}"));
                    cx.notify();
                })));
            }
            if let Some(StableSelection::Ring { menu_id, ring_id }) = self.session.selection.clone() {
                let radius_menu = menu_id.clone();
                let radius_ring = ring_id.clone();
                panel = panel.child(Input::new(&self.radius).aria_label("Ring radius"))
                    .child(Button::new("set-radius").label("Update radius").on_click(cx.listener(move |view, _, _, cx| {
                        if !view.properties_current() || !matches!(&view.session.selection, Some(StableSelection::Ring { menu_id, ring_id }) if menu_id == &radius_menu && ring_id == &radius_ring) { return; }
                        if !view.apply_name(cx) { return; }
                        let radius = view.radius.read(cx).value().trim().parse::<f32>();
                        match radius {
                            Ok(radius) if radius.is_finite() => {
                                let mut document = (*view.session.draft).clone();
                                if let Some(ring) = document.menus.iter_mut().find(|menu| menu.id == radius_menu)
                                    .and_then(|menu| menu.rings.iter_mut().find(|ring| ring.id == radius_ring)) {
                                    ring.radius = radius;
                                    view.update_document(document);
                                }
                            }
                            _ => view.status = Some("Enter a finite radius.".into()),
                        }
                        cx.notify();
                    })));
                panel = panel.child(Button::new("add-spacer").label("Add spacer").on_click(cx.listener(move |view, _, _, cx| {
                    if !view.apply_name(cx) { return; }
                    view.retire_test_authority();
                    view.status = authoring::menu::add_spacer(&mut view.session, &menu_id, &ring_id).err().map(|error| format!("{error:?}"));
                    cx.notify();
                })));
            }
            if let Some(StableSelection::Cell { menu_id, ring_id, cell_id }) = self.session.selection.clone() {
                let query_menu = menu_id.clone();
                let query_ring = ring_id.clone();
                let query_cell = cell_id.clone();
                let mode_target = StableSelection::Cell { menu_id: menu_id.clone(), ring_id: ring_id.clone(), cell_id: cell_id.clone() };
                panel = panel.child(Input::new(&self.query).aria_label("Launcher query"))
                    .child(Button::new("query-mode").label(if self.execute_first { "Execute first result" } else { "Open launcher" })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.properties_current() && view.session.selection.as_ref() == Some(&mode_target) {
                                view.retire_test_authority();
                                view.execute_first = !view.execute_first;
                                cx.notify();
                            }
                        })))
                    .child(Button::new("set-query").label("Set launcher query action").on_click(cx.listener(move |view, _, _, cx| {
                        if !view.properties_current() || !matches!(&view.session.selection, Some(StableSelection::Cell { menu_id, ring_id, cell_id }) if menu_id == &query_menu && ring_id == &query_ring && cell_id == &query_cell) { return; }
                        if !view.apply_name(cx) { return; }
                        let query = view.query.read(cx).value().to_string();
                        let mode = if view.execute_first { QueryRunMode::ExecuteFirst } else { QueryRunMode::OpenLauncher };
                        let content = CellContent::Action { binding: ActionBinding::LauncherQuery { query, mode } };
                        view.retire_test_authority();
                        view.status = authoring::menu::set_cell_content(&mut view.session, &query_menu, &query_ring, &query_cell, content)
                            .err().map(|error| format!("{error:?}"));
                        cx.notify();
                    })));
                let choices = [
                    ("Spacer", CellContent::Spacer),
                    ("Back", CellContent::Control { control: Control::Back }),
                    ("Close", CellContent::Control { control: Control::Close }),
                    ("Favorites", CellContent::Dynamic { source: DynamicSource::Favorites }),
                    ("Recent items", CellContent::Dynamic { source: DynamicSource::RecentItems }),
                    ("Clipboard", CellContent::Dynamic { source: DynamicSource::Clipboard }),
                    ("Snippets", CellContent::Dynamic { source: DynamicSource::Snippets }),
                    ("Notes", CellContent::Dynamic { source: DynamicSource::Notes }),
                    ("Windows", CellContent::Dynamic { source: DynamicSource::Windows }),
                    ("Macros", CellContent::Dynamic { source: DynamicSource::Macros }),
                    ("Applications", CellContent::Dynamic { source: DynamicSource::Applications }),
                    ("Dashboard", CellContent::Dynamic { source: DynamicSource::Dashboard }),
                ];
                let mut content = div().id("radial-cell-content").flex().flex_wrap().gap_1().child(Label::new("Set cell content"));
                for (index, (label, value)) in choices.into_iter().enumerate() {
                    let menu_id = menu_id.clone();
                    let ring_id = ring_id.clone();
                    let cell_id = cell_id.clone();
                    content = content.child(Button::new(("content", index)).label(label).on_click(cx.listener(move |view, _, _, cx| {
                        if !view.apply_name(cx) { return; }
                        view.retire_test_authority();
                        view.status = authoring::menu::set_cell_content(&mut view.session, &menu_id, &ring_id, &cell_id, value.clone())
                            .err().map(|error| format!("{error:?}"));
                        cx.notify();
                    })));
                }
                for child in &self.session.draft.menus {
                    if child.id == menu_id { continue; }
                    let child_id = child.id.clone();
                    let menu_id = menu_id.clone();
                    let ring_id = ring_id.clone();
                    let cell_id = cell_id.clone();
                    content = content.child(Button::new(format!("link-{}", child_id.as_str())).label(format!("Submenu: {}", child.name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.apply_name(cx) { return; }
                            view.retire_test_authority();
                            view.status = authoring::menu::link_existing_submenu(&mut view.session, &menu_id, &ring_id, &cell_id, &child_id)
                                .err().map(|error| format!("{error:?}"));
                            cx.notify();
                        })));
                }
                panel = panel.child(content);
            }
            if matches!(self.session.selection, Some(StableSelection::Menu(_) | StableSelection::Ring { .. } | StableSelection::Cell { .. })) {
                panel = panel.child(Button::new("delete-selection").label("Delete selected").on_click(cx.listener(|view, _, _, cx| {
                    if !view.apply_name(cx) { return; }
                    if let Some(target) = view.session.selection.clone() {
                        view.retire_test_authority();
                        view.delete_target = Some((target, view.session.generation));
                    }
                    cx.notify();
                })));
            }
            if self.delete_target.is_some() {
                panel = panel.child(Label::new("Delete the selected item?"))
                    .child(Button::new("confirm-delete").label("Delete").on_click(cx.listener(|view, _, _, cx| view.delete_selected(cx))))
                    .child(Button::new("cancel-delete").label("Cancel").on_click(cx.listener(|view, _, _, cx| { view.delete_target = None; cx.notify(); })));
            }
        }
        if ready && !self.skins {
            panel = panel.child(Button::new("new-menu").label("New menu").on_click(cx.listener(|view, _, window, cx| {
                if !view.apply_name(cx) { return; }
                view.retire_test_authority();
                match authoring::menu::create_menu(&mut view.session, "menu", "New menu") {
                    Ok(id) => view.select(StableSelection::Menu(id), "New menu".into(), false, window, cx),
                    Err(error) => view.status = Some(format!("{error:?}")),
                }
                cx.notify();
            })));
        }
        if ready && show_inspector {
            panel = panel.child(self.section_toggle("Resources", cx));
            if self.work_area.section_open("Resources") { panel = panel.child(self.gallery_panel(cx)).child(self.simple_appearance_panel(cx)); }
        }
        if ready && show_inspector { panel = panel.child(self.package_panel(cx)); }
        panel = panel.child(self.action_picker_panel(ready, cx));
        let panel = if show_inspector {
            panel.w(px(self.work_area.preferences.inspector_width)).flex_shrink_0()
        } else { panel };
        let mut panel = div().flex().flex_col().flex_1().min_h_0().gap_2().child(div().flex().flex_1().min_h_0().gap_2()
            .when_some(tree, |row, tree| row.child(tree))
            .when(show_inspector, |row| row.child(panel))
            .when(!show_inspector && self.work_area.preferences.active_mode == multi_launcher::settings::RadialDesignerMode::Design, |row| row.child(div().child(Label::new("Show Inspector to edit the selected item.")))));
        panel = panel.child(self.section_toggle("Preview", cx));
        if self.work_area.section_open("Preview") {
            panel = panel.child(self.preview_panel(ready, (window.viewport_size().width.as_f32(), window.viewport_size().height.as_f32()), cx));
        }
        if self.package_review_pending() {
            panel = panel.child(Button::new("cancel-package-review").label("Cancel import preview")
                .on_click(cx.listener(|view, _, _, cx| view.cancel_package_review(cx))));
        }
        panel = panel.child(div().flex().gap_2()
            .child(Button::new("undo").label("Undo").disabled(!ready).on_click(cx.listener(|view, _, _, cx| { if view.apply_name(cx) { view.retire_test_authority(); view.session.undo(); cx.notify(); } })))
            .child(Button::new("redo").label("Redo").disabled(!ready).on_click(cx.listener(|view, _, _, cx| { if view.apply_name(cx) { view.retire_test_authority(); view.session.redo(); cx.notify(); } })))
            .child(Button::new("apply").label("Apply").disabled(!ready).on_click(cx.listener(|view, _, _, cx| view.commit(CommitDisposition::Apply, cx))))
            .child(Button::new("save").label("Save").disabled(!ready).on_click(cx.listener(|view, _, _, cx| view.commit(CommitDisposition::Save, cx))))
            .child(Button::new("close").label("Close").on_click(cx.listener(|view, _, window, cx| view.close(window, cx)))));
        if self.prompt_close {
            panel = panel.child(Label::new("Save changes before closing?"))
                .child(Button::new("save-close").label("Save").disabled(!ready).on_click(cx.listener(|view, _, _, cx| view.commit(CommitDisposition::Save, cx))))
                .child(Button::new("discard-close").label("Discard").disabled(!ready).on_click(cx.listener(|view, _, window, cx| {
                    view.discard_close(window, cx);
                })))
                .child(Button::new("cancel-close").label("Cancel").on_click(cx.listener(|view, _, _, cx| { view.prompt_close = false; cx.notify(); })));
        }
        if self.session.conflict.is_some() {
            panel = panel.child(Label::new("Radial configuration changed externally."));
            for (label, resolution) in [("Reload", ConflictResolution::Reload), ("Rebase", ConflictResolution::Rebase)] {
                panel = panel.child(Button::new(label).label(label).on_click(cx.listener(move |view, _, _, cx| {
                    if !view.apply_name(cx) { return; }
                    view.retire_test_authority();
                    view.status = view.session.resolve_conflict(resolution).err().map(|error| format!("{error:?}"));
                    cx.notify();
                })));
            }
        }
        if let Some(status) = self.session.last_error.as_ref().or(self.status.as_ref()) {
            panel = panel.child(Label::new(status.clone()));
        }
        header.child(panel).into_any_element()
    }
}

impl RootWindow {
    pub(super) fn open_radial_designer(&mut self, skins: bool, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() { return; }
        if let Some((host, view)) = self.radial_designer.clone() {
            if host.update(cx, |_, window, _| window.activate_window()).is_ok() {
                view.update(cx, |view, cx| {
                    if view.layout_switch_allowed() && view.apply_name(cx) { view.skins = skins; view.work_area.preferences.show_skins = skins; view.work_area.changed(); cx.notify(); }
                });
                return;
            }
            self.radial_designer = None;
        }
        let Some(client) = multi_launcher::gui::radial_authoring_client() else {
            self.launcher_search_error = Some("Radial authoring service is unavailable.".into());
            cx.notify();
            return;
        };
        let root = cx.weak_entity();
        let contextual_targets = actions::ContextualTestTargets::capture(self.radial_runtime.designer_last_external());
        let admission = self.restart_admission.clone();
        let work_area = work_area::WorkArea::load(self.settings_path.clone());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(work_area.preferences.window_size.0), px(work_area.preferences.window_size.1)), cx)),
            window_min_size: Some(size(px(520.), px(380.))),
            titlebar: Some(TitlebarOptions { title: Some("Radial Designer".into()), ..Default::default() }),
            ..Default::default()
        };
        let opened = crate::gpui_frontend::open_ordinary_window(options, cx, move |window, app| {
            let view = app.new(|cx| Designer::new(root, client, skins, admission, work_area, contextual_targets, window, cx));
            let close_view = view.downgrade();
            window.on_window_should_close(app, move |window, app| {
                let Some(view) = close_view.upgrade() else { return true; };
                view.update(app, |view, _| view.retire_test_authority());
                window.defer(app, move |window, app| {
                    view.update(app, |view, cx| view.close(window, cx));
                });
                false
            });
            view
        });
        match opened {
            Ok((handle, view)) => {
                let host: AnyWindowHandle = handle.into();
                self.radial_designer = Some((host, view.clone()));
                view.update(cx, |view, cx| view.start(cx));
                let owner = view.downgrade();
                cx.spawn(async move |_, cx| {
                    loop {
                        cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                        let Some(view) = owner.upgrade() else { break; };
                        let keep = view.update(cx, |view, cx| view.poll(cx));
                        if !keep {
                            view.update(cx, |view, cx| view.retire(cx));
                            let _ = host.update(cx, |_, window, _| window.remove_window());
                            break;
                        }
                    }
                }).detach();
            }
            Err(error) => {
                self.launcher_search_error = Some(format!("Could not open Radial Designer: {error}"));
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn property_buffers_expire_on_selection_change_and_undo() {
        let document = Arc::new(RadialDocument::starter());
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let cell = StableSelection::Cell {
            menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[0].id.clone(),
        };
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(document.clone(), "fixture"));
        session.select(Some(cell.clone()));
        let receipt = (cell, session.generation);
        assert!(name_receipt_current(&session, Some(&receipt)));
        session.select(Some(StableSelection::Ring { menu_id: menu.id.clone(), ring_id: ring.id.clone() }));
        assert!(!name_receipt_current(&session, Some(&receipt)));
        let ring_receipt = (session.selection.clone().unwrap(), session.generation);
        authoring::menu::rename_menu(&mut session, menu.id.clone(), "Edited".into(), EditPhase::End).unwrap();
        assert!(!name_receipt_current(&session, Some(&ring_receipt)));
        assert!(session.undo());
        assert!(!name_receipt_current(&session, Some(&ring_receipt)));
    }

    #[::core::prelude::v1::test]
    fn name_buffer_cannot_reapply_after_undo_or_creation() {
        let document = Arc::new(RadialDocument::starter());
        let original = document.menus[0].id.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(document, "fixture"));
        let selection = StableSelection::Menu(original.clone());
        session.select(Some(selection.clone()));
        let receipt = (selection, session.generation);
        assert!(name_receipt_current(&session, Some(&receipt)));
        authoring::menu::rename_menu(&mut session, original.clone(), "Edited".into(), EditPhase::End).unwrap();
        let edited = (StableSelection::Menu(original), session.generation);
        assert!(session.undo());
        assert!(!name_receipt_current(&session, Some(&edited)));
        let created = authoring::menu::create_menu(&mut session, "new", "New menu").unwrap();
        assert!(!name_receipt_current(&session, Some(&receipt)));
        assert_eq!(session.selection, Some(StableSelection::Menu(created.clone())));
        assert_eq!(session.draft.menus.iter().find(|menu| menu.id == created).unwrap().name, "New menu");
    }

    #[::core::prelude::v1::test]
    fn delete_confirmation_requires_the_same_selection_and_generation() {
        let document = Arc::new(RadialDocument::starter());
        let menu = document.menus[0].id.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(document, "fixture"));
        let target = StableSelection::Menu(menu);
        session.select(Some(target.clone()));
        let generation = session.generation;
        assert!(delete_target_current(&session, &target, generation));
        session.generation.0 += 1;
        assert!(!delete_target_current(&session, &target, generation));
        session.select(None);
        assert!(!delete_target_current(&session, &target, session.generation));
    }

    #[::core::prelude::v1::test]
    fn stale_snapshot_cannot_unlock_a_new_session() {
        let document = Arc::new(RadialDocument::starter());
        let snapshot = AuthoringSnapshot::new(document, "fixture");
        let mut old = RadialAuthoringSession::new(snapshot.clone());
        old.request_snapshot().unwrap();
        let pending = old.pending_request.unwrap();
        let mut current = RadialAuthoringSession::new(snapshot.clone());
        current.require_authoritative_snapshot();
        current.request_snapshot().unwrap();
        let reply = authoring::AuthoringReply::Snapshot {
            id: pending.id,
            generation: pending.generation,
            editor_session: pending.editor_session,
            snapshot,
        };
        assert!(!current.accept_reply(reply));
        assert!(current.is_initial_snapshot_pending());
    }
}
