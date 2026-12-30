//! Retained floating forms for checked Folder and Bookmark authoring.
use super::*;
use multi_launcher::plugins::{bookmarks::BookmarkEntry, folders::FolderEntry};

pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 380.0,
    height: 250.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.0,
    height: 210.0,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FormTicket {
    pub(super) key: floating_workspace::FloatingWindowKey,
    pub(super) mount: floating_workspace::MountIdentity,
    pub(super) serial: u64,
}

enum FormSource {
    Folder {
        receipt: folder_authoring::Receipt,
        entry: FolderEntry,
    },
    Bookmark {
        receipt: bookmark_authoring::Receipt,
        entry: BookmarkEntry,
        review: bookmark_authoring::Review,
        authored_alias: String,
    },
}

struct Form {
    kind: floating_workspace::FolderBookmarkFormKind,
    source: FormSource,
    serial: u64,
    mount_receipt: utility_mount::MountReceipt,
    mount: floating_workspace::MountIdentity,
    mounted: bool,
    alias: Entity<InputState>,
    url: Option<Entity<InputState>>,
    _url_change: Option<Subscription>,
    initial_alias: String,
    scroll: ScrollHandle,
    target_scroll: ScrollHandle,
    owner_focus: FocusHandle,
    pane_focus: FocusHandle,
    close_focus: FocusHandle,
    resize_focus: FocusHandle,
}

#[derive(Default)]
pub(super) struct State {
    owner: utility_mount::MountOwner,
    form: Option<Form>,
}

impl Form {
    fn key(&self) -> floating_workspace::FloatingWindowKey {
        floating_workspace::FloatingWindowKey::FolderBookmarkForm(self.kind)
    }

    fn ticket(&self) -> FormTicket {
        FormTicket {
            key: self.key(),
            mount: self.mount,
            serial: self.serial,
        }
    }

    fn title(&self) -> &'static str {
        match self.kind {
            floating_workspace::FolderBookmarkFormKind::FolderAlias => "Set Folder Alias",
            floating_workspace::FolderBookmarkFormKind::BookmarkAdd => "Add Bookmark",
            floating_workspace::FolderBookmarkFormKind::BookmarkAlias => "Set Bookmark Alias",
        }
    }

    pub(super) fn is_current(&self, ticket: FormTicket) -> bool {
        self.mounted
            && self.ticket() == ticket
            && self.mount_receipt.is_current()
            && self.mount_receipt.generation() == ticket.mount.generation
            && self.mount_receipt.owner_identity() == ticket.mount.session_epoch
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.owner_focus.contains_focused(window, cx)
            || self.pane_focus.contains_focused(window, cx)
            || self.close_focus.contains_focused(window, cx)
            || self.resize_focus.contains_focused(window, cx)
    }

    fn composing(&self, window: &mut Window, cx: &mut Context<RootWindow>) -> bool {
        self.url.iter().chain([&self.alias]).any(|field| {
            field.focus_handle(cx).is_focused(window)
                && field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        })
    }

    fn focus_default(&self, window: &mut Window, cx: &mut Context<RootWindow>) {
        match self.kind {
            floating_workspace::FolderBookmarkFormKind::BookmarkAdd => {
                if let Some(url) = &self.url {
                    url.focus_handle(cx).focus(window, cx);
                } else {
                    self.alias.focus_handle(cx).focus(window, cx);
                }
            }
            floating_workspace::FolderBookmarkFormKind::FolderAlias
            | floating_workspace::FolderBookmarkFormKind::BookmarkAlias => {
                self.alias.focus_handle(cx).focus(window, cx);
            }
        }
    }
}

impl State {
    pub(super) fn current_ticket(&self) -> Option<FormTicket> {
        self.form.as_ref().filter(|form| form.mounted).map(Form::ticket)
    }

    pub(super) fn ticket_for(&self, key: floating_workspace::FloatingWindowKey, mount: floating_workspace::MountIdentity) -> Option<FormTicket> {
        self.current_ticket().filter(|ticket| ticket.key == key && ticket.mount == mount)
    }

    pub(super) fn is_current(&self, key: floating_workspace::FloatingWindowKey, mount: floating_workspace::MountIdentity) -> bool {
        self.form.as_ref().is_some_and(|form| {
            form.key() == key && form.is_current(FormTicket { key, mount, serial: form.serial })
        })
    }

