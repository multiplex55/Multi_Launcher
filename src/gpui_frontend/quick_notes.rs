//! Retained Quick Notes, using the canonical note cache and checked writer.
use super::*;
use multi_launcher::plugins::note::{self, Note, NotePlugin, QuickNoteDraft, QuickNoteWrite};

struct NoteReservation { flag: Arc<AtomicBool>, committed: bool }
impl NoteReservation {
    fn acquire(flag: Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()?;
        Some(Self { flag, committed: false })
    }
    fn commit(&mut self) { self.committed = true; }
}
impl Drop for NoteReservation {
    fn drop(&mut self) { if !self.committed { self.flag.store(false, Ordering::Release); } }
}

pub(super) const WAIT: &str = "Save or Cancel the Quick Notes draft before closing.";

fn notes_owner_needed(direct: bool, omni_search: bool, include_notes: bool) -> bool {
    direct || (omni_search && include_notes)
}

fn notes_wake_reprojects(query: &str, omni_allowed: bool) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let first = effective.split_whitespace().next().unwrap_or("");
    first.eq_ignore_ascii_case("note")
        || first.eq_ignore_ascii_case("notes")
        || (omni_allowed && super::omni_search::is_omni_query(query))
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    (effective.trim().eq_ignore_ascii_case("note")
        || effective.trim().eq_ignore_ascii_case("notes"))
        && enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "notes")
        && *action == note::quick_notes_action()
        && super::search_providers::search_routed(
            [&super::search_providers::QuickNotesBare::default()
                as &dyn multi_launcher::plugin::Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "notes" && row == *action)
}

#[derive(Clone)]
struct Row {
    note: Note,
    search: String,
    preview: String,
}

pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.0,
    height: 240.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.0,
    height: 150.0,
};

fn floating_workspace_key(
    mount: &utility_mount::MountReceipt,
) -> floating_workspace::FloatingWindowKey {
    floating_workspace::FloatingWindowKey::QuickNotes(
        floating_workspace::QuickNotesWindowId(mount.owner_identity()),
    )
}

fn floating_mount_identity(
    mount: &utility_mount::MountReceipt,
) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: mount.generation(),
        session_epoch: mount.owner_identity(),
    }
}

struct Draft {
    original: Option<Note>,
    baseline: String,
}

fn draft_blocks(pending: bool, baseline: Option<&str>, value: &str) -> bool {
    pending || baseline.is_some_and(|baseline| value != baseline)
}

fn settle_save(
    draft: &mut Option<Draft>,
    result: anyhow::Result<QuickNoteWrite>,
) -> (bool, Option<String>) {
    match result {
        Ok(QuickNoteWrite::Published(_)) => {
            *draft = None;
            (true, None)
        }
        Ok(QuickNoteWrite::Committed { cache_error, .. }) => {
            *draft = None;
            (
                false,
                Some(format!(
                    "Saved, but the notes list could not refresh: {cache_error:#}"
                )),
            )
        }
        Err(error) => (false, Some(format!("Could not save note: {error:#}"))),
    }
}

fn row_receipt_current(
    mount: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    issued_version: u64,
    current_version: u64,
    issued_filter: &str,
    current_filter: &str,
) -> bool {
    mount.is_current()
        && mount.matches(current)
        && issued_version == current_version
        && issued_filter == current_filter
}

fn open_row_receipt_current(
    mount: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    issued_version: u64,
    current_version: u64,
    issued_filter: &str,
    current_filter: &str,
    rows: &[Row],
    note: &Note,
) -> bool {
    row_receipt_current(
        mount,
        current,
        issued_version,
        current_version,
        issued_filter,
        current_filter,
    ) && rows.iter().any(|row| {
        &row.note == note
            && (issued_filter.is_empty()
                || row.search.contains(&issued_filter.to_lowercase()))
    })
}

