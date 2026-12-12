use super::*;
use multi_launcher::mkmacro::editor_mutation::{delete_macro, duplicate_macro};

enum PendingAction {
    DeleteMacro,
    UnwrapIf(step_fields::IfUnwrap),
}

pub(super) struct AuthoringConfirmation {
    action: PendingAction,
    selected: u64,
    mount: utility_mount::MountReceipt,
}

impl AuthoringConfirmation {
    fn current(
        shown: &Arc<Self>,
        pending: Option<&Arc<Self>>,
        current: &utility_mount::MountReceipt,
        selected: Option<u64>,
    ) -> bool {
        pending.is_some_and(|pending| Arc::ptr_eq(pending, shown))
            && shown.mount.is_current()
            && shown.mount.matches(current)
            && selected == Some(shown.selected)
    }
}

impl Manager {
    pub(super) fn cycle_confirmation_focus(
        &self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = [
            &self.delete_confirm_focus,
            &self.delete_cancel_focus,
            &self.stop_focus,
        ];
        let includes_stop = self.active_run(cx).is_some() && !self.busy() && !self.fenced();
        let choices = if includes_stop { &all[..] } else { &all[..2] };
        let next = match choices.iter().position(|focus| focus.is_focused(window)) {
            Some(index) if backwards => (index + choices.len() - 1) % choices.len(),
            Some(index) => (index + 1) % choices.len(),
            None => usize::from(backwards) * (choices.len() - 1),
        };
        choices[next].focus(window, cx);
    }

    pub(super) fn authoring_unblocked(&self, cx: &App) -> bool {
        !self.busy()
            && !self.fenced()
            && !self.child_blocks_manager(cx)
            && !self.close_prompt
            && self.authoring_confirmation.is_none()
            && self.folder_operation.is_none()
    }