    pub(super) fn is_ticket_current(&self, ticket: FormTicket) -> bool {
        self.form_for_ticket(ticket).is_some()
    }

    fn open_folder(&mut self, receipt: folder_authoring::Receipt, entry: FolderEntry, window: &mut Window, cx: &mut Context<RootWindow>) -> FormTicket {
        let kind = floating_workspace::FolderBookmarkFormKind::FolderAlias;
        let same = self.form.as_ref().is_some_and(|form| form.kind == kind && form.serial == receipt.serial);
        if same {
            let form = self.form.as_mut().expect("same form checked");
            form.source = FormSource::Folder { receipt, entry: entry.clone() };
            form.alias.update(cx, |input, cx| input.set_value(entry.alias.clone().unwrap_or_default(), window, cx));
            form.initial_alias = form.alias.read(cx).value().to_string();
        } else {
            let alias = cx.new(|cx| InputState::new(window, cx).default_value(entry.alias.clone().unwrap_or_default()));
            let initial_alias = alias.read(cx).value().to_string();
            self.form = Some(Form {
                kind,
                serial: receipt.serial,
                source: FormSource::Folder { receipt, entry: entry.clone() },
                mount_receipt: self.owner.attach(),
                mount: floating_workspace::MountIdentity { generation: 0, session_epoch: 0 },
                mounted: false,
                alias,
                url: None,
                _url_change: None,
                initial_alias,
                scroll: ScrollHandle::new(),
                target_scroll: ScrollHandle::new(),
                owner_focus: cx.focus_handle(),
                pane_focus: cx.focus_handle(),
                close_focus: cx.focus_handle(),
                resize_focus: cx.focus_handle(),
            });
        }
        self.attach_current()
    }

    fn open_bookmark(&mut self, receipt: bookmark_authoring::Receipt, entry: BookmarkEntry, alias_draft: Option<String>, review: bookmark_authoring::Review, window: &mut Window, cx: &mut Context<RootWindow>) -> FormTicket {
        let kind = match review {
            bookmark_authoring::Review::Add => floating_workspace::FolderBookmarkFormKind::BookmarkAdd,
            bookmark_authoring::Review::Alias => floating_workspace::FolderBookmarkFormKind::BookmarkAlias,
            bookmark_authoring::Review::Remove => unreachable!("Remove remains modal"),
        };
        let authored_alias = alias_draft.unwrap_or_else(|| entry.alias.clone().unwrap_or_default());
        let same = self.form.as_ref().is_some_and(|form| form.kind == kind && form.serial == receipt.serial);
        if same {
            let form = self.form.as_mut().expect("same form checked");
            form.source = FormSource::Bookmark { receipt, entry: entry.clone(), review, authored_alias: authored_alias.clone() };
            form.alias.update(cx, |input, cx| input.set_value(authored_alias.clone(), window, cx));
            if let Some(url) = &form.url {
                url.update(cx, |input, cx| input.set_value(entry.url.clone(), window, cx));
            }
            form.initial_alias = form.alias.read(cx).value().to_string();
        } else {
            let alias = cx.new(|cx| InputState::new(window, cx).default_value(authored_alias.clone()));
            let initial_alias = alias.read(cx).value().to_string();
            let url = matches!(review, bookmark_authoring::Review::Add)
                .then(|| cx.new(|cx| InputState::new(window, cx).default_value(entry.url.clone())));
            self.form = Some(Form {
                kind,
                serial: receipt.serial,
                source: FormSource::Bookmark { receipt, entry, review, authored_alias: authored_alias.clone() },
                mount_receipt: self.owner.attach(),
                mount: floating_workspace::MountIdentity { generation: 0, session_epoch: 0 },
                mounted: false,
                alias,
                url,
                _url_change: None,
                initial_alias,
                scroll: ScrollHandle::new(),
                target_scroll: ScrollHandle::new(),
                owner_focus: cx.focus_handle(),
                pane_focus: cx.focus_handle(),
                close_focus: cx.focus_handle(),
                resize_focus: cx.focus_handle(),
            });
        }
        self.attach_current()
    }

