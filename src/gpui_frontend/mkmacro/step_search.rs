use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use utility_host::{MacroChildKind, MacroGeometry};

mod floating;
mod replacement;

const WIDTH: f32 = 820.;
const HEIGHT: f32 = 540.;
const TITLE_HEIGHT: f32 = 43.;
const COMPACT_REPLACE_HEIGHT: f32 = 390.;
const KEY: FloatingWindowKey = FloatingWindowKey::MkMacroStepSearch;
const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: WIDTH, height: HEIGHT };
const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 320., height: 220. };
const MAX_SIZE: PreferredWindowSize = PreferredWindowSize { width: 2400., height: 1600. };

#[derive(Default)]
pub(super) struct Find {
    pane: Option<Entity<Pane>>,
    retained_query: String,
    retained_replacement: String,
    menu_epoch: Rc<std::cell::Cell<u64>>,
    menu_trigger: Rc<RefCell<Option<FindMenuTrigger>>>,
    host_error: Option<String>,
    source: RefCell<Option<Matches>>,
    pub(super) reveal: Option<Arc<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Find,
    Jump,
    Replace,
}

#[derive(Clone)]
struct Matches {
    mode: Mode,
    rows: outline::Rows,
    query: String,
    indices: Arc<[usize]>,
}

impl Matches {
    fn next(&self, primary: Option<u64>, forward: bool) -> Option<usize> {
        let primary =
            primary.and_then(|id| self.rows.rows.iter().position(|row| row.step_id == id));
        next_match(&self.indices, primary, forward)
    }

    fn from_keyboard(&self, primary: Option<u64>, forward: bool) -> Option<usize> {
        if self.mode == Mode::Jump {
            self.indices.iter().copied()
                .find(|&index| Some(self.rows.rows[index].step_id) == primary)
                .or_else(|| self.indices.first().copied())
        } else {
            self.next(primary, forward)
        }
    }
}

fn next_match(indices: &[usize], primary: Option<usize>, forward: bool) -> Option<usize> {
    if forward {
        primary
            .and_then(|primary| indices.iter().find(|&&index| index > primary))
            .or_else(|| indices.first())
            .copied()
    } else {
        primary
            .and_then(|primary| indices.iter().rev().find(|&&index| index < primary))
            .or_else(|| indices.last())
            .copied()
    }
}

impl Find {
    pub(super) fn rebind_geometry_parent(
        &self, previous: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt,
        cx: &mut Context<Manager>,
    ) {
        let Some(pane) = self.pane.as_ref() else { return; };
        let manager = cx.entity_id();
        pane.update(cx, |pane, _| {
            if pane.native && pane.manager.upgrade().is_some_and(|owner| owner.entity_id() == manager)
                && let Some(geometry) = &mut pane.geometry
            {
                geometry.rebind_manager_parent(previous, current, &pane.window_mount);
            }
        });
    }

    fn matches(
        &self,
        draft: &diagnostics::Draft,
        selected: Option<u64>,
        query: &str,
        mode: Mode,
    ) -> Matches {
        let mut cached = self.source.borrow_mut();
        if let Some(existing) = cached.as_ref()
            && existing.rows.current(selected, draft.revision())
            && existing.query == query
            && existing.mode == mode
        {
            return existing.clone();
        }
        let rows = cached
            .as_ref()
            .filter(|existing| existing.rows.current(selected, draft.revision()))
            .map(|existing| existing.rows.clone())
            .unwrap_or_else(|| outline::Rows::build(draft, selected, draft.revision().clone()));
        let needle = query.trim().to_lowercase();
        let indices = if needle.is_empty() {
            match mode {
                Mode::Find | Mode::Replace => Arc::default(),
                Mode::Jump => (0..rows.rows.len()).collect::<Vec<_>>().into(),
            }
        } else {
            rows.rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| row.searchable.contains(&needle).then_some(index))
                .collect::<Vec<_>>()
                .into()
        };
        let result = Matches {
            mode,
            rows,
            query: query.to_owned(),
            indices,
        };
        *cached = Some(result.clone());
        result
    }

    fn has_pane(&self, id: EntityId) -> bool {
        self.pane
            .as_ref()
            .is_some_and(|pane| pane.entity_id() == id)
    }
}

struct FindMenuTrigger {
    opening: u64,
    host: WindowId,
    mount: utility_mount::MountReceipt,
    focus: Option<FocusHandle>,
}

#[derive(Clone, Copy)]
enum EditStepsCommand {
    Search(Mode),
    Clipboard(step_clipboard::Command),
    Duplicate,
    ShowOutline,
}

struct FindMenuCommand {
    owner: WeakEntity<Manager>,
    mount: utility_mount::MountReceipt,
    selected: Option<u64>,
    command: EditStepsCommand,
    edit_basis: Option<(Arc<()>, Arc<()>, Arc<()>)>,
    outline_basis: Option<(Arc<()>, outline::ToggleReceipt)>,
    opening: u64,
    popup_focus: Option<FocusHandle>,
    return_focus: Option<FocusHandle>,
}

impl FindMenuCommand {
    fn deliver(self, retries: u8, window: &mut Window, app: &mut App) {
        let waiting = self.owner.update(app, |view, cx| {
            if !view.live(&self.mount, window)
                || !view.search_parent_ready(cx)
                || !window.is_window_active()
                || window.has_active_dialog(cx)
                || window.has_active_prompt()
                || view.selected != self.selected
                || view.find.menu_epoch.get() != self.opening
            {
                return false;
            }
            let focus = window.focused(cx);
            if context_stack_has_primary(&window.context_stack(), "PopupMenu") {
                return self.popup_focus.is_some() && self.popup_focus == focus;
            }
            if focus == self.return_focus {
                match self.command {
                    EditStepsCommand::Search(mode) => view.open_step_search(mode, window, cx),
                    EditStepsCommand::ShowOutline => {
                        if let Some((revision, receipt)) = self.outline_basis.as_ref()
                            && Arc::ptr_eq(revision, view.draft.revision())
                        {
                            view.toggle_outline(receipt, cx);
                        }
                    }
                    command => {
                        let Some((revision, selection, clipboard)) = self.edit_basis.as_ref() else {
                            return false;
                        };
                        if Arc::ptr_eq(revision, view.draft.revision())
                            && Arc::ptr_eq(selection, &view.step_selection_epoch)
                            && Arc::ptr_eq(clipboard, &view.step_clipboard.epoch)
                        {
                            match command {
                                EditStepsCommand::Clipboard(command) => {
                                    if let Some(macro_id) = self.selected {
                                        view.run_step_clipboard(command, macro_id, window, cx);
                                    }
                                }
                                EditStepsCommand::Duplicate => {
                                    view.duplicate_step_menu_selection(window, cx);
                                }
                                EditStepsCommand::Search(_) | EditStepsCommand::ShowOutline => unreachable!(),
                            }
                        }
                    }
                }
            }
            false
        }).unwrap_or(false);
        if waiting && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(retries - 1, window, app));
        }
    }
}

