//! Attached Explorer Tabs saved-list editor. Only explicit Save publishes a document.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use multi_launcher::{
    commands::ExplorerTabsCommand,
    explorer_tabs::{FolderListId, FolderListStore, FolderPath, SavedFolderList},
    platform::app_data::AppDataRoot,
    plugin::Plugin,
    plugins::ExplorerTabsManager,
};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ExplorerTabs;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 640.,
    height: 520.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::ExplorerTabs(ExplorerTabsCommand::Open))
    ) && search_providers::search_routed(
        [&ExplorerTabsManager as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == ExplorerTabsManager.name() && current == *action)
}

#[derive(Debug, PartialEq, Eq)]
struct Draft {
    name: String,
    folders: Vec<String>,
}

impl Draft {
    fn dirty(&self, baseline: Option<&SavedFolderList>) -> bool {
        match baseline {
            Some(saved) => {
                self.name != saved.name()
                    || self
                        .folders
                        .iter()
                        .map(String::as_str)
                        .ne(saved.folders().iter().map(FolderPath::as_str))
            }
            None => !self.name.is_empty() || !self.folders.is_empty(),
        }
    }

    fn save(
        &self,
        baseline: Option<&SavedFolderList>,
        store: &mut FolderListStore,
    ) -> Result<FolderListId, String> {
        let folders = self
            .folders
            .iter()
            .map(|path| {
                FolderPath::parse(path).map_err(|error| format!("Invalid folder path: {error:?}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(saved) = baseline {
            if store.lists().iter().find(|list| list.id() == saved.id()) != Some(saved) {
                return Err("Saved list changed; reload before saving".into());
            }
            store
                .update(saved.id(), self.name.clone(), folders)
                .map_err(|e| e.to_string())?;
            Ok(saved.id())
        } else {
            store
                .create(self.name.clone(), folders)
                .map_err(|e| e.to_string())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replacement {
    New,
    Select(FolderListId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Receipt {
    mount: MountIdentity,
    revision: u64,
}

#[derive(Clone, Copy)]
enum Intent {
    Replace(Replacement),
    Save,
    Discard,
    Cancel,
    Add,
    Remove(usize),
    Move(usize, usize),
    Reload,
}

#[derive(Default)]
struct Decision(Option<Replacement>);

#[derive(Debug, PartialEq, Eq)]
enum EscapeAction {
    Consume,
    CancelDecision,
    Close,
}

impl Decision {
    fn escape(&self, latched: &mut bool, held: bool, saving: bool) -> EscapeAction {
        if held || *latched {
            return EscapeAction::Consume;
        }
        *latched = true;
        if saving {
            EscapeAction::Consume
        } else if self.0.is_some() {
            EscapeAction::CancelDecision
        } else {
            EscapeAction::Close
        }
    }

    fn request(&mut self, next: Replacement, dirty: bool) -> Option<Replacement> {
        if dirty {
            self.0 = Some(next);
            None
        } else {
            Some(next)
        }
    }

    fn cancel(&mut self) {
        self.0 = None;
    }
}

impl Receipt {
    fn accepts(self, active: bool, current: Self) -> bool {
        active && self == current
    }
}

struct Editor {
    baseline: Option<SavedFolderList>,
    name: Entity<InputState>,
    folders: Vec<Entity<InputState>>,
    decision: Decision,
}

impl Editor {
    fn field(
        value: &str,
        limit: usize,
        window: &mut Window,
        cx: &mut Context<ExplorerTabsView>,
    ) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value.to_owned())
                .validate(move |value, _| value.chars().count() <= limit)
        })
    }

    fn new(
        saved: Option<&SavedFolderList>,
        window: &mut Window,
        cx: &mut Context<ExplorerTabsView>,
    ) -> Self {
        Self {
            baseline: saved.cloned(),
            name: Self::field(saved.map_or("", SavedFolderList::name), 128, window, cx),
            folders: saved
                .into_iter()
                .flat_map(SavedFolderList::folders)
                .map(|path| Self::field(path.as_str(), 32767, window, cx))
                .collect(),
            decision: Decision::default(),
        }
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            name: self.name.read(cx).value().to_string(),
            folders: self
                .folders
                .iter()
                .map(|field| field.read(cx).value().to_string())
                .collect(),
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.draft(cx).dirty(self.baseline.as_ref())
    }
}

pub(super) struct ExplorerTabsView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    profile: AppDataRoot,
    store: Option<FolderListStore>,
    editor: Editor,
    notice: Option<String>,
    revision: u64,
    loading: bool,
    saving: bool,
}

impl ExplorerTabsView {
    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        profile: AppDataRoot,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            open: true,
            mount,
            root,
            admission,
            profile,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            store: None,
            editor: Editor::new(None, window, cx),
            notice: None,
            revision: 0,
            loading: false,
            saving: false,
        };
        view.load(window, cx);
        view
    }

    pub(super) fn restart_blocker(&self, cx: &App) -> Option<&'static str> {
        if self.saving {
            Some("Explorer Tabs is saving a folder list.")
        } else if self.editor.dirty(cx) || self.editor.decision.0.is_some() {
            Some("Explorer Tabs has an unsaved list draft.")
        } else {
            None
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn receipt(&self) -> Receipt {
        Receipt {
            mount: self.mount,
            revision: self.revision,
        }
    }

    fn current(&self, receipt: Receipt, window: &Window, cx: &Context<Self>) -> bool {
        receipt.accepts(self.open, self.receipt())
            && !self.admission.is_fenced()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                    && root.floating_workspace.is_mounted(KEY, receipt.mount)
                    && root
                        .explorer_tabs_view
                        .as_ref()
                        .is_some_and(|owner| owner.entity_id() == cx.entity_id())
            })
    }

