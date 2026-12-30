//! PopupMenu exposes whole-popup focus only. Keep one measured surface for
//! the innermost level, and retain ancestor rows for pointer and Left/Escape.
use super::*;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
use multi_launcher::launcher::jump_mode::TargetKind;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Branch {
    Source,
    Markdown,
    Blocks,
    Table,
    Notes,
    Images,
    Todos,
    Tags,
}

#[derive(Clone)]
enum Entry {
    Branch(Branch),
    Command(MarkdownInsertion),
    Search(Entity<InputState>),
    Heading,
    Separator,
}

#[derive(Clone)]
pub(super) struct Row {
    label: String,
    entry: Entry,
    enabled: bool,
}
impl Row {
    fn new(label: impl Into<String>, entry: Entry) -> Self {
        let enabled = !matches!(entry, Entry::Heading | Entry::Separator);
        Self {
            label: label.into(),
            entry,
            enabled,
        }
    }
    pub(super) fn command(label: impl Into<String>, action: MarkdownInsertion) -> Self {
        Self::new(label, Entry::Command(action))
    }
    pub(super) fn heading(label: &str) -> Self {
        Self::new(label, Entry::Heading)
    }
    pub(super) fn search(label: &str, input: &Entity<InputState>) -> Self {
        Self::new(label, Entry::Search(input.clone()))
    }
    fn disabled(mut self, disabled: bool) -> Self {
        self.enabled = !disabled;
        self
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Options {
    pub table_context: Option<(bool, bool)>,
    pub source_too_large: bool,
    pub export_disabled: bool,
    pub has_selection: bool,
}

impl Options {
    fn rows(self, branch: Branch) -> Vec<Row> {
        use MarkdownInsertion as M;
        use TableEditOperation::*;
        use multi_launcher::notes_markdown::MarkdownExportFormat;
        let item = |label: &str, command| Row::command(label, command);
        let submenu = |label: &str, child| Row::new(label, Entry::Branch(child));
        let separator = || Row::new("", Entry::Separator);
        match branch {
            Branch::Source => vec![
                submenu("Markdown", Branch::Markdown),
                separator(),
                submenu("Insert link", Branch::Notes),
                submenu("Insert image", Branch::Images),
                submenu("Link todo", Branch::Todos),
                submenu("Insert tag", Branch::Tags),
            ],
            Branch::Markdown => {
                let mut rows = vec![
                    item("Add Checkbox", M::Checkbox),
                    item("Insert Timestamp", M::Timestamp),
                    item("Insert Link...", M::InsertLink),
                    item("Convert plain links", M::ConvertPlainLinks),
                    separator(),
                ];
                if self.source_too_large {
                    rows.push(Row::heading("Markdown exports are limited to 1 MiB."));
                }
                rows.extend([
                    item(
                        "Export Markdown…",
                        M::Export(MarkdownExportFormat::Markdown),
                    )
                    .disabled(self.export_disabled),
                    item("Export HTML…", M::Export(MarkdownExportFormat::Html))
                        .disabled(self.export_disabled),
                    item("Export / Print…", M::PrintPreview).disabled(self.export_disabled),
                    item("Bold Selection", M::Inline(MarkdownInlineFormat::Strong)),
                    item(
                        "Italic Selection",
                        M::Inline(MarkdownInlineFormat::Emphasis),
                    ),
                    item(
                        "Strikethrough Selection",
                        M::Inline(MarkdownInlineFormat::Strike),
                    ),
                    item("Inline Code", M::Inline(MarkdownInlineFormat::Code)),
                    submenu("Block snippet", Branch::Blocks),
                    submenu("Table", Branch::Table),
                    separator(),
                    item("Insert NOTE callout", M::InsertCallout("note")),
                    item("Insert WARNING callout", M::InsertCallout("warning")),
                    item("Insert TODO callout", M::InsertCallout("todo")),
                    item("Wrap selection in callout", M::WrapCallout),
                ]);
                rows
            }
            Branch::Blocks => {
                use MarkdownBlockSnippet::*;
                vec![
                    item("Heading 1", M::Block(Heading { level: 1 })),
                    item("Heading 2", M::Block(Heading { level: 2 })),
                    item("Heading 3", M::Block(Heading { level: 3 })),
                    separator(),
                    item("Quote", M::Block(Quote)),
                    item("Bullet list", M::Block(Bullet)),
                    item("Task item", M::Block(Task { checked: false })),
                    item(
                        "Code fence",
                        M::Block(CodeFence {
                            language: "text".into(),
                        }),
                    ),
                    item("Wiki link", M::Block(WikiLink)),
                ]
            }
            Branch::Table => {
                let mut rows = vec![
                    item("Insert 2-column table", M::Table(InsertTable)),
                    item("Insert custom table…", M::CustomTable),
                ];
                if let Some((remove_row, remove_column)) = self.table_context {
                    rows.push(separator());
                    rows.extend([
                        item("Insert row below", M::Table(InsertRowBelow)),
                        item("Remove row", M::Table(RemoveRow)).disabled(!remove_row),
                        item("Insert column right", M::Table(InsertColumnRight)),
                        item("Remove column", M::Table(RemoveColumn)).disabled(!remove_column),
                        item(
                            "Set current cell from selection",
                            M::Table(ReplaceCellWithSelection),
                        )
                        .disabled(!self.has_selection),
                    ]);
                }
                rows
            }
            Branch::Todos => std::iter::once(Row::heading("Select existing todo"))
                .chain(
                    load_todos_or_last_good(TODO_FILE)
                        .into_iter()
                        .take(12)
                        .map(|todo| {
                            Row::command(
                                format!("@todo:{} {}", todo.note_reference_id(), todo.text),
                                M::LinkTodo(todo),
                            )
                        }),
                )
                .collect(),
            Branch::Notes | Branch::Images | Branch::Tags => Vec::new(),
        }
    }
}

type Rect = Rc<Cell<Option<Bounds<Pixels>>>>;
struct Level {
    branch: Branch,
    parent_index: Option<usize>,
    rows: Vec<Row>,
    handles: Vec<FocusHandle>,
    rects: Vec<Rect>,
    bounds: Rect,
    scroll: ScrollHandle,
    focus: FocusHandle,
    picker: Option<tags::ReferencePicker>,
}

impl Level {
    fn new(
        branch: Branch,
        parent_index: Option<usize>,
        focus: FocusHandle,
        rows: Vec<Row>,
        picker: Option<tags::ReferencePicker>,
        cx: &App,
    ) -> Self {
        let handles = rows
            .iter()
            .map(|row| match &row.entry {
                Entry::Search(input) => input.focus_handle(cx),
                _ => cx.focus_handle().tab_stop(row.enabled),
            })
            .collect();
        let rects = rows.iter().map(|_| Rect::default()).collect();
        Self {
            branch,
            parent_index,
            rows,
            handles,
            rects,
            bounds: Rect::default(),
            scroll: ScrollHandle::new(),
            focus,
            picker,
        }
    }

    fn selected(&self, window: &Window) -> Option<usize> {
        self.handles
            .iter()
            .position(|handle| handle.is_focused(window))
    }

    fn contain_focus(&self, panel: Stateful<Div>, depth: usize) -> AnyElement {
        panel
            .focus_trap(("note-menu-focus", depth), &self.focus)
            .into_any_element()
    }
}

pub(super) struct Navigation {
    levels: Vec<Level>,
    options: Options,
    jump: scoped_jump::ScopedJump,
    presentation: u64,
    action: Rc<Cell<Option<MarkdownInsertion>>>,
    offset: Option<Point<Pixels>>,
}

impl Navigation {
    pub(super) fn new(
        origin: MarkdownMenuOrigin,
        focus: FocusHandle,
        controller: JumpModeController,
        action: Rc<Cell<Option<MarkdownInsertion>>>,
        presentation: u64,
        options: Options,
        cx: &App,
    ) -> Self {
        let branch = match origin {
            MarkdownMenuOrigin::Source => Branch::Source,
            MarkdownMenuOrigin::Toolbar => Branch::Markdown,
        };
        let root = Level::new(branch, None, focus, options.rows(branch), None, cx);
        Self {
            levels: vec![root],
            options,
            jump: scoped_jump::ScopedJump::new("note-menu", controller),
            presentation,
            action,
            offset: None,
        }
    }

    fn renew(&mut self) {
        self.jump = scoped_jump::ScopedJump::new("note-menu", self.jump.controller.fresh());
        self.offset = None;
    }

    fn show_child(&mut self, parent: usize, child: Level) {
        self.levels.truncate(parent + 1);
        self.levels.push(child);
        self.renew();
    }

    fn return_to_parent(&mut self) -> Option<FocusHandle> {
        let index = self.active().parent_index?;
        self.levels.pop();
        self.renew();
        Some(self.active().handles[index].clone())
    }

    fn current(&self, generation: u64) -> bool {
        self.jump.generation == generation
    }

    fn target(&self, index: usize) -> String {
        format!("level/{}/row/{index}", self.levels.len())
    }

    fn active(&self) -> &Level {
        &self.levels[self.levels.len() - 1]
    }

    fn owns(&self, window: &Window, cx: &App) -> bool {
        self.levels
            .iter()
            .any(|level| level.focus.contains_focused(window, cx))
    }
}

impl Owner {
    pub(in crate::gpui_frontend) fn focused_markdown_menu(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        self.editors
            .values()
            .find(|editor| {
                let view = editor.read(cx);
                view.host.window_id() == window.window_handle().window_id()
                    && view
                        .menu_navigation()
                        .is_some_and(|nav| nav.owns(window, cx))
            })
            .cloned()
    }
}

impl NoteEditor {
    fn menu_navigation(&self) -> Option<&Navigation> {
        self.markdown_menu.as_ref()?.navigation.as_ref()
    }
    fn navigation_mut(&mut self, generation: u64) -> Option<&mut Navigation> {
        self.markdown_menu
            .as_mut()?
            .navigation
            .as_mut()
            .filter(|nav| nav.current(generation))
    }
    fn menu_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.markdown_menu_available()
            && self.host_current(window, cx)
            && !window.has_active_prompt()
            && self
                .markdown_menu
                .as_ref()
                .is_some_and(|menu| menu.mount.matches(&self.mount))
            && self.menu_navigation().is_some_and(|nav| {
                nav.presentation == self.presentation_epoch && nav.owns(window, cx)
            })
            && self.root.upgrade().is_some_and(|root| {
                !root
                    .read(cx)
                    .root_menu_or_dialog_open(&window.context_stack())
            })
    }
    pub(super) fn refresh_reference_menu(
        &mut self,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        let Some(nav) = self
            .markdown_menu
            .as_mut()
            .and_then(|m| m.navigation.as_mut())
        else {
            return;
        };
        let Some(level) = nav.levels.last_mut() else {
            return;
        };
        let Some(picker) = level
            .picker
            .as_ref()
            .filter(|picker| picker.search == input)
        else {
            return;
        };
        let rows = picker.rows(cx);
        *level = Level::new(
            level.branch,
            level.parent_index,
            level.focus.clone(),
            rows,
            level.picker.take(),
            cx,
        );
        nav.renew();
        cx.notify();
    }

    fn close_menu_level(
        &mut self,
        generation: u64,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(nav) = self.navigation_mut(generation) else {
            return;
        };
        if !all && let Some(parent) = nav.return_to_parent() {
            parent.focus(window, cx);
            cx.notify();
        } else {
            // Row focus is ephemeral. Hand it back to the exact popup before
            // its deferred dismissal validates the source selection.
            if nav.owns(window, cx) {
                nav.levels[0].focus.focus(window, cx);
            }
            if let Some(menu) = &self.markdown_menu {
                menu.menu.update(cx, |_, cx| cx.emit(DismissEvent));
            }
        }
    }

    fn navigate_menu(
        &mut self,
        generation: u64,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.menu_current(window, cx) {
            return;
        }
        let Some(nav) = self.navigation_mut(generation) else {
            return;
        };
        let level = nav.active();
        let enabled = level
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.enabled.then_some(i))
            .collect::<Vec<_>>();
        if enabled.is_empty() {
            return;
        }
        let pos = level
            .selected(window)
            .and_then(|index| enabled.iter().position(|&i| i == index));
        let next = if forward {
            pos.map_or(0, |i| (i + 1) % enabled.len())
        } else {
            pos.unwrap_or(0).checked_sub(1).unwrap_or(enabled.len() - 1)
        };
        let index = enabled[next];
        level.handles[index].focus(window, cx);
        level.scroll.scroll_to_item(index);
        cx.notify();
    }

