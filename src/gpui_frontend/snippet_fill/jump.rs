//! Preview-only Jump metadata never receives prompt labels, keys, or values.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) struct PreviewJump {
    core: scoped_jump::ScopedJump,
    mount: utility_mount::MountReceipt,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    offset: PaintOffset,
}

// A frame may have the same targets after scrolling. The shared publisher
// skips reconciliation in that case, so record the offset on every prepaint.
#[derive(Clone, Default)]
struct PaintOffset(Rc<Cell<Option<Pixels>>>);

impl PaintOffset {
    fn record(&self, y: Pixels) {
        self.0.set(Some(y));
    }
    fn matches(&self, y: Pixels) -> bool {
        self.0.get() == Some(y)
    }
}

fn metadata(index: Option<usize>) -> (String, &'static str, TargetKind, u64) {
    match index {
        Some(i) => (
            format!("field/{i}"),
            "Snippet field",
            TargetKind::TextEntry,
            i as u64,
        ),
        None => (
            "return".into(),
            "Return to Editor",
            TargetKind::Button,
            u64::MAX,
        ),
    }
}

impl SnippetFill {
    fn preview_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        let Some((parent, receipt)) = &self.preview_parent else {
            return false;
        };
        self.request.is_none()
            && self.session.is_some()
            && self.open
            && !self.pending
            && self.mount.is_current()
            && parent.upgrade().is_some_and(|parent| {
                parent
                    .read(cx)
                    .preview_jump_current(receipt, cx.entity_id(), window)
            })
            && !self.fields.iter().any(|field| match &field.input {
                FieldInput::Single(i) => i.read(cx).has_active_composition(),
                FieldInput::Multi(i) => i.read(cx).has_active_composition(),
            })
    }
    pub(super) fn prepare_preview_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let old = self.jump.take();
        if !self.preview_current(window, cx) {
            return None;
        }
        let root = self.root.upgrade()?;
        let mut core = old
            .filter(|j| j.mount.matches(&self.mount))
            .map(|j| j.core)
            .unwrap_or_else(|| {
                scoped_jump::ScopedJump::new(
                    "snippet-prompt",
                    root.read(cx).search_jump_mode.fresh(),
                )
            });
        core.controller.sync_configuration();
        let draft = core.begin()?;
        let generation = core.generation;
        let publisher = core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let focused = window.is_window_active() && view.focus.contains_focused(window, cx);
                let Some(jump) = view
                    .jump
                    .as_mut()
                    .filter(|j| j.core.generation == generation)
                else {
                    return;
                };
                let controller = &mut jump.core.controller;
                let repaint = if focused {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                } else {
                    controller.retire()
                };
                if repaint {
                    cx.notify()
                }
            },
        );
        let offset = PaintOffset::default();
        let scroll = self.scroll.clone();
        self.jump = Some(PreviewJump {
            core,
            mount: self.mount.clone(),
            draft,
            offset: offset.clone(),
        });
        Some(
            div()
                .absolute()
                .size(px(0.))
                .child(
                    canvas(
                        move |_, _, _| offset.record(scroll.offset().y),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size(px(0.)),
                )
                .child(publisher)
                .into_any_element(),
        )
    }
    pub(super) fn preview_target(
        &self,
        element: AnyElement,
        index: Option<usize>,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = &self.jump else {
            return element;
        };
        let (name, label, kind, order) = metadata(index);
        jump.core.wrap(
            element,
            name,
            label,
            kind,
            order,
            Some(jump.draft.clone()),
            cx,
        )
    }
    pub(in crate::gpui_frontend) fn handle_preview_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(jump) = &self.jump else { return false };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self.cancel_focus.is_focused(window);
        if !held && !jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let current = window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && self.focus.contains_focused(window, cx)
            && self.preview_current(window, cx)
            && issued_mount_is_current(&jump.mount, &self.mount, true, self.open, self.pending)
            && jump.offset.matches(self.scroll.offset().y);
        let Some(jump) = &mut self.jump else {
            return false;
        };
        let core = &mut jump.core;
        if !current {
            core.controller.retire();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain())
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == core.generation && f.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
        {
            if name == "return" {
                self.cancel_focus.focus(window, cx)
            } else if let Some(field) = name
                .strip_prefix("field/")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| self.fields.get(i))
            {
                match &field.input {
                    FieldInput::Single(i) => i.focus_handle(cx).focus(window, cx),
                    FieldInput::Multi(i) => i.focus_handle(cx).focus(window, cx),
                }
            }
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh()
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn snippet_preview_jump_same_population_repaint_keeps_field_eligible() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "snippet-prompt",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let render = |y: f32| {
            let (name, label, kind, order) = metadata(Some(0));
            let target = TargetMetadata::new(core.id(name), label, kind, order);
            let bounds = Bounds::new(point(px(0.), px(20. + y)), size(px(220.), px(40.)));
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(280.), px(120.)));
            let mut draft = JumpGeometryDraft::new(core.generation);
            draft
                .targets
                .push(jump_mode::clipped_jump_geometry(target, bounds, viewport).unwrap());
            let offset = PaintOffset::default();
            let prepaint = offset.clone();
            assert!(!offset.matches(px(y)));
            prepaint.record(px(y));
            (
                draft.finish(None, &[], &Default::default(), metrics),
                offset,
            )
        };
        let (first, old) = render(0.);
        let (second, current) = render(-8.);
        assert!(first.same_population(&second));
        assert!(!old.matches(px(-8.)));
        assert!(current.matches(px(-8.)));
        assert!(!current.matches(px(-12.)));
        assert!(core.controller.start(&second));
    }
    #[::core::prelude::v1::test]
    fn snippet_preview_jump_masks_metadata_and_excludes_hidden_fields() {
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let (name, label, kind, order) = metadata(Some(2));
        assert_eq!(name, "field/2");
        assert_eq!(label, "Snippet field");
        let meta = TargetMetadata::new(
            scoped_jump::target_id("snippet-prompt", 4, name),
            label,
            kind,
            order,
        );
        assert!(meta.description().is_none());
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(280.), px(120.)));
        let hidden = Bounds::new(point(px(0.), px(130.)), size(px(200.), px(28.)));
        assert!(jump_mode::clipped_jump_geometry(meta, hidden, viewport).is_none());
    }
    #[::core::prelude::v1::test]
    fn snippet_preview_jump_requires_installed_live_mount() {
        let owner = utility_mount::MountOwner::default();
        let first = owner.attach();
        assert!(issued_mount_is_current(&first, &first, true, true, false));
        assert!(!issued_mount_is_current(&first, &first, false, true, false));
        let replacement = owner.attach();
        assert!(!issued_mount_is_current(
            &first,
            &replacement,
            true,
            true,
            false
        ));
        owner.retire();
        assert!(!issued_mount_is_current(
            &replacement,
            &replacement,
            true,
            true,
            false
        ));
    }
}
