//! Checked alias editor for an exact temporary-file search row.
use super::*;
use multi_launcher::actions::tempfiles::ListedTempFile;

pub(super) const WAIT: &str = "Save or Cancel the temporary file alias before closing.";

pub(super) fn admitted(
    result: &LauncherSearchResult,
    query: &str,
    path: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "tempfile")
        && tempfile_search::list_query(query)
        && tempfile_search::enabled(enabled, caps)
        && result.action.action == path
        && result.action.args.is_none()
}

fn blocks_alias_close(open: bool, pending: bool, committed: bool, seed: &str, draft: &str) -> bool {
    open && (pending || (!committed && seed != draft))
}

fn alias_seed(path: &str) -> &str {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .trim_start_matches("temp_")
}

#[derive(Debug, PartialEq, Eq)]
enum Settlement {
    Saved,
    Failed(String),
}
fn classify_settlement(result: Result<(), String>) -> Settlement {
    match result {
        Ok(()) => Settlement::Saved,
        Err(error) => Settlement::Failed(error),
    }
}

pub(super) struct AliasView {
    pub open: bool,
    pub pending: bool,
    committed: bool,
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    visibility: RootVisibility,
    visible_revision: u64,
    generation: u64,
    index: usize,
    query: String,
    action: Action,
    row: ListedTempFile,
    authority: Arc<AtomicBool>,
    lease: Option<Arc<AtomicBool>>,
    gate: Option<Arc<external_launch::EffectGate>>,
    _root_watch: Option<Subscription>,
    focus_guard: Option<Subscription>,
    active_guard: Option<Subscription>,
    focus: FocusHandle,
    frame_focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    input: Entity<InputState>,
    body_scroll: ScrollHandle,
    seed: String,
    error: Option<String>,
    collapsed: bool,
}
impl AliasView {
    fn new(
        root: WeakEntity<RootWindow>,
        native: NativeWindow,
        visibility: RootVisibility,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        row: ListedTempFile,
        authority: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let seed = alias_seed(&action.action).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Alias"));
        input.update(cx, |input, cx| input.set_value(seed.clone(), window, cx));
        let visible_revision = visibility.request_revision.load(Ordering::Acquire);
        let root_watch = root
            .upgrade()
            .map(|root| cx.observe(&root, |_: &mut Self, _, cx| cx.notify()));
        Self {
            open: true,
            pending: false,
            committed: false,
            root,
            owner,
            mount,
            host: window.window_handle(),
            native,
            visibility,
            visible_revision,
            generation,
            index,
            query,
            action,
            row,
            authority,
            lease: None,
            gate: None,
            _root_watch: root_watch,
            focus_guard: None,
            active_guard: None,
            focus: cx.focus_handle(),
            frame_focus: cx.focus_handle(),
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            input,
            body_scroll: ScrollHandle::default(),
            seed,
            error: None,
            collapsed: false,
        }
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity { generation: self.mount.generation(), session_epoch: self.mount.owner_identity() }
    }
    pub(super) fn floating_mount_is_current(&self, mount: floating_workspace::MountIdentity) -> bool {
        self.open && self.mount.is_current() && self.mount.generation() == mount.generation && self.mount.owner_identity() == mount.session_epoch
    }
    pub(super) fn floating_focus_handle(&self) -> FocusHandle { self.frame_focus.clone() }
    pub(super) fn title_focus_handle(&self) -> FocusHandle { self.title_focus.clone() }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle { self.resize_focus.clone() }
    pub(super) fn body_scroll_handle(&self) -> ScrollHandle { self.body_scroll.clone() }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.frame_focus.is_focused(window) || self.frame_focus.contains_focused(window, cx)
            || self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
            || self.title_focus.is_focused(window) || self.title_focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut App) {
        if self.owns_floating_focus(window, cx) { return; }
        if self.collapsed || self.committed { self.title_focus.focus(window, cx); }
        else { self.input.focus_handle(cx).focus(window, cx); }
    }
    pub(super) fn resize_focus_is_focused(&self, window: &Window) -> bool { self.resize_focus.is_focused(window) }
    pub(super) fn focus_resize(&self, window: &mut Window, cx: &mut App) { self.resize_focus.focus(window, cx); }
    pub(super) fn collapsed(&self) -> bool { self.collapsed }
    pub(super) fn toggle_collapsed(&mut self, mount: floating_workspace::MountIdentity) {
        if self.floating_mount_is_current(mount) { self.collapsed = !self.collapsed; }
    }
    pub(super) fn same_request(&self, generation: u64, index: usize, query: &str, action: &Action) -> bool {
        self.open && self.generation == generation && self.index == index && self.query == query && self.action == *action
    }
    pub(super) fn same_request_current(
        &self,
        generation: u64,
        index: usize,
        query: &str,
        action: &Action,
        native: NativeWindow,
        visibility_revision: u64,
        window: &Window,
    ) -> bool {
        self.same_request(generation, index, query, action)
            && self.mount.is_current()
            && self.authority.load(Ordering::Acquire)
            && self.native == native
            && self.visible_revision == visibility_revision
            && self.host.window_id() == window.window_handle().window_id()
            && json_utility::native_host_current(&self.visibility, visibility_revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
    }
    pub(super) fn committed(&self) -> bool { self.committed }
    pub(super) fn retire_for_replacement(&mut self, mount: floating_workspace::MountIdentity) -> bool {
        if !self.floating_mount_is_current(mount) || self.pending || self.committed { return false; }
        self.open = false;
        self.owner.retire();
        self.revoke_operation();
        self.focus_guard = None;
        self.active_guard = None;
        true
    }
    pub(super) fn close_for_workspace(&mut self, mount: floating_workspace::MountIdentity, window: &Window, cx: &App) -> Option<bool> {
        if !self.open || self.pending || !self.floating_mount_is_current(mount) || self.host.window_id() != window.window_handle().window_id() { return None; }
        let owns_focus = self.owns_floating_focus(window, cx);
        self.open = false;
        self.owner.retire();
        self.focus_guard = None;
        self.active_guard = None;
        if let Some(gate) = self.gate.take() { gate.revoke_pending(); }
        if let Some(lease) = self.lease.take() { lease.store(false, Ordering::Release); }
        Some(owns_focus)
    }
    pub fn restart_draft(&self, cx: &App) -> Option<(String, String)> {
        (self.open && !self.committed)
            .then(|| (self.seed.clone(), self.input.read(cx).value().to_string()))
    }
    pub fn blocks_close(&self, cx: &App) -> bool {
        blocks_alias_close(
            self.open,
            self.pending,
            self.committed,
            &self.seed,
            self.input.read(cx).value().as_ref(),
        )
    }
    pub(super) fn revoke_operation(&mut self) {
        if let Some(gate) = &self.gate {
            gate.revoke_pending();
        }
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
    }
    fn source_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && self.authority.load(Ordering::Acquire)
            && self.host.window_id() == window.window_handle().window_id()
            && json_utility::native_host_current(
                &self.visibility,
                self.visible_revision,
                Some(self.native),
                false,
            )
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.query.read(cx).value().as_ref() == self.query.as_str()
                    && root
                        .launcher_results
                        .resolve_result(self.generation, self.index, &self.query)
                        .is_some_and(|result| {
                            admitted(
                                &result,
                                &self.query,
                                &self.action.action,
                                root.enabled_plugins.as_ref(),
                                root.enabled_capabilities.as_ref(),
                            ) && result.action == self.action
                        })
                    && root
                        .tempfile_search
                        .receipt(self.generation, &self.query, &self.action)
                        .is_some()
            })
    }
    fn presentation_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id()
            && json_utility::native_host_current(
                &self.visibility,
                self.visible_revision,
                Some(self.native),
                false,
            )
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.focus.contains_focused(window, cx)
            && current_foreground_identity() == Some(self.native.identity)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.native_window == Some(self.native)
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.source_current(window, cx) && self.presentation_current(window, cx)
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mount = self.floating_mount_identity();
        let Some(focused) = self.close_for_workspace(mount, window, cx) else { return; };
        let _ = self.root.update(cx, |root, cx| {
            let key = floating_workspace::FloatingWindowKey::TempfileAlias;
            let current_frame = root.floating_workspace.is_mounted(key, mount);
            if current_frame { root.floating_workspace.unmount(key); }
            if current_frame && focused
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && current_foreground_identity() == Some(self.native.identity)
            {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.committed || !self.current(window, cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(permit) = root.read(cx).restart_admission.admit() else {
            return;
        };
        let admission = root.read(cx).restart_admission.clone();
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let alias = self.input.read(cx).value().to_string();
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(external_launch::EffectGate::default());
        let blur_gate = gate.clone();
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur_gate.revoke_pending();
            blur.store(false, Ordering::Release)
        }));
        let inactive = lease.clone();
        let inactive_gate = gate.clone();
        self.active_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive_gate.revoke_pending();
                inactive.store(false, Ordering::Release);
            }
        }));
        self.lease = Some(lease.clone());
        self.gate = Some(gate.clone());
        self.pending = true;
        self.error = None;
        let receipt = self.mount.clone();
        let worker_mount = receipt.clone();
        let authority = self.authority.clone();
        let visibility = self.visibility.clone();
        let revision = self.visible_revision;
        let native = self.native;
        let row = self.row.clone();
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_mount.is_current()
                    && authority.load(Ordering::Acquire)
                    && worker_lease.load(Ordering::Acquire)
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
            };
            multi_launcher::actions::tempfiles::alias_listed_with_effect(
                &row,
                &alias,
                &current,
                || gate.claim(&current),
            )
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = Arc::new(Mutex::new(Some(
                task.await.map_err(|error| format!("{error:#}")),
            )));
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let fallback = receipt.clone();
            let delivered_result = result.clone();
            if update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if !receipt.is_current() || !receipt.matches(&view.mount) || !view.pending {
                    return;
                }
                let Some(result) = delivered_result
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                else {
                    return;
                };
                view.pending = false;
                view.gate = None;
                view.focus_guard = None;
                view.active_guard = None;
                view.lease = None;
                let current = lease.load(Ordering::Acquire) && view.current(window, cx);
                match classify_settlement(result) {
                    Settlement::Saved => {
                        view.committed = true;
                        let original_query = view.query.clone();
                        let owns_focus = view.owns_floating_focus(window, cx);
                        if current {
                            view.open = false;
                            view.owner.retire();
                        } else {
                            view.error = Some("Alias saved. The source changed; close this window to dismiss the result.".into());
                        }
                        let _ = view.root.update(cx, |root, cx| {
                            if current && root.floating_workspace.is_mounted(
                                floating_workspace::FloatingWindowKey::TempfileAlias,
                                floating_workspace::MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() },
                            ) {
                                root.floating_workspace.unmount(floating_workspace::FloatingWindowKey::TempfileAlias);
                            }
                            let query = root.query.read(cx).value().to_string();
                            let revision = root
                                .root_visibility
                                .request_revision
                                .load(Ordering::Acquire);
                            let visible = json_utility::native_host_current(
                                &root.root_visibility,
                                revision,
                                root.native_window,
                                false,
                            );
                            if visible
                                && !root.restart_admission.is_fenced()
                                && root.launcher_results.query == query
                                && tempfile_search::supported_query(&query)
                                && tempfile_search::enabled(
                                    root.enabled_plugins.as_ref(),
                                    root.enabled_capabilities.as_ref(),
                                )
                            {
                                root.refresh_launcher_results_with_viewport(
                                    query.clone(),
                                    false,
                                    cx,
                                );
                                if current && owns_focus && query == original_query
                                    && !window.has_active_dialog(cx)
                                    && window.is_window_active()
                                    && current_foreground_identity() == Some(native.identity)
                                {
                                    root.query.focus_handle(cx).focus(window, cx);
                                }
                            }
                            cx.notify();
                        });
                    }
                    Settlement::Failed(error) => {
                        view.error = Some(format!("Could not set alias: {error}"));
                    }
                }
                cx.notify();
            })
            .is_err()
            {
                let _ = entity.update(cx, |view, cx| {
                    if fallback.is_current() && fallback.matches(&view.mount) && view.pending {
                        if let Some(result) = result
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take()
                        {
                            view.pending = false;
                            view.gate = None;
                            view.focus_guard = None;
                            view.active_guard = None;
                            view.lease = None;
                            match classify_settlement(result) {
                                Settlement::Saved => {
                                    view.committed = true;
                                    view.error = Some(
                                        "Alias saved. Reopen the temporary file list to continue."
                                            .into(),
                                    );
                                }
                                Settlement::Failed(error) => {
                                    view.error = Some(format!("Could not set alias: {error}"));
                                }
                            }
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

impl Drop for AliasView {
    fn drop(&mut self) {
        self.revoke_operation();
        self.owner.retire();
    }
}

impl Render for AliasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stale = !self.committed && !self.source_current(window, cx);
        let mount = self.mount.clone();
        let save = mount.clone();
        let cancel = mount.clone();
        let path = self.action.action.clone();
        div()
            .id("tempfile-alias")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            // Let the frame scroll the full form instead of shrinking individual rows.
            .self_start()
            .gap(px(2.))
            .w_full()
            .min_w(px(0.))
            .px_2()
            .py_1()
            .child(Label::new("File path"))
            .child(
                div().id("tempfile-alias-path").w_full().min_w(px(0.)).flex_shrink_0()
                    .max_w(px(360.)).max_h(px(72.))
                    .overflow_x_scroll().overflow_y_scroll()
                    .tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(path.clone())).into()
                    })
                    .child(Label::new(self.action.action.clone()).whitespace_nowrap()),
            )
            .child(
                div().flex().flex_wrap().items_center().gap_1()
                    .child(Label::new("Alias"))
                    .child(div().flex_1().min_w(px(72.)).max_w(px(320.)).child(
                        Input::new(&self.input)
                            .aria_label("Alias")
                            .readonly(self.pending || self.committed),
                    )),
            )
            .children((!self.committed && !stale).then(|| div().text_sm().child(
                "Save renames this file to temp_<alias> and keeps its extension. The alias must pass tempfile name rules and the destination must be unused.",
            )))
            .children(self.error.clone().map(Label::new))
            .children(stale.then(|| {
                Label::new("This result is no longer current. Reopen the temporary file list.")
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("tempfile-alias-save")
                            .label("Save")
                            .disabled(self.pending || self.committed || stale)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if save.is_current() && save.matches(&view.mount) {
                                    view.save(window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("tempfile-alias-cancel")
                            .label(if self.committed { "Close" } else { "Cancel" })
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if cancel.is_current() && cancel.matches(&view.mount) {
                                    view.cancel(window, cx);
                                }
                            })),
                    ),
            )
    }
}

