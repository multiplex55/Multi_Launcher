//! Actions on the committed text pair. The input entities keep their own
//! undo histories when the comparison changes direction.
use super::*;

#[derive(Clone, Copy)]
enum Action {
    Rules,
    Recompare,
    Swap,
    Reload,
}

fn can_swap(view: &DomainView) -> bool {
    matches!(view, DomainView::TextCompare(state) if state.relative_path.is_none())
}

impl Comparison {
    fn swap_text(&mut self, id: u64) -> TextNavigationTarget {
        self.model.swap_sides();
        self.lines.swap(0, 1);
        if let Some(watch) = &mut self.watch {
            watch.swap_sides();
        }
        self.viewport.invalidate();
        self.projection.borrow_mut().take();
        TextNavigationTarget {
            id,
            sources: [self.model.left.source_id(), self.model.right.source_id()],
            revisions: [self.model.left.revision, self.model.right.revision],
        }
    }
}

impl DiffView {
    pub(super) fn render_comparison_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(target) = self.text_control_target() else {
            return Vec::new();
        };
        let item = &self.comparisons[&target.id];
        let mount = self.mount;
        let blocked = self.action_blocked(cx);
        [
            ("Recompare", Action::Recompare, true),
            ("Text Rules", Action::Rules, true),
            (
                "Swap Sides",
                Action::Swap,
                can_swap(&self.workspace.current_view.view),
            ),
            (
                "Reload Files",
                Action::Reload,
                item.watch.is_some() && !item.model.has_dirty(),
            ),
        ]
        .into_iter()
        .map(|(label, action, available)| {
            Button::new(format!("diff-comparison-{label}"))
                .small()
                .label(label)
                .tab_stop(true)
                .disabled(blocked || !available)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !available
                        || !view.callback_current(mount, window, cx)
                        || view.action_blocked(cx)
                        || view.text_control_target() != Some(target)
                    {
                        return;
                    }
                    let mut next = target;
                    match action {
                        Action::Rules => {
                            view.edit_text_rules(mount, target, window, cx);
                            return;
                        }
                        Action::Reload => {
                            if !view.dirty() {
                                view.start_text_watch(
                                    target.id,
                                    text_watch::WatchAction::Reload,
                                    cx,
                                );
                            }
                            return;
                        }
                        Action::Swap => {
                            // A folder child also needs its parent's roots, scan and
                            // review authority swapped together.
                            if !can_swap(&view.workspace.current_view.view) {
                                return;
                            }
                            let Some(item) = view.comparisons.get_mut(&target.id) else {
                                return;
                            };
                            if let Err(error) = view.workspace.swap_sides() {
                                view.error = Some(error);
                                cx.notify();
                                return;
                            }
                            next = item.swap_text(target.id);
                            if item.model.origin == TextCompareOrigin::Memory {
                                view.inputs.swap(0, 1);
                            } else {
                                view.paths.swap(0, 1);
                                view.path_draft_revision = view.path_draft_revision.wrapping_add(1);
                            }
                            if view.find.target == Some(target) {
                                view.find.target = Some(next);
                            }
                            view.discard = None;
                        }
                        Action::Recompare => {
                            let Some(item) = view.comparisons.get_mut(&target.id) else {
                                return;
                            };
                            item.model.recompare();
                            item.projection.borrow_mut().take();
                        }
                    }
                    view.error = None;
                    view.poll_text_comparison(next, cx);
                    cx.notify();
                }))
                .into_any_element()
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn swapping_text_keeps_dirty_history_and_utf8_indexes_on_the_same_document() {
        let mut model =
            TextViewModel::new_memory("é\nx".into(), "abc".into(), &Default::default()).unwrap();
        model.left.replace_source("edited\nλ".into()).unwrap();
        let mut item = Comparison::new(model, Default::default());
        let source = item.model.left.source_id();
        let next = item.swap_text(9);
        assert_eq!(next.sources[1], source);
        assert!(item.model.right.is_dirty() && item.model.right.can_undo());
        assert_eq!(&item.model.right.source()[item.lines[1][1].clone()], "λ");
        assert_eq!(item.swap_text(9).sources[0], source);
    }
}
