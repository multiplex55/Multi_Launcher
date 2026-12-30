//! Direct choices share the form's existing Jump scope. Focusing an option
//! leaves the draft and the reviewed search snapshot untouched.
use super::*;
use gpui_kit::base::Selectable as _;

#[derive(Clone, Copy)]
pub(super) enum ChoiceGroup {
    Pattern,
    Replacement,
    Sort,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Pattern(SearchPatternMode),
    Replacement(ReplacementMode),
    Sort(FileSort),
}

impl ChoiceGroup {
    fn options(self) -> (&'static str, u64, [(&'static str, &'static str, Choice); 2]) {
        match self {
            Self::Pattern => (
                "Search mode",
                5,
                [
                    (
                        "pattern-mode/literal",
                        "Literal",
                        Choice::Pattern(SearchPatternMode::Literal),
                    ),
                    (
                        "pattern-mode/rust-regex",
                        "Rust regex",
                        Choice::Pattern(SearchPatternMode::RustRegex),
                    ),
                ],
            ),
            Self::Replacement => (
                "Replacement mode",
                9,
                [
                    (
                        "replacement-mode/literal",
                        "Literal replacement",
                        Choice::Replacement(ReplacementMode::Literal),
                    ),
                    (
                        "replacement-mode/rust-captures",
                        "Rust capture substitution",
                        Choice::Replacement(ReplacementMode::RustRegexCaptures),
                    ),
                ],
            ),
            Self::Sort => (
                "Sort files",
                21,
                [
                    ("file-sort/path", "Path order", Choice::Sort(FileSort::Path)),
                    (
                        "file-sort/match-count",
                        "Match count",
                        Choice::Sort(FileSort::MatchCount),
                    ),
                ],
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ChoiceReceipt {
    mount: MountIdentity,
    revision: u64,
    selected: Choice,
    results: Option<(SearchGeneration, u64)>,
}

impl ChoiceReceipt {
    fn accepts(self, current: Self, requested: Choice) -> bool {
        self == current
            && std::mem::discriminant(&requested) == std::mem::discriminant(&self.selected)
            && requested != self.selected
            && (!matches!(requested, Choice::Sort(_)) || self.results.is_some())
    }
}

impl SearchReplaceView {
    fn choice_receipt(&self, group: ChoiceGroup) -> ChoiceReceipt {
        let selected = match group {
            ChoiceGroup::Pattern => Choice::Pattern(if self.scope.regex {
                SearchPatternMode::RustRegex
            } else {
                SearchPatternMode::Literal
            }),
            ChoiceGroup::Replacement => Choice::Replacement(if self.replacement_captures {
                ReplacementMode::RustRegexCaptures
            } else {
                ReplacementMode::Literal
            }),
            ChoiceGroup::Sort => Choice::Sort(self.file_sort),
        };
        ChoiceReceipt {
            mount: self.mount,
            revision: self.revision,
            selected,
            results: self
                .review
                .as_ref()
                .map(|review| (review.result.generation(), self.file_view_revision)),
        }
    }

    pub(super) fn choice_row(&self, group: ChoiceGroup, cx: &mut Context<Self>) -> AnyElement {
        let (title, order, options) = group.options();
        let issued = self.choice_receipt(group);
        let mut row = div()
            .id(("replace-choice-group", order as usize))
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .role(Role::Group)
            .aria_label(title)
            .child(Label::new(title));
        for (index, (name, label, choice)) in options.into_iter().enumerate() {
            let button = Button::new(name)
                .label(label)
                .tab_stop(true)
                .selected(issued.selected == choice)
                .disabled(self.host_close_blocked())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.current(issued.mount)
                        || view.host_close_blocked()
                        || !view.is_mounted_in(window.window_handle().window_id(), view.popout)
                        || !issued.accepts(view.choice_receipt(group), choice)
                    {
                        return;
                    }
                    match choice {
                        Choice::Pattern(mode) => {
                            view.scope.regex = mode == SearchPatternMode::RustRegex;
                            view.invalidate("Search mode changed. Run Search to refresh.");
                            cx.notify();
                        }
                        Choice::Replacement(mode) => {
                            view.replacement_captures = mode == ReplacementMode::RustRegexCaptures;
                            view.request_preview(cx);
                        }
                        Choice::Sort(sort) => {
                            view.file_sort = sort;
                            view.file_view_revision = view.file_view_revision.wrapping_add(1);
                            view.files_scroll.scroll_to_item(0, ScrollStrategy::Top);
                            cx.notify();
                        }
                    }
                }));
            row = row.child(
                self.jump
                    .selectable(button, name, label, order + index as u64, cx),
            );
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn direct_choices_have_distinct_jump_targets_and_no_reselection_effect() {
        let mut names = HashSet::new();
        let mut orders = HashSet::new();
        for group in [
            ChoiceGroup::Pattern,
            ChoiceGroup::Replacement,
            ChoiceGroup::Sort,
        ] {
            let (_, order, options) = group.options();
            for (index, (name, _, selected)) in options.into_iter().enumerate() {
                assert!(names.insert(name));
                assert!(orders.insert(order + index as u64));
                let issued = ChoiceReceipt {
                    mount: MountIdentity {
                        generation: 1,
                        session_epoch: 2,
                    },
                    revision: 3,
                    selected,
                    results: Some((SearchGeneration(4), 5)),
                };
                let requested = options[1 - index].2;
                assert!(!issued.accepts(issued, selected));
                assert!(issued.accepts(issued, requested));
                let other_group = match group {
                    ChoiceGroup::Pattern => ChoiceGroup::Replacement,
                    _ => ChoiceGroup::Pattern,
                };
                assert!(!issued.accepts(issued, other_group.options().2[0].2));
                let mut changed = issued;
                changed.mount.generation += 1;
                assert!(!issued.accepts(changed, requested));
                assert!(!issued.accepts(
                    ChoiceReceipt {
                        revision: 6,
                        ..issued
                    },
                    requested
                ));
                assert!(!issued.accepts(
                    ChoiceReceipt {
                        results: Some((SearchGeneration(4), 6)),
                        ..issued
                    },
                    requested
                ));
                assert!(!issued.accepts(
                    ChoiceReceipt {
                        results: Some((SearchGeneration(5), 5)),
                        ..issued
                    },
                    requested
                ));
                let empty = ChoiceReceipt {
                    results: None,
                    ..issued
                };
                assert_eq!(
                    empty.accepts(empty, requested),
                    !matches!(group, ChoiceGroup::Sort)
                );
            }
        }
    }
}
