//! Catalog and typed action assignment for the selected radial target.
use super::*;
use crate::gpui_frontend::radial_runtime::query::QueryConfigurationWitness;
use multi_launcher::radial::model::{ClickGesture, TargetSelector};
use multi_launcher::radial::dynamic::{FrozenBinding, RuntimeTargetIdentity};
use multi_launcher::radial::authoring::menu::{ActionInsertDestination, MenuActionSlot};
use multi_launcher::universal_actions::{
    ActionResolutionContext, ActionSafety, ActionSurface, PersistedActionCatalog,
    ActionTarget, ResolvedActionTarget, PersistedUniversalActionRef, UniversalActionRegistry,
};

/// Targets observed before opening the Designer, with native identities pinned at capture.
#[derive(Clone)]
pub(in crate::gpui_frontend) struct ContextualTestTargets {
    invocation: multi_launcher::radial::context::InvocationContext,
    native: [Option<PinnedContextualTarget>; 3],
}

#[derive(Clone)]
struct PinnedContextualTarget {
    window: multi_launcher::window_catalog::WindowSwitchIdentity,
    process_birth: u64,
}

impl ContextualTestTargets {
    pub(in crate::gpui_frontend) fn capture(last: Option<(multi_launcher::radial::context::WindowIdentity, multi_launcher::window_catalog::WindowNativeIdentity, u64)>) -> Self {
        use multi_launcher::radial::context::capture_current_strict;
        use multi_launcher::window_catalog::current_switch_window;
        let last_birth = last.as_ref().map(|(_, _, birth)| *birth);
        let last = last.and_then(|(window, native, birth)| current_switch_window(native.hwnd)
            .filter(|(_, identity)| identity.native == native && native.pid == window.pid
                && native.hwnd == window.hwnd && native.pid != std::process::id()
                && multi_launcher::window_catalog::process_creation_filetime(native.pid) == Some(birth)
                && identity.descriptor.executable == window.process_name
                && identity.descriptor.process_path == window.process_path
                && identity.descriptor.class_name == window.class_name).map(|_| window));
        let invocation = capture_current_strict(0, last);
        let capture = |selector| {
            let window = multi_launcher::radial::bindings::selected_window(&invocation, &selector)?;
            let (_, identity) = current_switch_window(window.hwnd)?;
            let descriptor = &identity.descriptor;
            let birth = multi_launcher::window_catalog::process_creation_filetime(identity.native.pid)?;
            if matches!(selector, TargetSelector::LastExternal) && Some(birth) != last_birth { return None; }
            (identity.native.pid != std::process::id() && identity.native.pid == window.pid
                && multi_launcher::window_catalog::native_window_identity(window.hwnd) == Some(identity.native)
                && descriptor.executable == window.process_name && descriptor.process_path == window.process_path
                && descriptor.class_name == window.class_name).then_some(PinnedContextualTarget { window: identity, process_birth: birth })
        };
        let native = [capture(TargetSelector::CapturedForeground), capture(TargetSelector::UnderPointer), capture(TargetSelector::LastExternal)];
        Self { invocation, native }
    }

    fn selected(&self, selector: &TargetSelector) -> Option<&PinnedContextualTarget> {
        self.native[match selector {
            TargetSelector::CapturedForeground => 0,
            TargetSelector::UnderPointer => 1,
            TargetSelector::LastExternal => 2,
        }].as_ref()
    }

    fn close_review_target(&self, binding: &ActionBinding) -> Option<String> {
        let ActionBinding::Contextual { selector, action_id } = binding else { return None; };
        if *action_id != multi_launcher::universal_actions::action_ids::WINDOW_CLOSE { return None; }
        let selected = multi_launcher::radial::bindings::selected_window(&self.invocation, selector)?;
        let pinned = self.selected(selector)?;
        let (descriptor, live) = multi_launcher::window_catalog::current_switch_window(selected.hwnd)?;
        let birth = multi_launcher::window_catalog::process_creation_filetime(selected.pid)?;
        if !contextual_identity_current(selected, pinned, &live, Some(birth), std::process::id())
            || descriptor.title != selected.title { return None; }
        Some(contextual_review_target_label(&descriptor.title, selected.process_name.as_deref(), selector))
    }
}

fn contextual_review_target_label(title: &str, process: Option<&str>, selector: &TargetSelector) -> String {
    format!("{} · {} · {:?}", title, process.unwrap_or("Process unavailable"), selector)
}

fn contextual_identity_current(
    selected: &multi_launcher::radial::context::WindowIdentity,
    pinned: &PinnedContextualTarget,
    live: &multi_launcher::window_catalog::WindowSwitchIdentity,
    live_birth: Option<u64>,
    own_pid: u32,
) -> bool {
    pinned.process_birth != 0 && live_birth == Some(pinned.process_birth) && &pinned.window == live
        && live.native.hwnd != 0 && live.native.pid != 0 && live.native.tid != 0
        && live.native.hwnd == selected.hwnd && live.native.pid == selected.pid
        && live.native.pid != own_pid && live.descriptor.executable == selected.process_name
        && live.descriptor.process_path == selected.process_path && live.descriptor.class_name == selected.class_name
}

