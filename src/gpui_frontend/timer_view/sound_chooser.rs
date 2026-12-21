//! A Timer-owned list inside Kit's popover. The checked sound is the form
//! draft. Moving the keyboard cursor, including by Jump, never edits it.
use super::*;
use crate::gpui_frontend::scoped_jump::badge_slot;
use gpui_kit::accesskit::Toggled;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind, TargetMetadata};
use multi_launcher::sound::SOUND_NAMES;

const SURFACE: &str = "timer-sound-chooser";

fn preview_sound_with(observed: usize, selected: usize, current: bool, play: impl FnOnce(&str)) -> Result<(), &'static str> {
    if !current || observed != selected { return Err("Sound selection changed."); }
    let Some(&name) = SOUND_NAMES.get(selected) else { return Err("Sound selection changed."); };
    if name == "None" { return Err("'None' is not a valid sound."); }
    play(name);
    Ok(())
}

fn option_name(index: usize) -> String {
    format!("sound/option/{index}")
}

fn selected_option(
    core: &scoped_jump::ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
) -> Option<usize> {
    if frame.generation != core.generation || !frame.has_target(id) {
        return None;
    }
    (0..SOUND_NAMES.len()).find(|&index| core.id(option_name(index)) == *id)
}

pub(super) struct SoundChooser {
    mount: utility_mount::MountReceipt,
    jump: scoped_jump::ScopedJump,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
}

impl SoundChooser {
    fn new(view: &TimerView, cx: &mut Context<TimerView>) -> Self {
        Self {
            mount: view.mount.clone(),
            jump: scoped_jump::ScopedJump::new(SURFACE, view.jump.core.controller.fresh()),
            rows: SOUND_NAMES.iter().map(|_| cx.focus_handle()).collect(),
            scroll: ScrollHandle::default(),
        }
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<TimerView>) {
        if let Some(row) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            row.focus(window, cx);
            cx.notify();
        }
    }
}

#[derive(Clone, Copy)]
struct SoundChoice {
    opening: u64,
    index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activation {
    Keyboard,
    Pointer,
}

impl SoundChoice {
    fn authorized(self, opening: u64, activation: Activation, focus: Option<usize>) -> bool {
        self.opening == opening
            && self.index < SOUND_NAMES.len()
            && (activation == Activation::Pointer || focus == Some(self.index))
    }

    fn deliver(
        self,
        view: &mut TimerView,
        activation: Activation,
        window: &mut Window,
        cx: &mut Context<TimerView>,
    ) {
        if !view.sound_chooser_current(self.opening, window, cx)
            || !view.jump.chooser.as_ref().is_some_and(|menu| {
                self.authorized(menu.jump.generation, activation, menu.focused(window))
            })
        {
            return;
        }
        if view.sound != self.index {
            view.sound = self.index;
            view.feedback = None;
        }
        // Stock leaves the checked option focused after keyboard confirmation.
        // Closing the controlled popover restores its captured previous focus.
        if activation == Activation::Pointer {
            view.jump.chooser = None;
        }
        cx.notify();
    }
}

impl TimerView {
    fn move_sound_focus(
        &self,
        opening: u64,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sound_chooser_current(opening, window, cx)
            && let Some(menu) = &self.jump.chooser
        {
            menu.focus(next_row(menu.focused(window), down), window, cx);
        }
    }

    fn confirm_sound_focus(&mut self, opening: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .jump
            .chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            SoundChoice { opening, index }.deliver(self, Activation::Keyboard, window, cx);
        }
    }

    fn sound_chooser_current(
        &self,
        opening: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = &self.jump.chooser else {
            return false;
        };
        let contexts = window.context_stack();
        menu.jump.generation == opening
            && menu.mount.is_current()
            && menu.mount.matches(&self.mount)
            && !self.collapsed
            && !self.lost_recovery_pending
            && !self.native_close_requested
            && !self.is_busy()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.focus.contains(&self.jump.sound, window)
            && (self.jump.popup_focus.is_focused(window)
                || self.jump.popup_focus.contains_focused(window, cx))
            && self.host_current(window, cx, true)
            && self.root.upgrade().is_some_and(|owner| {
                let root = owner.read(cx);
                !root.restart_admission.is_fenced()
                    && (self.host_popout || root.action_sheet.is_none())
            })
    }