pub(super) struct Pane {
    manager: WeakEntity<Manager>,
    root: WeakEntity<RootWindow>,
    attached_host: AnyWindowHandle,
    host: AnyWindowHandle,
    window_owner: utility_mount::MountOwner,
    window_mount: utility_mount::MountReceipt,
    geometry: Option<MacroGeometry>,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    collapsed: bool,
    mode: Mode,
    native: bool,
    transitioning: bool,
    epoch: Arc<()>,
    navigation: Arc<()>,
    focus_query: bool,
    focus_replacement: bool,
    escape_composition_press: bool,
    focus: FocusHandle,
    query: Entity<InputState>,
    replacement: replacement::Replace,
    results_scroll: gpui_kit::UniformListScrollHandle,
    compact_replace: bool,
    compact_replace_scroll: ScrollHandle,
    subscriptions: Vec<Subscription>,
    _owner_subscription: Option<Subscription>,
}

impl Pane {
    fn new(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        attached_host: AnyWindowHandle,
        mode: Mode,
        text: &str,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner_subscription = manager
            .upgrade()
            .map(|owner| cx.observe(&owner, |_, _, cx| cx.notify()));
        let query = cx.new(|cx| InputState::new(window, cx).default_value(text.to_owned()));
        let window_owner = utility_mount::MountOwner::default();
        let mut pane = Self {
            manager,
            root,
            attached_host,
            host: window.window_handle(),
            window_mount: window_owner.attach(),
            geometry: None,
            window_owner,
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            collapsed: false,
            mode,
            native: false,
            transitioning: false,
            epoch: Arc::new(()),
            navigation: Arc::new(()),
            focus_query: true,
            focus_replacement: false,
            escape_composition_press: false,
            focus: cx.focus_handle(),
            query,
            replacement: replacement::Replace::new(replacement, window, cx),
            results_scroll: Default::default(),
            compact_replace: false,
            compact_replace_scroll: ScrollHandle::new(),
            subscriptions: Vec::new(),
            _owner_subscription: owner_subscription,
        };
        pane.observe(cx);
        pane
    }

