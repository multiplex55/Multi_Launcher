//! Jump binds static control names to window-local focus handles only.
//! No generated value or policy input text is included in a target.
use super::*;
use multi_launcher::launcher::jump_mode::TargetId;
use scoped_jump::ScopedJump;
use std::{cell::RefCell, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: MountIdentity,
    popout: bool,
    mode: GeneratorMode,
    revision: u64,
    valid: bool,
    result: Option<SecretResultId>,
    revealed: bool,
    copying: bool,
    scroll: Point<Pixels>,
}

impl Scope {
    fn current(
        state: &PasswordSession,
        mount: &MountReceipt,
        popout: bool,
        scroll: Point<Pixels>,
    ) -> Option<Self> {
        if !state.accepts_mount(mount) {
            return None;
        }
        Some(Self {
            mount: MountIdentity {
                session_epoch: mount.owner_identity(),
                generation: mount.generation(),
            },
            popout,
            mode: state.preferences.mode,
            revision: state.policy_revision,
            valid: state.validation.is_ok(),
            result: state.result_ticket().map(|ticket| ticket.result_id),
            revealed: state.revealed,
            copying: state.copy_authority.is_some(),
            scroll,
        })
    }
}

pub(super) struct Jump {
    core: ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    controls: RefCell<HashMap<&'static str, FocusHandle>>,
    targets: RefCell<Vec<(TargetId, FocusHandle, TargetKind)>>,
    pub(super) scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

fn visual_order(name: &str, preceding: usize) -> u64 {
    // The toolbar is built after the body but precedes it in both hosts.
    match name {
        "presentation" => 0,
        "close" => 1,
        _ => 2 + preceding as u64,
    }
}

impl Jump {
    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<PasswordGeneratorPresenter>,
    ) -> Self {
        let core = ScopedJump::new("password-generator", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if generation == view.jump.core.generation && view.jump.core.controller.retire() {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && generation == view.jump.core.generation
                && view.jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        Self {
            core,
            scope: None,
            draft: None,
            controls: Default::default(),
            targets: Default::default(),
            scroll: ScrollHandle::new(),
            _subscriptions: [blur, activation],
        }
    }

    pub(super) fn fresh(&self) -> JumpModeController {
        self.core.controller.fresh()
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
        self.targets.get_mut().clear();
    }

    pub(super) fn row_height(&self, cx: &App) -> Pixels {
        px(jump_mode::jump_badge_height(appearance::current(cx).metrics).max(24.))
    }

    pub(super) fn gutter(&self, cx: &App) -> Pixels {
        if !self.core.controller.enabled() {
            return px(0.);
        }
        let alphabet = self.core.controller.alphabet().symbols().len().max(2);
        let symbols = if alphabet >= 17 {
            1
        } else {
            (16usize.ilog(alphabet) + 1) as usize
        };
        px(jump_mode::jump_badge_width(symbols, appearance::current(cx).metrics) + 3.)
    }

    pub(super) fn control(&self, key: &'static str, cx: &App) -> FocusHandle {
        self.controls
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    pub(super) fn wrap(
        &self,
        key: &'static str,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        if self.draft.is_none() {
            return element.into_any_element();
        }
        let mut targets = self.targets.borrow_mut();
        let order = visual_order(key, targets.len());
        targets.push((self.core.id(key), focus, kind));
        self.core.wrap(
            element,
            key.into(),
            label,
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn button(
        &self,
        key: &'static str,
        label: &str,
        button: Button,
        focus: Option<&FocusHandle>,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let focus = focus.cloned().unwrap_or_else(|| self.control(key, cx));
        let button = button.track_focus(&focus);
        if !enabled {
            return button.into_any_element();
        }
        let order = visual_order(key, self.targets.borrow().len());
        let button = self.core.reserve_button_hint(button, 17, order, cx);
        self.wrap(key, label, TargetKind::Button, focus, button, cx)
    }

    pub(super) fn input(
        &self,
        key: &'static str,
        label: &str,
        input: &Entity<InputState>,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            key,
            label,
            TargetKind::TextEntry,
            input.focus_handle(cx),
            element,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn with_presenter(
        run: impl FnOnce(
            &mut PasswordGeneratorPresenter,
            &mut Window,
            &mut Context<PasswordGeneratorPresenter>,
        ),
    ) {
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let session = new_session(GeneratorPreferences::default());
        session.lock().unwrap().bind_mount(mount.clone());
        let (handle, presenter) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    PasswordGeneratorPresenter::new(
                        WeakEntity::new_invalid(),
                        session,
                        owner,
                        mount,
                        JumpModeController::new(true, Default::default(), Default::default()),
                        None,
                        None,
                        window,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        app.update(|cx| update_kit_window_content(handle, &presenter, cx, run).unwrap());
    }

    #[::core::prelude::v1::test]
    fn password_jump_projects_only_enabled_controls_and_focus_has_no_result_effects() {
        with_presenter(|view, window, cx| {
            let _ = view.render(window, cx);
            let has = |jump: &Jump, key: &str| {
                jump.targets
                    .borrow()
                    .iter()
                    .any(|(id, _, _)| *id == jump.core.id(key))
            };
            for key in [
                "presentation",
                "close",
                "mode-password",
                "mode-passphrase",
                PASSWORD_LENGTH_ID,
                PASSWORD_UPPERCASE_ID,
                PASSWORD_LOWERCASE_ID,
                PASSWORD_DIGITS_ID,
                PASSWORD_SYMBOLS_ID,
                PASSWORD_EXCLUDE_AMBIGUOUS_ID,
                GENERATE_ID,
            ] {
                assert!(has(&view.jump, key), "{key}");
            }
            assert!(!has(&view.jump, REVEAL_ID) && !has(&view.jump, COPY_ID));
            view.generate_focus.focus(window, cx);
            assert!(view.current_snapshot().unwrap().ticket.is_none());
            let mut policy = GeneratorPreferences::default();
            policy.mode = GeneratorMode::Passphrase;
            {
                let mut state = view.session.lock().unwrap();
                assert!(state.edit(&view.mount, policy, true));
                assert!(state.generate(&view.mount));
            }
            assert!(view.jump_scope(window, cx) != view.jump.scope);
            let _ = view.render(window, cx);
            for key in [
                PASSPHRASE_WORD_COUNT_ID,
                "separator-dot",
                "case-upper",
                PASSPHRASE_SUFFIX_SYMBOL_ID,
                REVEAL_ID,
                COPY_ID,
            ] {
                assert!(has(&view.jump, key), "{key}");
            }
            assert!(!has(&view.jump, PASSWORD_LENGTH_ID));
            let before = view.current_snapshot().unwrap().ticket.unwrap();
            for key in [REVEAL_ID, COPY_ID, GENERATE_ID] {
                let handle = view
                    .jump
                    .targets
                    .borrow()
                    .iter()
                    .find(|(id, _, _)| *id == view.jump.core.id(key))
                    .unwrap()
                    .1
                    .clone();
                handle.focus(window, cx);
                let state = view.session.lock().unwrap();
                assert!(
                    state.accepts_ticket(&before)
                        && !state.revealed
                        && state.copy_authority.is_none()
                );
            }
            let _copy = view.session.lock().unwrap().begin_copy(&before).unwrap();
            let _ = view.render(window, cx);
            assert!(!has(&view.jump, COPY_ID) && has(&view.jump, REVEAL_ID));
            view.rehosting = true;
            let _ = view.render(window, cx);
            assert!(view.jump.targets.borrow().is_empty());
        });
    }

    #[::core::prelude::v1::test]
    fn password_jump_rejects_composition_stale_host_revision_result_and_scroll() {
        use gpui_kit::EntityInputHandler;
        with_presenter(|view, window, cx| {
            let _ = view.render(window, cx);
            view.length.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "1", None, window, cx)
            });
            assert!(view.jump_scope(window, cx).is_none());
            view.length
                .update(cx, |input, cx| input.unmark_text(window, cx));
            let mut state = view.session.lock().unwrap();
            let zero = point(px(0.), px(0.));
            let scope = |state: &PasswordSession| Scope::current(state, &view.mount, false, zero);
            let original = scope(&state);
            assert!(original.is_some());
            assert!(original != Scope::current(&state, &view.mount, true, zero));
            assert!(original != Scope::current(&state, &view.mount, false, point(px(0.), px(-1.))));
            assert!(state.edit(&view.mount, GeneratorPreferences::default(), true));
            assert!(scope(&state) != original);
            assert!(state.generate(&view.mount));
            let first = scope(&state);
            assert!(state.generate(&view.mount));
            assert!(scope(&state) != first);
            state.bind_mount(view.owner.attach());
            assert!(scope(&state).is_none());
        });
    }

    #[::core::prelude::v1::test]
    fn password_jump_toolbar_precedes_body_and_clipped_rows_have_no_target() {
        let mut core = ScopedJump::new(
            "password-generator",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = multi_launcher::gui::theme::resolve_theme(
            &Default::default(),
            multi_launcher::gui::theme::SystemAppearance::Dark,
        )
        .metrics;
        let mut draft = JumpGeometryDraft::new(core.generation);
        for (index, key) in [
            "mode-password",
            "mode-passphrase",
            "clipped",
            "presentation",
            "close",
        ]
        .into_iter()
        .enumerate()
        {
            let bounds = |h| Bounds::new(point(px(0.), px(0.)), size(px(180.), px(h)));
            let meta = TargetMetadata::new(
                core.id(key),
                key,
                TargetKind::Button,
                visual_order(key, index),
            );
            draft.targets.push(
                clipped_jump_geometry(
                    meta,
                    bounds(32.),
                    bounds(if key == "clipped" { 1. } else { 32. }),
                )
                .unwrap(),
            );
        }
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(!frame.has_target(&core.id("clipped")));
        assert!(frame.has_target(&core.id("mode-password")));
        assert!(visual_order("presentation", 3) < visual_order("close", 4));
        assert!(visual_order("close", 4) < visual_order("mode-password", 0));
        assert!(core.controller.start(&frame));
        let enter = PhysicalKeydown {
            hwnd: 1,
            virtual_key: 0x0D,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        assert!(
            core.controller
                .process_key_down(enter, Some(&frame), core.generation)
                .consumed
        );
        let mut root = core.controller.fresh();
        scoped_jump::transfer_held(&mut core.controller, &mut root);
        drop(core);
        assert!(scoped_jump::consume_owned_held(
            &mut root,
            PhysicalKeydown {
                held: true,
                ..enter
            }
        ));
        assert!(!scoped_jump::consume_owned_held(&mut root, enter));
    }
}

impl PasswordGeneratorPresenter {
    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if self.rehosting
            || self.host != window.window_handle().window_id()
            || self.composing(cx)
            || window.has_active_prompt()
        {
            return None;
        }
        let state = self.session.lock().ok()?;
        Scope::current(&state, &self.mount, self.popout, self.jump.scroll.offset())
    }

    pub(super) fn begin_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope = self.jump_scope(window, cx);
        if scope != self.jump.scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        self.jump.targets.get_mut().clear();
        self.jump.draft = self
            .jump
            .scope
            .as_ref()
            .and_then(|_| self.jump.core.begin());
        let draft = self.jump.draft.clone()?;
        let slot = self.jump.core.frame.clone();
        Some(
            self.jump
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame) {
                        return;
                    }
                    if view.jump_scope(window, cx) != view.jump.scope {
                        view.jump.invalidate();
                        cx.notify();
                        return;
                    }
                    if !window.is_window_active() || !view.owns_focus(window, cx)
                        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    {
                        if view.jump.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(in crate::gpui_frontend) fn handle_password_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held =
            receipt.held
                && matches!(receipt.virtual_key, 0x0D | 0x20)
                && receipt.modifiers == Modifiers::default()
                && self.jump.targets.borrow().iter().any(|(_, focus, kind)| {
                    *kind != TargetKind::TextEntry && focus.is_focused(window)
                });
        if !held && !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        // The first render precedes GPUI's keyboard dispatch tree. Inspect the
        // live menu context during dispatch, never while constructing that tree.
        if context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.resize_focus.is_focused(window)
            || !self.current_host(window, cx)
            || self.jump.scope.is_none()
            || self.jump_scope(window, cx) != self.jump.scope
        {
            self.jump.invalidate();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let core = &mut self.jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode);
        });
        let focus = outcome.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != core.generation || !frame.has_target(id) {
                return None;
            }
            self.jump
                .targets
                .borrow()
                .iter()
                .find(|(target, _, _)| target == id)
                .map(|(_, focus, _)| focus.clone())
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}
