//! Focus-only Jump for the Pad surface. Document and child commands remain with their owners.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};

pub(super) type Draft = Option<Rc<RefCell<JumpGeometryDraft>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PublisherSurface {
    Pad,
    ConfigPopup,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tools {
    Closed,
    Find,
    Replace,
    Goto,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct DocumentScope {
    surface: DocumentSurface,
    serial: u64,
    revision: u64,
    pending: Option<calculation_pad::PendingTransition>,
    conflict: Option<calculation_pad::DocumentId>,
    host_popout: bool,
    host_enabled: bool,
    controls_enabled: bool,
}

fn config_popup_context_is_current(contexts: &[KeyContext]) -> bool {
    let Some(popup_index) = contexts.iter().rposition(|context| {
        context_stack_has_primary(std::slice::from_ref(context), "PopupMenu")
    }) else { return false; };
    context_stack_has_primary(&contexts[popup_index + 1..], "CalculationPadConfig")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Scope {
    tools: Tools,
    epoch: u64,
    basis: EvaluationBasis,
    config: bool,
    calculate: bool,
    cancel: bool,
    config_popup: Option<u64>,
    inspector: Option<u64>,
    document: Option<DocumentScope>,
}

impl Scope {
    fn current(self, painted: Option<Self>) -> bool {
        painted == Some(self)
    }

    fn publisher_surface(self) -> PublisherSurface {
        if self.config_popup.is_some() { PublisherSurface::ConfigPopup } else { PublisherSurface::Pad }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
    Config,
    Calculate,
    Cancel,
    Goto,
    Go,
    Query,
    Case,
    Previous,
    Next,
    Close,
    Replacement,
    Replace,
    All,
    Editor,
    MenuDocument,
    MenuCalculation,
    MenuTools,
    MenuView,
    MenuNumber,
    MenuSource,
    MenuEditor,
    MenuRemember,
    MenuCopy,
    MenuPresentation,
    DocumentsRefresh,
    DocumentsHide,
    SaveName,
    SaveCopy,
    SaveCancel,
    DecisionSave,
    DecisionSaveAs,
    DecisionDiscard,
    DecisionKeep,
    DecisionHost,
    ConflictReload,
    ConflictSaveAs,
    ConflictKeep,
}

impl Role {
    const ALL: [Self; 37] = [
        Self::Config,
        Self::Calculate,
        Self::Cancel,
        Self::Goto,
        Self::Go,
        Self::Query,
        Self::Case,
        Self::Previous,
        Self::Next,
        Self::Close,
        Self::Replacement,
        Self::Replace,
        Self::All,
        Self::Editor,
        Self::MenuDocument,
        Self::MenuCalculation,
        Self::MenuTools,
        Self::MenuView,
        Self::MenuNumber,
        Self::MenuSource,
        Self::MenuEditor,
        Self::MenuRemember,
        Self::MenuCopy,
        Self::MenuPresentation,
        Self::DocumentsRefresh,
        Self::DocumentsHide,
        Self::SaveName,
        Self::SaveCopy,
        Self::SaveCancel,
        Self::DecisionSave,
        Self::DecisionSaveAs,
        Self::DecisionDiscard,
        Self::DecisionKeep,
        Self::DecisionHost,
        Self::ConflictReload,
        Self::ConflictSaveAs,
        Self::ConflictKeep,
    ];

    fn spec(self, scope: Scope) -> Option<(&'static str, &'static str, TargetKind)> {
        use TargetKind::{Button, Checkbox, TextEntry};
        if let Some(document) = scope.document {
            return Some(match self {
                Self::DocumentsRefresh if document.surface == DocumentSurface::Chooser && document.controls_enabled => ("child/documents/refresh", "Refresh", Button),
                Self::DocumentsHide if document.surface == DocumentSurface::Chooser => ("child/documents/hide", "Hide", Button),
                Self::SaveName if document.surface == DocumentSurface::SaveAs && document.controls_enabled => ("child/save-as/name", "Document name", TextEntry),
                Self::SaveCopy if document.surface == DocumentSurface::SaveAs && document.controls_enabled => ("child/save-as/save", "Save Copy", Button),
                Self::SaveCancel if document.surface == DocumentSurface::SaveAs => ("child/save-as/cancel", "Cancel", Button),
                Self::DecisionSave if document.surface == DocumentSurface::Decision => ("child/transition/save", "Save", Button),
                Self::DecisionSaveAs if document.surface == DocumentSurface::Decision && document.conflict.is_some() => ("child/transition/save-as", "Save As…", Button),
                Self::DecisionDiscard if document.surface == DocumentSurface::Decision => ("child/transition/discard", "Discard", Button),
                Self::DecisionKeep if document.surface == DocumentSurface::Decision => ("child/transition/cancel", "Keep Editing", Button),
                Self::DecisionHost if document.surface == DocumentSurface::Decision && document.host_enabled => ("child/transition/host", if document.host_popout { "Pop Out" } else { "Dock" }, Button),
                Self::ConflictReload if document.surface == DocumentSurface::Conflict && document.controls_enabled => ("child/conflict/reload", "Reload saved version…", Button),
                Self::ConflictSaveAs if document.surface == DocumentSurface::Conflict && document.controls_enabled => ("child/conflict/save-as", "Save As…", Button),
                Self::ConflictKeep if document.surface == DocumentSurface::Conflict && document.controls_enabled => ("child/conflict/cancel", "Keep Editing", Button),
                _ => return None,
            });
        }
        if scope.inspector.is_some() { return None; }
        if scope.config_popup.is_some() {
            return Some(match self {
                Self::MenuDocument => ("menu/document", "Document", Button),
                Self::MenuCalculation => ("menu/calculation", "Calculation", Button),
                Self::MenuView => ("menu/view", "View", Button),
                Self::MenuNumber => ("menu/number", "Number format", Button),
                Self::MenuSource => ("menu/source", "Source display", Button),
                Self::MenuEditor => ("menu/editor", "Editor options", Button),
                Self::MenuTools => ("menu/tools", "Tools", Button),
                Self::MenuRemember => ("menu/remember", "Remember last source", Checkbox),
                Self::MenuCopy => ("menu/copy-all", "Copy all", Button),
                Self::MenuPresentation => ("menu/presentation", "Change presentation", Button),
                _ => return None,
            });
        }
        let find = matches!(scope.tools, Tools::Find | Tools::Replace);
        Some(match self {
            Self::Config if scope.config => ("config", "Config Menu", Button),
            Self::Calculate if scope.calculate => ("calculate", "Calculate", Button),
            Self::Cancel if scope.cancel => ("cancel", "Cancel calculation", Button),
            Self::Goto if scope.tools == Tools::Goto => ("goto", "Go to line", TextEntry),
            Self::Go if scope.tools == Tools::Goto => ("go", "Go", Button),
            Self::Query if find => ("find", "Find", TextEntry),
            Self::Case if find => ("case", "Match case", Checkbox),
            Self::Previous if find => ("previous", "Previous match", Button),
            Self::Next if find => ("next", "Next match", Button),
            Self::Close if scope.tools != Tools::Closed => ("close", "Close editor tools", Button),
            Self::Replacement if scope.tools == Tools::Replace => {
                ("replacement", "Replace", TextEntry)
            }
            Self::Replace if scope.tools == Tools::Replace => ("replace", "Replace match", Button),
            Self::All if scope.tools == Tools::Replace => ("all", "Replace all", Button),
            Self::Editor => ("editor", "Calculation Pad source", TextEntry),
            _ => return None,
        })
    }

    fn selected(
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Self> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Self::ALL.into_iter().find(|role| {
            role.spec(scope)
                .is_some_and(|(name, ..)| core.id(name) == *id)
        })
    }

    pub(super) fn menu_label(label: &str) -> Option<Self> {
        Some(match label {
            "Document" => Self::MenuDocument,
            "Calculation" => Self::MenuCalculation,
            "View" => Self::MenuView,
            "Number format" => Self::MenuNumber,
            "Source display" => Self::MenuSource,
            "Editor options" => Self::MenuEditor,
            "Tools" => Self::MenuTools,
            "Remember last source" => Self::MenuRemember,
            "Copy all" => Self::MenuCopy,
            "Pop Out" | "Dock" => Self::MenuPresentation,
            _ => return None,
        })
    }
}

/// The component popup does not expose focus for individual submenu anchors.
/// Own the root rows while retaining the component's menus for their contents.
pub(super) struct ConfigPopup {
    pub(super) rows: Vec<PopupMenuItem>,
    pub(super) focus: FocusHandle,
    action_context: FocusHandle,
}

impl ConfigPopup {
    pub(super) fn new(cx: &mut Context<CalculationPadView>, action_context: FocusHandle) -> Self {
        Self { rows: Vec::new(), focus: cx.focus_handle(), action_context }
    }

    pub(super) fn submenu(
        mut self,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        let action_context = self.action_context.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            build(menu, window, cx).action_context(action_context)
        });
        self.rows.push(PopupMenuItem::submenu(label, menu));
        self
    }

    pub(super) fn item(mut self, item: PopupMenuItem) -> Self {
        self.rows.push(item);
        self
    }

    pub(super) fn separator(self) -> Self {
        self.item(PopupMenuItem::separator())
    }

    pub(super) fn order_submenus(mut self) -> Self {
        let tools = self.rows.iter().position(|row| Self::label(row) == Some("Tools"));
        let view = self.rows.iter().position(|row| Self::label(row) == Some("View"));
        if let (Some(tools), Some(view)) = (tools, view) && tools > view {
            let tools = self.rows.remove(tools);
            self.rows.insert(view, tools);
        }
        self
    }

    pub(super) fn label(item: &PopupMenuItem) -> Option<&str> {
        match item {
            PopupMenuItem::Item { label, .. } | PopupMenuItem::Submenu { label, .. } => Some(label),
            _ => None,
        }
    }

    pub(super) fn enabled(item: &PopupMenuItem) -> bool {
        matches!(item, PopupMenuItem::Item { disabled: false, .. } | PopupMenuItem::Submenu { disabled: false, .. })
    }
}

pub(super) struct PadJump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    host: Option<HostAuthorityReceipt>,
    buttons: [FocusHandle; Role::ALL.len()],
    guards: Option<(Subscription, Subscription)>,
    inspector_focus: RefCell<HashMap<String, InspectorFocus>>,
    document_focus: RefCell<HashMap<calculation_pad::DocumentId, FocusHandle>>,
}

#[derive(Clone)]
enum InspectorFocus {
    Button(FocusHandle),
    Text(FocusHandle),
}

impl InspectorFocus {
    fn handle(&self) -> &FocusHandle {
        match self { Self::Button(handle) | Self::Text(handle) => handle }
    }

    fn owns_button(&self, window: &Window) -> bool {
        matches!(self, Self::Button(handle) if handle.is_focused(window))
    }
}

fn inspector_order(name: &str) -> u64 {
    let index = name.split(|c: char| !c.is_ascii_digit()).filter_map(|part| part.parse::<u64>().ok()).last().unwrap_or(0);
    let base = if name.contains("copy-base") { 1_000 }
        else if name.contains("inspector-format") { 2_000 }
        else if name.contains("group-digits") { 2_010 }
        else if name.contains("apply-grouping") { 2_011 }
        else if name.contains("retry") { 2_012 }
        else if name.contains("inspector-operation") { 3_000 }
        else if name.contains("bit-group") { 4_000 }
        else if name.contains("inspector-bit") { return 5_000 + 127u64.saturating_sub(index); }
        else if name.contains("import-labels") { 6_000 }
        else if name.contains("export-labels") { 6_001 }
        else if name.contains("confirm-labels") { 6_010 }
        else if name.contains("cancel-labels") { 6_011 }
        else if name.contains("inspector/draft/") { 7_000 }
        else if name.contains("draft-action") { 7_010 }
        else if name.contains("remove-label") { 8_000 }
        else if name.contains("comparison-toggle") { 9_000 }
        else if name.contains("comparison-run") { 9_100 }
        else if name.contains("comparison-copy") { 9_110 }
        else if name.contains("comparison") {
            let offset = if name.contains("selected") { 2 } else { 1 };
            return 9_010 + index * 3 + offset;
        }
        else if name.contains("inspector-copy") { 10_000 }
        else if name.contains("inspector-insert") { 10_010 }
        else if name.contains("inspector-close") { 10_020 }
        else { 11_000 };
    base + index
}

impl PadJump {
    pub(super) fn new(
        controller: JumpModeController,
        cx: &mut Context<CalculationPadView>,
    ) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("calculation-pad", controller),
            scope: None,
            host: None,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            guards: None,
            inspector_focus: RefCell::new(HashMap::new()),
            document_focus: RefCell::new(HashMap::new()),
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.inspector_focus.borrow_mut().clear();
        self.document_focus.borrow_mut().clear();
    }

    pub(super) fn inspector_button(&self, button: Button, name: String, enabled: bool, draft: &Draft, cx: &App) -> AnyElement {
        if !enabled || self.scope.and_then(|scope| scope.inspector).is_none() || draft.is_none() {
            return button.into_any_element();
        }
        let focus = self.inspector_focus.borrow_mut().entry(name.clone())
            .or_insert_with(|| InspectorFocus::Button(cx.focus_handle())).handle().clone();
        let order = inspector_order(&name);
        self.core.wrap(button.track_focus(&focus), name.clone(), &name, TargetKind::Button, order, draft.clone(), cx)
    }

    pub(super) fn inspector_input(&self, input: impl IntoElement, focus: FocusHandle, name: String, label: &str, draft: &Draft, cx: &App) -> AnyElement {
        if self.scope.and_then(|scope| scope.inspector).is_none() || draft.is_none() { return input.into_any_element(); }
        self.inspector_focus.borrow_mut().insert(name.clone(), InspectorFocus::Text(focus));
        let order = inspector_order(&name);
        self.core.wrap(input, name, label, TargetKind::TextEntry, order, draft.clone(), cx)
    }

    pub(super) fn document_item(
        &self,
        button: Button,
        document: &calculation_pad::PadDocumentSummary,
        index: usize,
        enabled: bool,
        draft: &Draft,
        cx: &App,
    ) -> AnyElement {
        if !enabled || self.scope.and_then(|scope| scope.document)
            .is_none_or(|scope| scope.surface != DocumentSurface::Chooser || !scope.controls_enabled)
        {
            return button.into_any_element();
        }
        let focus = self.document_focus.borrow_mut().entry(document.id)
            .or_insert_with(|| cx.focus_handle()).clone();
        self.core.wrap(
            button.track_focus(&focus),
            format!("child/documents/{:?}", document.id),
            &document.name,
            TargetKind::Button,
            100 + index as u64,
            draft.clone(),
            cx,
        )
    }

    pub(super) fn button(&self, role: Role) -> &FocusHandle {
        &self.buttons[role as usize]
    }

    pub(super) fn wrap(
        &self,
        role: Role,
        element: impl IntoElement,
        draft: &Draft,
        cx: &App,
    ) -> AnyElement {
        let Some((name, label, kind)) = self.scope.and_then(|scope| role.spec(scope)) else {
            return element.into_any_element();
        };
        self.core.wrap(
            element,
            name.into(),
            label,
            kind,
            role as u64,
            draft.clone(),
            cx,
        )
    }

    pub(super) fn publish(
        &self,
        draft: Draft,
        surface: PublisherSurface,
        cx: &mut Context<CalculationPadView>,
    ) -> Option<AnyElement> {
        let slot = self.core.frame.clone();
        let scope = self.scope?;
        if scope.publisher_surface() != surface { return None; }
        Some(
            self.core
                .publish(draft?, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.pad_jump_scope(cx) != Some(scope)
                        || view.host.window_id() != window.window_handle().window_id()
                    {
                        return;
                    }
                    let focus_is_current = view.pad_jump_focus_is_current(scope.config_popup, window, cx);
                    let controller = &mut view.jump.core.controller;
                    if !window.is_window_active() || !focus_is_current {
                        if controller.retire() {
                            cx.notify();
                        }
                    } else if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }
}

impl CalculationPadView {
    fn pad_jump_focus_is_current(&self, popup: Option<u64>, window: &Window, cx: &App) -> bool {
        match popup {
            Some(serial) => self.config_popup_owns_key(serial, window),
            None => self.focus.contains_focused(window, cx)
                || self.jump.scope.is_some_and(|scope| scope.document.is_some())
                    && (self.save_name.focus_handle(cx).is_focused(window)
                        || self.document_hide_focus.is_focused(window)
                        || self.document_decision_focus.iter().any(|focus| focus.is_focused(window))
                        || self.jump.buttons.iter().any(|focus| focus.is_focused(window))
                        || self.jump.document_focus.borrow().values().any(|focus| focus.is_focused(window))),
        }
    }

    fn pad_jump_host_is_current(
        &self,
        host: &HostAuthorityReceipt,
        popup: Option<u64>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(serial) = popup else {
            return self.host_authority_is_current(host, window, cx);
        };
        // Config owns this one popup. The ordinary external-owner check
        // excludes every PopupMenu, including this one.
        let contexts = window.context_stack();
        if !config_popup_context_is_current(&contexts)
            || !self.config_popup_owns_key(serial, window)
            || !host.matches_view(self)
            || !host.worker_current(&self.visibility, &self.admission)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        if root.root_menu_or_dialog_open(&contexts) { return false; }
        match host.presentation {
            calculation_pad_host::Presentation::Attached => {
                root.root_window.is_some_and(|window| window.window_id() == host.host)
                    && root.native_window == Some(host.native)
            }
            calculation_pad_host::Presentation::Popout => host.host_receipt.as_ref().is_some_and(|receipt| {
                root.calculation_pad_native_host_is_current(receipt, host.host, host.native)
            }),
        }
    }

    fn pad_jump_scope(&self, cx: &App) -> Option<Scope> {
        let session = self.session.as_ref()?;
        let pending = session.pending_transition();
        let surface = document_surface_with_conflict(self.document_panel, pending, self.document_conflict);
        // The document panel replaces the source body. Retained source tools
        // and their composition cannot own input while the panel is visible.
        let source_blocked = surface == DocumentSurface::Source && (
            self.config_menu.as_ref().is_some_and(|menu| menu.submenu.is_some())
                || self.result_menu.is_some()
                || self.result_context.is_some()
                || self.completion_receipt.is_some()
                || self.split.drag.is_some()
                || self.comparison.open
                || self.inspector.file_choosing()
                || self.inspector_composition_active(cx)
                || self.editor.read(cx).has_active_composition()
                || self.find.query.read(cx).has_active_composition()
                || self.find.replacement.read(cx).has_active_composition()
                || self.find.goto_input.read(cx).has_active_composition()
        );
        if !self.open
            || !self.mount.is_current()
            || self.transition_pending
            || self.admission.is_fenced()
            || self.presentation == calculation_pad_host::Presentation::Attached
                && self.attached_collapsed
            || self.document_lease.is_some()
            || self.rename.is_open()
            || self.recovery.busy()
            || self.pending_copy
            || source_blocked
            || surface == DocumentSurface::SaveAs && self.save_name.read(cx).has_active_composition()
        {
            return None;
        }
        let document = (surface != DocumentSurface::Source).then(|| DocumentScope {
            surface,
            serial: self.document_panel_revision,
            revision: self.document_revision,
            pending,
            conflict: self.document_conflict,
            host_popout: self.presentation == calculation_pad_host::Presentation::Attached,
            host_enabled: self.transition_work_ready() && !self.rename.is_open(),
            controls_enabled: !self.format.busy && !self.transition_pending && self.document_lease.is_none()
                && (surface != DocumentSurface::Chooser || pending.is_none())
                && (surface != DocumentSurface::Conflict || !self.document_commands_busy()),
        });
        if document.is_some() && self.config_menu.is_some() { return None; }
        let tools = if !self.find.is_open() {
            Tools::Closed
        } else if self.find.goto {
            Tools::Goto
        } else if self.find.replace {
            Tools::Replace
        } else {
            Tools::Find
        };
        let cancel = session.evaluation_status() == calculation_pad::EvaluationStatus::Pending;
        Some(Scope {
            tools,
            epoch: self.find.epoch,
            basis: session.evaluation_basis()?,
            config: !self.split.saving(),
            calculate: !cancel
                && session
                    .document_options()
                    .is_some_and(|o| o.calculation == CalculationPolicy::Manual),
            cancel,
            config_popup: self.config_menu.as_ref().map(|menu| menu.receipt.serial),
            inspector: (document.is_none() && self.inspector.open && self.config_menu.is_none()).then_some(self.inspector.epoch),
            document,
        })
    }

    #[cfg(test)]
    pub(super) fn document_jump_available_for_test(&self, cx: &App) -> bool {
        self.pad_jump_scope(cx).is_some_and(|scope| scope.document.is_some())
    }

    pub(super) fn begin_pad_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Draft {
        let host = self.host_authority_receipt()?;
        if host.host != window.window_handle().window_id() {
            return None;
        }
        if self.jump.host.as_ref().is_none_or(|old| {
            !old.matches_view(self) || old.visibility_revision != host.visibility_revision
        }) {
            self.jump.invalidate();
            self.jump.host = Some(host);
            let blur = cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
                if view.jump.core.controller.retire() {
                    cx.notify();
                }
            });
            let active = cx.observe_window_activation(window, |view, window, cx| {
                if view.host.window_id() == window.window_handle().window_id()
                    && !window.is_window_active()
                    && view.jump.core.controller.retire()
                {
                    cx.notify();
                }
            });
            self.jump.guards = Some((blur, active));
        }
        let scope = if window.has_active_dialog(cx) || window.has_active_prompt()
            || self.config_menu.as_ref().is_some_and(|menu| !self.config_menu_receipt_matches(&menu.receipt, window))
        {
            None
        } else {
            self.pad_jump_scope(cx)
        };
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        scope?;
        self.jump.core.begin()
    }

    pub(in crate::gpui_frontend) fn handle_pad_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held_activation = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default();
        if !held_activation && !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let popup = self.jump.scope.and_then(|scope| scope.config_popup);
        if !self.pad_jump_focus_is_current(popup, window, cx)
            || self.host.window_id() != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.jump.host.as_ref().is_some_and(|host| {
                host.native.identity.hwnd == receipt.hwnd
                    && checked_native_window(window).ok().flatten() == Some(host.native)
                    && self.pad_jump_host_is_current(host, popup, window, cx)
            })
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt) {
            return true;
        }
        if held_activation
            && (self.config_focus.is_focused(window)
                || self.jump.inspector_focus.borrow().values().any(|focus| focus.owns_button(window))
                || self.jump.document_focus.borrow().values().any(|focus| focus.is_focused(window))
                || self.document_decision_focus.iter().any(|focus| focus.is_focused(window))
                || self.document_hide_focus.is_focused(window)
                || self
                    .jump
                    .buttons
                    .iter()
                    .any(|focus| focus.is_focused(window)))
        {
            return true;
        }
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let Some(scope) = self
            .pad_jump_scope(cx)
            .filter(|_| self.config_menu.as_ref().is_none_or(|menu| self.config_menu_receipt_matches(&menu.receipt, window)))
            .filter(|scope| scope.current(self.jump.scope))
        else {
            self.jump.invalidate();
            cx.notify();
            return false;
        };
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let role = outcome
            .selected_target
            .as_ref()
            .and_then(|id| Role::selected(core, scope, frame.as_ref()?, id));
        let inspector_focus = if scope.inspector.is_some() {
            outcome.selected_target.as_ref().filter(|id| frame.as_ref().is_some_and(|frame| frame.has_target(id)))
                .and_then(|id| self.jump.inspector_focus.borrow().iter()
                    .find(|(name, _)| core.id((*name).clone()) == *id).map(|(_, focus)| focus.handle().clone()))
        } else { None };
        let document_focus = if scope.document.is_some_and(|document| document.surface == DocumentSurface::Chooser) {
            outcome.selected_target.as_ref().filter(|id| frame.as_ref().is_some_and(|frame| frame.has_target(id)))
                .and_then(|id| self.jump.document_focus.borrow().iter().find(|(document, _)| {
                    self.documents.iter().any(|row| row.id == **document)
                        && core.id(format!("child/documents/{document:?}")) == *id
                }).map(|(_, focus)| focus.clone()))
        } else { None };
        drop(frame);
        if let Some(focus) = inspector_focus { focus.focus(window, cx); }
        if let Some(focus) = document_focus { focus.focus(window, cx); }
        if let Some(role) = role {
            let focus = match role {
                Role::Config => self.config_focus.clone(),
                Role::Goto => self.find.goto_input.focus_handle(cx),
                Role::Query => self.find.query.focus_handle(cx),
                Role::Replacement => self.find.replacement.focus_handle(cx),
                Role::Editor => self.editor.focus_handle(cx),
                Role::DocumentsHide => self.document_hide_focus.clone(),
                Role::SaveName => self.save_name.focus_handle(cx),
                Role::DecisionSave => self.document_decision_focus[0].clone(),
                Role::DecisionDiscard => self.document_decision_focus[1].clone(),
                Role::DecisionKeep => self.document_decision_focus[2].clone(),
                Role::DecisionSaveAs => self.document_decision_focus[DOCUMENT_SAVE_AS_FOCUS_INDEX].clone(),
                Role::DecisionHost => self.document_decision_focus[DOCUMENT_HOST_FOCUS_INDEX].clone(),
                Role::ConflictReload => self.document_decision_focus[0].clone(),
                Role::ConflictSaveAs => self.document_decision_focus[DOCUMENT_SAVE_AS_FOCUS_INDEX].clone(),
                Role::ConflictKeep => self.document_decision_focus[2].clone(),
                _ => self.jump.button(role).clone(),
            };
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;
    use multi_launcher::platform::app_data::AppDataRoot;

    #[::core::prelude::v1::test]
    fn config_jump_owns_only_its_popup_context() {
        let contexts = |names: &[&str]| names.iter().map(|name| KeyContext::parse(name).unwrap()).collect::<Vec<_>>();
        assert!(config_popup_context_is_current(&contexts(&["CalculationPad", "PopupMenu", "CalculationPadConfig", "Button"])));
        assert!(!config_popup_context_is_current(&contexts(&["PopupMenu", "CalculationPadConfig", "PopupMenu", "Button"])));
        assert!(!config_popup_context_is_current(&contexts(&["CalculationPadConfig"])));
        assert!(!config_popup_context_is_current(&contexts(&["PopupMenu", "CalculationChartSelector"])));
    }

    fn scope(tools: Tools) -> Scope {
        let dir = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = CalculationPadSession::new(&data);
        Scope {
            tools,
            epoch: 7,
            basis: session.evaluation_basis().unwrap(),
            config: true,
            calculate: false,
            cancel: false,
            config_popup: None,
            inspector: None,
            document: None,
        }
    }

    #[::core::prelude::v1::test]
    fn inspector_scope_retires_pad_targets_and_distinguishes_its_epoch() {
        let ordinary = scope(Tools::Closed);
        let inspector = Scope { inspector: Some(12), ..ordinary };
        assert!(Role::Config.spec(ordinary).is_some());
        assert!(Role::Config.spec(inspector).is_none());
        assert!(Role::Editor.spec(inspector).is_none());
        assert!(!inspector.current(Some(Scope { inspector: Some(13), ..inspector })));
        let core = mounted();
        assert_ne!(core.id("inspector/bit/1"), core.id("inspector/bit/2"));
        assert_ne!(core.id("inspector/group/1"), core.id("inspector/bit/1"));
    }

    #[::core::prelude::v1::test]
    fn document_targets_follow_the_visible_surface_and_exact_decision() {
        let ordinary = scope(Tools::Closed);
        let conflict: calculation_pad::DocumentId = serde_json::from_str("17").unwrap();
        let decision = DocumentScope {
            surface: DocumentSurface::Decision,
            serial: 4,
            revision: 9,
            pending: Some(calculation_pad::PendingTransition::Close),
            conflict: Some(conflict),
            host_popout: true,
            host_enabled: true,
            controls_enabled: true,
        };
        let shown = Scope { document: Some(decision), ..ordinary };
        for role in [Role::DecisionSave, Role::DecisionSaveAs, Role::DecisionDiscard, Role::DecisionKeep, Role::DecisionHost] {
            assert!(role.spec(shown).is_some());
            assert!(role.spec(ordinary).is_none());
        }
        assert!(Role::Editor.spec(shown).is_none());
        assert!(Role::SaveName.spec(shown).is_none());
        let no_conflict = Scope { document: Some(DocumentScope { conflict: None, ..decision }), ..ordinary };
        assert!(Role::DecisionSaveAs.spec(no_conflict).is_none());
        let no_host = Scope { document: Some(DocumentScope { host_enabled: false, ..decision }), ..ordinary };
        assert!(Role::DecisionHost.spec(no_host).is_none());
        for stale in [
            DocumentScope { serial: 5, ..decision },
            DocumentScope { revision: 10, ..decision },
            DocumentScope { pending: Some(calculation_pad::PendingTransition::New), ..decision },
            DocumentScope { conflict: None, ..decision },
            DocumentScope { host_popout: false, ..decision },
        ] {
            assert!(!Scope { document: Some(stale), ..ordinary }.current(Some(shown)));
        }
        let chooser = Scope { document: Some(DocumentScope { surface: DocumentSurface::Chooser, ..decision }), ..ordinary };
        assert!(Role::DocumentsRefresh.spec(chooser).is_some());
        assert!(Role::DocumentsHide.spec(chooser).is_some());
        assert!(Role::DecisionSave.spec(chooser).is_none());
        let save = Scope { document: Some(DocumentScope { surface: DocumentSurface::SaveAs, ..decision }), ..ordinary };
        assert!(Role::SaveName.spec(save).is_some());
        assert!(Role::SaveCopy.spec(save).is_some());
        assert!(Role::SaveCancel.spec(save).is_some());
        let busy = Scope { document: Some(DocumentScope {
            controls_enabled: false, ..save.document.unwrap()
        }), ..save };
        assert!(Role::SaveName.spec(busy).is_none());
        assert!(Role::SaveCopy.spec(busy).is_none());
        assert!(Role::SaveCancel.spec(busy).is_some());
    }

    #[::core::prelude::v1::test]
    fn conflict_save_as_is_limited_to_the_current_document() {
        let current: calculation_pad::DocumentId = serde_json::from_str("17").unwrap();
        let other: calculation_pad::DocumentId = serde_json::from_str("18").unwrap();
        let conflict = Err(calculation_pad::SessionError::Store(
            calculation_pad::PadStoreError::DiskConflict(current),
        ));
        assert_eq!(document_conflict_for_current(&conflict, Some(current)), Some(current));
        assert_eq!(document_conflict_for_current(&conflict, Some(other)), None);
        assert_eq!(document_conflict_for_current(&conflict, None), None);
        assert_eq!(document_conflict_for_current(&Ok(()), Some(current)), None);
    }

    #[::core::prelude::v1::test]
    fn conflict_jump_targets_are_scoped_to_the_current_conflict() {
        let ordinary = scope(Tools::Closed);
        let id: calculation_pad::DocumentId = serde_json::from_str("17").unwrap();
        let conflict = DocumentScope {
            surface: DocumentSurface::Conflict,
            serial: 4,
            revision: 9,
            pending: None,
            conflict: Some(id),
            host_popout: true,
            host_enabled: true,
            controls_enabled: true,
        };
        let shown = Scope { document: Some(conflict), ..ordinary };
        for role in [Role::ConflictReload, Role::ConflictSaveAs, Role::ConflictKeep] {
            assert!(role.spec(shown).is_some());
            assert!(role.spec(ordinary).is_none());
            assert!(role.spec(Scope { document: Some(DocumentScope { controls_enabled: false, ..conflict }), ..ordinary }).is_none());
        }
        assert!(Role::DecisionSave.spec(shown).is_none());
        for stale in [DocumentScope { serial: 5, ..conflict }, DocumentScope { revision: 10, ..conflict },
            DocumentScope { conflict: None, ..conflict }, DocumentScope { pending: Some(calculation_pad::PendingTransition::Close), ..conflict }] {
            assert!(!Scope { document: Some(stale), ..ordinary }.current(Some(shown)));
        }
    }

    #[::core::prelude::v1::test]
    fn conflict_save_copy_preserves_the_external_document_and_pending_decision() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("1").unwrap();
        session.save_as("Original").unwrap();
        let original = session.current_id().unwrap();
        let path = dir.path().join("calculation_pad").join("documents").join(format!("{original}.json"));
        let mut writer = CalculationPadSession::new(&data);
        writer.request_open(original).unwrap();
        writer.replace_source("3").unwrap();
        writer.save().unwrap();
        let external = std::fs::read(&path).unwrap();

        session.replace_source("2").unwrap();
        session.request_close().unwrap();
        assert!(matches!(session.resolve_pending(calculation_pad::TransitionDecision::Save),
            Err(calculation_pad::SessionError::Store(calculation_pad::PadStoreError::DiskConflict(id))) if id == original));
        assert!(matches!(session.save_as("Original"),
            Err(calculation_pad::SessionError::Store(calculation_pad::PadStoreError::NameAlreadyExists(_)))));
        assert_eq!(session.current_id(), Some(original));
        assert_eq!(session.pending_transition(), Some(calculation_pad::PendingTransition::Close));
        session.save_as("Copy").unwrap();
        assert_ne!(session.current_id(), Some(original));
        assert_eq!(session.source(), Some("2"));
        assert_eq!(session.pending_transition(), Some(calculation_pad::PendingTransition::Close));
        session.resolve_pending(calculation_pad::TransitionDecision::Save).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), external);
    }

    #[::core::prelude::v1::test]
    fn inspector_targets_follow_display_order() {
        assert!(inspector_order("inspector/(\"inspector-copy-base\", 3)")
            < inspector_order("inspector/(\"inspector-format\", 0)"));
        assert!(inspector_order("inspector/(\"inspector-bit\", 127)")
            < inspector_order("inspector/(\"inspector-bit\", 0)"));
        assert!(inspector_order("inspector/draft/3") < inspector_order("inspector/(\"inspector-draft-action\", 0)"));
        assert!(inspector_order("inspector/comparison/0/input")
            < inspector_order("inspector/(\"inspector-comparison-selected\", 0)"));
        assert!(inspector_order("inspector/(\"inspector-comparison-copy\", 1)")
            < inspector_order("inspector/\"inspector-close\""));
    }

    fn mounted() -> scoped_jump::ScopedJump {
        scoped_jump::ScopedJump::new(
            "calculation-pad",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn measured(core: &scoped_jump::ScopedJump, scope: Scope, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(280.), px(height)));
        for role in Role::ALL.into_iter().rev() {
            let Some((name, label, kind)) = role.spec(scope) else {
                continue;
            };
            let bounds = Bounds::new(
                point(px(0.), px(role as u64 as f32 * 32.)),
                size(px(110.), px(28.)),
            );
            let metadata = TargetMetadata::new(core.id(name), label, kind, role as u64);
            if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[::core::prelude::v1::test]
    fn pad_jump_excludes_hidden_disabled_clipped_and_stale_tool_controls() {
        let core = mounted();
        let scope = scope(Tools::Replace);
        let frame = measured(&core, scope, 500.);
        let clipped = measured(&core, scope, 385.);
        let all = core.id("all");
        assert_eq!(Role::selected(&core, scope, &frame, &all), Some(Role::All));
        assert_eq!(Role::selected(&core, scope, &clipped, &all), None);
        assert_eq!(Role::selected(&mounted(), scope, &frame, &all), None);
        for tools in [Tools::Find, Tools::Closed, Tools::Goto] {
            let changed = Scope { tools, ..scope };
            assert!(!changed.current(Some(scope)));
            assert_eq!(Role::selected(&core, changed, &frame, &all), None);
            assert_eq!(Role::Goto.spec(changed).is_some(), tools == Tools::Goto);
            assert_eq!(Role::Query.spec(changed).is_some(), tools == Tools::Find);
        }
        assert!(
            !Scope {
                epoch: scope.epoch + 1,
                ..scope
            }
            .current(Some(scope))
        );
        assert!(
            !Scope {
                basis: EvaluationBasis {
                    revision: scope.basis.revision + 1,
                    ..scope.basis
                },
                ..scope
            }
            .current(Some(scope))
        );
        assert!(
            Role::Config
                .spec(Scope {
                    config: false,
                    ..scope
                })
                .is_none()
        );
        assert!(Role::Calculate.spec(scope).is_none());
        assert!(
            Role::Cancel
                .spec(Scope {
                    cancel: true,
                    ..scope
                })
                .is_some()
        );
    }

    #[::core::prelude::v1::test]
    fn pad_jump_resolves_focus_only_and_suppresses_held_letters() {
        let scope = scope(Tools::Goto);
        for (key, expected) in [
            (b'A', Role::Config),
            (b'B', Role::Goto),
            (b'C', Role::Go),
            (b'D', Role::Close),
            (b'E', Role::Editor),
        ] {
            let mut core = mounted();
            let frame = measured(&core, scope, 500.);
            assert!(core.controller.start(&frame));
            let keydown = |held| PhysicalKeydown {
                hwnd: 42,
                virtual_key: key.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held,
            };
            let outcome =
                core.controller
                    .process_key_down(keydown(false), Some(&frame), core.generation);
            assert!(outcome.consumed && !core.controller.is_active());
            assert_eq!(
                Role::selected(&core, scope, &frame, &outcome.selected_target.unwrap()),
                Some(expected)
            );
            assert!(scoped_jump::consume_owned_held(
                &mut core.controller,
                keydown(true)
            ));
            assert!(!scoped_jump::consume_owned_held(
                &mut core.controller,
                keydown(false)
            ));
        }
    }

    #[::core::prelude::v1::test]
    fn config_submenu_anchors_are_focus_targets_only_for_the_current_popup() {
        let ordinary = scope(Tools::Closed);
        let popup = Scope { config_popup: Some(12), ..ordinary };
        let core = mounted();
        let frame = measured(&core, popup, 1000.);
        for (label, role, id) in [
            ("Document", Role::MenuDocument, "menu/document"),
            ("Calculation", Role::MenuCalculation, "menu/calculation"),
            ("Tools", Role::MenuTools, "menu/tools"),
            ("View", Role::MenuView, "menu/view"),
            ("Number format", Role::MenuNumber, "menu/number"),
            ("Source display", Role::MenuSource, "menu/source"),
            ("Editor options", Role::MenuEditor, "menu/editor"),
        ] {
            assert_eq!(Role::menu_label(label), Some(role));
            assert_eq!(Role::selected(&core, popup, &frame, &core.id(id)), Some(role));
            assert_eq!(Role::selected(&core, ordinary, &frame, &core.id(id)), None);
            assert!(!Scope { config_popup: Some(13), ..popup }.current(Some(popup)));
        }
        assert!(Role::Config.spec(popup).is_none());
        assert!(Role::Editor.spec(popup).is_none());
        assert!(Role::MenuDocument.spec(ordinary).is_none());
        assert!(ConfigPopup::enabled(&PopupMenuItem::new("Copy all")));
        assert!(!ConfigPopup::enabled(&PopupMenuItem::new("Copy all").disabled(true)));
        assert!(!ConfigPopup::enabled(&PopupMenuItem::separator()));
    }

    #[::core::prelude::v1::test]
    fn config_draft_is_published_only_after_the_deferred_popup_rows() {
        let pad = scope(Tools::Closed);
        let popup = Scope { config_popup: Some(12), ..pad };
        assert_eq!(pad.publisher_surface(), PublisherSurface::Pad);
        assert_eq!(popup.publisher_surface(), PublisherSurface::ConfigPopup);
        assert_eq!(Scope { config_popup: None, ..popup }.publisher_surface(), PublisherSurface::Pad);
    }

    #[::core::prelude::v1::test]
    fn config_jump_returns_an_anchor_without_opening_or_activating_it() {
        let popup = Scope { config_popup: Some(12), ..scope(Tools::Closed) };
        let mut core = mounted();
        let frame = measured(&core, popup, 1000.);
        assert!(core.controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'A'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let outcome = core.controller.process_key_down(key, Some(&frame), core.generation);
        assert!(outcome.consumed && !core.controller.is_active());
        assert_eq!(outcome.selected_target.as_ref().and_then(|id| Role::selected(&core, popup, &frame, id)), Some(Role::MenuDocument));
    }
}