fn contextual_effect_claim(live: &std::sync::atomic::AtomicBool, claimed: &std::sync::atomic::AtomicBool) -> bool {
    live.load(Ordering::Acquire) && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

fn contextual_review_admitted(closing: bool, required: bool, confirmed: bool) -> bool {
    !closing || !required || confirmed
}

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

#[derive(Clone)]
pub(super) struct TestReceipt {
    selection: StableSelection,
    session: authoring::AuthoringSessionId,
    generation: authoring::DraftGeneration,
    slot: Slot,
    picker: Option<gpui::EntityId>,
    binding: ActionBinding,
    claimed: Arc<std::sync::atomic::AtomicBool>,
    effect_claimed: Arc<std::sync::atomic::AtomicBool>,
    live: Arc<std::sync::atomic::AtomicBool>,
}

impl TestReceipt {
    fn new(session: &RadialAuthoringSession, selection: StableSelection, slot: Slot,
        picker: Option<gpui::EntityId>, binding: ActionBinding) -> Self {
        Self { selection, session: session.editor_session(), generation: session.generation,
            slot, picker, binding, claimed: Default::default(), effect_claimed: Default::default(), live: Arc::new(std::sync::atomic::AtomicBool::new(true)) }
    }

    fn matches(&self, session: &RadialAuthoringSession, picker: Option<gpui::EntityId>,
        binding: Option<&ActionBinding>) -> bool {
        self.live.load(Ordering::Acquire) && selection_current(session, self.session, self.generation, &self.selection)
            && slot_available(session, &self.selection, self.slot)
            && self.picker == picker && binding == Some(&self.binding)
    }

    fn claim(&self) -> bool {
        self.live.load(Ordering::Acquire) && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

impl TestReceipt {
    pub(super) fn retire(&self) { self.live.store(false, Ordering::Release); }
}

impl Designer {
    pub(super) fn retire_test_authority(&mut self) {
        if let Some(receipt) = self.test_authority.take() { receipt.retire(); }
    }

    pub(super) fn retire_test_authority_if_changed(&mut self, cx: &App) {
        let Some(receipt) = self.test_authority.as_ref() else { return; };
        let candidate = match &self.action_picker {
            Some(picker) if picker.slot == receipt.slot => candidate_as_rendered(picker, cx),
            Some(_) => None,
            None => current_binding(&self.session, &receipt.selection, receipt.slot),
        };
        if !self.action_picker_admitted() || !receipt.matches(&self.session,
            self.action_picker.as_ref().map(|picker| picker.value.entity_id()), candidate.as_ref()) {
            receipt.retire();
            self.test_authority = None;
        }
    }
}

fn candidate_as_rendered(picker: &ActionPicker, cx: &App) -> Option<ActionBinding> {
    let mut binding = picker.selected.clone()?;
    match &mut binding {
        ActionBinding::LauncherQuery { query, mode } => {
            *query = picker.value.read(cx).value().to_string();
            *mode = picker.mode;
        }
        ActionBinding::ExactCommand { command, args } => {
            *command = picker.value.read(cx).value().to_string();
            *args = picker.has_args.then(|| picker.args.read(cx).value().to_string());
        }
        _ => {}
    }
    Some(binding)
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
        if stale { self.retire_test_authority(); self.action_picker = None; }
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
                        view.retire_test_authority();
                        if let Some(picker) = &mut view.action_picker {
                            picker.selected = binding.clone();
                            cx.notify();
                        }
                    })));
            }
            panel = panel.child(rows)
                .child(Button::new("typed-query").label("Launcher query").on_click(cx.listener(|view, _, _, cx| {
                    view.retire_test_authority();
                    if let Some(picker) = &mut view.action_picker {
                        picker.selected = Some(ActionBinding::LauncherQuery { query: String::new(), mode: picker.mode });
                        cx.notify();
                    }
                })))
                .child(Button::new("typed-command").label("Exact command").on_click(cx.listener(|view, _, _, cx| {
                    view.retire_test_authority();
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
                                view.retire_test_authority();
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
                                view.retire_test_authority();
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
            let test_receipt = candidate_as_rendered(picker, cx).map(|binding| TestReceipt::new(
                &self.session, picker.selection.clone(), picker.slot, Some(picker.value.entity_id()), binding));
            panel = panel.child(Button::new("confirm-close-tree").label(if picker.close_tree {
                "Close tree confirmation enabled"
            } else { "Confirm close tree if required" }).on_click(cx.listener(|view, _, _, cx| {
                view.retire_test_authority();
                if let Some(picker) = &mut view.action_picker { picker.close_tree = !picker.close_tree; cx.notify(); }
            })))
                .child(Button::new("apply-action").label("Assign action").disabled(picker.selected.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.apply_action_picker(cx))))
                .child(Button::new("test-picker-action").label(match picker.selected.as_ref() { Some(ActionBinding::LauncherQuery { .. }) => "Test query", Some(ActionBinding::ExactCommand { .. }) => "Test exact command", _ => "Test action" }).disabled(picker.selected.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(receipt) = test_receipt.as_ref() { view.test_action(receipt, window, cx); }
                    })))
                .child(Button::new("cancel-action").label("Cancel action picker").on_click(cx.listener(|view, _, _, cx| {
                    view.retire_test_authority();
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
            if let Some(receipt) = self.session.selection.as_ref().and_then(|selection|
                current_binding(&self.session, selection, slot).map(|binding| TestReceipt::new(
                    &self.session, selection.clone(), slot, None, binding))) {
                panel = panel.child(Button::new(("test-assigned-action", index)).label("Test assigned binding")
                    .disabled(!available || !self.action_picker_admitted())
                    .on_click(cx.listener(move |view, _, window, cx| view.test_action(&receipt, window, cx))));
            }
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
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("Query or command").default_value(value));
        let args = cx.new(|cx| InputState::new(window, cx).placeholder("Command arguments").default_value(args));
        for input in [&value, &args] {
            cx.subscribe_in(input, window, |view, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) { view.retire_test_authority(); cx.notify(); }
            }).detach();
        }
        self.retire_test_authority();
        self.action_picker = Some(ActionPicker {
            selection, session: self.session.editor_session(), generation: self.session.generation,
            slot, rows: catalog_rows(&catalog), selected,
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter actions")),
            filter_text: String::new(),
            value,
            args,
            has_args, mode, close_tree: false,
        });
        self.status = None;
        cx.notify();
    }

    fn picker_candidate(&self, cx: &mut Context<Self>) -> Result<ActionBinding, String> {
        let Some(picker) = self.action_picker.as_ref() else { return Err("Choose an action first.".into()); };
        if !selection_current(&self.session, picker.session, picker.generation, &picker.selection)
            || !self.action_picker_admitted() || !slot_available(&self.session, &picker.selection, picker.slot) {
            return Err("The selected draft changed. Reopen the action picker.".into());
        }
        let Some(binding) = candidate_as_rendered(picker, cx) else { return Err("Choose an action first.".into()); };
        match &binding {
            ActionBinding::LauncherQuery { .. } | ActionBinding::ExactCommand { .. } => {}
            ActionBinding::Persisted { action } => {
                let catalog = self.root.update(cx, |root, _| root.radial_catalog("", self.session.generation.0).0);
                let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
                let Ok(catalog) = catalog else { return Err("Action catalog is unavailable".into()); };
                let Ok(resolved) = catalog.resolve(action, &UniversalActionRegistry, &context) else {
                    return Err("This action no longer exists".into());
                };
                if !resolved.action.is_available() {
                    return Err(resolved.action.availability.disabled_reason().unwrap_or("Action unavailable").into());
                }
            }
            ActionBinding::Contextual { action_id, .. } => {
                let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
                if !UniversalActionRegistry.resolve(&contextual_target("Contextual window"), &context)
                    .iter().any(|action| &action.id == action_id && action.is_available()) {
                    return Err("This contextual action is unavailable".into());
                }
            }
        }
        Ok(binding)
    }

    fn test_action(&mut self, receipt: &TestReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.action_picker_admitted() || !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        let current = match &self.action_picker {
            Some(picker) if picker.slot == receipt.slot => candidate_as_rendered(picker, cx),
            Some(_) => None,
            None => current_binding(&self.session, &receipt.selection, receipt.slot),
        };
        let picker_id = self.action_picker.as_ref().map(|picker| picker.value.entity_id());
        if !receipt.matches(&self.session, picker_id, current.as_ref()) || !receipt.claim() {
            self.status = Some("The test action changed or was already requested. Test it again.".into());
            cx.notify();
            return;
        }
        if let Some(previous) = self.test_authority.replace(receipt.clone()) { previous.retire(); }
        let needs_review = matches!(&receipt.binding, ActionBinding::Contextual { action_id, .. }
            if *action_id == multi_launcher::universal_actions::action_ids::WINDOW_CLOSE)
            && self.root.upgrade().is_some_and(|root| root.read(cx).require_confirm_destructive);
        if needs_review {
            let Some(target) = self.contextual_targets.close_review_target(&receipt.binding) else {
                receipt.retire();
                self.status = Some("The contextual window changed. Reopen the Designer to capture it again.".into());
                cx.notify();
                return;
            };
            self.review_contextual_test(receipt.clone(), target, window, cx);
            return;
        }
        self.dispatch_test_action(receipt, false, window, cx);
    }

    fn review_contextual_test(&mut self, receipt: TestReceipt, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let first = std::cell::Cell::new(true);
        let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let cancel = {
                let live = live.clone();
                let receipt = receipt.clone();
                move |window: &mut Window, cx: &mut App| {
                    if super::super::radial_saved_actions::claim_close_review(&live, true) {
                        receipt.retire();
                        window.close_dialog(cx);
                    }
                }
            };
            let escape = cancel.clone();
            let panel = div().id("designer-contextual-close-review").track_focus(&focus)
                .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| { cx.stop_propagation(); escape(window, cx); });
            let accept_view = view.clone();
            let accept_receipt = receipt.clone();
            let claim = live.clone();
            let confirm_focus = focus.clone();
            let confirm = Button::new("designer-contextual-close-confirm").on_click(move |_, window, cx| {
                let admitted = window.is_window_active() && window.has_active_dialog(cx)
                    && confirm_focus.contains_focused(window, cx) && accept_receipt.live.load(Ordering::Acquire)
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu");
                if !super::super::radial_saved_actions::claim_close_review(&claim, admitted) { return; }
                window.close_dialog(cx);
                let view = accept_view.clone();
                let receipt = accept_receipt.clone();
                window.defer(cx, move |window, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| view.dispatch_test_action(&receipt, true, window, cx));
                    }
                });
            });
            let close = cancel.clone();
            super::super::destructive_review::Review {
                kind: multi_launcher::gui::DestructiveAction::CloseWindow, source: ActivationSource::RadialRelease,
                stale: (!receipt.live.load(Ordering::Acquire)).then_some("The test changed. Cancel and test again."),
                confirm, cancel: Button::new("designer-contextual-close-cancel").track_focus(&cancel_focus).on_click(move |_, window, cx| cancel(window, cx)),
                close: Button::new("designer-contextual-close-dismiss").on_click(move |_, window, cx| close(window, cx)),
            }.render_with_target(dialog, panel, Some(&target), cx)
        });
    }

    fn dispatch_test_action(&mut self, receipt: &TestReceipt, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &self.action_picker {
            Some(picker) if picker.slot == receipt.slot => candidate_as_rendered(picker, cx),
            Some(_) => None,
            None => current_binding(&self.session, &receipt.selection, receipt.slot),
        };
        if !self.action_picker_admitted() || !window.is_window_active() || window.has_active_dialog(cx)
            || !receipt.matches(&self.session, self.action_picker.as_ref().map(|p| p.value.entity_id()), current.as_ref()) { return; }
        let picker_id = self.action_picker.as_ref().map(|picker| picker.value.entity_id());
        let candidate = if picker_id.is_some() { self.picker_candidate(cx) }
            else { Ok(receipt.binding.clone()) };
        let result = candidate.and_then(|binding| {
            let root = self.root.upgrade().ok_or("Launcher is unavailable.")?;
            let host = root.read(cx).root_window.ok_or("Launcher host is unavailable.")?;
            let designer_host = window.window_handle().window_id();
            let designer_id = cx.entity_id();
            let native = checked_native_window(window)?.ok_or("Designer window is unavailable.")?;
            if current_foreground_identity() != Some(native.identity) {
                return Err("Keep the Designer active while testing.".into());
            }
            let result = update_kit_window_content(host, &root, cx, |root, window, cx| {
                root.test_designer_binding(designer_id, designer_host, native, receipt, binding, self.contextual_targets.clone(), confirmed, window, cx)
            }).map_err(|error| error.to_string())?;
            result
        });
        self.status = Some(match result {
            Ok(()) => "Test action was sent to the normal action executor".into(),
            Err(error) => error,
        });
        cx.notify();
    }
    fn apply_action_picker(&mut self, cx: &mut Context<Self>) {
        if self.retire_stale_action_picker() {
            self.status = Some("The selected draft changed. Reopen the action picker.".into());
            cx.notify();
            return;
        }
        let binding = match self.picker_candidate(cx) {
            Ok(candidate) => candidate,
            Err(error) => { self.status = Some(error); cx.notify(); return; }
        };
        let Some(picker) = self.action_picker.as_ref() else { return; };
        let selection = picker.selection.clone();
        let slot = picker.slot;
        let confirm = picker.close_tree;
        self.retire_test_authority();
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

pub(in crate::gpui_frontend) enum QueryDeliveryError {
    Stale(String),
    Dispatched(String),
}

impl QueryDeliveryError {
    pub(in crate::gpui_frontend) fn settlement(self) -> (String, bool) {
        match self {
            Self::Stale(message) => (message, false),
            Self::Dispatched(message) => (message, true),
        }
    }
}

fn todo_navigation_result(accepted: bool, destination: &str) -> Result<(), QueryDeliveryError> {
    accepted.then_some(()).ok_or_else(|| QueryDeliveryError::Stale(format!("The Todo {destination} declined the test.")))
}

fn relationship_result_matches(
    fresh: &FrozenBinding, expected: &FrozenBinding, action: &Action, expected_action: &Action,
    command: &Command, expected_command: &Command,
) -> bool {
    fresh == expected && action == expected_action && command == expected_command
}

fn relationship_probe_accepted(durable: bool, source: bool, foreground: bool) -> bool {
    durable && source && foreground
}

pub(in crate::gpui_frontend) struct QueryReveal {
    pub(in crate::gpui_frontend) foreground: ForegroundIdentity,
    revision: u64,
    designer: gpui::EntityId,
    host: WindowId,
    receipt: TestReceipt,
    configuration: QueryConfigurationWitness,
    epoch: u64,
    previous_query: String,
    action: Action,
    command: Command,
    permit: EffectPermit,
    calculator_fallback: Option<super::super::calculator_search::RadialProjection>,
    file: Option<(Option<FrozenBinding>, super::super::file_search::ScopedReceipt)>,
    window_test: Option<DesignerWindowTest>,
    timer_test: Option<DesignerTimerTest>,
    todo_test: Option<DesignerTodoTest>,
    relationship_test: Option<DesignerRelationshipTest>,
    missing_test: Option<DesignerMissingTest>,
    tempfile_test: Option<DesignerTempfileTest>,
}

struct DesignerTempfileTest {
    projection: Arc<super::super::tempfile_search::RadialProjection>,
    binding: Option<FrozenBinding>,
}

struct DesignerMissingTest {
    projection: Arc<super::super::missing_search::RadialProjection>,
    binding: Option<(FrozenBinding, usize)>,
}

struct DesignerRelationshipTest {
    projection: Arc<super::super::search_providers::NoteRelationshipProjection>,
    binding: Option<FrozenBinding>,
}

enum DesignerTodoTest {
    Selected {
        projection: Arc<super::super::radial_runtime::todo_query::Projection>,
        binding: FrozenBinding,
    },
    Empty(Arc<super::super::radial_runtime::todo_query::Projection>),
    Navigation,
    NavigationEmpty,
}

enum DesignerTimerTest {
    Empty(super::super::timer_search::RadialProjection),
    Dialog,
    Show {
        projection: super::super::timer_search::RadialProjection,
        occurrence: super::super::timer_search::Occurrence,
    },
    StopwatchEmpty(super::super::stopwatch_search::DesignerProjection),
}

struct DesignerWindowTest {
    projection: super::super::radial_runtime::query::WindowProjection,
    close: Option<super::super::radial_saved_actions::WindowCloseReveal>,
    current: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl QueryReveal {
    pub(in crate::gpui_frontend) fn configuration_current(&self) -> bool {
        self.configuration.current()
    }

    pub(in crate::gpui_frontend) fn current(&self, revision: u64) -> bool {
        self.revision == revision && self.configuration.current()
            && self.receipt.live.load(Ordering::Acquire)
            && self.window_test.as_ref().is_none_or(|test| (test.current)())
            && current_foreground_identity() == Some(self.foreground)
            && native_window_is_valid(NativeWindow { identity: self.foreground })
    }
}

fn presentation_authorized(source_current: bool, configuration_current: bool,
    issued_epoch: u64, current_epoch: u64, previous_query: &str, current_query: &str) -> bool {
    source_current && configuration_current && issued_epoch == current_epoch
        && previous_query == current_query
}

fn terminal_test_origin(origin: &LauncherResultOrigin) -> bool {
    matches!(origin, LauncherResultOrigin::Saved | LauncherResultOrigin::CachedCommand)
        || matches!(origin, LauncherResultOrigin::Provider(name) if name == "help" || name == "hash_generator")
}

fn test_utility_route(route: &InstalledSearchRoute) -> bool {
    matches!(route, InstalledSearchRoute::QuerySet(_) |
        InstalledSearchRoute::HashOpen | InstalledSearchRoute::Help)
}

fn empty_calculator_fallback(error: &str, rows_empty: bool) -> bool {
    rows_empty && error == "No executable first launcher result is available"
}

fn file_test_admitted(live: bool, configuration: bool, foreground: bool, fenced: bool) -> bool {
    live && configuration && foreground && !fenced
}

fn window_test_dispatch_admitted(source: bool, configuration: bool, foreground: bool,
    fenced: bool, destination: bool, catalog: bool) -> bool {
    source && configuration && foreground && !fenced && destination && catalog
}

fn designer_host_admitted(mounted: bool, root_host: bool, available: bool, prompt: bool, dashboard: bool, fenced: bool) -> bool {
    mounted && root_host && available && !prompt && !dashboard && !fenced
}

fn window_effect_current(live: bool, configuration: bool, fenced: bool, epoch: u64, expected_epoch: u64,
    generation: u64, expected_generation: u64, revision: u64, expected_revision: u64) -> bool {
    live && configuration && !fenced && epoch == expected_epoch && generation == expected_generation && revision == expected_revision
}

fn timer_effect_current(live: bool, configuration: bool, fenced: bool, epoch: u64, expected_epoch: u64,
    revision: u64, expected_revision: u64, foreground: bool) -> bool {
    live && configuration && !fenced && epoch == expected_epoch && revision == expected_revision && foreground
}

fn designer_effect_claim(current: bool, claimed: &std::sync::atomic::AtomicBool) -> bool {
    current && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

fn tempfile_direct_host_admitted(native_current: bool, visible_current: bool, pending_visibility: bool) -> bool {
    native_current && visible_current && !pending_visibility
}

fn tempfile_accepted_reveal_revision(issued: u64, acknowledged: u64, current: u64) -> bool {
    acknowledged == issued.wrapping_add(1).max(1) && current == acknowledged
}

#[derive(Clone)]
struct QueryDestination {
    epoch: u64,
    revision: u64,
    previous_query: String,
}

impl QueryDestination {
    fn capture(root: &RootWindow, cx: &App) -> Self {
        Self { epoch: root.search_command_epoch,
            revision: root.root_visibility.request_revision.load(Ordering::Acquire),
            previous_query: root.query.read(cx).value().to_string() }
    }

    fn matches(&self, epoch: u64, revision: u64, query: &str) -> bool {
        self.epoch == epoch && self.revision == revision && self.previous_query == query
    }

    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.matches(root.search_command_epoch, root.root_visibility.request_revision.load(Ordering::Acquire),
            root.query.read(cx).value().as_str())
    }
}

impl RootWindow {
    fn test_designer_stopwatch_query(&mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) { return; }
        let destination = QueryDestination::capture(self, cx);
        let projection = match super::super::stopwatch_search::DesignerProjection::capture(self, &query) {
            Ok(projection) => projection,
            Err(error) => { self.launcher_search_error = Some(error); cx.notify(); return; }
        };
        let (selected, row) = match self.freeze_designer_stopwatch_first(&query, &projection) {
            Ok(result) => result,
            Err(error) if error == "No executable first launcher result is available" && projection.rows().is_empty() => {
                let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                let command = Command::Query(QueryCommand::Set { query, argument: None });
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt, configuration, epoch: destination.epoch,
                    previous_query: destination.previous_query, action, command, permit,
                    calculator_fallback: None, file: None, window_test: None,
                    timer_test: Some(DesignerTimerTest::StopwatchEmpty(projection)), todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None };
                if self.designer_query_current(&reveal, window, cx) {
                    self.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
                return;
            }
            Err(error) => { self.launcher_search_error = Some(error); cx.notify(); return; }
        };
        let Some(command) = selected.command() else { return; };
        let epoch = self.claim_search_command_epoch();
        let signal = self.search_command_epoch_signal.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let revision = destination.revision;
        let preferences = self.external_launch_preferences.clone();
        let action = row.action;
        let task = cx.background_executor().spawn(async move {
            use multi_launcher::plugins::stopwatch::{self, DashboardStopwatchAction as Op, StopwatchMutation};
            use multi_launcher::commands::TimerCommand;
            let _permit = permit;
            let claimed = std::sync::atomic::AtomicBool::new(false);
            let current = || timer_effect_current(receipt.live.load(Ordering::Acquire), configuration.current(),
                admission.is_fenced(), signal.load(Ordering::Acquire), epoch,
                visibility.request_revision.load(Ordering::Acquire), revision,
                current_foreground_identity() == Some(native.identity) && native_window_is_valid(native));
            let claim = || designer_effect_claim(current(), &claimed);
            let effect = (|| -> anyhow::Result<()> {
                anyhow::ensure!(projection.current() && current(), "Stopwatch changed.");
                match &command {
                    TimerCommand::StopwatchStart(name) => stopwatch::start_stopwatch_if(name, current, claim),
                    TimerCommand::StopwatchShow(_) => {
                        let watch = selected.watch.ok_or_else(|| anyhow::anyhow!("Stopwatch unavailable"))?;
                        anyhow::ensure!(stopwatch::confirm_stopwatch_if(watch.id, watch.generation, watch.paused, current, claim), "Stopwatch changed.");
                        Ok(())
                    },
                    TimerCommand::StopwatchPause(_) | TimerCommand::StopwatchResume(_) | TimerCommand::StopwatchStop(_) => {
                        let watch = selected.watch.ok_or_else(|| anyhow::anyhow!("Stopwatch unavailable"))?;
                        let operation = match &command {
                            TimerCommand::StopwatchPause(_) => Op::Pause,
                            TimerCommand::StopwatchResume(_) => Op::Resume,
                            _ => Op::Stop,
                        };
                        anyhow::ensure!(stopwatch::checked_stopwatch_action_if(watch.id, watch.generation, watch.paused, operation, current, claim) == StopwatchMutation::Updated, "Stopwatch changed.");
                        Ok(())
                    }
                    _ => anyhow::bail!("Unsupported Stopwatch command"),
                }
            })();
            let source = ActivationSource::RadialRelease;
            let outcome = multi_launcher::commands::CommandBus.complete_checked_stopwatch_search_action(command, &action, source,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false }, effect);
            RootWindow::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
        });
        cx.spawn(async move |root, cx| {
            if let Err(error) = task.await {
                let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
            }
        }).detach();
    }
    fn tempfile_designer_host_current(&self, native: NativeWindow, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.restart_admission.is_fenced() && self.native_window == Some(native)
            && self.root_window == Some(window.window_handle()) && window.is_window_active()
            && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(&self.root_visibility,
                self.root_visibility.request_revision.load(Ordering::Acquire), Some(native), false)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    fn tempfile_designer_direct_host_current(visibility: &RootVisibility, revision: u64, native: NativeWindow) -> bool {
        let native_current = native_window_is_valid(native) && current_foreground_identity() == Some(native.identity);
        let visible_current = json_utility::native_host_current(visibility, revision, Some(native), false);
        #[cfg(windows)]
        let pending = visibility.has_current_visibility_request();
        #[cfg(not(windows))]
        let pending = false;
        tempfile_direct_host_admitted(native_current, visible_current, pending)
    }

    fn designer_window_enabled(&self) -> bool {
        let effective = super::super::plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(), self.plugin_membership_pending,
        );
        super::super::window_search::enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    fn test_designer_window_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let destination = QueryDestination::capture(self, cx);
        let catalog = self.shared_window_catalog();
        let worker_catalog = catalog.clone();
        let worker_configuration = configuration.clone();
        let live = receipt.live.clone();
        let admission = self.restart_admission.clone();
        let epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = destination.epoch;
        let worker_query = query.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || live.load(Ordering::Acquire) && worker_configuration.current()
                && !admission.is_fenced() && epoch.load(Ordering::Acquire) == expected_epoch;
            let (filtered, _) = multi_launcher::common::query::split_action_filters(&worker_query);
            worker_catalog.resolve_operations_if_current(&filtered, current)
                .map(|(generation, rows)| super::super::radial_runtime::query::WindowProjection {
                    generation, rows: rows.into_iter().filter(|row| row.identity.native.pid != std::process::id()).collect(),
                }).map_err(str::to_owned)
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                let source_current = root.designer_source_current(designer, host, &receipt, window, cx);
                if !window_test_dispatch_admitted(source_current, configuration.current(),
                    current_foreground_identity() == Some(native.identity), root.restart_admission.is_fenced(),
                    destination.current(root, cx), root.designer_window_enabled()) {
                    return;
                }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                if catalog.window_catalog().generation() != projection.generation { return; }
                let (binding, result, row, command) = match root.freeze_designer_window_first(&query, &projection) {
                    Ok(frozen) => frozen,
                    Err(error) if empty_calculator_fallback(&error, root.designer_window_projection_empty(&query, &projection)) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        let command = Command::Query(QueryCommand::Set { query, argument: None });
                        let signal = root.search_command_epoch_signal.clone();
                        let live = receipt.live.clone();
                        let config = configuration.clone();
                        let admission = root.restart_admission.clone();
                        let generation = projection.generation;
                        let current = Arc::new(move || live.load(Ordering::Acquire) && config.current()
                            && !admission.is_fenced() && signal.load(Ordering::Acquire) == expected_epoch
                            && catalog.window_catalog().generation() == generation);
                        let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                            designer, host, receipt, configuration, epoch: destination.epoch,
                            previous_query: destination.previous_query, action, command, permit,
                            calculator_fallback: None, file: None,
                            timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: Some(DesignerWindowTest { projection, close: None, current }) };
                        if root.designer_query_current(&reveal, window, cx) {
                            root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                        }
                        return;
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                use multi_launcher::plugins::windows::WindowOperation;
                let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
                    hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id,
                };
                let source = ActivationSource::RadialRelease;
                let generation = projection.generation;
                if row.operation == WindowOperation::Close && root.require_confirm_destructive {
                    let close = super::super::radial_saved_actions::WindowCloseReveal {
                        row, generation, query, source, catalog_revision: root.search_catalog.canonical_revision,
                        versions: multi_launcher::radial::dynamic::MutableResultCatalogVersions::current(),
                        enabled: root.enabled_plugins.clone(), caps: root.enabled_capabilities.clone(),
                        membership_pending: root.plugin_membership_pending,
                    };
                    let signal = root.search_command_epoch_signal.clone();
                    let live = receipt.live.clone();
                    let config = configuration.clone();
                    let admission = root.restart_admission.clone();
                    let current = Arc::new(move || live.load(Ordering::Acquire) && config.current()
                        && !admission.is_fenced() && signal.load(Ordering::Acquire) == expected_epoch
                        && catalog.window_catalog().generation() == generation);
                    let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                        designer, host, receipt, configuration, epoch: destination.epoch,
                        previous_query: destination.previous_query, action: result.action, command, permit,
                        calculator_fallback: None, file: None,
                        timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: Some(DesignerWindowTest { projection, close: Some(close), current }) };
                    if root.designer_query_current(&reveal, window, cx) {
                        root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                    }
                    return;
                }
                let epoch = root.claim_search_command_epoch();
                let signal = root.search_command_epoch_signal.clone();
                let live = receipt.live.clone();
                let admission = root.restart_admission.clone();
                let visibility = root.root_visibility.clone();
                let revision = destination.revision;
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                    window_effect_current(live.load(Ordering::Acquire), configuration.current(), admission.is_fenced(),
                        signal.load(Ordering::Acquire), epoch, catalog.window_catalog().generation(), generation,
                        visibility.request_revision.load(Ordering::Acquire), revision));
                let preferences = root.external_launch_preferences.clone();
                let task = cx.background_executor().spawn(async move {
                    let _permit = permit;
                    let action = result.action;
                    let prefs = multi_launcher::commands::LauncherRunPreferences {
                        clear_query_after_run: false, hide_after_run: false, refocus: false,
                    };
                    let outcome = match (row.operation, command, binding) {
                        (WindowOperation::Switch, Command::System(multi_launcher::commands::SystemCommand::WindowSwitch(hwnd)), _) => {
                            let effect = multi_launcher::window_activation::activate_checked_window_switch(
                                multi_launcher::window_activation::CheckedWindowSwitch {
                                    initiating, selected: row.identity, is_current: current,
                                }).map_err(anyhow::Error::new);
                            multi_launcher::commands::CommandBus.complete_checked_window_switch(hwnd, &action, source, effect, prefs)
                        }
                        (WindowOperation::Close, Command::System(multi_launcher::commands::SystemCommand::WindowClose(hwnd)), _) => {
                            let effect = multi_launcher::window_close::post_checked_window_close(
                                multi_launcher::window_close::CheckedWindowClose {
                                    initiating, selected: row.identity, published_title: row.published_title, is_current: current,
                                }).map_err(anyhow::Error::new);
                            multi_launcher::commands::CommandBus.complete_checked_window_close(hwnd, &action, source, effect, prefs)
                        }
                        _ => return Err("The window command changed.".to_owned()),
                    };
                    RootWindow::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                });
                cx.spawn(async move |root, cx| {
                    if let Err(error) = task.await {
                        let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                    }
                }).detach();
            });
        }).detach();
    }

    fn designer_file_enabled(&self) -> bool {
        let effective = super::super::plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(), self.plugin_membership_pending,
        );
        super::super::file_search::enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    fn test_designer_file_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let destination = QueryDestination::capture(self, cx);
        let worker_query = query.clone();
        let worker_configuration = configuration.clone();
        let live = receipt.live.clone();
        let task = cx.background_executor().spawn(async move {
            if !live.load(Ordering::Acquire) || !worker_configuration.current() {
                return Err("The Designer test changed.".to_owned());
            }
            super::super::file_search::project_radial_typed_search(&worker_query)
                .ok_or_else(|| "The File Search query or directory is unavailable.".to_owned())
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !file_test_admitted(receipt.live.load(Ordering::Acquire), configuration.current(),
                    current_foreground_identity() == Some(native.identity), root.restart_admission.is_fenced())
                    || !destination.current(root, cx) {
                    return;
                }
                let scoped = match projection {
                    Ok(scoped) => scoped,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let (selection, row) = match root.freeze_designer_file_first(&query, &scoped) {
                    Ok(frozen) => frozen,
                    Err(error) if error == "No executable first launcher result is available"
                        && root.designer_file_projection_empty(&query, &scoped) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        let command = Command::Query(QueryCommand::Set { query, argument: None });
                        let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                            designer, host, receipt: receipt.clone(), configuration: configuration.clone(), epoch: destination.epoch,
                            previous_query: destination.previous_query.clone(), action, command, permit,
                            calculator_fallback: None, file: Some((None, scoped)), timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: None };
                        if root.designer_query_current(&reveal, window, cx) {
                            root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                        }
                        return;
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search")
                    || !scoped.matches(&query, &row.action) { return; }
                let FrozenBinding::Runtime { selected_action, action_id, .. } = &selection.binding else { return; };
                if selected_action != &row.action || *action_id != multi_launcher::universal_actions::action_ids::RESULT_EXECUTE { return; }
                let Ok(command) = multi_launcher::commands::parse_action(&row.action) else { return; };
                if !matches!(&command, Command::FileSearch(multi_launcher::commands::FileSearchCommand::Start(_) | multi_launcher::commands::FileSearchCommand::SetMode(_))) { return; }
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt: receipt.clone(), configuration: configuration.clone(), epoch: destination.epoch,
                    previous_query: destination.previous_query.clone(), action: row.action, command, permit,
                    calculator_fallback: None, file: Some((Some(selection.binding), scoped)), timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: None };
                if root.designer_query_current(&reveal, window, cx) {
                    root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
            });
        }).detach();
    }

    fn test_designer_tempfile_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) { return; }
        let destination = QueryDestination::capture(self, cx);
        let live = receipt.live.clone();
        let worker_configuration = configuration.clone();
        let admission = self.restart_admission.clone();
        let signal = self.search_command_epoch_signal.clone();
        let visibility = self.root_visibility.clone();
        let epoch = destination.epoch;
        let revision = destination.revision;
        let worker_query = query.clone();
        let task = cx.background_executor().spawn(async move {
            super::super::tempfile_search::RadialProjection::project_complete(&worker_query, || {
                live.load(Ordering::Acquire) && worker_configuration.current() && !admission.is_fenced()
                    && signal.load(Ordering::Acquire) == epoch
                    && visibility.request_revision.load(Ordering::Acquire) == revision
                    && current_foreground_identity() == Some(native.identity) && native_window_is_valid(native)
            }).map(Arc::new)
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
                    || root.restart_admission.is_fenced() || !destination.current(root, cx)
                    || !root.designer_source_current(designer, host, &receipt, window, cx) { return; }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let (action, command, binding) = match root.freeze_designer_tempfile_first(&query, &projection) {
                    Ok((binding, row, command)) => (row.action, command, Some(binding)),
                    Err(error) if error == "No executable first launcher result is available"
                        && root.designer_tempfile_empty(&query, &projection) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        (action, Command::Query(QueryCommand::Set { query, argument: None }), None)
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt, configuration, epoch: destination.epoch,
                    previous_query: destination.previous_query, action, command, permit,
                    calculator_fallback: None, file: None, window_test: None, timer_test: None, todo_test: None,
                    relationship_test: None, missing_test: None, tempfile_test: Some(DesignerTempfileTest { projection, binding }) };
                if root.designer_query_current(&reveal, window, cx) {
                    root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
            });
        }).detach();
    }

    fn test_designer_missing_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) { return; }
        let destination = QueryDestination::capture(self, cx);
        let root_path = self.app_data_root.clone();
        let revision = self.search_catalog.canonical_revision;
        let actions = self.search_catalog.canonical_saved.clone();
        let plugins = self.enabled_plugins.clone();
        let caps = self.enabled_capabilities.clone();
        let live = receipt.live.clone();
        let worker_configuration = configuration.clone();
        let admission = self.restart_admission.clone();
        let signal = self.search_command_epoch_signal.clone();
        let visibility = self.root_visibility.clone();
        let epoch = destination.epoch;
        let visible_revision = destination.revision;
        let executor = cx.background_executor().clone();
        let worker_query = query.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || live.load(Ordering::Acquire) && worker_configuration.current()
                && !admission.is_fenced() && signal.load(Ordering::Acquire) == epoch
                && visibility.request_revision.load(Ordering::Acquire) == visible_revision
                && current_foreground_identity() == Some(native.identity) && native_window_is_valid(native);
            super::super::missing_search::RadialProjection::project(root_path, worker_query, revision,
                actions, plugins, caps, &current, || executor.timer(std::time::Duration::from_millis(100)))
                .await.map(Arc::new)
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
                    || root.restart_admission.is_fenced() || !destination.current(root, cx)
                    || !root.designer_source_current(designer, host, &receipt, window, cx) { return; }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let (action, command, binding) = match root.freeze_designer_missing_first(&query, &projection) {
                    Ok((binding, row, index)) => {
                        let Some(command) = super::super::missing_search::edit_command(&row.action) else { return; };
                        (row.action, command, Some((binding, index)))
                    }
                    Err(error) if error == "No executable first launcher result is available"
                        && root.designer_missing_empty(&query, &projection) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        (action, Command::Query(QueryCommand::Set { query, argument: None }), None)
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt, configuration, epoch: destination.epoch,
                    previous_query: destination.previous_query, action, command, permit,
                    calculator_fallback: None, file: None, window_test: None, timer_test: None, todo_test: None,
                    relationship_test: None, missing_test: Some(DesignerMissingTest { projection, binding }), tempfile_test: None };
                if root.designer_query_current(&reveal, window, cx) {
                    root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
            });
        }).detach();
    }

    fn test_designer_relationship_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) { return; }
        let destination = QueryDestination::capture(self, cx);
        let effective = multi_launcher::common::query::split_action_filters(&query).0;
        let Some(request) = self.search_catalog.providers.radial_note_relationship_request(&effective, &self.todo_owner) else {
            self.launcher_search_error = Some("Note relationship source is unavailable.".into()); cx.notify(); return;
        };
        let live = receipt.live.clone();
        let worker_configuration = configuration.clone();
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !live.load(Ordering::Acquire) || !worker_configuration.current() || admission.is_fenced() { return None; }
            request.project().map(Arc::new)
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
                    || root.restart_admission.is_fenced() || !destination.current(root, cx)
                    || !root.designer_source_current(designer, host, &receipt, window, cx) { return; }
                let Some(projection) = projection else {
                    root.launcher_search_error = Some("Note relationship source changed.".into()); cx.notify(); return;
                };
                let (action, command, binding) = match root.freeze_designer_relationship_first(&query, &projection) {
                    Ok((binding, row, command)) => (row.action, command, Some(binding)),
                    Err(error) if error == "No executable first launcher result is available"
                        && root.designer_relationship_empty(&query, &projection) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        (action, Command::Query(QueryCommand::Set { query, argument: None }), None)
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt, configuration, epoch: destination.epoch,
                    previous_query: destination.previous_query, action, command, permit,
                    calculator_fallback: None, file: None, window_test: None, timer_test: None, todo_test: None,
                    relationship_test: Some(DesignerRelationshipTest { projection, binding }), missing_test: None, tempfile_test: None };
                if matches!(&reveal.relationship_test, Some(test) if test.binding.is_some()
                    && test.projection.mention_destination(&reveal.action)) {
                    let projection = reveal.relationship_test.as_ref().unwrap().projection.clone();
                    let live = reveal.receipt.live.clone();
                    let configuration = reveal.configuration.clone();
                    let admission = root.restart_admission.clone();
                    let task = cx.background_executor().spawn(async move {
                        projection.durable_mention_current(|| live.load(Ordering::Acquire)
                            && configuration.current() && !admission.is_fenced())
                    });
                    let root = cx.entity().downgrade();
                    cx.spawn_in(window, async move |_, cx| {
                        let durable = task.await;
                        let _ = root.update_in(cx, |root, window, cx| {
                            let source = root.designer_query_current(&reveal, window, cx);
                            let foreground = current_foreground_identity() == Some(native.identity) && native_window_is_valid(native);
                            if relationship_probe_accepted(durable, source, foreground) {
                                root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                            }
                        });
                    }).detach();
                    return;
                }
                if root.designer_query_current(&reveal, window, cx) {
                    root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
            });
        }).detach();
    }

    fn test_designer_todo_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) {
            return;
        }
        let destination = QueryDestination::capture(self, cx);
        let effective = multi_launcher::common::query::split_action_filters(&query).0;
        let navigation = ["todo", "todo view", "todo links"].iter().any(|q| effective.eq_ignore_ascii_case(q));
        let capture = if navigation { None } else {
            match super::super::radial_runtime::todo_query::Request::capture(self, &query) {
                Some(capture) => Some(capture),
                None => { self.launcher_search_error = Some("Todo source is unavailable.".into()); cx.notify(); return; }
            }
        };
        let live = receipt.live.clone();
        let worker_configuration = configuration.clone();
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !live.load(Ordering::Acquire) || !worker_configuration.current() || admission.is_fenced() {
                return Err("The Designer test changed.".to_owned());
            }
            capture.map(|request| request.project()).transpose().map(|p| p.map(Arc::new))
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
                    || root.restart_admission.is_fenced() || !destination.current(root, cx)
                    || !root.designer_source_current(designer, host, &receipt, window, cx) { return; }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let (action, command, todo_test) = if let Some(projection) = projection {
                    match root.freeze_designer_todo_first(&query, &projection) {
                        Ok((binding, row, _)) => {
                            let Ok(command) = multi_launcher::commands::parse_action(&row.action) else { return; };
                            (row.action, command, DesignerTodoTest::Selected { projection, binding })
                        }
                        Err(error) if error == "No executable first launcher result is available"
                            && root.designer_todo_projection_empty(&query, &projection) => {
                            let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                            let command = Command::Query(QueryCommand::Set { query, argument: None });
                            (action, command, DesignerTodoTest::Empty(projection))
                        }
                        Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                    }
                } else {
                    match root.freeze_designer_todo_navigation(&query) {
                        Ok((row, command)) => (row.action, command, DesignerTodoTest::Navigation),
                        Err(error) if error == "No executable first launcher result is available"
                            && root.designer_todo_navigation_empty(&query) => {
                            let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                            let command = Command::Query(QueryCommand::Set { query, argument: None });
                            (action, command, DesignerTodoTest::NavigationEmpty)
                        }
                        Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                    }
                };
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt, configuration, epoch: destination.epoch,
                    previous_query: destination.previous_query, action, command, permit,
                    calculator_fallback: None, file: None, window_test: None, timer_test: None,
                    todo_test: Some(todo_test), relationship_test: None, missing_test: None, tempfile_test: None };
                if root.designer_query_current(&reveal, window, cx) {
                    root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                }
            });
        }).detach();
    }

    fn test_designer_timer_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !configuration.current() || current_foreground_identity() != Some(native.identity)
            || !native_window_is_valid(native) || !self.designer_source_current(designer, host, &receipt, window, cx) {
            return;
        }
        let destination = QueryDestination::capture(self, cx);
        let mutation = super::super::timer_search::designer_requires_owner(&query);
        let capture = if mutation {
            match super::super::timer_search::RadialProjection::capture_designer(self, &query) {
                Some(capture) => Some(capture),
                None => { self.launcher_search_error = Some("Timer source is unavailable.".into()); cx.notify(); return; }
            }
        } else { None };
        let session = self.timer_session.clone();
        let live = receipt.live.clone();
        let worker_configuration = configuration.clone();
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !live.load(Ordering::Acquire) || !worker_configuration.current() || admission.is_fenced() {
                return Err("The Designer test changed.".to_owned());
            }
            capture.map(|(session, query, plugins, caps)|
                super::super::timer_search::RadialProjection::project(session, query, plugins, caps)
            ).transpose()
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity)
                    || !native_window_is_valid(native) || root.restart_admission.is_fenced()
                    || !destination.current(root, cx)
                    || !root.designer_source_current(designer, host, &receipt, window, cx)
                    || !match (&session, &root.timer_session) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    }
                { return; }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let frozen = root.freeze_designer_timer_first(&query, projection.as_ref());
                let (selected, row) = match frozen {
                    Ok(frozen) => frozen,
                    Err(error) if error == "No executable first launcher result is available"
                        && projection.as_ref().is_some_and(|p| root.designer_timer_projection_empty(&query, p)) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        let command = Command::Query(QueryCommand::Set { query, argument: None });
                        let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                            designer, host, receipt, configuration, epoch: destination.epoch,
                            previous_query: destination.previous_query, action, command, permit,
                            calculator_fallback: None, file: None, window_test: None,
                            timer_test: projection.map(DesignerTimerTest::Empty), todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None };
                        if root.designer_query_current(&reveal, window, cx) {
                            root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                        }
                        return;
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                if selected.as_ref().is_some_and(|selected| selected.is_show()) {
                    let Some(occurrence) = selected.as_ref().and_then(|row| row.occurrence()) else { return; };
                    let Some(projection) = projection else { return; };
                    let command = Command::Query(QueryCommand::Set { query: query.clone(), argument: None });
                    let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                        designer, host, receipt, configuration, epoch: destination.epoch,
                        previous_query: destination.previous_query, action: row.action, command, permit,
                        calculator_fallback: None, file: None, window_test: None,
                        timer_test: Some(DesignerTimerTest::Show { projection, occurrence }),
                        todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None };
                    if root.designer_query_current(&reveal, window, cx) {
                        root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                    }
                    return;
                }
                let Ok(Command::Timer(command)) = multi_launcher::commands::parse_action(&row.action) else { return; };
                if matches!(command, multi_launcher::commands::TimerCommand::TimerDialog | multi_launcher::commands::TimerCommand::AlarmDialog) {
                    let command = Command::Timer(command);
                    let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                        designer, host, receipt, configuration, epoch: destination.epoch,
                        previous_query: destination.previous_query, action: row.action, command, permit,
                        calculator_fallback: None, file: None, window_test: None,
                        timer_test: Some(DesignerTimerTest::Dialog), todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None };
                    if root.designer_query_current(&reveal, window, cx) {
                        root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                    }
                    return;
                }
                let Some(session) = session else { return; };
                let lane = if selected.is_none() {
                    let Some(lane) = super::super::timer_view::TypedTimerLane::acquire(root.timer_busy.clone(), root.timer_wake.clone()) else { return; };
                    Some(lane)
                } else { None };
                let epoch = root.claim_search_command_epoch();
                let signal = root.search_command_epoch_signal.clone();
                let visibility = root.root_visibility.clone();
                let admission = root.restart_admission.clone();
                let revision = destination.revision;
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                    timer_effect_current(receipt.live.load(Ordering::Acquire), configuration.current(),
                        admission.is_fenced(), signal.load(Ordering::Acquire), epoch,
                        visibility.request_revision.load(Ordering::Acquire), revision,
                        current_foreground_identity() == Some(native.identity) && native_window_is_valid(native)));
                let action = row.action;
                let preferences = root.external_launch_preferences.clone();
                let source = ActivationSource::RadialRelease;
                let task = cx.background_executor().spawn(async move {
                    let _permit = permit;
                    let _lane = lane;
                    let claimed = std::sync::atomic::AtomicBool::new(false);
                    let claim = || designer_effect_claim(current(), &claimed);
                    let prefs = multi_launcher::commands::LauncherRunPreferences {
                        clear_query_after_run: false, hide_after_run: false, refocus: false,
                    };
                    let outcome = if let Some(selected) = selected {
                        let Some(exact) = selected.occurrence else { return Err("Timer occurrence unavailable.".to_owned()); };
                        let Some(projection) = projection else { return Err("Timer projection unavailable.".to_owned()); };
                        if !current() || !projection.current() { return Err("Timer query changed.".to_owned()); }
                        let effect = if selected.is_cancel() {
                            session.cancel_typed_if(exact.id, exact.generation, exact.kind, exact.paused, || current(), claim)
                        } else {
                            session.set_timer_paused_if(exact.id, exact.generation, exact.kind, exact.paused,
                                || current(), claim)
                        }.map_err(anyhow::Error::msg).and_then(|changed| {
                                anyhow::ensure!(changed, "Timer changed; choose the current result again.");
                                Ok(())
                            });
                        multi_launcher::commands::CommandBus.complete_checked_timer_search_mutation(
                            selected.command(), &action, source, prefs, effect)
                    } else {
                        let effect = match &command {
                            multi_launcher::commands::TimerCommand::Start { duration, name } =>
                                session.start_typed_timer_if(duration, name, || current(), claim),
                            multi_launcher::commands::TimerCommand::AlarmSet { time, name } =>
                                session.start_typed_alarm_if(time, name, || current(), claim),
                            _ => return Err("Timer command changed.".to_owned()),
                        }.map(|_| ()).map_err(anyhow::Error::msg);
                        multi_launcher::commands::CommandBus.complete_checked_timer_start(
                            command, &action, &query, source, true, prefs, effect)
                    };
                    RootWindow::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                });
                cx.spawn(async move |root, cx| {
                    if let Err(error) = task.await {
                        let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                    }
                }).detach();
            });
        }).detach();
    }

    fn test_designer_calculator_query(
        &mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: TestReceipt, query: String, configuration: QueryConfigurationWitness,
        permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let destination = QueryDestination::capture(self, cx);
        let settings = self.search_catalog.calculator_settings.clone();
        let worker_query = query.clone();
        let worker_configuration = configuration.clone();
        let live = receipt.live.clone();
        let task = cx.background_executor().spawn(async move {
            if !live.load(Ordering::Acquire) || !worker_configuration.current() {
                return Err("The Designer test changed.".to_owned());
            }
            super::super::calculator_search::RadialProjection::project(&worker_query, settings.as_ref())
        });
        let root = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let projection = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !receipt.live.load(Ordering::Acquire) || !configuration.current()
                    || current_foreground_identity() != Some(native.identity) || root.restart_admission.is_fenced()
                    || !destination.current(root, cx) {
                    return;
                }
                let projection = match projection {
                    Ok(projection) => projection,
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let frozen = root.freeze_radial_calculator_first(&query, &projection);
                let (binding, row) = match frozen {
                    Ok(frozen) => frozen,
                    Err(error) if empty_calculator_fallback(&error, projection.rows.is_empty()) => {
                        let action = Action { label: query.clone(), desc: String::new(), action: format!("query:{query}"), args: None };
                        let command = Command::Query(QueryCommand::Set { query, argument: None });
                        let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                            designer, host, receipt, configuration, epoch: destination.epoch,
                            previous_query: destination.previous_query.clone(), action, command, permit,
                            calculator_fallback: Some(projection), file: None, timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: None };
                        if root.designer_query_current(&reveal, window, cx) {
                            root.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal));
                        }
                        return;
                    }
                    Err(error) => { root.launcher_search_error = Some(error); cx.notify(); return; }
                };
                let FrozenBinding::Runtime { identity: Some(identity), .. } = &binding.binding else { return; };
                let Some(identity @ (RuntimeTargetIdentity::CalculatorScalar { .. } | RuntimeTargetIdentity::CalculatorHistory { .. })) = Some(identity.clone()) else {
                    root.launcher_search_error = Some("The first result needs its own checked test destination.".into()); cx.notify(); return;
                };
                let Ok(command) = multi_launcher::commands::parse_action(&row.action) else { return; };
                if !super::super::calculator_search::radial_command_matches(&identity, &row.action, &command) { return; }
                let reveal = QueryReveal { foreground: native.identity, revision: destination.revision,
                    designer, host, receipt: receipt.clone(), configuration: configuration.clone(), epoch: destination.epoch,
                    previous_query: destination.previous_query.clone(), action: row.action.clone(), command: command.clone(), permit, calculator_fallback: None, file: None, timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: None };
                if !root.designer_query_current(&reveal, window, cx) { return; }
                let admission = root.restart_admission.clone();
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || receipt.live.load(Ordering::Acquire)
                    && configuration.current() && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity));
                let preferences = root.external_launch_preferences.clone();
                let source = ActivationSource::RadialRelease;
                let action = row.action;
                let task = cx.background_executor().spawn(async move {
                    let _permit = reveal.permit;
                    let Command::Calculator(command) = command else { return Err("Calculator command changed".to_owned()); };
                    let effect = super::super::calculator_search::checked_radial_effect(&identity, current.as_ref());
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_calculator_result(command, &action, source, effect,
                        multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false });
                    RootWindow::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                });
                cx.spawn(async move |root, cx| {
                    if let Err(error) = task.await {
                        let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                    }
                }).detach();
            });
        }).detach();
    }

    fn designer_terminal_action(&self, query: &str) -> Result<Action, String> {
        let (_, row) = self.freeze_radial_first(query)?;
        if !terminal_test_origin(&row.origin) {
            return Err("The first result requires its own checked test destination.".into());
        }
        Ok(row.action)
    }

    fn designer_source_current(&self, designer: gpui::EntityId, designer_host: WindowId,
        receipt: &TestReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((host, view)) = &self.radial_designer else { return false; };
        if !designer_host_admitted(host.window_id() == designer_host && view.entity_id() == designer,
            self.root_window == Some(window.window_handle()), self.gesture_query_destination_available(window, cx),
            window.has_active_prompt(), self.dashboard_body_owned(cx), self.restart_admission.is_fenced()) {
            return false;
        }
        let view = view.read(cx);
        let candidate = match &view.action_picker {
            Some(picker) if picker.slot == receipt.slot => candidate_as_rendered(picker, cx),
            Some(_) => return false,
            None => current_binding(&view.session, &receipt.selection, receipt.slot),
        };
        view.action_picker_admitted() && receipt.matches(&view.session,
            view.action_picker.as_ref().map(|picker| picker.value.entity_id()), candidate.as_ref())
    }

    pub(in crate::gpui_frontend) fn designer_query_current(
        &self, reveal: &QueryReveal, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let current = self.designer_source_current(reveal.designer, reveal.host, &reveal.receipt, window, cx);
        presentation_authorized(current, reveal.configuration_current(), reveal.epoch,
            self.search_command_epoch, &reveal.previous_query, self.query.read(cx).value().as_str())
    }

    pub(in crate::gpui_frontend) fn deliver_designer_query(
        &mut self, reveal: QueryReveal, accepted_revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), QueryDeliveryError> {
        use QueryDeliveryError::Stale;
        if !self.designer_query_current(&reveal, window, cx) || !window.is_window_active()
            || checked_native_window(window).map_err(Stale)? != self.native_window {
            return Err(Stale("The Designer test destination changed.".into()));
        }
        if let Some(test) = &reveal.tempfile_test {
            // RootVisibility acknowledges every accepted reveal with a new revision,
            // including a request to reveal an already visible root.
            if !tempfile_accepted_reveal_revision(reveal.revision, accepted_revision,
                self.root_visibility.request_revision.load(Ordering::Acquire))
                || !self.root_visibility.is_current(accepted_revision, true) {
                return Err(Stale("The Temporary files reveal was superseded.".into()));
            }
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The Temporary files binding changed.".into()));
            };
            if let Some(binding) = &test.binding {
                let (fresh, row, command) = self.freeze_designer_tempfile_first(query, &test.projection).map_err(Stale)?;
                if &fresh != binding || row.action != reveal.action || command != reveal.command {
                    return Err(Stale("The first Temporary files result changed.".into()));
                }
                let native = self.native_window.ok_or_else(|| Stale("The launcher is unavailable.".into()))?;
                if !self.tempfile_designer_host_current(native, window, cx) {
                    return Err(Stale("The Temporary files destination changed.".into()));
                }
                if !matches!(command, Command::Query(QueryCommand::Set { .. })) {
                    let previous_epoch = self.search_command_epoch;
                    let epoch = previous_epoch.wrapping_add(1).max(1);
                    let signal = self.search_command_epoch_signal.clone();
                    let visibility = self.root_visibility.clone();
                    let direct_visibility = visibility.clone();
                    let admission = self.restart_admission.clone();
                    let revision = accepted_revision;
                    let live = reveal.receipt.live.clone();
                    let effect_claimed = reveal.receipt.effect_claimed.clone();
                    let configuration = reveal.configuration.clone();
                    let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                        let actual = signal.load(Ordering::Acquire);
                        live.load(Ordering::Acquire) && configuration.current() && !admission.is_fenced()
                            && (actual == previous_epoch || actual == epoch)
                            && visibility.request_revision.load(Ordering::Acquire) == revision
                    });
                    if matches!(&command, Command::Storage(multi_launcher::commands::StorageCommand::TempfileClear
                        | multi_launcher::commands::StorageCommand::TempfileDialog)) {
                        let ui = super::super::tempfile_search::UiReveal { action: row.action,
                            query: query.clone(), source: ActivationSource::RadialRelease, command };
                        self.dispatch_radial_tempfile_ui(&ui, current, window, cx)
                            .map_err(|error| Stale(error.to_string()))?;
                    } else {
                        if !current() {
                            return Err(Stale("The Temporary files destination changed.".into()));
                        }
                        let listed = if super::super::tempfile_search::requires_listed_target(&command) {
                            Some(test.projection.select(&row.action)
                                .ok_or_else(|| Stale("The selected Temporary file changed.".into()))?)
                        } else { None };
                        let permit = self.restart_admission.admit().ok_or_else(|| Stale("Restart is in progress.".into()))?;
                        let preferences = self.external_launch_preferences.clone();
                        let action = row.action;
                        let history_query = query.clone();
                        let task = cx.background_executor().spawn(async move {
                            let _permit = permit;
                            let direct_current = || current()
                                && RootWindow::tempfile_designer_direct_host_current(&direct_visibility, revision, native);
                            // Admit the worker once before any file creation. The distinct
                            // effect claim remains available at the checked association or mutation.
                            if !designer_effect_claim(direct_current(), &effect_claimed) {
                                return Err("The Temporary files destination changed or was already dispatched.".into());
                            }
                            let association_claimed = std::sync::atomic::AtomicBool::new(false);
                            let claim = || designer_effect_claim(direct_current(), &association_claimed);
                            let outcome = super::super::tempfile_search::execute_radial(command, &action, listed.as_ref(),
                                ActivationSource::RadialRelease, &preferences, &direct_current, claim);
                            RootWindow::bookkeep_radial_outcome(outcome, action, history_query,
                                ActivationSource::RadialRelease, preferences.history_limit)
                        });
                        cx.spawn(async move |root, cx| {
                            if let Err(error) = task.await {
                                let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                            }
                        }).detach();
                    }
                    self.claim_search_command_epoch();
                    return Ok(());
                }
            } else if !self.designer_tempfile_empty(query, &test.projection)
                || !self.freeze_designer_tempfile_first(query, &test.projection)
                    .is_err_and(|error| error == "No executable first launcher result is available") {
                return Err(Stale("The empty Temporary files result changed.".into()));
            }
        }
        if let Some(test) = &reveal.missing_test {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The Missing test binding changed.".into()));
            };
            if let Some((binding, index)) = &test.binding {
                let (fresh, row, fresh_index) = self.freeze_designer_missing_first(query, &test.projection).map_err(Stale)?;
                let command = super::super::missing_search::edit_command(&row.action)
                    .ok_or_else(|| Stale("The Missing target cannot be edited.".into()))?;
                if &fresh != binding || fresh_index != *index || row.action != reveal.action || command != reveal.command {
                    return Err(Stale("The first Missing target changed.".into()));
                }
                let previous_epoch = self.search_command_epoch;
                let epoch = previous_epoch.wrapping_add(1).max(1);
                let signal = self.search_command_epoch_signal.clone();
                let visibility = self.root_visibility.clone();
                let admission = self.restart_admission.clone();
                let revision = reveal.revision;
                let live = reveal.receipt.live.clone();
                let configuration = reveal.configuration.clone();
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                    let actual = signal.load(Ordering::Acquire);
                    live.load(Ordering::Acquire) && configuration.current() && !admission.is_fenced()
                        && (actual == previous_epoch || actual == epoch)
                        && visibility.request_revision.load(Ordering::Acquire) == revision
                });
                self.dispatch_radial_missing(binding, test.projection.clone(), *index, current, window, cx)
                    .map_err(|error| Stale(error.to_string()))?;
                self.claim_search_command_epoch();
                return Ok(());
            }
            if !self.designer_missing_empty(query, &test.projection)
                || !self.freeze_designer_missing_first(query, &test.projection)
                    .is_err_and(|error| error == "No executable first launcher result is available") {
                return Err(Stale("The empty Missing result changed.".into()));
            }
        }
        if let Some(test) = &reveal.relationship_test {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The Note relationship binding changed.".into()));
            };
            if let Some(binding) = &test.binding {
                let (fresh, row, command) = self.freeze_designer_relationship_first(query, &test.projection).map_err(Stale)?;
                if !relationship_result_matches(&fresh, binding, &row.action, &reveal.action, &command, &reveal.command) {
                    return Err(Stale("The first Note relationship result changed.".into()));
                }
                let previous_epoch = self.search_command_epoch;
                let epoch = previous_epoch.wrapping_add(1).max(1);
                let signal = self.search_command_epoch_signal.clone();
                let visibility = self.root_visibility.clone();
                let admission = self.restart_admission.clone();
                let revision = reveal.revision;
                let live = reveal.receipt.live.clone();
                let configuration = reveal.configuration.clone();
                let projection = test.projection.clone();
                let effective = multi_launcher::common::query::split_action_filters(query).0;
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                    let actual = signal.load(Ordering::Acquire);
                    live.load(Ordering::Acquire) && configuration.current() && !admission.is_fenced()
                        && (actual == previous_epoch || actual == epoch)
                        && visibility.request_revision.load(Ordering::Acquire) == revision && projection.current()
                });
                if matches!(&row.origin, LauncherResultOrigin::Note { .. }) {
                    let history = super::super::radial_saved_actions::NoteHistory {
                        action: row.action, query: query.clone(), source: ActivationSource::RadialRelease,
                        limit: self.external_launch_preferences.history_limit,
                    };
                    self.dispatch_radial_saved_action(binding, &command, None, current, Some(history), window, cx)
                        .map_err(|error| Stale(error.to_string()))?;
                    self.claim_search_command_epoch();
                    return Ok(());
                }
                let mention = super::super::radial_saved_actions::MentionReveal {
                    projection: test.projection.clone(), action: row.action, source: ActivationSource::RadialRelease,
                };
                if !self.search_catalog.providers.radial_note_relationship_current(&mention.projection, &effective) {
                    return Err(Stale("The Note relationship source changed.".into()));
                }
                self.dispatch_radial_mention(binding, &command, &mention, current, window, cx)
                    .map_err(|error| Stale(error.to_string()))?;
                self.claim_search_command_epoch();
                return Ok(());
            }
            if !self.designer_relationship_empty(query, &test.projection)
                || !self.freeze_designer_relationship_first(query, &test.projection)
                    .is_err_and(|error| error == "No executable first launcher result is available") {
                return Err(Stale("The empty Note relationship result changed.".into()));
            }
        }
        if let Some(test) = &reveal.todo_test {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The Todo test binding changed.".into()));
            };
            if !self.todo_edit_search_enabled() { return Err(Stale("Todo search is disabled.".into())); }
            match test {
                DesignerTodoTest::NavigationEmpty => {
                    if !self.designer_todo_navigation_empty(query)
                        || !self.freeze_designer_todo_navigation(query)
                            .is_err_and(|error| error == "No executable first launcher result is available") {
                        return Err(Stale("The empty Todo navigation changed.".into()));
                    }
                }
                DesignerTodoTest::Empty(projection) => {
                    if !self.designer_todo_projection_empty(query, projection)
                        || !self.freeze_designer_todo_first(query, projection)
                            .is_err_and(|error| error == "No executable first launcher result is available") {
                        return Err(Stale("The empty Todo result changed.".into()));
                    }
                }
                DesignerTodoTest::Navigation => {
                    let (row, command) = self.freeze_designer_todo_navigation(query).map_err(Stale)?;
                    if row.action != reveal.action || command != reveal.command {
                        return Err(Stale("The Todo navigation changed.".into()));
                    }
                    match command {
                        Command::Todo(multi_launcher::commands::TodoCommand::Dialog) => {
                            todo_navigation_result(self.open_todo_list_view_checked(window, cx), "dialog")?;
                            self.claim_search_command_epoch();
                            return Ok(());
                        }
                        Command::Todo(multi_launcher::commands::TodoCommand::View) => {
                            todo_navigation_result(self.open_todo_view_checked(window, cx), "view")?;
                            self.claim_search_command_epoch();
                            return Ok(());
                        }
                        Command::Query(QueryCommand::Set { .. }) => {}
                        _ => return Err(Stale("The Todo navigation changed.".into())),
                    }
                }
                DesignerTodoTest::Selected { projection, binding } => {
                    let (fresh, row, selected) = self.freeze_designer_todo_first(query, projection).map_err(Stale)?;
                    let command = multi_launcher::commands::parse_action(&row.action)
                        .map_err(|error| Stale(error.to_string()))?;
                    if &fresh != binding || row.action != reveal.action || command != reveal.command
                        || !selected.matches_binding(binding) {
                        return Err(Stale("The first Todo result changed.".into()));
                    }
                    let previous_epoch = self.search_command_epoch;
                    let epoch = previous_epoch.wrapping_add(1).max(1);
                    let signal = self.search_command_epoch_signal.clone();
                    let visibility = self.root_visibility.clone();
                    let admission = self.restart_admission.clone();
                    let revision = reveal.revision;
                    let live = reveal.receipt.live.clone();
                    let configuration = reveal.configuration.clone();
                    let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                        { live.load(Ordering::Acquire) && configuration.current()
                            && !admission.is_fenced() && {
                                let current_epoch = signal.load(Ordering::Acquire);
                                current_epoch == previous_epoch || current_epoch == epoch
                            }
                            && visibility.request_revision.load(Ordering::Acquire) == revision });
                    let todo = super::super::radial_saved_actions::TodoReveal {
                        projection: projection.clone(), selected,
                        source: ActivationSource::RadialRelease, launcher_query: reveal.previous_query,
                    };
                    self.dispatch_radial_todo(binding, &todo, current, window, cx)
                        .map_err(|error| Stale(error.to_string()))?;
                    self.claim_search_command_epoch();
                    return Ok(());
                }
            }
        }
        if let Some(test) = &reveal.timer_test {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The Timer test binding changed.".into()));
            };
            match test {
                DesignerTimerTest::Show { projection, occurrence } => {
                    let (selected, row) = self.freeze_designer_timer_first(query, Some(projection)).map_err(Stale)?;
                    if !selected.is_some_and(|selected| selected.is_show() && selected.occurrence() == Some(*occurrence))
                        || row.action != reveal.action
                        || reveal.command != Command::Query(QueryCommand::Set { query: query.clone(), argument: None })
                        || !self.show_timer_checked(*occurrence, window, cx)
                    {
                        return Err(Stale("The selected Timer changed.".into()));
                    }
                    self.claim_search_command_epoch();
                    return Ok(());
                }
                DesignerTimerTest::StopwatchEmpty(projection) => {
                    if !projection.rows().is_empty() || !projection.root_current(self, query)
                        || !self.freeze_designer_stopwatch_first(query, projection)
                            .is_err_and(|error| error == "No executable first launcher result is available") {
                        return Err(Stale("The empty Stopwatch result changed.".into()));
                    }
                }
                DesignerTimerTest::Empty(projection) => {
                    if !self.designer_timer_projection_empty(query, projection)
                        || !self.freeze_designer_timer_first(query, Some(projection))
                            .is_err_and(|error| error == "No executable first launcher result is available") {
                        return Err(Stale("The empty Timer result changed.".into()));
                    }
                }
                DesignerTimerTest::Dialog => {
                    let (_, row) = self.freeze_designer_timer_first(query, None).map_err(Stale)?;
                    let Ok(Command::Timer(command)) = multi_launcher::commands::parse_action(&row.action) else {
                        return Err(Stale("The Timer command changed.".into()));
                    };
                    if row.action != reveal.action || reveal.command != Command::Timer(command.clone()) {
                        return Err(Stale("The Timer dialog changed.".into()));
                    }
                    let alarm = match command {
                        multi_launcher::commands::TimerCommand::TimerDialog => false,
                        multi_launcher::commands::TimerCommand::AlarmDialog => true,
                        _ => return Err(Stale("The Timer dialog changed.".into())),
                    };
                    if !self.open_timer_checked(alarm, window, cx) {
                        return Err(Stale("The Timer workspace declined the test.".into()));
                    }
                    self.claim_search_command_epoch();
                    return Ok(());
                }
            }
        }
        if let Some(test) = &reveal.window_test {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The window test binding changed.".into()));
            };
            if !self.designer_window_enabled() || !(test.current)() {
                return Err(Stale("The window test changed.".into()));
            }
            if let Some(close) = &test.close {
                let (_, result, row, command) = self.freeze_designer_window_first(query, &test.projection).map_err(Stale)?;
                if row != close.row || test.projection.generation != close.generation
                    || result.action != reveal.action || command != reveal.command {
                    return Err(Stale("The first window close result changed.".into()));
                }
                return self.show_radial_window_close_review(close.clone(), test.current.clone(), window, cx)
                    .map_err(|error| Stale(error.to_string()));
            }
            if !self.designer_window_projection_empty(query, &test.projection)
                || !self.freeze_designer_window_first(query, &test.projection)
                    .is_err_and(|error| error == "No executable first launcher result is available") {
                return Err(Stale("The empty window result changed.".into()));
            }
        }
        if let Some((binding, scoped)) = &reveal.file {
            let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding else {
                return Err(Stale("The File Search test binding changed.".into()));
            };
            if !self.designer_file_enabled()
                || !scoped.matches(query, scoped.action()) {
                return Err(Stale("The File Search test changed.".into()));
            }
            if binding.is_none() {
                if !self.freeze_designer_file_first(query, scoped).is_err_and(|error| error == "No executable first launcher result is available")
                    || !self.designer_file_projection_empty(query, scoped) {
                    return Err(Stale("The empty File Search result changed.".into()));
                }
            } else {
            let binding = binding.as_ref().ok_or_else(|| Stale("The File Search binding changed.".into()))?;
            let (selection, row) = self.freeze_designer_file_first(query, scoped).map_err(Stale)?;
            if &selection.binding != binding
                || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search")
                || row.action != reveal.action || !scoped.matches(query, &row.action)
                || !matches!(&selection.binding, FrozenBinding::Runtime { selected_action, action_id, .. }
                    if selected_action == &row.action && *action_id == multi_launcher::universal_actions::action_ids::RESULT_EXECUTE) {
                return Err(Stale("The first File Search result changed.".into()));
            }
            let live = reveal.receipt.live.clone();
            let configuration = reveal.configuration.clone();
            let admission = self.restart_admission.clone();
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                live.load(Ordering::Acquire) && configuration.current() && !admission.is_fenced());
            let receipt = super::super::file_search::checked_file_search_receipt(binding, scoped.clone(), current)
                .map_err(|error| Stale(error.to_string()))?;
            self.claim_search_command_epoch();
            return self.open_radial_file_search(receipt, window, cx)
                .map_err(|error| QueryDeliveryError::Dispatched(error.to_string()));
            }
        }
        if reveal.file.is_none() && reveal.window_test.is_none() && reveal.timer_test.is_none() && reveal.todo_test.is_none() && reveal.relationship_test.is_none() && reveal.missing_test.is_none() && reveal.tempfile_test.is_none() && let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &reveal.receipt.binding {
            if let Some(projection) = &reveal.calculator_fallback {
                let result = self.freeze_radial_calculator_first(query, projection);
                if !result.is_err_and(|error| error == "No executable first launcher result is available") {
                    return Err(Stale("The empty query result changed.".into()));
                }
            } else if self.designer_terminal_action(query).map_err(Stale)? != reveal.action || !reveal.configuration.current() {
                return Err(Stale("The first query result changed.".into()));
            }
        }
        let source = ActivationSource::RadialRelease;
        let route = classify_installed_search_command(&reveal.command, source)
            .map_err(|_| Stale("The test command changed.".into()))?;
        if !test_utility_route(&route) { return Err(Stale("The test destination changed.".into())); }
        self.claim_search_command_epoch();
        self.dispatch_search_utility(InstalledSearchInvocation {
            invocation: multi_launcher::commands::CommandInvocation {
                command: reveal.command, original_action: reveal.action, source, query_override: None,
            }, route,
        }, reveal.permit, window, cx).map_err(QueryDeliveryError::Dispatched)
    }

    fn test_contextual_binding(&mut self, designer: gpui::EntityId, host: WindowId, native: NativeWindow,
        receipt: &TestReceipt, binding: ActionBinding, targets: ContextualTestTargets, confirmed: bool,
        configuration: QueryConfigurationWitness, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        use multi_launcher::commands::SystemCommand;
        use multi_launcher::radial::bindings::{RadialBindingResolver, selected_window};
        use multi_launcher::window_catalog::{WindowNativeIdentity, current_switch_window};
        use multi_launcher::universal_actions::UniversalActionOperation;
        let ActionBinding::Contextual { selector, .. } = &binding else { return Err("The test binding changed.".into()); };
        if !self.designer_source_current(designer, host, receipt, window, cx)
            || current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
            || window.has_active_prompt() || window.has_active_dialog(cx) || !configuration.current() {
            return Err("The Designer test is no longer current.".into());
        }
        let selected = selected_window(&targets.invocation, selector).ok_or("The contextual target was unavailable when the Designer opened.")?;
        let pinned = targets.selected(selector).ok_or("The contextual target was not captured.")?.clone();
        let (descriptor, live) = current_switch_window(selected.hwnd).ok_or("The contextual window is no longer available.")?;
        let birth = multi_launcher::window_catalog::process_creation_filetime(selected.pid);
        if !contextual_identity_current(selected, &pinned, &live, birth, std::process::id()) {
            return Err("The contextual window changed. Reopen the Designer to capture it again.".into());
        }
        let catalog = self.radial_catalog("", receipt.generation.0).0;
        let resolved = RadialBindingResolver::new(&catalog, &UniversalActionRegistry)
            .resolve(&binding, &targets.invocation, "").map_err(|error| format!("{error:?}"))?;
        if resolved.action.target != (ActionTarget::Window { hwnd: selected.hwnd as isize }) {
            return Err("The contextual action target changed.".into());
        }
        let UniversalActionOperation::Command { command, .. } = resolved.action.operation else {
            return Err("The contextual action has no checked window owner.".into());
        };
        let closing = match command {
            Command::System(SystemCommand::WindowSwitch(hwnd)) if hwnd == selected.hwnd as isize => false,
            Command::System(SystemCommand::WindowClose(hwnd)) if hwnd == selected.hwnd as isize => true,
            _ => return Err("The contextual action changed.".into()),
        };
        if closing && descriptor.title != selected.title {
            return Err("The contextual window title changed. Reopen the Designer to capture it again.".into());
        }
        if !contextual_review_admitted(closing, self.require_confirm_destructive, confirmed) {
            return Err("Closing this window requires confirmation.".into());
        }
        let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
        if !contextual_effect_claim(&receipt.live, &receipt.effect_claimed) {
            return Err("The contextual test was already dispatched or canceled.".into());
        }
        let initiating = WindowNativeIdentity { hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let live = receipt.live.clone();
        let target_pid = pinned.window.native.pid;
        let target_birth = pinned.process_birth;
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || live.load(Ordering::Acquire)
            && configuration.current() && !admission.is_fenced() && visibility.request_revision.load(Ordering::Acquire) == revision
            && multi_launcher::window_catalog::process_creation_filetime(target_pid) == Some(target_birth));
        let action = Action { label: descriptor.title.clone(), desc: "Windows".into(),
            action: format!("window:{}:{}", if closing { "close" } else { "switch" }, selected.hwnd), args: None };
        let preferences = self.external_launch_preferences.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            if !current() { return Err("The contextual target changed before dispatch.".to_owned()); }
            let prefs = multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false };
            let outcome = if closing {
                let hwnd = pinned.window.native.hwnd as isize;
                let effect = multi_launcher::window_close::post_checked_window_close(multi_launcher::window_close::CheckedWindowClose {
                    initiating, selected: pinned.window, published_title: descriptor.title, is_current: current,
                }).map_err(anyhow::Error::new);
                multi_launcher::commands::CommandBus.complete_checked_window_close(hwnd, &action, ActivationSource::RadialRelease, effect, prefs)
            } else {
                let hwnd = pinned.window.native.hwnd as isize;
                let effect = multi_launcher::window_activation::activate_checked_window_switch(multi_launcher::window_activation::CheckedWindowSwitch {
                    initiating, selected: pinned.window, is_current: current,
                }).map_err(anyhow::Error::new);
                multi_launcher::commands::CommandBus.complete_checked_window_switch(hwnd, &action, ActivationSource::RadialRelease, effect, prefs)
            };
            RootWindow::bookkeep_radial_outcome(outcome, action, String::new(), ActivationSource::RadialRelease, preferences.history_limit)
        });
        cx.spawn(async move |root, cx| {
            if let Err(error) = task.await { let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); }); }
        }).detach();
        Ok(())
    }

    fn test_designer_binding(
        &mut self, designer: gpui::EntityId, designer_host: WindowId,
        native: NativeWindow, receipt: &TestReceipt, binding: ActionBinding, targets: ContextualTestTargets,
        confirmed: bool, window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.restart_admission.is_fenced()
            || !self.radial_designer.as_ref().is_some_and(|(host, view)|
                host.window_id() == designer_host && view.entity_id() == designer)
            || !self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            || !self.native_window.is_some_and(native_window_is_valid)
            || !self.gesture_query_destination_available(window, cx) {
            return Err("The Designer or launcher host is no longer available for testing.".into());
        }

        let configuration = QueryConfigurationWitness::capture(self);
        if matches!(binding, ActionBinding::Contextual { .. }) {
            return self.test_contextual_binding(designer, designer_host, native, receipt, binding,
                targets, confirmed, configuration, window, cx);
        }
        if let ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } = &binding {
            let effective = multi_launcher::common::query::split_action_filters(query).0;
            if super::super::tempfile_search::supported_query(query)
                || !super::super::search_providers::tempfile_rows(query, None, None).is_empty()
            {
                if !super::super::tempfile_search::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                    || self.plugin_membership_pending.is_some_and(|p| p.id() == "tempfile")
                { return Err("Temporary files search is disabled.".into()); }
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_tempfile_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::missing_search::query_is_missing(query) {
                if !super::super::missing_search::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                    || self.plugin_membership_pending.is_some_and(|p| p.id() == "missing")
                { return Err("Missing search is disabled.".into()); }
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_missing_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::search_providers::note_relationship_query(&effective) {
                if self.plugin_membership_pending.is_some_and(|p| p.id() == "notes")
                    || self.enabled_plugins.as_ref().is_some_and(|p| !p.contains("notes"))
                    || !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "notes")
                { return Err("Note search is disabled.".into()); }
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_relationship_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            let todo_navigation = ["todo", "todo view", "todo links"].iter()
                .any(|q| effective.eq_ignore_ascii_case(q));
            if todo_navigation || super::super::todo_links::is_query(query)
                || multi_launcher::plugins::todo::todo_edit_filter(&effective).is_some()
            {
                if !self.todo_edit_search_enabled() { return Err("Todo search is disabled.".into()); }
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_todo_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::stopwatch_search::DesignerProjection::applies(query) {
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_stopwatch_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::timer_search::designer_requires_owner(query) || super::super::timer_search::bare_query(query) {
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_timer_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::window_search::query_is_windows(query) && self.designer_window_enabled() {
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_window_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::file_search::typed_query(query) && self.designer_file_enabled() {
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_file_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
            if super::super::calculator_search::eligible_query(query) {
                let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
                self.test_designer_calculator_query(designer, designer_host, native, receipt.clone(), query.clone(),
                    configuration, permit, window, cx);
                return Ok(());
            }
        }
        let (action, command) = match binding {
            ActionBinding::LauncherQuery { query, mode: QueryRunMode::OpenLauncher } => {
                let action = Action { label: query.clone(), desc: String::new(),
                    action: format!("query:{query}"), args: None };
                (action, Command::Query(QueryCommand::Set { query, argument: None }))
            }
            ActionBinding::LauncherQuery { query, mode: QueryRunMode::ExecuteFirst } => {
                let action = self.designer_terminal_action(&query)?;
                let command = multi_launcher::commands::parse_action(&action)
                    .map_err(|error| error.to_string())?;
                (action, command)
            }
            ActionBinding::ExactCommand { command, args } => {
                let action = Action { label: command.clone(), desc: String::new(), action: command, args };
                let command = multi_launcher::commands::parse_action(&action)
                    .map_err(|error| error.to_string())?;
                (action, command)
            }
            ActionBinding::Persisted { action } => {
                use multi_launcher::universal_actions::UniversalActionOperation;
                let catalog = self.radial_catalog("", receipt.generation.0).0;
                let context = ActionResolutionContext::new(ActionSurface::RadialMenu, "");
                let resolved = catalog.resolve(&action, &UniversalActionRegistry, &context)
                    .map_err(|error| error.to_string())?;
                if !resolved.action.is_available() || resolved.action.safety == ActionSafety::Destructive {
                    return Err("This saved action needs its checked target or confirmation owner.".into());
                }
                match resolved.action.operation {
                    UniversalActionOperation::InvokePrimary(action) => {
                        let command = multi_launcher::commands::parse_action(&action)
                            .map_err(|error| error.to_string())?;
                        (action, command)
                    }
                    UniversalActionOperation::Command { command, original_action } => (original_action, command),
                    UniversalActionOperation::UiIntent(_) =>
                        return Err("This saved action requires its own checked UI owner.".into()),
                }
            }
            ActionBinding::Contextual { .. } =>
                return Err("Contextual tests require an authoring foreground target receipt.".into()),
        };
        let source = ActivationSource::RadialRelease;
        let route = classify_installed_search_command(&command, source)
            .map_err(|_| "This command requires a checked authoring dispatch owner.".to_string())?;
        if !test_utility_route(&route) {
            return Err("This command requires a checked authoring dispatch owner.".into());
        }
        let permit = self.restart_admission.admit().ok_or("Restart is in progress.")?;
        if !configuration.current() { return Err("The launcher configuration changed.".into()); }
        if matches!(route, InstalledSearchRoute::QuerySet(_) | InstalledSearchRoute::Help) {
            if self.dashboard_body_owned(cx) || window.has_active_prompt() {
                return Err("The launcher is busy.".into());
            }
            let reveal = QueryReveal {
                foreground: native.identity, revision: self.root_visibility.request_revision.load(Ordering::Acquire),
                designer, host: designer_host, receipt: receipt.clone(), configuration,
                epoch: self.search_command_epoch, previous_query: self.query.read(cx).value().to_string(),
                action, command, permit, calculator_fallback: None, file: None, timer_test: None, todo_test: None, relationship_test: None, missing_test: None, tempfile_test: None, window_test: None,
            };
            return self.root_visibility.queue_visible(RootVisibilityRequest::DesignerQuery(reveal))
                .then_some(()).ok_or_else(|| "The launcher could not accept the test query.".into());
        }
        self.claim_search_command_epoch();
        let result = self.dispatch_search_utility(InstalledSearchInvocation {
            invocation: multi_launcher::commands::CommandInvocation {
                command, original_action: action, source, query_override: None,
            },
            route,
        }, permit, window, cx);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn contextual_fixture() -> (multi_launcher::radial::context::WindowIdentity, multi_launcher::window_catalog::WindowSwitchIdentity) {
        use multi_launcher::radial::context::WindowIdentity;
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let window = WindowIdentity { hwnd: 42, pid: 7, process_name: Some("editor.exe".into()),
            process_path: Some("editor.exe".into()), class_name: Some("Editor".into()), title: "Document".into() };
        let identity = WindowSwitchIdentity {
            native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity { hwnd: 42, pid: 7, executable: window.process_name.clone(),
                process_path: window.process_path.clone(), class_name: window.class_name.clone() },
        };
        (window, identity)
    }

    #[::core::prelude::v1::test]
    fn contextual_selectors_use_only_their_captured_target() {
        let (window, identity) = contextual_fixture();
        let mut invocation = multi_launcher::radial::context::InvocationContext::empty(1);
        invocation.foreground = Some(window.clone());
        let targets = ContextualTestTargets { invocation, native: [Some(PinnedContextualTarget { window: identity, process_birth: 123 }), None, None] };
        assert!(targets.selected(&TargetSelector::CapturedForeground).is_some());
        assert!(targets.selected(&TargetSelector::UnderPointer).is_none());
        assert!(targets.selected(&TargetSelector::LastExternal).is_none());
        assert!(multi_launcher::radial::bindings::selected_window(&targets.invocation, &TargetSelector::UnderPointer).is_none());
    }

    #[::core::prelude::v1::test]
    fn contextual_identity_rejects_reused_handles_processes_and_own_windows() {
        let (window, identity) = contextual_fixture();
        let pinned = PinnedContextualTarget { window: identity.clone(), process_birth: 123 };
        assert!(contextual_identity_current(&window, &pinned, &identity, Some(123), 99));
        assert!(!contextual_identity_current(&window, &pinned, &identity, Some(123), 7));
        assert!(!contextual_identity_current(&window, &pinned, &identity, Some(124), 99));
        assert!(!contextual_identity_current(&window, &pinned, &identity, None, 99));
        let mut replaced = identity.clone();
        replaced.native.tid += 1;
        assert!(!contextual_identity_current(&window, &pinned, &replaced, Some(123), 99));
        replaced = identity.clone();
        replaced.native.pid += 1;
        assert!(!contextual_identity_current(&window, &pinned, &replaced, Some(123), 99));
        replaced = identity.clone();
        replaced.descriptor.process_path = Some("other.exe".into());
        assert!(!contextual_identity_current(&window, &pinned, &replaced, Some(123), 99));
        replaced = identity;
        replaced.native.hwnd += 1;
        assert!(!contextual_identity_current(&window, &pinned, &replaced, Some(123), 99));
    }

    #[::core::prelude::v1::test]
    fn contextual_close_review_identifies_exact_target() {
        let label = contextual_review_target_label("Document", Some("editor.exe"), &TargetSelector::LastExternal);
        assert!(label.contains("Document"));
        assert!(label.contains("editor.exe"));
        assert!(label.contains("LastExternal"));
    }

    #[::core::prelude::v1::test]
    fn contextual_test_receipt_rejects_canceled_or_duplicate_claims() {
        let claimed = std::sync::atomic::AtomicBool::new(false);
        let live = std::sync::atomic::AtomicBool::new(true);
        assert!(contextual_effect_claim(&live, &claimed));
        assert!(!contextual_effect_claim(&live, &claimed));
        live.store(false, Ordering::Release);
        assert!(!contextual_effect_claim(&live, &Default::default()));
    }

    #[::core::prelude::v1::test]
    fn contextual_close_requires_configured_confirmation() {
        assert!(!contextual_review_admitted(true, true, false));
        assert!(contextual_review_admitted(true, true, true));
        assert!(contextual_review_admitted(true, false, false));
        assert!(contextual_review_admitted(false, true, false));
    }

    #[::core::prelude::v1::test]
    fn failed_relationship_probe_never_queues_a_reveal() {
        assert!(relationship_probe_accepted(true, true, true));
        assert!(!relationship_probe_accepted(false, true, true));
        assert!(!relationship_probe_accepted(true, false, true));
        assert!(!relationship_probe_accepted(true, true, false));
    }

    #[::core::prelude::v1::test]
    fn relationship_first_requires_same_binding_action_and_command() {
        let action = Action { label: "Mention".into(), desc: String::new(), action: "query:todo links id:one".into(), args: None };
        let binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: action.clone() },
            selected_action: action.clone(), action_id: multi_launcher::universal_actions::action_ids::RESULT_EXECUTE, identity: None };
        let command = multi_launcher::commands::parse_action(&action).unwrap();
        assert!(relationship_result_matches(&binding, &binding, &action, &action, &command, &command));
        let mut changed = action.clone();
        changed.action = "query:todo links id:two".into();
        let other = multi_launcher::commands::parse_action(&changed).unwrap();
        assert!(!relationship_result_matches(&binding, &binding, &changed, &action, &command, &command));
        assert!(!relationship_result_matches(&binding, &binding, &action, &action, &other, &command));
        let mut changed_binding = binding.clone();
        if let FrozenBinding::Runtime { selected_action, .. } = &mut changed_binding { *selected_action = changed; }
        assert!(!relationship_result_matches(&changed_binding, &binding, &action, &action, &command, &command));
    }

    #[::core::prelude::v1::test]
    fn todo_navigation_rejection_preserves_stale_settlement() {
        let admitted = super::super::super::todo_view::navigation_admitted;
        assert!(admitted(true, true, true, true, true, true));
        for flags in [
            [false, true, true, true, true, true],
            [true, false, true, true, true, true],
            [true, true, false, true, true, true],
            [true, true, true, false, true, true],
            [true, true, true, true, false, true],
            [true, true, true, true, true, false],
        ] {
            assert!(!admitted(flags[0], flags[1], flags[2], flags[3], flags[4], flags[5]));
        }
        // A declined popup scheduling result follows the same stale settlement.
        assert!(!todo_navigation_result(false, "view").unwrap_err().settlement().1);
        assert!(todo_navigation_result(true, "view").is_ok());
    }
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
    fn query_delivery_keeps_dispatched_errors_visible_and_rolls_back_stale_admission() {
        assert_eq!(QueryDeliveryError::Stale("changed".into()).settlement(), ("changed".into(), false));
        assert_eq!(QueryDeliveryError::Dispatched("failed".into()).settlement(), ("failed".into(), true));
    }

    #[::core::prelude::v1::test]
    fn hidden_query_reveal_rejects_retired_source_or_changed_destination() {
        assert!(presentation_authorized(true, true, 7, 7, "old", "old"));
        assert!(!presentation_authorized(false, true, 7, 7, "old", "old"));
        assert!(!presentation_authorized(true, false, 7, 7, "old", "old"));
        assert!(!presentation_authorized(true, true, 7, 8, "old", "old"));
        assert!(!presentation_authorized(true, true, 7, 7, "old", "new"));
    }

    #[::core::prelude::v1::test]
    fn terminal_test_uses_only_immediate_utility_sources() {
        assert!(terminal_test_origin(&LauncherResultOrigin::Saved));
        assert!(terminal_test_origin(&LauncherResultOrigin::CachedCommand));
        for name in ["help", "hash_generator"] {
            assert!(terminal_test_origin(&LauncherResultOrigin::Provider(name.into())));
        }
        for name in ["windows", "missing", "tempfile", "calculator", "timer", "todo"] {
            assert!(!terminal_test_origin(&LauncherResultOrigin::Provider(name.into())));
        }
        assert!(!terminal_test_origin(&LauncherResultOrigin::Indexed { generation: 2, index: 0 }));
    }

    #[::core::prelude::v1::test]
    fn calculator_fallback_requires_a_successful_empty_projection() {
        assert!(empty_calculator_fallback("No executable first launcher result is available", true));
        assert!(!empty_calculator_fallback("No executable first launcher result is available", false));
        assert!(!empty_calculator_fallback("History changed during read-only search", true));
    }

    #[::core::prelude::v1::test]
    fn timer_effect_requires_live_authority_and_claims_once() {
        assert!(timer_effect_current(true, true, false, 4, 4, 9, 9, true));
        for current in [
            timer_effect_current(false, true, false, 4, 4, 9, 9, true),
            timer_effect_current(true, false, false, 4, 4, 9, 9, true),
            timer_effect_current(true, true, true, 4, 4, 9, 9, true),
            timer_effect_current(true, true, false, 5, 4, 9, 9, true),
            timer_effect_current(true, true, false, 4, 4, 10, 9, true),
            timer_effect_current(true, true, false, 4, 4, 9, 9, false),
        ] {
            assert!(!current);
        }
        let claimed = std::sync::atomic::AtomicBool::new(false);
        assert!(!designer_effect_claim(false, &claimed));
        assert!(designer_effect_claim(true, &claimed));
        assert!(!designer_effect_claim(true, &claimed));
    }

    #[::core::prelude::v1::test]
    fn tempfile_designer_worker_requires_native_host_before_create_and_before_effect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.txt");
        let worker = std::sync::atomic::AtomicBool::new(false);
        let effect = std::sync::atomic::AtomicBool::new(false);
        let admission = |native, visible, pending| tempfile_direct_host_admitted(native, visible, pending);
        for (native, visible, pending) in [(false, true, false), (true, false, false), (true, true, true)] {
            if designer_effect_claim(admission(native, visible, pending), &worker) {
                std::fs::write(&path, b"unexpected").unwrap();
            }
            assert!(!path.exists());
        }
        assert!(designer_effect_claim(admission(true, true, false), &worker));
        std::fs::write(&path, b"owned").unwrap();
        assert!(!designer_effect_claim(admission(true, true, false), &worker));
        if designer_effect_claim(admission(false, true, false), &effect) {
            std::fs::remove_file(&path).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"owned");
        assert!(designer_effect_claim(admission(true, true, false), &effect));
        assert!(!designer_effect_claim(admission(true, true, false), &effect));
    }

    #[::core::prelude::v1::test]
    fn tempfile_designer_reveal_uses_acknowledged_revision_for_hidden_and_visible_root() {
        let visibility = RootVisibility::new();
        let (before, _) = visibility.set_visible(false);
        let (accepted, _) = visibility.set_visible(true);
        assert!(tempfile_accepted_reveal_revision(before, accepted, accepted));
        assert!(!tempfile_accepted_reveal_revision(before, before, accepted));
        let (already_visible_ack, _) = visibility.set_visible(true);
        assert!(tempfile_accepted_reveal_revision(accepted, already_visible_ack, already_visible_ack));
        assert!(!tempfile_accepted_reveal_revision(before, accepted, already_visible_ack));
        assert!(!tempfile_accepted_reveal_revision(before, already_visible_ack, already_visible_ack));
        assert!(tempfile_accepted_reveal_revision(u64::MAX, 1, 1));
    }

    #[::core::prelude::v1::test]
    fn file_test_requires_live_configuration_designer_foreground_and_open_admission() {
        assert!(file_test_admitted(true, true, true, false));
        assert!(!file_test_admitted(false, true, true, false));
        assert!(!file_test_admitted(true, false, true, false));
        assert!(!file_test_admitted(true, true, false, false));
        assert!(!file_test_admitted(true, true, true, true));
    }

    #[::core::prelude::v1::test]
    fn window_dispatch_rejects_changed_host_modal_and_visibility_after_projection() {
        assert!(designer_host_admitted(true, true, true, false, false, false));
        for host in [
            designer_host_admitted(false, true, true, false, false, false),
            designer_host_admitted(true, false, true, false, false, false),
            designer_host_admitted(true, true, false, false, false, false),
            designer_host_admitted(true, true, true, true, false, false),
            designer_host_admitted(true, true, true, false, true, false),
            designer_host_admitted(true, true, true, false, false, true),
        ] {
            assert!(!window_test_dispatch_admitted(host, true, true, false, true, true));
        }
        assert!(!window_test_dispatch_admitted(true, true, true, false, false, true));
        assert!(!window_test_dispatch_admitted(true, false, true, false, true, true));
        assert!(!window_test_dispatch_admitted(true, true, false, false, true, true));
        assert!(!window_test_dispatch_admitted(true, true, true, false, true, false));
        assert!(window_effect_current(true, true, false, 8, 8, 3, 3, 11, 11));
        assert!(!window_effect_current(false, true, false, 8, 8, 3, 3, 11, 11));
        assert!(!window_effect_current(true, false, false, 8, 8, 3, 3, 11, 11));
        assert!(!window_effect_current(true, true, true, 8, 8, 3, 3, 11, 11));
        assert!(!window_effect_current(true, true, false, 9, 8, 3, 3, 11, 11));
        assert!(!window_effect_current(true, true, false, 8, 8, 4, 3, 11, 11));
        assert!(!window_effect_current(true, true, false, 8, 8, 3, 3, 12, 11));
    }

    #[::core::prelude::v1::test]
    fn delayed_designer_projection_cannot_replace_a_changed_launcher_destination() {
        let issued = QueryDestination { epoch: 7, revision: 11, previous_query: "original".into() };
        assert!(issued.matches(7, 11, "original"));
        assert!(!issued.matches(8, 11, "original"));
        assert!(!issued.matches(7, 12, "original"));
        assert!(!issued.matches(7, 11, "new query"));
        assert!(!issued.matches(8, 12, "new query"));
    }

    #[::core::prelude::v1::test]
    fn authoring_test_routes_require_acknowledged_target_free_commands() {
        assert!(test_utility_route(&InstalledSearchRoute::HashOpen));
        assert!(test_utility_route(&InstalledSearchRoute::Help));
        assert!(test_utility_route(&InstalledSearchRoute::QuerySet(CommandOutcome::query("hello".into()))));
        assert!(!test_utility_route(&InstalledSearchRoute::Settings));
        assert!(!test_utility_route(&InstalledSearchRoute::Activity));
        assert!(!test_utility_route(&InstalledSearchRoute::ScreenshotUnavailable));
    }

    #[::core::prelude::v1::test]
    fn test_receipt_rejects_changed_binding_selection_generation_and_duplicate_delivery() {
        let document = RadialDocument::default();
        let selection = StableSelection::Menu(document.menus[0].id.clone());
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(Arc::new(document), "fixture"));
        session.select(Some(selection.clone()));
        let binding = ActionBinding::LauncherQuery { query: "first".into(), mode: QueryRunMode::OpenLauncher };
        let other = ActionBinding::LauncherQuery { query: "second".into(), mode: QueryRunMode::OpenLauncher };
        let receipt = TestReceipt::new(&session, selection.clone(), Slot::Menu(MenuActionSlot::Center), None, binding.clone());
        assert!(receipt.matches(&session, None, Some(&binding)));
        assert!(!receipt.matches(&session, None, Some(&other)));
        assert!(!receipt.matches(&session, None, None));
        assert!(receipt.claim());
        assert!(!receipt.clone().claim());
        receipt.retire();
        assert!(!receipt.matches(&session, None, Some(&binding)));
        session.select(None);
        assert!(!receipt.matches(&session, None, Some(&binding)));
        session.select(Some(selection));
        session.generation.0 += 1;
        assert!(!receipt.matches(&session, None, Some(&binding)));
    }

    #[::core::prelude::v1::test]
    fn retired_worker_cannot_act_after_selection_or_picker_returns_to_original() {
        let document = RadialDocument::default();
        let selection = StableSelection::Menu(document.menus[0].id.clone());
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(Arc::new(document), "fixture"));
        session.select(Some(selection.clone()));
        let binding = ActionBinding::LauncherQuery { query: "first".into(), mode: QueryRunMode::ExecuteFirst };
        let receipt = TestReceipt::new(&session, selection.clone(), Slot::Menu(MenuActionSlot::Center), None, binding.clone());
        let worker_live = receipt.live.clone();
        assert!(receipt.claim());
        // Mutation handlers retire before changing the selection or picker.
        receipt.retire();
        session.select(None);
        session.select(Some(selection));
        assert!(!worker_live.load(Ordering::Acquire));
        assert!(!receipt.matches(&session, None, Some(&binding)));
        assert!(!receipt.claim());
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
