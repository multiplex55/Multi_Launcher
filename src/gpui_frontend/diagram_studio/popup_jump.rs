//! Controlled Studio menus keep Jump targets scoped to the visible popup.
use super::*;
use document_templates::{Choice, MenuReceipt};
use gpui_kit::base::FocusTrapElement;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use gpui_kit::component::{Icon, IconName};
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    File,
    Edit,
    View,
    Templates,
    GraphDirection,
    GraphSelection,
    GraphShape,
    GraphGroup,
    GraphFrom,
    GraphTo,
    ColorPreset,
    Export,
    VisualObject,
    VisualPreset,
    VisualFrame,
    VisualOrientation,
    VisualFromObject,
    VisualFromAnchor,
    VisualToObject,
    VisualToAnchor,
    VisualRoute,
    VisualDirection,
    VisualLayer,
    VisualFont,
    VisualLine,
    VisualLabelFont,
}

impl Menu {
    fn index(self) -> usize {
        match self {
            Self::File => 0,
            Self::View => 1,
            Self::Edit => 2,
            Self::Templates => 3,
            Self::GraphDirection => 4,
            Self::GraphSelection => 5,
            Self::GraphShape => 6,
            Self::GraphGroup => 7,
            Self::GraphFrom => 8,
            Self::GraphTo => 9,
            Self::ColorPreset => 10,
            Self::Export => 11,
            Self::VisualObject => 12,
            Self::VisualPreset => 13,
            Self::VisualFrame => 14,
            Self::VisualOrientation => 15,
            Self::VisualFromObject => 16,
            Self::VisualFromAnchor => 17,
            Self::VisualToObject => 18,
            Self::VisualToAnchor => 19,
            Self::VisualRoute => 20,
            Self::VisualDirection => 21,
            Self::VisualLayer => 22,
            Self::VisualFont => 23,
            Self::VisualLine => 24,
            Self::VisualLabelFont => 25,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Edit => "edit",
            Self::View => "view",
            Self::Templates => "templates",
            Self::GraphDirection => "diagram-mermaid-direction",
            Self::GraphSelection => "diagram-mermaid-select-element",
            Self::GraphShape => "diagram-mermaid-node-shape",
            Self::GraphGroup => "diagram-mermaid-node-group",
            Self::GraphFrom => "diagram-mermaid-edge-from",
            Self::GraphTo => "diagram-mermaid-edge-to",
            Self::ColorPreset => "diagram-mermaid-color-preset",
            Self::Export => "export-image",
            Self::VisualObject => "diagram-visual-object-select",
            Self::VisualPreset => "diagram-visual-preset-select",
            Self::VisualFrame => "diagram-visual-frame-membership",
            Self::VisualOrientation => "diagram-visual-swimlane-orientation",
            Self::VisualFromObject => "diagram-visual-connector-from-object",
            Self::VisualFromAnchor => "diagram-visual-connector-from-anchor",
            Self::VisualToObject => "diagram-visual-connector-to-object",
            Self::VisualToAnchor => "diagram-visual-connector-to-anchor",
            Self::VisualRoute => "diagram-visual-connector-route",
            Self::VisualDirection => "diagram-visual-connector-direction",
            Self::VisualLayer => "diagram-visual-object-layer",
            Self::VisualFont => "diagram-visual-object-font",
            Self::VisualLine => "diagram-visual-object-line",
            Self::VisualLabelFont => "diagram-visual-label-font",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::View => "View",
            Self::Templates => "Templates",
            Self::GraphDirection => "Direction",
            Self::GraphSelection => "Selection",
            Self::GraphShape => "Shape",
            Self::GraphGroup => "Group",
            Self::GraphFrom => "From",
            Self::GraphTo => "To",
            Self::ColorPreset => "Color preset",
            Self::Export => "Export image",
            Self::VisualObject => "Object",
            Self::VisualPreset => "Preset",
            Self::VisualFrame => "Parent frame",
            Self::VisualOrientation => "Lane orientation",
            Self::VisualFromObject => "From object",
            Self::VisualFromAnchor => "From anchor",
            Self::VisualToObject => "To object",
            Self::VisualToAnchor => "To anchor",
            Self::VisualRoute => "Route",
            Self::VisualDirection => "Arrows",
            Self::VisualLayer => "Layer",
            Self::VisualFont => "Font family",
            Self::VisualLine => "Line style",
            Self::VisualLabelFont => "Label font",
        }
    }
}

