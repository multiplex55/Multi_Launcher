//! Retained editor for the canonical, schema-compatible legacy `macros.json`.
//!
//! The parent GPUI root owns this view's entity and decides when its attached
//! surface is mounted. This module owns the opened document and local draft.

use super::*;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size};
mod floating;
mod delay;
mod picker;
mod named;
pub(super) use named::NamedRun;
pub(super) use floating::{DEFAULT_SIZE, KEY, MAX_SIZE, MIN_SIZE, render_frame};
use multi_launcher::plugins::macros::{
    LegacyMacroDocument, MacroEntry, MacroStep, add_legacy_macro, edit_legacy_macro,
    open_legacy_macro_document, remove_legacy_macro,
};

fn show_seconds(ms: u64) -> String {
    let whole = ms / 1_000;
    let fractional = ms % 1_000;
    if fractional == 0 {
        return whole.to_string();
    }
    format!("{whole}.{fractional:03}")
        .trim_end_matches('0')
        .to_owned()
}

fn draft_automatic_delay(saved: Option<u64>) -> (bool, String) {
    (saved.is_some(), show_seconds(saved.unwrap_or(1_000)))
}

fn parse_seconds(value: &str) -> Option<u64> {
    let (whole, fraction) = value.trim().split_once('.').unwrap_or((value.trim(), ""));
    let whole = if whole.is_empty() && !fraction.is_empty() {
        0
    } else {
        whole.parse::<u64>().ok()?
    };
    if fraction.len() > 3 || !fraction.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let fraction_ms = fraction.parse::<u64>().unwrap_or(0) * 10_u64.pow(3 - fraction.len() as u32);
    let ms = whole.checked_mul(1_000)?.checked_add(fraction_ms)?;
    (ms <= 60_000).then_some(ms)
}

pub(super) const TITLE: &str = "Macros";

pub(super) fn opener(query: &str) -> Option<Action> {
    query
        .trim()
        .eq_ignore_ascii_case("macro")
        .then(multi_launcher::plugins::macros::legacy_macro_open_action)
}

pub(super) fn current_provider(
    query: &str,
    row: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|plugins| plugins.contains("macros"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "macros")
        && opener(query).as_ref() == Some(row)
        && matches!(
            parse_action(row),
            Ok(Command::Macro(
                multi_launcher::commands::MacroCommand::LegacyDialog
            ))
        )
}

fn reload_on_open(fresh: bool, passive: bool, pinned: bool, shown: bool) -> bool {
    fresh || (!passive && !(pinned && shown))
}

fn can_dismiss(pinned: bool, busy: bool) -> bool {
    !pinned && !busy
}

