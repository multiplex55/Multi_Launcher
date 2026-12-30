use super::*;
use gpui_kit::component::menu::ContextMenuExt;
use multi_launcher::mkmacro::editor_mutation::{
    create_folder, create_macro_in_folder, delete_folder, rename_folder,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FolderSnapshot {
    id: u64,
    name: String,
    members: Vec<u64>,
}

impl FolderSnapshot {
    fn capture(draft: &MkMacroDocument, id: u64) -> Option<Self> {
        let mut folders = draft.folders.iter().filter(|folder| folder.id == id);
        let folder = folders.next()?;
        if id == 0 || folders.next().is_some() {
            return None;
        }
        Some(Self {
            id,
            name: folder.name.clone(),
            members: draft
                .macros
                .iter()
                .filter(|item| item.folder_id == Some(id))
                .map(|item| item.id)
                .collect(),
        })
    }

    fn is_current(&self, draft: &MkMacroDocument) -> bool {
        Self::capture(draft, self.id).as_ref() == Some(self)
    }
}

pub(super) enum Operation {
    Rename {
        receipt: Arc<FolderSnapshot>,
        error: Option<String>,
    },
    Delete(Arc<FolderSnapshot>),
}

impl Operation {
    fn receipt(&self) -> &Arc<FolderSnapshot> {
        match self {
            Self::Rename { receipt, .. } | Self::Delete(receipt) => receipt,
        }
    }
}

#[derive(Clone, Copy)]
enum FolderCommand {
    NewMacro,
    Rename,
    Delete,
}

#[derive(Clone, Copy)]
enum MacroCommand {
    Duplicate,
    Move(Option<u64>),
    Delete,
}

#[derive(Clone)]
struct MacroTarget {
    id: u64,
    folder: Option<u64>,
    revision: Arc<()>,
    selection: Arc<()>,
    mount: utility_mount::MountReceipt,
}

impl MacroTarget {
    fn current(&self, draft: &diagnostics::Draft, selection: &Arc<()>) -> bool {
        self.mount.is_current()
            && Arc::ptr_eq(&self.revision, draft.revision())
            && Arc::ptr_eq(&self.selection, selection)
            && self.id != 0
            && draft.macros.iter().filter(|item| item.id == self.id).count() == 1
    }

    fn move_to(&self, draft: &mut diagnostics::Draft, selection: &Arc<()>, folder: Option<u64>) -> bool {
        self.current(draft, selection)
            && self.folder != folder
            && folder.is_none_or(|id| id != 0 && draft.folders.iter().filter(|f| f.id == id).count() == 1)
            && assign_macro_folder(draft, self.id, folder)
    }
}

pub(super) fn is_collapsed(collapsed: &BTreeSet<u64>, id: u64, filtering: bool) -> bool {
    !filtering && collapsed.contains(&id)
}

impl Manager {
    #[inline(never)]
    pub(super) fn macro_row_menu(
        &self,
        row: AnyElement,
        item: &MkMacro,
        destinations: Rc<Vec<(Option<u64>, String)>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let target = MacroTarget {
            id: item.id,
            folder: item.folder_id,
            revision: self.draft.revision().clone(),
            selection: self.description_epoch.clone(),
            mount: self.mount.clone(),
        };
        div().id(("mkmacro-row-menu", item.id)).child(row)
            .context_menu(move |menu, window, cx| {
                let owner = owner.clone();
                let target = target.clone();
                let current = target.folder;
                let entry = move |label: String, command| {
                    let owner = owner.clone();
                    let target = target.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.run_macro_command(&target, command, window, cx);
                        });
                    })
                };
                let destination = entry.clone();
                let destinations = destinations.clone();
                menu.item(entry("Duplicate".into(), MacroCommand::Duplicate))
                    .submenu("Move to Folder", window, cx, move |mut menu, _, _| {
                        for (folder, name) in destinations.iter() {
                            menu = menu.item(destination(name.clone(), MacroCommand::Move(*folder))
                                .disabled(*folder == current || *folder == Some(0)));
                        }
                        menu
                    })
                    .item(entry("Delete".into(), MacroCommand::Delete))
            })
            .into_any_element()
    }

    fn run_macro_command(
        &mut self,
        target: &MacroTarget,
        command: MacroCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.live(&target.mount, window)
            || !self.authoring_unblocked(cx)
            || self.baseline.is_none()
            || self.preserves_numeric_text(cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.field_host != window.window_handle().window_id()
            || !target.current(&self.draft, &self.description_epoch)
        {
            return;
        }
        match command {
            MacroCommand::Move(folder) => {
                // Filing a different row leaves the active editor and selection intact.
                if target.move_to(&mut self.draft, &self.description_epoch, folder) {
                    self.status = None;
                    cx.notify();
                }
            }
            MacroCommand::Duplicate | MacroCommand::Delete => {
                if !self.settle_playback_values(window, cx) {
                    return;
                }
                self.sync_description_draft(cx);
                if self.selected != Some(target.id) {
                    self.select(Some(target.id), window, cx);
                } else {
                    self.step_selection.clear();
                    self.step_selection_epoch = Arc::new(());
                    self.step_reveal = None;
                }
                if matches!(command, MacroCommand::Duplicate) {
                    self.duplicate_draft(window, cx);
                } else {
                    self.request_delete(window, cx);
                }
            }
        }
    }

    pub(super) fn folder_delete_pending(&self) -> bool {
        matches!(self.folder_operation, Some(Operation::Delete(_)))
    }

    fn add_draft_macro_in_folder(
        &mut self,
        id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authoring_unblocked(cx) || self.baseline.is_none() || self.preserves_numeric_text(cx)
        {
            return;
        }
        if !self.settle_playback_values(window, cx) {
            return;
        }
        self.sync_description_draft(cx);
        if let Some(macro_id) = create_macro_in_folder(&mut self.draft, id) {
            self.draft.reconcile_step_instances();
            if let Some(folder) = id {
                self.collapsed_folders.remove(&folder);
            }
            self.status = None;
            self.select(Some(macro_id), window, cx);
        }
    }

    #[inline(never)]
    pub(super) fn macro_creation_buttons(
        &self,
        pending_number: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.baseline.is_none() || !self.authoring_unblocked(cx) || pending_number;
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                self.jump.button(self.button(
                    "mkmacro-new",
                    "New Macro",
                    blocked,
                    cx,
                    |view, window, cx| {
                        view.add_draft_macro_in_folder(None, window, cx);
                    },
                )
                .small(), "new-macro", "New Macro", !blocked, cx),
            )
            .child(
                self.jump.button(self.button(
                    "mkmacro-new-folder",
                    "New Folder",
                    blocked,
                    cx,
                    |view, _, cx| {
                        if !view.authoring_unblocked(cx)
                            || view.baseline.is_none()
                            || view.preserves_numeric_text(cx)
                        {
                            return;
                        }
                        create_folder(&mut view.draft);
                        view.status = None;
                        cx.notify();
                    },
                )
                .small(), "new-folder", "New Folder", !blocked, cx),
            )
            .into_any_element()
    }

    fn run_folder_command(
        &mut self,
        target: &FolderSnapshot,
        mount: &utility_mount::MountReceipt,
        command: FolderCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.live(mount, window)
            || !self.authoring_unblocked(cx)
            || self.baseline.is_none()
            || self.preserves_numeric_text(cx)
            || window.has_active_dialog(cx)
            || !target.is_current(&self.draft)
        {
            return;
        }
        match command {
            FolderCommand::NewMacro => self.add_draft_macro_in_folder(Some(target.id), window, cx),
            FolderCommand::Rename => {
                self.fields[FOLDER_NAME].update(cx, |input, cx| {
                    input.set_value(target.name.clone(), window, cx)
                });
                self.folder_operation = Some(Operation::Rename {
                    receipt: Arc::new(target.clone()),
                    error: None,
                });
                self.fields[FOLDER_NAME].focus_handle(cx).focus(window, cx);
            }
            FolderCommand::Delete => {
                self.folder_operation = Some(Operation::Delete(Arc::new(target.clone())));
                self.folder_cancel_focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn folder_receipt_is_current(
        &self,
        receipt: &Arc<FolderSnapshot>,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.live(mount, window)
            && !self.busy()
            && !self.close_prompt
            && !self.child_blocks_manager(cx)
            && self.authoring_confirmation.is_none()
            && !window.has_active_dialog(cx)
            && self
                .folder_operation
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(pending.receipt(), receipt))
            && receipt.is_current(&self.draft)
            && !self.preserves_numeric_text(cx)
    }

    pub(super) fn cancel_folder_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folder_operation = None;
        if matches!(self.prior_focus, Some(ManagerFocus::Input(FOLDER_NAME))) {
            self.prior_focus = None;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit_folder_rename(
        &mut self,
        receipt: &Arc<FolderSnapshot>,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.folder_receipt_is_current(receipt, mount, window, cx)
            || !matches!(self.folder_operation, Some(Operation::Rename { .. }))
        {
            return;
        }
        let name = self.fields[FOLDER_NAME].read(cx).value();
        match rename_folder(&mut self.draft, receipt.id, name.as_str()) {
            Ok(changed) => {
                if changed {
                    self.status = None;
                }
                self.cancel_folder_operation(window, cx);
            }
            Err(error) => {
                if let Some(Operation::Rename { error: message, .. }) = &mut self.folder_operation {
                    *message = Some(error.to_string());
                }
                self.fields[FOLDER_NAME].focus_handle(cx).focus(window, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn handle_folder_key(
        &mut self,
        mount: &utility_mount::MountReceipt,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live(mount, window) || self.busy() || window.has_active_dialog(cx) {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if self.folder_delete_pending()
            && key == "tab"
            && (mods == Modifiers::default()
                || mods
                    == Modifiers {
                        shift: true,
                        ..Default::default()
                    })
        {
            let choices = [
                &self.folder_confirm_focus,
                &self.folder_cancel_focus,
                &self.stop_focus,
            ];
            let choices = if self.active_run(cx).is_some() {
                &choices[..]
            } else {
                &choices[..2]
            };
            let index = choices.iter().position(|focus| focus.is_focused(window));
            let next = match index {
                Some(index) if mods.shift => (index + choices.len() - 1) % choices.len(),
                Some(index) => (index + 1) % choices.len(),
                None => usize::from(mods.shift) * (choices.len() - 1),
            };
            choices[next].focus(window, cx);
            return true;
        }
        if event.is_held
            || mods != Modifiers::default()
            || key != "enter"
            || !self.fields[FOLDER_NAME].focus_handle(cx).is_focused(window)
        {
            return false;
        }
        let Some(Operation::Rename { receipt, .. }) = &self.folder_operation else {
            return false;
        };
        let receipt = receipt.clone();
        self.submit_folder_rename(&receipt, mount, window, cx);
        true
    }

    #[inline(never)]
    pub(super) fn folder_header(
        &self,
        id: u64,
        title: &str,
        filtering: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(Operation::Rename { receipt, error }) = &self.folder_operation
            && receipt.id == id
        {
            return self.folder_rename_row(receipt, error.as_deref(), cx);
        }
        let collapsed = is_collapsed(&self.collapsed_folders, id, filtering);
        let mount = self.mount.clone();
        let header = div().id(("mkmacro-folder-header", id)).child(
            self.button(
                ("mkmacro-folder-collapse", id),
                format!("{} {title}", if collapsed { "▸" } else { "▾" }),
                filtering || !self.authoring_unblocked(cx),
                cx,
                move |view, _, cx| {
                    if view.draft.folders.iter().any(|folder| folder.id == id)
                        && !view.collapsed_folders.remove(&id)
                    {
                        view.collapsed_folders.insert(id);
                    }
                    cx.notify();
                },
            )
            .small()
            .accessibility_label(title.to_owned()),
        );
        if !self.authoring_unblocked(cx) || self.baseline.is_none() || self.preserves_numeric_text(cx)
        {
            return header.into_any_element();
        }
        self.folder_context_menu(header, id, mount, cx)
    }

    #[inline(never)]
    fn folder_context_menu(
        &self,
        header: Stateful<Div>,
        id: u64,
        mount: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let base = FolderSnapshot::capture(&self.draft, id);
        header
            .context_menu(move |mut menu, _, _| {
                let Some(base) = &base else {
                    return menu;
                };
                for (label, command) in [
                    ("New Macro Here", FolderCommand::NewMacro),
                    ("Rename Folder", FolderCommand::Rename),
                    ("Delete Folder", FolderCommand::Delete),
                ] {
                    let owner = owner.clone();
                    let mount = mount.clone();
                    let base = base.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.run_folder_command(&base, &mount, command, window, cx)
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    #[inline(never)]
    fn folder_rename_row(
        &self,
        receipt: &Arc<FolderSnapshot>,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rename = receipt.clone();
        let cancel = receipt.clone();
        let mount = self.mount.clone();
        let cancel_mount = mount.clone();
        div().id(("mkmacro-folder-rename", receipt.id)).flex().flex_col().gap_1().w_full()
            .child(Input::new(&self.fields[FOLDER_NAME]).aria_label("Folder name").disabled(self.busy()))
            .children(error.map(|error| Label::new(error.to_owned()).id("mkmacro-folder-rename-error")))
            .child(div().flex().gap_1()
                .child(Button::new("mkmacro-folder-rename-submit").label("Rename").small().tab_stop(true)
                    .disabled(self.busy()).on_click(cx.listener(move |view, _, window, cx| {
                        view.submit_folder_rename(&rename, &mount, window, cx);
                    })))
                .child(Button::new("mkmacro-folder-rename-cancel").label("Cancel").small().tab_stop(true)
                    .disabled(self.busy()).on_click(cx.listener(move |view, _, window, cx| {
                        if view.live(&cancel_mount, window)
                            && matches!(&view.folder_operation, Some(Operation::Rename { receipt, .. }) if Arc::ptr_eq(receipt, &cancel))
                        {
                            view.cancel_folder_operation(window, cx);
                        }
                    }))))
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn folder_delete_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Operation::Delete(receipt)) = &self.folder_operation else {
            return None;
        };
        let confirm = receipt.clone();
        let cancel = receipt.clone();
        let mount = self.mount.clone();
        let cancel_mount = mount.clone();
        let prompt = format!(
            "Delete folder \"{}\"? Members: {}.",
            receipt.name,
            receipt.members.len()
        );
        Some(div().id("mkmacro-folder-delete-confirmation").role(Role::Group)
            .aria_label("Confirm folder deletion").absolute().right_2().bottom(px(94.)).w(px(330.)).max_w_full()
            .p_3().rounded_md().border_1().border_color(cx.theme().border).bg(cx.theme().background)
            .flex().flex_col().gap_2()
            .child(Label::new(prompt).id("mkmacro-folder-delete-title"))
            .child(Label::new("Members will move to Unfiled. No macros will be deleted.").id("mkmacro-folder-delete-note"))
            .child(div().flex().gap_2()
                .child(Button::new("mkmacro-folder-delete-confirm").label("Confirm").tab_stop(true)
                    .track_focus(&self.folder_confirm_focus).on_click(cx.listener(move |view, _, window, cx| {
                        if view.folder_receipt_is_current(&confirm, &mount, window, cx)
                            && view.folder_delete_pending() && delete_folder(&mut view.draft, confirm.id)
                        {
                            view.collapsed_folders.remove(&confirm.id);
                            view.status = None;
                            view.cancel_folder_operation(window, cx);
                        }
                    })))
                .child(Button::new("mkmacro-folder-delete-cancel").label("Cancel").tab_stop(true)
                    .track_focus(&self.folder_cancel_focus).on_click(cx.listener(move |view, _, window, cx| {
                        if view.live(&cancel_mount, window)
                            && matches!(&view.folder_operation, Some(Operation::Delete(receipt)) if Arc::ptr_eq(receipt, &cancel))
                        {
                            view.cancel_folder_operation(window, cx);
                        }
                    }))))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BTreeSet, FolderSnapshot, MkMacroDocument, create_folder, create_macro_in_folder,
        delete_folder, is_collapsed, rename_folder,
    };
    use multi_launcher::mkmacro::editor_mutation::FolderNameError;

    #[test]
    fn mkmacro_row_menu_moves_exact_member_and_rejects_stale_requests() {
        use super::{Arc, MacroTarget, diagnostics::Draft, utility_mount::MountOwner};

        let mut draft = Draft::default();
        let folder = create_folder(&mut draft);
        let witness = create_macro_in_folder(&mut draft, None).unwrap();
        let id = create_macro_in_folder(&mut draft, None).unwrap();
        let owner = MountOwner::default();
        let selection = Arc::new(());
        let target = MacroTarget {
            id,
            folder: None,
            revision: draft.revision().clone(),
            selection: selection.clone(),
            mount: owner.attach(),
        };
        let mut expected = (*draft).clone();
        assert!(!target.move_to(&mut draft, &selection, None));
        assert!(!target.move_to(&mut draft, &selection, Some(0)));
        assert!(!target.move_to(&mut draft, &selection, Some(u64::MAX)));
        assert!(!target.move_to(&mut draft, &Arc::new(()), Some(folder)));
        assert_eq!(*draft, expected);
        assert!(target.move_to(&mut draft, &selection, Some(folder)));
        expected.macros.iter_mut().find(|item| item.id == id).unwrap().folder_id = Some(folder);
        assert_eq!(*draft, expected);
        assert_eq!(draft.macros[0].id, witness);
        assert!(!target.current(&draft, &selection));
        let filed = MacroTarget {
            revision: draft.revision().clone(),
            folder: Some(folder),
            ..target
        };
        assert!(filed.move_to(&mut draft, &selection, None));
        let unfiled = MacroTarget { revision: draft.revision().clone(), folder: None, ..filed };
        owner.retire();
        assert!(!unfiled.move_to(&mut draft, &selection, Some(folder)));
        assert!(draft.macros.iter().all(|item| item.folder_id.is_none()));
    }

    #[test]
    fn mkmacro_folder_receipt_rejects_changed_name_or_members_and_collapse_stays_ephemeral() {
        let mut draft = MkMacroDocument::default();
        let id = create_folder(&mut draft);
        let empty = FolderSnapshot::capture(&draft, id).unwrap();
        assert!(empty.is_current(&draft));
        let member = create_macro_in_folder(&mut draft, Some(id)).unwrap();
        assert!(!empty.is_current(&draft));
        let with_member = FolderSnapshot::capture(&draft, id).unwrap();
        assert_eq!(with_member.members, [member]);
        assert!(rename_folder(&mut draft, id, "  Release staging Ω  ").unwrap());
        assert!(!with_member.is_current(&draft));
        let renamed = FolderSnapshot::capture(&draft, id).unwrap();
        let collapsed = BTreeSet::from([id]);
        let before = draft.clone();
        assert!(is_collapsed(&collapsed, id, false));
        assert!(!is_collapsed(&collapsed, id, true));
        assert!(is_collapsed(&collapsed, id, false));
        assert_eq!(draft, before);
        assert!(renamed.is_current(&draft));
    }

    #[test]
    fn mkmacro_folder_shared_mutations_keep_ids_members_and_unrelated_draft_exact() {
        let mut draft = MkMacroDocument::default();
        let existing = create_folder(&mut draft);
        assert!(rename_folder(&mut draft, existing, "new folder").unwrap());
        let destination = create_folder(&mut draft);
        assert_eq!(draft.folders[1].name, "New Folder 2");
        let unrelated = create_folder(&mut draft);
        assert!(rename_folder(&mut draft, unrelated, "École").unwrap());
        let member = create_macro_in_folder(&mut draft, Some(destination)).unwrap();
        let witness = create_macro_in_folder(&mut draft, None).unwrap();
        let before = draft.clone();
        assert_eq!(
            rename_folder(&mut draft, destination, "  école  "),
            Err(FolderNameError::Duplicate("École".into()))
        );
        assert!(!rename_folder(&mut draft, destination, "  New Folder 2  ").unwrap());
        assert_eq!(draft, before);
        assert!(delete_folder(&mut draft, destination));
        let mut expected = before;
        expected.folders.retain(|folder| folder.id != destination);
        expected
            .macros
            .iter_mut()
            .find(|item| item.id == member)
            .unwrap()
            .folder_id = None;
        assert_eq!(draft, expected);
        assert_eq!(draft.macros[1].id, witness);
        assert!(!delete_folder(&mut draft, destination));
    }
}
