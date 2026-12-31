use super::*;

pub(in crate::gpui_frontend) struct NativeChild<const EDITOR: bool> {
    pub pane: Entity<Pane>,
    pub root: WeakEntity<RootWindow>,
    pub admission: Arc<RestartAdmission>,
    pub receipt: utility_mount::MountReceipt,
    pub host: AnyWindowHandle,
    pub popout: bool,
    pub rehosting: bool,
    pub error: Rc<RefCell<Option<String>>>,
    pub pending_cancel: Option<(Option<u64>, utility_mount::MountReceipt)>,
}

pub(in crate::gpui_frontend) struct Lane<const EDITOR: bool> {
    pub view: Option<Entity<NativeChild<EDITOR>>>,
    pub popup: Option<utility_mount::UtilityPopup>,
    pub retiring: Vec<RetiringHashWindow>,
}

impl<const EDITOR: bool> Default for Lane<EDITOR> {
    fn default() -> Self {
        Self {
            view: None,
            popup: None,
            retiring: Vec::new(),
        }
    }
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct ChildHosts {
    pub catalog: Lane<false>,
    pub editor: Lane<true>,
}

impl ChildHosts {
    pub(in crate::gpui_frontend) fn has_native_windows(&self) -> bool {
        self.catalog.popup.is_some()
            || self.editor.popup.is_some()
            || !self.catalog.retiring.is_empty()
            || !self.editor.retiring.is_empty()
    }

    pub(in crate::gpui_frontend) fn take_native_windows(&mut self) -> Vec<RetiringHashWindow> {
        let mut windows = std::mem::take(&mut self.catalog.retiring);
        windows.append(&mut self.editor.retiring);
        for popup in [self.catalog.popup.take(), self.editor.popup.take()]
            .into_iter()
            .flatten()
        {
            windows.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
        windows
    }
}

impl<const EDITOR: bool> NativeChild<EDITOR> {
    pub(in crate::gpui_frontend) const KEY: FloatingWindowKey =
        if EDITOR { EDITOR_KEY } else { CATALOG_KEY };
    pub(in crate::gpui_frontend) const TOOL: &'static str = if EDITOR {
        "mkmacro-action-editor"
    } else {
        "mkmacro-action-catalog"
    };
    pub(in crate::gpui_frontend) const DISPLAY_TITLE: &'static str = if EDITOR {
        "Action Editor"
    } else {
        "Add Action"
    };

    pub(in crate::gpui_frontend) fn new(
        pane: Entity<Pane>,
        admission: Arc<RestartAdmission>,
        cx: &App,
    ) -> Self {
        let state = pane.read(cx);
        Self {
            pane: pane.clone(),
            root: state.root.clone(),
            admission,
            receipt: state.mount.clone(),
            host: state.host,
            popout: state.popout,
            rehosting: state.rehosting,
            error: state.host_error.clone(),
            pending_cancel: None,
        }
    }
}

impl<const EDITOR: bool> Render for NativeChild<EDITOR> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.pane.clone()
    }
}

pub(super) struct Transfer {
    source: utility_mount::MountReceipt,
    origin: AnyWindowHandle,
    origin_native: Option<NativeWindow>,
    prepared: Option<(
        utility_mount::MountReceipt,
        Vec<(Entity<InputState>, Entity<InputState>, InputTransferReceipt)>,
        Vec<(
            TextareaRole,
            Entity<TextareaState>,
            Entity<TextareaState>,
            TextareaTransferReceipt,
        )>,
    )>,
}