    fn activate_menu_row(
        &mut self,
        generation: u64,
        depth: usize,
        index: usize,
        hover: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.menu_current(window, cx) || (hover && window.last_input_was_keyboard()) {
            return;
        }
        let Some(nav) = self.menu_navigation().filter(|nav| nav.current(generation)) else {
            return;
        };
        let Some(level) = nav.levels.get(depth) else {
            return;
        };
        if level
            .picker
            .as_ref()
            .is_some_and(|picker| !picker.current(cx))
        {
            return;
        }
        let Some(row) = level.rows.get(index).filter(|row| row.enabled) else {
            return;
        };
        match &row.entry {
            Entry::Branch(branch) => {
                let branch = *branch;
                if nav
                    .levels
                    .get(depth + 1)
                    .is_some_and(|child| child.parent_index == Some(index))
                {
                    return;
                }
                let picker = tags::ReferencePicker::new(self, branch, window, cx);
                let rows = picker
                    .as_ref()
                    .map_or_else(|| nav.options.rows(branch), |picker| picker.rows(cx));
                let focus = cx.focus_handle();
                let child = Level::new(branch, Some(index), focus.clone(), rows, picker, cx);
                let Some(nav) = self.navigation_mut(generation) else {
                    return;
                };
                nav.show_child(depth, child);
                focus.focus(window, cx);
                cx.notify();
            }
            Entry::Command(action) if !hover => {
                if let Some(picker) = &level.picker
                    && !matches!(
                        action,
                        MarkdownInsertion::UploadImage | MarkdownInsertion::CaptureImage
                    )
                {
                    picker.clear_query();
                }
                nav.action.set(Some(action.clone()));
                self.close_menu_level(generation, true, window, cx);
            }
            Entry::Command(_) if depth + 1 < nav.levels.len() => {
                let Some(nav) = self.navigation_mut(generation) else {
                    return;
                };
                nav.levels.truncate(depth + 1);
                nav.renew();
                nav.active().focus.focus(window, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn confirm_menu_row(
        &mut self,
        generation: u64,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(nav) = self.menu_navigation().filter(|nav| nav.current(generation)) else {
            return;
        };
        let level = nav.active();
        let Some(index) = level.selected(window) else {
            return;
        };
        if right && !matches!(level.rows[index].entry, Entry::Branch(_)) {
            return;
        }
        self.activate_menu_row(generation, nav.levels.len() - 1, index, false, window, cx);
    }

    pub(in crate::gpui_frontend) fn handle_markdown_menu_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.menu_navigation().is_none() {
            return false;
        }
        let valid = self.menu_current(window, cx)
            && scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.presentation == note_editor_host::Presentation::Popout
                    || self.visibility.visible.load(Ordering::Acquire),
                window.is_window_active(),
                receipt,
            );
        let root = self.root.clone();
        let Some(nav) = self
            .markdown_menu
            .as_mut()
            .and_then(|m| m.navigation.as_mut())
        else {
            return false;
        };
        if !valid
            || !nav.active().focus.contains_focused(window, cx)
            || nav
                .active()
                .picker
                .as_ref()
                .is_some_and(|picker| !picker.current(cx))
            || nav.offset != Some(nav.active().scroll.offset())
        {
            if nav.jump.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let editing = nav
            .active()
            .picker
            .as_ref()
            .is_some_and(|picker| picker.search.focus_handle(cx).is_focused(window));
        if receipt.held
            && !editing
            && receipt.modifiers == Modifiers::default()
            && matches!(receipt.virtual_key, 0x0d | 0x20 | 0x1b)
        {
            return true;
        }
        if !nav.jump.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = nav.jump.frame.borrow();
        let retired = nav.jump.controller.reconcile_frame(frame.as_ref());
        let outcome =
            nav.jump
                .controller
                .process_key_down(receipt, frame.as_ref(), nav.jump.generation);
        let _ = root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(nav.jump.controller.held_owned_vkeys.drain())
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == nav.jump.generation && f.has_target(&id))
            && let Some(index) =
                nav.active().rows.iter().enumerate().find_map(|(i, row)| {
                    (row.enabled && nav.jump.id(nav.target(i)) == id).then_some(i)
                })
        {
            nav.active().handles[index].focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

impl Navigation {
    pub(super) fn render(&self, window: &Window, cx: &mut Context<NoteEditor>) -> AnyElement {
        let generation = self.jump.generation;
        let bounds = self
            .levels
            .iter()
            .map(|level| level.bounds.clone())
            .collect::<Vec<_>>();
        div()
            .id("note-authoring-menu")
            .key_context("PopupMenu")
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                cx.stop_propagation();
                view.navigate_menu(generation, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                cx.stop_propagation();
                view.navigate_menu(generation, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectLeft, window, cx| {
                cx.stop_propagation();
                if view
                    .menu_navigation()
                    .is_some_and(|nav| nav.levels.len() > 1)
                {
                    view.close_menu_level(generation, false, window, cx);
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectRight, window, cx| {
                cx.stop_propagation();
                view.confirm_menu_row(generation, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                cx.stop_propagation();
                view.confirm_menu_row(generation, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                cx.stop_propagation();
                view.close_menu_level(generation, false, window, cx);
            }))
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.menu_navigation().is_some_and(|nav| {
                        nav.active()
                            .picker
                            .as_ref()
                            .is_some_and(|picker| picker.search.read(cx).has_active_composition())
                    }) {
                        cx.propagate();
                        return;
                    }
                    cx.stop_propagation();
                    view.close_menu_level(generation, false, window, cx);
                },
            ))
            .on_mouse_down_out(
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if !bounds
                        .iter()
                        .any(|b| b.get().is_some_and(|rect| rect.contains(&event.position)))
                    {
                        view.close_menu_level(generation, true, window, cx);
                    }
                }),
            )
            .child(self.render_level(0, window, cx))
            .into_any_element()
    }

    fn render_level(
        &self,
        depth: usize,
        window: &Window,
        cx: &mut Context<NoteEditor>,
    ) -> AnyElement {
        let level = &self.levels[depth];
        let generation = self.jump.generation;
        let active = depth + 1 == self.levels.len();
        let draft = if active { self.jump.begin() } else { None };
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.control_border);
        let hover = appearance::to_hsla(palette.control_hover_fill);
        let focus = appearance::to_hsla(palette.focus);
        let selected = appearance::to_hsla(palette.selection_fill);
        let width = match level.branch {
            Branch::Source => 148.,
            Branch::Todos => 440.,
            Branch::Blocks => 180.,
            _ => 266.,
        };
        let bounds = level.bounds.clone();
        let mut rows = div()
            .id(("note-menu-list", depth))
            .flex()
            .flex_col()
            .gap_y(px(2.))
            .p(px(4.))
            .max_h((window.viewport_size().height - px(18.)).max(px(40.)))
            .overflow_y_scroll()
            .track_scroll(&level.scroll);
        for (index, row) in level.rows.iter().enumerate() {
            let name = self.target(index);
            let handle = &level.handles[index];
            let kind = if matches!(row.entry, Entry::Search(_)) {
                TargetKind::TextEntry
            } else {
                TargetKind::Button
            };
            let element = match &row.entry {
                Entry::Heading => div().px(px(6.)).child(row.label.clone()).into_any_element(),
                Entry::Separator => div().h(px(1.)).my(px(3.)).bg(border).into_any_element(),
                Entry::Search(input) => Input::new(input)
                    .aria_label(row.label.clone())
                    .into_any_element(),
                _ => {
                    let rect = level.rects[index].clone();
                    let branch = matches!(row.entry, Entry::Branch(_));
                    let opened = self
                        .levels
                        .get(depth + 1)
                        .is_some_and(|child| child.parent_index == Some(index));
                    div()
                        .id(format!("note-menu-row-{depth}-{index}"))
                        .relative()
                        .flex()
                        .items_center()
                        .min_h(gpui::rems(1.875))
                        .px(px(6.))
                        .gap_1()
                        .border_1()
                        .rounded(px(3.))
                        .border_color(gpui::transparent_black())
                        .role(gpui_kit::accesskit::Role::MenuItem)
                        .aria_label(row.label.clone())
                        .when(branch, |el| el.aria_expanded(opened))
                        .when(!row.enabled, |el| el.opacity(0.5))
                        .when(opened, |el| el.bg(selected))
                        .when(row.enabled, |el| {
                            el.track_focus(handle)
                                .focus(move |el| el.border_color(focus).bg(selected))
                                .hover(move |el| el.bg(hover))
                                .on_hover(cx.listener(move |view, hovered: &bool, window, cx| {
                                    if *hovered {
                                        view.activate_menu_row(
                                            generation, depth, index, true, window, cx,
                                        );
                                    }
                                }))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.activate_menu_row(
                                        generation, depth, index, false, window, cx,
                                    )
                                }))
                        })
                        .child(
                            canvas(move |bounds, _, _| rect.set(Some(bounds)), |_, _, _, _| {})
                                .absolute()
                                .inset_0(),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .whitespace_normal()
                                .child(row.label.clone()),
                        )
                        .when(branch, |el| el.child("›"))
                        .into_any_element()
                }
            };
            let element = if row.enabled && active {
                self.jump.wrap(
                    element,
                    name,
                    &row.label,
                    kind,
                    index as u64,
                    draft.clone(),
                    cx,
                )
            } else {
                element
            };
            rows = rows.child(div().flex_shrink_0().child(element));
        }
        let publisher = draft.map(|draft| {
            self.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(nav) = view.navigation_mut(generation) else {
                        return;
                    };
                    nav.offset = Some(nav.active().scroll.offset());
                    let focused = window.is_window_active()
                        && nav.active().focus.contains_focused(window, cx);
                    let controller = &mut nav.jump.controller;
                    let repaint = if focused {
                        controller.reconcile_frame(Some(frame))
                            || (changed && controller.is_active() && frame.matches_active_session)
                    } else {
                        controller.retire()
                    };
                    if repaint {
                        cx.notify();
                    }
                })
        });
        let child = self.levels.get(depth + 1).and_then(|child| {
            let anchor = level.rects.get(child.parent_index?)?.get()?;
            Some(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .attach(anchor, Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(self.render_level(depth + 1, window, cx)),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY + depth + 1),
            )
        });
        let panel = div()
            .id(("note-menu-level", depth))
            .relative()
            .role(gpui_kit::accesskit::Role::Menu)
            .occlude()
            .w(px(width).min(context_menu_width_limit(window)))
            .text_sm()
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(border)
            .rounded(px(5.))
            .child(
                canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(rows)
            .children(publisher)
            .children(child);
        level.contain_focus(panel, depth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    struct FocusFixture {
        level: Level,
        outside: FocusHandle,
    }

    impl Render for FocusFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = div().id("rows").children(
                self.level
                    .handles
                    .iter()
                    .map(|handle| div().track_focus(handle).size(px(20.))),
            );
            div()
                .child(div().track_focus(&self.outside))
                .child(self.level.contain_focus(rows, 1))
        }
    }

    #[::core::prelude::v1::test]
    fn note_menu_jump_tab_and_shift_tab_stay_in_the_active_level() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::base::init);
        let level = app.update(|cx| {
            Level::new(
                Branch::Table,
                Some(1),
                cx.focus_handle(),
                Options::default().rows(Branch::Table),
                None,
                cx,
            )
        });
        let first = level.handles[0].clone();
        let last = level.handles[1].clone();
        let (_, cx) = app.add_window_view(move |window, cx| {
            let view = cx.new(|cx| FocusFixture {
                level,
                outside: cx.focus_handle().tab_stop(true),
            });
            gpui_kit::base::Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.activate_window();
            last.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("tab");
        cx.update(|window, _| assert!(first.is_focused(window)));
        cx.simulate_keystrokes("shift-tab");
        cx.update(|window, _| assert!(last.is_focused(window)));
    }

    fn measured(nav: &Navigation) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(nav.jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(1000.)));
        for (index, row) in nav
            .active()
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
        {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(180.), px(30.)),
            );
            let metadata = TargetMetadata::new(
                nav.jump.id(nav.target(index)),
                row.label.clone(),
                TargetKind::Button,
                index as u64,
            );
            draft
                .targets
                .push(clipped_jump_geometry(metadata, bounds, viewport).unwrap());
        }
        draft.finish(
            None,
            &[],
            &nav.jump.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[::core::prelude::v1::test]
    fn note_menu_jump_retires_parent_and_child_geometry_at_each_handoff() {
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let mut nav = Navigation::new(
                MarkdownMenuOrigin::Source,
                cx.focus_handle(),
                JumpModeController::new(true, Default::default(), Default::default()),
                Rc::new(Cell::new(None)),
                1,
                Options::default(),
                cx,
            );
            let labels = nav
                .active()
                .rows
                .iter()
                .filter(|r| r.enabled)
                .map(|r| r.label.as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                labels,
                [
                    "Markdown",
                    "Insert link",
                    "Insert image",
                    "Link todo",
                    "Insert tag"
                ]
            );
            let root = measured(&nav);
            assert_eq!(root.target_ids().len(), 5);
            assert!(nav.jump.controller.start(&root));
            let anchor = nav.jump.id(nav.target(0));
            let key = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'A'.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let selected =
                nav.jump
                    .controller
                    .process_key_down(key, Some(&root), nav.jump.generation);
            assert_eq!(selected.selected_target, Some(anchor.clone()));
            assert!(nav.action.take().is_none());
            assert_eq!(nav.levels.len(), 1);
            let child = Level::new(
                Branch::Markdown,
                Some(0),
                cx.focus_handle(),
                nav.options.rows(Branch::Markdown),
                None,
                cx,
            );
            let anchor_focus = nav.active().handles[0].clone();
            nav.show_child(0, child);
            assert!(!nav.current(root.generation));
            let child = measured(&nav);
            assert_eq!(child.target_ids().len(), 17);
            assert!(!child.has_target(&anchor));
            assert!(nav.jump.controller.start(&child));
            assert!(
                nav.return_to_parent()
                    .is_some_and(|focus| focus == anchor_focus)
            );
            assert!(nav.return_to_parent().is_none());
            assert!(!nav.jump.controller.is_active());
            assert!(!nav.current(child.generation));
            assert!(!measured(&nav).has_target(&anchor));
        });
    }

    #[::core::prelude::v1::test]
    fn note_menu_jump_excludes_disabled_exports_and_contextual_table_actions() {
        let options = Options {
            source_too_large: true,
            export_disabled: true,
            table_context: Some((false, true)),
            has_selection: false,
        };
        let markdown = options.rows(Branch::Markdown);
        assert_eq!(markdown.iter().filter(|r| r.enabled).count(), 14);
        let table = options.rows(Branch::Table);
        let enabled = table
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            enabled,
            [
                "Insert 2-column table",
                "Insert custom table…",
                "Insert row below",
                "Insert column right",
                "Remove column"
            ]
        );
    }
}
