//! The Reset dialog is a separate keyboard owner. Its ordinary button
//! listeners retain the selected widget's checked confirmation transaction.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Confirm,
    Cancel,
}

impl Action {
    const ORDER: [Self; 2] = [Self::Confirm, Self::Cancel];

    fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::Confirm => ("confirm", "Confirm"),
            Self::Cancel => ("cancel", "Cancel"),
        }
    }

    fn selected(
        core: &scoped_jump::ScopedJump,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Self> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Self::ORDER
            .into_iter()
            .find(|option| core.id(option.spec().0) == *id)
    }
}

#[derive(Clone)]
struct Opening {
    generation: u64,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    popout: bool,
    token: SlotToken,
    revision: u64,
}

impl Opening {
    fn matches(
        &self,
        generation: u64,
        mount: &utility_mount::MountReceipt,
        host: WindowId,
        popout: bool,
        selected: Option<SlotToken>,
        revision: u64,
        settled: bool,
    ) -> bool {
        !settled
            && self.generation == generation
            && self.mount.matches(mount)
            && self.mount.is_current()
            && self.host == host
            && self.popout == popout
            && Some(self.token) == selected
            && self.revision == revision
    }
}

pub(in crate::gpui_frontend::dashboard_editor) struct ResetJump {
    opening: Opening,
    authority: HostAuthority,
    core: scoped_jump::ScopedJump,
    dialog: FocusHandle,
    buttons: [FocusHandle; 2],
    settled: Rc<Cell<bool>>,
    _blur: Subscription,
    _activation: Subscription,
}

impl ResetJump {
    fn owns(&self, view: &Editor, window: &Window, cx: &App) -> bool {
        self.opening.matches(
            self.core.generation,
            &view.mount,
            window.window_handle().window_id(),
            view.popout,
            view.selected,
            view.revision,
            self.settled.get(),
        ) && !view.rehosting
            && !view.unverified
            && !view.presentation.exit_draining()
            && window.is_window_active()
            && (self.dialog.is_focused(window) || self.dialog.contains_focused(window, cx))
            && view.review_is_current(&self.authority, self.opening.revision, window, cx)
            && view.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                view.tracked_host(root, self.authority.native)
                    && (view.popout
                        || (!view.collapsed
                            && root
                                .floating_workspace
                                .is_mounted(FLOATING_KEY, view.floating_mount_identity())
                            && root.floating_workspace.active_capture().is_none()
                            && !root.file_menu_open
                            && !root.settings_menu_open
                            && !root.help_menu_open
                            && root.context_favorite_popup.is_none()
                            && root.action_sheet.is_none()))
            })
    }
}

impl Editor {
    pub(super) fn begin_reset_jump(
        &mut self,
        dialog: &FocusHandle,
        buttons: [FocusHandle; 2],
        settled: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        self.reset_jump = None;
        self.jump.retire();
        if !self.jump.enabled() {
            return None;
        }
        let authority = self.host_authority(cx)?;
        let core =
            scoped_jump::ScopedJump::new("dashboard-widget-reset", self.jump.fresh_controller());
        let generation = core.generation;
        let opening = Opening {
            generation,
            mount: self.mount.clone(),
            host: self.host.window_id(),
            popout: self.popout,
            token: self.selected?,
            revision: self.revision,
        };
        let blur = cx.on_focus_out(dialog, window, move |view, _, window, cx| {
            if window.has_active_dialog(cx) {
                view.retire_reset_hints(generation, window, cx);
            } else {
                view.finish_reset_jump(Some(generation));
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.retire_reset_hints(generation, window, cx);
            }
        });
        self.reset_jump = Some(ResetJump {
            opening,
            authority,
            core,
            dialog: dialog.clone(),
            buttons,
            settled,
            _blur: blur,
            _activation: activation,
        });
        Some(generation)
    }

    fn retire_reset_hints(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self
            .reset_jump
            .as_mut()
            .filter(|review| review.core.generation == generation)
            && review.core.controller.retire()
        {
            cx.notify();
            window.refresh();
        }
    }

    pub(super) fn finish_reset_jump(&mut self, generation: Option<u64>) {
        if self
            .reset_jump
            .as_ref()
            .is_some_and(|review| Some(review.core.generation) == generation)
        {
            self.reset_jump = None;
        }
    }

