//! Offset units and schedule cadence have independent, focus-only popup hints.
use super::super::{
    dashboard_editor::{ChoiceRows, DashboardJumpStatus},
    scoped_jump::ScopedJump,
};
use super::*;
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::TargetId;
use std::rc::Rc;

use super::offset_zones::{Mode, UNITS};
use multi_launcher::date_arithmetic::{DateOffsetUnit, ScheduleCadence};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Value {
    Unit(DateOffsetUnit),
    Cadence(ScheduleCadence),
}

impl Value {
    fn rows(self) -> Vec<(Self, &'static str)> {
        match self {
            Self::Unit(_) => UNITS
                .map(|(unit, label)| (Self::Unit(unit), label))
                .to_vec(),
            Self::Cadence(_) => vec![
                (Self::Cadence(ScheduleCadence::Daily), "Daily"),
                (Self::Cadence(ScheduleCadence::Weekly), "Weekly"),
            ],
        }
    }
    fn anchor(self) -> (&'static str, &'static str) {
        match self {
            Self::Unit(_) => ("studio-offset-unit", "Offset unit"),
            Self::Cadence(_) => ("studio-schedule-cadence", "Schedule cadence"),
        }
    }
    fn matches(self, draft: &offset_zones::Draft) -> bool {
        match self {
            Self::Unit(unit) => draft.mode == Mode::Offset && draft.unit == unit,
            Self::Cadence(value) => draft.mode == Mode::Schedule && draft.schedule.cadence == value,
        }
    }
}

#[derive(Clone)]
struct Stamp {
    mount: MountIdentity,
    draft: offset_zones::Draft,
    selected: Value,
}
impl Stamp {
    fn current(&self, view: &BetweenPresenter) -> bool {
        view.mount() == Some(self.mount)
            && !view.rehosting
            && view.session.lock().is_ok_and(|s| s.extra == self.draft)
    }
}

pub(super) struct Chooser {
    stamp: Stamp,
    popup: FocusHandle,
    rows: Vec<FocusHandle>,
    trigger: FocusHandle,
    values: Vec<(Value, &'static str)>,
    jump: ScopedJump,
    status: DashboardJumpStatus,
    _blur: Subscription,
    _activation: Subscription,
}

impl Chooser {
    pub(super) fn opening(&self) -> u64 {
        self.jump.generation
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<BetweenPresenter>) {
        if let Some(row) = self.rows.get(index) {
            row.focus(window, cx);
            cx.notify();
        }
    }
}

fn selected_target(core: &ScopedJump, frame: &JumpGeometryFrame, id: &TargetId) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = usize::try_from(frame.target_geometry(id)?.metadata.visual_order()).ok()?;
    (core.id(format!("option/{index}")) == *id).then_some(index)
}

impl BetweenPresenter {
    pub(super) fn retire_stale_unit_chooser(&mut self) {
        if self
            .unit_chooser
            .as_ref()
            .is_some_and(|c| !c.stamp.current(self))
        {
            self.unit_chooser = None;
        }
    }

