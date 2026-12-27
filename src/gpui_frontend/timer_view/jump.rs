//! Focus-only Jump targets for the retained Timer and Alarm authoring form.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use scrub::Field;

pub(super) type Draft = Rc<RefCell<JumpGeometryDraft>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    alarm: bool,
    popout: bool,
    pub(super) picker_enabled: bool,
    blocked: bool,
}

impl Scope {
    fn new(alarm: bool, popout: bool, text: &str, blocked: bool) -> Self {
        Self {
            alarm,
            popout,
            picker_enabled: !alarm
                || text.trim().is_empty()
                || multi_launcher::plugins::timer::parse_alarm_spec(text).is_ok(),
            blocked,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Host,
    Duration,
    Number(Field),
    Name,
    Sound,
    Play,
    Start,
    Cancel,
}

impl Role {
    const ALL: [Self; 10] = [
        Self::Host,
        Self::Duration,
        Self::Number(Field::Hours),
        Self::Number(Field::Minutes),
        Self::Number(Field::Seconds),
        Self::Name,
        Self::Sound,
        Self::Play,
        Self::Start,
        Self::Cancel,
    ];

    fn spec(self, scope: Scope) -> Option<(&'static str, &'static str, TargetKind, u64)> {
        use TargetKind::{Button, ComboBox, Slider, TextEntry};
        if scope.blocked {
            return None;
        }
        Some(match self {
            Self::Host => (
                "host",
                if scope.popout { "Dock" } else { "Pop Out" },
                Button,
                0,
            ),
            Self::Duration if scope.alarm => ("time", "Time", TextEntry, 1),
            Self::Duration => ("duration", "Duration", TextEntry, 1),
            Self::Number(_) if !scope.picker_enabled => return None,
            Self::Number(Field::Hours) if scope.alarm => ("alarm-hour", "Alarm hour", Slider, 2),
            Self::Number(Field::Minutes) if scope.alarm => {
                ("alarm-minute", "Alarm minute", Slider, 3)
            }
            Self::Number(Field::Seconds) if scope.alarm => return None,
            Self::Number(Field::Hours) => ("duration-hours", "Duration hours", Slider, 2),
            Self::Number(Field::Minutes) => ("duration-minutes", "Duration minutes", Slider, 3),
            Self::Number(Field::Seconds) => ("duration-seconds", "Duration seconds", Slider, 4),
            Self::Name => ("name", "Name", TextEntry, 5),
            Self::Sound => ("sound", "Sound", ComboBox, 6),
            Self::Play => ("play", "Play", Button, 7),
            Self::Start => ("start", "Start", Button, 8),
            Self::Cancel => ("cancel", "Cancel", Button, 9),
        })
    }

    fn selected(
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Self> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Self::ALL.into_iter().find(|role| {
            role.spec(scope)
                .is_some_and(|(name, ..)| core.id(name) == *id)
        })
    }
}

pub(super) struct TimerJump {
    pub(super) core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    pub(super) host: FocusHandle,
    pub(super) sound: FocusHandle,
    pub(super) popup_focus: FocusHandle,
    pub(super) chooser: Option<sound_chooser::SoundChooser>,
    pub(super) play: FocusHandle,
    pub(super) start: FocusHandle,
    pub(super) cancel: FocusHandle,
    _blur: Subscription,
    _popup_blur: Subscription,
    _activation: Subscription,
}

impl TimerJump {
    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<TimerView>,
    ) -> Self {
        let core = scoped_jump::ScopedJump::new("timer-authoring", controller);
        let generation = core.generation;
        let popup_focus = cx.focus_handle();
        let popup_blur = cx.on_focus_out(&popup_focus, window, move |view, _, _, cx| {
            if view.jump.core.generation == generation && view.jump.chooser.take().is_some() {
                cx.notify();
            }
        });
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if view.jump.core.generation == generation {
                view.retire_jump(cx);
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() && view.jump.core.generation == generation {
                view.retire_jump(cx);
            }
        });
        Self {
            core,
            scope: None,
            host: cx.focus_handle(),
            sound: cx.focus_handle(),
            popup_focus,
            chooser: None,
            play: cx.focus_handle(),
            start: cx.focus_handle(),
            cancel: cx.focus_handle(),
            _blur: blur,
            _popup_blur: popup_blur,
            _activation: activation,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        // A late prepaint or deferred callback must only reach its original slot.
        self.core.frame = Default::default();
        self.scope = None;
    }

    pub(super) fn begin(&mut self, scope: Scope) -> Option<Draft> {
        if scope.blocked {
            self.chooser = None;
        }
        if self.scope != Some(scope) {
            self.invalidate();
            self.scope = Some(scope);
        }
        if scope.blocked {
            None
        } else {
            self.core.begin()
        }
    }

    pub(super) fn wrap(
        &self,
        element: impl IntoElement,
        role: Role,
        draft: &Option<Draft>,
        app: &App,
    ) -> AnyElement {
        let Some((name, label, kind, order)) = self.scope.and_then(|scope| role.spec(scope)) else {
            return element.into_any_element();
        };
        self.core
            .wrap(element, name.into(), label, kind, order, draft.clone(), app)
    }

    pub(super) fn publish(
        &self,
        draft: Draft,
        mount: utility_mount::MountReceipt,
        scope: Scope,
        cx: &mut Context<TimerView>,
    ) -> AnyElement {
        let slot = self.core.frame.clone();
        self.core
            .publish(draft, cx, move |view, frame, window, cx, changed| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !Rc::ptr_eq(&slot, &view.jump.core.frame)
                    || view.host.window_id() != window.window_handle().window_id()
                    || view.jump_scope(cx) != scope
                {
                    return;
                }
                if !window.is_window_active() || !view.owns_floating_focus(window, cx) {
                    view.retire_jump(cx);
                    return;
                }
                let controller = &mut view.jump.core.controller;
                if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            })
    }
}