    pub(super) fn duplicate_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preserves_numeric_text(cx) {
            return;
        }
        let Some(id) = self.selected.filter(|_| self.authoring_unblocked(cx)) else {
            return;
        };
        if !self.settle_playback_values(window, cx) {
            return;
        }
        self.sync_description_draft(cx);
        match duplicate_macro(&mut self.draft, id) {
            Ok(Some(copy)) => {
                self.draft.reconcile_step_instances();
                self.status = None;
                self.select(Some(copy), window, cx);
            }
            Ok(None) => {}
            Err(error) => {
                self.status = Some(error.to_string());
                cx.notify();
            }
        }
    }

    pub(super) fn request_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preserves_numeric_text(cx) {
            return;
        }
        let Some(id) = self.selected.filter(|_| self.authoring_unblocked(cx)) else {
            return;
        };
        let require_confirmation = self
            .root
            .upgrade()
            .is_none_or(|root| root.read(cx).require_confirm_destructive);
        if require_confirmation {
            self.authoring_confirmation = Some(Arc::new(AuthoringConfirmation {
                action: PendingAction::DeleteMacro,
                selected: id,
                mount: self.mount.clone(),
            }));
            self.delete_cancel_focus.focus(window, cx);
            cx.notify();
        } else {
            self.delete_draft(id, window, cx);
        }
    }

    pub(super) fn request_if_unwrap(
        &mut self,
        intent: step_fields::IfUnwrap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.selected else {
            return;
        };
        self.authoring_confirmation = Some(Arc::new(AuthoringConfirmation {
            action: PendingAction::UnwrapIf(intent),
            selected: id,
            mount: self.mount.clone(),
        }));
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn unwrap_if_confirm_neutral(&self, window: &Window) -> bool {
        self.authoring_confirmation.as_ref().is_some_and(|pending| {
            matches!(&pending.action, PendingAction::UnwrapIf(_))
                && !self.delete_confirm_focus.is_focused(window)
                && !self.delete_cancel_focus.is_focused(window)
        })
    }

    fn delete_draft(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(id)
            || !self.authoring_unblocked(cx)
            || self.preserves_numeric_text(cx)
        {
            return;
        }
        if let Some(next) = delete_macro(&mut self.draft, id) {
            self.draft.reconcile_step_instances();
            self.status = None;
            self.select(next, window, cx);
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn cancel_authoring_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.authoring_confirmation.take();
        if previous
            .as_ref()
            .is_some_and(|pending| matches!(&pending.action, PendingAction::UnwrapIf(_)))
        {
            self.step_table_focus.focus(window, cx);
        } else {
            self.delete_trigger_focus.focus(window, cx);
        }
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn authoring_confirmation_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let receipt = self.authoring_confirmation.clone()?;
        let dismiss = receipt.clone();
        let unwrap_if = matches!(&receipt.action, PendingAction::UnwrapIf(_));
        let (description, warning) = if unwrap_if {
            (
                "Unwrap If block",
                "Unwrapping this If will preserve both branches and make them execute sequentially.",
            )
        } else {
            ("Delete macro", "This action cannot be undone.")
        };
        let warning_color = appearance::to_hsla(appearance::current(cx).palette.warning);
        let dismiss_title = dismiss.clone();
        let panel = div()
            .id(if unwrap_if {
                "mkmacro-unwrap-if-panel"
            } else {
                "mkmacro-delete-confirmation"
            })
            .role(Role::Group)
            .aria_label("Confirm destructive action")
            .occlude()
            .when(!unwrap_if, |panel| {
                panel.absolute().right_2().bottom(px(94.))
            })
            .w(px(if unwrap_if { 340. } else { 330. }))
            .when(unwrap_if, |panel| panel.h(px(166.)).max_h_full())
            .max_w_full()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(unwrap_if, |row| {
                        row.border_b_1().border_color(cx.theme().border)
                    })
                    .child(Label::new("Confirm destructive action").id("mkmacro-delete-title"))
                    .when(unwrap_if, |row| {
                        row.child(
                            Button::new("mkmacro-unwrap-if-title-close")
                                .small()
                                .label("×")
                                .accessibility_label("Close")
                                .tab_stop(false)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.live(&dismiss_title.mount, window)
                                        && AuthoringConfirmation::current(
                                            &dismiss_title,
                                            view.authoring_confirmation.as_ref(),
                                            &view.mount,
                                            view.selected,
                                        )
                                    {
                                        view.cancel_authoring_confirmation(window, cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(Label::new(description).id("mkmacro-delete-description"))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .when(unwrap_if, |line| {
                        line.child(
                            div()
                                .mt(px(6.))
                                .size(px(7.))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(appearance::to_hsla(appearance::current(cx).palette.warning)),
                        )
                    })
                    .child(
                        Label::new(warning)
                            .id("mkmacro-delete-warning")
                            .when(unwrap_if, |label| {
                                label
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(warning_color)
                                    .flex_1()
                                    .min_w_0()
                            })
                            .whitespace_normal(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new(if unwrap_if {
                            "mkmacro-unwrap-if-confirm"
                        } else {
                            "mkmacro-delete-confirm"
                        })
                        .label("Confirm")
                        .track_focus(&self.delete_confirm_focus)
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.live(&receipt.mount, window)
                                || !AuthoringConfirmation::current(
                                    &receipt,
                                    view.authoring_confirmation.as_ref(),
                                    &view.mount,
                                    view.selected,
                                )
                            {
                                return;
                            }
                            view.authoring_confirmation = None;
                            match &receipt.action {
                                PendingAction::DeleteMacro => {
                                    view.delete_draft(receipt.selected, window, cx)
                                }
                                PendingAction::UnwrapIf(intent) => {
                                    view.step_table_focus.focus(window, cx);
                                    view.confirm_if_unwrap(intent, window, cx);
                                    cx.notify();
                                }
                            }
                        })),
                    )
                    .child(
                        Button::new(if unwrap_if {
                            "mkmacro-unwrap-if-cancel"
                        } else {
                            "mkmacro-delete-cancel"
                        })
                        .label("Cancel")
                        .track_focus(&self.delete_cancel_focus)
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.live(&dismiss.mount, window)
                                && AuthoringConfirmation::current(
                                    &dismiss,
                                    view.authoring_confirmation.as_ref(),
                                    &view.mount,
                                    view.selected,
                                )
                            {
                                view.cancel_authoring_confirmation(window, cx);
                            }
                        })),
                    ),
            )
            .into_any_element();
        if unwrap_if {
            Some(
                div()
                    .id("mkmacro-unwrap-if-overlay")
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .items_center()
                    .occlude()
                    .child(panel)
                    .into_any_element(),
            )
        } else {
            Some(panel)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AuthoringConfirmation, PendingAction, utility_mount::MountOwner};
    use std::sync::Arc;

    #[test]
    fn mkmacro_delete_confirmation_rejects_cancelled_reopened_moved_or_reselected_drafts() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let first = Arc::new(AuthoringConfirmation {
            action: PendingAction::DeleteMacro,
            selected: 41,
            mount: mount.clone(),
        });
        let reopened = Arc::new(AuthoringConfirmation {
            action: PendingAction::DeleteMacro,
            selected: 41,
            mount: mount.clone(),
        });
        assert!(AuthoringConfirmation::current(
            &first,
            Some(&first),
            &mount,
            Some(41)
        ));
        assert!(!AuthoringConfirmation::current(
            &first,
            None,
            &mount,
            Some(41)
        ));
        assert!(!AuthoringConfirmation::current(
            &first,
            Some(&reopened),
            &mount,
            Some(41)
        ));
        assert!(!AuthoringConfirmation::current(
            &first,
            Some(&first),
            &mount,
            Some(42)
        ));
        let destination = owner.attach();
        assert!(!AuthoringConfirmation::current(
            &first,
            Some(&first),
            &destination,
            Some(41)
        ));
    }
}