impl RootWindow {
    pub(super) fn open_legacy_macros(
        &mut self,
        passive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() {
            return;
        }
        if passive {
            panel_stack::ensure(&mut self.panel_stack, Panel::MacroDialog);
        } else {
            panel_stack::promote(&mut self.panel_stack, Panel::MacroDialog);
        }
        let fresh = self.legacy_macros.is_none();
        let view = if let Some(view) = &self.legacy_macros {
            view.clone()
        } else {
            let root = cx.weak_entity();
            let path = self
                .app_data_root
                .path()
                .join(multi_launcher::plugins::macros::MACROS_FILE);
            let admission = self.restart_admission.clone();
            let view = cx.new(|cx| LegacyMacrosView::new(path, root, admission, window, cx));
            self.legacy_macros = Some(view.clone());
            view
        };
        let pinned = self.legacy_macros_pinned;
        view.update(cx, |view, cx| {
            if reload_on_open(fresh, passive, pinned, view.open) {
                view.reopen_from_command(window, cx);
            } else {
                view.show_pinned(cx);
            }
        });
        if let Some(mount) = self.sync_legacy_macros_workspace_mount(cx)
            && !passive
        {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn pinned_legacy_macros_click(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.legacy_macros_pinned
            || !self.restart_admission.is_ready()
            || self.action_sheet.is_some()
            || self.context_favorite_popup.is_some()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "AlertDialog")
            || context_stack_has_primary(&contexts, "Dialog")
        {
            return;
        }
        let Some(visibility_revision) = self.favorites_toolbar_visibility_revision(window) else {
            return;
        };
        let Some(view) = self.legacy_macros.clone() else {
            return;
        };
        let current = view.read(cx);
        if current.busy() || !current.open || !current.mount.is_current() {
            return;
        }
        let is_top = self.floating_workspace.mounted_order().last() == Some(&KEY);
        let action = panel_stack::saved_toolbar_action(&self.panel_stack, Panel::MacroDialog);
        if !is_top || action == panel_stack::SavedToolbarAction::Focus {
            self.open_legacy_macros(false, window, cx);
            return;
        }

        let receipt = current.mount.clone();
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let operation = Arc::new(());
        view.update(cx, |view, cx| {
            view.pending = Some(operation.clone());
            cx.notify();
        });
        let path = self.settings_path.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::settings::Settings::unpin_panel_checked(path, Panel::MacroDialog)
                .map_err(|error| format!("{error:#}"))
        });
        cx.spawn_in(window, async move |root, cx| {
            let result = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                let same_root =
                    root.favorites_toolbar_visibility_revision(window) == Some(visibility_revision);
                let toolbar_focused = root.legacy_macros_pin_focus.is_focused(window);
                let pane_focused = view.read(cx).owns_focus(window, cx);
                let unpinned = view.update(cx, |view, cx| {
                    if !view
                        .pending
                        .as_ref()
                        .is_some_and(|pending| Arc::ptr_eq(pending, &operation))
                    {
                        return false;
                    }
                    view.pending = None;
                    if !view.current_mount(&receipt) {
                        cx.notify();
                        return false;
                    }
                    match result {
                        Ok(()) => {
                            view.close(cx);
                            true
                        }
                        Err(error) => {
                            view.status = Some(format!("Could not unpin Macros: {error}"));
                            cx.notify();
                            false
                        }
                    }
                });
                if unpinned {
                    root.legacy_macros_pinned = false;
                    root.floating_workspace.unmount(KEY);
                    panel_stack::retire(&mut root.panel_stack, Panel::MacroDialog);
                    if same_root && (toolbar_focused || pane_focused) {
                        root.query.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }
}

struct StepDraft {
    step: MacroStep,
    args: Entity<InputState>,
    delay: Entity<InputState>,
}

struct MacroDraft {
    delay_drag: Rc<RefCell<Option<delay::Drag>>>,
    target: Option<(usize, MacroEntry)>,
    label: Entity<InputState>,
    description: Entity<InputState>,
    automatic_delay: bool,
    automatic_delay_seconds: Entity<InputState>,
    steps: Vec<StepDraft>,
}

/// View-owned Legacy Macros session. `open` is public to the containing
/// frontend so it can conditionally mount the retained attached view.
pub(super) struct LegacyMacrosView {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    focus: FocusHandle,
    resize: FocusHandle,
    pending: Option<Arc<()>>,
    picked_category: Option<String>,
    path: PathBuf,
    document: Option<Arc<LegacyMacroDocument>>,
    draft: Option<MacroDraft>,
    category: Entity<InputState>,
    filter: Entity<InputState>,
    arguments: Entity<InputState>,
    provider_candidate: Option<MacroStep>,
    status: Option<String>,
    read_only: bool,
    scroll: ScrollHandle,
}

impl LegacyMacrosView {
    pub(super) fn new(
        path: PathBuf,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let view = Self {
            open: true,
            root,
            admission,
            mount: owner.attach(),
            owner,
            host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
            pending: None,
            picked_category: None,
            path,
            document: None,
            draft: None,
            category: cx.new(|cx| InputState::new(window, cx).placeholder("Category")),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter actions")),
            arguments: cx.new(|cx| InputState::new(window, cx).placeholder("Arguments")),
            provider_candidate: None,
            status: None,
            read_only: true,
            scroll: ScrollHandle::new(),
        };
        for input in [&view.category, &view.filter, &view.arguments] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        cx.observe_window_activation(window, |view, window, _| {
            if !window.is_window_active() && let Some(draft) = &view.draft {
                delay::cancel(&draft.delay_drag);
            }
        }).detach();
        view
    }

    pub(super) fn show_pinned(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            self.open = true;
            self.mount = self.owner.attach();
        }
        cx.notify();
    }

    pub(super) fn reopen_from_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.show_pinned(cx);
        self.draft = None;
        self.picked_category = None;
        self.provider_candidate = None;
        for input in [&self.category, &self.filter, &self.arguments] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.refresh_canonical(cx);
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn is_pinned(&self, cx: &App) -> bool {
        self.root
            .upgrade()
            .is_some_and(|root| root.read(cx).legacy_macros_pinned)
    }

    fn current_mount(&self, receipt: &utility_mount::MountReceipt) -> bool {
        self.open && receipt.is_current() && self.mount.matches(receipt)
    }

    fn current_draft(&self, receipt: &utility_mount::MountReceipt, id: EntityId) -> bool {
        self.current_mount(receipt)
            && self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.label.entity_id() == id)
    }

    fn current_list(
        &self,
        receipt: &utility_mount::MountReceipt,
        document: &Option<Arc<LegacyMacroDocument>>,
    ) -> bool {
        self.current_mount(receipt)
            && self.draft.is_none()
            && match (&self.document, document) {
                (Some(current), Some(expected)) => Arc::ptr_eq(current, expected),
                (None, None) => true,
                _ => false,
            }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.owner.retire();
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .legacy_macros
                    .as_ref()
                    .is_some_and(|view| view.read(cx).open)
                {
                    return;
                }
                root.floating_workspace.unmount(KEY);
                panel_stack::retire(&mut root.panel_stack, Panel::MacroDialog);
                cx.notify();
            });
        });
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !can_dismiss(self.is_pinned(cx), self.busy()) || !self.open {
            return;
        }
        self.close(cx);
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .legacy_macros
                    .as_ref()
                    .is_none_or(|view| !view.read(cx).open)
                {
                    root.query.focus_handle(cx).focus(window, cx);
                }
            });
        });
    }

    fn refresh_canonical(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        self.store_task("Load", false, move || open_legacy_macro_document(path), cx);
    }

    fn store_task(
        &mut self,
        action: &'static str,
        writing: bool,
        work: impl FnOnce() -> anyhow::Result<LegacyMacroDocument> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.open || !self.mount.is_current() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let receipt = self.mount.clone();
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        cx.spawn(async move |view, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = view.update(cx, |view, cx| {
                if !view
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &operation))
                {
                    return;
                }
                view.pending = None;
                if !view.open || !receipt.is_current() || !view.mount.matches(&receipt) {
                    return;
                }
                match result {
                    Ok(document) => {
                        view.document = Some(Arc::new(document));
                        view.read_only = false;
                        if writing {
                            view.draft = None;
                            view.provider_candidate = None;
                            view.status = Some(
                                if action == "Save" {
                                    "Macro saved."
                                } else {
                                    "Macro removed."
                                }
                                .into(),
                            );
                        } else {
                            view.status = None;
                        }
                    }
                    Err(error) => {
                        view.read_only = true;
                        let recovery = if view.draft.is_some() {
                            "Cancel the edit before using Refresh."
                        } else {
                            "Refresh after reviewing the file."
                        };
                        view.status = Some(format!("{action} failed: {error}. {recovery}"));
                    }
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn entries(&self) -> &[MacroEntry] {
        self.document
            .as_deref()
            .map_or(&[], LegacyMacroDocument::entries)
    }

    fn begin_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.read_only || self.document.is_none() {
            return;
        }
        self.provider_candidate = None;
        let (automatic_delay, seconds) = draft_automatic_delay(None);
        self.draft = Some(MacroDraft {
            delay_drag: Default::default(),
            target: None,
            label: cx.new(|cx| InputState::new(window, cx).placeholder("Label")),
            description: cx.new(|cx| InputState::new(window, cx).placeholder("Description")),
            automatic_delay,
            automatic_delay_seconds: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("1")
                    .default_value(seconds)
            }),
            steps: Vec::new(),
        });
        self.status = None;
        cx.notify();
    }

    fn begin_edit(
        &mut self,
        index: usize,
        expected: MacroEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.read_only || self.entries().get(index) != Some(&expected) {
            return;
        }
        self.provider_candidate = None;
        let (automatic_delay, seconds) = draft_automatic_delay(expected.auto_delay_ms);
        self.draft = Some(MacroDraft {
            delay_drag: Default::default(),
            target: Some((index, expected.clone())),
            label: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Label")
                    .default_value(expected.label.clone())
            }),
            description: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Description")
                    .default_value(expected.desc.clone())
            }),
            automatic_delay,
            automatic_delay_seconds: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("1")
                    .default_value(seconds)
            }),
            steps: expected
                .steps
                .iter()
                .cloned()
                .map(|step| StepDraft {
                    args: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("Arguments")
                            .default_value(step.args.clone().unwrap_or_default())
                    }),
                    delay: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("0")
                            .default_value(show_seconds(step.delay_ms))
                    }),
                    step,
                })
                .collect(),
        });
        self.status = None;
        cx.notify();
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.draft = None;
        self.provider_candidate = None;
        self.status = None;
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.read_only {
            return;
        }
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        let label = draft.label.read(cx).value().to_string();
        if label.trim().is_empty() {
            self.status = Some("Label required. Enter a nonblank Label before saving.".into());
            cx.notify();
            return;
        }
        let automatic_delay = if draft.automatic_delay {
            let value = draft.automatic_delay_seconds.read(cx).value();
            let original = draft
                .target
                .as_ref()
                .and_then(|(_, entry)| entry.auto_delay_ms);
            let delay = original
                .filter(|ms| show_seconds(*ms) == value.as_str())
                .or_else(|| parse_seconds(value.as_str()));
            let Some(delay) = delay else {
                self.status = Some("Enter an automatic delay from 0 to 60 seconds.".into());
                cx.notify();
                return;
            };
            Some(delay)
        } else {
            None
        };
        let mut steps = Vec::with_capacity(draft.steps.len());
        for row in &draft.steps {
            let mut step = row.step.clone();
            if !draft.automatic_delay {
                let value = row.delay.read(cx).value();
                if show_seconds(step.delay_ms) != value.as_str() {
                    let Some(delay) = parse_seconds(value.as_str()) else {
                        self.status =
                            Some("Enter each manual step delay from 0 to 60 seconds.".into());
                        cx.notify();
                        return;
                    };
                    step.delay_ms = delay;
                }
            }
            let args = row.args.read(cx).value().to_string();
            if args != step.args.as_deref().unwrap_or_default() {
                step.args = Some(args);
            }
            steps.push(step);
        }
        let candidate = MacroEntry {
            label,
            desc: draft.description.read(cx).value().to_string(),
            auto_delay_ms: automatic_delay,
            steps,
        };
        let target = draft.target.clone();
        let Some(opened) = self.document.as_ref() else {
            self.status = Some("Refresh Legacy Macros before saving.".into());
            cx.notify();
            return;
        };
        let opened = opened.clone();
        self.store_task(
            "Save",
            true,
            move || match target {
                Some((index, expected)) => edit_legacy_macro(&opened, index, &expected, candidate),
                None => add_legacy_macro(&opened, candidate),
            },
            cx,
        );
    }

    fn remove_row(&mut self, index: usize, expected: MacroEntry, cx: &mut Context<Self>) {
        if self.busy()
            || self.read_only
            || self.draft.is_some()
            || self.entries().get(index) != Some(&expected)
        {
            return;
        }
        let Some(opened) = self.document.clone() else {
            return;
        };
        self.store_task(
            "Remove",
            true,
            move || remove_legacy_macro(&opened, index, &expected),
            cx,
        );
    }

    fn add_provider_candidate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.read_only {
            return;
        }
        let Some(candidate) = self.provider_candidate.take() else {
            return;
        };
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        draft.steps.push(StepDraft {
            args: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Arguments")
                    .default_value(candidate.args.clone().unwrap_or_default())
            }),
            delay: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("0")
                    .default_value("0")
            }),
            step: candidate,
        });
        self.arguments
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.status = None;
        cx.notify();
    }

    fn move_step(&mut self, index: usize, row: EntityId, offset: isize, cx: &mut Context<Self>) {
        if self.busy() || self.read_only || !self.mount.is_current() {
            return;
        }
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let target = index.saturating_add_signed(offset);
        if draft
            .steps
            .get(index)
            .is_some_and(|step| step.args.entity_id() == row)
            && target < draft.steps.len()
            && target != index
        {
            delay::cancel(&draft.delay_drag);
            draft.steps.swap(index, target);
            cx.notify();
        }
    }

    fn remove_step(&mut self, index: usize, row: EntityId, cx: &mut Context<Self>) {
        if self.busy() || self.read_only || !self.mount.is_current() {
            return;
        }
        if let Some(draft) = self.draft.as_mut()
            && draft
                .steps
                .get(index)
                .is_some_and(|step| step.args.entity_id() == row)
        {
            delay::cancel(&draft.delay_drag);
            draft.steps.remove(index);
            cx.notify();
        }
    }
}

