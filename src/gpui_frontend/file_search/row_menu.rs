use super::*;

// Selection may change between paint and a right press. The displayed row
// itself must still be the same occurrence, including its literal path.
fn same_rendered_row(mut rendered: SelectionReceipt, live: &SelectionReceipt) -> bool {
    rendered.selection_revision = live.selection_revision;
    rendered == *live && rendered.path.as_os_str() == live.path.as_os_str()
}

#[derive(Clone)]
pub(super) struct RowMenuReceipt {
    serial: u64,
    mount: utility_mount::MountReceipt,
    projection: (u64, u64, usize),
    row: SelectionReceipt,
    settings: Arc<FileSearchSettings>,
}

impl RowMenuReceipt {
    #[cfg(any(windows, test))]
    fn operations_source(&self) -> Option<&SelectionReceipt> {
        matches!(self.row.kind, FileKind::File | FileKind::Directory)
            .then_some(&self.row)
    }

    fn is_current(
        &self,
        serial: u64,
        mount: &utility_mount::MountReceipt,
        projection: (u64, u64, usize),
        row: Option<&SelectionReceipt>,
    ) -> bool {
        self.serial == serial
            && self.mount.is_current()
            && self.mount.matches(mount)
            && self.projection == projection
            && row.is_some_and(|row| self.row.matches_current(row))
    }
}

#[cfg(windows)]
#[derive(Clone)]
pub(super) enum OperationsOrigin {
    Toolbar(utility_mount::MountReceipt, SelectionReceipt),
    Menu(RowMenuReceipt, FocusHandle),
}

#[cfg(windows)]
impl OperationsOrigin {
    pub(super) fn mount(&self) -> &utility_mount::MountReceipt {
        match self {
            Self::Toolbar(mount, _) => mount,
            Self::Menu(menu, _) => &menu.mount,
        }
    }

    pub(super) fn current_source(
        &self,
        view: &FileSearchView,
        owner: EntityId,
        window: &Window,
    ) -> Option<&SelectionReceipt> {
        let issued = self.retained_source(view, owner)?;
        if let Self::Menu(menu, focus) = self
            && (!focus.is_focused(window) || view.row_focus(&menu.row).as_ref() != Some(focus))
        {
            return None;
        }
        Some(issued)
    }

    pub(super) fn retained_source(
        &self,
        view: &FileSearchView,
        owner: EntityId,
    ) -> Option<&SelectionReceipt> {
        if !self.mount().is_current() || !self.mount().matches(&view.mount_receipt) {
            return None;
        }
        match self {
            Self::Toolbar(_, row) => {
                if view.popout || !view.eligible_single_file_receipt(row, owner) { return None; }
                exact_operations_source(row, view.selected_receipt(owner).as_ref())
            }
            Self::Menu(menu, _) => {
                if !view.row_menu_current(menu, owner) {
                    return None;
                }
                menu.operations_source()
            }
        }
    }
}

#[cfg(any(windows, test))]
fn exact_operations_source<'a>(
    issued: &'a SelectionReceipt,
    selected: Option<&SelectionReceipt>,
) -> Option<&'a SelectionReceipt> {
    // Path equality alone can equate different spellings of a Windows path.
    selected.is_some_and(|row| row == issued && row.path.as_os_str() == issued.path.as_os_str())
        .then_some(issued)
}

#[derive(Clone)]
pub(super) struct ConfiguredRequest {
    menu: RowMenuReceipt,
    action: ConfiguredAction,
}

#[derive(Clone)]
pub(super) struct ContainingDirectoryRequest {
    menu: RowMenuReceipt,
}

fn containing_directory_target(path: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
    multi_launcher::file_search::actions::containing_directory(path)
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("{} has no containing directory", path.display()))
}

impl ContainingDirectoryRequest {
    pub(super) fn row(&self) -> &SelectionReceipt {
        &self.menu.row
    }

    pub(super) fn is_current(&self, view: &FileSearchView, owner: EntityId) -> bool {
        view.row_menu_current(&self.menu, owner)
    }

    pub(super) fn run(&self, current: impl FnOnce() -> bool) -> anyhow::Result<()> {
        let parent = containing_directory_target(&self.menu.row.path)?;
        #[cfg(windows)]
        {
            let target = multi_launcher::file_search::actions::checked_explorer_target(&parent, true)?;
            multi_launcher::actions::exec::launch_association_if_current(target.as_os_str(), current)
        }
        #[cfg(not(windows))]
        {
            let _ = (parent, current);
            anyhow::bail!("Explorer requires Windows");
        }
    }

