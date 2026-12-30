//! The measured controls share the same focus handles as direct keyboard navigation.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Presentation,
    OpenA,
    PasteA,
    OpenB,
    PasteB,
    A,
    B,
    Wipe,
    Difference,
    Fraction,
    EndA,
    EndB,
    Zoom,
    Fit,
}
use Control::*;
const ALL: [Control; 14] = [
    Presentation,
    OpenA,
    PasteA,
    OpenB,
    PasteB,
    A,
    B,
    Wipe,
    Difference,
    Fraction,
    EndA,
    EndB,
    Zoom,
    Fit,
];
pub(super) const CONTROL_COUNT: usize = ALL.len();

pub(super) fn presentation_label(popout: bool) -> &'static str {
    if popout { "Dock" } else { "Pop Out" }
}

impl Control {
    fn metadata(self, popout: bool) -> (&'static str, &'static str) {
        match self {
            Presentation => ("host/presentation", presentation_label(popout)),
            OpenA => ("input/open-a", "Open image A"),
            PasteA => ("input/paste-a", "Paste image A"),
            OpenB => ("input/open-b", "Open image B"),
            PasteB => ("input/paste-b", "Paste image B"),
            A => ("view/a", "A"),
            B => ("view/b", "B"),
            Wipe => ("view/wipe", "Wipe"),
            Difference => ("view/difference", "Difference"),
            Fraction => ("view/wipe-fraction", "Set the A/B wipe position"),
            EndA => ("view/wipe-a-end", "Show A at the wipe endpoint"),
            EndB => ("view/wipe-b-end", "Show B at the wipe endpoint"),
            Zoom => ("view/zoom", "Zoom the aligned image canvas"),
            Fit => ("view/fit", "Fit"),
        }
    }
    fn eligible(self, scope: Scope) -> bool {
        match self {
            Presentation => scope.rehost_ready,
            Fraction | EndA | EndB => scope.mode == Mode::Wipe,
            _ => true,
        }
    }
    fn kind(self) -> TargetKind {
        if matches!(self, Fraction | Zoom) {
            TargetKind::Slider
        } else {
            TargetKind::Button
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    owner: u64,
    mount: u64,
    popout: bool,
    rehost_ready: bool,
    visibility: u64,
    mode: Mode,
    revisions: [u64; 2],
    frame: Option<PairKey>,
}
fn enabled(mount: &MountReceipt, open: bool, picking: bool, rehosting: bool, fenced: bool) -> bool {
    mount.is_current() && open && !picking && !rehosting && !fenced
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
}

pub(super) struct Paint<'a> {
    handles: &'a [FocusHandle; CONTROL_COUNT],
    panel: Option<&'a Panel>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}
impl Paint<'_> {
    fn wrap(&self, control: Control, element: impl IntoElement, cx: &App) -> AnyElement {
        let Some(panel) = self.panel.filter(|panel| control.eligible(panel.scope)) else {
            return element.into_any_element();
        };
        let (name, label) = control.metadata(panel.scope.popout);
        panel.core.wrap(
            element,
            name.into(),
            label,
            control.kind(),
            control as u64,
            self.draft.clone(),
            cx,
        )
    }
    pub(super) fn button(&self, control: Control, button: Button, cx: &App) -> AnyElement {
        let mut button = button
            .track_focus(&self.handles[control as usize])
            .tab_stop(true);
        if let Some(panel) = self.panel {
            button = panel
                .core
                .reserve_button_hint(button, ALL.len(), control as u64, cx);
        }
        self.wrap(control, button, cx)
    }
    pub(super) fn slider(&self, control: Control, slider: Slider, cx: &App) -> AnyElement {
        self.wrap(
            control,
            slider.track_focus(&self.handles[control as usize]),
            cx,
        )
    }
}

impl CompareView {
    fn jump_scope(&self, snapshot: &ImageCompareSnapshot, cx: &App) -> Option<Scope> {
        if !enabled(
            &self.mount,
            self.open && !snapshot.is_closed(),
            self.picking,
            self.rehosting,
            self.admission.is_fenced(),
        ) || self.pan.is_some()
        {
            return None;
        }
        let root = self.root.upgrade()?;
        Some(Scope {
            owner: self.mount.owner_identity(),
            mount: self.mount.generation(),
            popout: self.popout,
            rehost_ready: self.rehost_ready(snapshot),
            visibility: root
                .read(cx)
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            mode: self.mode,
            revisions: snapshot.revisions(),
            frame: self.frame.as_ref().map(|f| f.key),
        })
    }