    fn attach_current(&mut self) -> FormTicket {
        let receipt = self.owner.attach();
        let form = self.form.as_mut().expect("a form was just installed");
        form.mount = floating_workspace::MountIdentity {
            generation: receipt.generation(),
            session_epoch: receipt.owner_identity(),
        };
        form.mount_receipt = receipt;
        form.mounted = true;
        form.ticket()
    }

    fn form_for_ticket(&self, ticket: FormTicket) -> Option<&Form> {
        self.form.as_ref().filter(|form| form.is_current(ticket))
    }

    pub(super) fn clear_folder_if_serial(&mut self, serial: u64, workspace: &mut floating_workspace::FloatingWorkspace) {
        self.clear_if_serial(floating_workspace::FolderBookmarkFormKind::FolderAlias, serial, workspace);
    }

    pub(super) fn clear_bookmark_if_serial(&mut self, serial: u64, workspace: &mut floating_workspace::FloatingWorkspace) {
        let kind = self.form.as_ref().map(|form| form.kind);
        if matches!(kind, Some(floating_workspace::FolderBookmarkFormKind::BookmarkAdd | floating_workspace::FolderBookmarkFormKind::BookmarkAlias)) {
            if let Some(form) = self.form.as_ref().filter(|form| form.serial == serial) {
                workspace.unmount(form.key());
                self.form = None;
                self.owner.retire();
            }
        }
    }

    fn clear_if_serial(&mut self, kind: floating_workspace::FolderBookmarkFormKind, serial: u64, workspace: &mut floating_workspace::FloatingWorkspace) {
        let Some(form) = self.form.as_ref().filter(|form| form.kind == kind && form.serial == serial) else { return; };
        workspace.unmount(form.key());
        self.form = None;
        self.owner.retire();
    }

    pub(super) fn unmount_submitted(&mut self, ticket: FormTicket, workspace: &mut floating_workspace::FloatingWorkspace) -> bool {
        let Some(form) = self.form_for_ticket(ticket) else { return false; };
        workspace.unmount(form.key());
        if let Some(form) = self.form.as_mut() { form.mounted = false; }
        true
    }

    pub(super) fn focus_default(&self, ticket: FormTicket, window: &mut Window, cx: &mut Context<RootWindow>) {
        if let Some(form) = self.form_for_ticket(ticket) { form.focus_default(window, cx); }
    }

    pub(super) fn owns_focus(&self, ticket: FormTicket, window: &Window, cx: &App) -> bool {
        self.form_for_ticket(ticket).is_some_and(|form| form.owns_focus(window, cx))
    }

    pub(super) fn resize_focus_is_focused(&self, ticket: FormTicket, window: &Window) -> bool {
        self.form_for_ticket(ticket).is_some_and(|form| form.resize_focus.is_focused(window))
    }

    pub(super) fn focus_resize(&self, ticket: FormTicket, window: &mut Window, cx: &mut Context<RootWindow>) {
        if let Some(form) = self.form_for_ticket(ticket) { form.resize_focus.focus(window, cx); }
    }
}