impl TimerView {
    pub(super) fn jump_scope(&self, cx: &App) -> Scope {
        Scope::new(
            self.alarm,
            self.host_popout,
            &self.duration.read(cx).value(),
            !self.open
                || self.collapsed
                || self.rehosting
                || self.lost_recovery_pending
                || self.native_close_requested
                || self.busy.load(Ordering::Acquire)
                || !self.mount.is_current(),
        )
    }

    fn retire_jump(&mut self, cx: &mut Context<Self>) {
        let dismissed = self.jump.chooser.take().is_some();
        if self.jump.core.controller.retire() || dismissed {
            cx.notify();
        }
    }

    fn jump_focus(&self, role: Role, cx: &App) -> FocusHandle {
        match role {
            Role::Host => self.jump.host.clone(),
            Role::Duration => self.duration.focus_handle(cx),
            Role::Number(Field::Hours) => self.picker_hours.focus_handle(cx),
            Role::Number(Field::Minutes) => self.picker_minutes.focus_handle(cx),
            Role::Number(Field::Seconds) => self.picker_seconds.focus_handle(cx),
            Role::Name => self.label.focus_handle(cx),
            Role::Sound => self.jump.sound.clone(),
            Role::Play => self.jump.play.clone(),
            Role::Start => self.jump.start.clone(),
            Role::Cancel => self.jump.cancel.clone(),
        }
    }

