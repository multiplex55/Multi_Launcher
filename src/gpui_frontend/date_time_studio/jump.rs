//! Measured, focus-only hints for the active Date & Time Studio form.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::collections::HashMap;

pub(super) struct Jump {
    pub(super) core: scoped_jump::ScopedJump,
    painted: Option<BetweenSession>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    buttons: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<HashMap<TargetId, FocusHandle>>,
    _blur: Subscription,
    _activation: Subscription,
}

fn valid(painted: Option<&BetweenSession>, session: &BetweenSession, active: bool) -> bool {
    active && painted == Some(session)
}

// Two expanded calendars plus both sets of fields and the common toolbar
// are the largest Studio form. Reserve space before hint allocation so the
// measured controls never move when a session starts.
const MAX_TARGETS: usize = 96;

fn hint_symbols(alphabet: usize) -> usize {
    ((MAX_TARGETS - 1).ilog(alphabet.max(2)) + 1) as usize
}

impl Jump {
    pub(super) fn gutter(&self, cx: &App) -> Pixels {
        if !self.core.controller.enabled() {
            return px(0.);
        }
        let symbols = hint_symbols(self.core.controller.alphabet().symbols().len());
        px((jump_mode::jump_badge_width(symbols, appearance::current(cx).metrics) + 4.).ceil())
    }

    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<BetweenPresenter>,
    ) -> Self {
        let core = scoped_jump::ScopedJump::new("date-time-studio", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if view.jump.core.generation == generation && view.jump.core.controller.retire() {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && view.jump.core.generation == generation
                && view.jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        Self {
            core,
            painted: None,
            draft: None,
            buttons: Default::default(),
            targets: Default::default(),
            _blur: blur,
            _activation: activation,
        }
    }

    pub(super) fn begin(&mut self, session: Option<BetweenSession>) {
        if self.painted != session {
            self.core.controller.retire();
            self.core.frame = Default::default();
            self.painted = session;
        }
        self.targets.borrow_mut().clear();
        self.draft = self.painted.as_ref().and_then(|_| self.core.begin());
    }

    pub(super) fn focus(&self, name: &str, cx: &App) -> FocusHandle {
        self.buttons
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }
    pub(super) fn wrap(
        &self,
        name: &str,
        kind: TargetKind,
        focus: FocusHandle,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.insert(self.core.id(name), focus);
        self.core.wrap(
            element,
            name.into(),
            name,
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }
    pub(super) fn button(&self, name: &str, button: Button, cx: &App) -> AnyElement {
        let order = self.targets.borrow().len() as u64;
        let button = self
            .core
            .reserve_button_hint(button, MAX_TARGETS, order, cx);
        self.calendar_or_button(name, button, cx)
    }

    // Calendar cells have a fixed seven-column layout and do not use the toolbar padding.
    pub(super) fn calendar_or_button(&self, name: &str, button: Button, cx: &App) -> AnyElement {
        let focus = self.focus(name, cx);
        self.wrap(
            name,
            TargetKind::Button,
            focus.clone(),
            button.track_focus(&focus),
            cx,
        )
    }
    pub(super) fn publish(&self, cx: &mut Context<BetweenPresenter>) -> Option<AnyElement> {
        let slot = self.core.frame.clone();
        self.buttons.borrow_mut().retain(|name, _| {
            self.targets
                .borrow()
                .contains_key(&self.core.id(name.as_str()))
        });
        Some(self.core.publish(
            self.draft.clone()?,
            cx,
            move |view, frame, window, cx, changed| {
                if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                    || view.host != window.window_handle().window_id()
                {
                    return;
                }
                let active =
                    window.is_window_active() && view.owns_focus(window, cx) && !view.rehosting;
                let controller = &mut view.jump.core.controller;
                if !active {
                    if controller.retire() {
                        cx.notify();
                    }
                } else if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            },
        ))
    }
}

impl BetweenPresenter {
    pub(in crate::gpui_frontend) fn handle_date_studio_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || self.composing(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || checked_native_window(window).ok().flatten() != self.native
            || !scoped_jump::host_matches(
                self.native,
                self.host == window.window_handle().window_id(),
                true,
                window.is_window_active(),
                receipt,
            )
            || !self.session.lock().is_ok_and(|session| {
                valid(
                    self.jump.painted.as_ref(),
                    &session,
                    self.mount.is_current() && !self.rehosting,
                )
            })
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode);
        });
        let focus = result
            .selected_target
            .as_ref()
            .filter(|id| {
                frame.as_ref().is_some_and(|frame| {
                    frame.generation == core.generation && frame.has_target(id)
                })
            })
            .and_then(|id| self.jump.targets.borrow().get(id).cloned());
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
        }
        result.consumed
    }

    pub(super) fn close_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !close_chord(&event.keystroke.key, event.keystroke.modifiers)
            || !self.current(window, cx)
            || !self.owns_focus(window, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.composing(cx)
            || self.jump.core.controller.is_active()
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        let receipt = self.mount.clone();
        let root = self.root.clone();
        let focus = window.focused(cx);
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if receipt.is_current()
                    && !root.restart_admission.is_fenced()
                    && window.focused(cx) == focus
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    && root
                        .date_time_studio
                        .view
                        .as_ref()
                        .is_some_and(|view| view.read(cx).owns_focus(window, cx))
                {
                    root.close_date_studio(&receipt, window, cx);
                }
            });
        });
    }
}