fn transfer_mounts_current(
    ticket: Option<u64>,
    source: &utility_mount::MountReceipt,
    issued: &utility_mount::MountReceipt,
    destination: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
) -> bool {
    issued.matches(source)
        && ticket == Some(source.generation())
        && source.owner_identity() == destination.owner_identity()
        && !source.matches(destination)
        && current.matches(destination)
        && destination.is_current()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextareaRole {
    ActionText,
    Comment,
}

impl Pane {
    fn text(&self) -> Option<&Entity<TextareaState>> {
        self.editor.as_ref()?.text.as_ref()
    }
    fn comment(&self) -> Option<&Entity<TextareaState>> {
        Some(&self.editor.as_ref()?.comment)
    }
    fn textareas(&self) -> Vec<(TextareaRole, Entity<TextareaState>)> {
        let Some(editor) = &self.editor else {
            return Vec::new();
        };
        let mut textareas = Vec::with_capacity(2);
        if let Some(text) = &editor.text {
            textareas.push((TextareaRole::ActionText, text.clone()));
        }
        textareas.push((TextareaRole::Comment, editor.comment.clone()));
        textareas
    }
    pub(in crate::gpui_frontend) fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(in crate::gpui_frontend) fn open(&self) -> bool {
        self.mount.is_current()
    }
    pub(in crate::gpui_frontend) fn rehosting(&self) -> bool {
        self.rehosting
    }
    pub(in crate::gpui_frontend) fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    pub(in crate::gpui_frontend) fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        cx.notify();
    }
    pub(in crate::gpui_frontend) fn set_host_error(
        &mut self,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        *self.host_error.borrow_mut() = error;
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open() && self.popout == popout && self.host.window_id() == id
    }

    pub(in crate::gpui_frontend) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
    ) {
        self.host = host;
        self.native_host = native;
        self.mount = self.owner.attach();
    }

    fn inputs(&self) -> Vec<Entity<InputState>> {
        if let Some(delay) = &self.editor {
            let mut fields = delay.fields.clone();
            if let Some(condition) = &delay.condition {
                fields.extend(condition.inputs());
            }
            fields.extend(self.filter.iter().cloned());
            fields
        } else {
            self.filter.iter().cloned().collect()
        }
    }

    fn replaces_current(
        &self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &Window,
    ) -> bool {
        self.transfer.as_ref().is_some_and(|transfer| {
            transfer_mounts_current(ticket, source, &transfer.source, destination, &self.mount)
        })
            && self.host.window_id() == window.window_handle().window_id()
    }

    pub(in crate::gpui_frontend) fn begin_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
    ) -> Result<Option<u64>, String> {
        if !self.rehosting
            || self.image_crop.is_some()
            || !source.is_current()
            || !self.mount.matches(source)
            || self.transfer.is_some()
        {
            return Err("The macro companion changed before it could move.".into());
        }
        self.transfer = Some(Transfer {
            source: source.clone(),
            origin: self.host,
            origin_native: self.native_host,
            prepared: None,
        });
        Ok(Some(source.generation()))
    }

    pub(in crate::gpui_frontend) fn prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.replaces_current(ticket, source, destination, window) {
            return Err("The macro companion destination changed.".into());
        }
        if self.image_crop.is_some() || self.composing_editor_input(cx) {
            return Err("Finish the current edit before moving the macro companion.".into());
        }
        let mut fields = Vec::new();
        for field in self.inputs() {
            let value = field.read(cx).value();
            let catalog = self.editor.is_none();
            let target = cx.new(|cx| {
                let state = InputState::new(window, cx).default_value(value);
                if catalog {
                    state.placeholder("Search actions")
                } else {
                    state
                }
            });
            let receipt = field
                .read(cx)
                .preflight_transfer_to(target.read(cx))
                .map_err(|_| "Could not prepare macro companion input.".to_owned())?;
            fields.push((field, target, receipt));
        }
        let mut textareas = Vec::new();
        for (role, field) in self.textareas() {
            let value = field.read(cx).value();
            let target = cx.new(|cx| {
                let rows = match role {
                    TextareaRole::Comment => 3,
                    TextareaRole::ActionText if self.editor.as_ref().is_some_and(|editor| {
                        matches!(editor.payload, action_draft::Payload::Notify(_))
                    }) => 4,
                    TextareaRole::ActionText => 8,
                };
                TextareaState::new(window, cx)
                    .auto_grow(rows, 10)
                    .default_value(value)
            });
            let receipt = field
                .read(cx)
                .preflight_transfer_to(target.read(cx))
                .map_err(|_| {
                    match role {
                        TextareaRole::ActionText => {
                            "Could not prepare the macro text for transfer."
                        }
                        TextareaRole::Comment => {
                            "Could not prepare the macro comment for transfer."
                        }
                    }
                    .to_owned()
                })?;
            textareas.push((role, field, target, receipt));
        }
        let Some(transfer) = self.transfer.as_mut() else {
            return Err("The macro companion move was retired.".into());
        };
        transfer.prepared = Some((destination.clone(), fields, textareas));
        Ok(())
    }

    pub(in crate::gpui_frontend) fn commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.replaces_current(ticket, source, destination, window)
            || (self.review.is_some() && !self.scope_current(cx))
        {
            return Err("The macro companion destination changed.".into());
        }
        let (prepared_for, fields, textareas) = self
            .transfer
            .as_mut()
            .and_then(|t| t.prepared.take())
            .filter(|(prepared_for, _, _)| prepared_for.matches(destination))
            .ok_or_else(|| "The macro companion move was not prepared.".to_owned())?;
        if !prepared_for.is_current() {
            return Err("The macro companion move expired.".into());
        }
        let current = self.inputs();
        if fields.len() != current.len()
            || fields
                .iter()
                .zip(&current)
                .any(|((source, _, _), active)| source.entity_id() != active.entity_id())
        {
            return Err("The macro companion fields changed before the move.".into());
        }
        let mut checked = Vec::new();
        for (field, target, receipt) in fields {
            let receipt = field
                .read(cx)
                .validate_transfer_to(target.read(cx), receipt)
                .map_err(|_| "The macro companion input changed.".to_owned())?;
            checked.push((field, target, receipt));
        }
        let current_textareas = self.textareas();
        if textareas.len() != current_textareas.len()
            || textareas.iter().zip(&current_textareas).any(
                |((role, source, _, _), (current_role, active))| {
                    role != current_role || source.entity_id() != active.entity_id()
                },
            )
            || (self.editor.is_some()
                && !textareas
                    .iter()
                    .any(|(role, _, _, _)| *role == TextareaRole::Comment))
        {
            return Err("The macro textareas changed before the move.".into());
        }
        let mut checked_textareas = Vec::with_capacity(textareas.len());
        for (role, source, target, receipt) in textareas {
            let receipt = source
                .read(cx)
                .validate_transfer_to(target.read(cx), receipt)
                .map_err(|_| {
                    match role {
                        TextareaRole::ActionText => "The macro text changed before the move.",
                        TextareaRole::Comment => "The macro comment changed before the move.",
                    }
                    .to_owned()
                })?;
            checked_textareas.push((role, source, target, receipt));
        }
        let mut adopted = Vec::new();
        for (field, target, receipt) in checked {
            field
                .update(cx, |field, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(field, receipt, cx)
                    })
                })
                .map_err(|_| "Could not transfer macro companion input.".to_owned())?;
            adopted.push(target);
        }
        let mut adopted_text = None;
        let mut adopted_comment = None;
        for (role, source, target, receipt) in checked_textareas {
            source
                .update(cx, |source, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, receipt, cx)
                    })
                })
                .map_err(|_| {
                    match role {
                        TextareaRole::ActionText => "Could not transfer the macro text.",
                        TextareaRole::Comment => "Could not transfer the macro comment.",
                    }
                    .to_owned()
                })?;
            match role {
                TextareaRole::ActionText => adopted_text = Some(target),
                TextareaRole::Comment => adopted_comment = Some(target),
            }
        }
        if self.filter.is_some() {
            let filter = adopted
                .pop()
                .ok_or_else(|| "The action filter changed during transfer.".to_owned())?;
            self._filter_observer = Some(cx.observe(&filter, |_, _, cx| cx.notify()));
            self.filter = Some(filter);
        }
        if let Some(delay) = self.editor.as_mut() {
            let field_count = delay.fields.len();
            let mut adopted = adopted.into_iter();
            delay.fields = adopted.by_ref().take(field_count).collect();
            if let Some(condition) = delay.condition.as_mut() {
                condition.adopt_inputs(adopted, window, cx);
            }
            delay.text = adopted_text;
            if let Some(comment) = adopted_comment {
                delay.comment = comment;
            }
            if matches!(
                &delay.payload,
                action_draft::Payload::Key { .. } | action_draft::Payload::Hotkey { .. }
                    | action_draft::Payload::Notify(_) | action_draft::Payload::OpenFolder(_)
                    | action_draft::Payload::OpenUrl(_)
            ) {
                self._filter_observer = Some(cx.observe(&delay.fields[0], |_, _, cx| cx.notify()));
            }
            self._notify_description_observer = notify::observe_description(
                &delay.payload, delay.text.as_ref(), cx,
            );
            if let Some(index) = delay.payload.clipboard_observed_field() {
                self._filter_observer = Some(cx.observe(&delay.fields[index], |_, _, cx| cx.notify()));
            }
        }
        self.field_host = window.window_handle().window_id();
        self.transfer = None;
        self.rebind_pixel_color(window, cx);
        self.observe_click_matcher(window, cx);
        self.observe_launcher_query(window, cx);
        self.observe_process_arguments(window, cx);
        self.defer_image_initialization(window, cx);
        cx.notify();
        Ok(())
    }

    pub(in crate::gpui_frontend) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| t.source.matches(source) && ticket == Some(source.generation()))
        {
            self.transfer = None;
        }
    }

    pub(in crate::gpui_frontend) fn restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.field_host != window.window_handle().window_id() {
            self.prepare_transfer(ticket, source, destination, window, cx)?;
            self.commit_transfer(ticket, source, destination, window, cx)?;
        } else {
            self.cancel_transfer(ticket, source);
        }
        Ok(())
    }

    pub(in crate::gpui_frontend) fn source_host(&self) -> (AnyWindowHandle, Option<NativeWindow>) {
        self.transfer
            .as_ref()
            .map(|t| (t.origin, t.origin_native))
            .unwrap_or((self.host, self.native_host))
    }

    pub(in crate::gpui_frontend) fn scope_current(&self, cx: &App) -> bool {
        self.manager.upgrade().is_some_and(|manager| {
            let manager = manager.read(cx);
            manager.open
                && !manager.close_prompt
                && !manager.fenced()
                && match &self.review {
                    Some(review) => review.scope_current(manager, cx),
                    None => self.action_scope(manager),
                }
        })
    }

    pub(in crate::gpui_frontend) fn finish_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field_host != window.window_handle().window_id() {
            self.focus.focus(window, cx);
            return;
        }
        let focus = match self.focus_field.take() {
            Some(FieldFocus::ActionText) => self.text().map(|field| field.focus_handle(cx).clone()),
            Some(FieldFocus::Comment) => self.comment().map(|field| field.focus_handle(cx).clone()),
            Some(FieldFocus::Input(index)) => self
                .inputs()
                .get(index)
                .map(|field| field.focus_handle(cx).clone()),
            None => None,
        };
        if let Some(focus) = focus {
            focus.focus(window, cx);
        } else {
            self.focus_trigger(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn focus_dock_frame(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn defer_native_close(
        &self,
        id: WindowId,
        cx: &mut Context<Self>,
    ) {
        if !self.mounted(id, true) || !self.dialog_interactive(cx) {
            return;
        }
        let Some(manager) = self.manager.upgrade() else { return; };
        let dispatch_epoch = manager.read(cx).child_dispatch_epoch.clone();
        let handle = self.host;
        let weak = cx.weak_entity();
        let receipt = self.mount.clone();
        cx.defer(move |app| {
            let _ = handle.update(app, |_, window, app| {
                let _ = weak.update(app, |pane, cx| {
                    if pane.mount.matches(&receipt)
                        && pane.manager.upgrade().is_some_and(|manager| {
                            Arc::ptr_eq(&dispatch_epoch, &manager.read(cx).child_dispatch_epoch)
                        })
                    {
                        pane.deliver(Action::Close, window, cx);
                    }
                });
            });
        });
    }

    pub(super) fn remember_field_focus(&mut self, window: &Window, cx: &App) {
        if self
            .text()
            .is_some_and(|field| field.focus_handle(cx).is_focused(window))
        {
            self.focus_field = Some(FieldFocus::ActionText);
            return;
        }
        if self
            .comment()
            .is_some_and(|field| field.focus_handle(cx).is_focused(window))
        {
            self.focus_field = Some(FieldFocus::Comment);
            return;
        }
        if let Some(index) = self
            .inputs()
            .iter()
            .position(|field| field.focus_handle(cx).is_focused(window))
        {
            self.focus_field = Some(FieldFocus::Input(index));
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn request_preferred_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.root.clone();
        let key = if self.editor.is_some() {
            NativeChild::<true>::TOOL
        } else {
            NativeChild::<false>::TOOL
        };
        let prefers_native = root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.root_window
                .is_some_and(|root| root.window_id() != self.host.window_id())
                || UtilityToolKey::parse(key).ok().is_some_and(|key| {
                    root.utility_presentations.preference(key)
                        == Some(RememberedPresentation::Popout)
                })
        });
        if prefers_native {
            self.request_rehost(window, cx);
        }
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.in_host(window) || !self.interactive(cx)
            || self.image_crop.is_some() || self.composing_editor_input(cx)
            || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            return;
        }
        let root = self.root.clone();
        let Some(root_entity) = root.upgrade() else {
            return;
        };
        let revision = root_entity
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let Some(native) = self
            .native_host
            .filter(|native| native_window_is_valid(*native))
        else {
            return;
        };
        if current_foreground_identity() != Some(native.identity) {
            return;
        }
        self.remember_field_focus(window, cx);
        self.rehosting = true;
        self.host_error.borrow_mut().take();
        let key = if self.editor.is_some() {
            EDITOR_KEY
        } else {
            CATALOG_KEY
        };
        let target = !self.popout;
        let mount = self.mount.clone();
        let pane = cx.entity();
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized: true,
            visibility_revision: revision,
        };
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                root.start_mkmacro_child_rehost(key, pane, target, mount, gesture, cx)
            });
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{transfer_mounts_current, utility_mount::MountOwner};

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_transfer_accepts_only_exact_destination_and_restored_source() {
        let owner = MountOwner::default();
        let source = owner.attach();
        let ticket = Some(source.generation());
        let destination = owner.attach();
        assert!(transfer_mounts_current(ticket, &source, &source, &destination, &destination));
        let foreign = MountOwner::default().attach();
        assert!(!transfer_mounts_current(ticket, &source, &foreign, &destination, &destination));
        assert!(!transfer_mounts_current(ticket, &source, &source, &foreign, &foreign));
        assert!(!transfer_mounts_current(None, &source, &source, &destination, &destination));
        // A failed Dock rebinds the original host under a fresh receipt.
        let restored = owner.attach();
        assert!(!transfer_mounts_current(ticket, &source, &source, &destination, &destination));
        assert!(!transfer_mounts_current(ticket, &source, &source, &destination, &restored));
        assert!(transfer_mounts_current(ticket, &source, &source, &restored, &restored));
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn save_mkmacro_child_size(
        &mut self,
        key: FloatingWindowKey,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let tool = if key == EDITOR_KEY {
            NativeChild::<true>::TOOL
        } else {
            NativeChild::<false>::TOOL
        };
        let Ok(tool) = UtilityToolKey::parse(tool) else {
            return;
        };
        let result = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(tool, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => {
                if let Some(pane) = self.mkmacro_child(key, cx) {
                    pane.update(cx, |pane, cx| {
                        pane.set_host_error(Some(error.to_string()), cx)
                    });
                }
            }
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_child_rehosting(&self, cx: &App) -> bool {
        [CATALOG_KEY, EDITOR_KEY].into_iter().any(|key| {
            self.mkmacro_child(key, cx)
                .is_some_and(|pane| pane.read(cx).rehosting)
        })
    }

    pub(in crate::gpui_frontend) fn mkmacro_child_destination(
        &self,
        key: FloatingWindowKey,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.mkmacro_child(key, cx).is_some_and(|pane| {
            let pane = pane.read(cx);
            receipt.matches(&pane.mount) && pane.mounted(window, false) && pane.scope_current(cx)
        })
    }

    #[inline(never)]
    pub(in crate::gpui_frontend) fn focus_mkmacro_child_dock(
        &mut self,
        key: FloatingWindowKey,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.mkmacro_child_destination(key, receipt, window.window_handle().window_id(), cx) {
            return false;
        }
        let Some((pane, _)) = self.sync_mkmacro_child_mount(key, cx) else {
            return false;
        };
        if !self.floating_workspace.raise(key) {
            return false;
        }
        pane.update(cx, |pane, cx| pane.focus_dock_frame(window, cx))
    }

    pub(in crate::gpui_frontend) fn retire_mkmacro_child(
        &mut self,
        key: FloatingWindowKey,
        pane: &Entity<Pane>,
        cx: &mut Context<Self>,
    ) {
        let review = pane.read(cx).review.clone();
        if let Some(review) = review {
            review.native_closed(pane.entity_id(), cx);
            return;
        }
        let Some(manager) = self.mkmacro.clone() else {
            return;
        };
        manager.update(cx, |manager, cx| {
            let current = if key == CATALOG_KEY {
                manager.catalog.as_ref()
            } else {
                manager.action_editor.as_ref()
            };
            if !current.is_some_and(|current| current.entity_id() == pane.entity_id()) {
                return;
            }
            if key == CATALOG_KEY && matches!(manager.child, Child::Editor { .. }) {
                if let Some(catalog) = manager.catalog.take() {
                    catalog.update(cx, |catalog, cx| catalog.retire(cx));
                }
            } else {
                manager.dismiss_child(cx);
            }
        });
    }
}