struct Trigger {
    focus: FocusHandle,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

#[derive(Clone)]
pub(super) enum Command {
    New(NewKind),
    File(FileAction),
    History(bool),
    View(ViewAction),
    Viewer(Option<gpui::EntityId>),
    Template(Choice),
    Graph(mermaid_graph::GraphChoice, mermaid_graph::GraphReceipt, Option<Rc<()>>),
    Color {
        receipt: Rc<source_colors::ColorReceipt>,
        expected: Option<multi_launcher::diagram::MermaidTheme>,
        theme: Option<multi_launcher::diagram::MermaidTheme>,
    },
    Export(visual_export::Choice, visual_export::ExportReceipt),
    Visual(visual_canvas::VisualMenuChoice),
}

#[derive(Clone)]
pub(super) enum Item {
    Action {
        label: String,
        command: Command,
        enabled: bool,
        checked: bool,
    },
    Separator,
    Heading(&'static str),
}

impl Item {
    pub(super) fn action(label: impl Into<String>, command: Command, enabled: bool, checked: bool) -> Self {
        Self::Action {
            label: label.into(),
            command,
            enabled,
            checked,
        }
    }

    fn enabled(&self) -> bool {
        matches!(self, Self::Action { enabled: true, .. })
    }
}

struct Row {
    item: Item,
    focus: FocusHandle,
}

struct Open {
    serial: u64,
    menu: Menu,
    scope: jump::Scope,
    native: Option<NativeWindow>,
    template: Option<MenuReceipt>,
    rows: Vec<Row>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    offset: Rc<Cell<Option<Point<Pixels>>>>,
    core: scoped_jump::ScopedJump,
    _blur: Subscription,
    _activation: Subscription,
}

impl Open {
    fn target(&self, index: usize) -> String {
        format!("popup/{}/{index}", self.menu.name())
    }

    fn focused_row(&self, window: &Window) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.item.enabled() && row.focus.is_focused(window))
    }

    fn owns_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || self.focused_row(window).is_some()
    }
}

pub(super) struct PopupState {
    triggers: [Trigger; 26],
    serial: u64,
    open: Option<Open>,
}

impl PopupState {
    pub(super) fn new(cx: &mut Context<DiagramStudio>) -> Self {
        Self {
            triggers: std::array::from_fn(|_| Trigger {
                focus: cx.focus_handle(),
                bounds: Rc::new(Cell::new(None)),
            }),
            serial: 0,
            open: None,
        }
    }
}

fn popup_context_current(contexts: &[KeyContext]) -> bool {
    let Some(index) = contexts
        .iter()
        .rposition(|context| context_stack_has_primary(std::slice::from_ref(context), "PopupMenu"))
    else {
        return false;
    };
    context_stack_has_primary(&contexts[index + 1..], "DiagramStudioPopup")
}

fn next_enabled(
    rows: impl IntoIterator<Item = bool>,
    current: Option<usize>,
    forward: bool,
) -> Option<usize> {
    let enabled: Vec<_> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(index, enabled)| enabled.then_some(index))
        .collect();
    if enabled.is_empty() {
        return None;
    }
    let position = current.and_then(|index| enabled.iter().position(|entry| *entry == index));
    let next = match (position, forward) {
        (Some(index), true) => (index + 1) % enabled.len(),
        (Some(index), false) => (index + enabled.len() - 1) % enabled.len(),
        (None, true) => 0,
        (None, false) => enabled.len() - 1,
    };
    Some(enabled[next])
}