#[derive(IntoElement)]
pub(super) struct AttachedForm {
    root: WeakEntity<RootWindow>,
    ticket: FormTicket,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedForm {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                root.render_folder_bookmark_attached_form(self.ticket, window, cx, self.metrics, self.palette)
            })
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl RootWindow {
    pub(super) fn folder_bookmark_attached_form(
        &self,
        cx: &Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AttachedForm> {
        let ticket = self.folder_bookmark_forms.current_ticket()?;
        Some(AttachedForm { root: cx.weak_entity(), ticket, metrics, palette })
    }

    #[inline(never)]
    fn render_folder_bookmark_attached_form(&mut self, ticket: FormTicket, window: &Window, cx: &mut Context<Self>, metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette) -> Option<AnyElement> {
        let key = ticket.key;
        let mount = ticket.mount;
        if !self.floating_workspace_mount_is_current(key, mount, cx) { return None; }
        let available = self.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let (_, _, fallback) = self.floating_workspace_size_policy(key, cx)?;
        let preferred = self.floating_workspace.preferred_size(key, fallback);
        let fitted = self.floating_workspace.fitted_rect(key, preferred, available)?;
        let title_capture = self.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Move)?;
        let resize_capture = self.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Resize)?;
        self.render_folder_bookmark_form_frame(key, mount, fitted, title_capture, resize_capture, palette, metrics, window, cx)
    }

    pub(super) fn open_folder_alias_form(&mut self, receipt: folder_authoring::Receipt, entry: FolderEntry, window: &mut Window, cx: &mut Context<Self>) {
        let ticket = self.folder_bookmark_forms.open_folder(receipt, entry, window, cx);
        self.floating_workspace.mount(ticket.key, ticket.mount);
        self.seed_attached_utility_size(ticket.key, cx);
        self.folder_bookmark_forms.focus_default(ticket, window, cx);
        cx.notify();
    }

    pub(super) fn retry_folder_alias_form(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.folder_bookmark_forms.form.as_ref() else { return false };
        if !retryable_alias_draft(form.serial, serial, form.mounted, form.mount_receipt.is_current())
            || !matches!(form.source, FormSource::Folder { .. })
            || self.has_competing_authoring_owner(window, cx)
        {
            return false;
        }
        // Keep the input and the original projection together. Replacing the
        // entry's alias with the draft would invalidate the checked write.
        let ticket = self.folder_bookmark_forms.attach_current();
        self.floating_workspace.mount(ticket.key, ticket.mount);
        self.seed_attached_utility_size(ticket.key, cx);
        self.folder_bookmark_forms.focus_default(ticket, window, cx);
        true
    }

    pub(super) fn open_bookmark_form(&mut self, receipt: bookmark_authoring::Receipt, entry: BookmarkEntry, alias: Option<String>, review: bookmark_authoring::Review, window: &mut Window, cx: &mut Context<Self>) {
        let ticket = self.folder_bookmark_forms.open_bookmark(receipt, entry, alias, review, window, cx);
        if let Some(form) = self.folder_bookmark_forms.form.as_mut()
            && let Some(url) = &form.url
        {
            form._url_change = Some(cx.subscribe(url, move |root, source, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && root.folder_bookmark_forms.form_for_ticket(ticket)
                        .is_some_and(|form| form.url.as_ref() == Some(&source))
                    && root.bookmark_authoring.url_edited(ticket.serial, source.read(cx).value().as_str())
                {
                    cx.notify();
                }
            }));
        }
        self.floating_workspace.mount(ticket.key, ticket.mount);
        self.seed_attached_utility_size(ticket.key, cx);
        self.folder_bookmark_forms.focus_default(ticket, window, cx);
        cx.notify();
    }

    pub(super) fn cancel_folder_bookmark_form(&mut self, ticket: FormTicket, escape: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if escape && (window.has_active_prompt() || self.has_competing_authoring_owner(window, cx)
            || self.folder_bookmark_forms.form_for_ticket(ticket)
                .is_some_and(|form| form.composing(window, cx))) { return false; }
        if !self.floating_workspace.is_mounted(ticket.key, ticket.mount)
            || !self.folder_bookmark_forms.is_ticket_current(ticket)
            || !self.folder_bookmark_forms.owns_focus(ticket, window, cx)
        {
            return false;
        }
        let Some(form) = self.folder_bookmark_forms.form_for_ticket(ticket) else { return false; };
        let source_focus = match &form.source {
            FormSource::Folder { receipt, .. } => receipt.focus.clone(),
            FormSource::Bookmark { receipt, .. } => receipt.focus.clone(),
        };
        let native = match &form.source {
            FormSource::Folder { receipt, .. } => receipt.native,
            FormSource::Bookmark { receipt, .. } => receipt.native,
        };
        let host_current = self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.native_window == Some(native)
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(&self.root_visibility, ticket_visibility_revision(self, ticket), Some(native), false);
        let current_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let launcher_fallback_current = self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.native_window == Some(native)
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(&self.root_visibility, current_revision, Some(native), false);
        let no_competing_owner = !self.has_competing_authoring_owner(window, cx);
        let source_current = match &form.source {
            FormSource::Folder { receipt, .. } => self.folder_receipt_current(receipt, window, cx)
                && (receipt.search.is_some() || receipt.focus.as_ref().is_some_and(|focus| self.focus_handle.contains(focus, window))),
            FormSource::Bookmark { receipt, .. } => self.bookmark_receipt_current(receipt, window, cx),
        };
        let restore_origin = host_current && source_current && no_competing_owner && source_focus.is_some();
        let finished = match ticket.key {
            floating_workspace::FloatingWindowKey::FolderBookmarkForm(floating_workspace::FolderBookmarkFormKind::FolderAlias) => self.finish_folder_review(ticket.serial),
            floating_workspace::FloatingWindowKey::FolderBookmarkForm(floating_workspace::FolderBookmarkFormKind::BookmarkAdd | floating_workspace::FolderBookmarkFormKind::BookmarkAlias) => self.finish_bookmark_review(ticket.serial),
            _ => false,
        };
        if !finished { return false; }
        if restore_origin {
            if let Some(focus) = source_focus { focus.focus(window, cx); }
        } else if launcher_fallback_current && no_competing_owner {
            // The old modal restored focus implicitly. A stale row cannot own
            // focus after Cancel, so return to the live Search field without
            // changing its scroll position or query projection.
            self.query.focus_handle(cx).focus(window, cx);
        }
        if escape { self.pane_escape_latched = true; }
        cx.notify();
        true
    }

    fn has_competing_authoring_owner(&self, window: &mut Window, cx: &mut App) -> bool {
        let contexts = window.context_stack();
        self.action_sheet.is_some()
            || self.context_favorite_popup.is_some()
            || self.file_menu_open
            || self.settings_menu_open
            || self.help_menu_open
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "AlertDialog")
            || context_stack_has_primary(&contexts, "Dialog")
    }

    fn submit_folder_bookmark_form(&mut self, ticket: FormTicket, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_prompt() || self.has_competing_authoring_owner(window, cx)
            || self.folder_bookmark_forms.form_for_ticket(ticket).is_some_and(|form| form.composing(window, cx))
        {
            return;
        }
        let focused = self.folder_bookmark_forms.owns_focus(ticket, window, cx);
        let mounted = self.floating_workspace.is_mounted(ticket.key, ticket.mount)
            && self.folder_bookmark_forms.is_ticket_current(ticket);
        let Some(form) = self.folder_bookmark_forms.form_for_ticket(ticket) else { return; };
        let source = match &form.source {
            FormSource::Folder { receipt, entry } => Some((receipt.clone(), entry.clone(), form.alias.clone(), form.initial_alias.clone())),
            FormSource::Bookmark { .. } => None,
        };
        if let Some((receipt, entry, alias_input, initial_alias)) = source {
            let owner_reviewing = self.folder_authoring.is_reviewing(ticket.serial);
            let owner_current = self.folder_receipt_current(&receipt, window, cx);
            if !submission_ticket_is_current(mounted, owner_reviewing, focused, owner_current) {
                if mounted && owner_reviewing && focused && !owner_current {
                    self.folder_authoring.set_feedback("Folder selection changed. Cancel and reopen it from current Search results.");
                    cx.notify();
                }
                return;
            }
            let displayed = alias_input.read(cx).value().to_string();
            let alias = retained_folder_alias(&displayed, &initial_alias, entry.alias.as_deref().unwrap_or_default());
            self.commit_folder_review(receipt, entry, folder_authoring::Review::Alias, alias, Some(ticket), window, cx);
            return;
        }
        let Some(form) = self.folder_bookmark_forms.form_for_ticket(ticket) else { return; };
        let FormSource::Bookmark { receipt, entry, review, authored_alias } = &form.source else { return; };
        let owner_reviewing = self.bookmark_authoring.is_reviewing(ticket.serial);
        let owner_current = self.bookmark_receipt_current(receipt, window, cx);
        if !submission_ticket_is_current(mounted, owner_reviewing, focused, owner_current) {
            if mounted && owner_reviewing && focused && !owner_current {
                self.bookmark_authoring.set_feedback("Bookmark selection changed. Cancel and reopen it from current Search results.");
                cx.notify();
            }
            return;
        }
        let displayed = form.alias.read(cx).value().to_string();
        let alias = bookmark_authoring::retained_alias(&displayed, &form.initial_alias, authored_alias);
        let mut selected = entry.clone();
        if matches!(review, bookmark_authoring::Review::Add) {
            selected.url = form.url.as_ref().map(|url| url.read(cx).value().to_string()).unwrap_or_default();
            if !bookmark_authoring::url_is_present(&selected.url) {
                form.focus_default(window, cx);
                self.bookmark_authoring.require_url();
                cx.notify();
                return;
            }
        }
        self.commit_bookmark_review(receipt.clone(), selected, *review, alias, Some(ticket), window, cx);
    }

    pub(super) fn render_folder_bookmark_form_frame(&self, key: floating_workspace::FloatingWindowKey, mount: floating_workspace::MountIdentity, fitted: floating_workspace::FittedFloatingRect, title_capture: floating_workspace::PointerCapturePayload, resize_capture: floating_workspace::PointerCapturePayload, palette: multi_launcher::gui::theme::SemanticPalette, metrics: multi_launcher::gui::theme::ThemeMetrics, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ticket = self.folder_bookmark_forms.current_ticket()?;
        if ticket.key != key || ticket.mount != mount { return None; }
        let form = self.folder_bookmark_forms.form_for_ticket(ticket)?;
        let title = form.title();
        let title = SharedString::from(title);
        let pane_focus = form.pane_focus.clone();
        let close_focus = form.close_focus.clone();
        let resize_focus = form.resize_focus.clone();
        let owner_focus = form.owner_focus.clone();
        let scroll = form.scroll.clone();
        let target_scroll = form.target_scroll.clone();
        let alias = form.alias.clone();
        let url = form.url.clone();
        let folder_entry = match &form.source { FormSource::Folder { entry, .. } => Some(entry.clone()), _ => None };
        let bookmark_entry = match &form.source { FormSource::Bookmark { entry, .. } => Some(entry.clone()), _ => None };
        let feedback = match form.kind {
            floating_workspace::FolderBookmarkFormKind::FolderAlias => self.folder_authoring.feedback(),
            floating_workspace::FolderBookmarkFormKind::BookmarkAdd | floating_workspace::FolderBookmarkFormKind::BookmarkAlias => self.bookmark_authoring.feedback(),
        };
        let title_mouse = FloatingWorkspacePointerPayload { capture: title_capture, resize: None, geometry: fitted };
        let title_drag = title_mouse.clone();
        let resize_mouse = FloatingWorkspacePointerPayload { capture: resize_capture, resize: None, geometry: fitted };
        let resize_drag = resize_mouse.clone();
        let close_ticket = ticket;
        let frame_id = ticket.mount.generation;
        let close_button = Button::new(("folder-bookmark-form-close", frame_id))
            .label("Close")
            .track_focus(&close_focus)
            .on_click(cx.listener(move |root, _, window, cx| {
                root.cancel_folder_bookmark_form(close_ticket, false, window, cx);
            }));
        let drag_region = div()
            .id(("folder-bookmark-form-title", frame_id))
            .role(Role::Group)
            .aria_label(SharedString::from(format!("{title} title bar drag region")))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(&title_mouse, event.position, window, cx);
                cx.stop_propagation();
            }))
            .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
            .child(Label::new(title.clone()).text_size(px(metrics.heading_text_size)));
        let title_bar = div()
            .id(("folder-bookmark-form-titlebar", frame_id))
            .role(Role::Group)
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(36.0))
            .px(px(metrics.panel_padding))
            .gap_2()
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(drag_region)
            .child(close_button);
        let mut content = div()
            .id(("folder-bookmark-form-fields", frame_id))
            .flex()
            .flex_col()
            .gap_y(px(metrics.item_spacing_y))
            .w_full()
            .min_w(px(0.0))
            .px(px(metrics.panel_padding))
            .py(px(metrics.item_spacing_y))
            .text_color(appearance::to_hsla(palette.primary_text))
            .text_size(px(metrics.body_text_size))
            .line_height(px(metrics.line_height));
        if let Some(entry) = folder_entry {
            content = content
                .child(Label::new("Folder path"))
                .child(read_only_target(frame_id, entry.path, &target_scroll))
                .child(Label::new("Alias"))
                .child(Input::new(&alias).aria_label("Folder alias"))
                .child(Label::new("Leave blank to clear the folder alias.").whitespace_normal());
        } else if let Some(entry) = bookmark_entry {
            if let Some(url) = &url {
                content = content.child(Label::new("URL")).child(Input::new(url).aria_label("Bookmark URL"));
            } else {
                content = content
                    .child(Label::new("Bookmark URL"))
                    .child(read_only_target(frame_id, entry.url, &target_scroll));
            }
            content = content.child(Label::new("Alias")).child(Input::new(&alias).aria_label("Bookmark alias"));
            if url.is_none() {
                content = content.child(Label::new("Leave blank to clear the bookmark alias.").whitespace_normal());
            }
        }
        if let Some(feedback) = feedback {
            content = content.child(Label::new(feedback).whitespace_normal());
        }
        let cancel_ticket = ticket;
        let save_ticket = ticket;
        let footer = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .gap_x(px(metrics.item_spacing_x))
            .p(px(metrics.panel_padding))
            .child(Button::new(("folder-bookmark-form-save", frame_id)).label("Save").on_click(cx.listener(move |root, _, window, cx| {
                root.submit_folder_bookmark_form(save_ticket, window, cx);
            })))
            .child(Button::new(("folder-bookmark-form-cancel", frame_id)).label("Cancel").on_click(cx.listener(move |root, _, window, cx| {
                root.cancel_folder_bookmark_form(cancel_ticket, false, window, cx);
            })));
        let resize_handle = div()
            .id(("folder-bookmark-form-resize", frame_id))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize authoring window")
            .key_context("FolderBookmarkAuthoring")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(&resize_mouse, event.position, window, cx);
                cx.stop_propagation();
            }))
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(key, mount, event.keystroke.key.as_str(), window, cx)
                { cx.stop_propagation(); }
            }))
            .child(Label::new("↘"));
        let focused = form.owns_focus(window, cx);
        let root_weak = cx.entity().downgrade();
        let escape_ticket = ticket;
        let escape_action = move |_: &gpui_kit::base::input::Escape, window: &mut Window, app: &mut App| {
            let _ = root_weak.update(app, |root, cx| {
                if root.folder_bookmark_forms.is_ticket_current(escape_ticket)
                    && root.folder_bookmark_forms.owns_focus(escape_ticket, window, cx)
                    && root.cancel_folder_bookmark_form(escape_ticket, true, window, cx)
                { cx.stop_propagation(); }
            });
        };
        let bookmark_alias_focus = match form.kind {
            floating_workspace::FolderBookmarkFormKind::BookmarkAlias => Some(alias.focus_handle(cx)),
            _ => None,
        };
        let capture_key = cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if !matches!(event.keystroke.key.as_str(), "enter" | "escape")
                || window.default_prevented() || window.has_active_prompt()
                || root.has_competing_authoring_owner(window, cx)
                || root.folder_bookmark_forms.form_for_ticket(ticket).is_some_and(|form| form.composing(window, cx))
            {
                return;
            }
            if event.keystroke.key == "enter"
                && event.keystroke.modifiers == Modifiers::default()
                && bookmark_alias_focus.as_ref().is_some_and(|focus| focus.is_focused(window))
                && root.folder_bookmark_forms.is_ticket_current(ticket)
            {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    root.pane_enter_latched = true;
                    root.submit_folder_bookmark_form(ticket, window, cx);
                }
                return;
            }
            if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default() && !event.is_held
                && root.folder_bookmark_forms.is_ticket_current(ticket)
                && root.folder_bookmark_forms.owns_focus(ticket, window, cx)
                && root.cancel_folder_bookmark_form(ticket, true, window, cx)
            { window.prevent_default(); cx.stop_propagation(); }
        });
        let frame = floating_workspace::floating_frame(
            SharedString::from(format!("authoring-form-{:?}-frame", ticket.key)),
            title,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(if focused { palette.focus } else { palette.control_border }),
            metrics.corner_radius,
            title_bar,
            div()
                .id(("folder-bookmark-form-content", frame_id))
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    div()
                        .id(("folder-bookmark-form-scroll", frame_id))
                        .track_focus(&pane_focus)
                        .flex_1()
                        .min_h(px(0.0))
                        .min_w(px(0.0))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .child(content),
                )
                .child(footer)
                .child(resize_handle),
        )
        .track_focus(&owner_focus)
        .key_context("FolderBookmarkAuthoring")
        .capture_action(escape_action)
        .capture_key_down(capture_key)
        .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
            root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx);
        }))
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }))
        .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            root.update_floating_workspace_pointer_drag(key, &event.drag(cx).clone(), event.event.position, cx);
        }));
        Some(frame.into_any_element())
    }
}

