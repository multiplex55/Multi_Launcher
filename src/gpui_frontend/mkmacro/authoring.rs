use super::*;
use multi_launcher::mkmacro::editor_mutation::{delete_macro, duplicate_macro};

pub(super) struct DeleteConfirmation {
    selected: u64,
    mount: utility_mount::MountReceipt,
}

impl DeleteConfirmation {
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
    pub(super) fn cycle_delete_focus(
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
            && self.delete_confirmation.is_none()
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
            self.delete_confirmation = Some(Arc::new(DeleteConfirmation {
                selected: id,
                mount: self.mount.clone(),
            }));
            self.delete_cancel_focus.focus(window, cx);
            cx.notify();
        } else {
            self.delete_draft(id, window, cx);
        }
    }

    fn delete_draft(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(id)
            || !self.authoring_unblocked(cx)
            || self.preserves_numeric_text(cx)
        {
            return;
        }
        if let Some(next) = delete_macro(&mut self.draft, id) {
            self.status = None;
            self.select(next, window, cx);
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn cancel_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_confirmation = None;
        self.delete_trigger_focus.focus(window, cx);
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn delete_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let receipt = self.delete_confirmation.clone()?;
        let dismiss = receipt.clone();
        Some(
            div()
                .id("mkmacro-delete-confirmation")
                .role(Role::Group)
                .aria_label("Confirm destructive action")
                .absolute()
                .right_2()
                .bottom(px(94.))
                .w(px(330.))
                .max_w_full()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .flex()
                .flex_col()
                .gap_2()
                .child(Label::new("Confirm destructive action").id("mkmacro-delete-title"))
                .child(Label::new("Delete macro").id("mkmacro-delete-description"))
                .child(Label::new("This action cannot be undone.").id("mkmacro-delete-warning"))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("mkmacro-delete-confirm")
                                .label("Confirm")
                                .track_focus(&self.delete_confirm_focus)
                                .tab_stop(true)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !view.live(&receipt.mount, window)
                                        || !DeleteConfirmation::current(
                                            &receipt,
                                            view.delete_confirmation.as_ref(),
                                            &view.mount,
                                            view.selected,
                                        )
                                    {
                                        return;
                                    }
                                    view.delete_confirmation = None;
                                    view.delete_draft(receipt.selected, window, cx);
                                })),
                        )
                        .child(
                            Button::new("mkmacro-delete-cancel")
                                .label("Cancel")
                                .track_focus(&self.delete_cancel_focus)
                                .tab_stop(true)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.live(&dismiss.mount, window)
                                        && DeleteConfirmation::current(
                                            &dismiss,
                                            view.delete_confirmation.as_ref(),
                                            &view.mount,
                                            view.selected,
                                        )
                                    {
                                        view.cancel_delete(window, cx);
                                    }
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DeleteConfirmation, utility_mount::MountOwner};
    use std::sync::Arc;

    #[test]
    fn mkmacro_delete_confirmation_rejects_cancelled_reopened_moved_or_reselected_drafts() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let first = Arc::new(DeleteConfirmation {
            selected: 41,
            mount: mount.clone(),
        });
        let reopened = Arc::new(DeleteConfirmation {
            selected: 41,
            mount: mount.clone(),
        });
        assert!(DeleteConfirmation::current(
            &first,
            Some(&first),
            &mount,
            Some(41)
        ));
        assert!(!DeleteConfirmation::current(&first, None, &mount, Some(41)));
        assert!(!DeleteConfirmation::current(
            &first,
            Some(&reopened),
            &mount,
            Some(41)
        ));
        assert!(!DeleteConfirmation::current(
            &first,
            Some(&first),
            &mount,
            Some(42)
        ));
        let destination = owner.attach();
        assert!(!DeleteConfirmation::current(
            &first,
            Some(&first),
            &destination,
            Some(41)
        ));
    }
}
