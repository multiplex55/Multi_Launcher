use super::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::base::Positioner;

#[derive(Clone)]
struct Receipt {
    serial: u64,
    row: RowReceipt,
    revision: Arc<()>,
    selection: Arc<()>,
    clipboard_epoch: Arc<()>,
    block: MarkerTarget,
}

impl Receipt {
    fn is_current(
        &self,
        serial: u64,
        selected: Option<u64>,
        table_epoch: &Arc<()>,
        mount: &utility_mount::MountReceipt,
        revision: &Arc<()>,
        selection: &Arc<()>,
        clipboard_epoch: &Arc<()>,
        block: Option<&MarkerTarget>,
        selected_steps: &BTreeSet<u64>,
        check_clipboard: bool,
    ) -> bool {
        self.serial == serial
            && self.row.matches(selected, table_epoch, mount)
            && Arc::ptr_eq(&self.revision, revision)
            && Arc::ptr_eq(&self.selection, selection)
            && (!check_clipboard || Arc::ptr_eq(&self.clipboard_epoch, clipboard_epoch))
            && block == Some(&self.block)
            && selected_steps.contains(&self.row.key.1)
    }
}

fn entries_for_target(
    target: &MarkerTarget,
    breakpoint_locked: bool,
    selection_safe: bool,
) -> Vec<MarkerMenuEntry> {
    match target {
        MarkerTarget::Complete(block) => marker_menu_entries(block.kind, breakpoint_locked, selection_safe),
        MarkerTarget::Unclosed { .. } => vec![
            MarkerMenuEntry { label: "Edit", command: MarkerMenuCommand::EditBlock, enabled: true, separator_before: false },
            MarkerMenuEntry { label: "Delete Block", command: MarkerMenuCommand::Delete, enabled: false, separator_before: true },
            MarkerMenuEntry { label: "Unwrap Block", command: MarkerMenuCommand::Unwrap, enabled: false, separator_before: false },
        ],
    }
}

struct OpenMenu {
    receipt: Receipt,
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    focus: FocusHandle,
    _dismiss: Subscription,
    _activation: Subscription,
}

#[derive(Default)]
pub(in crate::gpui_frontend::mkmacro) struct State {
    serial: u64,
    open: Option<OpenMenu>,
}

impl State {
    pub(in crate::gpui_frontend::mkmacro) fn dismiss(&mut self) {
        self.open = None;
    }

    pub(in crate::gpui_frontend::mkmacro) fn owns_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.open
            .as_ref()
            .is_some_and(|menu| menu.focus.contains_focused(window, cx))
    }

    fn take(&mut self, serial: u64) -> Option<OpenMenu> {
        if self
            .open
            .as_ref()
            .is_some_and(|menu| menu.receipt.serial == serial)
        {
            self.open.take()
        } else {
            None
        }
    }
}

