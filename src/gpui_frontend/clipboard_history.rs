//! Retained read-only Clipboard History browser and cancellable edit draft.
use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::menu::ContextMenuExt;
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend;
use multi_launcher::common::persistence::{LoadState, PersistenceError};
use multi_launcher::plugins::clipboard::{
    GuardedHistoryOutcome, clipboard_version, copy_history_if_unchanged, load_history_typed,
    replace_history_guarded,
};
use std::path::{Path, PathBuf};
#[path = "clipboard_history/jump.rs"]
mod jump;

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|enabled| enabled.contains("clipboard"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "clipboard")
        && multi_launcher::plugins::clipboard::bare_history_opener(query).as_ref() == Some(action)
}

fn gesture_history_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    results.resolve_result(generation, 0, query).is_some_and(|row| {
        matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard")
            && row == *expected && current_provider(&effective, &row.action, enabled, caps)
            && multi_launcher::common::query::action_matches_filters(
                &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters)
    })
}

struct GestureHistoryOpen {
    receipt: gesture_query::GestureClipboardReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
    query: String,
    row: LauncherSearchResult,
}

impl GestureHistoryOpen {
    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.receipt.matches(&self.query, &self.row.action) && root.native_window == Some(self.source.native)
            && !root.restart_admission.is_fenced()
            && root.root_visibility.is_current(self.source.revision, true)
            && root.gesture_clipboard_history_current(&self.query, &self.row, root.launcher_results.generation, cx)
            && {
                #[cfg(windows)]
                { !root.root_visibility.has_current_visibility_request() }
                #[cfg(not(windows))]
                { false }
            }
    }
}

struct ProvisionalHistoryOpen {
    owner: EntityId,
    previous: Option<Entity<ClipboardHistory>>,
    mount: utility_mount::MountReceipt,
}

fn history_restore_current<T: PartialEq>(owner: T, current: Option<T>, popup: bool, retired: bool) -> bool {
    current == Some(owner) && !popup && retired
}

fn history_popup_window_allowed(mounted: bool, native: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && !modal && !prompt && !menu
}