    // Focus and foreground authority are required to initiate a write. An admitted
    // save must still return its checked document if focus moves to another pane.
    fn can_start_save(&self, window: &mut Window, cx: &Context<Self>) -> bool {
        if !window.is_window_active() || window.has_active_prompt() || !self.owns_focus(window, cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        root.floating_workspace.focused_window() == Some(KEY)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && root.floating_workspace_host_is_current()
            && checked_active_dialog_owner(window)
                .is_ok_and(|native| native.is_some() && native == root.native_window)
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.loading = true;
        let profile = self.profile.clone();
        let receipt = self.receipt();
        let task = cx
            .background_executor()
            .spawn(async move { FolderListStore::open(&profile) });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.loading || !view.current(receipt, window, cx) {
                    return;
                }
                view.loading = false;
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(store) => {
                        view.store = Some(store);
                        view.notice = None;
                        view.editor = Editor::new(None, window, cx);
                    }
                    Err(error) => view.notice = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn replace(&mut self, next: Replacement, window: &mut Window, cx: &mut Context<Self>) {
        let saved = match next {
            Replacement::New => None,
            Replacement::Select(id) => {
                let Some(saved) = self
                    .store
                    .as_ref()
                    .and_then(|s| s.lists().iter().find(|l| l.id() == id))
                else {
                    self.notice = Some("Saved list changed; reload before selecting".into());
                    return;
                };
                Some(saved)
            }
        };
        self.editor = Editor::new(saved, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(mut store) = self.store.take() else {
            self.notice = Some("Folder list storage is unavailable".into());
            return;
        };
        let draft = self.editor.draft(cx);
        let baseline = self.editor.baseline.clone();
        let receipt = self.receipt();
        self.saving = true;
        // Move the originally opened document, including its disk digest, to the worker.
        // A reopen here would silently authorize overwriting an external edit.
        let task = cx.background_executor().spawn(async move {
            let result = draft.save(baseline.as_ref(), &mut store);
            (store, result, draft)
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let (store, result, issued) = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.saving || !view.current(receipt, window, cx) {
                    return;
                }
                view.saving = false;
                view.store = Some(store);
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(id) => {
                        view.notice = Some("Saved folder list".into());
                        if issued == view.editor.draft(cx) {
                            let next = view
                                .editor
                                .decision
                                .0
                                .take()
                                .unwrap_or(Replacement::Select(id));
                            view.replace(next, window, cx);
                        } else {
                            // A late input event must never be replaced by the saved snapshot.
                            view.editor.baseline = view
                                .store
                                .as_ref()
                                .and_then(|s| s.lists().iter().find(|l| l.id() == id))
                                .cloned();
                            view.editor.decision.cancel();
                        }
                    }
                    Err(error) => view.notice = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn act(
        &mut self,
        receipt: Receipt,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(receipt, window, cx)
            || self.saving
            || self.loading
            || window.has_active_dialog(cx)
            || (matches!(intent, Intent::Save) && !self.can_start_save(window, cx))
        {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        let editor = &mut self.editor;
        match intent {
            Intent::Save => {
                self.focus.focus(window, cx);
                self.save(window, cx);
            }
            Intent::Cancel => {
                editor.decision.cancel();
                self.focus.focus(window, cx);
            }
            Intent::Discard => {
                if let Some(next) = editor.decision.0.take() {
                    self.replace(next, window, cx);
                    self.focus.focus(window, cx);
                }
            }
            _ if editor.decision.0.is_some() => {}
            Intent::Replace(next) => {
                if !matches!(next, Replacement::Select(id) if editor.baseline.as_ref().is_some_and(|l| l.id() == id))
                {
                    self.focus.focus(window, cx);
                    let dirty = editor.dirty(cx);
                    if let Some(next) = editor.decision.request(next, dirty) {
                        self.replace(next, window, cx);
                    }
                }
            }
            Intent::Add if editor.folders.len() < 32 => {
                editor.folders.push(Editor::field("", 32767, window, cx));
            }
            Intent::Remove(index) if index < editor.folders.len() => {
                editor.folders.remove(index);
            }
            Intent::Move(from, to) if from < editor.folders.len() && to < editor.folders.len() => {
                editor.folders.swap(from, to);
            }
            Intent::Reload => {
                if editor.dirty(cx) {
                    self.notice = Some("Save or discard your draft before reloading".into());
                } else {
                    self.focus.focus(window, cx);
                    self.load(window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        intent: Intent,
        cx: &mut Context<Self>,
    ) -> Button {
        let receipt = self.receipt();
        Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(receipt, intent, window, cx);
            }))
    }
}

impl Render for ExplorerTabsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .id("explorer-tabs-editor")
            .role(Role::Group)
            .aria_label("Explorer Tabs")
            .key_context("ExplorerTabsPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .overflow_y_scroll();
        if self.loading || self.saving {
            return body.child(Label::new(if self.loading {
                "Loading folder lists…"
            } else {
                "Saving folder list…"
            }));
        }
        let body = body.when_some(self.notice.clone(), |body, message| {
            body.child(Label::new(message))
        });
        if self.editor.decision.0.is_some() {
            return body
                .child(Label::new("Save changes before switching or deleting?"))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(self.button("decision-save", "Save", Intent::Save, cx))
                        .child(self.button("decision-discard", "Discard", Intent::Discard, cx))
                        .child(self.button("decision-cancel", "Cancel", Intent::Cancel, cx)),
                );
        }
        let mut lists = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap_1()
            .child(self.button("new-list", "New", Intent::Replace(Replacement::New), cx));
        if let Some(store) = &self.store {
            for list in store.lists() {
                let id = list.id();
                lists = lists.child(
                    self.button(
                        ("explorer-tabs-list", id.get() as usize),
                        list.name().to_owned(),
                        Intent::Replace(Replacement::Select(id)),
                        cx,
                    )
                    .ghost()
                    .selected(
                        self.editor
                            .baseline
                            .as_ref()
                            .is_some_and(|saved| saved.id() == id),
                    ),
                );
            }
        }
        let mut body = body.child(lists).child(Label::new("List name")).child(
            div()
                .max_w(px(280.))
                .flex_shrink_0()
                .child(Input::new(&self.editor.name).aria_label("List name")),
        );
        for (index, field) in self.editor.folders.iter().enumerate() {
            body =
                body.child(
                    div()
                        .id(gpui::ElementId::View(field.entity_id()))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .child(
                            div().flex_1().min_w(px(0.)).max_w(px(280.)).child(
                                Input::new(field).aria_label(format!("Folder {}", index + 1)),
                            ),
                        )
                        .child(
                            self.button("remove-folder", "Remove", Intent::Remove(index), cx)
                                .accessibility_label(format!("Remove folder {}", index + 1)),
                        )
                        .child(
                            self.button(
                                "folder-up",
                                "↑",
                                Intent::Move(index, index.saturating_sub(1)),
                                cx,
                            )
                            .accessibility_label(format!("Move folder {} up", index + 1))
                            .disabled(index == 0),
                        )
                        .child(
                            self.button("folder-down", "↓", Intent::Move(index, index + 1), cx)
                                .accessibility_label(format!("Move folder {} down", index + 1))
                                .disabled(index + 1 == self.editor.folders.len()),
                        ),
                );
        }
        body.child(
            div().flex().flex_shrink_0().child(
                self.button("add-folder", "Add folder", Intent::Add, cx)
                    .disabled(self.editor.folders.len() >= 32),
            ),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .gap_1()
                .child(self.button("save-list", "Save list", Intent::Save, cx))
                .child(self.button("reload-storage", "Reload storage", Intent::Reload, cx)),
        )
    }
}

impl RootWindow {
    #[inline(never)]
    pub(super) fn open_explorer_tabs_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        let mount = if let Some(view) = &self.explorer_tabs_view {
            view.update(cx, |view, cx| {
                if !view.open {
                    let next = view.mount.generation.wrapping_add(1).max(1);
                    view.mount = MountIdentity {
                        generation: next,
                        session_epoch: next,
                    };
                    view.open = true;
                    if view.store.is_none() && !view.editor.dirty(cx) {
                        view.load(window, cx);
                    }
                    cx.notify();
                }
                view.mount
            })
        } else {
            let mount = MountIdentity {
                generation: 1,
                session_epoch: 1,
            };
            let root = cx.weak_entity();
            let profile = self.app_data_root.clone();
            let admission = self.restart_admission.clone();
            self.explorer_tabs_view = Some(
                cx.new(|cx| ExplorerTabsView::new(root, admission, profile, mount, window, cx)),
            );
            mount
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
    }

    fn close_explorer_tabs_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if let Some(view) = &self.explorer_tabs_view {
            if view.read(cx).saving {
                return;
            }
            view.update(cx, |view, cx| {
                view.open = false;
                view.loading = false;
                cx.notify();
            });
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_explorer_tabs_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(owner) = self.explorer_tabs_view.clone() else {
            return false;
        };
        if window.has_active_prompt() || window.has_active_dialog(cx) {
            return false;
        }
        let view = owner.read(cx);
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        // GPUI still dispatches key-down capture after a stopped native interceptor.
        // Both routes must consume the same press before changing the decision.
        window.prevent_default();
        match view
            .editor
            .decision
            .escape(&mut self.pane_escape_latched, held, view.saving)
        {
            EscapeAction::CancelDecision => {
                owner.update(cx, |view, cx| {
                    view.editor.decision.cancel();
                    view.revision = view.revision.wrapping_add(1);
                    view.focus.focus(window, cx);
                    cx.notify();
                });
            }
            EscapeAction::Close => self.close_explorer_tabs_view(mount, window, cx),
            EscapeAction::Consume => {}
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.explorer_tabs_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    let mount = view.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.explorer_tabs_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("explorer-tabs-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Explorer Tabs").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("explorer-tabs-close")
                .label("×")
                .accessibility_label("Close Explorer Tabs")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_explorer_tabs_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("explorer-tabs-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Explorer Tabs")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ExplorerTabsPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "explorer-tabs-floating-frame".into(),
            "Explorer Tabs",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Decision, Draft, EscapeAction, MountIdentity, Receipt, Replacement, provider_is_current,
        search_providers,
    };
    use multi_launcher::{explorer_tabs::FolderListStore, platform::app_data::AppDataRoot};
    use std::collections::{HashMap, HashSet};

    #[test]
    fn explorer_tabs_one_escape_cancels_without_closing_on_capture() {
        let mut decision = Decision(Some(Replacement::New));
        let mut latched = false;
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::CancelDecision
        );
        decision.cancel();
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::Consume
        );
        assert_eq!(
            decision.escape(&mut latched, true, false),
            EscapeAction::Consume
        );
        latched = false;
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::Close
        );
    }

    #[test]
    fn explorer_tabs_admits_only_the_exact_enabled_manager() {
        let enabled = HashSet::from(["explorer_tabs".to_owned()]);
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let query = " ExPLorerTabs ";
        let rows =
            search_providers::search_routed(installed.plugins(), query, Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(query, &action, Some(&enabled), None));
        assert!(!provider_is_current(
            "explorertabs extra",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            query,
            &action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("explorer_tabs".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            query,
            &action,
            Some(&enabled),
            Some(&caps)
        ));
        action.action = "explorertabs:run:1".into();
        assert!(!provider_is_current(query, &action, Some(&enabled), None));
    }

    #[test]
    fn explorer_tabs_preserves_ordered_duplicates_and_rejects_a_stale_save() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut store = FolderListStore::open(&root).unwrap();
        assert!(!store.path().exists());
        let mut draft = Draft {
            name: "Example".into(),
            folders: vec![r"C:\A".into(), r"C:\B".into(), r"C:\A".into()],
        };
        let id = draft.save(None, &mut store).unwrap();
        let baseline = store.lists()[0].clone();
        let mut stale = FolderListStore::open(&root).unwrap();
        draft.folders.swap(0, 1);
        draft.name = "Renamed".into();
        assert_eq!(draft.save(Some(&baseline), &mut store).unwrap(), id);
        let bytes = std::fs::read(store.path()).unwrap();
        assert!(draft.save(Some(&baseline), &mut stale).is_err());
        let reopened = FolderListStore::open(&root).unwrap();
        let saved = &reopened.lists()[0];
        assert_eq!(saved.id(), id);
        assert!(!draft.dirty(Some(saved)));
        assert_eq!(
            saved
                .folders()
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>(),
            [r"C:\B", r"C:\A", r"C:\A"]
        );
        draft.folders.push("relative".into());
        assert!(draft.save(Some(saved), &mut store).is_err());
        assert_eq!(std::fs::read(store.path()).unwrap(), bytes);
    }

    #[test]
    fn explorer_tabs_dirty_cancel_preserves_draft_and_retires_old_receipts() {
        let draft = Draft {
            name: "scratch".into(),
            folders: vec![r"C:\A".into()],
        };
        let mut decision = Decision::default();
        assert_eq!(decision.request(Replacement::New, draft.dirty(None)), None);
        assert_eq!(decision.0, Some(Replacement::New));
        decision.cancel();
        assert_eq!(decision.0, None);
        assert!(draft.dirty(None));
        let receipt = Receipt {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 1,
            },
            revision: 7,
        };
        assert!(receipt.accepts(true, receipt));
        assert!(!receipt.accepts(false, receipt));
        assert!(!receipt.accepts(
            true,
            Receipt {
                revision: 8,
                ..receipt
            }
        ));
        assert!(!receipt.accepts(
            true,
            Receipt {
                mount: MountIdentity {
                    generation: 2,
                    session_epoch: 2
                },
                ..receipt
            }
        ));
    }
}
