//! Each Dashboard slot review is a separate keyboard owner. Its ordinary button
//! listeners retain the checked Reset or Remove transaction.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Confirm,
    Cancel,
}

impl Action {
    const ORDER: [Self; 2] = [Self::Confirm, Self::Cancel];

    fn name(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Cancel => "cancel",
        }
    }

    fn label(self, operation: SlotReview) -> &'static str {
        match self {
            Self::Confirm => operation.confirm_label(),
            Self::Cancel => "Cancel",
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
            .find(|option| core.id(option.name()) == *id)
    }
}

#[derive(Clone)]
struct Opening {
    generation: u64,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    popout: bool,
    operation: SlotReview,
    selected: Option<SlotToken>,
    revision: u64,
}

impl Opening {
    fn accepts_context(&self, contexts: &[KeyContext]) -> bool {
        context_stack_has_primary(contexts, self.operation.context())
            && !["AlertDialog", "PopupMenu", "List"]
                .iter()
                .any(|name| context_stack_has_primary(contexts, name))
    }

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
            && self.selected == selected
            && match self.operation {
                SlotReview::Reset(token) => Some(token) == selected,
                SlotReview::Remove(_) => true,
            }
            && self.revision == revision
    }
}

pub(in crate::gpui_frontend::dashboard_editor) struct ReviewJump {
    opening: Opening,
    authority: HostAuthority,
    core: scoped_jump::ScopedJump,
    status: jump::Status,
    dialog: FocusHandle,
    buttons: [FocusHandle; 2],
    settled: Rc<Cell<bool>>,
    _blur: Subscription,
    _activation: Subscription,
}

impl ReviewJump {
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
            && view.draft.as_ref().is_some_and(|draft| {
                draft.try_lock().is_ok_and(|draft| {
                    draft
                        .slots()
                        .iter()
                        .any(|row| row.token == self.opening.operation.token())
                })
            })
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
    pub(super) fn begin_review_jump(
        &mut self,
        operation: SlotReview,
        dialog: &FocusHandle,
        buttons: [FocusHandle; 2],
        settled: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        self.review_jump = None;
        self.jump.retire();
        if !self.jump.enabled() {
            return None;
        }
        let authority = self.host_authority(cx)?;
        let core = scoped_jump::ScopedJump::new(operation.surface(), self.jump.fresh_controller());
        let generation = core.generation;
        let opening = Opening {
            generation,
            mount: self.mount.clone(),
            host: self.host.window_id(),
            popout: self.popout,
            operation,
            selected: self.selected,
            revision: self.revision,
        };
        let blur = cx.on_focus_out(dialog, window, move |view, _, window, cx| {
            if window.has_active_dialog(cx) {
                view.retire_review_hints(generation, window, cx);
            } else {
                view.finish_review_jump(Some(generation));
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.retire_review_hints(generation, window, cx);
            }
        });
        self.review_jump = Some(ReviewJump {
            opening,
            authority,
            core,
            status: Default::default(),
            dialog: dialog.clone(),
            buttons,
            settled,
            _blur: blur,
            _activation: activation,
        });
        Some(generation)
    }

    fn retire_review_hints(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(review) = self
            .review_jump
            .as_mut()
            .filter(|review| review.core.generation == generation)
            && review.status.retire_child(&mut review.core)
        {
            cx.notify();
            window.refresh();
        }
    }

    pub(super) fn finish_review_jump(&mut self, generation: Option<u64>) {
        if self
            .review_jump
            .as_ref()
            .is_some_and(|review| Some(review.core.generation) == generation)
        {
            self.review_jump = None;
        }
    }