impl RootWindow {
    pub(super) fn open_tempfile_alias(
        &mut self,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(result) = self
            .launcher_results
            .resolve_result(generation, index, &query)
        else {
            return;
        };
        if !admitted(
            &result,
            &query,
            &path,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ) || result.action != action
            || self.restart_admission.is_fenced()
        {
            return;
        }
        let Some((row, authority)) = self.tempfile_search.receipt(generation, &query, &action)
        else {
            return;
        };
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        if let Some(existing) = self.tempfile_alias.as_ref().filter(|view| view.read(cx).open) {
            let key = floating_workspace::FloatingWindowKey::TempfileAlias;
            let (existing_mount, same_current, blocked) = {
                let existing_view = existing.read(cx);
                let existing_mount = existing_view.floating_mount_identity();
                let current_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
                let same_current = existing_view.same_request_current(
                    generation, index, &query, &action, native, current_revision, window,
                );
                let blocked = existing_view.blocks_close(cx) || existing_view.committed();
                (existing_mount, same_current, blocked)
            };
            if same_current {
                self.floating_workspace.mount(key, existing_mount);
                self.raise_floating_workspace_window(key, existing_mount, window, cx);
                cx.notify();
                return;
            }
            if blocked { return; }
            let retired = existing.update(cx, |view, _| view.retire_for_replacement(existing_mount));
            if !retired { return; }
            if self.floating_workspace.is_mounted(key, existing_mount) {
                self.floating_workspace.unmount(key);
            }
        }
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        let view = cx.new(|cx| {
            AliasView::new(
                root, native, visibility, generation, index, query, action, row, authority, window,
                cx,
            )
        });
        view.update(cx, |view, cx| {
            view.input.focus_handle(cx).focus(window, cx);
        });
        let mount = view.read(cx).floating_mount_identity();
        self.tempfile_alias = Some(view);
        let key = floating_workspace::FloatingWindowKey::TempfileAlias;
        self.floating_workspace.mount(key, mount);
        self.seed_attached_utility_size(key, cx);
        self.raise_floating_workspace_window(key, mount, window, cx);
        cx.notify();
    }
}