pub(super) struct QuickNotesView {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    title_close_focus: FocusHandle,
    resize_focus: FocusHandle,
    filter: Entity<InputState>,
    body: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
    note_owner: Arc<Mutex<Option<Arc<NotePlugin>>>>,
    reload_error: Arc<Mutex<Option<String>>>,
    notes_wake: Arc<HashWakeSignal>,
    loading: bool,
    pending: bool,
    reload_requested: bool,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
    rows: Arc<Vec<Row>>,
    filtered: Arc<Vec<usize>>,
    version: u64,
    draft: Option<Draft>,
    scroll: gpui_kit::UniformListScrollHandle,
    message: Option<String>,
}

impl QuickNotesView {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        note_owner: Arc<Mutex<Option<Arc<NotePlugin>>>>,
        reload_error: Arc<Mutex<Option<String>>>,
        notes_wake: Arc<HashWakeSignal>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter notes"));
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6));
        let subscriptions = vec![
            cx.subscribe(&filter, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.reproject(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&body, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let target_slug = view.draft_target_slug(cx);
                    if let Some(slug) = target_slug {
                        let root = view.root.clone();
                        let _ = root.update(cx, |root, _| root.note_remove.revoke_if_slug(&slug));
                    }
                    cx.notify();
                }
            }),
        ];
        let mut view = Self {
            open: true,
            root,
            host: window.window_handle(),
            native,
            visibility,
            admission,
            owner,
            mount,
            focus: cx.focus_handle(),
            title_close_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            filter,
            body,
            _subscriptions: subscriptions,
            note_owner,
            reload_error,
            notes_wake,
            loading: false,
            pending: false,
            reload_requested: false,
            focus_guard: None,
            activation_guard: None,
            rows: Arc::new(Vec::new()),
            filtered: Arc::new(Vec::new()),
            version: 0,
            draft: None,
            scroll: gpui_kit::UniformListScrollHandle::default(),
            message: None,
        };
        view.refresh(cx);
        view
    }
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        draft_blocks(
            self.pending,
            self.draft.as_ref().map(|draft| draft.baseline.as_str()),
            self.body.read(cx).value().as_str(),
        )
    }
    pub(super) fn floating_workspace_key(&self) -> floating_workspace::FloatingWindowKey {
        floating_workspace_key(&self.mount)
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_mount_identity(&self.mount)
    }
    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open && self.mount.is_current() && self.floating_mount_identity() == mount
    }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }
    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.title_close_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.owns_floating_focus(window, cx)
    }
    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_some() {
            self.body.focus_handle(cx).focus(window, cx);
        } else {
            self.filter.focus_handle(cx).focus(window, cx);
        }
    }
    fn floating_close_button(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new("quick-notes-window-close")
            .label("Close")
            .track_focus(&self.title_close_focus)
            .tab_index(0)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.floating_workspace_key() == key && view.floating_mount_is_current(mount) {
                    view.close(window, cx);
                }
            }))
            .into_any_element()
    }
    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_content(window, cx);
        }
    }
    fn draft_target_slug(&self, cx: &App) -> Option<String> {
        let draft = self.draft.as_ref()?;
        if let Some(original) = &draft.original {
            return Some(original.slug.clone());
        }
        let body = self.body.read(cx).value().to_string();
        let title = body.lines().next()?;
        let slug = multi_launcher::common::slug::slugify(title);
        (!slug.is_empty()).then_some(slug)
    }
    pub(super) fn owns_removal_slug(&self, slug: &str, cx: &App) -> bool {
        self.open
            && self.mount.is_current()
            && self.draft_target_slug(cx).as_deref() == Some(slug)
    }
    fn reproject(&mut self, cx: &App) {
        let filter = self.filter.read(cx).value().to_lowercase();
        self.filtered = Arc::new(
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    (filter.is_empty() || row.search.contains(&filter)).then_some(index)
                })
                .collect(),
        );
    }
    pub(super) fn open_receipt_current(
        &self,
        mount: &utility_mount::MountReceipt,
        version: u64,
        filter: &str,
        note: &Note,
        cx: &App,
    ) -> bool {
        self.open
            && self.draft.is_none()
            && !self.pending
            && open_row_receipt_current(
                mount,
                &self.mount,
                version,
                self.version,
                filter,
                self.filter.read(cx).value().as_str(),
                &self.rows,
                note,
            )
    }
    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if !self.open || !self.owns_floating_focus(window, cx) || !self.current(window, cx) {
            return false;
        }
        if !held && !self.pending {
            if self.draft.is_some() {
                if self.blocks_close(cx) {
                    self.message = Some(WAIT.into());
                    cx.notify();
                    return true;
                }
                self.draft = None;
                self.message = None;
                if self.reload_requested {
                    self.reload_requested = false;
                    self.refresh(cx);
                }
                self.filter.focus_handle(cx).focus(window, cx);
            } else {
                self.close(window, cx);
            }
            cx.notify();
        }
        true
    }
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) {
            return;
        }
        if self.blocks_close(cx) {
            self.message = Some(WAIT.into());
            cx.notify();
            return;
        }
        let owns = self.owns_floating_focus(window, cx);
        let focus = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let root = self.root.clone();
        let entity = cx.entity_id();
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.open = false;
        self.owner.retire();
        self.draft = None;
        if owns {
            window.defer(cx, move |window, app| {
                let _ =
                    root.update(app, |root, cx| {
                        let valid =
                            root.quick_notes_view.as_ref().is_some_and(|view| {
                                view.entity_id() == entity && !view.read(cx).open
                            }) && root.root_window.is_some_and(|host| {
                                host.window_id() == window.window_handle().window_id()
                            }) && native.is_some_and(|native| {
                                root.native_window == Some(native)
                                    && current_foreground_identity() == Some(native.identity)
                                    && json_utility::native_host_current(
                                        &root.root_visibility,
                                        revision,
                                        Some(native),
                                        false,
                                    )
                            }) && window.is_window_active()
                                && !window.has_active_dialog(cx)
                                && root.action_sheet.is_none()
                                && root.context_favorite_popup.is_none()
                                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                && window
                                    .focused(cx)
                                    .is_none_or(|current| focus.contains(&current, window));
                        if valid {
                            root.query.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    });
            });
        }
        cx.notify();
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &self.visibility,
                        self.visibility.request_revision.load(Ordering::Acquire),
                        Some(native),
                        false,
                    )
            })
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        if self.loading || self.draft.is_some() {
            self.reload_requested = true;
            return;
        }
        if self
            .note_owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none()
        {
            self.message = Some("Loading notes…".into());
            cx.notify();
            return;
        }
        self.loading = true;
        let mount = self.mount.clone();
        let task = cx.background_executor().spawn(async move {
            note::note_cache_snapshot_with_version().map(|(version, notes)| {
                (
                    version,
                    notes
                        .into_iter()
                        .map(|note| Row {
                            search: note::quick_note_search_text(&note),
                            preview: note::quick_note_preview(&note.content),
                            note,
                        })
                        .collect::<Vec<_>>(),
                )
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.loading = false;
                if !mount.is_current() || !mount.matches(&view.mount) || !view.open {
                    if view.open {
                        view.refresh(cx);
                    }
                    return;
                }
                if view.draft.is_some() {
                    view.reload_requested = true;
                    return;
                }
                match result {
                    Ok((version, rows)) => {
                        view.version = version;
                        view.rows = Arc::new(rows);
                        view.reproject(cx);
                        view.message = view
                            .reload_error
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .as_ref()
                            .map(|error| format!("Could not refresh notes: {error}"));
                    }
                    Err(error) => view.message = Some(format!("Could not load notes: {error:#}")),
                }
                if std::mem::take(&mut view.reload_requested) {
                    view.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn begin_edit(&mut self, original: Option<Note>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.draft.is_some() || !self.current(window, cx) {
            return;
        }
        if let Some(slug) = original.as_ref().map(|note| note.slug.clone()) {
            let root = self.root.clone();
            let _ = root.update(cx, |root, _| root.note_remove.revoke_if_slug(&slug));
        }
        let baseline = original
            .as_ref()
            .map_or_else(String::new, |note| note.content.clone());
        self.body
            .update(cx, |body, cx| body.set_value(baseline.clone(), window, cx));
        self.draft = Some(Draft { original, baseline });
        self.body.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.current(window, cx) {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let original = draft.original.clone();
        let content = self.body.read(cx).value().to_string();
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.body.focus_handle(cx).focus(window, cx);
        self.pending = true;
        self.body.update(cx, |body, cx| body.set_readonly(true, cx));
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let mount = self.mount.clone();
        let admission = self.admission.clone();
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let visibility = self.visibility.clone();
        let native = self.native;
        let task = cx.background_executor().spawn(async move {
            let draft = match original.as_ref() {
                Some(original) => QuickNoteDraft::Edit {
                    original,
                    content: &content,
                },
                None => QuickNoteDraft::New(&content),
            };
            let result = note::write_quick_note_if(draft, || {
                mount.is_current()
                    && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, native, false)
                    && lease.load(Ordering::Acquire)
                    && native.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    })
            });
            (permit, result)
        });
        let receipt = self.mount.clone();
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let committed = weak
                .update(cx, |view, cx| {
                    if !receipt.is_current() || !receipt.matches(&view.mount) {
                        return false;
                    }
                    view.pending = false;
                    view.focus_guard = None;
                    view.activation_guard = None;
                    view.body
                        .update(cx, |body, cx| body.set_readonly(false, cx));
                    let (refresh, message) = settle_save(&mut view.draft, result);
                    view.message = message;
                    if refresh {
                        view.notes_wake.notify();
                        view.refresh(cx);
                    }
                    cx.notify();
                    view.draft.is_none()
                })
                .unwrap_or(false);
            if committed {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if receipt.is_current()
                            && receipt.matches(&view.mount)
                            && view.draft.is_none()
                            && view.body.focus_handle(cx).is_focused(window)
                            && view.current(window, cx)
                        {
                            view.filter.focus_handle(cx).focus(window, cx);
                        }
                    });
                });
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }
}

