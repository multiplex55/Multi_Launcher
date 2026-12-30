use super::*;
use multi_launcher::diff::text_file::TextSourceRevision;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Decision {
    mount: MountIdentity,
    view: u64,
    sources: [TextSourceRevision; 2],
    saved: [u64; 2],
}

impl Decision {
    fn capture(mount: MountIdentity, view: u64, model: &TextViewModel) -> Option<Self> {
        model.has_dirty().then(|| Self {
            mount,
            view,
            sources: [&model.left, &model.right].map(TextSourceRevision::capture),
            saved: [model.left.saved_revision, model.right.saved_revision],
        })
    }
}

impl DiffView {
    fn dirty_decision(&self) -> Option<Decision> {
        let id = self.current_view_id();
        Decision::capture(self.mount, id, &self.comparisons.get(&id)?.model)
    }

    pub(super) fn dirty(&self) -> bool {
        self.dirty_decision().is_some()
    }

    pub(super) fn render_discard(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let decision = self.dirty_decision()?;
        let confirming = self.discard == Some(decision);
        let disabled = self.action_blocked(cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Label::new(if confirming {
                        "Discard unsaved edits and leave this comparison?"
                    } else {
                        "Unsaved edits. Save or discard before leaving."
                    })
                    .id("diff-dirty-message"),
                )
                .child(
                    Button::new("diff-discard")
                        .small()
                        .tab_stop(true)
                        .label(if confirming {
                            "Confirm discard"
                        } else {
                            "Discard…"
                        })
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.callback_current(decision.mount, window, cx)
                                || view.action_blocked(cx)
                                || view.dirty_decision() != Some(decision)
                                || (view.discard == Some(decision)) != confirming
                            {
                                return;
                            }
                            if confirming {
                                view.discard = None;
                                view.leave_comparison(window, cx);
                                view.focus.focus(window, cx);
                            } else {
                                view.discard = Some(decision);
                            }
                            cx.notify();
                        })),
                )
                .when(confirming, |bar| {
                    bar.child(
                        Button::new("diff-keep-editing")
                            .small()
                            .tab_stop(true)
                            .label("Keep editing")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.callback_current(decision.mount, window, cx)
                                    && view.discard == Some(decision)
                                {
                                    view.discard = None;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn discard_requires_the_reviewed_documents_and_save_state() {
        let mut model =
            TextViewModel::new_memory("a".into(), "b".into(), &Default::default()).unwrap();
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 2,
        };
        assert!(Decision::capture(mount, 3, &model).is_none());
        model.left.replace_source("updated".into()).unwrap();
        let reviewed = Decision::capture(mount, 3, &model).unwrap();
        assert!(Decision::capture(mount, 4, &model) != Some(reviewed));
        assert!(
            Decision::capture(
                MountIdentity {
                    generation: 2,
                    ..mount
                },
                3,
                &model
            ) != Some(reviewed)
        );
        model.right.replace_source("also updated".into()).unwrap();
        let both = Decision::capture(mount, 3, &model).unwrap();
        assert!(both != reviewed);
        model.left.saved_revision = model.left.revision;
        assert!(Decision::capture(mount, 3, &model) != Some(both));
    }
}