impl Manager {
    pub(super) fn open_marker_menu(
        &mut self,
        row: &RowReceipt,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(block) = self.marker_target_current(row, window, cx) else {
            return false;
        };
        if !self.step_selection.ids.contains(&row.key.1) {
            self.step_selection.replace([row.key.1]);
            self.step_selection_epoch = Arc::new(());
            self.step_reveal = None;
        }
        let Some(item) = self.selected() else {
            return false;
        };
        let selection_safe = multi_launcher::mkmacro::editor_mutation::normalize_selection(
            &item.steps,
            &self.step_selection.ids,
        )
        .is_ok();
        let breakpoint_enabled = !self.breakpoints_runtime_locked(cx);

        self.marker_menu.serial = self.marker_menu.serial.wrapping_add(1);
        let receipt = Receipt {
            serial: self.marker_menu.serial,
            row: row.clone(),
            revision: self.draft.revision().clone(),
            selection: self.step_selection_epoch.clone(),
            clipboard_epoch: self.step_clipboard.epoch.clone(),
            block: block.clone(),
        };
        let selected = Rc::new(RefCell::new(None));
        let menu_receipt = receipt.clone();
        let clicked = selected.clone();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let mut menu = menu.max_w(px(162.));
            for entry in entries_for_target(
                &menu_receipt.block,
                !breakpoint_enabled,
                selection_safe,
            ) {
                if entry.separator_before {
                    menu = menu.separator();
                }
                let label = entry.label;
                let command = entry.command;
                let clicked = clicked.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .h(px(31.))
                            .flex()
                            .items_center()
                            .child(gpui::Text::new(label.into(), label.into()))
                    })
                    .disabled(!entry.enabled)
                    .on_click(move |_, _, _| {
                        *clicked.borrow_mut() = Some(command);
                    }),
                );
            }
            menu
        });
        let focus = menu.focus_handle(cx);
        let weak = cx.entity().downgrade();
        let serial = receipt.serial;
        let choice = selected.clone();
        let dismiss = window.subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                let Some(open) = view.marker_menu.take(serial) else {
                    return;
                };
                let command = choice.borrow_mut().take();
                view.finish_marker_menu_dismissal(open, command, window, cx);
                cx.notify();
            });
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if window.is_window_active() {
                return;
            }
            if view
                .marker_menu
                .open
                .as_ref()
                .is_some_and(|menu| menu.receipt.serial == serial)
            {
                view.marker_menu.dismiss();
                cx.notify();
            }
        });

        self.marker_menu.open = Some(OpenMenu {
            receipt,
            position,
            menu,
            focus: focus.clone(),
            _dismiss: dismiss,
            _activation: activation,
        });
        self.step_table_focus.focus(window, cx);
        focus.focus(window, cx);
        cx.notify();
        true
    }

    pub(in crate::gpui_frontend::mkmacro) fn render_marker_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let receipt = self.marker_menu.open.as_ref()?.receipt.clone();
        let current = self.marker_menu_receipt_current(&receipt, false, window, cx);
        let Some(open) = self.marker_menu.open.as_ref() else {
            return None;
        };
        if !current
            || self.rehosting
            || !window.is_window_active()
            || !self.mounted(window.window_handle().window_id(), self.popout)
            || window.has_active_dialog(cx)
            || !open.focus.contains_focused(window, cx)
        {
            self.marker_menu.dismiss();
            return None;
        }

        let serial = receipt.serial;
        let surface = appearance::to_hsla(appearance::current(cx).palette.window_surface)
            .alpha(0.4);
        let left_serial = serial;
        let backdrop = div()
            .absolute()
            .inset_0()
            .bg(surface)
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    view.dismiss_marker_menu_outside(left_serial, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.dismiss_marker_menu_outside(serial, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            );
        let position = open.position;
        let menu = open.menu.clone();
        Some(
            div()
                .absolute()
                .inset_0()
                .child(backdrop)
                .child(
                    deferred(
                        Positioner::pointer_menu(position)
                            .margin(px(0.))
                            .occlude()
                            .child(menu),
                    )
                    .with_priority(gpui_kit::base::POPUP_PRIORITY),
                )
                .into_any_element(),
        )
    }

    pub(in crate::gpui_frontend::mkmacro) fn marker_menu_sources_current(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(receipt) = self
            .marker_menu
            .open
            .as_ref()
            .map(|menu| menu.receipt.clone())
        else {
            return false;
        };
        self.marker_menu_receipt_current(&receipt, false, window, cx)
    }

    fn marker_menu_receipt_current(
        &mut self,
        receipt: &Receipt,
        check_clipboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let block = self.marker_target_current(&receipt.row, window, cx);
        receipt.is_current(
            self.marker_menu.serial,
            self.selected,
            &self.step_table_epoch,
            &self.mount,
            self.draft.revision(),
            &self.step_selection_epoch,
            &self.step_clipboard.epoch,
            block.as_ref(),
            &self.step_selection.ids,
            check_clipboard,
        )
    }

    fn dismiss_marker_menu_outside(
        &mut self,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.marker_menu.take(serial) else {
            return;
        };
        if self.marker_menu_receipt_current(&open.receipt, false, window, cx) {
            self.finish_marker_menu_dismissal(open, None, window, cx);
        }
        cx.notify();
    }

    fn finish_marker_menu_dismissal(
        &mut self,
        open: OpenMenu,
        command: Option<MarkerMenuCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu_focus = open.focus;
        let receipt = open.receipt;
        let return_focus = self.step_table_focus.clone();
        let restore_focus = menu_focus.contains_focused(window, cx)
            || return_focus.is_focused(window);
        if !restore_focus {
            return;
        }
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if !restore_focus
                    || !window.is_window_active()
                    || !view.marker_menu_receipt_current(
                        &receipt,
                        command.is_some_and(marker_command_uses_clipboard),
                        window,
                        cx,
                    )
                    || !view.mounted(window.window_handle().window_id(), view.popout)
                    || !window.focused(cx).is_none_or(|focus| {
                        focus == return_focus || menu_focus.contains(&focus, window)
                    })
                {
                    return;
                }
                return_focus.focus(window, cx);
                if let Some(command) = command {
                    view.run_marker_menu_command(command, receipt, window, cx);
                }
            });
        });
    }

    fn run_marker_menu_command(
        &mut self,
        command: MarkerMenuCommand,
        receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == MarkerMenuCommand::EditBlock {
            let (id, kind) = receipt.block.edit();
            self.prior_focus = Some(ManagerFocus::StepTable);
            self.begin_action(Some(id), kind, window, cx);
            return;
        }
        let MarkerTarget::Complete(block) = receipt.block else {
            return;
        };
        match command {
            MarkerMenuCommand::EditBlock => return,
            MarkerMenuCommand::RunFrom => self.begin_marker_preflight(
                playback::MarkerRunFrom::Run,
                receipt.row.key.1,
                receipt.revision,
                receipt.selection,
                window,
                cx,
            ),
            MarkerMenuCommand::DebugFrom => self.begin_marker_preflight(
                playback::MarkerRunFrom::Debug,
                receipt.row.key.1,
                receipt.revision,
                receipt.selection,
                window,
                cx,
            ),
            MarkerMenuCommand::ToggleBreakpoint => {
                self.toggle_row_breakpoint(&receipt.row, window, cx);
            }
            MarkerMenuCommand::InsertAbove => self.apply_marker_row_mutation(
                receipt.row.key,
                RowCommand::InsertAbove,
                window,
                cx,
            ),
            MarkerMenuCommand::InsertBelow => self.apply_marker_row_mutation(
                receipt.row.key,
                RowCommand::InsertBelow,
                window,
                cx,
            ),
            MarkerMenuCommand::Delete => {
                // The stock Delete Block command removes the entire retained
                // selection, including other selected blocks and ordinary rows.
                if Arc::ptr_eq(&receipt.revision, self.draft.revision())
                    && Arc::ptr_eq(&receipt.selection, &self.step_selection_epoch)
                    && self.step_selection.ids.contains(&receipt.row.key.1)
                    && self.marker_block_current(&receipt.row, window, cx).as_ref() == Some(&block)
                {
                    self.apply_marker_mutation(receipt.row.key, &block, BlockMarkerCommand::Delete, window, cx);
                }
            }
            MarkerMenuCommand::Unwrap if block.else_marker.is_some() => {
                self.request_if_unwrap(
                    IfUnwrap {
                        row: receipt.row,
                        block,
                        revision: receipt.revision,
                        selection: receipt.selection,
                    },
                    window,
                    cx,
                );
            }
            MarkerMenuCommand::Unwrap => self.apply_marker_mutation(
                receipt.row.key,
                &block,
                BlockMarkerCommand::Unwrap,
                window,
                cx,
            ),
            MarkerMenuCommand::Copy => {
                let _ = self.run_step_clipboard(
                    step_clipboard::Command::Copy,
                    receipt.row.key.0,
                    window,
                    cx,
                );
            }
            MarkerMenuCommand::Cut => {
                let _ = self.run_step_clipboard(
                    step_clipboard::Command::Cut,
                    receipt.row.key.0,
                    window,
                    cx,
                );
            }
            MarkerMenuCommand::Paste => {
                let _ = self.run_step_clipboard(
                    step_clipboard::Command::Paste,
                    receipt.row.key.0,
                    window,
                    cx,
                );
            }
            MarkerMenuCommand::EditAnnotations => {
                self.prior_focus = Some(ManagerFocus::StepTable);
                self.begin_action_annotations(receipt.row.key.1, window, cx);
            }
            MarkerMenuCommand::Duplicate => self.apply_marker_row_mutation(
                receipt.row.key,
                RowCommand::Duplicate,
                window,
                cx,
            ),
            MarkerMenuCommand::Fold => self.toggle_marker_fold(&block, window, cx),
        }
    }
}