impl DiagramStudio {
    pub(super) fn diagram_popup_button(
        &self,
        menu: Menu,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trigger = &self.popup_jump.triggers[menu.index()];
        let bounds = trigger.bounds.clone();
        let button = self.jump.bind_focus(
            Button::new(("diagram-studio-menu", menu.index()))
                .label(menu.label())
                .disabled(locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    studio.open_diagram_popup(menu, window, cx)
                })),
            menu.name(),
            &trigger.focus,
            !locked,
            cx,
        );
        let surface = div()
            .relative()
            .child(
                canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(button);
        self.jump.wrap(
            surface,
            menu.name(),
            menu.label(),
            menu.index() as u64,
            !locked,
            cx,
        )
    }

    pub(super) fn diagram_picker_button(
        &self,
        menu: Menu,
        label: String,
        items: Vec<Item>,
        locked: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let trigger = &self.popup_jump.triggers[menu.index()];
        let bounds = trigger.bounds.clone();
        let order = match menu {
            Menu::GraphDirection => 10,
            Menu::GraphSelection => 11,
            Menu::GraphShape | Menu::GraphFrom => 110,
            Menu::GraphGroup | Menu::GraphTo => 111,
            Menu::ColorPreset => 120,
            Menu::Export => 20,
            Menu::VisualObject => 100,
            Menu::VisualPreset => 101,
            Menu::VisualFrame => 102,
            Menu::VisualOrientation => 103,
            Menu::VisualFromObject => 104,
            Menu::VisualFromAnchor => 105,
            Menu::VisualToObject => 106,
            Menu::VisualToAnchor => 107,
            Menu::VisualRoute => 108,
            Menu::VisualDirection => 109,
            Menu::VisualLayer => 110,
            Menu::VisualFont => 111,
            Menu::VisualLine => 112,
            Menu::VisualLabelFont => 113,
            _ => unreachable!(),
        };
        let button = self.jump.bind_focus(
            Button::new(menu.name()).label(label.clone()).disabled(locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    studio.open_diagram_items(menu, items.clone(), None, window, cx);
                })),
            menu.name(), &trigger.focus, !locked, cx,
        );
        let surface = div().relative()
            .child(canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                .absolute().inset_0())
            .child(button);
        self.jump.wrap(surface, menu.name(), &label, order, !locked, cx)
    }

    fn diagram_popup_items(
        &self,
        menu: Menu,
        cx: &App,
    ) -> Option<(Vec<Item>, Option<MenuReceipt>)> {
        let mermaid = self
            .document
            .as_ref()
            .and_then(DiagramDocumentController::session)
            .is_some();
        let mut items = Vec::new();
        let mut template = None;
        match menu {
            Menu::File => {
                items.push(Item::action(
                    "New Mermaid",
                    Command::New(NewKind::Mermaid),
                    true,
                    false,
                ));
                items.push(Item::action(
                    "New Visual",
                    Command::New(NewKind::Visual),
                    true,
                    false,
                ));
                for (label, action) in [
                    ("Open…", FileAction::Open),
                    ("Import Mermaid source…", FileAction::ImportMermaid),
                    ("Convert to Visual Copy…", FileAction::ConvertMermaidCopy),
                    ("Save", FileAction::Save),
                    ("Save As…", FileAction::SaveAs),
                ] {
                    if action == FileAction::ConvertMermaidCopy && !mermaid {
                        continue;
                    }
                    items.push(Item::action(label, Command::File(action), true, false));
                }
            }
            Menu::Edit => {
                let dirty = self.visual_properties_dirty(cx);
                for (label, redo, available) in [
                    (
                        "Undo",
                        false,
                        self.document
                            .as_ref()
                            .is_some_and(DiagramDocumentController::can_undo),
                    ),
                    (
                        "Redo",
                        true,
                        self.document
                            .as_ref()
                            .is_some_and(DiagramDocumentController::can_redo),
                    ),
                ] {
                    items.push(Item::action(
                        label,
                        Command::History(redo),
                        history_available(false, dirty, available),
                        false,
                    ));
                }
            }
            Menu::View => {
                if mermaid {
                    for (label, action, checked) in [
                        ("Source", ViewAction::Source, self.mode.is_source()),
                        ("Visual", ViewAction::Visual, self.mode == ViewMode::Visual),
                        ("Split", ViewAction::Split, self.mode == ViewMode::Split),
                    ] {
                        items.push(Item::action(label, Command::View(action), true, checked));
                    }
                    if self.mode.is_source() {
                        items.push(Item::action(
                            "Show preview",
                            Command::View(ViewAction::ShowPreview),
                            true,
                            false,
                        ));
                    }
                } else {
                    let viewer = self.viewer.as_ref().map(Entity::entity_id);
                    items.push(Item::action(
                        if viewer.is_some() {
                            "Focus viewer"
                        } else {
                            "Open viewer"
                        },
                        Command::Viewer(viewer),
                        true,
                        false,
                    ));
                }
            }
            Menu::Templates => {
                let receipt = self.template_receipt(cx)?;
                for (label, choice) in document_templates::choices(receipt.kind, receipt.preset) {
                    if choice == Choice::Preset(None) {
                        items.push(Item::Separator);
                        items.push(Item::Heading("Preset for new templates"));
                    }
                    let checked =
                        matches!(choice, Choice::Preset(preset) if preset == receipt.preset);
                    items.push(Item::action(
                        label,
                        Command::Template(choice),
                        true,
                        checked,
                    ));
                }
                template = Some(receipt);
            }
            _ => return None,
        }
        Some((items, template))
    }

    fn diagram_popup_host_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.input_owner_current(window, cx)
            && !window.has_active_prompt()
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    root.read(cx).floating_workspace.active_capture().is_none()
                }))
            && !context_stack_has_primary(&window.context_stack(), "Dialog")
            && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
    }

    fn diagram_popup_current(&self, serial: u64, window: &mut Window, cx: &mut App) -> bool {
        self.popup_jump.open.as_ref().is_some_and(|open| {
            open.serial == serial
                && self.native == open.native
                && self.jump_scope(cx).as_ref() == Some(&open.scope)
        }) && self.diagram_popup_host_current(window, cx)
    }

    fn open_diagram_popup(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let Some((items, template)) = self.diagram_popup_items(menu, cx) else { return; };
        self.open_diagram_items(menu, items, template, window, cx);
    }

    fn open_diagram_items(
        &mut self, menu: Menu, items: Vec<Item>, template: Option<MenuReceipt>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self
            .popup_jump
            .open
            .as_ref()
            .is_some_and(|open| open.menu == menu)
        {
            self.dismiss_diagram_popup(None, window, cx);
            return;
        }
        if !self.diagram_popup_host_current(window, cx)
            || self.busy()
            || self.pending()
            || self.inline_label_active()
            || self.visual.connector_tool_active()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && self.popup_jump.open.is_none()
        {
            return;
        }
        let Some(scope) = self.jump_scope(cx) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let core = scoped_jump::ScopedJump::new(
            "diagram-studio-popup",
            root.read(cx).search_jump_mode.fresh(),
        );
        self.popup_jump.serial = self.popup_jump.serial.wrapping_add(1).max(1);
        let serial = self.popup_jump.serial;
        let focus = cx.focus_handle();
        let blur = cx.on_focus_out(&focus, window, move |_, _, window, cx| {
            let owner = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = owner.update(cx, |studio, cx| {
                    if studio.popup_jump.open.as_ref().is_some_and(|open| {
                        open.serial == serial && !open.focus.contains_focused(window, cx)
                    }) {
                        studio.popup_jump.open = None;
                        cx.notify();
                    }
                });
            });
        });
        let activation = cx.observe_window_activation(window, move |studio, window, cx| {
            if !window.is_window_active()
                && studio
                    .popup_jump
                    .open
                    .as_ref()
                    .is_some_and(|open| open.serial == serial)
            {
                studio.popup_jump.open = None;
                cx.notify();
            }
        });
        let rows = items
            .into_iter()
            .map(|item| Row {
                item,
                focus: cx.focus_handle().tab_stop(true),
            })
            .collect();
        self.popup_jump.open = Some(Open {
            serial,
            menu,
            scope,
            native: self.native,
            template,
            rows,
            focus: focus.clone(),
            scroll: ScrollHandle::new(),
            offset: Rc::new(Cell::new(None)),
            core,
            _blur: blur,
            _activation: activation,
        });
        focus.focus(window, cx);
        cx.notify();
    }

    fn dismiss_diagram_popup(
        &mut self,
        command: Option<Command>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.popup_jump.open.take() else {
            return;
        };
        let serial = open.serial;
        let scope = open.scope.clone();
        let template = open.template.clone();
        let trigger = self.popup_jump.triggers[open.menu.index()].focus.clone();
        let focus = open.focus.clone();
        let rows: Vec<_> = open
            .rows
            .iter()
            .filter(|row| row.item.enabled())
            .map(|row| row.focus.clone())
            .collect();
        let owner = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |studio, cx| {
                if studio.popup_jump.serial != serial
                    || studio.popup_jump.open.is_some()
                    || studio.jump_scope(cx).as_ref() != Some(&scope)
                    || !studio.diagram_popup_host_current(window, cx)
                    || !window.focused(cx).is_none_or(|current| {
                        current == trigger || current == focus || rows.contains(&current)
                    })
                {
                    return;
                }
                trigger.focus(window, cx);
                if let Some(command) = command {
                    let owner = cx.entity().downgrade();
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |studio, cx| {
                            if studio.popup_jump.serial != serial
                                || studio.popup_jump.open.is_some()
                                || !trigger.is_focused(window)
                                || studio.jump_scope(cx).as_ref() != Some(&scope)
                                || !studio.diagram_popup_host_current(window, cx)
                            {
                                return;
                            }
                            match command {
                                Command::New(kind) => studio.new_document(kind, window, cx),
                                Command::File(action) => studio.file_action(action, window, cx),
                                Command::History(redo) => {
                                    let available = studio.document.as_ref().is_some_and(|doc| {
                                        if redo { doc.can_redo() } else { doc.can_undo() }
                                    });
                                    if history_available(
                                        false,
                                        studio.visual_properties_dirty(cx),
                                        available,
                                    ) {
                                        studio.edit_history(redo, window, cx);
                                    }
                                }
                                Command::View(action) => {
                                    let receipt = ViewModeReceipt {
                                        mount: studio.mount.clone(),
                                        host: studio.host.window_id(),
                                        native: studio.native,
                                        identity: studio.identity.clone(),
                                        mode: studio.mode,
                                    };
                                    studio.change_view_mode(action, &receipt, window, cx);
                                }
                                Command::Viewer(viewer) => {
                                    studio.open_or_focus_viewer(viewer, window, cx)
                                }
                                Command::Template(choice) => {
                                    if let Some(receipt) = template.as_ref() {
                                        studio.apply_template_choice(receipt, choice, window, cx);
                                    }
                                }
                                Command::Graph(choice, receipt, token) => {
                                    studio.apply_graph_choice(choice, &receipt, token.as_ref(), window, cx);
                                }
                                Command::Color { receipt, expected, theme } => {
                                    studio.apply_color_preset(&receipt, expected, theme, window, cx);
                                }
                                Command::Export(choice, receipt) => {
                                    studio.apply_export_choice(choice, &receipt, window, cx);
                                }
                                Command::Visual(choice) => studio.apply_visual_menu_choice(choice, window, cx),
                            }
                        });
                    });
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    pub(super) fn render_diagram_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let serial = self.popup_jump.open.as_ref()?.serial;
        if !self.diagram_popup_current(serial, window, cx) {
            self.popup_jump.open = None;
            return None;
        }
        self.popup_jump
            .open
            .as_mut()?
            .core
            .controller
            .sync_configuration();
        let open = self.popup_jump.open.as_ref()?;
        let bounds = self.popup_jump.triggers[open.menu.index()].bounds.get()?;
        let draft = open.core.begin();
        let offset = open.offset.clone();
        let scroll = open.scroll.clone();
        let measured_scroll = canvas(
            move |_, _, _| offset.set(Some(scroll.offset())),
            |_, _, _, _| {},
        )
        .absolute()
        .size(px(0.));
        let palette = appearance::current(cx).palette;
        let mut rows = div()
            .id("diagram-studio-popup-scroll")
            .flex()
            .flex_col()
            .gap_y(px(2.))
            .p(px(4.))
            .overflow_y_scroll()
            .max_h((window.viewport_size().height - px(16.)).max(px(40.)))
            .track_scroll(&open.scroll);
        for (index, row) in open.rows.iter().enumerate() {
            let Item::Action {
                label,
                enabled,
                checked,
                ..
            } = &row.item
            else {
                let decoration = match &row.item {
                    Item::Separator => div()
                        .h(px(1.))
                        .my(px(3.))
                        .bg(appearance::to_hsla(palette.control_border)),
                    Item::Heading(label) => div().px(px(7.)).py(px(3.)).child(*label),
                    Item::Action { .. } => unreachable!(),
                };
                rows = rows.child(decoration);
                continue;
            };
            let label = label.clone();
            let enabled = *enabled;
            let checked = *checked;
            let element = div()
                .id(("diagram-studio-popup-row", index))
                .relative()
                .flex()
                .items_center()
                .gap_x(px(6.))
                .min_h(px(27.))
                .min_w(px(170.))
                .px(px(7.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .role(gpui_kit::accesskit::Role::MenuItem)
                .aria_label(label.clone())
                .when(enabled, |element| {
                    element
                        .track_focus(&row.focus)
                        .focus(|element| {
                            element
                                .border_color(appearance::to_hsla(palette.focus))
                                .bg(appearance::to_hsla(palette.selection_fill))
                        })
                        .hover(|element| {
                            element.bg(appearance::to_hsla(palette.control_hover_fill))
                        })
                })
                .when(!enabled, |element| element.opacity(0.5))
                .when(checked, |element| {
                    element.child(Icon::new(IconName::Check).xsmall())
                })
                .child(div().flex_1().child(label.clone()))
                .when(enabled, |element| {
                    element
                        .on_hover(cx.listener(move |studio, hovered: &bool, window, cx| {
                            if *hovered
                                && !window.last_input_was_keyboard()
                                && studio.diagram_popup_current(serial, window, cx)
                                && let Some(row) = studio
                                    .popup_jump
                                    .open
                                    .as_ref()
                                    .and_then(|open| open.rows.get(index))
                                && row.item.enabled()
                            {
                                row.focus.focus(window, cx);
                            }
                        }))
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            cx.stop_propagation();
                            studio.activate_diagram_popup(serial, index, window, cx);
                        }))
                });
            rows = rows.child(if enabled {
                open.core.wrap(
                    element,
                    open.target(index),
                    &label,
                    TargetKind::Action,
                    index as u64,
                    draft.clone(),
                    cx,
                )
            } else {
                gpui_kit::base::disabled_accessibility_node(element).into_any_element()
            });
        }
        // Publish after the deferred popup's rows have been measured.
        let publisher = draft.map(|draft| {
            let slot = open.core.frame.clone();
            open.core
                .publish(draft, cx, move |studio, frame, window, cx, changed| {
                    let Some(open) = studio.popup_jump.open.as_mut().filter(|open| {
                        open.serial == serial && Rc::ptr_eq(&slot, &open.core.frame)
                    }) else {
                        return;
                    };
                    if !window.is_window_active() || !open.focus.contains_focused(window, cx) {
                        if open.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    if open.core.controller.reconcile_frame(Some(frame))
                        || changed
                            && open.core.controller.is_active()
                            && frame.matches_active_session
                    {
                        cx.notify();
                    }
                })
        });
        let focus = open.focus.clone();
        let popup = div()
            .id("diagram-studio-popup")
            .relative()
            .key_context("PopupMenu")
            .role(gpui_kit::accesskit::Role::Menu)
            .occlude()
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .rounded(px(5.))
            .on_action(cx.listener(move |studio, _: &SelectUp, window, cx| {
                if studio.diagram_popup_owns_key(serial, window, cx) {
                    cx.stop_propagation();
                    studio.move_diagram_popup(serial, false, window, cx);
                }
            }))
            .on_action(cx.listener(move |studio, _: &SelectDown, window, cx| {
                if studio.diagram_popup_owns_key(serial, window, cx) {
                    cx.stop_propagation();
                    studio.move_diagram_popup(serial, true, window, cx);
                }
            }))
            .on_action(cx.listener(move |studio, _: &Confirm, window, cx| {
                if studio.diagram_popup_owns_key(serial, window, cx) {
                    cx.stop_propagation();
                    if let Some(index) = studio
                        .popup_jump
                        .open
                        .as_ref()
                        .and_then(|open| open.focused_row(window))
                    {
                        studio.activate_diagram_popup(serial, index, window, cx);
                    }
                }
            }))
            .on_action(cx.listener(move |studio, _: &Cancel, window, cx| {
                if studio.diagram_popup_owns_key(serial, window, cx) {
                    cx.stop_propagation();
                    studio.dismiss_diagram_popup(None, window, cx);
                }
            }))
            .on_mouse_down_out(
                cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                    let Some(open) = studio
                        .popup_jump
                        .open
                        .as_ref()
                        .filter(|open| open.serial == serial)
                    else {
                        return;
                    };
                    if !studio.popup_jump.triggers[open.menu.index()]
                        .bounds
                        .get()
                        .is_some_and(|bounds| bounds.contains(&event.position))
                    {
                        studio.dismiss_diagram_popup(None, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .key_context("DiagramStudioPopup")
                    .track_focus(&focus)
                    .child(rows)
                    .focus_trap("diagram-studio-popup-trap", &focus),
            )
            .child(measured_scroll)
            .children(publisher);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(bounds, Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(popup),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    fn diagram_popup_owns_key(&self, serial: u64, window: &mut Window, cx: &mut App) -> bool {
        popup_context_current(&window.context_stack())
            && self.diagram_popup_current(serial, window, cx)
            && self
                .popup_jump
                .open
                .as_ref()
                .is_some_and(|open| open.owns_focus(window))
    }

    fn activate_diagram_popup(
        &mut self,
        serial: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.diagram_popup_current(serial, window, cx) {
            return;
        }
        let command = self
            .popup_jump
            .open
            .as_ref()
            .and_then(|open| open.rows.get(index))
            .and_then(|row| match &row.item {
                Item::Action {
                    command,
                    enabled: true,
                    ..
                } => Some(command.clone()),
                _ => None,
            });
        if command.is_some() {
            self.dismiss_diagram_popup(command, window, cx);
        }
    }

    fn move_diagram_popup(
        &mut self,
        serial: u64,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.diagram_popup_owns_key(serial, window, cx) {
            return;
        }
        let Some(open) = self.popup_jump.open.as_ref() else {
            return;
        };
        let Some(index) = next_enabled(
            open.rows.iter().map(|row| row.item.enabled()),
            open.focused_row(window),
            forward,
        ) else {
            return;
        };
        open.scroll.scroll_to_item(index);
        open.rows[index].focus.focus(window, cx);
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn handle_popup_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(serial) = self.popup_jump.open.as_ref().map(|open| open.serial) else {
            return false;
        };
        let allowed = self.diagram_popup_owns_key(serial, window, cx)
            && self
                .popup_jump
                .open
                .as_ref()
                .is_some_and(|open| open.offset.get() == Some(open.scroll.offset()))
            && scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.popout
                    || self.root.upgrade().is_some_and(|root| {
                        let visibility = &root.read(cx).root_visibility;
                        visibility.active.load(Ordering::Acquire)
                            && visibility.visible.load(Ordering::Acquire)
                    }),
                window.is_window_active(),
                receipt,
            );
        let Some(open) = self.popup_jump.open.as_mut() else {
            return false;
        };
        if !allowed {
            if open.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
        {
            return true;
        }
        if !open.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let slot = open.core.frame.clone();
        let frame = slot.borrow();
        let retired = open.core.controller.reconcile_frame(frame.as_ref());
        let outcome =
            open.core
                .controller
                .process_key_down(receipt, frame.as_ref(), open.core.generation);
        let focus = outcome.selected_target.as_ref().and_then(|target| {
            let frame = frame.as_ref()?;
            if frame.generation != open.core.generation || !frame.has_target(target) {
                return None;
            }
            open.rows.iter().enumerate().find_map(|(index, row)| {
                (row.item.enabled() && open.core.id(open.target(index)) == *target)
                    .then(|| row.focus.clone())
            })
        });
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(open.core.controller.held_owned_vkeys.drain());
        });
        drop(frame);
        // Jump resolves focus only. Confirm or click owns command activation.
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn unavailable_menu_item_reports_its_role_and_disabled_state() {
        use gpui::Element as _;
        use gpui_kit::accesskit::{Node, Role};

        let row = div().id("undo").role(Role::MenuItem).aria_label("Undo");
        let item = gpui_kit::base::disabled_accessibility_node(row).into_element();
        assert_eq!(item.a11y_role(), Some(Role::MenuItem));
        let mut node = Node::new(Role::MenuItem);
        item.write_a11y_info(&mut node);
        assert!(node.is_disabled());
    }

    #[::core::prelude::v1::test]
    fn popup_jump_requires_the_innermost_popup_context() {
        let contexts = |names: &[&str]| {
            names
                .iter()
                .map(|name| KeyContext::parse(name).unwrap())
                .collect::<Vec<_>>()
        };
        assert!(popup_context_current(&contexts(&[
            "DiagramStudioPane",
            "PopupMenu",
            "DiagramStudioPopup",
            "Button"
        ])));
        assert!(!popup_context_current(&contexts(&[
            "PopupMenu",
            "DiagramStudioPopup",
            "PopupMenu",
            "Button"
        ])));
        assert!(!popup_context_current(&contexts(&["DiagramStudioPopup"])));
        assert!(!popup_context_current(&contexts(&[
            "PopupMenu",
            "CalculationPadConfig"
        ])));
    }

    #[::core::prelude::v1::test]
    fn studio_picker_scopes_have_distinct_trigger_and_option_targets() {
        let menus = [
            Menu::File, Menu::View, Menu::Edit, Menu::Templates,
            Menu::GraphDirection, Menu::GraphSelection, Menu::GraphShape, Menu::GraphGroup,
            Menu::GraphFrom, Menu::GraphTo, Menu::ColorPreset, Menu::Export,
            Menu::VisualObject, Menu::VisualPreset, Menu::VisualFrame, Menu::VisualOrientation,
            Menu::VisualFromObject, Menu::VisualFromAnchor, Menu::VisualToObject, Menu::VisualToAnchor,
            Menu::VisualRoute, Menu::VisualDirection, Menu::VisualLayer, Menu::VisualFont,
            Menu::VisualLine, Menu::VisualLabelFont,
        ];
        let mut names = std::collections::HashSet::new();
        for (index, menu) in menus.into_iter().enumerate() {
            assert_eq!(menu.index(), index);
            assert!(names.insert(menu.name()));
            assert_ne!(format!("popup/{}/0", menu.name()), format!("popup/{}/1", menu.name()));
        }
        assert_ne!(Menu::GraphFrom.name(), Menu::GraphTo.name());
    }

    #[::core::prelude::v1::test]
    fn keyboard_navigation_skips_disabled_and_heading_rows_and_wraps() {
        let rows = [false, true, false, false, true, false];
        assert_eq!(next_enabled(rows, None, true), Some(1));
        assert_eq!(next_enabled(rows, None, false), Some(4));
        assert_eq!(next_enabled(rows, Some(1), true), Some(4));
        assert_eq!(next_enabled(rows, Some(4), true), Some(1));
        assert_eq!(next_enabled(rows, Some(1), false), Some(4));
        assert_eq!(next_enabled(rows, Some(4), false), Some(1));
        assert_eq!(next_enabled([false, false], None, true), None);
    }
}