    fn observe(&mut self, cx: &mut Context<Self>) {
        self.subscriptions = [&self.query, &self.replacement.input].into_iter()
            .map(|input| cx.subscribe(input, |pane, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    pane.replacement.reset_preview();
                    cx.notify();
                } else if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    cx.notify();
                }
            }))
            .collect();
    }

    fn adopt(
        &mut self,
        native: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.host.window_id() != window.window_handle().window_id() {
            let mut prepared = Vec::new();
            for source in [&self.query, &self.replacement.input] {
                let text = source.read(cx).value();
                let target = cx.new(|cx| InputState::new(window, cx).default_value(text));
                let transfer = source.read(cx).preflight_transfer_to(target.read(cx))
                    .map_err(|error| format!("Could not transfer Step Search inputs: {error:?}."))?;
                let transfer = source.read(cx).validate_transfer_to(target.read(cx), transfer)
                    .map_err(|error| format!("Step Search inputs changed during transfer: {error:?}."))?;
                prepared.push((source.clone(), target, transfer));
            }
            let mut installed = Vec::with_capacity(2);
            for (source, target, receipt) in prepared {
                source.update(cx, |source, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, receipt, cx)
                    })
                }).map_err(|error| format!("Could not transfer Step Search inputs: {error:?}."))?;
                installed.push(target);
            }
            self.query = installed[0].clone();
            self.replacement.input = installed[1].clone();
            self.host = window.window_handle();
            self.observe(cx);
        }
        MacroGeometry::retire(&mut self.geometry, self.root.clone(), cx);
        self.native = native;
        self.window_mount = self.window_owner.attach();
        self.transitioning = false;
        self.epoch = Arc::new(());
        self.focus_query = true;
        cx.notify();
        Ok(())
    }

    fn admitted(&self, manager: &Manager, id: EntityId, window: &Window, cx: &App) -> bool {
        !self.transitioning
            && self.window_mount.is_current()
            && (self.native || self.host.window_id() == self.attached_host.window_id())
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && manager.find.has_pane(id)
            && manager.search_parent_ready(cx)
            && !self.inputs_composing(cx)
    }

    fn inputs_composing(&self, cx: &App) -> bool {
        self.query.read(cx).has_active_composition()
            || (self.mode == Mode::Replace && self.replacement.input.read(cx).has_active_composition())
    }

    fn navigate(
        &mut self,
        issued: &Matches,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        if !search_window_clear(window, cx) {
            return;
        }
        let owner = manager.read(cx);
        if !self.admitted(owner, cx.entity_id(), window, cx)
            || self.mode != issued.mode
            || self.query.read(cx).value().as_str() != issued.query
            || !issued.rows.current(owner.selected, owner.draft.revision())
            || !issued.indices.contains(&index)
        {
            return;
        }
        let host = owner.host;
        let mount = owner.mount.clone();
        let search_host = self.host;
        let epoch = self.epoch.clone();
        let navigation = Arc::new(());
        self.navigation = navigation.clone();
        let pane = cx.weak_entity();
        let issued = issued.clone();
        self.query.focus_handle(cx).focus(window, cx);
        window.defer(cx, move |window, app| {
            let Some(pane) = pane.upgrade() else {
                return;
            };
            if !search_window_clear(window, app) {
                return;
            }
            let state = pane.read(app);
            if state.transitioning
                || state.mode != issued.mode
                || !Arc::ptr_eq(&state.epoch, &epoch)
                || !Arc::ptr_eq(&state.navigation, &navigation)
                || !state.query.focus_handle(app).is_focused(window)
                || state.host.window_id() != search_host.window_id()
                || window.window_handle().window_id() != search_host.window_id()
                || !window.is_window_active()
                || state.query.read(app).value().as_str() != issued.query
                || state.query.read(app).has_active_composition()
            {
                return;
            }
            let pane_id = pane.entity_id();
            let apply = |view: &mut Manager, parent: &mut Window, cx: &mut Context<Manager>| {
                if view.find.has_pane(pane_id)
                    && view.live(&mount, parent)
                    && view.search_parent_ready(cx)
                    && search_window_clear(parent, cx)
                {
                    view.navigate_search(&issued, index, true, parent, cx)
                } else {
                    false
                }
            };
            let applied = if host.window_id() == window.window_handle().window_id() {
                manager.update(app, |view, cx| apply(view, window, cx))
            } else {
                update_kit_window_content(host, &manager, app, apply).unwrap_or(false)
            };
            if applied {
                pane.update(app, |pane, cx| {
                    if pane.mode == Mode::Jump {
                        pane.close_after_jump(window, cx);
                    } else {
                        cx.notify();
                    }
                });
            }
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_find(false, window, cx);
    }

    fn close_after_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_find(true, window, cx);
    }

    fn close_find(&mut self, after_jump: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.transitioning || !self.window_mount.is_current()
            || self.host.window_id() != window.window_handle().window_id()
        {
            return;
        }
        let Some(manager) = self.manager.upgrade() else { return; };
        if !manager.read(cx).find.has_pane(cx.entity_id()) {
            return;
        }
        let id = cx.entity_id();
        let root = self.root.clone();
        let parent_mount = manager.read(cx).mount.clone();
        let query = self.query.read(cx).value().to_string();
        let replacement = self.replacement.input.read(cx).value().to_string();
        let host = self.host;
        let native = self.native;
        let pane = cx.weak_entity();
        let epoch = self.epoch.clone();
        let was_focused = self.focus.contains_focused(window, cx)
            || self.title_focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window);
        let was_active = window.is_window_active();
        let activation_source = was_active
            .then(|| checked_native_window(window).ok().flatten())
            .flatten()
            .filter(|source| {
                native_window_is_valid(*source)
                    && current_foreground_identity() == Some(source.identity)
            });
        self.transitioning = true;
        window.defer(cx, move |source, app| {
            if source.window_handle().window_id() != host.window_id()
                || !pane.upgrade().is_some_and(|pane| {
                    let view = pane.read(app);
                    view.transitioning && view.window_mount.is_current()
                        && Arc::ptr_eq(&view.epoch, &epoch)
                        && view.host.window_id() == host.window_id()
                })
            {
                return;
            }
            let parent = manager.update(app, |view, cx| {
                if !view.find.has_pane(id) {
                    return None;
                }
                if let Some(child) = view.find.pane.as_ref() {
                    child.update(cx, |child, cx| MacroGeometry::retire(&mut child.geometry, child.root.clone(), cx));
                }
                view.find.retained_query = query;
                view.find.retained_replacement = replacement;
                if !after_jump {
                    view.find.reveal = None;
                }
                view.find.host_error = None;
                view.find.pane = None;
                cx.notify();
                Some(view.host)
            });
            if let Some(parent) = parent {
                if was_focused && was_active && source.is_window_active() {
                    let restore = |view: &mut Manager, window: &mut Window, cx: &mut Context<Manager>| {
                        if !view.live(&parent_mount, window)
                            || view.find.pane.is_some()
                            || !view.search_parent_ready(cx)
                            || !search_window_clear(window, cx)
                        {
                            return;
                        }
                        if window.window_handle().window_id() != host.window_id() {
                            if !activation_source.is_some_and(|source| {
                                native_window_is_valid(source)
                                    && current_foreground_identity() == Some(source.identity)
                            }) {
                                return;
                            }
                            window.activate_window();
                        }
                        view.step_table_focus.focus(window, cx);
                    };
                    if parent.window_id() == host.window_id() {
                        manager.update(app, |view, cx| restore(view, source, cx));
                    } else if activation_source.is_some()
                        && checked_native_window(source).ok().flatten() == activation_source
                    {
                        let _ = update_kit_window_content(parent, &manager, app, restore);
                    }
                }
                if native {
                    source.remove_window();
                }
                let _ = root.update(app, |_, cx| cx.notify());
            }
        });
    }

    fn rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.manager.upgrade() else {
            return;
        };
        if self.replacement.is_pending()
            || !search_window_clear(window, cx)
            || !self.admitted(owner.read(cx), cx.entity_id(), window, cx)
        {
            return;
        }
        let pane = cx.entity();
        let epoch = self.epoch.clone();
        let old = self.host;
        let was_native = self.native;
        self.focus_replacement = self.mode == Mode::Replace
            && self.replacement.input.focus_handle(cx).is_focused(window);
        self.transitioning = true;
        cx.notify();
        window.defer(cx, move |source, app| {
            if source.window_handle().window_id() != old.window_id()
                || !source.is_window_active()
                || !search_window_clear(source, app)
                || !owner.read(app).find.has_pane(pane.entity_id())
                || !owner.read(app).search_parent_ready(app)
                || !pane.read(app).transitioning
                || !pane.read(app).window_mount.is_current()
                || pane.read(app).host.window_id() != old.window_id()
                || !Arc::ptr_eq(&pane.read(app).epoch, &epoch)
            {
                pane.update(app, |pane, cx| {
                    pane.transitioning = false;
                    cx.notify();
                });
                return;
            }
            let result = if was_native {
                attach_to_root(&pane, app)
            } else {
                open_native(&pane, app)
            };
            if result.is_ok() && was_native {
                source.remove_window();
            }
            if result.is_err() {
                pane.update(app, |pane, cx| {
                    if Arc::ptr_eq(&pane.epoch, &epoch) {
                        pane.transitioning = false;
                        cx.notify();
                    }
                });
            }
            owner.update(app, |owner, cx| {
                if owner.find.has_pane(pane.entity_id()) {
                    owner.find.host_error = result.err();
                    cx.notify();
                }
            });
            let root = pane.read(app).root.clone();
            let _ = root.update(app, |_, cx| cx.notify());
        });
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.focus.contains_focused(window, cx) || !search_window_clear(window, cx) {
            return false;
        }
        if self.inputs_composing(cx) {
            self.escape_composition_press = true;
            return false;
        }
        if self.escape_composition_press {
            return true;
        }
        let Some(manager) = self.manager.upgrade() else {
            return false;
        };
        if !self.admitted(manager.read(cx), cx.entity_id(), window, cx) {
            return false;
        }
        self.close(window, cx);
        true
    }

    fn advance(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mode == Mode::Replace
            || !self.focus.contains_focused(window, cx)
            || !search_window_clear(window, cx)
        {
            return false;
        }
        let Some(manager) = self.manager.upgrade() else {
            return false;
        };
        let owner = manager.read(cx);
        if !self.admitted(owner, cx.entity_id(), window, cx) {
            return false;
        }
        let issued = owner.find.matches(
            &owner.draft,
            owner.selected,
            self.query.read(cx).value().as_str(),
            self.mode,
        );
        if let Some(index) = issued.from_keyboard(owner.step_selection.primary, forward) {
            self.navigate(&issued, index, window, cx);
        }
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.is_held {
            return false;
        }
        let mods = event.keystroke.modifiers;
        if event.keystroke.key == "escape" && mods == Modifiers::default() {
            return self.escape(window, cx);
        }
        if event.keystroke.key != "f3"
            || (mods != Modifiers::default()
                && mods
                    != (Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    }))
        {
            return false;
        }
        self.advance(!mods.shift, window, cx)
    }
}