    pub(super) fn sound_popover(
        &self,
        trigger: Button,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let popup_mount = self.mount.clone();
        let opening = self.jump.chooser.as_ref().map(|menu| menu.jump.generation);
        let editor = cx.weak_entity();
        let content = self
            .jump
            .chooser
            .as_ref()
            .map(|menu| self.sound_rows(menu, cx));
        let chooser = Popover::new(SharedString::from(format!(
            "timer-sound-popup-{}",
            self.jump.core.generation
        )))
        .appearance(false)
        .trigger(trigger)
        .track_focus(&self.jump.popup_focus)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if !popup_mount.is_current()
                    || !popup_mount.matches(&view.mount)
                    || view.jump.chooser.as_ref().map(|menu| menu.jump.generation) != opening
                {
                    return;
                }
                if *open
                    && !disabled
                    && !view.is_busy()
                    && !view.collapsed
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && view.host_current(window, cx, true)
                {
                    view.jump.core.controller.retire();
                    view.jump.chooser = Some(SoundChooser::new(view, cx));
                } else {
                    view.jump.chooser = None;
                }
                cx.notify();
            });
        })
        .children(content)
        .into_any_element();
        let mount = self.mount.clone();
        let selected = self.sound;
        div().flex().items_center().gap_2().child(chooser)
            .child(Button::new("timer-play-sound").label("Play").disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount) || view.collapsed || view.is_busy()
                        || view.lost_recovery_pending || view.native_close_requested
                        || window.has_active_dialog(cx) || window.has_active_prompt() || !view.current(window, cx) { return; }
                    match preview_sound_with(selected, view.sound, true, multi_launcher::sound::play_sound) {
                        Ok(()) => {},
                        Err("'None' is not a valid sound.") => view.feedback = Some("'None' is not a valid sound.".into()),
                        Err(_) => return,
                    }
                    cx.notify();
                })))
            .into_any_element()
    }

    #[inline(never)]
    fn sound_rows(&self, menu: &SoundChooser, cx: &mut Context<Self>) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let opening = menu.jump.generation;
        let draft = menu.jump.begin();
        let mut list = div()
            .id("timer-sound-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        let mut badges = Vec::new();
        for (index, &label) in SOUND_NAMES.iter().enumerate() {
            let choice = SoundChoice { opening, index };
            let checked = self.sound == index;
            let row = div()
                .id(("timer-sound-option", index))
                .role(Role::MenuItem)
                .aria_label(label)
                .aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .track_focus(&menu.rows[index])
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(32.))
                .px(px(6.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(checked, |row| {
                    row.bg(appearance::to_hsla(palette.selection_fill))
                })
                .hover(|row| row.bg(appearance::to_hsla(palette.control_hover_fill)))
                .focus(|row| row.border_color(appearance::to_hsla(palette.focus)))
                .child(Label::new(label).text_sm())
                .when(checked, |row| row.child("✓"))
                .on_mouse_down(MouseButton::Left, |_, _, app| app.stop_propagation())
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    choice.deliver(view, Activation::Pointer, window, cx);
                }));
            let Some(draft) = draft.clone() else {
                list = list.child(row);
                continue;
            };
            let id = menu.jump.id(option_name(index));
            if let Some(badge) = jump_hint_badge(
                menu.jump.controller.hint_for(&id),
                &id,
                opening,
                menu.jump.frame.clone(),
                palette,
                theme.metrics,
            ) {
                // Kit labels default to their call-site ID. These badges share
                // a viewport, so each needs its own accessibility identity.
                badges.push(
                    div()
                        .id(("timer-sound-hint", index))
                        .absolute()
                        .inset_0()
                        .child(badge),
                );
            }
            let meta = TargetMetadata::new(
                id,
                format!("Sound: {label}"),
                TargetKind::Selectable,
                index as u64,
            );
            let height = px(jump_mode::jump_badge_height(theme.metrics));
            let inset = px(jump_mode::jump_badge_width(4, theme.metrics) + 2.);
            list = list.child(JumpGeometryElement::observe(
                row,
                meta,
                move |target, window, _| {
                    let Some(mut target) = target else { return };
                    let viewport = window.content_mask().bounds;
                    let Some(slot) = badge_slot(
                        target.visible_bounds,
                        viewport,
                        height,
                        inset,
                        window.scale_factor(),
                    ) else {
                        return;
                    };
                    target.bounds = viewport;
                    target.visible_bounds = slot;
                    draft.borrow_mut().targets.push(target);
                },
            ));
        }
        let publisher = draft.map(|draft| {
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.jump.chooser.as_mut().filter(|menu| {
                        menu.jump.generation == opening
                            && menu.mount.is_current()
                            && menu.mount.matches(&view.mount)
                    }) else {
                        return;
                    };
                    let controller = &mut menu.jump.controller;
                    if !window.is_window_active()
                        || !view.jump.popup_focus.contains_focused(window, cx)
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
            .id("timer-sound-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label("Sound")
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                cx.stop_propagation();
                view.move_sound_focus(opening, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                cx.stop_propagation();
                view.move_sound_focus(opening, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                cx.stop_propagation();
                view.confirm_sound_focus(opening, window, cx);
            }))
            .w(px(160.))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("timer-sound-viewport")
                    .track_focus(&self.jump.popup_focus)
                    .key_context("TimerSoundChooser")
                    .relative()
                    .w_full()
                    .h(px(200.))
                    .child(list)
                    .children(badges)
                    .children(publisher),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_sound_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(opening) = self.jump.chooser.as_ref().map(|menu| menu.jump.generation) else {
            return false;
        };
        if !self.sound_chooser_current(opening, window, cx) {
            return false;
        }
        let Some(menu) = self.jump.chooser.as_mut() else {
            return false;
        };
        let core = &mut menu.jump;
        if core.controller.should_process_key_down(receipt) {
            let slot = core.frame.clone();
            let frame = slot.borrow();
            let retired = core.controller.reconcile_frame(frame.as_ref());
            let result = core
                .controller
                .process_key_down(receipt, frame.as_ref(), opening);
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
                    self.confirm_sound_focus(opening, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.jump.chooser = None;
                    cx.notify();
                }
            }
            _ => return false,
        }
        true
    }
}

