//! Open Mode edits only the selected Recent Notes draft. Each opening owns
//! its option focus handles, checked edit receipt and measured Jump frame.
use super::*;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Icon, IconName};
use multi_launcher::launcher::jump_mode::TargetId;

const MODES: [(NoteOpenMode, &str, &str); 3] = [
    (
        NoteOpenMode::Panel,
        "Open note panel",
        "recent-notes/open-mode/panel",
    ),
    (
        NoteOpenMode::Dialog,
        "Open note dialog",
        "recent-notes/open-mode/dialog",
    ),
    (
        NoteOpenMode::Query,
        "Fill query only",
        "recent-notes/open-mode/query",
    ),
];

fn caption(mode: NoteOpenMode) -> &'static str {
    match mode {
        NoteOpenMode::Panel => MODES[0].1,
        NoteOpenMode::Dialog => MODES[1].1,
        NoteOpenMode::Query => MODES[2].1,
    }
}

fn choice(index: usize) -> Option<RecentNotesProperty> {
    MODES
        .get(index)
        .map(|&(mode, _, _)| RecentNotesProperty::OpenMode(mode))
}

#[derive(Clone)]
struct Receipt {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    revision: u64,
    inputs: [Entity<InputState>; 2],
    trigger: FocusHandle,
    popup: FocusHandle,
}

