//! Attached, passive Hot Folder rule authoring. Only explicit Save calls the store.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    commands::HotFolderCommand,
    hotfolder::{
        HotFolderLoadStatus, HotFolderRule, HotFolderRulesSnapshot, HotFolderRulesStore,
        RuleAction, RuleTrigger,
    },
    platform::app_data::AppDataRoot,
    plugin::Plugin,
    plugins::hotfolder::HotFolderPlugin,
};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::HotFolder;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 940.,
    height: 660.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::HotFolder(HotFolderCommand::Open))
    ) && search_providers::search_routed(
        [&HotFolderPlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == HotFolderPlugin.name() && current == *action)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Receipt {
    mount: MountIdentity,
    generation: u64,
}

#[derive(Clone, Copy)]
enum Intent {
    New,
    Choose,
    Save,
    Cancel,
    Reload,
}

struct Editor {
    expected_revision: u64,
    rule: HotFolderRule,
    name: Entity<InputState>,
    prefix: Entity<InputState>,
    suffix: Entity<InputState>,
}

fn new_rule() -> HotFolderRule {
    HotFolderRule::new(
        "",
        PathBuf::new(),
        RuleAction::Rename {
            prefix: String::new(),
            suffix: String::new(),
        },
    )
}

impl Editor {
    fn new(expected_revision: u64, window: &mut Window, cx: &mut Context<HotFolderView>) -> Self {
        let mut field = |limit| {
            cx.new(|cx| {
                InputState::new(window, cx).validate(move |value, _| value.chars().count() <= limit)
            })
        };
        Self {
            expected_revision,
            rule: new_rule(),
            name: field(128usize),
            prefix: field(64),
            suffix: field(64),
        }
    }

    fn draft(&self, cx: &App) -> HotFolderRule {
        let mut rule = self.rule.clone();
        rule.name = self.name.read(cx).value().to_string();
        rule.action = RuleAction::Rename {
            prefix: self.prefix.read(cx).value().to_string(),
            suffix: self.suffix.read(cx).value().to_string(),
        };
        rule
    }
}

fn add_disabled(
    store: &HotFolderRulesStore,
    expected: u64,
    rule: &HotFolderRule,
) -> Result<HotFolderRulesSnapshot, multi_launcher::hotfolder::HotFolderStoreError> {
    store.add_rule(expected, rule.clone())
}

fn chosen_path(
    issued: &HotFolderRule,
    current: &HotFolderRule,
    path: Option<PathBuf>,
) -> Option<PathBuf> {
    path.filter(|_| issued == current)
}

pub(super) struct HotFolderView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    store: HotFolderRulesStore,
    snapshot: Option<HotFolderRulesSnapshot>,
    editor: Option<Editor>,
    notice: Option<String>,
    generation: u64,
    pending: Option<Pending>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Load,
    Choose,
    Save,
}

