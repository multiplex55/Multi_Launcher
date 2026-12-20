//! Catalog and typed action assignment for the selected radial target.
use super::*;
use multi_launcher::radial::model::{ClickGesture, TargetSelector};
use multi_launcher::radial::authoring::menu::{ActionInsertDestination, MenuActionSlot};
use multi_launcher::universal_actions::{
    ActionResolutionContext, ActionSafety, ActionSurface, PersistedActionCatalog,
    ActionTarget, ResolvedActionTarget, PersistedUniversalActionRef, UniversalActionRegistry,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Primary,
    Gesture(ClickGesture),
    Menu(MenuActionSlot),
}

#[derive(Clone)]
struct Row {
    label: String,
    target: String,
    group: String,
    description: String,
    disabled: Option<String>,
    destructive: bool,
    binding: Option<ActionBinding>,
}

fn catalog_rows(catalog: &PersistedActionCatalog) -> Vec<Row> {
    let registry = UniversalActionRegistry;
    let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
    let mut rows = Vec::new();
    for target in catalog.entries() {
        for action in registry.resolve(target, &context) {
            let presentation = action.effective_presentation(ActionSurface::RadialMenu);
            if !presentation.visible { continue; }
            let reference = action.target.persistent_ref().map(|target| PersistedUniversalActionRef {
                target: Some(target), action_id: action.id.clone(),
            });
            let disabled = action.availability.disabled_reason().map(str::to_owned)
                .or_else(|| reference.is_none().then(|| "This target cannot be saved".into()));
            rows.push(Row {
                label: presentation.label,
                target: format!("{} · {}", target.selected_action.label, target.selected_action.action),
                group: format!("{:?}", presentation.group),
                description: presentation.description.unwrap_or_default(),
                disabled, destructive: action.safety == ActionSafety::Destructive,
                binding: reference.map(|action| ActionBinding::Persisted { action }),
            });
        }
    }
    for (selector, title) in [
        (TargetSelector::CapturedForeground, "Captured foreground window"),
        (TargetSelector::UnderPointer, "Window under pointer"),
        (TargetSelector::LastExternal, "Last external window"),
    ] {
        let target = contextual_target(title);
        for action in registry.resolve(&target, &context) {
            let presentation = action.effective_presentation(ActionSurface::RadialMenu);
            if !presentation.visible { continue; }
            rows.push(Row {
                label: presentation.label, target: title.into(), group: format!("{:?}", presentation.group),
                description: presentation.description.unwrap_or_default(),
                disabled: action.availability.disabled_reason().map(str::to_owned),
                destructive: action.safety == ActionSafety::Destructive,
                binding: Some(ActionBinding::Contextual { selector: selector.clone(), action_id: action.id }),
            });
        }
    }
    rows.sort_by(|a, b| a.group.cmp(&b.group).then(a.target.cmp(&b.target)).then(a.label.cmp(&b.label)));
    rows.dedup_by(|a, b| a.binding.is_some() && a.binding == b.binding);
    rows
}

fn contextual_target(title: &str) -> ResolvedActionTarget {
    ResolvedActionTarget {
        target: ActionTarget::Window { hwnd: 0 },
        selected_action: multi_launcher::actions::Action {
            label: title.into(), desc: "Contextual window target".into(),
            action: String::new(), args: None,
        },
        custom_action_index: None,
    }
}

pub(super) struct ActionPicker {
    selection: StableSelection,
    session: authoring::AuthoringSessionId,
    generation: authoring::DraftGeneration,
    slot: Slot,
    rows: Vec<Row>,
    selected: Option<ActionBinding>,
    filter: Entity<InputState>,
    filter_text: String,
    value: Entity<InputState>,
    args: Entity<InputState>,
    has_args: bool,
    mode: QueryRunMode,
    close_tree: bool,
}

