//! Shared measured option rows for the Dashboard-owned popup lists.
//! The caller owns the opening, input policy, and checked edit.
use super::*;
use crate::gpui_frontend::scoped_jump::badge_slot;
use gpui_kit::accesskit::Toggled;
use multi_launcher::gui::theme::ResolvedTheme;
use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
use std::cell::RefCell;

impl Editor {
    pub(super) fn chooser_owns_input(
        &self,
        host: &HostAuthority,
        trigger: &FocusHandle,
        popup: &FocusHandle,
        context: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let contexts = window.context_stack();
        window.is_window_active()
            && !window.has_active_dialog(cx)
            && host.owns(self, window)
            && host.visibility.request_revision.load(Ordering::Acquire) == host.visibility_revision
            && self.focus.contains(trigger, window)
            && (popup.is_focused(window) || popup.contains_focused(window, cx))
            && context_stack_has_primary(&contexts, context)
            && context_stack_has_primary(&contexts, "PopupMenu")
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && self.tracked_host(root, host.native)
                    && (self.popout
                        || (!root.root_menu_or_dialog_open(&contexts)
                            && root
                                .floating_workspace
                                .is_mounted(FLOATING_KEY, self.floating_mount_identity())
                            && root.floating_workspace.active_capture().is_none()))
            })
    }
}

pub(in crate::gpui_frontend) struct ChoiceRows<'a> {
    jump: &'a scoped_jump::ScopedJump,
    theme: ResolvedTheme,
    pub(in crate::gpui_frontend) draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    pub(in crate::gpui_frontend) badges: Vec<AnyElement>,
}

impl<'a> ChoiceRows<'a> {
    pub(in crate::gpui_frontend) fn new(jump: &'a scoped_jump::ScopedJump, theme: ResolvedTheme) -> Self {
        Self {
            jump,
            theme,
            draft: jump.begin(),
            badges: Vec::new(),
        }
    }

    pub(super) fn row(
        &mut self,
        index: usize,
        label: &str,
        name: String,
        checked: bool,
        focus: &FocusHandle,
        cx: &Context<Editor>,
        activate: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
    ) -> AnyElement {
        self.row_with_kind(index, label, name, checked, focus, TargetKind::Selectable, cx, activate)
    }

    pub(in crate::gpui_frontend) fn row_with_kind<T: 'static>(
        &mut self,
        index: usize,
        label: &str,
        name: String,
        checked: bool,
        focus: &FocusHandle,
        kind: TargetKind,
        cx: &Context<T>,
        activate: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let palette = theme.palette;
        let row = div()
            .id(("dashboard-slot-option", index))
            .role(Role::MenuItem)
            .aria_label(label.to_owned())
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(focus)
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
            .child(Label::new(label.to_owned()).text_sm().truncate())
            .when(checked, |row| row.child("✓"))
            .on_mouse_down(MouseButton::Left, |_, _, app| app.stop_propagation())
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                activate(view, window, cx);
            }));
        let Some(draft) = self.draft.clone() else {
            return row.into_any_element();
        };
        let id = self.jump.id(name);
        if let Some(badge) = jump_hint_badge(
            self.jump.controller.hint_for(&id),
            &id,
            self.jump.generation,
            self.jump.frame.clone(),
            palette,
            theme.metrics,
        ) {
            // Kit labels default to their call-site ID. These badges share
            // a viewport, so each needs its own accessibility identity.
            self.badges.push(
                div()
                    .id(("dashboard-slot-hint", index))
                    .absolute()
                    .inset_0()
                    .child(badge)
                    .into_any_element(),
            );
        }
        let meta = TargetMetadata::new(id, label.to_owned(), kind, index as u64);
        let height = px(jump_mode::jump_badge_height(theme.metrics));
        let inset = px(jump_mode::jump_badge_width(4, theme.metrics) + 2.);
        JumpGeometryElement::observe(row, meta, move |target, window, _| {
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
        })
        .into_any_element()
    }
}