impl HotFolderView {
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
            root,
            admission,
            mount,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            store: HotFolderRulesStore::new(&profile),
            snapshot: None,
            editor: None,
            generation: 0,
            pending: None,
            notice: None,
        };
        view.load(window, cx);
        view
    }

    pub(super) fn restart_blocker(&self, _: &App) -> Option<&'static str> {
        match self.pending {
            Some(Pending::Save) => Some("Hot Folder is saving a disabled rule."),
            Some(Pending::Choose) => Some("Close the Hot Folder directory picker first."),
            _ if self.editor.is_some() => Some("Hot Folder has an unsaved rule draft."),
            _ => None,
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
            generation: self.generation,
        }
    }

    fn current(&self, receipt: Receipt, window: &Window, cx: &Context<Self>) -> bool {
        self.open
            && self.receipt() == receipt
            && !self.admission.is_fenced()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                    && root.floating_workspace.is_mounted(KEY, receipt.mount)
                    && root
                        .hotfolder_view
                        .as_ref()
                        .is_some_and(|owner| owner.entity_id() == cx.entity_id())
            })
    }

    fn can_publish(&self, window: &mut Window, cx: &Context<Self>) -> bool {
        if !window.is_window_active() || window.has_active_prompt() || !self.owns_focus(window, cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        )
        .as_deref()
        .is_none_or(|enabled| enabled.contains("hotfolder"))
            && multi_launcher::settings::provider_search_capability_enabled(
                root.enabled_capabilities.as_ref(),
                "hotfolder",
            )
            && root.floating_workspace.focused_window() == Some(KEY)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && root.floating_workspace_host_is_current()
            && checked_active_dialog_owner(window)
                .is_ok_and(|native| native.is_some() && native == root.native_window)
    }

    fn finish(
        &mut self,
        receipt: Receipt,
        pending: Pending,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending != Some(pending) || !self.current(receipt, window, cx) {
            return false;
        }
        self.pending = None;
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
        true
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.pending = Some(Pending::Load);
        let receipt = self.receipt();
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move { store.load() });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let report = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Load, window, cx) {
                    return;
                }
                view.notice = report.diagnostic;
                view.snapshot = matches!(
                    report.status,
                    HotFolderLoadStatus::Missing
                        | HotFolderLoadStatus::Loaded
                        | HotFolderLoadStatus::LoadedWithQuarantinedRows
                )
                .then_some(report.snapshot);
            });
        })
        .detach();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(native) = root.native_window else {
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let issued = editor.draft(cx);
        let mut picker = rfd::FileDialog::new().set_parent(&*window);
        if !issued.watched_root.as_os_str().is_empty() {
            picker = picker.set_directory(&issued.watched_root);
        }
        self.pending = Some(Pending::Choose);
        let receipt = self.receipt();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    false,
                )
            {
                return None;
            }
            picker.pick_folder()
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let path = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Choose, window, cx)
                    || !json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        false,
                    )
                    || !view
                        .root
                        .upgrade()
                        .is_some_and(|root| root.read(cx).native_window == Some(native))
                {
                    return;
                }
                if let Some(editor) = &mut view.editor
                    && let Some(path) = chosen_path(&issued, &editor.draft(cx), path)
                {
                    editor.rule.watched_root = path;
                }
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let issued = editor.draft(cx);
        let expected = editor.expected_revision;
        if self
            .snapshot
            .as_ref()
            .is_none_or(|s| s.revision != expected || s.is_write_blocked())
        {
            self.notice = Some("Stored rules changed. Cancel the draft and reload.".into());
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let store = self.store.clone();
        let receipt = self.receipt();
        self.pending = Some(Pending::Save);
        let task = cx
            .background_executor()
            .spawn(async move { (add_disabled(&store, expected, &issued), issued) });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let (result, issued) = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Save, window, cx) { return; }
                match result {
                    Ok(snapshot) => {
                        view.snapshot = Some(snapshot);
                        if view.editor.as_ref().is_some_and(|e| e.expected_revision == expected && e.draft(cx) == issued) {
                            view.editor = None;
                            view.notice = Some("Rule saved disabled. Enable it explicitly after review.".into());
                        } else {
                            view.notice = Some("The submitted rule was saved disabled. The draft changed after submission.".into());
                        }
                    }
                    Err(error) => view.notice = Some(error.to_string()),
                }
            });
        }).detach();
    }

    fn act(
        &mut self,
        receipt: Receipt,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(receipt, window, cx)
            || self.pending.is_some()
            || window.has_active_dialog(cx)
        {
            return;
        }
        if matches!(intent, Intent::Choose | Intent::Save) && !self.can_publish(window, cx) {
            self.notice =
                Some("Activate Hot Folder Manager and check that the plugin is enabled.".into());
            cx.notify();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.focus.focus(window, cx);
        self.notice = None;
        match intent {
            Intent::New if self.editor.is_none() => {
                if let Some(snapshot) = self.snapshot.as_ref().filter(|s| !s.is_write_blocked()) {
                    self.editor = Some(Editor::new(snapshot.revision, window, cx));
                }
            }
            Intent::Choose => self.choose(window, cx),
            Intent::Save => self.save(window, cx),
            Intent::Cancel => self.editor = None,
            Intent::Reload if self.editor.is_none() => self.load(window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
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

fn row(label: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .id(label)
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap_2()
        .child(div().w(px(145.)).flex_shrink_0().child(Label::new(label)))
        .child(div().min_w(px(0.)).flex_1().child(content))
}

fn directory_label(text: String) -> Label {
    Label::new(text).w_full().min_w(px(0.)).whitespace_normal()
}

fn rule_row(rule: &HotFolderRule) -> impl IntoElement + use<> {
    let state = if rule.enabled {
        "Enabled in saved rules"
    } else {
        "Disabled"
    };
    let action = match &rule.action {
        RuleAction::Rename { prefix, suffix } => {
            format!("Rename with prefix {prefix:?} and suffix {suffix:?}")
        }
        RuleAction::Copy { destination } => format!("Copy → {}", destination.display()),
        RuleAction::Move { destination } => format!("Move → {}", destination.display()),
        RuleAction::RegisteredLauncherAction { reference, .. } => {
            format!("Registered action {}", reference.action_id)
        }
        RuleAction::MkMacro { macro_id, .. } => format!("MkMacro ID {macro_id}"),
    };
    let trigger = match rule.trigger {
        RuleTrigger::NewFile => "new file",
        RuleTrigger::ModifiedFile => "modified file",
    };
    let scope = if rule.include_subfolders {
        "root and subfolders"
    } else {
        "direct children"
    };
    let temporary = if rule.include_temporary_files {
        "included"
    } else {
        "skipped"
    };
    let filter = match (&rule.filter.glob, rule.filter.extensions.is_empty()) {
        (Some(glob), false) => format!(
            "glob {glob:?} and extensions {}",
            rule.filter.extensions.join(", ")
        ),
        (Some(glob), true) => format!("glob {glob:?}"),
        (None, false) => format!("extensions {}", rule.filter.extensions.join(", ")),
        (None, true) => "all filenames".into(),
    };
    div()
        .id(SharedString::from(rule.id.as_str().to_owned()))
        .flex()
        .flex_col()
        .min_w(px(0.))
        .w_full()
        .flex_shrink_0()
        .p_1()
        .child(Label::new(format!("{}    {state}    {action}", rule.name)))
        .child(directory_label(format!(
            "Watching: {}",
            rule.watched_root.display()
        )))
        .child(Label::new(format!(
            "{trigger} · {scope} · {filter} · temporary files {temporary}"
        )))
}

impl Render for HotFolderView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("hotfolder-body")
            .role(Role::Group)
            .aria_label("Hot Folder Manager")
            .key_context("HotFolderPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .overflow_y_scroll();
        match self.pending {
            Some(Pending::Load) => return body.child(Label::new("Loading rules…")),
            Some(Pending::Save) => return body.child(Label::new("Saving disabled rule…")),
            // Keep the issued draft visible behind its modal directory chooser.
            Some(Pending::Choose) | None => {}
        }
        if let Some(message) = &self.notice {
            body = body.child(Label::new(message.clone()));
        }
        if self.editor.is_none() {
            let mut bar = div().flex().gap_1().flex_shrink_0();
            if self
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.is_write_blocked())
            {
                bar = bar.child(self.button("hotfolder-new", "New Rule", Intent::New, cx));
            }
            body = body.child(bar.child(self.button(
                "hotfolder-reload",
                "Reload",
                Intent::Reload,
                cx,
            )));
        }
        let Some(snapshot) = &self.snapshot else {
            return body;
        };
        body = body.child(Label::new(format!(
            "Rules: {} · quarantined rows: {} · revision {}",
            snapshot.rules.len(),
            snapshot.quarantined_rows.len(),
            snapshot.revision
        )));
        if let Some(editor) = &self.editor {
            let watched = div()
                .flex()
                .flex_wrap()
                .w_full()
                .min_w(px(0.))
                .items_center()
                .gap_1()
                .when(!editor.rule.watched_root.as_os_str().is_empty(), |row| {
                    row.child(
                        div()
                            .flex_basis(px(200.))
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .child(directory_label(
                                editor.rule.watched_root.display().to_string(),
                            )),
                    )
                })
                .child(
                    div().flex_shrink_0().child(
                        self.button("hotfolder-path", "Choose directory…", Intent::Choose, cx)
                            .accessibility_label("Choose watched directory"),
                    ),
                );
            let input = |field: &Entity<InputState>, label: &'static str| {
                row(
                    label,
                    div()
                        .max_w(px(280.))
                        .child(Input::new(field).aria_label(label)),
                )
            };
            return body
                .child(Label::new("New disabled rule"))
                .child(input(&editor.name, "Rule name"))
                .child(row("Watched directory", watched))
                .child(row("Trigger", Label::new("New file")))
                .child(row(
                    "Scope",
                    Label::new("Direct children · temporary files skipped"),
                ))
                .child(row("Action", Label::new("Rename")))
                .child(input(&editor.prefix, "Rename prefix"))
                .child(input(&editor.suffix, "Rename suffix"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .flex_shrink_0()
                        .child(self.button(
                            "hotfolder-save",
                            "Save Disabled Rule",
                            Intent::Save,
                            cx,
                        ))
                        .child(self.button("hotfolder-cancel", "Cancel Draft", Intent::Cancel, cx)),
                );
        }
        if snapshot.rules.is_empty() {
            body = body.child(Label::new(
                "No rules yet. Add one with an explicit watched directory and action.",
            ));
        } else {
            body = body.child(
                div()
                    .id("hotfolder-rules")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .children(snapshot.rules.iter().map(rule_row)),
            );
        }
        body
    }
}

impl RootWindow {
    #[inline(never)]
    pub(super) fn open_hotfolder_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        let mount = if let Some(view) = &self.hotfolder_view {
            view.update(cx, |view, cx| {
                if !view.open {
                    let next = view.mount.generation.wrapping_add(1).max(1);
                    view.mount = MountIdentity {
                        generation: next,
                        session_epoch: next,
                    };
                    view.open = true;
                    if view.editor.is_none() {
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
            self.hotfolder_view =
                Some(cx.new(|cx| HotFolderView::new(root, admission, profile, mount, window, cx)));
            mount
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
    }

    fn close_hotfolder_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if let Some(view) = &self.hotfolder_view {
            if view.read(cx).pending.is_some() {
                return;
            }
            view.update(cx, |view, cx| {
                view.open = false;
                cx.notify();
            });
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_hotfolder_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(owner) = self.hotfolder_view.clone() else {
            return false;
        };
        let view = owner.read(cx);
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            self.pane_escape_latched = true;
            self.close_hotfolder_view(mount, window, cx);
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
    let view = root.hotfolder_view.as_ref()?.read(cx);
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
    let view = root.hotfolder_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("hotfolder-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Hot Folder Manager").text_size(px(metrics.heading_text_size)));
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
            Button::new("hotfolder-close")
                .label("×")
                .accessibility_label("Close Hot Folder Manager")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_hotfolder_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("hotfolder-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Hot Folder Manager")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("HotFolderPane")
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
            "hotfolder-floating-frame".into(),
            "Hot Folder Manager",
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
        AppDataRoot, HotFolderRule, HotFolderRulesStore, RuleAction, add_disabled, chosen_path,
        new_rule, provider_is_current, search_providers,
    };
    use multi_launcher::hotfolder::{HOT_FOLDER_RULES_FORMAT_VERSION, HotFolderStoreError};
    use std::collections::{HashMap, HashSet};

    #[test]
    fn only_exact_enabled_hotfolder_opens_manager() {
        let enabled = HashSet::from(["hotfolder".to_owned()]);
        let providers =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let query = " HotFolder ";
        let rows =
            search_providers::search_routed(providers.plugins(), query, Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(query, &action, Some(&enabled), None));
        assert!(provider_is_current(
            "id:hotfolder:open hotfolder",
            &action,
            Some(&enabled),
            None
        ));
        for rejected in ["hotfol", "hotfolder extra", "id:hotfolder:resume hotfolder"] {
            assert!(!provider_is_current(
                rejected,
                &action,
                Some(&enabled),
                None
            ));
        }
        assert!(!provider_is_current(
            query,
            &action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("hotfolder".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            query,
            &action,
            Some(&enabled),
            Some(&caps)
        ));
        action.action = "hotfolder:resume".into();
        assert!(!provider_is_current(query, &action, Some(&enabled), None));
    }

    fn fixture(path: &std::path::Path) -> HotFolderRule {
        let mut rule = new_rule();
        rule.name = "Disabled owned rename".into();
        rule.watched_root = path.join("Owned Watch");
        let RuleAction::Rename { prefix, .. } = &mut rule.action else {
            panic!("expected Rename")
        };
        *prefix = "pre-".into();
        rule
    }

    #[test]
    fn directory_choice_requires_the_issued_draft_and_preserves_cancel() {
        let rule = fixture(std::path::Path::new("example"));
        let path = Some(std::path::PathBuf::from("choice"));
        assert_eq!(chosen_path(&rule, &rule, None), None);
        assert_eq!(chosen_path(&rule, &rule, path.clone()), path);
        let mut changed = rule.clone();
        changed.name.push('!');
        assert_eq!(chosen_path(&rule, &changed, path.clone()), None);
        assert_eq!(
            chosen_path(&rule, &fixture(std::path::Path::new("example")), path),
            None
        );
    }

    #[test]
    fn disabled_save_round_trips_without_actions_and_rejects_stale_revision() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let store = HotFolderRulesStore::new(&root);
        let revision = store.load().snapshot.revision;
        assert!(!store.path().exists());
        let rule = fixture(temp.path());
        std::fs::create_dir(&rule.watched_root).unwrap();
        let witness = rule.watched_root.join("witness.txt");
        std::fs::write(&witness, b"unchanged").unwrap();
        let saved = add_disabled(&store, revision, &rule).unwrap();
        assert_eq!(saved.revision, 1);
        assert!(!rule.enabled && !rule.include_subfolders && !rule.include_temporary_files);
        assert_eq!(
            HotFolderRulesStore::new(&root).load().snapshot.rules,
            vec![rule]
        );
        let before = std::fs::read(store.path()).unwrap();
        assert!(matches!(
            add_disabled(&store, revision, &fixture(temp.path())),
            Err(HotFolderStoreError::StaleRevision { .. })
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), before);
        assert_eq!(std::fs::read(witness).unwrap(), b"unchanged");
        assert!(!root.path().join("hotfolder_execution.json").exists());
    }

    #[test]
    fn disabled_add_preserves_quarantine_and_refuses_external_change() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let store = HotFolderRulesStore::new(&root);
        let unknown = serde_json::json!({"action": {"kind":"future", "payload":[8,9]}});
        let document = serde_json::json!({"format_version":HOT_FOLDER_RULES_FORMAT_VERSION, "revision":3, "rules":[unknown], "quarantined_rows":[]});
        std::fs::write(store.path(), serde_json::to_vec(&document).unwrap()).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.snapshot.quarantined_rows.len(), 1);
        let stale = HotFolderRulesStore::new(&root);
        stale.load();
        add_disabled(&store, 3, &fixture(temp.path())).unwrap();
        let before = std::fs::read(store.path()).unwrap();
        assert!(matches!(
            add_disabled(&stale, 3, &fixture(temp.path())),
            Err(HotFolderStoreError::DiskChanged)
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), before);
        assert_eq!(store.load().snapshot.quarantined_rows[0].raw, unknown);
    }
}