    pub(in crate::gpui_frontend) fn handle_timer_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.jump.chooser.is_some() {
            return false;
        }
        if !window.is_window_active()
            || !self.owns_floating_focus(window, cx)
            || window.has_active_dialog(cx)
            || !self.current(window, cx)
        {
            self.retire_jump(cx);
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && [
                &self.jump.host,
                &self.jump.sound,
                &self.jump.play,
                &self.jump.start,
                &self.jump.cancel,
            ]
            .iter()
            .any(|focus| focus.is_focused(window))
        {
            return true;
        }
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let scope = self.jump_scope(cx);
        if scope.blocked || self.jump.scope != Some(scope) {
            self.jump.invalidate();
            cx.notify();
        }
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let selected = outcome
            .selected_target
            .as_ref()
            .and_then(|id| Role::selected(core, scope, frame.as_ref()?, id));
        drop(frame);
        if let Some(role) = selected {
            self.jump_focus(role, cx).focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::{Role, Scope};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, PhysicalKeydown,
        clipped_jump_geometry, scoped_jump,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn mounted() -> scoped_jump::ScopedJump {
        scoped_jump::ScopedJump::new(
            "timer-authoring",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn measured(core: &scoped_jump::ScopedJump, scope: Scope, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(250.), px(height)));
        for role in Role::ALL.into_iter().rev() {
            let Some((name, label, kind, order)) = role.spec(scope) else {
                continue;
            };
            let bounds = Bounds::new(
                point(px(0.), px(order as f32 * 32.)),
                size(px(80.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, order);
            if let Some(geometry) = clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(geometry);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        draft.finish(None, &[], &core.controller.alphabet(), metrics)
    }

    #[test]
    fn timer_alarm_hints_follow_stock_order_and_live_picker_eligibility() {
        let timer = [
            "host",
            "duration",
            "duration-hours",
            "duration-minutes",
            "duration-seconds",
            "name",
            "sound",
            "play",
            "start",
            "cancel",
        ];
        let alarm = [
            "host",
            "time",
            "alarm-hour",
            "alarm-minute",
            "name",
            "sound",
            "play",
            "start",
            "cancel",
        ];
        let invalid = ["host", "time", "name", "sound", "play", "start", "cancel"];
        for (is_alarm, text, names) in [
            (false, "bad", timer.as_slice()),
            (true, "", alarm.as_slice()),
            (true, "2d 09:30", alarm.as_slice()),
            (true, "bad", invalid.as_slice()),
        ] {
            for popout in [false, true] {
                let scope = Scope::new(is_alarm, popout, text, false);
                let mut core = mounted();
                let frame = measured(&core, scope, 320.);
                assert_eq!(frame.targets.len(), names.len());
                assert_eq!(
                    Role::Host.spec(scope).unwrap().1,
                    if popout { "Dock" } else { "Pop Out" }
                );
                assert!(core.controller.start(&frame));
                for (letter, name) in (b'A'..).zip(names) {
                    let id = core.id(*name);
                    assert_eq!(
                        core.controller.hint_for(&id).unwrap().as_str().as_bytes(),
                        &[letter]
                    );
                    assert!(Role::selected(&core, scope, &frame, &id).is_some());
                }
            }
        }
    }

    #[test]
    fn timer_jump_rejects_hidden_clipped_replaced_and_disabled_targets() {
        let core = mounted();
        let scope = Scope::new(true, true, "09:30", false);
        let frame = measured(&core, scope, 320.);
        let clipped = measured(&core, scope, 258.);
        let hour = core.id("alarm-hour");
        assert!(Role::selected(&core, scope, &clipped, &core.id("start")).is_none());
        assert!(Role::selected(&mounted(), scope, &frame, &hour).is_none());
        assert!(
            Role::selected(&core, Scope::new(true, true, "bad", false), &frame, &hour).is_none()
        );
        assert!(Role::selected(&core, Scope::new(false, true, "", false), &frame, &hour).is_none());
        let blocked = Scope {
            blocked: true,
            ..scope
        };
        assert!(measured(&core, blocked, 320.).targets.is_empty());
        assert!(Role::selected(&core, blocked, &frame, &core.id("cancel")).is_none());
    }

    #[test]
    fn timer_jump_returns_only_focus_roles_and_owns_repeats_until_fresh_input() {
        let scope = Scope::new(false, false, "10m", false);
        for (key, role) in [
            (b'A', Role::Host),
            (b'F', Role::Name),
            (b'H', Role::Play),
            (b'I', Role::Start),
            (b'J', Role::Cancel),
        ] {
            let mut core = mounted();
            let frame = measured(&core, scope, 320.);
            assert!(core.controller.start(&frame));
            let keydown = |virtual_key: u16, held| PhysicalKeydown {
                hwnd: 42,
                virtual_key,
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held,
            };
            let enter = keydown(0x0d, false);
            assert!(
                core.controller
                    .process_key_down(enter, Some(&frame), core.generation)
                    .consumed
            );
            let result = core.controller.process_key_down(
                keydown(key.into(), false),
                Some(&frame),
                core.generation,
            );
            assert!(result.consumed && !core.controller.is_active());
            assert_eq!(
                Role::selected(&core, scope, &frame, &result.selected_target.unwrap()),
                Some(role)
            );
            for vk in [key.into(), 0x0d] {
                let held = core.controller.process_key_down(
                    keydown(vk, true),
                    Some(&frame),
                    core.generation,
                );
                assert!(held.consumed && held.selected_target.is_none());
                let fresh = core.controller.process_key_down(
                    keydown(vk, false),
                    Some(&frame),
                    core.generation,
                );
                assert!(!fresh.consumed && fresh.selected_target.is_none());
            }
        }
    }
}