fn ticket_visibility_revision(root: &RootWindow, ticket: FormTicket) -> u64 {
    root.folder_bookmark_forms.form_for_ticket(ticket).map_or(0, |form| match &form.source {
        FormSource::Folder { receipt, .. } => receipt.revision,
        FormSource::Bookmark { receipt, .. } => receipt.revision,
    })
}

fn read_only_target(frame: u64, value: String, scroll: &ScrollHandle) -> impl IntoElement {
    let tooltip = value.clone();
    div()
        .id(("folder-bookmark-target", frame))
        .role(Role::Group)
        .aria_label(value.clone())
        .flex()
        .items_start()
        .w_full()
        .min_w(px(0.))
        .max_h(px(72.))
        .overflow_scroll()
        .track_scroll(scroll)
        .tooltip(move |_, cx| {
            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
        })
        .child(Label::new(value).whitespace_nowrap().flex_shrink_0())
}

#[cfg(test)]
mod tests {
    use super::{retained_folder_alias, submission_ticket_is_current};

    #[test]
    fn authoring_sizes_survive_review_remounts_without_crossing_form_kinds() {
        use super::{FLOATING_DEFAULT_SIZE, PreferredWindowSize, docked_utility_sizes::utility_key};
        use super::floating_workspace::{FloatingWindowKey::FolderBookmarkForm, FloatingWorkspace,
            FolderBookmarkFormKind::{FolderAlias, BookmarkAdd, BookmarkAlias}, MountIdentity};
        let mut workspace = FloatingWorkspace::default();
        let cases = [(FolderAlias, "folder-alias", 440.), (BookmarkAdd, "add-bookmark", 510.),
            (BookmarkAlias, "bookmark-alias", 580.)];
        for (kind, tool, width) in cases {
            let key = FolderBookmarkForm(kind);
            assert_eq!(utility_key(key).unwrap().as_str(), tool);
            workspace.mount(key, MountIdentity { generation: 1, session_epoch: 3 });
            workspace.seed_preferred_size(key, PreferredWindowSize { width, height: 290. });
            workspace.unmount(key);
        }
        for (kind, _, width) in cases {
            let key = FolderBookmarkForm(kind);
            workspace.mount(key, MountIdentity { generation: 2, session_epoch: 3 });
            workspace.seed_preferred_size(key, FLOATING_DEFAULT_SIZE);
            assert_eq!(workspace.preferred_size(key, FLOATING_DEFAULT_SIZE).width, width);
            assert_eq!(workspace.focused_window(), Some(key));
            workspace.unmount(key);
        }
    }