fn marker_command_uses_clipboard(command: MarkerMenuCommand) -> bool {
    matches!(
        command,
        MarkerMenuCommand::Copy | MarkerMenuCommand::Cut | MarkerMenuCommand::Paste
    )
}

pub(super) fn attach(
    row: Stateful<Div>,
    receipt: RowReceipt,
    cx: &mut Context<Manager>,
) -> AnyElement {
    row.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
            if view.open_marker_menu(&receipt, event.position, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
        }),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::Receipt;
    use crate::gpui_frontend::mkmacro::step_fields::RowReceipt;
    use crate::gpui_frontend::utility_mount::MountOwner;
    use multi_launcher::mkmacro::{MkAction, MkCondition, MkStep, analyze_structure};
    use std::{collections::BTreeSet, sync::Arc};

    #[test]
    fn unclosed_marker_menu_limits_authority_to_plain_edit() {
        use super::{MarkerMenuCommand, MarkerTarget, MkBlockKind, entries_for_target};
        let target = MarkerTarget::Unclosed { opener_id: 41, kind: MkBlockKind::If };
        let entries = entries_for_target(&target, false, true);
        let enabled: Vec<_> = entries.iter().filter(|entry| entry.enabled)
            .map(|entry| (entry.command, entry.label)).collect();
        assert_eq!(enabled, [(MarkerMenuCommand::EditBlock, "Edit")]);
        for command in [MarkerMenuCommand::Delete, MarkerMenuCommand::Unwrap] {
            assert!(entries.iter().any(|entry| entry.command == command && !entry.enabled));
        }
    }

    #[test]
    fn marker_menu_receipt_rejects_stale_row_draft_selection_mount_and_clipboard() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let macro_id = 9;
        let marker_id = 41;
        let table_epoch = Arc::new(());
        let revision = Arc::new(());
        let selection = Arc::new(());
        let clipboard_epoch = Arc::new(());
        let steps = [
            MkStep {
                id: marker_id,
                enabled: true,
                breakpoint: false,
                repeat: 1,
                delay_after_ms: 0,
                on_error: Default::default(),
                metadata: Default::default(),
                action: MkAction::If(MkCondition::All { conditions: vec![] }),
            },
            MkStep {
                id: 42,
                enabled: true,
                breakpoint: false,
                repeat: 1,
                delay_after_ms: 0,
                on_error: Default::default(),
                metadata: Default::default(),
                action: MkAction::EndIf,
            },
        ];
        let block = analyze_structure(&steps)
            .block_for_marker(marker_id)
            .unwrap()
            .clone();
        let block = super::MarkerTarget::Complete(block);
        let receipt = Receipt {
            serial: 6,
            row: RowReceipt {
                key: (macro_id, marker_id),
                epoch: table_epoch.clone(),
                mount: mount.clone(),
            },
            revision: revision.clone(),
            selection: selection.clone(),
            clipboard_epoch: clipboard_epoch.clone(),
            block: block.clone(),
        };
        let selected_steps = BTreeSet::from([marker_id]);
        let stale_table_epoch = Arc::new(());
        let stale_revision = Arc::new(());
        let stale_selection = Arc::new(());
        let stale_clipboard_epoch = Arc::new(());
        let current = |serial, selected, table, mounted, draft, selected_epoch, clipboard, current_block, check_clipboard| {
            receipt.is_current(
                serial,
                selected,
                table,
                mounted,
                draft,
                selected_epoch,
                clipboard,
                current_block,
                &selected_steps,
                check_clipboard,
            )
        };

        assert!(current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            true,
        ));
        let unfinished = super::MarkerTarget::Unclosed {
            opener_id: marker_id,
            kind: super::MkBlockKind::If,
        };
        assert!(!receipt.is_current(
            6, Some(macro_id), &table_epoch, &mount, &revision, &selection,
            &clipboard_epoch, Some(&unfinished), &selected_steps, false,
        ));
        assert!(!current(
            7,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(!current(
            6,
            Some(macro_id),
            &stale_table_epoch,
            &mount,
            &revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(!current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &stale_revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(!current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &stale_selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &stale_clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(!current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &stale_clipboard_epoch,
            Some(&block),
            true,
        ));
        assert!(!current(
            6,
            Some(macro_id + 1),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        let replacement_mount = owner.attach();
        assert!(!current(
            6,
            Some(macro_id),
            &table_epoch,
            &replacement_mount,
            &revision,
            &selection,
            &clipboard_epoch,
            Some(&block),
            false,
        ));
        assert!(!current(
            6,
            Some(macro_id),
            &table_epoch,
            &mount,
            &revision,
            &selection,
            &clipboard_epoch,
            None,
            false,
        ));
    }
}