fn close_chord(key: &str, modifiers: Modifiers) -> bool {
    key.eq_ignore_ascii_case("w")
        && modifiers
            == Modifiers {
                control: true,
                ..Default::default()
            }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn date_studio_jump_gutter_covers_full_calendars_and_short_alphabets() {
        for alphabet in [2usize, 4, 8, 9, 10, 26] {
            let symbols = hint_symbols(alphabet) as u32;
            assert!(alphabet.pow(symbols) >= MAX_TARGETS);
            assert!(alphabet.pow(symbols - 1) < MAX_TARGETS);
        }
    }

    #[::core::prelude::v1::test]
    fn date_studio_jump_clipped_calendar_days_and_stale_hosts_cannot_take_focus() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mounted = || {
            scoped_jump::ScopedJump::new(
                "date-time-studio",
                JumpModeController::new(true, Default::default(), Default::default()),
            )
        };
        let mut core = mounted();
        let day = core.id("between-start-calendar-2027-03-10");
        let measured = |visible, core: &scoped_jump::ScopedJump| {
            let mut draft = JumpGeometryDraft::new(core.generation);
            let bounds = |h| Bounds::new(point(px(0.), px(0.)), size(px(36.), px(h)));
            let meta = TargetMetadata::new(day.clone(), "March 10", TargetKind::Button, 0);
            draft
                .targets
                .push(clipped_jump_geometry(meta, bounds(30.), bounds(visible)).unwrap());
            draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            )
        };
        let full = measured(30., &core);
        assert!(full.has_target(&day));
        assert!(!full.has_target(&mounted().id("between-start-calendar-2027-03-10")));
        assert!(core.controller.start(&full));
        let clipped = measured(1., &core);
        assert!(!clipped.has_target(&day));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(!core.controller.is_active());
        assert!(core.controller.start(&full));
        let hint = core.controller.hint_for(&day).unwrap().as_str().as_bytes()[0];
        let key = PhysicalKeydown {
            hwnd: 1,
            virtual_key: u16::from(hint.to_ascii_uppercase()),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = core
            .controller
            .process_key_down(key, Some(&full), core.generation);
        assert_eq!(result.selected_target, Some(day));
        let mut root = core.controller.fresh();
        scoped_jump::transfer_held(&mut core.controller, &mut root);
        assert!(!core.controller.owns_key(key.virtual_key));
        let repeat = PhysicalKeydown { held: true, ..key };
        assert!(scoped_jump::consume_owned_held(&mut root, repeat));
        assert!(!scoped_jump::consume_owned_held(&mut root, key));
        assert!(!scoped_jump::consume_owned_held(&mut root, repeat));
    }
    #[::core::prelude::v1::test]
    fn date_studio_jump_requires_current_mode_calendars_draft_and_host() {
        let original = BetweenSession::from_reference(
            NaiveDate::from_ymd_opt(2027, 3, 10)
                .unwrap()
                .and_hms_opt(10, 30, 0)
                .unwrap(),
        );
        assert!(valid(Some(&original), &original, true));
        assert!(!valid(Some(&original), &original, false));
        let mut changed = original.clone();
        changed.calendars[0].expanded = true;
        assert!(!valid(Some(&original), &changed, true));
        changed = original.clone();
        changed.draft.start_date.clear();
        assert!(!valid(Some(&original), &changed, true));
        for mode in [
            offset_zones::Mode::Offset,
            offset_zones::Mode::Zones,
            offset_zones::Mode::Schedule,
        ] {
            changed = original.clone();
            changed.extra.mode = mode;
            assert!(!valid(Some(&original), &changed, true));
            let painted = changed.clone();
            changed.extra.schedule.invalidate();
            assert!(!valid(Some(&painted), &changed, true));
        }
    }
    #[::core::prelude::v1::test]
    fn date_studio_close_key_requires_only_control_w() {
        let control = Modifiers {
            control: true,
            ..Default::default()
        };
        assert!(close_chord("w", control));
        assert!(!close_chord("w", Modifiers::default()));
        assert!(!close_chord(
            "w",
            Modifiers {
                shift: true,
                ..control
            }
        ));
        assert!(!close_chord("x", control));
    }
}
