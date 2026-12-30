//! Each menu owns its focus and geometry. Jump only moves focus. An explicit
//! click or confirmation revalidates the captured document before dispatch.
use super::*;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::notes_markdown::MarkdownExportFormat;
use std::cell::Cell;

#[derive(Clone, Copy)]
enum Command {
    Edit(authoring::Action),
    Export(MarkdownExportFormat),
    Print,
}
type Row = (&'static str, Command);

fn edit_rows(kind: AuthoringMenuKind, table: Option<authoring::TableContext>) -> Vec<Row> {
    use authoring::Action::*;
    use authoring::TableAction::*;
    let choices = match kind {
        AuthoringMenuKind::Format => vec![
            ("Bold", Bold),
            ("Italic", Italic),
            ("Strike", Strike),
            ("Inline code", InlineCode),
            ("Link…", Link),
            ("Image…", Image),
        ],
        AuthoringMenuKind::Insert => vec![
            ("Heading 1", Heading(1)),
            ("Heading 2", Heading(2)),
            ("Heading 3", Heading(3)),
            ("Quote", Quote),
            ("Bullet", Bullet),
            ("Task", Task),
            ("Code fence", CodeFence),
            ("Wiki link", WikiLink),
            ("2-column table", TwoColumnTable),
        ],
        AuthoringMenuKind::Table => {
            let Some(t) = table else {
                return Vec::new();
            };
            [
                (t.has_insert_row(), "Insert row below", InsertRowBelow),
                (t.has_insert_column(), "Insert column", InsertColumn),
                (t.has_remove_row(), "Remove last row", RemoveLastRow),
                (
                    t.has_remove_column(),
                    "Remove last column",
                    RemoveLastColumn,
                ),
                (t.has_first_cell(), "Set first cell", SetFirstCell),
            ]
            .into_iter()
            .filter_map(|(enabled, label, action)| enabled.then_some((label, Table(action))))
            .collect()
        }
    };
    choices
        .into_iter()
        .map(|(label, action)| (label, Command::Edit(action)))
        .collect()
}

fn export_rows() -> Vec<Row> {
    vec![
        (
            "Markdown (.md)",
            Command::Export(MarkdownExportFormat::Markdown),
        ),
        (
            "Static HTML (.html)",
            Command::Export(MarkdownExportFormat::Html),
        ),
        ("Export / Print…", Command::Print),
    ]
}

struct Origin {
    mount: utility_mount::MountReceipt,
    epoch: u64,
    revision: Option<u64>,
    mode: ViewMode,
    edit: Option<AuthoringSnapshot>,
    return_focus: FocusHandle,
}

fn outside_focus_unclaimed(
    focused: Option<&FocusHandle>,
    container: &FocusHandle,
    rows: &[FocusHandle],
) -> bool {
    focused.is_none_or(|focus| focus == container || rows.contains(focus))
}

impl Origin {
    fn current(&self, studio: &Studio, window: &mut Window, cx: &mut Context<Studio>) -> bool {
        studio.open
            && self.mount.matches(&studio.mount)
            && self.mount.is_current()
            && self.epoch == studio.document_epoch
            && self.mode == studio.mode
            && !studio.busy()
            && !studio.pending()
            && !window.has_active_prompt()
            && studio
                .document
                .as_ref()
                .and_then(MarkdownDocument::revision)
                == self.revision
            && studio.input_owner_current(window, cx)
            && (studio.popout
                || studio.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.root_visibility.visible.load(Ordering::Acquire)
                        && root.floating_workspace.active_capture().is_none()
                        && !root.root_menu_or_dialog_open(&window.context_stack())
                }))
            && match &self.edit {
                Some(snapshot) => studio.authoring_snapshot_current(snapshot, window, cx),
                None => studio.export.is_none() && !studio.source.read(cx).has_active_composition(),
            }
    }
}

pub(super) struct AuthoringMenu {
    origin: Origin,
    position: Point<Pixels>,
    rows: Vec<Row>,
    focus: FocusHandle,
    handles: Vec<FocusHandle>,
    scroll: ScrollHandle,
    offset: Option<Point<Pixels>>,
    jump: scoped_jump::ScopedJump,
    _blur: Subscription,
    _activation: Subscription,
}