impl LegacyMacrosView {
    #[inline(never)]
    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.draft {
            Some(draft) => self.editor_body(draft, cx),
            None => self.list_body(cx),
        };
        div()
            .id("legacy-macros-scroll")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_1()
            .children(content)
            .into_any_element()
    }

    #[inline(never)]
    fn list_body(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            Label::new("Saved macros")
                .id("legacy-macros-saved-heading")
                .into_any_element(),
        ];
        if self.entries().is_empty() {
            rows.push(Label::new("No saved macros.").into_any_element());
        }
        rows.extend(
            self.entries()
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, entry)| self.saved_row(index, entry, cx)),
        );
        rows
    }

    #[inline(never)]
    fn saved_row(&self, index: usize, entry: MacroEntry, cx: &mut Context<Self>) -> AnyElement {
        let actions = self.saved_row_actions(index, &entry, cx);
        div()
            .id(SharedString::from(format!("legacy-macro-row-{index}")))
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .border_1()
            .rounded_md()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Label::new(entry.label).id("legacy-macro-name"))
                    .children(
                        (!entry.desc.is_empty())
                            .then(|| Label::new(entry.desc).id("legacy-macro-description")),
                    ),
            )
            .child(actions)
            .into_any_element()
    }

    #[inline(never)]
    fn saved_row_actions(
        &self,
        index: usize,
        entry: &MacroEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (edit, remove) = (entry.clone(), entry.clone());
        let (edit_mount, remove_mount) = (self.mount.clone(), self.mount.clone());
        let (edit_document, remove_document) = (self.document.clone(), self.document.clone());
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new(SharedString::from(format!("legacy-macro-edit-{index}")))
                    .small()
                    .label("Edit")
                    .disabled(self.read_only || self.busy())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current_list(&edit_mount, &edit_document) {
                            view.begin_edit(index, edit.clone(), window, cx);
                        }
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("legacy-macro-remove-{index}")))
                    .small()
                    .label("Remove")
                    .disabled(self.read_only || self.busy())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current_list(&remove_mount, &remove_document) {
                            view.remove_row(index, remove.clone(), cx);
                        }
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn editor_body(&self, draft: &MacroDraft, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let blocked = self.busy() || self.read_only;
        let mut content = self.identity_fields(draft, blocked);
        content.push(self.automatic_delay_control(draft, blocked, cx));
        content.push(
            Label::new("Steps")
                .id("legacy-macro-steps-heading")
                .into_any_element(),
        );
        content.extend(
            draft
                .steps
                .iter()
                .enumerate()
                .map(|(index, row)| self.step_row(draft, index, row, blocked, cx)),
        );
        content.push(self.picker(draft, cx));
        content
    }

    #[inline(never)]
    fn identity_fields(&self, draft: &MacroDraft, blocked: bool) -> Vec<AnyElement> {
        vec![
            Label::new(if draft.target.is_some() {
                "Edit macro"
            } else {
                "Add macro"
            })
            .id("legacy-macro-editor-heading")
            .into_any_element(),
            Label::new("Identity")
                .id("legacy-macro-identity-heading")
                .into_any_element(),
            Label::new("Label")
                .id("legacy-macro-label-caption")
                .into_any_element(),
            Input::new(&draft.label)
                .with_size(Size::Small)
                .aria_label("Label")
                .disabled(blocked)
                .into_any_element(),
            Label::new("Description")
                .id("legacy-macro-description-caption")
                .into_any_element(),
            Input::new(&draft.description)
                .with_size(Size::Small)
                .aria_label("Description")
                .disabled(blocked)
                .into_any_element(),
        ]
    }

    #[inline(never)]
    fn automatic_delay_control(
        &self,
        draft: &MacroDraft,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft_id = draft.label.entity_id();
        let mount = self.mount.clone();
        let owner = cx.weak_entity();
        let checked = draft.automatic_delay;
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(checked)
            .size(px(16.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(theme.border)
            .when(checked, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .items_center()
            .justify_center()
            .child(if checked { "✓" } else { "" });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Checkbox::new("legacy-macros-auto-delay-toggle")
                    .checked(checked)
                    .accessibility_label("Automatic delay")
                    .disabled(blocked)
                    .on_change(move |state, _, _, app| {
                        let _ = owner.update(app, |view, cx| {
                            if !view.busy()
                                && !view.read_only
                                && view.current_draft(&mount, draft_id)
                                && let Some(draft) = view.draft.as_mut()
                                && draft.automatic_delay == checked
                            {
                                delay::cancel(&draft.delay_drag);
                                draft.automatic_delay = state == CheckboxState::Checked;
                                cx.notify();
                            }
                        });
                    })
                    .child(div().flex().items_center().gap_1().child(indicator).child(
                        Label::new("Automatic delay").id("legacy-macro-auto-delay-caption"),
                    )),
            )
            .children(draft.automatic_delay.then(|| {
                self.delay_field(draft, None, &draft.automatic_delay_seconds, blocked, cx)
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn step_row(
        &self,
        draft: &MacroDraft,
        index: usize,
        row: &StepDraft,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = format!("{}. {}", index + 1, row.step.label);
        let fields = Self::step_fields(row, label, blocked);
        let actions = self.step_actions(draft, index, row, blocked, cx);
        div()
            .id(SharedString::from(format!("legacy-macro-step-{index}")))
            .flex()
            .flex_col()
            .gap_1()
            .child(fields)
            .child(actions)
            .into_any_element()
    }

    #[inline(never)]
    fn step_fields(row: &StepDraft, label: String, blocked: bool) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .max_w(px(148.0))
                    .overflow_hidden()
                    .child(Label::new(label).id("step-label")),
            )
            .child(
                div().flex_1().min_w(px(64.0)).child(
                    Input::new(&row.args)
                        .with_size(Size::Small)
                        .aria_label("Step arguments")
                        .disabled(blocked),
                ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn step_actions(
        &self,
        draft: &MacroDraft,
        index: usize,
        row: &StepDraft,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_id = row.args.entity_id();
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .children((!draft.automatic_delay).then(|| {
                self.delay_field(draft, Some(index), &row.delay, blocked, cx)
            }))
            .child(
                Button::new(SharedString::from(format!("legacy-macro-step-up-{index}")))
                    .small()
                    .label("Up")
                    .disabled(blocked || index == 0)
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.move_step(index, row_id, -1, cx)),
                    ),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "legacy-macro-step-down-{index}"
                )))
                .small()
                .label("Down")
                .disabled(blocked || index + 1 == draft.steps.len())
                .on_click(cx.listener(move |view, _, _, cx| view.move_step(index, row_id, 1, cx))),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "legacy-macro-step-remove-{index}"
                )))
                .small()
                .label("Remove")
                .disabled(blocked)
                .on_click(cx.listener(move |view, _, _, cx| view.remove_step(index, row_id, cx))),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut footer = div()
            .id("legacy-macros-footer")
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap_1()
            .border_t_1()
            .pt_1();
        footer = match &self.draft {
            Some(draft) => self.draft_footer(footer, draft, cx),
            None => self.list_footer(footer, cx),
        };
        footer.into_any_element()
    }

    #[inline(never)]
    fn draft_footer(
        &self,
        footer: Stateful<Div>,
        draft: &MacroDraft,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let draft_id = draft.label.entity_id();
        let save_mount = self.mount.clone();
        let cancel_mount = self.mount.clone();
        footer
            .child(
                Button::new("legacy-macros-save")
                    .small()
                    .label("Save")
                    .disabled(self.read_only || self.busy())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current_draft(&save_mount, draft_id) {
                            view.save_edit(cx);
                        }
                    }))
                    .into_any_element(),
            )
            .child(
                Button::new("legacy-macros-cancel")
                    .small()
                    .label("Cancel")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current_draft(&cancel_mount, draft_id) {
                            view.cancel_edit(cx);
                        }
                    }))
                    .into_any_element(),
            )
    }

    #[inline(never)]
    fn list_footer(&self, footer: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let add_mount = self.mount.clone();
        let refresh_mount = self.mount.clone();
        let close_mount = self.mount.clone();
        let add_document = self.document.clone();
        let refresh_document = self.document.clone();
        footer
            .child(
                Button::new("legacy-macros-add")
                    .small()
                    .label("Add Macro")
                    .disabled(self.read_only || self.busy())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current_list(&add_mount, &add_document) {
                            view.begin_add(window, cx);
                        }
                    }))
                    .into_any_element(),
            )
            .children(self.read_only.then(|| {
                Button::new("legacy-macros-refresh")
                    .small()
                    .label("Refresh")
                    .disabled(self.busy())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current_list(&refresh_mount, &refresh_document) {
                            view.refresh_canonical(cx);
                        }
                    }))
                    .into_any_element()
            }))
            .child(
                Button::new("legacy-macros-close")
                    .small()
                    .label("Close")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current_mount(&close_mount) && view.draft.is_none() {
                            view.dismiss(window, cx);
                        }
                    }))
                    .into_any_element(),
            )
    }
}