    pub(super) fn reset_footer(
        &self,
        generation: Option<u64>,
        confirm: AnyElement,
        cancel: AnyElement,
        spacing: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut footer = div().flex().gap(px(spacing));
        let Some(review) = self
            .reset_jump
            .as_ref()
            .filter(|review| Some(review.core.generation) == generation && !review.settled.get())
        else {
            return footer.child(confirm).child(cancel).into_any_element();
        };
        let core = &review.core;
        let draft = core.begin();
        for (role, button) in Action::ORDER.into_iter().zip([confirm, cancel]) {
            let (name, label) = role.spec();
            footer = footer.child(core.wrap(
                button,
                name.into(),
                label,
                TargetKind::Button,
                role as u64,
                draft.clone(),
                cx,
            ));
        }
        let publisher = draft.map(|draft| {
            core.publish(draft, cx, move |view, frame, window, cx, changed| {
                let Some(review) = view
                    .reset_jump
                    .as_ref()
                    .filter(|review| Some(review.core.generation) == generation)
                else {
                    return;
                };
                let owned = review.owns(view, window, cx);
                let Some(review) = &mut view.reset_jump else {
                    return;
                };
                let controller = &mut review.core.controller;
                let repaint = if owned {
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
        footer.children(publisher).into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_reset_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(review) = self.reset_jump.as_ref() else {
            return false;
        };
        let generation = review.core.generation;
        if !window.has_active_dialog(cx) {
            self.finish_reset_jump(Some(generation));
            return false;
        }
        let contexts = window.context_stack();
        if !review.owns(self, window, cx)
            || !context_stack_has_primary(&contexts, "DashboardWidgetReset")
            || ["AlertDialog", "PopupMenu", "List"]
                .iter()
                .any(|name| context_stack_has_primary(&contexts, name))
        {
            self.retire_reset_hints(generation, window, cx);
            return false;
        }
        let Some(review) = self.reset_jump.as_mut() else {
            return false;
        };
        let core = &mut review.core;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), generation);
        let selected = result
            .selected_target
            .as_ref()
            .and_then(|id| Action::selected(core, frame.as_ref()?, id));
        drop(frame);
        if let Some(action) = selected {
            review.buttons[action as usize].focus(window, cx);
        }
        if retired || result.repaint {
            // The Kit dialog layer is rendered independently of the editor.
            window.refresh();
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Opening};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, PhysicalKeydown,
        clipped_jump_geometry, scoped_jump::ScopedJump, utility_mount::MountOwner,
    };
    use gpui_kit::{Bounds, Modifiers, WindowId, point, px, size};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn mounted() -> ScopedJump {
        ScopedJump::new(
            "dashboard-widget-reset",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn measured(core: &ScopedJump, width: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(width), px(32.)));
        for action in Action::ORDER.into_iter().rev() {
            let (name, label) = action.spec();
            let meta = TargetMetadata::new(core.id(name), label, TargetKind::Button, action as u64);
            let row = Bounds::new(
                point(px(action as u64 as f32 * 80.), px(0.)),
                size(px(72.), px(28.)),
            );
            if let Some(geometry) = clipped_jump_geometry(meta, row, viewport) {
                draft.targets.push(geometry);
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn reset_review_rejects_stale_opening_host_selection_revision_and_mount() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"grid":{"rows":2,"cols":2},"slots":[{"widget":"timers","row":0,"col":0},{"widget":"pinned_commands","row":1,"col":0}]}"#).unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let owner = MountOwner::default();
        let mount = owner.attach();
        let host = WindowId::from(11);
        let token = draft.slots()[0].token;
        let opening = Opening {
            generation: 3,
            mount: mount.clone(),
            host,
            popout: true,
            token,
            revision: 7,
        };
        let current = || opening.matches(3, &mount, host, true, Some(token), 7, false);
        assert!(current());
        assert!(!opening.matches(4, &mount, host, true, Some(token), 7, false));
        assert!(!opening.matches(3, &mount, WindowId::from(12), true, Some(token), 7, false));
        assert!(!opening.matches(3, &mount, host, false, Some(token), 7, false));
        assert!(!opening.matches(
            3,
            &mount,
            host,
            true,
            Some(draft.slots()[1].token),
            7,
            false
        ));
        assert!(!opening.matches(3, &mount, host, true, Some(token), 8, false));
        assert!(!opening.matches(3, &mount, host, true, Some(token), 7, true));
        let replacement = owner.attach();
        assert!(!current());
        assert!(!opening.matches(3, &replacement, host, true, Some(token), 7, false));
    }

    fn key(virtual_key: u16) -> PhysicalKeydown {
        PhysicalKeydown {
            hwnd: 1,
            virtual_key,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        }
    }

    #[test]
    fn reset_review_only_resolves_visible_confirm_and_cancel_then_yields_to_fresh_input() {
        for (letter, action, activation) in
            [(b'A', Action::Confirm, 0x0d), (b'B', Action::Cancel, 0x20)]
        {
            let mut core = mounted();
            let frame = measured(&core, 160.);
            assert_eq!(frame.targets.len(), 2);
            assert!(core.controller.start(&frame));
            assert_eq!(
                core.controller
                    .hint_for(&core.id("confirm"))
                    .unwrap()
                    .as_str(),
                "A"
            );
            assert_eq!(
                core.controller
                    .hint_for(&core.id("cancel"))
                    .unwrap()
                    .as_str(),
                "B"
            );
            assert!(Action::selected(&core, &frame, &core.id("close")).is_none());
            assert!(Action::selected(&core, &measured(&core, 76.), &core.id("cancel")).is_none());
            assert!(Action::selected(&mounted(), &frame, &core.id("confirm")).is_none());
            let blocked =
                core.controller
                    .process_key_down(key(activation), Some(&frame), core.generation);
            assert!(blocked.consumed && blocked.selected_target.is_none());
            let result =
                core.controller
                    .process_key_down(key(letter.into()), Some(&frame), core.generation);
            assert!(result.consumed && !core.controller.is_active());
            assert_eq!(
                Action::selected(&core, &frame, &result.selected_target.unwrap()),
                Some(action)
            );
            let held = core.controller.process_key_down(
                PhysicalKeydown {
                    held: true,
                    ..key(activation)
                },
                Some(&frame),
                core.generation,
            );
            assert!(held.consumed && held.selected_target.is_none());
            let fresh =
                core.controller
                    .process_key_down(key(activation), Some(&frame), core.generation);
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }

    #[test]
    fn reset_review_first_escape_only_clears_hints_and_fences_held_escape() {
        let mut core = mounted();
        let frame = measured(&core, 160.);
        assert!(core.controller.start(&frame));
        for (held, consumed) in [(false, true), (true, true), (false, false)] {
            let result = core.controller.process_key_down(
                PhysicalKeydown { held, ..key(0x1b) },
                Some(&frame),
                core.generation,
            );
            assert_eq!(result.consumed, consumed);
            assert!(result.selected_target.is_none() && !core.controller.is_active());
        }
    }
}