fn selection_current(
    session: &RadialAuthoringSession,
    editor: authoring::AuthoringSessionId,
    generation: authoring::DraftGeneration,
    selection: &StableSelection,
) -> bool {
    session.editor_session() == editor && session.generation == generation
        && session.selection.as_ref() == Some(selection)
}

fn slot_available(session: &RadialAuthoringSession, selection: &StableSelection, slot: Slot) -> bool {
    match (selection, slot) {
        (StableSelection::Menu(id), Slot::Menu(_)) =>
            session.draft.menus.iter().any(|menu| &menu.id == id),
        (StableSelection::Cell { menu_id, ring_id, cell_id }, Slot::Primary | Slot::Gesture(_)) => {
            let cell = session.draft.menus.iter().find(|menu| &menu.id == menu_id)
                .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id));
            cell.is_some_and(|cell| matches!(slot, Slot::Primary) || matches!(cell.content, CellContent::Action { .. }))
        }
        _ => false,
    }
}

fn current_binding(session: &RadialAuthoringSession, selection: &StableSelection, slot: Slot) -> Option<ActionBinding> {
    match selection {
        StableSelection::Menu(id) => {
            let menu = session.draft.menus.iter().find(|menu| &menu.id == id)?;
            match slot {
                Slot::Menu(MenuActionSlot::Center) => menu.center_action.clone(),
                Slot::Menu(MenuActionSlot::CenterSecondary) => menu.center_secondary_action.clone(),
                Slot::Menu(MenuActionSlot::Background) => menu.background_action.clone(),
                Slot::Menu(MenuActionSlot::BackgroundSecondary) => menu.background_secondary_action.clone(),
                _ => None,
            }
        }
        StableSelection::Cell { menu_id, ring_id, cell_id } => {
            let cell = session.draft.menus.iter().find(|menu| &menu.id == menu_id)?
                .rings.iter().find(|ring| &ring.id == ring_id)?
                .cells.iter().find(|cell| &cell.id == cell_id)?;
            match slot {
                Slot::Primary => match &cell.content {
                    CellContent::Action { binding } => Some(binding.clone()),
                    _ => None,
                },
                Slot::Gesture(gesture) => cell.alternate_clicks.iter()
                    .find(|entry| entry.gesture == gesture).map(|entry| entry.action.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

impl Designer {
    pub(super) fn retire_stale_action_picker(&mut self) -> bool {
        let stale = self.action_picker.as_ref().is_some_and(|picker|
            !self.action_picker_admitted()
                || !selection_current(&self.session, picker.session, picker.generation, &picker.selection)
                || !slot_available(&self.session, &picker.selection, picker.slot));
        if stale { self.action_picker = None; }
        stale
    }

    fn action_picker_admitted(&self) -> bool {
        !self.retired && !self.session.is_closed() && !self.session.is_initial_snapshot_pending()
            && self.session.pending_request.is_none() && self.session.conflict.is_none()
            && self.style_picker.is_none() && !self.native_preview_active()
            && !self.admission.is_fenced() && !self.prompt_close && self.delete_target.is_none()
            && !self.package_review_pending()
    }

    pub(super) fn action_picker_panel(&self, ready: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("radial-action-picker").flex().flex_col().gap_1();
        if let Some(picker) = &self.action_picker {
            panel = panel.child(Label::new("Choose an action"))
                .child(Input::new(&picker.filter).aria_label("Filter actions"))
                .child(Button::new("filter-actions").label("Filter").on_click(cx.listener(|view, _, _, cx| {
                    if let Some(picker) = &mut view.action_picker {
                        picker.filter_text = picker.filter.read(cx).value().to_string().to_lowercase();
                        cx.notify();
                    }
                })));
            let mut rows = div().id("radial-action-rows").flex().flex_col().gap_1().max_h(px(240.)).overflow_y_scroll();
            let filter = &picker.filter_text;
            for (index, row) in picker.rows.iter().enumerate() {
                let text = format!("{} {} {} {}", row.group, row.target, row.label, row.description).to_lowercase();
                if !filter.is_empty() && !text.contains(filter) { continue; }
                let label = format!("{} · {} · {}{}", row.group, row.target, row.label,
                    if row.destructive { " · Destructive" } else { "" });
                let binding = row.binding.clone();
                let disabled = row.disabled.is_some() || binding.is_none();
                let label = match &row.disabled {
                    Some(reason) => format!("{label} · {reason}"),
                    None => label,
                };
                rows = rows.child(Button::new(("action-row", index)).label(label)
                    .disabled(disabled).on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(picker) = &mut view.action_picker {
                            picker.selected = binding.clone();
                            cx.notify();
                        }
                    })));
            }
            panel = panel.child(rows)
                .child(Button::new("typed-query").label("Launcher query").on_click(cx.listener(|view, _, _, cx| {
                    if let Some(picker) = &mut view.action_picker {
                        picker.selected = Some(ActionBinding::LauncherQuery { query: String::new(), mode: picker.mode });
                        cx.notify();
                    }
                })))
                .child(Button::new("typed-command").label("Exact command").on_click(cx.listener(|view, _, _, cx| {
                    if let Some(picker) = &mut view.action_picker {
                        picker.selected = Some(ActionBinding::ExactCommand { command: String::new(), args: None });
                        cx.notify();
                    }
                })));
            match &picker.selected {
                Some(ActionBinding::LauncherQuery { .. }) => {
                    panel = panel.child(Input::new(&picker.value).aria_label("Launcher query"))
                        .child(Button::new("query-mode").label(if picker.mode == QueryRunMode::ExecuteFirst { "Execute first result" } else { "Open launcher" })
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(picker) = &mut view.action_picker {
                                    picker.mode = if picker.mode == QueryRunMode::ExecuteFirst { QueryRunMode::OpenLauncher } else { QueryRunMode::ExecuteFirst };
                                    cx.notify();
                                }
                            })));
                }
                Some(ActionBinding::ExactCommand { .. }) => {
                    panel = panel.child(Input::new(&picker.value).aria_label("Command"))
                        .child(Button::new("use-args").label(if picker.has_args { "Arguments enabled" } else { "Arguments disabled" })
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(picker) = &mut view.action_picker { picker.has_args = !picker.has_args; cx.notify(); }
                            })));
                    if picker.has_args { panel = panel.child(Input::new(&picker.args).aria_label("Arguments")); }
                }
                Some(action @ (ActionBinding::Persisted { .. } | ActionBinding::Contextual { .. })) => {
                    if let Some(row) = picker.rows.iter().find(|row| row.binding.as_ref() == Some(action)) {
                        panel = panel.child(Label::new(format!("Selected: {} · {}", row.target, row.label)));
                    }
                }
                _ => {}
            }
            panel = panel.child(Button::new("confirm-close-tree").label(if picker.close_tree {
                "Close tree confirmation enabled"
            } else { "Confirm close tree if required" }).on_click(cx.listener(|view, _, _, cx| {
                if let Some(picker) = &mut view.action_picker { picker.close_tree = !picker.close_tree; cx.notify(); }
            })))
                .child(Button::new("apply-action").label("Assign action").disabled(picker.selected.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.apply_action_picker(cx))))
                .child(Button::new("cancel-action").label("Cancel action picker").on_click(cx.listener(|view, _, _, cx| {
                    view.action_picker = None;
                    view.status = None;
                    cx.notify();
                })));
            return panel;
        }
        if !ready { return panel; }
        let slots: Vec<(&str, Slot)> = match self.session.selection.as_ref() {
            Some(StableSelection::Cell { .. }) => vec![
                ("Primary action", Slot::Primary),
                ("Secondary action", Slot::Gesture(ClickGesture::Secondary)),
                ("Ctrl + primary action", Slot::Gesture(ClickGesture::CtrlPrimary)),
                ("Shift + primary action", Slot::Gesture(ClickGesture::ShiftPrimary)),
                ("Alt + primary action", Slot::Gesture(ClickGesture::AltPrimary)),
            ],
            Some(StableSelection::Menu(_)) => vec![
                ("Center action", Slot::Menu(MenuActionSlot::Center)),
                ("Center secondary action", Slot::Menu(MenuActionSlot::CenterSecondary)),
                ("Background action", Slot::Menu(MenuActionSlot::Background)),
                ("Background secondary action", Slot::Menu(MenuActionSlot::BackgroundSecondary)),
            ],
            _ => Vec::new(),
        };
        for (index, (label, slot)) in slots.into_iter().enumerate() {
            let available = self.session.selection.as_ref()
                .is_some_and(|selection| slot_available(&self.session, selection, slot));
            panel = panel.child(Button::new(("open-action-picker", index)).label(label)
                .disabled(!available || !self.action_picker_admitted())
                .on_click(cx.listener(move |view, _, window, cx| view.open_action_picker(slot, window, cx))));
        }
        panel
    }

    fn open_action_picker(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        if !self.action_picker_admitted() || self.action_picker.is_some() { return; }
        if !self.apply_name(cx) { return; }
        let Some(selection) = self.session.selection.clone() else { return; };
        if !slot_available(&self.session, &selection, slot) { return; }
        let catalog = match self.root.update(cx, |root, _| root.radial_catalog("", self.session.generation.0).0) {
            Ok(catalog) => catalog,
            Err(_) => { self.status = Some("Action catalog is unavailable".into()); cx.notify(); return; }
        };
        let binding = current_binding(&self.session, &selection, slot);
        let (value, args, has_args, mode) = match binding.as_ref() {
            Some(ActionBinding::LauncherQuery { query, mode }) => (query.clone(), String::new(), false, *mode),
            Some(ActionBinding::ExactCommand { command, args }) =>
                (command.clone(), args.clone().unwrap_or_default(), args.is_some(), QueryRunMode::OpenLauncher),
            _ => (String::new(), String::new(), false, QueryRunMode::OpenLauncher),
        };
        let selected = binding;
        self.action_picker = Some(ActionPicker {
            selection, session: self.session.editor_session(), generation: self.session.generation,
            slot, rows: catalog_rows(&catalog), selected,
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter actions")),
            filter_text: String::new(),
            value: cx.new(|cx| InputState::new(window, cx).placeholder("Query or command").default_value(value)),
            args: cx.new(|cx| InputState::new(window, cx).placeholder("Command arguments").default_value(args)),
            has_args, mode, close_tree: false,
        });
        self.status = None;
        cx.notify();
    }

    fn apply_action_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.action_picker.as_ref() else { return; };
        if !selection_current(&self.session, picker.session, picker.generation, &picker.selection)
            || !self.action_picker_admitted() || !slot_available(&self.session, &picker.selection, picker.slot) {
            self.status = Some("The selected draft changed. Reopen the action picker.".into());
            self.action_picker = None;
            cx.notify();
            return;
        }
        let Some(mut binding) = picker.selected.clone() else { return; };
        match &mut binding {
            ActionBinding::LauncherQuery { query, mode } => {
                *query = picker.value.read(cx).value().to_string();
                *mode = picker.mode;
            }
            ActionBinding::ExactCommand { command, args } => {
                *command = picker.value.read(cx).value().to_string();
                *args = picker.has_args.then(|| picker.args.read(cx).value().to_string());
            }
            ActionBinding::Persisted { action } => {
                let catalog = self.root.update(cx, |root, _| root.radial_catalog("", self.session.generation.0).0);
                let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
                let Ok(catalog) = catalog else { self.status = Some("Action catalog is unavailable".into()); cx.notify(); return; };
                let Ok(resolved) = catalog.resolve(action, &UniversalActionRegistry, &context) else {
                    self.status = Some("This action no longer exists".into()); cx.notify(); return;
                };
                if !resolved.action.is_available() {
                    self.status = Some(resolved.action.availability.disabled_reason().unwrap_or("Action unavailable").into());
                    cx.notify(); return;
                }
            }
            ActionBinding::Contextual { action_id, .. } => {
                let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
                if !UniversalActionRegistry.resolve(&contextual_target("Contextual window"), &context)
                    .iter().any(|action| &action.id == action_id && action.is_available()) {
                    self.status = Some("This contextual action is unavailable".into());
                    cx.notify(); return;
                }
            }
        }
        let selection = picker.selection.clone();
        let slot = picker.slot;
        let confirm = picker.close_tree;
        let result = match (&selection, slot) {
            (StableSelection::Cell { menu_id, ring_id, cell_id }, Slot::Primary) => {
                let label = self.session.draft.menus.iter().find(|menu| &menu.id == menu_id)
                    .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                    .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id))
                    .map(|cell| cell.label.clone()).unwrap_or_default();
                authoring::menu::add_action_binding(&mut self.session, menu_id, ring_id,
                    ActionInsertDestination::Cell(cell_id.clone()), binding, &label, true, confirm).map(|_| ())
            }
            (StableSelection::Cell { menu_id, ring_id, cell_id }, Slot::Gesture(gesture)) =>
                authoring::menu::set_cell_gesture_action(&mut self.session, menu_id, ring_id, cell_id, gesture, binding, confirm),
            (StableSelection::Menu(id), Slot::Menu(slot)) =>
                authoring::menu::set_menu_action(&mut self.session, id, slot, binding, confirm),
            _ => Err(authoring::menu::MenuEditError::MissingEntity),
        };
        match result {
            Ok(()) => { self.action_picker = None; self.status = None; }
            Err(error) => self.status = Some(format!("{error:?}")),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::action_ids;

    #[::core::prelude::v1::test]
    fn catalog_rows_keep_stable_identity_and_contextual_selectors() {
        let target = ResolvedActionTarget {
            target: ActionTarget::Note { slug: "daily".into() },
            selected_action: multi_launcher::actions::Action {
                label: "Daily".into(), desc: "Note".into(),
                action: "note:open:daily".into(), args: None,
            },
            custom_action_index: None,
        };
        let catalog = PersistedActionCatalog::new(vec![target]);
        let rows = catalog_rows(&catalog);
        assert!(rows.iter().any(|row| matches!(&row.binding,
            Some(ActionBinding::Persisted { action }) if action.action_id == action_ids::RESULT_EXECUTE
                && action.target == Some(multi_launcher::universal_actions::PersistableActionTargetRef::Note { slug: "daily".into() })
        )));
        for selector in [TargetSelector::CapturedForeground, TargetSelector::UnderPointer, TargetSelector::LastExternal] {
            assert!(rows.iter().any(|row| matches!(&row.binding,
                Some(ActionBinding::Contextual { selector: found, action_id }) if found == &selector && action_id == &action_ids::WINDOW_ACTIVATE
            )));
        }
    }

    #[::core::prelude::v1::test]
    fn picker_receipt_rejects_changed_selection_generation_and_session() {
        let document = RadialDocument::default();
        let selection = StableSelection::Menu(document.menus[0].id.clone());
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(
            Arc::new(document), "fixture",
        ));
        session.select(Some(selection.clone()));
        let editor = session.editor_session();
        let generation = session.generation;
        assert!(selection_current(&session, editor, generation, &selection));
        assert!(!selection_current(&session, authoring::AuthoringSessionId(editor.0 + 1), generation, &selection));
        session.select(None);
        assert!(!selection_current(&session, editor, generation, &selection));
        session.select(Some(selection.clone()));
        session.generation.0 += 1;
        assert!(!selection_current(&session, editor, generation, &selection));
    }
}