    pub(super) fn finish(self, view: &mut FileSearchView, result: anyhow::Result<()>) {
        view.row_menu.feedback = result.err().map(|error| {
            (self.menu, format!("Failed to open containing directory: {error:#}"))
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfiguredAction {
    Editor {
        line: Option<usize>,
        column: Option<usize>,
    },
    Terminal,
}

impl ConfiguredRequest {
    fn editor(menu: RowMenuReceipt, content: &[ContentRow]) -> Option<Self> {
        if menu.row.file_group && menu.row.content_key.is_none() { return None; }
        let (line, column) = match &menu.row.content_key {
            None => (None, None),
            Some(key) => {
                let row = content.get(menu.row.index)?;
                if &row.key != key || row.path.as_os_str() != menu.row.path.as_os_str() {
                    return None;
                }
                if menu.row.file_group {
                    (None, None)
                } else {
                    (Some(row.found.line_number), row.found.column.map(|value| value.saturating_add(1)))
                }
            }
        };
        Some(Self {
            menu,
            action: ConfiguredAction::Editor { line, column },
        })
    }

    fn terminal(menu: RowMenuReceipt) -> Self {
        Self {
            menu,
            action: ConfiguredAction::Terminal,
        }
    }

    pub(super) fn pending_message(&self) -> &'static str {
        match self.action {
            ConfiguredAction::Editor { .. } => "Opening in configured editor…",
            ConfiguredAction::Terminal => "Opening terminal…",
        }
    }

    pub(super) fn row(&self) -> &SelectionReceipt {
        &self.menu.row
    }

    pub(super) fn settings_match(&self, settings: &FileSearchSettings) -> bool {
        let captured = &self.menu.settings;
        match self.action {
            ConfiguredAction::Editor { .. } => {
                captured.preferred_editor_command == settings.preferred_editor_command
                    && captured.preferred_editor_args == settings.preferred_editor_args
            }
            ConfiguredAction::Terminal => {
                captured.preferred_terminal_command == settings.preferred_terminal_command
                    && captured.preferred_terminal_args == settings.preferred_terminal_args
            }
        }
    }

    pub(super) fn is_current(&self, view: &FileSearchView, owner: EntityId) -> bool {
        view.row_menu_current(&self.menu, owner) && self.settings_match(&view.settings)
    }

    fn invocation(
        &self,
    ) -> anyhow::Result<multi_launcher::file_search::actions::CommandInvocation> {
        use multi_launcher::file_search::actions::{
            InvocationTarget, containing_directory, editor_invocation, terminal_invocation,
        };
        let path = &self.menu.row.path;
        match self.action {
            ConfiguredAction::Editor { line, column } => editor_invocation(
                &self.menu.settings,
                InvocationTarget {
                    file: path,
                    line,
                    column,
                },
            ),
            ConfiguredAction::Terminal => {
                // A directory result also opens its parent, just like the stock menu.
                let dir = containing_directory(path).ok_or_else(|| {
                    anyhow::anyhow!("{} has no containing directory", path.display())
                })?;
                terminal_invocation(&self.menu.settings, &dir)
            }
        }
    }

    pub(super) fn run(&self, current: impl FnOnce() -> bool) -> anyhow::Result<()> {
        multi_launcher::file_search::actions::spawn_invocation_if_current(
            self.invocation()?,
            current,
        )
    }

    pub(super) fn finish(self, view: &mut FileSearchView, result: anyhow::Result<()>) {
        let action = match self.action {
            ConfiguredAction::Editor { .. } => "open in configured editor",
            ConfiguredAction::Terminal => "open terminal",
        };
        view.row_menu.feedback = result
            .err()
            .map(|error| (self.menu, format!("Failed to {action}: {error:#}")));
    }
}

struct RowMenu {
    receipt: RowMenuReceipt,
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    focus: FocusHandle,
    _dismiss: Subscription,
}

#[derive(Default)]
pub(super) struct RowMenuState {
    serial: u64,
    // The menu may address an unselected row. Keep that authority separate
    // from the toolbar selection while a chosen action completes.
    target: Option<RowMenuReceipt>,
    open: Option<RowMenu>,
    copy: Option<RowCopy>,
    feedback: Option<(RowMenuReceipt, String)>,
}

struct RowCopy {
    lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

impl RowMenuState {
    pub(super) fn current_target<'a>(&'a self, view: &FileSearchView, owner: EntityId) -> Option<&'a SelectionReceipt> {
        let target = self.target.as_ref()?;
        let live = view.menu_row_receipt(owner, target.row.index, target.row.file_group)?;
        target.is_current(self.serial, &view.mount_receipt, view.page_revision(), Some(&live))
            .then_some(&target.row)
    }

    pub(super) fn revoke_target(&mut self) {
        if self.target.take().is_some() {
            self.serial = self.serial.wrapping_add(1);
        }
    }

    fn revoke_target_if(&mut self, serial: u64) {
        if self.target.as_ref().is_some_and(|target| target.serial == serial) {
            self.revoke_target();
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            .as_ref()
            .is_some_and(|menu| menu.focus.contains_focused(window, cx))
    }

    pub(super) fn revoke_copy(&self) {
        if let Some(copy) = &self.copy {
            copy.lease.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyField {
    FullPath,
    Filename,
    MatchingLine,
}

impl CopyField {
    fn payload(self, path: &std::path::Path, matching_line: Option<&str>) -> Option<String> {
        match self {
            Self::FullPath => Some(path.display().to_string()),
            Self::Filename => multi_launcher::file_search::actions::copied_filename(path),
            Self::MatchingLine => matching_line.map(str::to_owned),
        }
    }
}

#[derive(Clone, Copy)]
enum Choice {
    AllMatches,
    Editor,
    Preview,
    Explorer,
    ContainingDirectory,
    FileUsers,
    FolderSize,
    #[cfg(windows)]
    FileOperations,
    Copy(CopyField),
    Hash,
    Terminal,
    Nested(SearchKind),
}

impl FileSearchView {
    pub(super) fn run_keyboard_row_shortcut(
        &mut self,
        shortcut: result_navigation::Shortcut,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use result_navigation::Shortcut;
        let choice = match shortcut {
            Shortcut::Editor => Choice::Editor,
            Shortcut::Reveal => Choice::Explorer,
            Shortcut::CopyPath => Choice::Copy(CopyField::FullPath),
            Shortcut::CopyLine => Choice::Copy(CopyField::MatchingLine),
            Shortcut::FocusSearch | Shortcut::FocusRoot => return false,
        };
        let Some(row) = self.selected_receipt(cx.entity_id()) else { return false; };
        if matches!(shortcut, Shortcut::Editor | Shortcut::Reveal) && !known_result_kind(row.kind) { return false; }
        if matches!(shortcut, Shortcut::CopyLine) && !row.addresses_content_match() { return false; }
        self.retire_explorer();
        self.row_menu.revoke_target();
        self.row_menu.serial = self.row_menu.serial.wrapping_add(1);
        let receipt = RowMenuReceipt {
            serial: self.row_menu.serial,
            mount: self.mount_receipt.clone(),
            projection: self.page_revision(),
            row,
            settings: Arc::new(self.settings.clone()),
        };
        if !self.row_menu_current(&receipt, cx.entity_id())
            || !focus.is_focused(window)
            || !self.form_gesture_current(&receipt.mount, window, cx)
        {
            return false;
        }
        self.run_row_menu_choice(choice, receipt, focus, window, cx);
        true
    }

    pub(super) fn row_menu_current(&self, receipt: &RowMenuReceipt, owner: EntityId) -> bool {
        receipt.is_current(
            self.row_menu.serial,
            &self.mount_receipt,
            self.page_revision(),
            self.menu_row_receipt(owner, receipt.row.index, receipt.row.file_group).as_ref(),
        )
            && self.receipt_is_current(&receipt.row, owner)
    }

    #[inline(never)]
    pub(super) fn render_row_menu_target(
        &self,
        button: impl IntoElement,
        position: usize,
        index: usize,
        table_width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_menu_target(button, position, index, table_width, false, cx)
    }

    pub(super) fn render_file_group_menu_target(
        &self, heading: impl IntoElement, position: usize, index: usize, cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_menu_target(heading, position, index, None, true, cx)
    }

    fn render_menu_target(
        &self, button: impl IntoElement, position: usize, index: usize, table_width: Option<f32>,
        file_group: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let projection = self.page_revision();
        let Some(rendered) = self.raw_menu_row_receipt(cx.entity_id(), index, file_group) else {
            return button.into_any_element();
        };
        let content = if file_group {
            let heading = div().child(button);
            let label = self.content_rows.get(index).map(|row| row.heading.clone()).unwrap_or_default();
            if let Some(focus) = self.content_group_focus.get(&index) {
                div().id(("file-search-content-group", index))
                    .role(gpui_kit::accesskit::Role::Group).aria_label(label)
                    .track_focus(focus).child(heading).into_any_element()
            } else { heading.into_any_element() }
        } else {
            self.jump_row(button, position, &rendered, cx)
        };
        let row = div()
            .flex_shrink_0()
            .when_some(table_width, |row, width| row.w(px(width)).min_w_full())
            .child(content);
        #[cfg(debug_assertions)]
        let row = if file_group {
            row.debug_selector(move || format!("file-search-content-heading-{index}"))
        } else if position == 0 && table_width.is_some() {
            row.debug_selector(|| "file-search-first-filename-row".into())
        } else { row };
        row
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if view.active != Some(rendered.search)
                        || view.page_revision() != projection
                        || !view.visible_rows().contains(&position)
                        || !view
                            .refinement
                            .rendered_index_matches(projection.1, position, index)
                        || !view.form_host_current(&mount, window, cx)
                        || window.has_active_prompt()
                        || view.row_menu.is_open()
                        || view.root.upgrade().is_none_or(|root| {
                            let contexts = window.context_stack();
                            root.read(cx).root_menu_or_dialog_open(&contexts)
                                || context_stack_has_primary(&contexts, "PopupMenu")
                        })
                    {
                        return;
                    }
                    // A right press does not give a GPUI button default focus.
                    // Acquire the exact mounted row before checking focus ownership,
                    // without changing selection on a rejected gesture.
                    let Some(row) = view.menu_row_receipt(cx.entity_id(), index, file_group) else {
                        return;
                    };
                    if !same_rendered_row(rendered.clone(), &row) || !view.raise_attached_row_menu(window, cx) {
                        return;
                    }
                    let Some(row_focus) = view.row_focus(&row) else {
                        return;
                    };
                    let previous_focus = window.focused(cx);
                    row_focus.focus(window, cx);
                    if !row_focus.is_focused(window) || !view.form_gesture_current(&mount, window, cx) {
                        return;
                    }
                    view.open_row_menu(row, row_focus, previous_focus, event.position, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    pub(super) fn row_focus(&self, row: &SelectionReceipt) -> Option<FocusHandle> {
        if row.file_group { return self.content_group_focus.get(&row.index).cloned(); }
        match &row.content_key {
            Some(key) => self.content_focus.get(key),
            None => self.filename_focus.get(&row.index),
        }
        .cloned()
    }

    fn open_row_menu(
        &mut self,
        row: SelectionReceipt,
        return_focus: FocusHandle,
        previous_focus: Option<FocusHandle>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.retire_explorer();
        self.row_menu.serial = self.row_menu.serial.wrapping_add(1);
        let receipt = RowMenuReceipt {
            serial: self.row_menu.serial,
            mount: self.mount_receipt.clone(),
            projection: self.page_revision(),
            row,
            settings: Arc::new(self.settings.clone()),
        };
        self.row_menu.target = Some(receipt.clone());
        let inspection_file = self.eligible_inspection_receipt(&receipt.row, cx.entity_id());
        let directory = receipt.row.kind == FileKind::Directory;
        let known_kind = known_result_kind(receipt.row.kind);
        let choices = [
            (
                "Show all matches in this file",
                Choice::AllMatches,
                receipt.row.addresses_content_match(),
            ),
            ("Open in configured editor", Choice::Editor, known_kind),
            ("Preview", Choice::Preview, known_kind),
            ("Open file or directory", Choice::Explorer, known_kind),
            ("Reveal in Explorer", Choice::Explorer, known_kind),
            (
                "Inspect file users…",
                Choice::FileUsers,
                cfg!(windows) && inspection_file,
            ),
            ("Open containing directory", Choice::ContainingDirectory, true),
            ("Analyze folder size…", Choice::FolderSize, directory),
            #[cfg(windows)]
            (
                "File Operations…",
                Choice::FileOperations,
                receipt.operations_source().is_some(),
            ),
            ("Copy full path", Choice::Copy(CopyField::FullPath), true),
            (
                "Copy filename",
                Choice::Copy(CopyField::Filename),
                CopyField::Filename
                    .payload(&receipt.row.path, None)
                    .is_some(),
            ),
            ("Calculate hash", Choice::Hash, inspection_file),
            (
                "Copy matching line",
                Choice::Copy(CopyField::MatchingLine),
                receipt.row.addresses_content_match(),
            ),
            (
                "Open terminal in containing directory",
                Choice::Terminal,
                true,
            ),
            (
                "Start filename search beneath this directory",
                Choice::Nested(SearchKind::Filename),
                true,
            ),
            (
                "Start content search beneath this directory",
                Choice::Nested(SearchKind::Content),
                true,
            ),
        ];
        let selected = Rc::new(RefCell::new(None));
        let clicked = selected.clone();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            choices.into_iter().filter(|(_, _, show)| *show).fold(
                menu,
                |menu, (label, choice, _)| {
                    let clicked = clicked.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, _, _| {
                        *clicked.borrow_mut() = Some(choice);
                    }))
                },
            )
        });
        let focus = menu.focus_handle(cx);
        let weak = cx.entity().downgrade();
        let serial = receipt.serial;
        let dismiss = window.subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if view
                    .row_menu
                    .open
                    .as_ref()
                    .is_none_or(|menu| menu.receipt.serial != serial)
                {
                    return;
                }
                let Some(menu) = view.row_menu.open.take() else {
                    return;
                };
                let choice = selected.borrow_mut().take();
                let return_focus = return_focus.clone();
                let previous_focus = previous_focus.clone();
                let restore_focus =
                    menu.focus.contains_focused(window, cx) || return_focus.is_focused(window);
                let weak = cx.entity().downgrade();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if !restore_focus
                            || !view.row_menu_current(&menu.receipt, cx.entity_id())
                            || !view.is_mounted_in(window.window_handle().window_id(), view.popout)
                            || !window.is_window_active()
                            || !window.focused(cx).is_none_or(|focus| {
                                focus == return_focus || menu.focus.contains(&focus, window)
                            })
                        {
                            view.row_menu.revoke_target_if(serial);
                            cx.notify();
                            return;
                        }
                        let Some(choice) = choice else {
                            previous_focus.as_ref().unwrap_or(&return_focus).focus(window, cx);
                            view.row_menu.revoke_target_if(serial);
                            cx.notify();
                            return;
                        };
                        return_focus.focus(window, cx);
                        let weak = cx.entity().downgrade();
                        window.defer(cx, move |window, cx| {
                            let _ = weak.update(cx, |view, cx| {
                                if return_focus.is_focused(window)
                                    && view.row_menu_current(&menu.receipt, cx.entity_id())
                                    && view.form_gesture_current(&menu.receipt.mount, window, cx)
                                {
                                    view.run_row_menu_choice(
                                        choice,
                                        menu.receipt,
                                        return_focus,
                                        window,
                                        cx,
                                    );
                                } else {
                                    view.row_menu.revoke_target_if(serial);
                                    cx.notify();
                                }
                            });
                        });
                    });
                });
                cx.notify();
            });
        });
        focus.focus(window, cx);
        self.row_menu.open = Some(RowMenu {
            receipt,
            position,
            menu,
            focus,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn render_row_menu(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.row_menu.open.as_ref()?;
        if self.rehosting
            || !self.row_menu_current(&menu.receipt, cx.entity_id())
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active()
        {
            self.row_menu.open = None;
            self.row_menu.revoke_target();
            return None;
        }
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.0))
                    .anchor(Anchor::TopLeft)
                    .child(menu.menu.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    pub(super) fn row_menu_feedback(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (receipt, message) = self.row_menu.feedback.as_ref()?;
        self.row_menu_current(receipt, cx.entity_id())
            .then(|| Label::new(message.clone()).into_any_element())
    }

    fn run_row_menu_choice(
        &mut self,
        choice: Choice,
        receipt: RowMenuReceipt,
        row_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            Choice::Nested(_) | Choice::AllMatches => {
                let term = self.term.read(cx);
                if term.has_active_composition() || self.filter.read(cx).has_active_composition() {
                    return;
                }
                let term = term.value().to_string();
                let source = if let Choice::Nested(kind) = choice {
                    let Some(source) = SearchSource::nested(&receipt.row, kind, term) else {
                        let message = format!(
                            "Cannot search beneath {} because it has no containing directory.",
                            receipt.row.path.display()
                        );
                        self.row_menu.feedback = Some((receipt, message));
                        cx.notify();
                        return;
                    };
                    source
                } else {
                    if self.kind != SearchKind::Content {
                        return;
                    }
                    if term.trim().is_empty() {
                        self.row_menu.feedback = Some((
                            receipt,
                            "Enter search text before searching this file.".into(),
                        ));
                        cx.notify();
                        return;
                    }
                    let Some(source) = SearchSource::all_matches(
                        &receipt.row,
                        &self.content_rows,
                        term,
                        self.form.scope,
                        self.directory_draft(cx),
                    ) else {
                        return;
                    };
                    source
                };
                if self.settle_request_filter_inputs(cx)
                    && (matches!(choice, Choice::AllMatches)
                        || self.metadata_allows_search(source.kind, cx))
                    && self.row_menu_current(&receipt, cx.entity_id())
                {
                    let Some(owner) = search_source::RowSearchOwner::capture(
                        self, &source, receipt, row_focus, window, cx,
                    ) else {
                        return;
                    };
                    self.start_source(source, Some(owner), cx);
                }
            }
            Choice::Terminal => self.open_result(
                ResultLaunch::Configured(ConfiguredRequest::terminal(receipt)),
                row_focus,
                window,
                cx,
            ),
            Choice::ContainingDirectory => self.open_result(
                ResultLaunch::ContainingDirectory(ContainingDirectoryRequest { menu: receipt }),
                row_focus,
                window,
                cx,
            ),
            Choice::Editor => {
                if let Some(request) = ConfiguredRequest::editor(receipt, &self.content_rows) {
                    self.open_result(ResultLaunch::Configured(request), row_focus, window, cx);
                }
            }
            Choice::Preview => self.open_preview(receipt.row, window, cx),
            Choice::Explorer => self.open_selected_in_explorer(receipt.row, window, cx),
            Choice::FileUsers | Choice::Hash
                if inspection_uses_row_focus(self.kind, self.selected_receipt(cx.entity_id()).as_ref(), &receipt.row) =>
            {
                // The filename toolbar is disabled for Content. Keep the menu's
                // exact match as the source and return focus for the child.
                let source = cx.entity().downgrade();
                let root = self.root.clone();
                window.defer(cx, move |window, app| {
                    let Some(view) = source.upgrade() else { return; };
                    let current = view.update(app, |view, cx| {
                        row_focus.is_focused(window)
                            && view.row_focus(&receipt.row).as_ref() == Some(&row_focus)
                            && view.row_menu_current(&receipt, cx.entity_id())
                            && view.eligible_inspection_receipt(&receipt.row, cx.entity_id())
                            && !window.has_active_prompt()
                            && view.form_gesture_current(&receipt.mount, window, cx)
                    });
                    if !current { return; }
                    let _ = root.update(app, |root, cx| {
                        if matches!(choice, Choice::Hash) {
                            root.open_hash_from_file_search(source, receipt.row, window, cx);
                        } else {
                            root.open_file_lock_from_file_search(source, receipt.row, window, cx);
                        }
                    });
                });
            }
            Choice::FileUsers => self.inspect_file_users(receipt.row, window, cx),
            Choice::FolderSize => self.analyze_selected(receipt.row, window, cx),
            #[cfg(windows)]
            Choice::FileOperations => {
                self.stage_file_operations(OperationsOrigin::Menu(receipt, row_focus), window, cx);
            }
            Choice::Hash => self.calculate_selected(receipt.row, window, cx),
            Choice::Copy(field) => self.copy_row_field(field, receipt, row_focus, window, cx),
        }
    }

    fn copy_row_field(
        &mut self,
        field: CopyField,
        receipt: RowMenuReceipt,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matching_line = receipt.row.content_key.as_ref().filter(|_| !receipt.row.file_group).and_then(|key| {
            self.content_rows
                .get(receipt.row.index)
                .filter(|row| &row.key == key)
                .map(|row| row.found.line.as_str())
        });
        let Some(payload) = field.payload(&receipt.row.path, matching_line) else {
            return;
        };
        let (Some(root), Some(native), Some(permit)) =
            (self.root.upgrade(), self.native, self.admission.admit())
        else {
            return;
        };
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
        let lease = Arc::new(AtomicBool::new(true));
        let admitted = root.update(cx, |root, cx| {
            if !root.external_owner_is_current(Some(&focus), window, cx)
                || root.clipboard_modify_startup.pending
                || root
                    .clipboard_modify_view
                    .as_ref()
                    .is_some_and(|view| view.read(cx).blocks_close())
                || !root
                    .external_launch
                    .begin_auxiliary_effect(lease.clone(), true)
            {
                return false;
            }
            if let Some(modify) = &root.clipboard_modify_view {
                modify.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !admitted {
            self.row_menu.feedback =
                Some((receipt, "Another clipboard action is still active.".into()));
            cx.notify();
            return;
        }
        let blur = lease.clone();
        let activation = lease.clone();
        self.row_menu.copy = Some(RowCopy {
            lease: lease.clone(),
            _blur: cx.on_blur(&focus, window, move |_, _, _| {
                blur.store(false, Ordering::Release)
            }),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    activation.store(false, Ordering::Release);
                }
            }),
        });
        let admission = self.admission.clone();
        let worker_lease = lease.clone();
        let mount = receipt.mount.clone();
        let task = cx.background_executor().spawn(async move {
            super::super::external_launch::copy_if_current(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                &payload,
                &|| {
                    worker_lease.load(Ordering::Acquire)
                        && mount.is_current()
                        && !admission.is_fenced()
                        && json_utility::native_host_current(
                            &visibility,
                            revision,
                            Some(native),
                            popout,
                        )
                        && current_foreground_identity() == Some(native.identity)
                },
            )
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                if root.launcher_search_error.as_deref()
                    == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT)
                {
                    root.launcher_search_error = None;
                }
                if let Some(view) = &root.clipboard_modify_view {
                    view.update(cx, |view, cx| view.launcher_effect_settled(cx));
                }
                if root.restart_status.as_deref() == Some(file_search_preview::WAIT) {
                    root.restart_status = None;
                }
                cx.notify();
            });
            let _ = weak.update(cx, |view, cx| {
                view.row_menu.copy = None;
                if lease.load(Ordering::Acquire) && view.row_menu_current(&receipt, cx.entity_id())
                {
                    view.row_menu.feedback = Some((
                        receipt,
                        result
                            .err()
                            .unwrap_or_else(|| "Copied to clipboard.".into()),
                    ));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConfiguredAction, ConfiguredRequest, ContainingDirectoryRequest, ContentRow, CopyField,
        RowMenuReceipt, containing_directory_target,
    };
    use crate::gpui_frontend::file_search::SelectionReceipt;
    use crate::gpui_frontend::utility_mount::MountOwner;
    use gpui_kit::EntityId;
    use multi_launcher::file_search::model::{
        ContentMatch, FileKind, FileSearchResultKey, PathIdentity, SearchId, SearchKind,
    };
    use std::path::Path;

    #[test]
    fn failed_handoff_revokes_only_its_own_menu_target() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let row = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5), search: SearchId(7), generation: 3,
            selection_revision: 4, index: 1, path: "fixtures/Beta.txt".into(),
            kind: FileKind::File, content_key: None,
        };
        let mut state = super::RowMenuState {
            serial: 8,
            target: Some(RowMenuReceipt {
                serial: 8, mount, projection: (3, 2, 0), row, settings: Default::default(),
            }),
            ..Default::default()
        };
        state.revoke_target_if(7);
        assert!(state.target.is_some());
        assert_eq!(state.serial, 8);
        state.revoke_target_if(8);
        assert!(state.target.is_none());
        assert_eq!(state.serial, 9);
    }

    #[test]
    fn context_menu_targets_an_unselected_row_without_replacing_selection() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let selected = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5), search: SearchId(7), generation: 3,
            selection_revision: 4, index: 0, path: "fixtures/Alpha.txt".into(),
            kind: FileKind::File, content_key: None,
        };
        let target = SelectionReceipt {
            index: 1, path: "fixtures/Beta.txt".into(), ..selected.clone()
        };
        let menu = RowMenuReceipt {
            serial: 8, mount: mount.clone(), projection: (3, 2, 0), row: target.clone(),
            settings: Default::default(),
        };
        assert!(menu.is_current(8, &mount, (3, 2, 0), Some(&target)));
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&selected)));
        let matches = super::super::receipt_matches_sources;
        assert!(matches(&selected, Some(&selected), Some(&target)));
        assert!(matches(&target, Some(&selected), Some(&target)));
        assert!(!matches(&target, Some(&selected), None));
        let stale = SelectionReceipt { selection_revision: 5, ..target.clone() };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&stale)));
        assert!(!matches(&stale, Some(&selected), Some(&target)));
        let row_focus = super::super::inspection_uses_row_focus;
        assert!(!row_focus(SearchKind::Filename, Some(&selected), &selected));
        assert!(row_focus(SearchKind::Filename, Some(&selected), &target));
        assert!(row_focus(SearchKind::Filename, Some(&target), &stale));
        assert!(row_focus(SearchKind::Content, Some(&target), &target));
        assert_eq!(ConfiguredRequest::editor(menu.clone(), &[]).unwrap().row().path, target.path);
        let containing = ContainingDirectoryRequest { menu };
        assert_eq!(containing.row().path, target.path);
        assert_eq!(CopyField::FullPath.payload(&target.path, None).as_deref(), Some("fixtures/Beta.txt"));
        assert_eq!(selected.path, Path::new("fixtures/Alpha.txt"));
    }

    #[::core::prelude::v1::test]
    fn unavailable_metadata_preserves_literal_copy_and_rejects_stale_or_file_only_actions() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let row = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5), search: SearchId(7), generation: 3,
            selection_revision: 4, index: 1, path: "fixtures/Café 雪.txt".into(),
            kind: FileKind::Other, content_key: None,
        };
        let menu = RowMenuReceipt {
            serial: 8, mount: mount.clone(), projection: (3, 2, 0), row: row.clone(),
            settings: Default::default(),
        };
        assert!(!super::known_result_kind(row.kind));
        assert!(super::known_result_kind(FileKind::File));
        assert!(super::known_result_kind(FileKind::Directory));
        assert_eq!(CopyField::FullPath.payload(&row.path, None), Some(row.path.display().to_string()));
        assert_eq!(CopyField::Filename.payload(&row.path, None).as_deref(), Some("Café 雪.txt"));
        assert!(CopyField::MatchingLine.payload(&row.path, None).is_none());
        assert!(menu.is_current(8, &mount, (3, 2, 0), Some(&row)));
        let reselected = SelectionReceipt { selection_revision: 5, ..row.clone() };
        let respelled = SelectionReceipt { path: "fixtures/./Café 雪.txt".into(), ..row.clone() };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&reselected)));
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&respelled)));
        owner.retire();
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&row)));
    }

    #[test]
    fn file_search_containing_directory_uses_literal_parent_and_exact_menu() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("Café & 雪");
        std::fs::create_dir(&parent).unwrap();
        let child = parent.join("子 folder");
        std::fs::create_dir(&child).unwrap();
        let file = parent.join("needle.txt");
        assert_eq!(containing_directory_target(&child).unwrap(), parent);
        assert_eq!(containing_directory_target(&file).unwrap(), parent);
        assert!(containing_directory_target(Path::new("file.txt")).is_err());

        let owner = MountOwner::default();
        let mount = owner.attach();
        let row = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5),
            search: SearchId(7),
            generation: 3,
            selection_revision: 4,
            index: 0,
            path: child,
            kind: FileKind::Directory,
            content_key: None,
        };
        let request = ContainingDirectoryRequest {
            menu: RowMenuReceipt {
                serial: 8,
                mount: mount.clone(),
                projection: (3, 2, 0),
                row: row.clone(),
                settings: Default::default(),
            },
        };
        assert_eq!(request.row().path, row.path);
        assert!(request.menu.is_current(8, &mount, (3, 2, 0), Some(&row)));
        assert!(!request.menu.is_current(9, &mount, (3, 2, 0), Some(&row)));
        assert!(!request.menu.is_current(8, &mount, (3, 3, 0), Some(&row)));
        let reselected = SelectionReceipt { selection_revision: 5, ..row.clone() };
        assert!(super::same_rendered_row(row.clone(), &reselected));
        assert!(!super::same_rendered_row(row.clone(), &SelectionReceipt { index: 1, ..reselected.clone() }));
        assert!(!super::same_rendered_row(row.clone(), &SelectionReceipt { path: file.clone(), ..reselected.clone() }));
        assert!(!super::same_rendered_row(row.clone(), &SelectionReceipt { search: SearchId(8), ..reselected.clone() }));
        assert!(!request.menu.is_current(8, &mount, (3, 2, 0), Some(&reselected)));
        let content = SelectionReceipt {
            path: file.clone(),
            kind: FileKind::File,
            content_key: Some(FileSearchResultKey::Content {
                path: PathIdentity::from_path(&file),
                line_number: 2,
                byte_start: 0,
                byte_end: 1,
                occurrence: 0,
            }),
            ..row.clone()
        };
        assert_eq!(containing_directory_target(&content.path).unwrap(), parent);
        assert!(!request.menu.is_current(8, &mount, (3, 2, 0), Some(&content)));
        #[cfg(windows)]
        {
            multi_launcher::file_search::actions::checked_explorer_target(&parent, true).unwrap();
            assert!(request.run(|| false).is_err());
        }
        let remount = owner.attach();
        assert!(!request.menu.is_current(8, &remount, (3, 2, 0), Some(&row)));
    }

    #[cfg(windows)]
    #[test]
    fn file_search_containing_directory_checks_parent_without_requiring_child() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("Café & 雪");
        std::fs::create_dir(&parent).unwrap();
        let missing_child = parent.join("removed.txt");
        let target = containing_directory_target(&missing_child).unwrap();
        assert_eq!(target, parent);
        assert!(multi_launcher::file_search::actions::checked_explorer_target(&target, true).is_ok());
        let invalid = parent.join("missing").join("child.txt");
        let target = containing_directory_target(&invalid).unwrap();
        assert!(multi_launcher::file_search::actions::checked_explorer_target(&target, true).is_err());
    }

    #[test]
    fn file_search_file_operations_stages_literal_directory_and_content_file_in_either_host() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let directory = Path::new("fixtures/Café & 雪");
        let mut menu = RowMenuReceipt {
            serial: 8,
            mount: mount.clone(),
            projection: (3, 2, 0),
            row: SelectionReceipt {
                file_group: false,
                owner: EntityId::from(5),
                search: SearchId(7),
                generation: 3,
                selection_revision: 4,
                index: 1,
                path: directory.into(),
                kind: FileKind::Directory,
                content_key: None,
            },
            settings: Default::default(),
        };
        assert_eq!(menu.operations_source().unwrap().path, directory);
        menu.row.kind = FileKind::Other;
        assert!(menu.operations_source().is_none());
        menu.row.kind = FileKind::File;
        let file = directory.join("exact.txt");
        menu.row.path = file.clone();
        assert_eq!(menu.operations_source().unwrap().path, file);
        let key = |occurrence| FileSearchResultKey::Content {
            path: PathIdentity::from_path(&file),
            line_number: 23,
            byte_start: 4,
            byte_end: 7,
            occurrence,
        };
        menu.row.content_key = Some(key(1));
        let source = menu.operations_source().unwrap();
        assert_eq!(source.path, file);
        assert_eq!(super::exact_operations_source(source, Some(source)).unwrap().path.as_os_str(), file.as_os_str());
        let respelled = SelectionReceipt {
            path: directory.join(".").join("exact.txt"),
            ..source.clone()
        };
        assert!(super::exact_operations_source(source, Some(&respelled)).is_none());
        assert!(menu.is_current(8, &mount, (3, 2, 0), Some(source)));
        let other_match = SelectionReceipt {
            content_key: Some(key(0)),
            ..source.clone()
        };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&other_match)));
        assert!(super::exact_operations_source(source, Some(&other_match)).is_none());
        assert!(!menu.is_current(8, &mount, (3, 3, 0), Some(source)));
        let remount = owner.attach();
        assert!(!menu.is_current(8, &remount, (3, 2, 0), Some(source)));
    }

    #[test]
    fn file_search_file_operations_context_action_requires_latest_exact_row_projection_and_mount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let row = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5),
            search: SearchId(7),
            generation: 3,
            selection_revision: 4,
            index: 1,
            path: "fixtures/Beta.txt".into(),
            kind: FileKind::File,
            content_key: None,
        };
        let menu = RowMenuReceipt {
            serial: 8,
            mount: mount.clone(),
            projection: (3, 2, 0),
            row: row.clone(),
            settings: Default::default(),
        };
        assert!(menu.is_current(8, &mount, (3, 2, 0), Some(&row)));
        assert!(!menu.is_current(9, &mount, (3, 2, 0), Some(&row)));
        assert!(!menu.is_current(8, &mount, (3, 2, 1), Some(&row)));
        assert!(!menu.is_current(8, &mount, (3, 3, 0), Some(&row)));
        assert!(!menu.is_current(8, &mount, (3, 2, 0), None));
        let reselected = SelectionReceipt {
            selection_revision: 6,
            ..row.clone()
        };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&reselected)));
        let adjacent = SelectionReceipt {
            index: 0,
            path: "fixtures/Alpha.txt".into(),
            ..row.clone()
        };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&adjacent)));
        let substituted_path = SelectionReceipt {
            path: "fixtures/Other.txt".into(),
            ..row.clone()
        };
        assert!(!menu.is_current(8, &mount, (3, 2, 0), Some(&substituted_path)));
        let remount = owner.attach();
        assert!(!menu.is_current(8, &remount, (3, 2, 0), Some(&row)));
    }

    #[test]
    fn file_search_editor_uses_exact_content_occurrence_and_current_configuration() {
        let owner = MountOwner::default();
        let path = Path::new("fixtures/Café & 雪.txt");
        let mut rows = [0, 1].map(|occurrence| ContentRow {
            path: path.into(),
            key: FileSearchResultKey::Content {
                path: PathIdentity::from_path(path),
                line_number: 23,
                byte_start: 4,
                byte_end: 7,
                occurrence,
            },
            found: ContentMatch::new(23, "    hit".into(), 4, 7),
            heading: String::new(),
            group_start: 0,
        });
        let mut menu = RowMenuReceipt {
            serial: 8,
            mount: owner.attach(),
            projection: (3, 2, 0),
            row: SelectionReceipt {
                file_group: false,
                owner: EntityId::from(5),
                search: SearchId(7),
                generation: 3,
                selection_revision: 4,
                index: 1,
                path: path.into(),
                kind: FileKind::File,
                content_key: Some(rows[1].key.clone()),
            },
            settings: Default::default(),
        };
        let request = ConfiguredRequest::editor(menu.clone(), &rows).unwrap();
        assert_eq!(request.row().path, path);
        assert_eq!(
            request.action,
            ConfiguredAction::Editor {
                line: Some(23),
                column: Some(5)
            }
        );
        let mut group = menu.clone();
        group.row.file_group = true;
        assert!(!group.row.addresses_content_match());
        assert_eq!(ConfiguredRequest::editor(group.clone(), &rows).unwrap().action,
            ConfiguredAction::Editor { line: None, column: None });
        assert!(ConfiguredRequest::editor(group, &rows[..1]).is_none());
        assert!(request.settings_match(&menu.settings));
        let mut changed = (*menu.settings).clone();
        changed.preferred_editor_args.push("--different".into());
        assert!(!request.settings_match(&changed));
        changed = (*menu.settings).clone();
        changed.preferred_editor_command.push_str("-changed");
        assert!(!request.settings_match(&changed));

        assert!(ConfiguredRequest::editor(menu.clone(), &rows[..1]).is_none());
        rows[1].found.column = Some(usize::MAX);
        let saturated = ConfiguredRequest::editor(menu.clone(), &rows).unwrap();
        assert_eq!(
            saturated.action,
            ConfiguredAction::Editor {
                line: Some(23),
                column: Some(usize::MAX)
            }
        );
        rows[1].found.column = None;
        let absent = ConfiguredRequest::editor(menu.clone(), &rows).unwrap();
        assert_eq!(
            absent.action,
            ConfiguredAction::Editor {
                line: Some(23),
                column: None
            }
        );
        rows.swap(0, 1);
        assert!(ConfiguredRequest::editor(menu.clone(), &rows).is_none());
        rows.swap(0, 1);
        rows[1].path = "fixtures/other.txt".into();
        assert!(ConfiguredRequest::editor(menu.clone(), &rows).is_none());

        menu.row.content_key = None;
        for kind in [FileKind::File, FileKind::Directory] {
            menu.row.kind = kind;
            let filename = ConfiguredRequest::editor(menu.clone(), &[]).unwrap();
            assert_eq!(filename.row().path, path);
            assert_eq!(
                filename.action,
                ConfiguredAction::Editor {
                    line: None,
                    column: None
                }
            );
        }
    }

    #[test]
    fn file_search_terminal_uses_parent_for_files_and_directories_and_exact_settings() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("Café & 雪");
        std::fs::create_dir(&dir).unwrap();
        let mut settings = super::FileSearchSettings::default();
        settings.preferred_terminal_command =
            std::env::current_exe().unwrap().display().to_string();
        settings.preferred_terminal_args =
            vec!["--cwd '{file}' '{parent}' '{line}:{column}'".into()];
        let owner = MountOwner::default();
        let mut menu = RowMenuReceipt {
            serial: 1,
            mount: owner.attach(),
            projection: (1, 0, 0),
            row: SelectionReceipt {
                file_group: false,
                owner: EntityId::from(5),
                search: SearchId(7),
                generation: 1,
                selection_revision: 1,
                index: 0,
                path: dir.join("file.txt"),
                kind: FileKind::File,
                content_key: None,
            },
            settings: settings.clone().into(),
        };
        for kind in [FileKind::File, FileKind::Directory] {
            menu.row.kind = kind;
            if kind == FileKind::Directory {
                menu.row.path = dir.join("child");
                std::fs::create_dir(&menu.row.path).unwrap();
            } else {
                std::fs::write(&menu.row.path, "fixture").unwrap();
            }
            let request = ConfiguredRequest::terminal(menu.clone());
            let invocation = request.invocation().unwrap();
            assert_eq!(invocation.working_dir.as_deref(), Some(dir.as_path()));
            assert_eq!(
                invocation.args,
                [
                    "--cwd".to_owned(),
                    dir.display().to_string(),
                    temp.path().display().to_string(),
                    ":".to_owned(),
                ]
            );
            assert!(request.settings_match(&settings));
            let mut changed = settings.clone();
            changed.preferred_terminal_command.push_str("-changed");
            assert!(!request.settings_match(&changed));
            changed = settings.clone();
            changed.preferred_terminal_args.clear();
            assert!(!request.settings_match(&changed));
            changed = settings.clone();
            changed.preferred_editor_args.push("--editor".into());
            assert!(request.settings_match(&changed));
        }
        menu.row.path = dir.join("absent").join("child");
        assert!(
            ConfiguredRequest::terminal(menu.clone())
                .invocation()
                .is_err()
        );
        menu.row.path = Path::new("/").into();
        assert!(
            ConfiguredRequest::terminal(menu)
                .invocation()
                .unwrap_err()
                .to_string()
                .contains("no containing directory")
        );
    }

    #[test]
    fn file_search_row_menu_copy_uses_original_path_filename_and_full_line() {
        let path = Path::new("fixtures/Béta space.txt");
        let line = format!("  {} Ω\t  ", "needle".repeat(100));
        assert_eq!(
            CopyField::FullPath.payload(path, None).unwrap(),
            path.display().to_string()
        );
        assert_eq!(
            CopyField::Filename.payload(path, None).as_deref(),
            Some("Béta space.txt")
        );
        assert_eq!(
            CopyField::MatchingLine
                .payload(path, Some(&line))
                .as_deref(),
            Some(line.as_str())
        );
        assert_eq!(CopyField::MatchingLine.payload(path, None), None);
    }
}