    pub(super) fn prepare_jump(
        &mut self,
        snapshot: &ImageCompareSnapshot,
        cx: &mut Context<Self>,
    ) -> (Option<Rc<RefCell<JumpGeometryDraft>>>, Option<AnyElement>) {
        let prior = self.jump.take();
        self.jump = self.jump_scope(snapshot, cx).and_then(|scope| {
            let root = self.root.upgrade()?;
            let mut panel = prior.filter(|p| p.scope == scope).unwrap_or_else(|| Panel {
                scope,
                core: scoped_jump::ScopedJump::new(
                    "image-compare",
                    root.read(cx).search_jump_mode.fresh(),
                ),
            });
            panel.core.controller.sync_configuration();
            panel.core.controller.enabled().then_some(panel)
        });
        let panel = self.jump.as_ref();
        let draft = panel.and_then(|p| p.core.begin());
        let publisher = panel.zip(draft.clone()).map(|(panel, draft)| {
            let generation = panel.core.generation;
            panel
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let focused =
                        window.is_window_active() && view.focus.contains_focused(window, cx);
                    let Some(panel) = view
                        .jump
                        .as_mut()
                        .filter(|p| p.core.generation == generation)
                    else {
                        return;
                    };
                    let controller = &mut panel.core.controller;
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
        (draft, publisher)
    }
    pub(super) fn jump_paint(&self, draft: Option<Rc<RefCell<JumpGeometryDraft>>>) -> Paint<'_> {
        Paint {
            handles: &self.controls,
            panel: self.jump.as_ref(),
            draft,
        }
    }

    pub(in crate::gpui_frontend) fn handle_image_compare_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && ALL.iter().any(|control| {
                control.kind() == TargetKind::Button
                    && self.controls[*control as usize].is_focused(window)
            });
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(&self.session.snapshot(), cx) != Some(panel.scope)
            || (!self.popout
                && self
                    .root
                    .upgrade()
                    .is_none_or(|root| root.read(cx).floating_workspace.active_capture().is_some()))
        {
            self.jump = None;
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let Some(panel) = &mut self.jump else {
            return false;
        };
        let scope = panel.scope;
        let core = &mut panel.core;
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
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let Some(control) = ALL
                .iter()
                .copied()
                .find(|c| c.eligible(scope) && core.id(c.metadata(scope.popout).0) == id)
        {
            self.controls[control as usize].focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn image_jump_rejects_picker_rehost_fence_and_retired_mount() {
        let owner = MountOwner::default();
        let old = owner.attach();
        assert!(enabled(&old, true, false, false, false));
        for (open, picker, transfer, fenced) in [
            (false, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            assert!(!enabled(&old, open, picker, transfer, fenced));
        }
        let current = owner.attach();
        assert!(!enabled(&old, true, false, false, false));
        assert!(enabled(&current, true, false, false, false));
    }
    #[::core::prelude::v1::test]
    fn image_jump_stale_revisions_modes_and_conditional_targets() {
        let scope = Scope {
            owner: 1,
            mount: 2,
            popout: false,
            rehost_ready: true,
            visibility: 3,
            mode: Mode::Wipe,
            revisions: [4, 5],
            frame: None,
        };
        assert!(
            scope
                != Scope {
                    revisions: [4, 6],
                    ..scope
                }
        );
        assert!(
            scope
                != Scope {
                    mode: Mode::A,
                    ..scope
                }
        );
        assert!(
            scope
                != Scope {
                    mount: 3,
                    popout: true,
                    ..scope
                }
        );
        let loading = Scope {
            rehost_ready: false,
            ..scope
        };
        assert!(scope != loading);
        assert!(!Presentation.eligible(loading));
        assert!(Fit.eligible(loading));
        assert_eq!(
            Presentation.metadata(false),
            ("host/presentation", "Pop Out")
        );
        assert_eq!(Presentation.metadata(true), ("host/presentation", "Dock"));
        assert_eq!(Fit.metadata(false), ("view/fit", "Fit"));
        let mut names = std::collections::HashSet::new();
        for (index, c) in ALL.into_iter().enumerate() {
            assert_eq!(c as usize, index);
            assert!(names.insert(c.metadata(scope.popout).0));
            assert!(c.eligible(scope));
            assert_eq!(
                c.eligible(Scope {
                    mode: Mode::Difference,
                    ..scope
                }),
                !matches!(c, Fraction | EndA | EndB)
            );
            assert_eq!(c.kind() == TargetKind::Slider, matches!(c, Fraction | Zoom));
        }
    }
}