    #[test]
    fn stale_mount_or_operation_cannot_submit_or_retire_a_replacement_form() {
        assert!(submission_ticket_is_current(true, true, true, true));
        assert!(!submission_ticket_is_current(false, true, true, true));
        assert!(!submission_ticket_is_current(true, false, true, true));
        assert!(!submission_ticket_is_current(true, true, false, true));
        assert!(!submission_ticket_is_current(true, true, true, false));
    }

    #[test]
    fn folder_alias_retry_requires_the_original_unmounted_draft() {
        assert!(super::retryable_alias_draft(7, 7, false, true));
        assert!(!super::retryable_alias_draft(7, 8, false, true));
        assert!(!super::retryable_alias_draft(7, 7, true, true));
        assert!(!super::retryable_alias_draft(7, 7, false, false));
    }

    #[test]
    fn unchanged_folder_alias_keeps_raw_legacy_value_including_blank() {
        assert_eq!(retained_folder_alias("shown", "shown", " raw\r\n"), " raw\r\n");
        assert_eq!(retained_folder_alias("", "", ""), "");
        assert_eq!(retained_folder_alias("edited", "shown", " raw "), "edited");
    }
}

fn retryable_alias_draft(original: u64, completed: u64, mounted: bool, current: bool) -> bool {
    original == completed && !mounted && current
}

fn submission_ticket_is_current(mount: bool, serial: bool, focused: bool, owner_current: bool) -> bool {
    mount && serial && focused && owner_current
}

fn retained_folder_alias(displayed: &str, initial_projection: &str, authored: &str) -> String {
    if displayed == initial_projection { authored.to_owned() } else { displayed.to_owned() }
}