pub(super) fn render_current_floating_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.tempfile_alias.as_ref()?.clone();
    if !view.read(cx).open { return None; }
    let key = floating_workspace::FloatingWindowKey::TempfileAlias;
    let mount = view.read(cx).floating_mount_identity();
    if !root.floating_workspace_mount_is_current(key, mount, cx) { return None; }
    let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let preferred = root.floating_workspace.preferred_size(key, tempfile_floating::ALIAS_DEFAULT_SIZE);
    let fitted = root.floating_workspace.fitted_rect(key, preferred, available)?;
    let collapsed = view.read(cx).collapsed();
    let fitted = tempfile_floating::fit_collapsed_rect(fitted, available, collapsed);
    let title_capture = root.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Move)?;
    let resize_capture = root.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Resize)?;
    let focused = view.read(cx).owns_floating_focus(window, cx);
    let pane_focus = view.read(cx).floating_focus_handle();
    let title_focus = view.read(cx).title_focus_handle();
    let resize_focus = view.read(cx).resize_focus_handle();
    let body_scroll = view.read(cx).body_scroll_handle();
    let pending = view.read(cx).pending;
    Some(tempfile_floating::frame(key, mount, fitted, title_capture, resize_capture, "Set Tempfile Alias", pane_focus,
        title_focus, resize_focus, body_scroll, collapsed, pending, focused, view.clone(), palette, metrics, cx))
}