    pub(super) fn review_footer(
        &self,
        generation: Option<u64>,
        confirm: AnyElement,
        cancel: AnyElement,
        spacing: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut footer = div().flex().gap(px(spacing));
        let Some(review) = self
            .review_jump
            .as_ref()
            .filter(|review| Some(review.core.generation) == generation && !review.settled.get())
        else {
            return footer.child(confirm).child(cancel).into_any_element();
        };
        let core = &review.core;
        let draft = core.begin();
        for (role, button) in Action::ORDER.into_iter().zip([confirm, cancel]) {
            let name = role.name();
            let label = role.label(review.opening.operation);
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
        let status = review
            .status
            .child_overlay(core, cx, move |view, window, cx| {
                if !window.has_active_dialog(cx) {
                    return None;
                }
                let live = view.review_jump.as_ref()?;
                if !live.owns(view, window, cx)
                    || !live.opening.accepts_context(&window.context_stack())
                {
                    return None;
                }
                Some((&live.status, &live.core))
            });
        let publisher = draft.map(|draft| {
            core.publish(draft, cx, move |view, frame, window, cx, changed| {
                let Some(review) = view
                    .review_jump
                    .as_ref()
                    .filter(|review| Some(review.core.generation) == generation)
                else {
                    return;
                };
                let owned = review.owns(view, window, cx);
                let Some(review) = &mut view.review_jump else {
                    return;
                };
                if review
                    .status
                    .child_frame(&mut review.core, frame, changed, owned)
                {
                    cx.notify();
                }
            })
        });
        footer
            .children(publisher)
            .children(status)
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_review_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(review) = self.review_jump.as_ref() else {
            return false;
        };
        let generation = review.core.generation;
        if !window.has_active_dialog(cx) {
            self.finish_review_jump(Some(generation));
            return false;
        }
        let contexts = window.context_stack();
        if !review.owns(self, window, cx) || !review.opening.accepts_context(&contexts) {
            self.retire_review_hints(generation, window, cx);
            return false;
        }
        let Some(review) = self.review_jump.as_mut() else {
            return false;
        };
        let result = review
            .status
            .child_key(&mut review.core, receipt, Action::selected);
        if let Some(action) = result.selection {
            review.buttons[action as usize].focus(window, cx);
        }
        if result.repaint {
            // The Kit dialog layer is rendered independently of the editor.
            window.refresh();
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::super::RemoveTarget;
    use super::{Action, Opening, SlotReview};
    use crate::gpui_frontend::dashboard_editor::jump::Status;
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, PhysicalKeydown,
        clipped_jump_geometry, scoped_jump::ScopedJump, utility_mount::MountOwner,
    };
    use gpui_kit::{Bounds, KeyContext, Modifiers, WindowId, point, px, size};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn mounted(operation: SlotReview) -> ScopedJump {
        ScopedJump::new(
            operation.surface(),
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn measured(core: &ScopedJump, operation: SlotReview, width: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(width), px(32.)));
        for action in Action::ORDER.into_iter().rev() {
            let name = action.name();
            let label = action.label(operation);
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
            &core.controller.alphabet(),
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
            operation: SlotReview::Reset(token),
            selected: Some(token),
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

    fn duplicate_slots() -> DashboardDraft {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"grid":{"rows":2,"cols":2},"slots":[
            {"id":"duplicate","widget":"timers","row":0,"col":0},
            {"id":"duplicate","widget":"pinned_commands","row":0,"col":1,"settings":{"witness":"keep"}}
        ]}"#).unwrap();
        DashboardDraft::load(&path).unwrap()
    }

    #[test]
    fn remove_review_uses_exact_token_and_preserves_duplicate_sibling() {
        let mut draft = duplicate_slots();
        let first = &draft.slots()[0];
        let target = RemoveTarget {
            token: first.token,
            expected: first.slot.clone(),
        };
        let sibling = draft.slots()[1].clone();
        assert_eq!(target.title(), "Remove slot 'duplicate'?");
        let mut fallback = target.expected.clone();
        fallback.id = None;
        assert_eq!(
            RemoveTarget {
                token: target.token,
                expected: fallback
            }
            .title(),
            "Remove slot 'timers'?"
        );
        draft.swap(target.token, sibling.token).unwrap();
        assert!(target.remove(&mut draft).is_err());
        assert_eq!(draft.slots().len(), 2);
        draft.swap(target.token, sibling.token).unwrap();
        target.remove(&mut draft).unwrap();
        assert!(target.remove(&mut draft).is_err());
        assert_eq!(draft.slots().len(), 1);
        assert_eq!(draft.slots()[0].token, sibling.token);
        assert_eq!(draft.slots()[0].slot, sibling.slot);
        assert_eq!(draft.slots()[0].slot.settings["witness"], "keep");
    }

    #[test]
    fn reset_blocks_unsettled_input_before_either_policy_path() {
        use super::super::reset_input_blocker;
        assert_eq!(reset_input_blocker(false, false), None);
        assert!(
            reset_input_blocker(false, true)
                .unwrap()
                .contains("Correct")
        );
        for pending in [false, true] {
            assert!(
                reset_input_blocker(true, pending)
                    .unwrap()
                    .contains("Finish composing")
            );
        }
    }

    #[test]
    fn reset_follows_live_policy_and_remove_always_requires_review() {
        let draft = duplicate_slots();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].token;
        let reset = SlotReview::Reset(token);
        let remove = SlotReview::Remove(token);
        for policy in [false, true] {
            let review = reset.needs_dialog(policy);
            assert_eq!(review, policy);
            assert!(remove.needs_dialog(policy));
            assert!(reset.reset_is_current(Some(token), review, policy, false));
            assert!(!reset.reset_is_current(Some(token), review, !policy, false));
            assert!(!reset.reset_is_current(Some(token), review, policy, true));
            assert!(!reset.reset_is_current(Some(sibling), review, policy, false));
            assert!(!reset.reset_is_current(None, review, policy, false));
            assert!(!remove.reset_is_current(Some(token), review, policy, false));
        }
    }

    #[test]
    fn remove_review_owns_a_distinct_context_with_or_without_another_selected_slot() {
        let draft = duplicate_slots();
        let token = draft.slots()[0].token;
        let sibling = draft.slots()[1].token;
        let host = WindowId::from(11);
        let mount = MountOwner::default().attach();
        let remove = SlotReview::Remove(token);
        let reset = SlotReview::Reset(token);
        let remove_context = KeyContext::parse(remove.context()).unwrap();
        let reset_context = KeyContext::parse(reset.context()).unwrap();
        assert_ne!(remove.surface(), reset.surface());
        assert_eq!(Action::Confirm.label(remove), "Remove");
        assert_eq!(Action::Cancel.label(remove), "Cancel");
        for selected in [None, Some(token), Some(sibling)] {
            let opening = Opening {
                generation: 9,
                mount: mount.clone(),
                host,
                popout: false,
                operation: remove,
                selected,
                revision: 4,
            };
            assert!(opening.matches(9, &mount, host, false, selected, 4, false));
            assert!(!opening.matches(9, &mount, host, false, selected, 5, false));
            assert!(!opening.matches(8, &mount, host, false, selected, 4, false));
            assert!(opening.accepts_context(std::slice::from_ref(&remove_context)));
            assert!(!opening.accepts_context(std::slice::from_ref(&reset_context)));
            assert!(!opening.accepts_context(&[
                remove_context.clone(),
                KeyContext::parse("PopupMenu").unwrap()
            ]));
            let other = Opening {
                operation: reset,
                ..opening
            };
            assert!(!other.accepts_context(std::slice::from_ref(&remove_context)));
            assert_eq!(
                other.matches(9, &mount, host, false, selected, 4, false),
                selected == Some(token)
            );
        }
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
    fn slot_reviews_only_resolve_visible_actions_then_yield_to_fresh_input() {
        let token = duplicate_slots().slots()[0].token;
        for operation in [SlotReview::Reset(token), SlotReview::Remove(token)] {
            for (letter, action, activation) in
                [(b'A', Action::Confirm, 0x0d), (b'B', Action::Cancel, 0x20)]
            {
                let mut core = mounted(operation);
                let frame = measured(&core, operation, 160.);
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
                assert!(
                    Action::selected(&core, &measured(&core, operation, 76.), &core.id("cancel"))
                        .is_none()
                );
                assert!(
                    Action::selected(&mounted(operation), &frame, &core.id("confirm")).is_none()
                );
                let blocked = core.controller.process_key_down(
                    key(activation),
                    Some(&frame),
                    core.generation,
                );
                assert!(blocked.consumed && blocked.selected_target.is_none());
                let result = core.controller.process_key_down(
                    key(letter.into()),
                    Some(&frame),
                    core.generation,
                );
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
                let fresh = core.controller.process_key_down(
                    key(activation),
                    Some(&frame),
                    core.generation,
                );
                assert!(!fresh.consumed && fresh.selected_target.is_none());
            }
        }
    }

    #[test]
    fn slot_reviews_first_escape_only_clears_hints_and_fences_held_escape() {
        let token = duplicate_slots().slots()[0].token;
        for operation in [SlotReview::Reset(token), SlotReview::Remove(token)] {
            let mut core = mounted(operation);
            let frame = measured(&core, operation, 160.);
            assert!(core.controller.start(&frame));
            *core.frame.borrow_mut() = Some(frame);
            let mut status = Status::default();
            let invalid = status.child_key(&mut core, key(b'Z'.into()), Action::selected);
            assert!(invalid.consumed && invalid.repaint && invalid.selection.is_none());
            for (held, consumed) in [(false, true), (true, true), (false, false)] {
                let result = status.child_key(
                    &mut core,
                    PhysicalKeydown { held, ..key(0x1b) },
                    Action::selected,
                );
                assert_eq!(result.consumed, consumed);
                assert!(result.selection.is_none() && !core.controller.is_active());
            }
        }
    }
}