fn search_window_clear(window: &mut Window, cx: &mut App) -> bool {
    !window.has_active_dialog(cx)
        && !window.has_active_prompt()
        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
}

fn attach_to_root(pane: &Entity<Pane>, app: &mut App) -> Result<(), String> {
    let view = pane.read(app);
    let host = view.attached_host;
    let root = view.root.clone();
    let epoch = view.epoch.clone();
    let owner = view.manager.clone();
    let source = view.host.window_id();
    host.update(app, |_, window, app| {
        let root = root.upgrade().ok_or("The Step Search launcher has closed.")?;
        let manager = owner.upgrade().ok_or("The Step Search macro manager has closed.")?;
        let launcher = root.read(app);
        if launcher.root_window.is_none_or(|handle| handle.window_id() != host.window_id())
            || window.window_handle().window_id() != host.window_id()
            || !launcher.mkmacro.as_ref().is_some_and(|view| view.entity_id() == manager.entity_id())
            || !manager.read(app).find.has_pane(pane.entity_id())
            || !manager.read(app).search_parent_ready(app)
        {
            return Err("The Step Search launcher or macro manager changed before docking.".into());
        }
        // An inactive launcher can retain focus on an old popup until it is
        // activated. A live modal, or a popup in the active host, still owns it.
        if window.has_active_dialog(app) || window.has_active_prompt()
            || (window.is_window_active() && context_stack_has_primary(&window.context_stack(), "PopupMenu"))
        {
            return Err("Close the active launcher menu or dialog before docking Step Search.".into());
        }
        pane.update(app, |view, cx| {
            if !view.transitioning || !view.window_mount.is_current()
                || view.host.window_id() != source
                || !Arc::ptr_eq(&view.epoch, &epoch)
            {
                return Err("The Step Search source changed before docking.".into());
            }
            view.adopt(false, window, cx)?;
            window.activate_window();
            Ok(())
        })
    }).map_err(|error| format!("Could not reach the Step Search launcher: {error}."))?
}

fn reveal_find(
    pane: &Entity<Pane>,
    root: &WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    epoch: &Arc<()>,
    mode: Mode,
    origin: &mut Window,
    foreground: Option<NativeWindow>,
    app: &mut App,
) {
    let source = pane.read(app);
    if source.transitioning || !source.window_mount.is_current()
        || !Arc::ptr_eq(&source.epoch, epoch)
        || source.host.window_id() != host.window_id()
        || !source.manager.upgrade().is_some_and(|owner| {
            let owner = owner.read(app);
            owner.find.has_pane(pane.entity_id()) && owner.search_parent_ready(app)
        })
    {
        return;
    }
    if !source.native {
        let _ = root.update(app, |root, cx| {
            if let Some((current, mount)) = root.attached_mkmacro_find(cx)
                && current.entity_id() == pane.entity_id()
            {
                root.mount_mkmacro_find(mount);
                root.floating_workspace.raise(KEY);
                cx.notify();
            }
        });
    }
    let cross_host = host.window_id() != origin.window_handle().window_id();
    let reveal = |view: &mut Pane, window: &mut Window, cx: &mut Context<Pane>| {
        if view.host.window_id() == window.window_handle().window_id()
            && Arc::ptr_eq(&view.epoch, epoch)
            && view.window_mount.is_current()
            && !view.transitioning
            && search_window_clear(window, cx)
            && (!cross_host || find_foreground_current(foreground))
        {
            view.collapsed = false;
            if view.mode != mode {
                view.mode = mode;
                view.navigation = Arc::new(());
                view.replacement.reset_preview();
            }
            view.focus_query = true;
            view.focus_replacement = false;
            if cross_host {
                window.activate_window();
            }
            cx.notify();
        }
    };
    if cross_host {
        let _ = update_kit_window_content(host, pane, app, reveal);
    } else {
        pane.update(app, |view, cx| reveal(view, origin, cx));
    }
}
fn find_foreground_current(foreground: Option<NativeWindow>) -> bool {
    !cfg!(windows)
        || foreground.is_some_and(|window| {
            native_window_is_valid(window) && current_foreground_identity() == Some(window.identity)
        })
}


impl RootWindow {
    fn mount_mkmacro_find(&mut self, mount: MountIdentity) {
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_macro_child_size(KEY, MacroChildKind::StepSearch);
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_find_geometry<'a>(&self, app: &'a App) -> Option<(&'a MacroGeometry, AnyWindowHandle)> {
        let manager = self.mkmacro.as_ref()?;
        let parent = manager.read(app);
        let pane = parent.find.pane.as_ref()?.read(app);
        let geometry = pane.geometry.as_ref()?;
        (parent.open && !parent.rehosting && pane.native && !pane.transitioning
            && pane.manager.upgrade()?.entity_id() == manager.entity_id()
            && geometry.current(MacroChildKind::StepSearch, &parent.mount, &pane.window_mount))
            .then_some((geometry, pane.host))
    }

    pub(in crate::gpui_frontend) fn with_mkmacro_find_geometry<R>(
        &self, cx: &mut Context<Self>, f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        let pane = self.mkmacro.as_ref()?.read(cx).find.pane.clone()?;
        Some(pane.update(cx, |pane, _| f(&mut pane.geometry)))
    }
}

fn open_native(pane: &Entity<Pane>, app: &mut App) -> Result<(), String> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(WIDTH), px(HEIGHT)), app)),
        window_min_size: Some(size(px(320.), px(220.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Step Search".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let view = pane.clone();
    let failure = Rc::new(RefCell::new(None));
    let opening_failure = failure.clone();
    let opened = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
        view.update(app, |pane, cx| {
            let result = (|| -> Result<(), String> {
                let native = checked_native_window(window)?.ok_or("Missing Step Search window.")?;
                let root = pane.root.upgrade().ok_or("The launcher has closed.")?;
                let manager = pane.manager.upgrade().ok_or("The macro manager has closed.")?;
                let parent = manager.read(cx).mount.clone();
                if !parent.is_current() || !manager.read(cx).find.has_pane(cx.entity_id()) {
                    return Err("The Step Search owner changed.".into());
                }
                pane.adopt(true, window, cx)?;
                match MacroGeometry::attach(root.read(cx), MacroChildKind::StepSearch, native, pane.window_mount.clone(), parent) {
                    Ok(geometry) => pane.geometry = Some(geometry),
                    Err(error) => tracing::warn!(%error, "could not observe Step Search geometry"),
                }
                Ok(())
            })();
            *opening_failure.borrow_mut() = result.err();
        });
        if opening_failure.borrow().is_none() {
            window.set_window_title("Step Search");
            window.activate_window();
        }
        let close = view.downgrade();
        let epoch = view.read(app).epoch.clone();
        window.on_window_should_close(app, move |window, app| {
            close
                .update(app, |pane, cx| {
                    if !pane.native || !pane.window_mount.is_current()
                        || !Arc::ptr_eq(&pane.epoch, &epoch)
                        || pane.host.window_id() != window.window_handle().window_id()
                    {
                        return true;
                    }
                    pane.close(window, cx);
                    false
                })
                .unwrap_or(true)
        });
        view
    });
    match opened {
        Ok((host, _)) if pane.read(app).host.window_id() == host.window_id() => Ok(()),
        Ok((host, _)) => {
            let _ = host.update(app, |_, window, _| window.remove_window());
            Err(failure.borrow_mut().take().unwrap_or_else(|| "Could not adopt the native Step Search window.".into()))
        }
        Err(error) => Err(format!("Could not open the native Step Search window: {error}.")),
    }
}