    fn unit_chooser_current(&self, opening: u64, window: &Window, cx: &App) -> bool {
        let contexts = window.context_stack();
        self.unit_chooser
            .as_ref()
            .is_some_and(|chooser| chooser.opening() == opening && chooser.stamp.current(self))
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.unit_popup_focus.contains_focused(window, cx)
            && context_stack_has_primary(&contexts, "PopupMenu")
            && context_stack_has_primary(&contexts, "DateStudioUnitChooser")
            && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
            })
    }

    fn unit_owner_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            !root.restart_admission.is_fenced()
                && root
                    .date_time_studio
                    .view
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                && if self.popout {
                    root.date_time_studio.popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == self.host && popup.native == self.native
                    })
                } else {
                    root.root_window.is_some_and(|w| w.window_id() == self.host)
                        && !root.root_menu_or_dialog_open(&window.context_stack())
                        && root.floating_workspace.is_mounted(KEY, mount)
                        && root.floating_workspace.focused_window() == Some(KEY)
                        && root.floating_workspace.active_capture().is_none()
                        && root.floating_workspace_host_is_current()
                }
        })
    }

    fn open_unit_chooser(
        &mut self,
        mount: Option<MountIdentity>,
        selected: Value,
        trigger: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mount) = mount else {
            return;
        };
        if !self.unit_owner_current(window, cx)
            || self.mount() != Some(mount)
            || self.rehosting
            || self.unit_chooser.is_some()
            || self.host != window.window_handle().window_id()
            || !(trigger.is_focused(window) || self.unit_popup_focus.is_focused(window))
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || self.composing(cx)
        {
            return;
        }
        let Some(draft) = self
            .session
            .lock()
            .ok()
            .map(|s| s.extra.clone())
            .filter(|d| selected.matches(d))
        else {
            return;
        };
        let values = selected.rows();
        let jump = ScopedJump::new(
            "date-studio-unit-chooser",
            self.jump.core.controller.fresh(),
        );
        let opening = jump.generation;
        let popup = self.unit_popup_focus.clone();
        let blur = cx.on_focus_out(&popup, window, move |view, _, _, cx| {
            view.dismiss_unit_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_unit_chooser(opening, cx);
            }
        });
        self.unit_chooser = Some(Chooser {
            stamp: Stamp {
                mount,
                draft,
                selected,
            },
            popup,
            trigger,
            rows: (0..values.len()).map(|_| cx.focus_handle()).collect(),
            values,
            jump,
            status: Default::default(),
            _blur: blur,
            _activation: activation,
        });
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if !window.has_active_dialog(cx)
                    && view.unit_chooser_current(opening, window, cx)
                    && let Some(chooser) = &view.unit_chooser
                    && let Some(index) = chooser
                        .values
                        .iter()
                        .position(|(kind, _)| *kind == chooser.stamp.selected)
                {
                    chooser.focus(index, window, cx);
                }
            });
        });
        cx.notify();
    }

    fn dismiss_unit_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .unit_chooser
            .as_ref()
            .is_some_and(|chooser| chooser.opening() == opening)
        {
            self.unit_chooser = None;
            cx.notify();
        }
    }

    fn choose_value(
        &mut self,
        opening: u64,
        kind: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.unit_owner_current(window, cx)
            || window.has_active_dialog(cx)
            || !self.unit_chooser_current(opening, window, cx)
        {
            return;
        }
        let Some(chooser) = self
            .unit_chooser
            .as_ref()
            .filter(|c| c.values.iter().any(|(v, _)| *v == kind))
        else {
            return;
        };
        let stamp = chooser.stamp.clone();
        let trigger = chooser.trigger.clone();
        self.dismiss_unit_chooser(opening, cx);
        trigger.focus(window, cx);
        // Attached Studio ownership excludes PopupMenu. Recheck after returning to the trigger.
        let weak = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if !trigger.is_focused(window)
                    || view.unit_chooser.is_some()
                    || !stamp.current(view)
                {
                    return;
                }
                view.extra_change(stamp.draft.mode, window, cx, |draft| {
                    if *draft == stamp.draft {
                        match kind {
                            Value::Unit(unit) => draft.unit = unit,
                            Value::Cadence(value) => draft.schedule.set_cadence(value),
                        }
                    }
                });
            });
        });
    }

    pub(super) fn unit_selector(&self, selected: Value, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount();
        let (id, title) = selected.anchor();
        let label = selected
            .rows()
            .into_iter()
            .find(|(v, _)| *v == selected)
            .map_or(title, |(_, label)| label);
        let focus = self.jump.focus(id, cx);
        let enabled = mount.is_some() && !self.rehosting;
        let opening = self.unit_chooser.as_ref().map(Chooser::opening);
        let content = self
            .unit_chooser
            .as_ref()
            .map(|chooser| options(chooser, cx));
        let trigger = Button::new(id)
            .small()
            .label(label)
            .accessibility_label(format!("{title}: {label}"))
            .track_focus(&focus)
            .disabled(!enabled);
        let opening_focus = focus.clone();
        let weak = cx.weak_entity();
        let pointer = weak.clone();
        let popover = Popover::new("date-studio-unit-popover")
            .appearance(false)
            .trigger(trigger)
            .track_focus(&self.unit_popup_focus)
            .open(opening.is_some() && enabled)
            .on_open_change(move |open, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if *open && opening.is_none() {
                        view.open_unit_chooser(mount, selected, opening_focus.clone(), window, cx);
                    } else if let Some(opening) = opening {
                        view.dismiss_unit_chooser(opening, cx);
                    }
                });
            })
            .children(content);
        let pointer_focus = focus.clone();
        let trigger = div()
            .capture_any_mouse_down(move |event, window, app| {
                if event.button == MouseButton::Left
                    && pointer.upgrade().is_some_and(|view| {
                        let view = view.read(app);
                        enabled && view.mount() == mount && !view.rehosting
                    })
                {
                    pointer_focus.focus(window, app);
                }
            })
            .child(popover);
        self.jump.wrap(
            id,
            multi_launcher::launcher::jump_mode::TargetKind::ComboBox,
            focus,
            div().pr(self.jump.gutter(cx)).child(trigger),
            cx,
        )
    }

    pub(in crate::gpui_frontend) fn handle_date_studio_unit_key(
        &mut self,
        key: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(opening) = self.unit_chooser.as_ref().map(Chooser::opening) else {
            return false;
        };
        if !self.unit_owner_current(window, cx)
            || !scoped_jump::host_matches(
                self.native,
                self.host == window.window_handle().window_id(),
                true,
                window.is_window_active(),
                key,
            )
            || window.has_active_dialog(cx)
            || !self.unit_chooser_current(opening, window, cx)
            || window.default_prevented()
        {
            return false;
        }
        let Some(chooser) = self.unit_chooser.as_mut() else {
            return false;
        };
        let result = chooser
            .status
            .child_key(&mut chooser.jump, key, selected_target);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut chooser.jump.controller, &mut root.search_jump_mode)
        });
        if let Some(index) = result.selection {
            chooser.focus(index, window, cx);
        }
        if result.repaint {
            cx.notify();
        }
        if result.consumed {
            return true;
        }
        if key.modifiers != Modifiers::default() {
            return false;
        }
        match key.virtual_key {
            0x26 | 0x28 => {
                let index = chooser.focused(window).unwrap_or_else(|| {
                    chooser
                        .values
                        .iter()
                        .position(|(kind, _)| *kind == chooser.stamp.selected)
                        .unwrap_or(0)
                });
                let next = if key.virtual_key == 0x28 {
                    (index + 1) % chooser.rows.len()
                } else {
                    (index + chooser.rows.len() - 1) % chooser.rows.len()
                };
                chooser.focus(next, window, cx);
            }
            0x0d | 0x20 if !key.held => {
                if let Some(kind) = chooser
                    .focused(window)
                    .and_then(|index| chooser.values.get(index))
                    .copied()
                    .map(|(kind, _)| kind)
                {
                    self.choose_value(opening, kind, window, cx);
                }
            }
            0x1b if !key.held => {
                let trigger = chooser.trigger.clone();
                self.dismiss_unit_chooser(opening, cx);
                trigger.focus(window, cx);
            }
            0x0d | 0x20 | 0x1b => {}
            _ => return false,
        }
        true
    }
}