pub(super) fn floating_frame(
    view: Entity<QuickNotesView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let resize_focus = view.read(cx).resize_focus_handle();
    let title_payload = super::FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: fitted,
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = super::FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let close_button = view.update(cx, |view, cx| view.floating_close_button(key, mount, cx));
    let title_bar = div()
        .id("quick-notes-floating-titlebar")
        .role(Role::Group)
        .aria_label("Quick Notes title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(36.0))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(
            div()
                .id("quick-notes-floating-drag-region")
                .role(Role::Group)
                .aria_label("Quick Notes title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Quick Notes").text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("quick-notes-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Quick Notes window")
        .key_context("QuickNotesWindow")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(
                    &resize_mouse_down,
                    event.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    let focused = view.read(cx).owns_floating_focus(window, cx);
    floating_workspace::floating_frame(
        SharedString::from("quick-notes-floating-frame"),
        "Quick Notes floating window",
        fitted,
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        div()
            .id("quick-notes-floating-content")
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .child(view.clone())
            .child(resize_handle),
    )
    .key_context("QuickNotesWindow")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<super::FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(
                key,
                &payload,
                event.event.position,
                cx,
            );
        },
    ))
    .into_any_element()
}

impl Drop for QuickNotesView {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

impl Render for QuickNotesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div()
            .id("quick-notes-pane")
            .key_context("QuickNotesPane")
            .track_focus(&self.focus)
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.owns_floating_focus(window, cx) {
                        let root = view.root.clone();
                        let latched = root
                            .update(cx, |root, _| {
                                let was = root.pane_escape_latched;
                                root.pane_escape_latched = true;
                                was
                            })
                            .unwrap_or(true);
                        if !latched {
                            view.handle_escape(window, cx, false);
                        }
                        cx.stop_propagation();
                    }
                }),
            )
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_3()
            .overflow_hidden();
        if let Some(message) = &self.message {
            panel = panel.child(
                div()
                    .id("quick-notes-status")
                    .flex_shrink_0()
                    .w_full()
                    .max_h(px(24.0))
                    .overflow_y_scroll()
                    .child(Label::new(message.clone())),
            );
        }
        if self.loading {
            panel = panel.child(Label::new("Loading notes…"));
        }
        if self.draft.is_some() {
            panel = panel
                .child(
                    Textarea::new(&self.body)
                        .flex_1()
                        .min_h(px(0.0))
                        .aria_label("Note text"),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(
                            Button::new("quick-notes-save")
                                .label("Save")
                                .disabled(self.pending)
                                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                        )
                        .child(
                            Button::new("quick-notes-cancel")
                                .label("Cancel")
                                .disabled(self.pending)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    if view.current(window, cx) && !view.pending {
                                        view.draft = None;
                                        view.message = None;
                                        if view.reload_requested {
                                            view.reload_requested = false;
                                            view.refresh(cx);
                                        }
                                        view.filter.focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                );
        } else {
            let rows = self.rows.clone();
            let filtered = self.filtered.clone();
            let count = filtered.len();
            let weak = cx.entity().downgrade();
            let issuing_filter = self.filter.read(cx).value().to_string();
            let mount = self.mount.clone();
            let version = self.version;
            panel = panel
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(Input::new(&self.filter).flex_1().aria_label("Filter notes"))
                        .child(Button::new("quick-notes-add").label("Add note").on_click(
                            cx.listener(|view, _, window, cx| view.begin_edit(None, window, cx)),
                        )),
                );
            let list = gpui_kit::uniform_list("quick-notes-list", count, move |range, _, _| {
                range
                    .filter_map(|index| {
                        let row = rows.get(*filtered.get(index)?)?.clone();
                        let expected = row.note.clone();
                        let owner = weak.clone();
                        let receipt = mount.clone();
                        let issuing_filter = issuing_filter.clone();
                        let open_owner = owner.clone();
                        let open_note = expected.clone();
                        let open_receipt = receipt.clone();
                        let open_filter = issuing_filter.clone();
                        let title = row.note.alias.as_ref().unwrap_or(&row.note.title).clone();
                        Some(
                            div()
                                .h(px(90.0))
                                .w_full()
                                .flex()
                                .flex_col()
                                .child(
                                    Button::new(SharedString::from(format!("quick-note-{index}")))
                                        .label(title)
                                        .on_click(move |_, window, cx| {
                                            let _ = owner.update(cx, |view, cx| {
                                                if row_receipt_current(
                                                    &receipt,
                                                    &view.mount,
                                                    version,
                                                    view.version,
                                                    &issuing_filter,
                                                    view.filter.read(cx).value().as_str(),
                                                ) && view
                                                    .rows
                                                    .iter()
                                                    .any(|row| row.note == expected)
                                                {
                                                    view.begin_edit(
                                                        Some(expected.clone()),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }),
                                )
                                .child(
                                    Label::new(row.preview).id(SharedString::from(format!(
                                        "quick-note-preview-{index}"
                                    ))),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "quick-note-open-{index}"
                                    )))
                                    .label("Open")
                                    .on_click(
                                        move |_, window, cx| {
                                            let owner = open_owner.clone();
                                            let note = open_note.clone();
                                            let mount = open_receipt.clone();
                                            let filter = open_filter.clone();
                                            let _ = owner.update(cx, |view, cx| {
                                                if !view.open_receipt_current(
                                                    &mount, version, &filter, &note, cx,
                                                ) || !view.current(window, cx)
                                                {
                                                    return;
                                                }
                                                let root = view.root.clone();
                                                window.defer(cx, move |window, app| {
                                                    let _ = root.update(app, |root, cx| {
                                                        root.open_checked_note(
                                                            note,
                                                            version,
                                                            super::note_editor::OpenOrigin::Quick {
                                                                mount,
                                                                version,
                                                                filter,
                                                            },
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                });
                                            });
                                        },
                                    ),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h(px(0.0))
            .w_full();
            panel = panel.child(list);
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn ensure_notes_owner(&mut self, _cx: &mut Context<Self>) {
        let direct = self
            .enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains("notes"));
        let omni = self
            .enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains("omni_search"));
        if !notes_owner_needed(
            direct,
            omni,
            self.search_catalog.providers.omni.settings().include_notes,
        ) {
            return;
        }
        let Some(mut reservation) = NoteReservation::acquire(self.search_catalog.providers.notes_started.clone()) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let owner = self.search_catalog.providers.notes_owner();
        let wake = self.search_catalog.providers.notes_wake.clone();
        let errors = self.search_catalog.providers.notes_error.clone();
        let settings = self.search_catalog.note_provider_settings.clone();
        let admission = self.restart_admission.clone();
        let worker_wake = wake.clone();
        let mut worker = self.search_catalog.providers.notes_worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let task = std::thread::Builder::new().name("gpui-notes-start".into()).spawn(move || {
            let _permit = permit;
            if admission.is_fenced() { return; }
            let callback_wake = worker_wake.clone();
            let mut plugin = NotePlugin::new_with_wake(move |result| {
                *errors
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = result.err();
                callback_wake.notify();
            });
            if let Some(settings) = settings {
                multi_launcher::plugin::Plugin::apply_settings(&mut plugin, &settings);
            }
            if admission.is_fenced() { return; }
            let plugin = Arc::new(plugin);
            *owner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(plugin);
            reservation.commit();
            worker_wake.notify();
        });
        match task { Ok(task) => worker.push(task), Err(error) => { log::error!("Could not start Notes owner: {error}"); } }
    }

    pub(super) fn start_notes_owner(&mut self, cx: &mut Context<Self>) {
        self.ensure_notes_owner(cx);
        let wake = self.search_catalog.providers.notes_wake.clone();
        cx.spawn(async move |weak, cx| {
            while wake.wait().await {
                if weak
                    .update(cx, |root, cx| {
                        if root.restart_admission.is_fenced() {
                            return;
                        }
                        if let Some(view) = root.quick_notes_view.clone() {
                            view.update(cx, |view, cx| view.refresh(cx));
                        }
                        let query = root.query.read(cx).value().to_string();
                        let omni = super::omni_search::notes_enabled(
                            root.enabled_plugins.as_ref(),
                            root.enabled_capabilities.as_ref(),
                            root.search_catalog.providers.omni.settings().include_notes,
                        );
                        if notes_wake_reprojects(&query, omni) {
                            if !(omni
                                && super::omni_search::is_omni_query(&query)
                                && root.external_launch.defer_notes_wake_for_omni())
                            {
                                root.refresh_launcher_results_with_viewport(query, false, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn open_quick_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self
                .native_window
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            return;
        }
        let view = if let Some(view) = &self.quick_notes_view {
            let view = view.clone();
            view.update(cx, |view, cx| {
                if !view.open {
                    view.open = true;
                    view.mount = view.owner.attach();
                    view.refresh(cx);
                }
                if view.draft.is_some() {
                    view.body.focus_handle(cx).focus(window, cx);
                } else {
                    view.filter.focus_handle(cx).focus(window, cx);
                }
            });
            view
        } else {
            let root = cx.entity().downgrade();
            let native = self.native_window;
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let note_owner = self.search_catalog.providers.notes_owner();
            let reload_error = self.search_catalog.providers.notes_error.clone();
            let notes_wake = self.search_catalog.providers.notes_wake.clone();
            let view = cx.new(|cx| {
                QuickNotesView::new(
                    window,
                    cx,
                    root,
                    native,
                    visibility,
                    admission,
                    note_owner,
                    reload_error,
                    notes_wake,
                )
            });
            view.update(cx, |view, cx| {
                view.filter.focus_handle(cx).focus(window, cx)
            });
            self.quick_notes_view = Some(view.clone());
            view
        };
        let (key, mount) = {
            let view = view.read(cx);
            (view.floating_workspace_key(), view.floating_mount_identity())
        };
        self.floating_workspace.mount(key, mount);
        self.raise_floating_workspace_window(key, mount, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        current_provider, draft_blocks, notes_owner_needed, notes_wake_reprojects,
        row_receipt_current,
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn bare_notes_admission_rejects_typed_disabled_and_forged_rows() {
        let action = multi_launcher::plugins::note::quick_notes_action();
        assert!(current_provider("NoTeS", &action, None, None));
        let routed = super::super::search_providers::search_routed(
            [&super::super::search_providers::QuickNotesBare::default()
                as &dyn multi_launcher::plugin::Plugin],
            "kind:note note",
            None,
            None,
        );
        assert_eq!(routed.len(), 1);
        assert!(current_provider("kind:note note", &routed[0].1, None, None));
        assert!(!current_provider("note list", &action, None, None));
        assert!(!current_provider(
            "note",
            &action,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_provider(
            "note",
            &action,
            None,
            Some(&HashMap::from([("notes".into(), vec![])]))
        ));
        let mut forged = action;
        forged.args = Some("other".into());
        assert!(!current_provider("note", &forged, None, None));
    }

    #[test]
    fn notes_start_reservation_is_single_and_failed_start_is_retryable() {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = super::NoteReservation::acquire(flag.clone()).unwrap();
        assert!(super::NoteReservation::acquire(flag.clone()).is_none());
        drop(first);
        let mut second = super::NoteReservation::acquire(flag.clone()).unwrap();
        second.commit();
        drop(second);
        assert!(super::NoteReservation::acquire(flag).is_none());
    }

    #[test]
    fn omni_notes_owner_and_wake_are_independent_of_direct_gate() {
        assert!(notes_owner_needed(false, true, true));
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let initially_disabled = HashMap::from([("omni_search".to_owned(), Vec::new())]);
        assert!(!super::super::omni_search::notes_enabled(
            Some(&enabled),
            Some(&initially_disabled),
            true
        ));
        assert!(notes_owner_needed(
            false,
            enabled.contains("omni_search"),
            true
        ));
        assert!(super::super::omni_search::notes_enabled(
            Some(&enabled),
            None,
            true
        ));
        assert!(!notes_owner_needed(false, true, false));
        assert!(!notes_owner_needed(false, false, true));
        assert!(notes_owner_needed(true, false, false));
        assert!(notes_wake_reprojects("kind:omni o missing", true));
        assert!(!notes_wake_reprojects("o missing", false));
        assert!(!notes_wake_reprojects("= 2+2", true));
    }

    #[test]
    fn draft_and_row_receipts_reject_pending_dirty_and_stale() {
        assert!(!draft_blocks(false, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some("saved"), "changed"));
        assert!(draft_blocks(true, Some("saved"), "saved"));
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        assert!(row_receipt_current(&mount, &mount, 1, 1, "a", "a"));
        assert!(!row_receipt_current(&mount, &mount, 1, 2, "a", "a"));
        assert!(!row_receipt_current(&mount, &mount, 1, 1, "a", "b"));
        owner.retire();
        assert!(!row_receipt_current(&mount, &mount, 1, 1, "a", "a"));
    }

    fn note(slug: &str, path: &str) -> super::Note {
        super::Note {
            title: slug.into(),
            path: path.into(),
            content: format!("# {slug}"),
            tags: vec![],
            links: vec![],
            slug: slug.into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        }
    }

    #[test]
    fn quick_note_open_receipt_keeps_exact_row_and_rejects_replaced_projection() {
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let expected = note("alpha", "alpha.md");
        let rows = vec![super::Row {
            note: expected.clone(),
            search: "alpha meeting notes".into(),
            preview: "meeting notes".into(),
        }];
        assert!(super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &note("alpha", "replacement.md"),
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            8,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "other",
            &rows,
            &expected,
        ));
        let _replacement = owner.attach();
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
    }

    #[test]
    fn dirty_quick_note_draft_blocks_close_until_unchanged_or_pending_write_settles() {
        assert!(!draft_blocks(false, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some("saved"), "changed"));
        assert!(draft_blocks(true, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some(""), "new note"));
    }

    #[test]
    fn quick_notes_frame_reopen_raises_retained_mount_and_revokes_stale_capture() {
        use super::super::floating_workspace::{
            FloatingRect, FloatingWorkspace, FloatingWindowKey, MountIdentity,
            NoteEditorWindowId, PointerKind,
        };

        let owner = super::super::utility_mount::MountOwner::default();
        let first_receipt = owner.attach();
        let key = super::floating_workspace_key(&first_receipt);
        let first_mount = super::floating_mount_identity(&first_receipt);
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(key, first_mount);
        let editor = FloatingWindowKey::NoteEditor(NoteEditorWindowId(41));
        workspace.mount(
            editor,
            MountIdentity {
                generation: 1,
                session_epoch: 1,
            },
        );
        assert!(workspace.raise(key));
        assert_eq!(workspace.focused_window(), Some(key));

        let preferred = super::super::PreferredWindowSize {
            width: 412.0,
            height: 286.0,
        };
        assert!(workspace.set_preferred_size(key, preferred));
        let capture = workspace.reserve_capture(key, first_mount, PointerKind::Move).unwrap();
        let rect = super::super::floating_workspace::FittedFloatingRect {
            requested: FloatingRect {
                x: 20.0,
                y: 20.0,
                width: preferred.width,
                height: preferred.height,
            },
            fitted: FloatingRect {
                x: 20.0,
                y: 20.0,
                width: preferred.width,
                height: preferred.height,
            },
        };
        assert!(workspace.begin_capture(capture, 24.0, 28.0, rect));
        assert!(workspace.capture_is_current(capture));
        owner.retire();
        assert!(!first_receipt.is_current());
        workspace.unmount(key);
        assert!(!workspace.capture_is_current(capture));

        let reopened_receipt = owner.attach();
        let reopened_mount = super::floating_mount_identity(&reopened_receipt);
        assert_eq!(super::floating_workspace_key(&reopened_receipt), key);
        assert_ne!(first_mount, reopened_mount);
        workspace.mount(key, reopened_mount);
        assert!(!workspace.capture_is_current(capture));
        assert!(workspace.active_capture().is_none());
        assert_eq!(workspace.focused_window(), Some(key));
        assert_eq!(
            workspace.preferred_size(key, super::FLOATING_DEFAULT_SIZE),
            preferred
        );

        let other_key = super::floating_workspace_key(
            &super::super::utility_mount::MountOwner::default().attach(),
        );
        assert_ne!(other_key, key);
    }

    #[test]
    fn save_settlement_keeps_retry_draft_but_retires_committed_draft() {
        let mut draft = Some(super::Draft {
            original: None,
            baseline: String::new(),
        });
        let (refresh, message) = super::settle_save(&mut draft, Err(anyhow::anyhow!("conflict")));
        assert!(!refresh && message.is_some() && draft.is_some());
        let note = multi_launcher::plugins::note::Note {
            title: "Title".into(),
            path: "title.md".into(),
            content: "# Title".into(),
            tags: vec![],
            links: vec![],
            slug: "title".into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        };
        let (refresh, message) = super::settle_save(
            &mut draft,
            Ok(multi_launcher::plugins::note::QuickNoteWrite::Committed {
                note,
                cache_error: anyhow::anyhow!("cache"),
            }),
        );
        assert!(!refresh && message.is_some() && draft.is_none());
    }
}