fn search_input(
    input: &Entity<InputState>,
    label: &'static str,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> Input {
    let palette = appearance::current(cx).palette;
    let border = if input.focus_handle(cx).is_focused(window) {
        palette.focus
    } else {
        palette.control_border
    };
    Styled::h(
        Input::new(input)
            .small()
            .focus_bordered(false)
            .bg(appearance::to_hsla(palette.window_surface))
            .border_color(appearance::to_hsla(border))
            .text_size(px(13.))
            .aria_label(label)
            .disabled(disabled),
        px(24.),
    )
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(manager) = self.manager.upgrade() else {
            return Empty.into_any_element();
        };
        let (disabled, matches, primary, macro_name, query_empty, host_error, replacement_stale) = {
            let owner = manager.read(cx);
            if self.host.window_id() != window.window_handle().window_id()
                || !owner.find.has_pane(cx.entity_id())
            {
                return Empty.into_any_element();
            }
            let query = self.query.read(cx).value();
            (
                self.transitioning || !owner.search_parent_ready(cx),
                owner.find.matches(
                    &owner.draft,
                    owner.selected,
                    if self.mode == Mode::Replace { "" } else { query.as_str() },
                    self.mode,
                ),
                owner.step_selection.primary,
                owner.selected().map_or_else(
                    || "No macro selected".to_owned(),
                    |item| item.name.clone(),
                ),
                query.as_str().trim().is_empty(),
                owner.find.host_error.clone(),
                self.replacement_preview_stale(owner, cx),
            )
        };
        if self.focus_query && window.is_window_active() && !disabled {
            self.focus_query = false;
            if self.mode == Mode::Replace && self.focus_replacement {
                self.replacement.input.focus_handle(cx).focus(window, cx);
            } else {
                self.query.focus_handle(cx).focus(window, cx);
            }
        }
        let position = matches
            .indices
            .iter()
            .position(|&index| Some(matches.rows.rows[index].step_id) == primary);
        let count = match position {
            Some(index) => format!("{} of {} results", index + 1, matches.indices.len()),
            None => format!("{} results", matches.indices.len()),
        };
        let button = |id: &'static str, label: &'static str, forward, cx: &mut Context<Self>| {
            let issued = matches.clone();
            Button::new(id)
                .small()
                .h(px(28.))
                .label(label)
                .disabled(disabled || matches.indices.is_empty())
                .on_click(cx.listener(move |pane, _, window, cx| {
                    let primary = pane
                        .manager
                        .upgrade()
                        .and_then(|owner| owner.read(cx).step_selection.primary);
                    if let Some(index) = issued.next(primary, forward) {
                        pane.navigate(&issued, index, window, cx);
                    }
                }))
        };
        let close = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .h(px(28.))
                .label(label)
                .on_click(cx.listener(|pane, _, window, cx| pane.close(window, cx)))
        };
        let issued = matches.clone();
        let weak = cx.weak_entity();
        let selected_fill = appearance::to_hsla(appearance::current(cx).palette.selection_fill);
        let results_height = px(issued.indices.len().saturating_mul(32).min(320) as f32);
        let rows = gpui_kit::uniform_list(
            "mkmacro-find-rows",
            issued.indices.len(),
            move |range, _, _| {
                range
                    .filter_map(|position| {
                        let index = *issued.indices.get(position)?;
                        let row = &issued.rows.rows[index];
                        let caption = row.caption.clone();
                        let tooltip = row.tooltip.clone();
                        let selected = primary == Some(row.step_id);
                        let receipt = issued.clone();
                        let weak = weak.clone();
                        Some(
                            div()
                                .id(("mkmacro-find-row", row.step_id))
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                    })
                                    .into()
                                })
                                .child(
                                    Button::new("mkmacro-find-result")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .max_w_full()
                                        .justify_start()
                                        .selected(selected)
                                        .when(selected, |button| button.bg(selected_fill))
                                        .disabled(disabled)
                                        .accessibility_label(caption.clone())
                                        .child(
                                            Label::new(caption)
                                                .id("caption")
                                                .min_w(px(0.))
                                                .truncate(),
                                        )
                                        .on_click(move |_, window, app| {
                                            let _ = weak.update(app, |pane, cx| {
                                                pane.navigate(&receipt, index, window, cx)
                                            });
                                        }),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        );
        let palette = appearance::current(cx).palette;
        let muted = cx.theme().muted_foreground;
        let replacing = self.mode == Mode::Replace;
        let query_label = if replacing { "Find text" } else { "Search" };
        let (replace_body, replace_actions) = if replacing {
            let (body, actions) = self.replacement_body(replacement_stale, disabled, window, cx);
            (Some(body), actions)
        } else {
            (None, None)
        };
        let native_replace_height = (window.viewport_size().height - px(8.)).max(px(0.));
        let compact = replacing && if self.native {
            native_replace_height < px(COMPACT_REPLACE_HEIGHT)
        } else {
            self.compact_replace
        };
        let measure = replacing && !self.native;
        let measured_pane = cx.weak_entity();
        let measured_mount = self.window_mount.clone();
        let measured_host = self.host.window_id();
        let measured_compact = self.compact_replace;
        let fields = div().flex().flex_col().gap(px(3.)).w_full()
            .child(Button::new("mkmacro-find-rehost").small().h(px(28.)).self_start()
                .label(if self.native { "Dock" } else { "Pop Out" }).disabled(disabled || self.replacement.is_pending())
                .on_click(cx.listener(|pane, _, window, cx| pane.rehost(window, cx))))
            .child(Label::new(format!("Current macro: {macro_name}")).id("mkmacro-find-current")
                .text_size(px(13.)).line_height(px(16.)))
            .child(Label::new(query_label).id("mkmacro-find-search-label")
                .text_size(px(13.)).line_height(px(16.)))
            .child(search_input(&self.query, query_label, disabled, window, cx));
        let error = host_error.map(|error| Label::new(error).id("mkmacro-find-host-error")
            .text_color(appearance::to_hsla(palette.error)));
        let close_button = close("mkmacro-find-close", if replacing { "Cancel" } else { "Close" }, cx).self_start();
        let content = div().flex().flex_col().min_h(px(0.)).max_h_full().p_2().gap(px(3.))
            .when(!self.native || compact, |content| content.flex_1())
            .when(self.native && replacing, |content| content.max_h(native_replace_height))
            .when(self.native, |content| content
                .bg(appearance::to_hsla(palette.window_surface))
                .rounded(px(5.))
                .border_1()
                .border_color(appearance::to_hsla(palette.control_border)));
        let content = if compact {
            content
                .child(
                    div().id("mkmacro-compact-replace-scroll")
                        .flex().flex_col().flex_1().min_h(px(0.)).overflow_y_scroll()
                        .track_scroll(&self.compact_replace_scroll)
                        .child(div().flex().flex_col().flex_shrink_0().gap(px(3.)).w_full()
                            .child(fields).children(replace_body).children(error))
                        .vertical_scrollbar(&self.compact_replace_scroll)
                )
                .child(div().id("mkmacro-compact-replace-footer").flex().flex_wrap().flex_shrink_0()
                    .items_center().gap_1().children(replace_actions).child(close_button))
        } else {
            content
                .child(fields)
                .children(replace_body)
                .when(!replacing, |content| content
                    .child(Label::new("Search types, details, annotations, variables, text, and Call targets.").id("mkmacro-find-help").text_sm().text_color(muted))
                    .child(div().flex().items_center().gap_1()
                        .child(Label::new(count).id("mkmacro-find-count").text_size(px(13.)))
                        .child(button("mkmacro-find-previous", "Previous", false, cx))
                        .child(button("mkmacro-find-next", "Next", true, cx)))
                    .when(query_empty && self.mode == Mode::Find, |p| p.child(Label::new("Enter text to find matching steps.").id("mkmacro-find-empty").text_sm().text_color(muted)))
                    .child(div().id("mkmacro-find-results-scroll").relative().flex().flex_col()
                        .h(results_height).min_h(px(0.))
                        .child(rows.track_scroll(&self.results_scroll).min_h(px(0.)).flex_1())
                        .vertical_scrollbar(&self.results_scroll)))
                .children(replace_actions)
                .children(error)
                .child(close_button)
        };
        div().id("mkmacro-step-search").role(Role::Group).aria_label("Step Search")
            .track_focus(&self.focus)
            .relative().size_full().min_h(px(0.)).flex().flex_col()
            .bg(if self.native { gpui::Hsla::from(gpui::rgb(0x000000)) } else { appearance::to_hsla(palette.window_surface) })
            .capture_key_up(cx.listener(|pane, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" {
                    pane.escape_composition_press = false;
                }
            }))
            .capture_action(cx.listener(
                |pane, action: &gpui_kit::base::input::Enter, window, cx| {
                    if !action.secondary
                        && pane.query.focus_handle(cx).is_focused(window)
                        && pane.advance(!action.shift, window, cx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_action(cx.listener(
                |pane, _: &gpui_kit::base::input::Escape, window, cx| {
                    if pane.escape(window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(|pane, event: &KeyDownEvent, window, cx| {
                if pane.key(event, window, cx) { window.prevent_default(); cx.stop_propagation(); }
            }))
            .child(content)
            .when(measure, |pane| pane.child(
                gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
                    let compact = bounds.size.height < px(COMPACT_REPLACE_HEIGHT);
                    if compact == measured_compact {
                        return;
                    }
                    window.defer(app, move |window, app| {
                        let _ = measured_pane.update(app, |pane, cx| {
                            if pane.mode == Mode::Replace
                                && !pane.native
                                && !pane.transitioning
                                && pane.window_mount.matches(&measured_mount)
                                && pane.host.window_id() == measured_host
                                && window.window_handle().window_id() == measured_host
                                && pane.compact_replace != compact
                            {
                                pane.compact_replace = compact;
                                cx.notify();
                            }
                        });
                    });
                }).absolute().inset_0()
            ))
            .into_any_element()
    }
}

impl Manager {
    fn search_parent_ready(&self, cx: &App) -> bool {
        self.open
            && self.mount.is_current()
            && self.selected().is_some()
            && self.authoring_unblocked(cx)
            && !self.preserves_numeric_text(cx)
            && !self.pending_playback_value(cx)
    }

    pub(super) fn find_host_error(&self) -> Option<&str> {
        self.find.host_error.as_deref()
    }

    pub(super) fn step_search_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let enabled = self.search_parent_ready(cx);
        let menu_epoch = self.find.menu_epoch.clone();
        let menu_trigger = self.find.menu_trigger.clone();
        let selected = self.selected;
        let record_focus = {
            let mount = mount.clone();
            let menu_epoch = menu_epoch.clone();
            let menu_trigger = menu_trigger.clone();
            let owner = owner.clone();
            move |window: &mut Window, app: &mut App| {
                if !enabled || !window.is_window_active() || !search_window_clear(window, app)
                    || !owner.upgrade().is_some_and(|owner| {
                        let view = owner.read(app);
                        view.live(&mount, window) && view.selected == selected
                            && view.search_parent_ready(app)
                    })
                {
                    return;
                }
                *menu_trigger.borrow_mut() = Some(FindMenuTrigger {
                    opening: menu_epoch.get(),
                    host: window.window_handle().window_id(),
                    mount: mount.clone(),
                    focus: window.focused(app),
                });
            }
        };
        let keyboard_focus = record_focus.clone();
        let dismiss_trigger = menu_trigger.clone();
        let button = Button::new("mkmacro-step-search-menu")
            .small()
            .label("Edit steps")
            .disabled(!enabled)
            .dropdown_menu(move |menu, window, app| {
                let previous_opening = menu_epoch.get();
                let opening = previous_opening.wrapping_add(1);
                menu_epoch.set(opening);
                let trigger = menu_trigger.borrow_mut().take().filter(|trigger| {
                    trigger.opening == previous_opening
                        && trigger.mount.matches(&mount)
                        && trigger.host == window.window_handle().window_id()
                });
                let edit_state = owner.upgrade().and_then(|owner| {
                    let view = owner.read(app);
                    let item = view.selected()?;
                    (view.live(&mount, window) && view.selected == selected
                        && step_fields::flat_step_rows(&item.steps))
                        .then(|| (
                            (view.draft.revision().clone(), view.step_selection_epoch.clone(), view.step_clipboard.epoch.clone()),
                            !view.step_selection.ids.is_empty(),
                            view.step_clipboard.has_steps(),
                        ))
                });
                let rows_selected = edit_state.as_ref().is_some_and(|(_, selected, _)| *selected);
                let can_paste = edit_state.as_ref().is_some_and(|(_, _, filled)| *filled);
                let edit_basis = edit_state.map(|(basis, _, _)| basis);
                let outline_basis = owner.upgrade().and_then(|owner| {
                    let view = owner.read(app);
                    (view.live(&mount, window) && view.selected == selected)
                        .then(|| (view.draft.revision().clone(), view.outline.toggle_receipt()))
                });
                let mut menu = menu;
                for (label, command, enabled, separator) in [
                    ("Copy  Ctrl+C", EditStepsCommand::Clipboard(step_clipboard::Command::Copy), rows_selected, false),
                    ("Cut  Ctrl+X", EditStepsCommand::Clipboard(step_clipboard::Command::Cut), rows_selected, false),
                    ("Paste  Ctrl+V", EditStepsCommand::Clipboard(step_clipboard::Command::Paste), can_paste, false),
                    ("Duplicate  Ctrl+D", EditStepsCommand::Duplicate, rows_selected, false),
                    ("Find  Ctrl+F", EditStepsCommand::Search(Mode::Find), true, true),
                    ("Replace  Ctrl+H", EditStepsCommand::Search(Mode::Replace), true, false),
                    ("Jump to Step  Ctrl+G", EditStepsCommand::Search(Mode::Jump), true, false),
                    ("Show Outline", EditStepsCommand::ShowOutline, outline_basis.is_some(), false),
                ] {
                    if separator {
                        menu = menu.separator();
                    }
                    let edit_basis = edit_basis.clone();
                    let owner = owner.clone();
                    let mount = mount.clone();
                    let return_focus = trigger.as_ref().map(|trigger| trigger.focus.clone());
                    let outline_basis = outline_basis.clone();
                    let item = PopupMenuItem::new(label).disabled(!enabled)
                        .when(matches!(command, EditStepsCommand::ShowOutline), |item| {
                            let checked = outline_basis.as_ref().is_some_and(|(_, receipt)| receipt.open);
                            let icon = if checked {
                                gpui_kit::assets::IconName::SquareCheck
                            } else {
                                gpui_kit::assets::IconName::Square
                            };
                            item.icon(icon).checked(checked)
                        });
                    menu = menu.item(
                        item.on_click(move |_, window, app| {
                            let Some(return_focus) = return_focus.clone() else { return; };
                            let command = FindMenuCommand {
                                owner: owner.clone(),
                                mount: mount.clone(),
                                selected,
                                command,
                                edit_basis: edit_basis.clone(),
                                outline_basis: outline_basis.clone(),
                                opening,
                                popup_focus: window.focused(app),
                                return_focus,
                            };
                            window.on_next_frame(move |window, app| command.deliver(2, window, app));
                        }),
                    );
                }
                menu
            })
            .on_open_change(move |open, _, _| {
                if !open {
                    dismiss_trigger.borrow_mut().take();
                }
            });
        div().id("mkmacro-step-search-menu-trigger").flex()
            .capture_any_mouse_down(move |event, window, app| {
                if event.button == MouseButton::Left {
                    record_focus(window, app);
                }
            })
            .capture_action(move |_: &gpui_kit::base::actions::Confirm, window, app| {
                keyboard_focus(window, app);
            })
            .child(button)
            .into_any_element()
    }

    fn open_step_search(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_parent_ready(cx)
            || !self.live(&self.mount, window)
            || !window.is_window_active()
            || !search_window_clear(window, cx)
        {
            return;
        }
        self.find.host_error = None;
        if let Some(pane) = self.find.pane.clone() {
            let state = pane.read(cx);
            let host = state.host;
            let root = state.root.clone();
            let epoch = state.epoch.clone();
            let owner = cx.weak_entity();
            let mount = self.mount.clone();
            let source = window.window_handle().window_id();
            let foreground = checked_native_window(window).ok().flatten();
            if !find_foreground_current(foreground) {
                return;
            }
            window.defer(cx, move |window, app| {
                if window.window_handle().window_id() != source
                    || !window.is_window_active()
                    || checked_native_window(window).ok().flatten() != foreground
                    || !find_foreground_current(foreground)
                    || !search_window_clear(window, app)
                    || !owner.upgrade().is_some_and(|owner| {
                        let view = owner.read(app);
                        view.live(&mount, window)
                            && view.search_parent_ready(app)
                            && view.find.has_pane(pane.entity_id())
                    })
                {
                    return;
                }
                reveal_find(&pane, &root, host, &epoch, mode, window, foreground, app);
            });
            return;
        }
        let root = self.root.clone();
        let Some(attached_host) = root.upgrade().and_then(|root| root.read(cx).root_window) else {
            return;
        };
        let owner = cx.weak_entity();
        let query = self.find.retained_query.clone();
        let replacement = self.find.retained_replacement.clone();
        let pane = cx.new(|cx| Pane::new(owner.clone(), root.clone(), attached_host, mode, &query, &replacement, window, cx));
        self.find.pane = Some(pane.clone());
        let source = window.window_handle().window_id();
        let mount = self.mount.clone();
        let native_origin = self.popout;
        if native_origin {
            pane.update(cx, |pane, _| pane.transitioning = true);
        }
        window.defer(cx, move |window, app| {
            let Some(owner) = owner.upgrade() else { return; };
            let view = owner.read(app);
            if !view.find.has_pane(pane.entity_id()) { return; }
            let ready = view.live(&mount, window)
                && view.search_parent_ready(app)
                && view.popout == native_origin
                && window.window_handle().window_id() == source
                && window.is_window_active()
                && search_window_clear(window, app);
            let opened = if !ready {
                None
            } else if native_origin {
                Some(open_native(&pane, app))
            } else if source == attached_host.window_id() {
                Some(Ok(()))
            } else {
                Some(Err("The launcher changed before Step Search opened.".into()))
            };
            if matches!(opened, Some(Ok(()))) {
                let _ = root.update(app, |root, cx| {
                    if let Some((_, mount)) = root.attached_mkmacro_find(cx) {
                        root.mount_mkmacro_find(mount);
                        root.floating_workspace.raise(KEY);
                    }
                    cx.notify();
                });
            } else {
                owner.update(app, |view, cx| {
                    if view.find.has_pane(pane.entity_id()) {
                        view.find.pane = None;
                        view.find.host_error = opened.and_then(Result::err);
                        cx.notify();
                    }
                });
            }
        });
        cx.notify();
    }

    pub(super) fn retire_find(&mut self, cx: &mut Context<Self>) {
        self.find.reveal = None;
        if let Some(pane) = self.find.pane.take() {
            pane.update(cx, |pane, cx| MacroGeometry::retire(&mut pane.geometry, pane.root.clone(), cx));
            let state = pane.read(cx);
            self.find.retained_query = state.query.read(cx).value().to_string();
            self.find.retained_replacement = state.replacement.input.read(cx).value().to_string();
            let native = state.native;
            let host = state.host;
            let root = state.root.clone();
            cx.defer(move |app| {
                if native {
                    let _ = host.update(app, |_, window, _| window.remove_window());
                }
                let _ = root.update(app, |_, cx| cx.notify());
            });
        }
    }

    pub(super) fn find_contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.find.pane.as_ref().is_some_and(|pane| {
            let pane = pane.read(cx);
            pane.host.window_id() == window.window_handle().window_id()
                && pane.focus.contains_focused(window, cx)
        })
    }

    pub(super) fn open_jump_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step_table_focus.is_focused(window) || self.focus.is_focused(window) {
            self.open_step_search(Mode::Jump, window, cx);
        }
    }

    pub(super) fn handle_find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.search_parent_ready(cx)
            || !self.live(&self.mount, window)
            || !window.is_window_active()
            || !(self.step_table_focus.is_focused(window) || self.focus.is_focused(window))
            || !search_window_clear(window, cx)
        {
            return false;
        }
        let mods = event.keystroke.modifiers;
        if matches!(event.keystroke.key.as_str(), "f" | "h")
            && mods == (Modifiers { control: true, ..Modifiers::default() })
        {
            if !event.is_held {
                let mode = if event.keystroke.key == "h" { Mode::Replace } else { Mode::Find };
                self.open_step_search(mode, window, cx);
            }
            return true;
        }
        if event.keystroke.key != "f3"
            || self.find.pane.is_some()
            || (mods != Modifiers::default()
                && mods
                    != (Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    }))
        {
            return false;
        }
        if !event.is_held {
            let issued = self
                .find
                .matches(&self.draft, self.selected, &self.find.retained_query, Mode::Find);
            if let Some(index) = issued.next(self.step_selection.primary, !mods.shift) {
                self.navigate_search(&issued, index, false, window, cx);
            }
        }
        true
    }

    fn navigate_search(
        &mut self,
        issued: &Matches,
        index: usize,
        keep_search_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !issued.rows.current(self.selected, self.draft.revision())
            || !issued.indices.contains(&index)
        {
            return false;
        }
        let Some(row) = issued.rows.rows.get(index) else {
            return false;
        };
        let Some(macro_id) = issued.rows.macro_id else {
            return false;
        };
        let mut owners = self.draft.macros.iter().filter(|item| item.id == macro_id);
        let Some(owner) = owners.next() else {
            return false;
        };
        if owners.next().is_some()
            || row.step_id == 0
            || owner
                .steps
                .get(row.physical_index)
                .is_none_or(|step| step.id != row.step_id)
            || owner
                .steps
                .iter()
                .filter(|step| step.id == row.step_id)
                .take(2)
                .count()
                != 1
        {
            return false;
        }
        self.step_folds
            .expand_ancestors(macro_id, &owner.steps, row.physical_index);
        if keep_search_focus {
            let epoch = Arc::new(());
            self.find.reveal = Some(epoch.clone());
            self.reveal_find_row((macro_id, row.step_id), epoch);
        } else {
            self.reveal_diagnostic_row((macro_id, row.step_id), window, cx);
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Find, MkMacroDocument, Mode, diagnostics::Draft, next_match};
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn mkmacro_find_cache_reuses_all_step_rows_across_queries_and_replaces_on_source_change() {
        use multi_launcher::mkmacro::{MkAction, MkDelayPayload, MkStep};
        let step = MkStep {
            id: 41,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload {
                fixed_ms: 938,
                ..Default::default()
            }),
        };
        let second = MkStep {
            id: 42,
            action: MkAction::Delay(MkDelayPayload { fixed_ms: 46, ..Default::default() }),
            ..step.clone()
        };
        let document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 17, "name": "First", "steps": [step, second]}]
        }))
        .unwrap();
        let mut draft = Draft::default();
        draft.replace(document.clone());
        let find = Find::default();
        let empty = find.matches(&draft, Some(17), "  ", Mode::Find);
        assert!(empty.indices.is_empty());
        let jump = find.matches(&draft, Some(17), "  ", Mode::Jump);
        assert_eq!(jump.indices.as_ref(), &[0, 1]);
        assert_eq!(jump.from_keyboard(None, false), Some(0));
        assert_eq!(jump.from_keyboard(Some(42), true), Some(1));
        assert_eq!(jump.from_keyboard(Some(42), false), Some(1));
        assert_eq!(jump.next(Some(42), true), Some(0));
        assert_eq!(jump.next(Some(41), false), Some(1));
        let filtered = find.matches(&draft, Some(17), "938", Mode::Jump);
        assert_eq!(filtered.indices.as_ref(), &[0]);
        assert_eq!(filtered.from_keyboard(Some(42), false), Some(0));
        assert!(Arc::ptr_eq(&empty.rows.rows, &jump.rows.rows));
        let match_all = find.matches(&draft, Some(17), " 938 ", Mode::Find);
        assert_eq!(match_all.indices.as_ref(), &[0]);
        assert!(Arc::ptr_eq(&empty.rows.rows, &match_all.rows.rows));
        let repeated = find.matches(&draft, Some(17), " 938 ", Mode::Find);
        assert!(Arc::ptr_eq(&match_all.indices, &repeated.indices));
        draft.replace(document);
        let edited = find.matches(&draft, Some(17), "938", Mode::Find);
        assert!(!Arc::ptr_eq(&match_all.rows.rows, &edited.rows.rows));
        assert!(find.matches(&draft, Some(18), "938", Mode::Find).indices.is_empty());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_find_wraps_from_physical_primary_not_result_position() {
        let indices = [1, 4, 9];
        assert_eq!(next_match(&indices, Some(5), true), Some(9));
        assert_eq!(next_match(&indices, Some(5), false), Some(4));
        assert_eq!(next_match(&indices, Some(9), true), Some(1));
        assert_eq!(next_match(&indices, Some(1), false), Some(9));
        assert_eq!(next_match(&indices, None, false), Some(9));
        assert_eq!(next_match(&[], None, true), None);
    }
}