impl Receipt {
    fn current(&self, editor: &Editor, cx: &App) -> bool {
        editor.open
            && !editor.busy
            && !editor.unverified
            && !editor.rehosting
            && self.revision == editor.revision
            && editor.current_recent_notes_fields().is_some_and(|fields| {
                fields.token == self.token
                    && fields.mount.matches(&self.mount)
                    && fields.inputs == self.inputs
                    && fields.mode_focus == self.trigger
                    && fields.mode_popup == self.popup
            })
            && !editor.recent_notes_composing(cx)
            && !editor.recent_notes_drag_active()
            && matches!(editor.recent_notes_config(self.token), Some(Ok(_)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    opening: u64,
    revision: u64,
}

pub(in crate::gpui_frontend::dashboard_editor) struct NotesChooser {
    receipt: Receipt,
    host: HostAuthority,
    jump: scoped_jump::ScopedJump,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl NotesChooser {
    fn stamp(&self) -> Stamp {
        Stamp {
            opening: self.jump.generation,
            revision: self.receipt.revision,
        }
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<Editor>) {
        if let Some(row) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            row.focus(window, cx);
            cx.notify();
        }
    }
}

fn selected_option(
    core: &scoped_jump::ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (core.id(MODES.get(index)?.2) == *id).then_some(index)
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn prune_notes_chooser(&mut self, cx: &App) {
        if self
            .notes_chooser
            .as_ref()
            .is_some_and(|menu| !menu.receipt.current(self, cx) || self.recent_notes_pending(cx))
        {
            self.notes_chooser = None;
        }
    }

    fn dismiss_notes_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .notes_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.notes_chooser = None;
            cx.notify();
        }
    }

    fn notes_chooser_current(&self, stamp: Stamp, window: &mut Window, cx: &mut App) -> bool {
        self.notes_chooser.as_ref().is_some_and(|menu| {
            menu.stamp() == stamp
                && menu.receipt.current(self, cx)
                && !self.recent_notes_pending(cx)
                && self.chooser_owns_input(
                    &menu.host,
                    &menu.receipt.trigger,
                    &menu.receipt.popup,
                    "DashboardNotesChooser",
                    window,
                    cx,
                )
        })
    }

    fn open_notes_chooser(
        &mut self,
        mut receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pointer press can blur Count before the Popover announces open.
        // Accept only that exact field settlement, never a different draft edit.
        if !self.notes_control_current(&receipt.mount, receipt.revision, &receipt.inputs) {
            return;
        }
        receipt.revision = self.revision;
        if !receipt.current(self, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.focus.contains(&receipt.trigger, window)
            || !receipt.popup.is_focused(window)
            || self.slot_chooser.is_some()
            || self.pinned_chooser.is_some()
            || self.todo_chooser.is_some()
            || self.notes_chooser.is_some()
        {
            return;
        }
        let Some(host) = self
            .host_authority(cx)
            .filter(|host| host.owns(self, window))
        else {
            return;
        };
        // Settle Tag and Count while the same mounted inputs still own the edit.
        if !self.settle_recent_notes_fields(window, cx) {
            return;
        }
        receipt.revision = self.revision;
        if !receipt.current(self, cx)
            || self.recent_notes_pending(cx)
            || !host.owns(self, window)
            || !receipt.popup.is_focused(window)
        {
            return;
        }
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-notes-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let rows = (0..MODES.len()).map(|_| cx.focus_handle()).collect();
        let blur = cx.on_focus_out(&receipt.popup, window, move |view, _, _, cx| {
            view.dismiss_notes_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_notes_chooser(opening, cx);
            }
        });
        self.notes_chooser = Some(NotesChooser {
            receipt,
            host,
            jump,
            rows,
            scroll: ScrollHandle::default(),
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    pub(super) fn notes_mode_menu(
        &self,
        fields: &Fields,
        mode: NoteOpenMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "dashboard-recent-notes-mode";
        let trigger = &fields.mode_focus;
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: fields.inputs.clone(),
            trigger: trigger.clone(),
            popup: fields.mode_popup.clone(),
        };
        let menu = self.notes_chooser.as_ref().filter(|menu| {
            menu.receipt.token == fields.token
                && menu.receipt.revision == self.revision
                && menu.receipt.trigger == *trigger
                && menu.receipt.popup == fields.mode_popup
                && menu.receipt.inputs == fields.inputs
        });
        let opening = menu.map(|m| m.jump.generation);
        let content = menu.map(|m| self.notes_choice_rows(m, mode, cx));
        let button = Button::new(id)
            .small()
            .w(px(190.))
            .h(px(28.))
            .px(px(6.))
            .track_focus(trigger)
            .tab_stop(true)
            .disabled(disabled)
            .accessibility_label("Open mode")
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(3.))
                    .child(
                        Label::new(caption(mode))
                            .id(format!("{id}-caption"))
                            .text_sm()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Icon::new(IconName::ChevronDown).size_3()),
                    ),
            );
        let editor = cx.weak_entity();
        let above = fields.mode_above.clone();
        let pressed = receipt.clone();
        let owner = editor.clone();
        let popover = Popover::new(SharedString::from(format!(
            "{id}-{:?}-{}",
            fields.token,
            fields.mount.generation()
        )))
        .appearance(false)
        .when(above.get(), |popover| {
            popover.anchor(gpui::Anchor::BottomLeft)
        })
        .trigger(button)
        .track_focus(&fields.mode_popup)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_notes_chooser(receipt.clone(), window, cx);
                } else if let Some(opening) = opening {
                    view.dismiss_notes_chooser(opening, cx);
                }
            });
        })
        .children(content);
        let trigger = div()
            .on_children_prepainted(move |bounds, window, app| {
                let Some(trigger) = bounds.first().copied() else {
                    return;
                };
                // Three 32 px rows, padding, border, Kit margin and trigger gap.
                let needed = px(32. * MODES.len() as f32 + 18.) + window.rem_size() * 0.25;
                let next = window.viewport_size().height - trigger.bottom() < needed
                    && trigger.origin.y >= needed;
                if above.replace(next) != next && opening.is_some() {
                    window.defer(app, |window, _| window.refresh());
                }
            })
            .capture_any_mouse_down(move |event, window, app| {
                if !disabled
                    && event.button == MouseButton::Left
                    && owner.upgrade().is_some_and(|owner| {
                        let view = owner.read(app);
                        pressed.current(view, app) && view.current(window, app)
                    })
                {
                    pressed.trigger.focus(window, app);
                }
            })
            .child(popover);
        trigger.into_any_element()
    }

    fn activate_notes_choice(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.notes_chooser_current(stamp, window, cx) {
            return;
        }
        let Some(menu) = &self.notes_chooser else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let mut receipt = menu.receipt.clone();
        let Some(property) = choice(index) else {
            return;
        };
        // The parent refuses edits while PopupMenu owns input. The exact
        // child authority above gates the same checked draft setter.
        if !self.set_recent_notes_property(receipt.token, property, cx) {
            self.dismiss_notes_chooser(stamp.opening, cx);
            return;
        }
        receipt.revision = self.revision;
        if pointer
            || !receipt.current(self, cx)
            || self.recent_notes_pending(cx)
            || !self
                .recent_notes_config(receipt.token)
                .and_then(Result::ok)
                .is_some_and(|config| config.open_mode == MODES[index].0)
        {
            self.dismiss_notes_chooser(stamp.opening, cx);
            return;
        }
        if let Some(menu) = self
            .notes_chooser
            .as_mut()
            .filter(|menu| menu.stamp() == stamp)
        {
            menu.receipt = receipt;
            menu.jump.controller.retire();
            menu.jump.frame = Default::default();
            cx.notify();
        }
    }
    fn move_notes_choice(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notes_chooser_current(stamp, window, cx)
            && let Some(menu) = &self.notes_chooser
            && !menu.rows.is_empty()
        {
            let count = menu.rows.len();
            let focused = menu.focused(window);
            let next = if down {
                focused.map_or(0, |index| (index + 1) % count)
            } else {
                (focused.unwrap_or(0) + count - 1) % count
            };
            menu.focus(next, window, cx);
        }
    }

    fn confirm_notes_choice(&mut self, stamp: Stamp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .notes_chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_notes_choice(stamp, index, false, window, cx);
        }
    }

    #[inline(never)]
    fn notes_choice_rows(
        &self,
        menu: &NotesChooser,
        mode: NoteOpenMode,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let stamp = menu.stamp();
        let mut options = chooser_rows::ChoiceRows::new(&menu.jump, theme);
        let mut list = div()
            .id("dashboard-notes-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for (index, focus) in menu.rows.iter().enumerate() {
            let (value, label, id) = MODES[index];
            list = list.child(options.row(
                index,
                label,
                id.to_owned(),
                value == mode,
                focus,
                cx,
                move |view, window, cx| {
                    view.activate_notes_choice(stamp, index, true, window, cx);
                },
            ));
        }
        let publisher = options.draft.map(|draft| {
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.notes_chooser.as_mut().filter(|menu| {
                        menu.stamp() == stamp
                            && menu.receipt.mount.is_current()
                            && menu.receipt.mount.matches(&view.mount)
                    }) else {
                        return;
                    };
                    let controller = &mut menu.jump.controller;
                    if !window.is_window_active()
                        || !menu.receipt.popup.contains_focused(window, cx)
                    {
                        if controller.retire() {
                            cx.notify();
                        }
                    } else if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                })
        });
        div()
            .id("dashboard-notes-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label("Open mode")
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_notes_choice(stamp, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_notes_choice(stamp, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.confirm_notes_choice(stamp, window, cx);
            }))
            .w(px(200.))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-notes-viewport")
                    .track_focus(&menu.receipt.popup)
                    .key_context("DashboardNotesChooser")
                    .relative()
                    .w_full()
                    .h(px(32. * MODES.len() as f32))
                    .child(list)
                    .children(options.badges)
                    .children(publisher),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_notes_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.notes_chooser.as_ref().map(NotesChooser::stamp) else {
            return false;
        };
        if window.default_prevented() || !self.notes_chooser_current(stamp, window, cx) {
            return false;
        }
        let Some(menu) = self.notes_chooser.as_mut() else {
            return false;
        };
        let core = &mut menu.jump;
        if core.controller.should_process_key_down(receipt) {
            let slot = core.frame.clone();
            let frame = slot.borrow();
            let retired = core.controller.reconcile_frame(frame.as_ref());
            let result = core
                .controller
                .process_key_down(receipt, frame.as_ref(), stamp.opening);
            let selection = result
                .selected_target
                .as_ref()
                .and_then(|id| selected_option(core, frame.as_ref()?, id));
            drop(frame);
            if let Some(index) = selection {
                menu.focus(index, window, cx);
            }
            if retired || result.repaint {
                cx.notify();
            }
            if result.consumed {
                return true;
            }
        }
        if receipt.modifiers != Modifiers::default() {
            return false;
        }
        match receipt.virtual_key {
            0x0d | 0x20 => {
                if !receipt.held {
                    self.confirm_notes_choice(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_notes_chooser(stamp.opening, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{MODES, NoteOpenMode, RecentNotesProperty, caption, choice, selected_option};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, JumpTargetGeometry,
        PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-notes-chooser",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    #[test]
    fn notes_mode_rows_are_typed_settings_in_stock_order() {
        for (index, (mode, label, path)) in [
            (NoteOpenMode::Panel, "Open note panel", "panel"),
            (NoteOpenMode::Dialog, "Open note dialog", "dialog"),
            (NoteOpenMode::Query, "Fill query only", "query"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(caption(mode), label);
            assert_eq!(MODES[index].2, format!("recent-notes/open-mode/{path}"));
            assert!(
                matches!(choice(index), Some(RecentNotesProperty::OpenMode(actual)) if actual == mode)
            );
        }
        assert!(choice(3).is_none());
    }

    fn measured(jump: &ScopedJump, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(184.), px(height)));
        for index in (0..MODES.len()).rev() {
            let bounds = Bounds::new(
                point(px(0.), px((index * 32) as f32)),
                size(px(184.), px(32.)),
            );
            let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.) else {
                continue;
            };
            let metadata = TargetMetadata::new(
                jump.id(MODES[index].2),
                MODES[index].1.to_owned(),
                TargetKind::Selectable,
                index as u64,
            );
            draft.targets.push(JumpTargetGeometry {
                metadata,
                bounds: viewport,
                visible_bounds,
            });
        }
        draft.finish(
            None,
            &[],
            &jump.controller.alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn notes_mode_hints_require_a_measured_row_in_the_same_opening_and_fresh_activation() {
        let mut jump = core();
        let clipped = measured(&jump, 64.);
        assert_eq!(clipped.targets.len(), 2);
        assert!(selected_option(&jump, &clipped, &jump.id(MODES[2].2)).is_none());
        let frame = measured(&jump, 96.);
        assert_eq!(frame.targets.len(), 3);
        assert!(jump.controller.start(&frame));
        for (index, letter) in ["A", "B", "C"].into_iter().enumerate() {
            assert_eq!(
                jump.controller
                    .hint_for(&jump.id(MODES[index].2))
                    .unwrap()
                    .as_str(),
                letter
            );
        }
        let event = PhysicalKeydown {
            hwnd: 1,
            virtual_key: b'C'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = jump
            .controller
            .process_key_down(event, Some(&frame), jump.generation);
        let id = result.selected_target.unwrap();
        assert_eq!(selected_option(&jump, &frame, &id), Some(2));
        assert_eq!(selected_option(&core(), &frame, &id), None);
        let held = jump.controller.process_key_down(
            PhysicalKeydown {
                held: true,
                ..event
            },
            Some(&frame),
            jump.generation,
        );
        assert!(held.consumed && held.selected_target.is_none());
        for virtual_key in [0x0d, 0x20] {
            let fresh = jump.controller.process_key_down(
                PhysicalKeydown {
                    virtual_key,
                    ..event
                },
                Some(&frame),
                jump.generation,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }
}