impl Render for LegacyMacrosView {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || !self.mount.is_current() || self.host != window.window_handle().window_id()
        {
            return Empty.into_any_element();
        }
        let mount = self.mount.clone();
        let draft = self.draft.as_ref().map(|draft| draft.label.entity_id());
        let body = self.body(cx);
        let footer = self.footer(cx);
        div()
            .id("legacy-macros-view")
            .role(Role::Group)
            .aria_label(TITLE)
            .track_focus(&self.focus)
            .key_context("LegacyMacrosPane")
            .children(self.draft.as_ref().map(|draft| delay::press_guard(draft.delay_drag.clone())))
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .gap_2()
            .p_2()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held
                    && mount.is_current()
                    && view.mount.matches(&mount)
                    && !window.has_active_dialog(cx)
                {
                    if can_dismiss(view.is_pinned(cx), view.busy()) {
                        match draft {
                            Some(id) if view.current_draft(&mount, id) => view.cancel_edit(cx),
                            None if view.draft.is_none() => view.dismiss(window, cx),
                            _ => (),
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .children(
                self.status
                    .as_ref()
                    .map(|status| Label::new(status.clone()).id("legacy-macros-status")),
            )
            .child(body)
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HashSet, can_dismiss, current_provider, opener, parse_seconds, reload_on_open, show_seconds,
    };

    #[test]
    fn legacy_macro_pinned_close_and_reopen_preserve_shown_instance() {
        assert!(!can_dismiss(true, false));
        assert!(!reload_on_open(false, false, true, true));
        assert!(reload_on_open(true, true, true, false));
        assert!(can_dismiss(false, false));
        assert!(reload_on_open(false, false, false, true));
        assert!(!can_dismiss(false, true));
    }

    #[test]
    fn legacy_macro_opener_requires_current_enabled_exact_row() {
        let row = opener(" macro ").expect("canonical Legacy Macros opener");
        assert!(current_provider("macro", &row, None, None));
        assert!(!current_provider("macro list", &row, None, None));
        assert!(!current_provider("macro example", &row, None, None));
        assert!(!current_provider(
            "macro",
            &row,
            Some(&HashSet::new()),
            None
        ));
        let mut replacement = row;
        replacement.args = Some("stale".into());
        assert!(!current_provider("macro", &replacement, None, None));
    }

    #[test]
    fn legacy_macro_new_draft_defaults_to_manual_and_preserves_saved_automatic_delays() {
        assert_eq!(super::draft_automatic_delay(None), (false, "1".into()));
        for milliseconds in [0, 1, 300, 1_000, 59_999, 60_000] {
            let (checked, seconds) = super::draft_automatic_delay(Some(milliseconds));
            assert!(checked);
            assert_eq!(parse_seconds(&seconds), Some(milliseconds));
        }
    }

    #[test]
    fn legacy_macro_seconds_roundtrip_stock_manual_delay() {
        for milliseconds in [0, 1, 10, 300, 1_000, 59_999, 60_000] {
            assert_eq!(
                parse_seconds(&show_seconds(milliseconds)),
                Some(milliseconds)
            );
        }
        assert_eq!(parse_seconds(".3"), Some(300));
        assert_eq!(parse_seconds("60.001"), None);
        assert_eq!(parse_seconds("0.0002"), None);
    }
}