fn next_row(focused: Option<usize>, down: bool) -> usize {
    let count = SOUND_NAMES.len();
    if down {
        focused.map_or(0, |index| (index + 1) % count)
    } else {
        (focused.unwrap_or(0) + count - 1) % count
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn preview_plays_only_the_current_selected_sound_per_activation() {
        use super::{SOUND_NAMES, preview_sound_with};
        let none = SOUND_NAMES.iter().position(|name| *name == "None").unwrap();
        let sound = SOUND_NAMES.iter().position(|name| *name != "None").unwrap();
        assert!(preview_sound_with(none, none, true, |_| panic!("None must not play")).is_err());
        assert!(preview_sound_with(sound, none, true, |_| panic!("changed draft")).is_err());
        assert!(preview_sound_with(sound, sound, false, |_| panic!("retired mount")).is_err());
        let mut calls = Vec::new();
        for _ in 0..2 {
            preview_sound_with(sound, sound, true, |name| calls.push(name.to_owned())).unwrap();
        }
        assert_eq!(calls, [SOUND_NAMES[sound].to_owned(), SOUND_NAMES[sound].to_owned()]);
    }
    use super::{
        Activation, SOUND_NAMES, SURFACE, SoundChoice, badge_slot, next_row, option_name,
        selected_option,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, Modifiers, PhysicalKeydown,
        bounds_are_contained_by, jump_mode, scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    #[test]
    fn sound_choice_only_accepts_a_live_option_and_exact_keyboard_focus() {
        let choice = SoundChoice {
            opening: 42,
            index: 1,
        };
        assert!(choice.authorized(42, Activation::Keyboard, Some(1)));
        assert!(!choice.authorized(42, Activation::Keyboard, Some(2)));
        assert!(!choice.authorized(42, Activation::Keyboard, None));
        assert!(choice.authorized(42, Activation::Pointer, Some(2)));
        for activation in [Activation::Keyboard, Activation::Pointer] {
            assert!(!choice.authorized(41, activation, Some(1)));
            let stale = SoundChoice {
                index: SOUND_NAMES.len(),
                ..choice
            };
            assert!(!stale.authorized(42, activation, Some(stale.index)));
        }
    }

    #[test]
    fn sound_arrows_keep_the_unselected_first_step_and_wrap() {
        let last = SOUND_NAMES.len() - 1;
        assert_eq!(next_row(None, true), 0);
        assert_eq!(next_row(None, false), last);
        assert_eq!(next_row(Some(0), false), last);
        assert_eq!(next_row(Some(last), true), 0);
        assert_eq!(next_row(Some(2), false), 1);
        assert_eq!(next_row(Some(2), true), 3);
    }

    #[test]
    fn sound_edge_badges_stay_inside_their_slots_after_device_pixel_snapping() {
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let height = px(jump_mode::jump_badge_height(metrics));
        let inset = px(jump_mode::jump_badge_width(4, metrics) + 2.);
        let core = ScopedJump::new(
            SURFACE,
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        for scale in [1.0_f32, 1.25, 1.5] {
            let viewport = Bounds::new(
                point(px(0.), px(0.)),
                size(px((150. * scale).floor() / scale), px(200.)),
            );
            for top in [-24., 192.] {
                let row = Bounds::new(point(px(0.), px(top)), size(viewport.size.width, px(32.)));
                let slot = badge_slot(row, viewport, height, inset, scale).unwrap();
                let target = JumpTargetGeometry {
                    metadata: TargetMetadata::new(
                        core.id(option_name(8)),
                        "Alarm08.wav",
                        TargetKind::Selectable,
                        8,
                    ),
                    bounds: viewport,
                    visible_bounds: slot,
                };
                let mut draft = JumpGeometryDraft::new(core.generation);
                draft.targets.push(target.clone());
                let mut controller = core.controller.fresh();
                let frame = draft.finish(None, &[], &controller.alphabet(), metrics);
                assert!(controller.start(&frame));
                let hint = controller.hint_for(target.metadata.id()).unwrap();
                let placement = jump_mode::jump_badge_placement(&target, hint, metrics).unwrap();
                // GPUI rounds positive absolute lengths to the nearest device
                // pixel, resolving exact half pixels toward zero.
                let snap = |v: f32| px((v * scale - 0.5).ceil() / scale);
                let painted = Bounds::new(
                    point(snap(placement.left), snap(placement.top)),
                    size(snap(placement.width), snap(placement.height)),
                );
                assert!(
                    bounds_are_contained_by(&painted, &slot),
                    "{scale}x {top}: {painted:?} outside {slot:?}"
                );
                assert!(bounds_are_contained_by(&painted, &viewport));
            }
        }
    }

    #[test]
    fn scrolled_sound_hints_include_both_visible_edges_and_reject_previous_openings() {
        let mut jump = ScopedJump::new(
            SURFACE,
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(150.), px(200.)));
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let height = px(jump_mode::jump_badge_height(metrics));
        let mut draft = JumpGeometryDraft::new(jump.generation);
        // The first and last intersecting rows each expose only four pixels.
        for (index, label) in SOUND_NAMES.iter().enumerate().rev() {
            let row = Bounds::new(
                point(px(10.), px(20. + (index as f32 - 4.) * 32. - 28.)),
                size(px(150.), px(32.)),
            );
            if let Some(slot) = badge_slot(row, viewport, height, px(36.), 1.) {
                assert!(bounds_are_contained_by(&slot, &viewport));
                assert!(slot.size.height >= height);
                draft.targets.push(JumpTargetGeometry {
                    metadata: TargetMetadata::new(
                        jump.id(option_name(index)),
                        *label,
                        TargetKind::Selectable,
                        index as u64,
                    ),
                    bounds: viewport,
                    visible_bounds: slot,
                });
            }
        }
        let frame = draft.finish(None, &[], &jump.controller.alphabet(), metrics);
        assert_eq!(frame.targets.len(), 8);
        assert!(jump.controller.start(&frame));
        for (letter, index) in (b'A'..).zip(4..=11) {
            let id = jump.id(option_name(index));
            assert_eq!(
                jump.controller.hint_for(&id).unwrap().as_str().as_bytes(),
                &[letter]
            );
            assert_eq!(selected_option(&jump, &frame, &id), Some(index));
        }
        assert!(selected_option(&jump, &frame, &jump.id(option_name(3))).is_none());
        let reopened = ScopedJump::new(SURFACE, jump.controller.fresh());
        assert!(selected_option(&reopened, &frame, &jump.id(option_name(4))).is_none());
        let key = PhysicalKeydown {
            hwnd: 7,
            virtual_key: b'B'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = jump
            .controller
            .process_key_down(key, Some(&frame), jump.generation);
        assert_eq!(
            selected_option(&jump, &frame, &result.selected_target.unwrap()),
            Some(5)
        );
        assert!(
            jump.controller
                .process_key_down(
                    PhysicalKeydown { held: true, ..key },
                    Some(&frame),
                    jump.generation
                )
                .consumed
        );
        assert!(jump.controller.start(&frame));
        let escape = PhysicalKeydown {
            virtual_key: 0x1b,
            ..key
        };
        assert!(
            jump.controller
                .process_key_down(escape, Some(&frame), jump.generation)
                .consumed
        );
        assert!(!jump.controller.is_active());
        assert!(
            !jump
                .controller
                .process_key_down(escape, Some(&frame), jump.generation)
                .consumed
        );
    }
}