#[inline(never)]
fn options(chooser: &Chooser, cx: &mut Context<BetweenPresenter>) -> AnyElement {
    let opening = chooser.opening();
    let theme = appearance::current(cx);
    let palette = theme.palette;
    let mut choices = ChoiceRows::new(&chooser.jump, theme);
    let mut list = div()
        .id("date-studio-unit-options")
        .flex()
        .flex_col()
        .w_full();
    for (index, (kind, label)) in chooser.values.iter().copied().enumerate() {
        list = list.child(choices.row_with_kind(
            index,
            label,
            format!("option/{index}"),
            kind == chooser.stamp.selected,
            &chooser.rows[index],
            multi_launcher::launcher::jump_mode::TargetKind::Selectable,
            cx,
            move |view, window, cx| view.choose_value(opening, kind, window, cx),
        ));
    }
    let status = chooser.status.child_overlay(
        &chooser.jump,
        cx,
        move |view: &BetweenPresenter, window, cx| {
            if !view.unit_chooser_current(opening, window, cx) {
                return None;
            }
            let chooser = view.unit_chooser.as_ref()?;
            Some((&chooser.status, &chooser.jump))
        },
    );
    let publisher = choices.draft.map(|draft| {
        let frame_slot = chooser.jump.frame.clone();
        chooser.jump.publish(
            draft,
            cx,
            move |view: &mut BetweenPresenter, frame, window, cx, changed| {
                let owned = view.unit_chooser_current(opening, window, cx);
                let Some(chooser) = view.unit_chooser.as_mut().filter(|chooser| {
                    chooser.opening() == opening && Rc::ptr_eq(&frame_slot, &chooser.jump.frame)
                }) else {
                    return;
                };
                if chooser
                    .status
                    .child_frame(&mut chooser.jump, frame, changed, owned)
                {
                    cx.notify();
                }
            },
        )
    });
    div()
        .id("date-studio-unit-popup")
        .key_context("PopupMenu")
        .role(Role::Menu)
        .aria_label(chooser.stamp.selected.anchor().1)
        .w(px(180.))
        .p(px(4.))
        .rounded(px(5.))
        .bg(appearance::to_hsla(palette.panel_surface))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .child(
            div()
                .id("date-studio-unit-viewport")
                .track_focus(&chooser.popup)
                .key_context("DateStudioUnitChooser")
                .overflow_hidden()
                .relative()
                .child(list)
                .children(choices.badges),
        )
        .children(publisher)
        .children(status)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn date_studio_popup_resolves_only_current_ordered_choices() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
        let opening = || {
            ScopedJump::new(
                "date-studio-unit-chooser",
                JumpModeController::new(true, Default::default(), Default::default()),
            )
        };
        for (selected, count) in [
            (Value::Unit(DateOffsetUnit::Day), 10),
            (Value::Cadence(ScheduleCadence::Weekly), 2),
        ] {
            let rows = selected.rows();
            assert_eq!(rows.len(), count);
            let mut core = opening();
            let mut draft = JumpGeometryDraft::new(core.generation);
            for (i, (_, label)) in rows.iter().enumerate() {
                let bounds =
                    Bounds::new(point(px(0.), px(30. * i as f32)), size(px(180.), px(30.)));
                let meta = TargetMetadata::new(
                    core.id(format!("option/{i}")),
                    *label,
                    TargetKind::Selectable,
                    i as u64,
                );
                draft
                    .targets
                    .push(clipped_jump_geometry(meta, bounds, bounds).unwrap());
            }
            let frame = draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            );
            assert!(core.controller.start(&frame));
            let new = opening();
            for index in 0..count {
                let id = core.id(format!("option/{index}"));
                assert!(core.controller.hint_for(&id).is_some());
                assert_eq!(selected_target(&core, &frame, &id), Some(index));
                assert_eq!(selected_target(&new, &frame, &id), None);
            }
        }
    }
}