#[cfg(test)]
mod tests {
    use super::{
        Action, LauncherResultOrigin, LauncherSearchResult, Settlement, admitted,
        blocks_alias_close, classify_settlement,
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn alias_seed_uses_the_full_target_even_when_the_path_overflows() {
        let path = format!("{}/temp_temp_Café.作業.txt", "long-directory/".repeat(20));
        assert_eq!(super::alias_seed(&path), "Café.作業");
        assert_eq!(super::alias_seed("temp_notes"), "notes");
        assert_eq!(super::alias_seed("notes.temp_txt"), "notes");
    }

    #[test]
    fn alias_settlement_keeps_failed_drafts_and_committed_is_not_dirty() {
        assert_eq!(
            classify_settlement(Err("collision".into())),
            Settlement::Failed("collision".into())
        );
        assert_eq!(classify_settlement(Ok(())), Settlement::Saved);
        assert!(blocks_alias_close(true, true, false, "old", "new"));
        assert!(blocks_alias_close(true, false, false, "old", "new"));
        assert!(!blocks_alias_close(true, false, true, "old", "new"));
        assert!(!blocks_alias_close(true, false, false, "old", "old"));
    }

    #[test]
    fn alias_admission_rejects_saved_forged_and_disabled_rows() {
        let action = Action {
            label: "Café.txt".into(),
            desc: "Tempfile".into(),
            action: "C:\\owned\\Café.txt".into(),
            args: None,
        };
        let mut row = LauncherSearchResult {
            action: action.clone(),
            origin: LauncherResultOrigin::Provider("tempfile".into()),
            display_label: None,
            hide_description: false,
        };
        assert!(admitted(&row, "tmp list café", &action.action, None, None));
        assert!(!admitted(&row, "tmp rm café", &action.action, None, None));
        assert!(!admitted(
            &row,
            "tmp list café",
            "C:\\other.txt",
            None,
            None
        ));
        assert!(!admitted(
            &row,
            "tmp list café",
            &action.action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("tempfile".to_owned(), Vec::new())]);
        assert!(!admitted(
            &row,
            "tmp list café",
            &action.action,
            None,
            Some(&caps)
        ));
        row.origin = LauncherResultOrigin::Saved;
        assert!(!admitted(&row, "tmp list café", &action.action, None, None));
        row.origin = LauncherResultOrigin::Provider("tempfile".into());
        row.action.args = Some("unexpected".into());
        assert!(!admitted(&row, "tmp list café", &action.action, None, None));
    }

    #[test]
    fn stock_registry_exposes_set_alias_for_list_row() {
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTargetResolver,
            ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry,
            UniversalUiIntent,
        };
        let action = Action {
            label: "Café.txt".into(),
            desc: "Tempfile".into(),
            action: "C:\\owned\\Café.txt".into(),
            args: None,
        };
        let folders = HashMap::new();
        let bookmarks = HashMap::new();
        let target = ActionTargetResolver.resolve(
            &action,
            &ActionTargetResolverContext::new(&folders, &bookmarks, &[]),
        );
        let context = ActionResolutionContext::new(ActionSurface::ActionSheet, "tmp list café");
        assert!(UniversalActionRegistry.resolve(&target, &context).iter().any(|choice| choice.is_available() && matches!(&choice.operation, UniversalActionOperation::UiIntent(UniversalUiIntent::OpenTempfileAlias { path }) if path == &action.action)));
    }
}