fn next_index(current: Option<usize>, len: usize, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match key {
        "home" => Some(0),
        "end" => Some(len - 1),
        "down" => Some(current.map_or(0, |i| (i + 1) % len)),
        "up" => Some(current.map_or(len - 1, |i| (i + len - 1) % len)),
        _ => None,
    }
}

impl Studio {
    pub(super) fn render_export_menu(&self, locked: bool, cx: &mut Context<Self>) -> AnyElement {
        let enabled = !locked && self.export.is_none();
        let position = Rc::new(Cell::new(None));
        let anchor = position.clone();
        let mount = self.mount.clone();
        let epoch = self.document_epoch;
        let button = Button::new("studio-export")
            .label(if self.export.is_some() {
                "Exporting…"
            } else {
                "Export"
            })
            .disabled(!enabled)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if mount.matches(&studio.mount)
                    && epoch == studio.document_epoch
                    && let Some(position) = position.get()
                {
                    studio.open_popup(position, None, export_rows(), window, cx);
                }
            }));
        div()
            .relative()
            .child(
                self.jump
                    .button(button, "studio-export", "Export", enabled, cx),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        anchor.set(Some(bounds.origin + point(px(0.), bounds.size.height)))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    pub(super) fn open_authoring_menu(
        &mut self,
        kind: AuthoringMenuKind,
        position: Point<Pixels>,
        snapshot: AuthoringSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let table = if matches!(kind, AuthoringMenuKind::Table) {
            authoring::TableContext::at_selection(&snapshot.source, &snapshot.selection)
        } else {
            None
        };
        self.open_popup(position, Some(snapshot), edit_rows(kind, table), window, cx);
    }

    fn open_popup(
        &mut self,
        position: Point<Pixels>,
        edit: Option<AuthoringSnapshot>,
        rows: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.authoring_menu.is_some() || rows.is_empty() {
            return;
        }
        // The toolbar's Jump handles are retired while the popup is open.
        // Restore a pane handle that survives that handoff.
        let return_focus = if self.mode == ViewMode::Preview {
            self.preview_focus.clone()
        } else {
            self.source.focus_handle(cx)
        };
        let origin = Origin {
            mount: self.mount.clone(),
            epoch: self.document_epoch,
            revision: self.document.as_ref().and_then(MarkdownDocument::revision),
            mode: self.mode,
            edit,
            return_focus,
        };
        if !origin.current(self, window, cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let jump = scoped_jump::ScopedJump::new(
            "markdown-studio-popup",
            root.read(cx).search_jump_mode.fresh(),
        );
        let generation = jump.generation;
        let focus = cx.focus_handle();
        let blur = cx.on_focus_out(&focus, window, move |_, _, window, cx| {
            let owner = cx.weak_entity();
            window.defer(cx, move |window, app| {
                let _ = owner.update(app, |studio, cx| {
                    if studio.authoring_menu.as_ref().is_some_and(|menu| {
                        menu.jump.generation == generation
                            && !menu.focus.contains_focused(window, cx)
                    }) {
                        studio.retire_popup(generation, cx);
                    }
                });
            });
        });
        let activation = cx.observe_window_activation(window, move |studio, window, cx| {
            if !window.is_window_active() {
                studio.retire_popup(generation, cx);
            }
        });
        let handles = rows
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        self.authoring_menu = Some(AuthoringMenu {
            origin,
            position,
            rows,
            focus: focus.clone(),
            handles,
            jump,
            scroll: ScrollHandle::new(),
            offset: None,
            _blur: blur,
            _activation: activation,
        });
        focus.focus(window, cx);
        cx.notify();
    }

    fn retire_popup(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self
            .authoring_menu
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == generation)
        {
            self.authoring_menu = None;
            cx.notify();
        }
    }

    fn dismiss_outside(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self
            .authoring_menu
            .take_if(|menu| menu.jump.generation == generation)
        else {
            return;
        };
        // Let the outside control claim focus before deciding whether a return
        // is needed. Keep the retired handles alive through that decision.
        let AuthoringMenu {
            origin,
            focus,
            handles,
            ..
        } = menu;
        let owner = cx.weak_entity();
        cx.notify();
        window.defer(cx, move |window, app| {
            let _ = owner.update(app, |studio, cx| {
                let contexts = window.context_stack();
                if studio.authoring_menu.is_some()
                    || (context_stack_has_primary(&contexts, "PopupMenu")
                        && !context_stack_has_primary(&contexts, "MarkdownStudioPopup"))
                    || !outside_focus_unclaimed(window.focused(cx).as_ref(), &focus, &handles)
                    || !origin.current(studio, window, cx)
                {
                    return;
                }
                origin.return_focus.focus(window, cx);
            });
        });
    }

    fn current_popup(
        &self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&AuthoringMenu> {
        self.authoring_menu.as_ref().filter(|menu| {
            menu.jump.generation == generation
                && menu.focus.contains_focused(window, cx)
                && menu.origin.current(self, window, cx)
        })
    }

    fn finish_popup(
        &mut self,
        generation: u64,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.current_popup(generation, window, cx) else {
            self.retire_popup(generation, cx);
            return;
        };
        let command = index.and_then(|index| menu.rows.get(index).map(|row| row.1));
        let Some(menu) = self.authoring_menu.take() else {
            return;
        };
        let origin = menu.origin;
        origin.return_focus.focus(window, cx);
        cx.notify();
        let Some(command) = command else {
            return;
        };
        let owner = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let _ = owner.update(app, |studio, cx| {
                if studio.authoring_menu.is_some()
                    || !origin.return_focus.is_focused(window)
                    || !origin.current(studio, window, cx)
                {
                    return;
                }
                match command {
                    Command::Edit(action) => {
                        if let Some(snapshot) = &origin.edit {
                            studio.apply_authoring_action(snapshot, action, window, cx);
                        }
                    }
                    Command::Export(format) => studio.export_file(format, window, cx),
                    Command::Print => studio.open_print(window, cx),
                }
            });
        });
    }

    fn popup_key(
        &mut self,
        generation: u64,
        key: &str,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.current_popup(generation, window, cx) else {
            return;
        };
        let selected = menu
            .handles
            .iter()
            .position(|handle| handle.is_focused(window));

        if let Some(next) = next_index(selected, menu.rows.len(), key) {
            menu.handles[next].focus(window, cx);
            menu.scroll.scroll_to_item(next);
            cx.notify();
        } else if matches!(key, "escape" | "enter" | "space") {
            if !held && (key == "escape" || selected.is_some()) {
                self.finish_popup(
                    generation,
                    if key == "escape" { None } else { selected },
                    window,
                    cx,
                );
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

fn row_name(index: usize) -> String {
    format!("item/{index}")
}

fn measured_row(
    jump: &scoped_jump::ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
    len: usize,
) -> Option<usize> {
    if frame.generation != jump.generation || !frame.has_target(id) {
        return None;
    }
    (0..len).find(|&index| jump.id(row_name(index)) == *id)
}

impl Studio {
    pub(in crate::gpui_frontend) fn handle_popup_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.authoring_menu.as_ref() else {
            return false;
        };
        let valid = self
            .current_popup(menu.jump.generation, window, cx)
            .is_some()
            && menu.offset == Some(menu.scroll.offset())
            && scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.popout
                    || self.root.upgrade().is_some_and(|root| {
                        root.read(cx)
                            .root_visibility
                            .visible
                            .load(Ordering::Acquire)
                    }),
                window.is_window_active(),
                receipt,
            );
        let Some(menu) = self.authoring_menu.as_mut() else {
            return false;
        };
        if !valid {
            if menu.jump.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && receipt.modifiers == Modifiers::default()
            && matches!(receipt.virtual_key, 0x0d | 0x20 | 0x1b)
        {
            return true;
        }
        let jump = &mut menu.jump;
        if !jump.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = jump.frame.borrow();
        let retired = jump.controller.reconcile_frame(frame.as_ref());
        let outcome = jump
            .controller
            .process_key_down(receipt, frame.as_ref(), jump.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut jump.controller, &mut root.search_jump_mode)
        });
        if let Some(id) = outcome.selected_target
            && let Some(index) = frame
                .as_ref()
                .and_then(|frame| measured_row(jump, frame, &id, menu.handles.len()))
        {
            menu.handles[index].focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }

    pub(super) fn render_authoring_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.authoring_menu.as_ref()?;
        if !menu.origin.current(self, window, cx) {
            self.authoring_menu = None;
            return None;
        }
        let menu = self.authoring_menu.as_mut()?;
        menu.jump.controller.sync_configuration();
        let generation = menu.jump.generation;
        let draft = menu.jump.begin();
        let palette = appearance::current(cx).palette;
        let focus = appearance::to_hsla(palette.focus);
        let selected = appearance::to_hsla(palette.selection_fill);
        let hover = appearance::to_hsla(palette.control_hover_fill);
        let mut rows = div()
            .id("studio-popup-rows")
            .flex()
            .flex_col()
            .gap_y(px(2.))
            .p(px(4.))
            .max_h((window.viewport_size().height - px(18.)).max(px(40.)))
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for (index, &(label, _)) in menu.rows.iter().enumerate() {
            let item = div()
                .id(("studio-popup-row", index))
                .flex()
                .items_center()
                .min_h(gpui::rems(1.875))
                .px(px(6.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .role(gpui_kit::accesskit::Role::MenuItem)
                .aria_label(label)
                .track_focus(&menu.handles[index])
                .focus(move |row| row.bg(selected).border_color(focus))
                .hover(move |row| row.bg(hover))
                .child(div().flex_1().min_w_0().whitespace_normal().child(label))
                .on_hover(cx.listener(move |studio, hovered: &bool, window, cx| {
                    if *hovered
                        && !window.last_input_was_keyboard()
                        && let Some(menu) = studio.current_popup(generation, window, cx)
                        && let Some(handle) = menu.handles.get(index)
                    {
                        handle.focus(window, cx);
                    }
                }))
                .on_click(cx.listener(move |studio, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    studio.finish_popup(generation, Some(index), window, cx);
                }));
            let item = menu.jump.wrap(
                item,
                row_name(index),
                label,
                TargetKind::Action,
                index as u64,
                draft.clone(),
                cx,
            );
            rows = rows.child(div().flex_shrink_0().child(item));
        }
        let publisher = draft.map(|draft| {
            menu.jump
                .publish(draft, cx, move |studio, frame, window, cx, changed| {
                    let Some(menu) = studio
                        .authoring_menu
                        .as_mut()
                        .filter(|menu| menu.jump.generation == generation)
                    else {
                        return;
                    };
                    menu.offset = Some(menu.scroll.offset());
                    let focused =
                        window.is_window_active() && menu.focus.contains_focused(window, cx);
                    let controller = &mut menu.jump.controller;
                    let repaint = if focused {
                        controller.reconcile_frame(Some(frame))
                            || (changed && controller.is_active() && frame.matches_active_session)
                    } else {
                        controller.retire()
                    };
                    if repaint {
                        cx.notify();
                    }
                })
        });
        let panel = div()
            .id("markdown-studio-popup")
            .key_context("MarkdownStudioPopup")
            .role(gpui_kit::accesskit::Role::Menu)
            .occlude()
            .relative()
            .w(px(240.).min((window.viewport_size().width - px(16.)).max(px(40.))))
            .text_sm()
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .rounded(px(5.))
            .child(rows)
            .children(publisher)
            .focus_trap("studio-popup-trap", &menu.focus);
        let popup = div()
            .id("studio-popup-owner")
            .key_context("PopupMenu")
            .capture_key_down(
                cx.listener(move |studio, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers == Modifiers::default() {
                        studio.popup_key(
                            generation,
                            &event.keystroke.key,
                            event.is_held,
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_action(cx.listener(move |studio, _: &SelectUp, window, cx| {
                studio.popup_key(generation, "up", false, window, cx)
            }))
            .on_action(cx.listener(move |studio, _: &SelectDown, window, cx| {
                studio.popup_key(generation, "down", false, window, cx)
            }))
            .on_action(cx.listener(move |studio, _: &Confirm, window, cx| {
                studio.popup_key(generation, "enter", false, window, cx)
            }))
            .on_action(cx.listener(move |studio, _: &Cancel, window, cx| {
                studio.popup_key(generation, "escape", false, window, cx)
            }))
            .capture_action(cx.listener(
                move |studio, _: &gpui_kit::base::input::Escape, window, cx| {
                    studio.popup_key(generation, "escape", false, window, cx)
                },
            ))
            .on_mouse_down_out(cx.listener(move |studio, _: &MouseDownEvent, window, cx| {
                studio.dismiss_outside(generation, window, cx);
            }))
            .child(panel);
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .anchor(Anchor::TopLeft)
                    .child(popup),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};

    #[::core::prelude::v1::test]
    fn markdown_popup_outside_dismissal_only_reclaims_absent_or_retired_focus() {
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let container = cx.focus_handle();
            let rows = [cx.focus_handle(), cx.focus_handle()];
            let other = cx.focus_handle();
            assert!(outside_focus_unclaimed(None, &container, &rows));
            assert!(outside_focus_unclaimed(Some(&container), &container, &rows));
            assert!(outside_focus_unclaimed(Some(&rows[1]), &container, &rows));
            assert!(!outside_focus_unclaimed(Some(&other), &container, &rows));
        });
    }

    #[::core::prelude::v1::test]
    fn markdown_popup_order_and_table_availability_match_the_selection() {
        let labels = |rows: Vec<Row>| rows.into_iter().map(|row| row.0).collect::<Vec<_>>();
        assert_eq!(
            labels(edit_rows(AuthoringMenuKind::Format, None)),
            ["Bold", "Italic", "Strike", "Inline code", "Link…", "Image…"]
        );
        assert_eq!(
            labels(edit_rows(AuthoringMenuKind::Insert, None)),
            [
                "Heading 1",
                "Heading 2",
                "Heading 3",
                "Quote",
                "Bullet",
                "Task",
                "Code fence",
                "Wiki link",
                "2-column table"
            ]
        );
        assert_eq!(
            labels(export_rows()),
            ["Markdown (.md)", "Static HTML (.html)", "Export / Print…"]
        );
        assert!(edit_rows(AuthoringMenuKind::Table, None).is_empty());
        let rows = |rows, columns| {
            edit_rows(
                AuthoringMenuKind::Table,
                Some(authoring::TableContext { rows, columns }),
            )
        };
        assert_eq!(
            labels(rows(1, 1)),
            ["Insert row below", "Insert column", "Set first cell"]
        );
        assert_eq!(
            labels(rows(2, 2)),
            [
                "Insert row below",
                "Insert column",
                "Remove last row",
                "Remove last column",
                "Set first cell"
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn markdown_popup_navigation_wraps_without_activating_any_command() {
        assert_eq!(next_index(None, 6, "down"), Some(0));
        assert_eq!(next_index(None, 6, "up"), Some(5));
        assert_eq!(next_index(Some(0), 6, "up"), Some(5));
        assert_eq!(next_index(Some(5), 6, "down"), Some(0));
        assert_eq!(next_index(Some(1), 0, "home"), None);
        assert_eq!(next_index(Some(1), 6, "enter"), None);
    }

    #[::core::prelude::v1::test]
    fn markdown_popup_jump_resolves_only_measured_rows_in_the_original_menu() {
        let make = || {
            scoped_jump::ScopedJump::new(
                "markdown-studio-popup",
                JumpModeController::new(true, Default::default(), Default::default()),
            )
        };
        let mut jump = make();
        let rows = edit_rows(AuthoringMenuKind::Format, None);
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let clip = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(64.)));
        for (index, &(label, _)) in rows.iter().enumerate() {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(200.), px(30.)),
            );
            let metadata = TargetMetadata::new(
                jump.id(row_name(index)),
                label,
                TargetKind::Action,
                index as u64,
            );
            if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, clip) {
                draft.targets.push(target);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &jump.controller.alphabet(), metrics);
        assert_eq!(frame.target_ids().len(), 2);
        assert!(jump.controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'A'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = jump
            .controller
            .process_key_down(key, Some(&frame), jump.generation);
        let id = result.selected_target.unwrap();
        assert_eq!(measured_row(&jump, &frame, &id, rows.len()), Some(0));
        assert_eq!(
            measured_row(&jump, &frame, &jump.id(row_name(2)), rows.len()),
            None
        );
        assert_eq!(measured_row(&make(), &frame, &id, rows.len()), None);
    }
}