fn history_popup_window_current(view: &ClipboardHistory, mount: &utility_mount::MountReceipt,
    target: NativeWindow, window: &mut Window, cx: &mut Context<ClipboardHistory>) -> bool {
    let contexts = window.context_stack();
    history_popup_window_allowed(
        mount.is_current() && mount.matches(&view.receipt) && !view.rehosting && !view.busy
            && view.is_mounted_in(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(target),
        window.has_active_dialog(cx), window.has_active_prompt(),
        context_stack_has_primary(&contexts, "PopupMenu") || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog"),
    )
}
fn close_key(key: &str, modifiers: Modifiers) -> bool {
    (key == "escape" && modifiers == Modifiers::default())
        || (key == "w"
            && modifiers
                == Modifiers {
                    control: true,
                    ..Modifiers::default()
                })
}
fn preview(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars
        .by_ref()
        .take(160)
        .map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}
fn load(path: &Path) -> Result<Vec<String>, String> {
    match load_history_typed(path).map_err(|error| match error {
        PersistenceError::MalformedJson { source, .. } => format!(
            "Invalid history JSON at line {}, column {}",
            source.line(),
            source.column()
        ),
        PersistenceError::Read { source, .. } => {
            format!("Could not read history ({:?})", source.kind())
        }
        _ => "Could not load history".to_owned(),
    })? {
        LoadState::Missing | LoadState::Empty => Ok(Vec::new()),
        LoadState::Loaded(rows) => Ok(rows),
    }
}
fn same_unreadable_snapshot(
    old_version: u64,
    old_rows: &Arc<Vec<String>>,
    version: u64,
    current_rows: &Arc<Vec<String>>,
    loaded: &[String],
) -> bool {
    old_version == version && Arc::ptr_eq(old_rows, current_rows) && old_rows.as_slice() == loaded
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditReceipt {
    version: u64,
    generation: u64,
    index: usize,
    rows: Arc<Vec<String>>,
    instance: u64,
}
impl EditReceipt {
    fn belongs_to(&self, instance: u64) -> bool {
        self.instance == instance
    }

    fn current(
        &self,
        version: Option<u64>,
        live_version: u64,
        generation: u64,
        rows: &Arc<Vec<String>>,
        loading: bool,
        failed: bool,
    ) -> bool {
        !loading
            && !failed
            && version == Some(self.version)
            && live_version == self.version
            && generation == self.generation
            && Arc::ptr_eq(&self.rows, rows)
            && self.rows.get(self.index).is_some()
    }
}
#[derive(Clone)]
enum Effect {
    Save(EditReceipt, String),
    Remove(EditReceipt),
    Copy(EditReceipt),
}
impl Effect {
    fn receipt(&self) -> &EditReceipt {
        match self {
            Self::Save(receipt, _) | Self::Remove(receipt) | Self::Copy(receipt) => receipt,
        }
    }
}
pub(super) const WAIT: &str = "Wait for Clipboard History to finish its operation.";
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RestartDraft {
    edit: Option<(EditReceipt, String)>,
    decision: Option<EditReceipt>,
}
pub(super) struct ClipboardHistory {
    jump: jump::ClipboardJump,
    _jump_observers: (Subscription, Subscription),
    pub open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    pub(super) activation_revision: Arc<AtomicU64>,
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    pub(super) root: WeakEntity<RootWindow>,
    path: PathBuf,
    focus: FocusHandle,
    decision_focus: FocusHandle,
    save_focus: FocusHandle,
    copy_focus: FocusHandle,
    editor: Option<Entity<TextareaState>>,
    edit: Option<EditReceipt>,
    selected: Option<(u64, usize)>,
    rows: Arc<Vec<String>>,
    generation: u64,
    version: Option<u64>,
    loading: bool,
    diagnostic: Option<String>,
    preserve_unreadable: Option<(u64, Arc<Vec<String>>)>,
    feedback: Option<String>,
    decision: Option<EditReceipt>,
    instance: u64,
    busy: bool,
    effect_epoch: Arc<AtomicU64>,
    pub(super) admission: Arc<RestartAdmission>,
    visibility: RootVisibility,
    gesture_open: Option<GestureHistoryOpen>,
    provisional_open: Option<ProvisionalHistoryOpen>,
}
impl ClipboardHistory {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        path: PathBuf,
        admission: Arc<RestartAdmission>,
        visibility: RootVisibility,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        jump_controller: JumpModeController,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let focus = cx.focus_handle();
        let jump_observers = jump::observe(&focus, receipt.clone(), window, cx);
        Self {
            jump: jump::ClipboardJump::new(jump_controller),
            _jump_observers: jump_observers,
            open: false,
            popout: false,
            rehosting: false,
            presentation_error: None,
            geometry_error: None,
            host,
            native,
            activation_revision: Arc::new(AtomicU64::new(0)),
            owner,
            receipt,
            root,
            path,
            focus,
            decision_focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            copy_focus: cx.focus_handle(),
            editor: None,
            edit: None,
            selected: None,
            rows: Arc::new(Vec::new()),
            generation: 0,
            version: None,
            loading: false,
            diagnostic: None,
            preserve_unreadable: None,
            feedback: None,
            decision: None,
            instance: 0,
            busy: false,
            effect_epoch: Arc::new(AtomicU64::new(0)),
            admission,
            visibility,
            gesture_open: None,
            provisional_open: None,
        }
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.receipt.clone()
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open
            && self.popout == popout
            && self.receipt.is_current()
            && self.host.window_id() == id
    }
    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.receipt));
        let draft = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).value().to_string());
        let pending = self.loading;
        if pending && self.preserve_unreadable.is_none() {
            self.preserve_unreadable = self.version.map(|version| (version, self.rows.clone()));
        }
        self.receipt = self.owner.attach();
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.receipt.clone(); }
        self.jump.rehost();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self._jump_observers = jump::observe(&self.focus, self.receipt.clone(), window, cx);
        self.decision_focus = cx.focus_handle();
        self.save_focus = cx.focus_handle();
        self.copy_focus = cx.focus_handle();
        let editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 14)
                .placeholder("Clipboard entry")
        });
        if let Some(draft) = draft {
            editor.update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        self.editor = Some(editor);
        self.loading = false;
        if pending {
            self.version = None;
            self.refresh(cx);
        }
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
    }
    pub(super) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_open.is_some() {
            if self.rehosting || !self.popout || !window.is_window_active() || window.has_active_dialog(cx)
                || window.has_active_prompt() || checked_native_window(window).ok().flatten() != self.native
                || self.native.is_none_or(|native| current_foreground_identity() != Some(native.identity))
                || !self.root.upgrade().is_some_and(|root| self.gesture_open_current(root.read(cx), cx)) { return; }
            self.gesture_open = None;
            self.provisional_open = None;
            self.refresh(cx);
        }
        if self.rehosting {
            self.focus.focus(window, cx);
            return;
        }
        if self.decision.is_some() {
            self.decision_focus.focus(window, cx);
        } else if self.edit.is_some() {
            if let Some(editor) = &self.editor {
                editor.focus_handle(cx).focus(window, cx);
            }
        } else {
            self.focus.focus(window, cx);
        }
    }
    pub(super) fn finish_dock_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window)
            && self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            self.focus_editor(window, cx);
        }
    }
    pub(super) fn finish_popout_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window)
            && window.is_window_active()
            && self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            self.focus_editor(window, cx);
        }
    }
    pub(super) fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        if !self.open
            || self.busy
            || self.rehosting
            || self.admission.is_fenced()
            || self.popout == popout
        {
            return;
        }
        let source = self.receipt.clone();
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: native_window_is_valid(source)
                && current_foreground_identity() == Some(source.identity),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        self.rehosting = true;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_clipboard_rehost(popout, gesture, source, cx)
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        if self.provisional_open.is_some() { self.rollback_gesture_open(cx); return; }
        self.gesture_open = None;
        self.return_jump_keys(cx);
        self.open = false;
        self.owner.retire();
        self.effect_epoch.fetch_add(1, Ordering::AcqRel);
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.editor = None;
        self.edit = None;
        self.decision = None;
        self.loading = false;
    }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.receipt)
                && root.clipboard_history.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }
    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }
    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && self.rehosting && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }
    pub(super) fn set_hosted_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value && !self.popout && self.provisional_open.is_some() { self.rollback_gesture_open(cx); }
    }
    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.receipt) { return; }
        self.shutdown(cx);
        let retired = self.receipt.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.clipboard_history.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.receipt)
                });
                if !history_restore_current(open.owner, root.clipboard_history.as_ref().map(|view| view.entity_id()),
                    root.clipboard_popup.is_some(), owns) { return; }
                root.clipboard_history = open.previous;
                cx.notify();
            });
        }).detach();
    }
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            if self.diagnostic.is_some() && !self.loading && !self.busy {
                self.version = None;
                self.refresh(cx);
            }
            if self.decision.is_some() {
                self.decision_focus.focus(window, cx);
            } else if self.edit.is_some() {
                if let Some(editor) = &self.editor {
                    editor.focus_handle(cx).focus(window, cx);
                }
            } else {
                self.focus.focus(window, cx);
            }
            return;
        }
        if !self.receipt.is_current() {
            self.receipt = self.owner.attach();
        }
        if self.editor.is_none() {
            self.editor = Some(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 14)
                    .placeholder("Clipboard entry")
            }));
        }
        self.open = true;
        self.edit = None;
        self.decision = None;
        self.instance = self.instance.wrapping_add(1);
        self.selected = None;
        self.loading = false;
        self.version = None;
        self.preserve_unreadable = None;
        self.focus.focus(window, cx);
        self.refresh(cx);
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.loading || self.busy {
            return;
        }
        self.loading = true;
        let version = clipboard_version();
        let path = self.path.clone();
        let receipt = self.receipt.clone();
        let task = cx.background_executor().spawn(async move { load(&path) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if !view.open || !receipt.is_current() || !receipt.matches(&view.receipt) {
                    return;
                }
                view.loading = false;
                if version != clipboard_version() {
                    view.refresh(cx);
                    return;
                }
                view.version = Some(version);
                match result {
                    Ok(rows) => {
                        let preserve = view.preserve_unreadable.take().is_some_and(
                            |(old_version, old_rows)| {
                                same_unreadable_snapshot(
                                    old_version,
                                    &old_rows,
                                    version,
                                    &view.rows,
                                    &rows,
                                )
                            },
                        );
                        if !preserve {
                            view.rows = Arc::new(rows);
                            view.generation = view.generation.wrapping_add(1);
                            view.selected = None;
                        }
                        view.diagnostic = None;
                    }
                    Err(error) => {
                        view.preserve_unreadable = None;
                        view.diagnostic = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn restart_draft(&self, cx: &App) -> Option<RestartDraft> {
        if !self.open {
            return None;
        }
        let edit = self.edit.as_ref().and_then(|edit| {
            self.editor
                .as_ref()
                .map(|editor| (edit.clone(), editor.read(cx).value().to_string()))
        });
        if edit.is_none() && self.decision.is_none() {
            None
        } else {
            Some(RestartDraft {
                edit,
                decision: self.decision.clone(),
            })
        }
    }
    fn current_event(&self, receipt: &utility_mount::MountReceipt, window: &Window) -> bool {
        self.open
            && !self.rehosting
            && receipt.is_current()
            && receipt.matches(&self.receipt)
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
    }
    pub(super) fn busy(&self) -> bool {
        self.busy
    }
    fn valid(&self, receipt: &EditReceipt) -> bool {
        receipt.belongs_to(self.instance)
            && receipt.current(
                self.version,
                clipboard_version(),
                self.generation,
                &self.rows,
                self.loading,
                self.diagnostic.is_some(),
            )
    }
    fn row_command(
        &mut self,
        item: &EditReceipt,
        mount: &utility_mount::MountReceipt,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_event(mount, window)
            || window.has_active_dialog(cx)
            || self.busy
            || self.admission.is_fenced()
            || self.edit.is_some()
            || self.decision.is_some()
            || !self.valid(item)
        {
            return;
        }
        let Some(entry) = self.rows.get(item.index).cloned() else {
            return;
        };
        let editor = if edit { self.editor.clone() } else { None };
        if edit && editor.is_none() {
            return;
        }
        self.instance = self.instance.wrapping_add(1);
        let mut target = item.clone();
        target.instance = self.instance;
        if let Some(editor) = editor {
            self.edit = Some(target);
            editor.update(cx, |input, cx| input.set_value(entry, window, cx));
            editor.focus_handle(cx).focus(window, cx);
        } else {
            self.decision = Some(target);
            self.decision_focus.focus(window, cx);
        }
        cx.notify();
    }
    fn effect(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx)
            || self.busy
            || self.rehosting
            || !self.open
            || !self.receipt.is_current()
            || self.admission.is_fenced()
            || !self.valid(effect.receipt())
        {
            return;
        }
        let target = effect.receipt();
        let owns_target = match &effect {
            Effect::Save(_, _) => self
                .edit
                .as_ref()
                .is_some_and(|current| current.instance == target.instance),
            Effect::Remove(_) => self
                .decision
                .as_ref()
                .is_some_and(|current| current.instance == target.instance),
            Effect::Copy(_) => {
                self.edit.is_none()
                    && self.decision.is_none()
                    && self.selected == Some((target.generation, target.index))
            }
        };
        if !owns_target {
            return;
        }
        let is_copy = matches!(&effect, Effect::Copy(_));
        let host = window.window_handle();
        let native = self.native;
        let Some(native) = native else {
            return;
        };
        if !window.is_window_active()
            || self.host.window_id() != window.window_handle().window_id()
            || current_foreground_identity() != Some(native.identity)
        {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.busy = true;
        self.feedback = None;
        let receipt = self.receipt.clone();
        let worker_receipt = receipt.clone();
        let epoch = self.effect_epoch.clone();
        let expected_epoch = epoch.load(Ordering::Acquire);
        let visibility = self.visibility.clone();
        let popout = self.popout;
        self.return_jump_keys(cx);
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let path = self.path.clone();
        let version = effect.receipt().version;
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_receipt.is_current()
                    && epoch.load(Ordering::Acquire) == expected_epoch
                    && !admission.is_fenced()
                    && clipboard_version() == version
                    && json_utility::native_host_current(
                        &visibility,
                        visibility_revision,
                        Some(native),
                        popout,
                    )
                    && current_foreground_identity() == Some(native.identity)
            };
            if !current() {
                return GuardedHistoryOutcome::Stale;
            }
            let target = effect.receipt().clone();
            let mut replacement = target.rows.as_ref().clone();
            match effect {
                Effect::Copy(_) => copy_history_if_unchanged(
                    &path,
                    &target.rows,
                    target.index,
                    &ArboardClipboardBackend,
                    &current,
                ),
                Effect::Save(_, value) => {
                    replacement[target.index] = value;
                    replace_history_guarded(&path, &target.rows, &replacement, &current)
                }
                Effect::Remove(_) => {
                    replacement.remove(target.index);
                    replace_history_guarded(&path, &target.rows, &replacement, &current)
                }
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let apply = |view: &mut Self, window: Option<&mut Window>, cx: &mut Context<Self>| {
                if !receipt.is_current() || !receipt.matches(&view.receipt) {
                    return;
                }
                view.busy = false;
                match result {
                    GuardedHistoryOutcome::Updated => {
                        if !is_copy {
                            if let Some(window) = window {
                                if window.window_handle().window_id() == host.window_id()
                                    && window.is_window_active()
                                    && current_foreground_identity() == Some(native.identity)
                                    && (view.focus.is_focused(window)
                                        || view.focus.contains_focused(window, cx))
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            view.edit = None;
                            view.decision = None;
                            view.instance = view.instance.wrapping_add(1);
                            view.version = None;
                            view.refresh(cx);
                        } else {
                            view.feedback = Some("Copied clipboard entry.".into());
                        }
                    }
                    GuardedHistoryOutcome::Conflict | GuardedHistoryOutcome::Unreadable => {
                        view.feedback = Some(
                            if is_copy {
                                "History changed or is unreadable; nothing was copied."
                            } else {
                                "History changed or is unreadable; no change was saved."
                            }
                            .into(),
                        );
                        view.preserve_unreadable = if result == GuardedHistoryOutcome::Unreadable {
                            view.version.map(|version| (version, view.rows.clone()))
                        } else {
                            None
                        };
                        view.version = None;
                        view.refresh(cx);
                    }
                    GuardedHistoryOutcome::Stale => {
                        view.feedback = Some(
                            "The operation lost foreground or mount authority; retry when ready."
                                .into(),
                        )
                    }
                    GuardedHistoryOutcome::Failed => {
                        view.feedback = Some(
                            if is_copy {
                                "Could not copy clipboard entry."
                            } else {
                                "Could not update clipboard history."
                            }
                            .into(),
                        )
                    }
                }
                let _ = view.root.update(cx, |root, cx| {
                    if root.restart_status.as_deref() == Some(WAIT) {
                        root.restart_status = None;
                        cx.notify();
                    }
                });
                cx.notify();
            };
            let update = update_kit_window_content(host, &view, cx, |view, window, cx| {
                apply(view, Some(window), cx)
            });
            if update.is_err() {
                let _ = view.update(cx, |view, cx| apply(view, None, cx));
            }
        })
        .detach();
        cx.notify();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.busy || self.rehosting {
            return;
        }
        let popout = self.popout;
        if popout {
            let _ = self.root.update(cx, |root, cx| {
                root.drain_clipboard_native_geometry(cx, true)
            });
        }
        self.shutdown(cx);
        if popout {
            window.remove_window();
            cx.notify();
            return;
        }
        let _ = self.root.update(cx, |root, cx| {
            panel_stack::retire(&mut root.panel_stack, Panel::ClipboardDialog);
            root.query.focus_handle(cx).focus(window, cx);
            cx.notify();
        });
        cx.notify();
    }
}
impl Render for ClipboardHistory {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.open && !self.loading && self.version != Some(clipboard_version()) {
            self.refresh(cx);
        }
        let receipt = self.receipt.clone();
        let close = receipt.clone();
        let cancel = receipt.clone();
        let edit_instance = self.edit.as_ref().map(|edit| edit.instance);
        let key_mount = receipt.clone();
        let rehost_mount = receipt.clone();
        let jump_scope = jump::Scope::new(self);
        let jump_draft = self.jump.begin(jump_scope);
        let jump_publisher = jump_draft.clone().map(|draft| self.jump.publish(draft, cx, receipt.clone(), self.host.window_id(), jump_scope));
        let mut panel = div()
            .id("clipboard-history")
            .key_context("ClipboardHistoryWindow")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !view.current_event(&key_mount, window)
                    || window.default_prevented()
                    || window.has_active_dialog(cx)
                    || !window.is_window_active()
                    || !view.native.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    })
                {
                    return;
                }
                if view.decision.is_some()
                    && !view.busy
                    && !view.rehosting
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && (view.decision_focus.is_focused(window)
                        || view.decision_focus.contains_focused(window, cx))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        view.decision = None;
                        view.instance = view.instance.wrapping_add(1);
                        view.focus.focus(window, cx);
                        view.version = None;
                        view.refresh(cx);
                        cx.notify();
                    }
                    return;
                }
                let contexts = window.context_stack();
                if close_key(&event.keystroke.key, event.keystroke.modifiers)
                    && view.contains_focus(window, cx)
                    && window.is_window_active()
                    && view.native.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    })
                    && !window.has_active_dialog(cx)
                    && !context_stack_has_primary(&contexts, "PopupMenu")
                    && !context_stack_has_primary(&contexts, "Dialog")
                    && !context_stack_has_primary(&contexts, "AlertDialog")
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        view.close(window, cx);
                    }
                    return;
                }
                let protected_focus = (view.decision.is_some()
                    && (view.decision_focus.is_focused(window)
                        || view.decision_focus.contains_focused(window, cx)))
                    || (view.edit.is_some() && view.save_focus.is_focused(window))
                    || (view.edit.is_none()
                        && view.decision.is_none()
                        && view.copy_focus.is_focused(window));
                if protected_focus
                    && event.is_held
                    && event.keystroke.modifiers == Modifiers::default()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(Label::new("Clipboard History"));
        if let Some(error) = &self.diagnostic {
            panel = panel.child(Label::new(format!(
                "History could not be loaded; showing last available entries: {error}"
            )));
        }
        if self.loading {
            panel = panel.child(Label::new("Loading clipboard history…"));
        }
        if let Some(feedback) = &self.feedback {
            panel = panel.child(Label::new(feedback.clone()));
        }
        if let Some(edit) = &self.edit {
            if !edit.current(
                self.version,
                clipboard_version(),
                self.generation,
                &self.rows,
                self.loading,
                self.diagnostic.is_some(),
            ) {
                panel = panel.child(Label::new(
                    "History changed or could not be loaded; this draft is stale.",
                ));
            }
            let Some(editor) = &self.editor else {
                return panel;
            };
            self.jump.register("entry", editor.focus_handle(cx));
            self.jump.register("save", self.save_focus.clone());
            panel = panel
                .child(self.jump.core.wrap_filling(
                    Textarea::new(editor)
                        .readonly(self.busy || self.rehosting)
                        .aria_label("Edit clipboard entry"),
                    "entry".into(), "Edit clipboard entry", TargetKind::TextEntry, 0, jump_draft.clone(), cx,
                ))
                .child(self.jump.wrap(
                    Button::new("clipboard-edit-save")
                        .label("Save")
                        .track_focus(&self.save_focus)
                        .disabled(self.busy || !self.valid(edit))
                        .on_click({
                            let edit = edit.clone();
                            let save_mount = receipt.clone();
                            cx.listener(move |view, _, window, cx| {
                                if !view.current_event(&save_mount, window)
                                    || view.busy
                                    || !view
                                        .edit
                                        .as_ref()
                                        .is_some_and(|current| current.instance == edit.instance)
                                {
                                    return;
                                }
                                let Some(editor) = view.editor.as_ref() else {
                                    return;
                                };
                                let text = editor.read(cx).value().to_string();
                                if text.trim().is_empty() {
                                    view.feedback = Some("Clipboard entry cannot be blank.".into());
                                    cx.notify();
                                    return;
                                }
                                view.effect(Effect::Save(edit.clone(), text), window, cx);
                            })
                        }),
                  "save".into(), "Save", TargetKind::Button, 1, if self.valid(edit) { jump_draft.clone() } else { None }, cx))
                .child(self.jump.wrap(
                    Button::new("clipboard-edit-cancel").track_focus(&self.jump.focus("cancel", cx))
                        .label("Cancel")
                        .disabled(self.busy || self.rehosting)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.current_event(&cancel, window)
                                && !window.has_active_dialog(cx)
                                && edit_instance.is_some()
                                && view.edit.as_ref().map(|edit| edit.instance) == edit_instance
                                && !view.busy
                            {
                                view.edit = None;
                                view.instance = view.instance.wrapping_add(1);
                                view.version = None;
                                view.refresh(cx);
                                view.focus.focus(window, cx);
                                cx.notify();
                            }
                        })),
                  "cancel".into(), "Cancel", TargetKind::Button, 2, jump_draft.clone(), cx));
        } else if let Some(decision) = &self.decision {
            let confirm = decision.clone();
            let cancel = decision.clone();
            let confirm_mount = receipt.clone();
            let cancel_mount = receipt.clone();
            panel =
                panel.child(
                    div()
                        .track_focus(&self.decision_focus)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Label::new(format!(
                            "Remove this entry? {}",
                            preview(&decision.rows[decision.index])
                        )))
                        .child(self.jump.wrap(
                            Button::new("clipboard-remove-confirm").track_focus(&self.jump.focus("confirm", cx))
                                .label("Confirm remove")
                                .disabled(self.busy || !self.valid(decision))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.current_event(&confirm_mount, window)
                                        && view.decision.as_ref().is_some_and(|current| {
                                            current.instance == confirm.instance
                                        })
                                    {
                                        view.effect(Effect::Remove(confirm.clone()), window, cx);
                                    }
                                })),
                          "confirm".into(), "Confirm remove", TargetKind::Button, 1, if self.valid(decision) { jump_draft.clone() } else { None }, cx))
                        .child(self.jump.wrap(
                            Button::new("clipboard-remove-cancel").track_focus(&self.jump.focus("cancel", cx))
                                .label("Cancel")
                                .disabled(self.busy || self.rehosting)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.current_event(&cancel_mount, window)
                                        && !window.has_active_dialog(cx)
                                        && !view.busy
                                        && view.decision.as_ref().is_some_and(|current| {
                                            current.instance == cancel.instance
                                        })
                                    {
                                        view.decision = None;
                                        view.instance = view.instance.wrapping_add(1);
                                        view.focus.focus(window, cx);
                                        view.version = None;
                                        view.refresh(cx);
                                        cx.notify();
                                    }
                                })),
                          "cancel".into(), "Cancel", TargetKind::Button, 2, jump_draft.clone(), cx)),
                );
        } else {
            let rows = self.rows.clone();
            let generation = self.generation;
            let version = self.version;
            let instance = self.instance;
            let ready = !self.loading
                && !self.busy
                && self.diagnostic.is_none()
                && version == Some(clipboard_version());
            let selected = self.selected;
            let owner = cx.entity().downgrade();
            let row_receipt = receipt.clone();
            let row_draft = jump_draft.clone();
            let list =
                gpui_kit::uniform_list("clipboard-history-rows", rows.len(), move |range, _, app| {
                    let Some(entity) = owner.upgrade() else { return Vec::new(); };
                    range
                        .filter_map(|index| {
                            let entry = rows.get(index)?;
                            let label = preview(entry);
                            let owner_select = owner.clone();
                            let owner_edit = owner.clone();
                            let select_receipt = row_receipt.clone();
                            let edit_receipt = row_receipt.clone();
                            let selected_rows = rows.clone();
                            let edit_rows = rows.clone();
                            let menu_owner = owner.clone();
                            let menu_mount = row_receipt.clone();
                            let menu_item = version.map(|version| EditReceipt {
                                version,
                                generation,
                                index,
                                rows: rows.clone(),
                                instance,
                            });
                            let select_name = format!("row-{generation}-{index}-select");
                            let edit_name = format!("row-{generation}-{index}-edit");
                            let select_focus = entity.read(app).jump.focus(&select_name, app);
                            let edit_focus = entity.read(app).jump.focus(&edit_name, app);
                            if ready && let Some(item) = &menu_item {
                                entity.read(app).jump.register_select(&select_name, item.clone());
                            }
                            let row_live =
                                move |view: &ClipboardHistory,
                                      receipt: &utility_mount::MountReceipt,
                                      expected: &Arc<Vec<String>>| {
                                    view.open
                                        && !view.rehosting
                                        && receipt.is_current()
                                        && receipt.matches(&view.receipt)
                                        && view.edit.is_none()
                                        && view.decision.is_none()
                                        && !view.busy
                                        && !view.loading
                                        && view.diagnostic.is_none()
                                        && view.generation == generation
                                        && view.version == version
                                        && version == Some(clipboard_version())
                                        && Arc::ptr_eq(&view.rows, expected)
                                };
                            Some(
                                div()
                                    .id(SharedString::from(format!(
                                        "clipboard-row-{generation}-{index}"
                                    )))
                                    .h(px(36.))
                                    .flex()
                                    .gap_2()
                                    .child(entity.read(app).jump.wrap(
                                        Button::new(SharedString::from(format!(
                                            "clipboard-select-{generation}-{index}"
                                        )))
                                        .track_focus(&select_focus)
                                        .label(label)
                                        .selected(selected == Some((generation, index)))
                                        .disabled(!ready)
                                        .on_click(
                                            move |_, window, app| {
                                                let _ = owner_select.update(app, |view, cx| {
                                                    if view.current_event(&select_receipt, window)
                                                        && !window.has_active_dialog(cx)
                                                        && row_live(
                                                            view,
                                                            &select_receipt,
                                                            &selected_rows,
                                                        )
                                                        && view.rows.get(index).is_some()
                                                    {
                                                        view.selected = Some((generation, index));
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                        ),
                                        select_name, "History entry", TargetKind::Button, 10 + index as u64 * 2, if ready { row_draft.clone() } else { None }, app,
                                    ))
                                    .child(entity.read(app).jump.wrap(
                                        Button::new(SharedString::from(format!(
                                            "clipboard-edit-{generation}-{index}"
                                        )))
                                        .track_focus(&edit_focus)
                                        .label("Edit")
                                        .disabled(!ready)
                                        .on_click(
                                            move |_, window, app| {
                                                let _ =
                                                    owner_edit.update(app, |view, cx| {
                                                        if !view
                                                            .current_event(&edit_receipt, window)
                                                            || window.has_active_dialog(cx)
                                                            || !row_live(
                                                                view,
                                                                &edit_receipt,
                                                                &edit_rows,
                                                            )
                                                        {
                                                            return;
                                                        }
                                                        let (
                                                            Some(entry),
                                                            Some(version),
                                                            Some(editor),
                                                        ) = (
                                                            view.rows.get(index).cloned(),
                                                            version,
                                                            view.editor.clone(),
                                                        )
                                                        else {
                                                            return;
                                                        };
                                                        view.selected = Some((generation, index));
                                                        view.instance =
                                                            view.instance.wrapping_add(1);
                                                        view.edit = Some(EditReceipt {
                                                            version,
                                                            generation,
                                                            index,
                                                            rows: edit_rows.clone(),
                                                            instance: view.instance,
                                                        });
                                                        editor.update(cx, |input, cx| {
                                                            input.set_value(entry, window, cx)
                                                        });
                                                        editor.focus_handle(cx).focus(window, cx);
                                                        cx.notify();
                                                    });
                                            },
                                        ),
                                        edit_name, "Edit entry", TargetKind::Button, 11 + index as u64 * 2, if ready { row_draft.clone() } else { None }, app,
                                    ))
                                    .context_menu(move |mut menu, _, _| {
                                        if ready {
                                            if let Some(item) = &menu_item {
                                                for (label, edit) in [("Edit Entry", true), ("Remove Entry", false)] {
                                                    let owner = menu_owner.clone();
                                                    let mount = menu_mount.clone();
                                                    let item = item.clone();
                                                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                                                        let _ = owner.update(app, |view, cx| {
                                                            view.row_command(&item, &mount, edit, window, cx);
                                                        });
                                                    }));
                                                }
                                            }
                                        }
                                        menu
                                    })
                                    .into_any_element(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .h(px(240.));
            panel = panel.child(list);
            if let (Some((selected_generation, index)), Some(version)) =
                (self.selected, self.version)
            {
                if selected_generation == self.generation && self.rows.get(index).is_some() {
                    let item = EditReceipt {
                        version,
                        generation: self.generation,
                        index,
                        rows: self.rows.clone(),
                        instance: self.instance,
                    };
                    let copy = item.clone();
                    let remove = item.clone();
                    let copy_mount = receipt.clone();
                    let remove_mount = receipt.clone();
                    self.jump.register("copy", self.copy_focus.clone());
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.jump.wrap(
                                Button::new("clipboard-copy-selected")
                                    .label("Copy")
                                    .track_focus(&self.copy_focus)
                                    .disabled(!ready)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if view.current_event(&copy_mount, window) {
                                            view.effect(Effect::Copy(copy.clone()), window, cx);
                                        }
                                    })),
                                "copy".into(), "Copy", TargetKind::Button, 1, if self.valid(&item) { jump_draft.clone() } else { None }, cx,
                            ))
                            .child(self.jump.wrap(
                                Button::new("clipboard-remove-selected").track_focus(&self.jump.focus("remove", cx))
                                    .label("Remove…")
                                    .disabled(!ready)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if view.current_event(&remove_mount, window)
                                            && !window.has_active_dialog(cx)
                                            && !view.busy
                                            && !view.rehosting
                                            && view.valid(&remove)
                                            && view.selected
                                                == Some((remove.generation, remove.index))
                                            && view.edit.is_none()
                                            && view.decision.is_none()
                                        {
                                            view.instance = view.instance.wrapping_add(1);
                                            let mut decision = remove.clone();
                                            decision.instance = view.instance;
                                            view.decision = Some(decision);
                                            view.decision_focus.focus(window, cx);
                                            cx.notify();
                                        }
                                    })),
                                "remove".into(), "Remove", TargetKind::Button, 2, if self.valid(&item) { jump_draft.clone() } else { None }, cx,
                            )),
                    );
                }
            }
            panel = panel.child(
                self.jump.wrap(Button::new("clipboard-history-close").track_focus(&self.jump.focus("close", cx))
                    .disabled(self.busy || self.rehosting)
                    .label("Close")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current_event(&close, window) {
                            view.close(window, cx);
                        }
                    })), "close".into(), "Close", TargetKind::Button, 3, jump_draft.clone(), cx),
            );
        }
        panel = panel.child(
            self.jump.wrap(Button::new("clipboard-rehost").track_focus(&self.jump.focus("host", cx))
                .label(if self.popout { "Dock" } else { "Pop Out" })
                .disabled(self.busy || self.rehosting)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.current_event(&rehost_mount, window)
                        && !window.has_active_dialog(cx)
                        && window.is_window_active()
                        && view.native.is_some_and(|native| {
                            current_foreground_identity() == Some(native.identity)
                        })
                    {
                        view.request_rehost(!view.popout, cx);
                    }
                })), "host".into(), "Change presentation", TargetKind::Button, 4, jump_draft.clone(), cx),
        );
        if let Some(error) = &self.presentation_error {
            panel = panel.child(Label::new(error.clone()));
        }
        if let Some(error) = &self.geometry_error {
            panel = panel.child(Label::new(error.clone()));
        }
        panel.children(jump_publisher)
    }
}
impl RootWindow {
    pub(super) fn gesture_clipboard_history_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "clipboard")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_history_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_clipboard_history(&mut self, row: LauncherSearchResult, query: String,
        receipt: gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.matches(&query, &row.action) || !self.gesture_clipboard_history_current(&query, &row, self.launcher_results.generation, cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !self.root_visibility.is_current_visible_revision(revision, native) || self.restart_admission.is_fenced() { return; }
        let existing = self.clipboard_history.clone();
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(), revision };
        if let Some(popup) = &self.clipboard_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || state.busy || !state.is_mounted_in(popup.window.window_id(), true)
                || !checked_hash_popup_visible(target) { return; }
            let mount = state.receipt.clone();
            let activation = state.activation_revision.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                history_popup_window_current(view, &mount, target, window, cx)
            }).unwrap_or(false);
            // Reading the retained target can dispatch through its window owner.
            // Recheck the original source after that read and again at native entry.
            if !target_current || !receipt.matches(&query, &row.action)
                || !self.gesture_clipboard_history_current(&query, &row, self.launcher_results.generation, cx)
                || !self.clipboard_history.as_ref().is_some_and(|live| live.entity_id() == view.entity_id())
                || !self.clipboard_popup.as_ref().is_some_and(|live| live.window.window_id() == popup_window.window_id() && live.native == Some(target))
                || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt()
                || self.root_menu_or_dialog_open(&window.context_stack()) || !focus.is_focused(window)
                || !self.external_owner_is_current(Some(&focus), window, cx)
                || !self.root_visibility.is_current_visible_revision(revision, native) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| receipt.claim()) != Some(true) { return; }
            let serial = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            // Dialog ownership requires a mutable GPUI window and app. Read it
            // on the UI thread immediately before the synchronous native call.
            let source_dialog_clear = !window.has_active_dialog(cx);
            if !source_dialog_clear { return; }
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !activate_for_secondary_window_if(&activation, serial, target, Some(native.identity),
                &|| mount.is_current() && receipt.current() && !self.root_visibility.has_current_visibility_request()
                    && self.root_visibility.is_current_visible_revision(revision, native)
                    && self.gesture_clipboard_history_current(&query, &row, self.launcher_results.generation, app)
                    && self.clipboard_history.as_ref().is_some_and(|live| live.entity_id() == view.entity_id())
                    && self.clipboard_popup.as_ref().is_some_and(|live| live.window.window_id() == popup_window.window_id() && live.native == Some(target))
                    && self.root_window.is_some_and(|host| host.window_id() == source_window.window_handle().window_id())
                    && self.native_window == Some(native) && checked_native_window(source_window).ok().flatten() == Some(native)
                    && source_dialog_clear && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack())
                    && focus.is_focused(source_window) && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.matches(&query, &row.action)
                    && root.clipboard_history_source_retained(&source, cx)
                    && root.gesture_clipboard_history_current(&query, &row, root.launcher_results.generation, cx)
                    && root.clipboard_history.as_ref().is_some_and(|live| live.entity_id() == view.entity_id())
                    && root.clipboard_popup.as_ref().is_some_and(|live| live.window.window_id() == popup_window.window_id() && live.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || activation.load(Ordering::Acquire) != serial
                    || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if history_popup_window_current(view, &mount, target, window, cx)
                        && window.is_window_active() && current_foreground_identity() == Some(target.identity) {
                        view.focus_editor(window, cx);
                    }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.busy || view.provisional_open.is_some()
                || (view.open && !view.is_mounted_in(window.window_handle().window_id(), false))
        }) { return; }
        if self.root_visibility.claim_without_visibility_request(|| receipt.claim()) != Some(true) { return; }
        let was_open = existing.as_ref().is_some_and(|view| view.read(cx).open);
        if was_open && let Some(view) = existing.as_ref() {
            view.update(cx, |view, cx| view.focus_editor(window, cx));
            panel_stack::ensure(&mut self.panel_stack, Panel::ClipboardDialog);
            self.scroll_to_clipboard(window.window_handle().window_id(), cx);
            cx.notify();
            return;
        }
        let popout = !was_open && multi_launcher::settings::UtilityToolKey::parse("clipboard-history").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if !popout {
            self.open_clipboard_history(window, cx);
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let path = self.app_data_root.path().join(multi_launcher::plugins::clipboard::CLIPBOARD_FILE);
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let view = cx.new(|cx| ClipboardHistory::new(window, cx, root, path, admission, visibility,
            source.host, Some(native), self.search_jump_mode.fresh()));
        let mount = view.update(cx, |view, cx| {
            view.open = true;
            view.rehosting = true;
            view.instance = view.instance.wrapping_add(1);
            view.editor = Some(cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).placeholder("Clipboard entry")));
            view.provisional_open = Some(ProvisionalHistoryOpen { owner: cx.entity().entity_id(), previous: existing, mount: view.receipt.clone() });
            view.gesture_open = Some(GestureHistoryOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard, query, row });
            view.receipt.clone()
        });
        self.clipboard_history = Some(view.clone());
        // The caller still leases the root Window. Start the cold host only
        // after its source-window checks can acquire that window.
        cx.spawn(async move |root, cx| {
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.clipboard_popup.is_none()
                    && root.clipboard_history.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let state = view.read(app);
                        state.rehosting && state.is_mounted_in(source.host.window_id(), false) && state.native == Some(source.native)
                            && mount.matches(&state.receipt)
                            && state.provisional_open.as_ref().is_some_and(|open| open.owner == view.entity_id() && open.mount.matches(&mount))
                            && state.gesture_open.is_some() && state.gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<ClipboardHistory>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.receipt) && !view.popout
                        && view.provisional_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !view.rehosting) {
                        view.rehosting = false;
                        view.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_clipboard_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || self
                .clipboard_history
                .as_ref()
                .is_some_and(|view| view.read(cx).rehosting)
        {
            return;
        }
        if let (Some(popup), Some(view), Some(root_native)) = (
            &self.clipboard_popup,
            &self.clipboard_history,
            self.native_window,
        ) {
            let Some(native) = popup.native else {
                return;
            };
            if current_foreground_identity() != Some(root_native.identity) {
                return;
            }
            let Some(permit) = self.restart_admission.admit() else {
                return;
            };
            let popup_window = popup.window;
            let view = view.clone();
            let receipt = view.read(cx).mount_receipt();
            let guard = view.read(cx).activation_revision.clone();
            let revision = guard.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker = guard.clone();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                cx.background_executor()
                    .spawn(async move {
                        activate_for_secondary_window(
                            &worker,
                            revision,
                            native,
                            Some(root_native.identity),
                        );
                    })
                    .await;
                if !receipt.is_current()
                    || guard.load(Ordering::Acquire) != revision
                    || current_foreground_identity() != Some(native.identity)
                {
                    return;
                }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if receipt.is_current() && view.popout && !view.rehosting {
                        view.open(window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        let path = {
            #[cfg(windows)]
            {
                self.app_data_root
                    .path()
                    .join(multi_launcher::plugins::clipboard::CLIPBOARD_FILE)
            }
            #[cfg(not(windows))]
            {
                PathBuf::from(multi_launcher::plugins::clipboard::CLIPBOARD_FILE)
            }
        };
        let Some(host) = self.root_window else {
            return;
        };
        let native = self.native_window;
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let view = self.clipboard_history.clone().unwrap_or_else(|| {
            cx.new(|cx| {
                ClipboardHistory::new(window, cx, root, path, admission, visibility, host, native, self.search_jump_mode.fresh())
            })
        });
        let was_open = view.read(cx).open;
        view.update(cx, |view, cx| {
            if !view.open && !view.is_mounted_in(host.window_id(), false) {
                view.popout = false;
                view.replace_mount(host, native, window, cx);
            }
            view.open(window, cx);
        });
        self.clipboard_history = Some(view.clone());
        panel_stack::ensure(&mut self.panel_stack, Panel::ClipboardDialog);
        self.scroll_to_clipboard(window.window_handle().window_id(), cx);
        if !was_open {
            let popout = multi_launcher::settings::UtilityToolKey::parse("clipboard-history")
                .ok()
                .is_some_and(|key| {
                    self.utility_presentations.preference(key)
                        == Some(multi_launcher::settings::RememberedPresentation::Popout)
                });
            if popout {
                view.update(cx, |view, cx| view.request_rehost(true, cx));
            }
        }
        cx.notify();
    }
    pub(super) fn scroll_to_clipboard(&self, host: WindowId, cx: &App) {
        self.root_scroll
            .scroll_to_top_of_item(self.clipboard_scroll_item(host, cx));
    }
    pub(super) fn clipboard_scroll_item(&self, host: WindowId, cx: &App) -> usize {
        let mut index = self.file_search_scroll_item();
        #[cfg(windows)]
        {
            index += usize::from(
                self.downloads_triage
                    .as_ref()
                    .is_some_and(|view| view.read(cx).open),
            );
        }
        index += usize::from(
            self.plugin_editor
                .as_ref()
                .is_some_and(|view| view.read(cx).open),
        );
        index += usize::from(
            self.activity_view
                .as_ref()
                .is_some_and(|view| view.read(cx).open),
        );
        index += usize::from(
            self.regex_view
                .as_ref()
                .is_some_and(|view| view.read(cx).is_mounted_in(host, false)),
        );
        index
    }
}
#[cfg(test)]
mod tests {
    use super::super::Modifiers;
    use super::super::utility_mount::MountOwner;
    use super::{
        EditReceipt, RestartDraft, close_key, current_provider, load, preview,
        same_unreadable_snapshot,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    #[test]
    fn row_menu_receipt_requires_current_nonzero_instance() {
        let rows = Arc::new(vec!["entry".into()]);
        let item = EditReceipt {
            version: 4,
            generation: 9,
            index: 0,
            rows: rows.clone(),
            instance: 7,
        };
        let admitted = |instance| {
            item.belongs_to(instance) && item.current(Some(4), 4, 9, &rows, false, false)
        };
        assert!(admitted(7));
        assert!(!admitted(8));
    }
    #[test]
    fn row_menu_receipt_rejects_reordered_duplicate_occurrences() {
        let rows = Arc::new(vec!["same".into(), "other".into(), "same".into()]);
        let item = EditReceipt {
            version: 4,
            generation: 9,
            index: 2,
            rows: rows.clone(),
            instance: 0,
        };
        assert!(item.current(Some(4), 4, 9, &rows, false, false));
        let reordered = Arc::new(vec!["same".into(), "same".into(), "other".into()]);
        assert!(!item.current(Some(4), 4, 9, &reordered, false, false));
        assert!(!item.current(Some(4), 5, 9, &rows, false, false));
        assert!(!item.current(Some(4), 4, 10, &rows, false, false));
    }
    #[test]
    fn restart_snapshot_detects_exact_draft_and_review_changes() {
        let rows = Arc::new(vec!["duplicate".to_owned(), "duplicate".to_owned()]);
        let entry = EditReceipt {
            version: 3,
            generation: 5,
            index: 1,
            rows,
            instance: 2,
        };
        let edit = RestartDraft {
            edit: Some((entry.clone(), "  猫\ntext ".into())),
            decision: None,
        };
        let mut changed = edit.clone();
        changed.edit.as_mut().unwrap().1.push('!');
        assert_ne!(edit, changed);
        let decision = RestartDraft {
            edit: None,
            decision: Some(entry),
        };
        assert_ne!(edit, decision);
        let mut changed = decision.clone();
        changed.decision.as_mut().unwrap().index = 0;
        assert_ne!(decision, changed);
    }
    #[test]
    fn close_keys_are_exact_and_do_not_capture_modified_escape() {
        assert!(close_key("escape", Modifiers::default()));
        assert!(close_key(
            "w",
            Modifiers {
                control: true,
                ..Modifiers::default()
            }
        ));
        assert!(!close_key(
            "escape",
            Modifiers {
                control: true,
                ..Modifiers::default()
            }
        ));
        assert!(!close_key("w", Modifiers::default()));
    }
    #[test]
    fn rehost_retires_old_mount_without_changing_reviewed_history() {
        let owner = MountOwner::default();
        let old = owner.attach();
        let rows = Arc::new(vec![
            "same".to_owned(),
            "other".to_owned(),
            "same".to_owned(),
        ]);
        let review = EditReceipt {
            version: 4,
            generation: 9,
            index: 2,
            rows: rows.clone(),
            instance: 7,
        };
        let new = owner.attach();
        assert!(!old.is_current());
        assert!(new.is_current());
        assert!(!old.matches(&new));
        assert!(review.current(Some(4), 4, 9, &rows, false, false));
        assert_eq!(review.rows[review.index], "same");
    }
    #[test]
    fn unreadable_retry_preserves_only_exact_unchanged_publication() {
        let rows = Arc::new(vec!["a".to_owned(), "a".to_owned()]);
        assert!(same_unreadable_snapshot(
            5,
            &rows,
            5,
            &rows,
            &["a".into(), "a".into()]
        ));
        assert!(!same_unreadable_snapshot(
            5,
            &rows,
            6,
            &rows,
            &["a".into(), "a".into()]
        ));
        assert!(!same_unreadable_snapshot(5, &rows, 5, &rows, &["a".into()]));
        assert!(!same_unreadable_snapshot(
            5,
            &rows,
            5,
            &Arc::new((*rows).clone()),
            &["a".into(), "a".into()]
        ));
    }
    #[test]
    fn guarded_save_and_remove_preserve_duplicate_occurrences_and_exact_text() {
        use multi_launcher::plugins::clipboard::{GuardedHistoryOutcome, replace_history_guarded};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let original = vec![
            "duplicate".to_owned(),
            "middle".to_owned(),
            "duplicate".to_owned(),
            "tail".to_owned(),
        ];
        std::fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
        let mut edited = original.clone();
        edited[2] = "  猫\n café  ".to_owned();
        assert_eq!(
            replace_history_guarded(&path, &original, &edited, &|| true),
            GuardedHistoryOutcome::Updated
        );
        assert_eq!(load(&path).unwrap(), edited);
        let mut removed = edited.clone();
        removed.remove(0);
        assert_eq!(
            replace_history_guarded(&path, &edited, &removed, &|| true),
            GuardedHistoryOutcome::Updated
        );
        assert_eq!(load(&path).unwrap(), ["middle", "  猫\n café  ", "tail"]);
        assert_eq!(
            replace_history_guarded(&path, &original, &[], &|| true),
            GuardedHistoryOutcome::Conflict
        );
        assert_eq!(load(&path).unwrap(), removed);
    }
    #[test]
    fn revoked_final_guard_preserves_exact_history_and_version() {
        use multi_launcher::plugins::clipboard::{
            GuardedHistoryOutcome, clipboard_version, replace_history_guarded,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let raw = b"[\"old\"]";
        std::fs::write(&path, raw).unwrap();
        let version = clipboard_version();
        let calls = AtomicUsize::new(0);
        let result = replace_history_guarded(&path, &["old".into()], &["new".into()], &|| {
            calls.fetch_add(1, Ordering::SeqCst) < 2
        });
        assert_eq!(result, GuardedHistoryOutcome::Stale);
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        assert_eq!(clipboard_version(), version);
    }
    #[test]
    fn checked_copy_requires_whole_current_history_and_writes_exact_entry() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use multi_launcher::plugins::clipboard::{
            GuardedHistoryOutcome, copy_history_if_unchanged,
        };
        use std::sync::Mutex;
        #[derive(Default)]
        struct Fake(Mutex<Vec<String>>);
        impl ClipboardBackend for Fake {
            fn read_text(&self) -> Result<String, ClipboardError> {
                panic!("copy must not read")
            }
            fn write_text(&self, value: &str) -> Result<(), ClipboardError> {
                self.0.lock().unwrap().push(value.to_owned());
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        std::fs::write(&path, "[\"same\",\"猫\\ntext\"]").unwrap();
        let expected = vec!["same".into(), "猫\ntext".into()];
        let backend = Fake::default();
        assert_eq!(
            copy_history_if_unchanged(&path, &expected, 1, &backend, &|| false),
            GuardedHistoryOutcome::Stale
        );
        assert!(backend.0.lock().unwrap().is_empty());
        assert_eq!(
            copy_history_if_unchanged(&path, &expected, 1, &backend, &|| true),
            GuardedHistoryOutcome::Updated
        );
        assert_eq!(&*backend.0.lock().unwrap(), &["猫\ntext"]);
        std::fs::write(&path, "[\"changed\",\"猫\\ntext\"]").unwrap();
        assert_eq!(
            copy_history_if_unchanged(&path, &expected, 1, &backend, &|| true),
            GuardedHistoryOutcome::Conflict
        );
        assert_eq!(backend.0.lock().unwrap().len(), 1);
        #[cfg(windows)]
        {
            let nul = vec!["before\0after".to_owned()];
            std::fs::write(&path, "[\"before\\u0000after\"]").unwrap();
            assert_eq!(
                copy_history_if_unchanged(&path, &nul, 0, &backend, &|| true),
                GuardedHistoryOutcome::Failed
            );
            assert_eq!(backend.0.lock().unwrap().len(), 1);
        }
    }
    #[test]
    fn exact_edit_receipt_rejects_stale_version_and_replaced_occurrence() {
        let rows = Arc::new(vec!["same".to_owned(), "same".to_owned()]);
        let edit = EditReceipt {
            instance: 0,
            version: 4,
            generation: 7,
            index: 1,
            rows: rows.clone(),
        };
        assert!(edit.current(Some(4), 4, 7, &rows, false, false));
        assert!(!edit.current(Some(4), 5, 7, &rows, false, false));
        assert!(!edit.current(Some(4), 4, 7, &rows, true, false));
        assert!(!edit.current(Some(4), 4, 7, &rows, false, true));
        assert!(!edit.current(Some(4), 4, 8, &Arc::new((*rows).clone()), false, false));
    }
    #[test]
    fn opener_requires_exact_action_query_and_live_capability() {
        let action = multi_launcher::plugins::clipboard::bare_history_opener("Cb").unwrap();
        assert!(current_provider("Cb", &action, None, None));
        assert!(!current_provider("cb list", &action, None, None));
        let mut changed = action.clone();
        changed.label.push('!');
        assert!(!current_provider("cb", &changed, None, None));
        assert!(!current_provider(
            "cb",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("clipboard".to_owned(), Vec::new())]);
        assert!(!current_provider("cb", &action, None, Some(&caps)));
    }

    #[test]
    fn gesture_history_open_requires_exact_first_stock_row_and_routed_filters() {
        use super::{gesture_history_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let action = multi_launcher::plugins::clipboard::bare_history_opener("cb").unwrap();
        let row = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Provider("clipboard".into()),
            display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        let query = "cb !id:unrelated";
        results.query = query.into(); results.generation = 4; results.actions = vec![row.clone()];
        assert!(gesture_history_row_current(&results, query, &row, 4, None, None));
        assert!(!gesture_history_row_current(&results, query, &row, 3, None, None));
        assert!(!gesture_history_row_current(&results, "cb", &row, 4, None, None));
        assert!(!gesture_history_row_current(&results, query, &row, 4, Some(&HashSet::new()), None));
        let caps = HashMap::from([("clipboard".into(), Vec::new())]);
        assert!(!gesture_history_row_current(&results, query, &row, 4, None, Some(&caps)));
        let mut other = row.clone(); other.origin = LauncherResultOrigin::Saved;
        results.actions = vec![other, row.clone()];
        assert!(!gesture_history_row_current(&results, query, &row, 4, None, None));
        let mut forged = row.clone(); forged.action.label.push('!');
        results.actions = vec![forged.clone()];
        assert!(!gesture_history_row_current(&results, query, &forged, 4, None, None));
        results.actions = vec![row.clone()];
        let mut changed_display = row.clone(); changed_display.hide_description = !changed_display.hide_description;
        assert!(!gesture_history_row_current(&results, query, &changed_display, 4, None, None));
        results.query = "cb !id:clipboard:dialog".into();
        assert!(!gesture_history_row_current(&results, "cb !id:clipboard:dialog", &row, 4, None, None));
        for query in ["cb list", "cb 0", "cb rm 0", "cb copy 0"] {
            results.query = query.into();
            assert!(!gesture_history_row_current(&results, query, &row, 4, None, None));
        }
    }

    #[test]
    fn gesture_history_rollback_preserves_newer_or_live_mounts() {
        use super::history_restore_current;
        assert!(history_restore_current(1, Some(1), false, true));
        assert!(!history_restore_current(1, Some(2), false, true));
        assert!(!history_restore_current(1, Some(1), true, true));
        assert!(!history_restore_current(1, Some(1), false, false));
    }

    #[test]
    fn gesture_history_popup_requires_exact_mount_and_clear_target_before_activation() {
        use super::{history_popup_window_allowed, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let issued = owner.attach();
        let allowed = |mounted, native, modal, prompt, menu| history_popup_window_allowed(mounted, native, modal, prompt, menu);
        assert!(allowed(issued.is_current() && issued.matches(&issued), true, false, false, false));
        assert!(!allowed(true, false, false, false, false));
        assert!(!allowed(true, true, true, false, false));
        assert!(!allowed(true, true, false, true, false));
        assert!(!allowed(true, true, false, false, true));
        let replacement = owner.attach();
        assert!(!allowed(issued.is_current() && issued.matches(&replacement), true, false, false, false));
    }

    #[test]
    fn gesture_history_store_read_preserves_entries_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let bytes = b"[\"same\",\"same\",\"\\u732b\\ntext\"]";
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(load(&path).unwrap(), vec!["same", "same", "猫\ntext"]);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    #[test]
    fn previews_are_stock_unicode_and_full_data_is_not_changed() {
        let value = format!("{}\nend", "é".repeat(160));
        assert_eq!(preview(&value), format!("{}…", "é".repeat(160)));
        assert!(value.ends_with("\nend"));
    }
    #[test]
    fn typed_load_preserves_duplicates_and_reports_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        assert!(load(&path).unwrap().is_empty());
        std::fs::write(&path, "[\"a\",\"a\",\"猫\"]").unwrap();
        assert_eq!(load(&path).unwrap(), ["a", "a", "猫"]);
        std::fs::write(&path, "{bad").unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{bad");
        let secret = "SYNTHETIC_SECRET_4291";
        let bytes = format!("\"{secret}\"");
        std::fs::write(&path, &bytes).unwrap();
        assert!(!load(&path).unwrap_err().contains(secret));
        assert_eq!(std::fs::read(&path).unwrap(), bytes.as_bytes());
    }
}
