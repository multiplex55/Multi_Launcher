//! Retained section move transactions shared by GPUI Markdown outlines.
use multi_launcher::notes_markdown::{
    MarkdownEditError, MarkdownSection,
    section_move::{
        PreparedSectionMove, SectionPlacement, prepare_section_move, section_move_available,
    },
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct MoveRequest<S> {
    pub(super) stamp: S,
    pub(super) selected: usize,
    pub(super) destination: usize,
    pub(super) placement: SectionPlacement,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReviewId(u64);

#[derive(Clone)]
pub(super) enum Action<S> {
    Prepare(MoveRequest<S>),
    Confirm(MoveRequest<S>, ReviewId),
    Cancel(MoveRequest<S>, ReviewId),
}

/// Sibling destinations index the full canonical heading list.
pub(super) struct SiblingOrder {
    parents: Vec<Option<usize>>,
    ends: Vec<usize>,
}

impl SiblingOrder {
    pub(super) fn new(sections: &[MarkdownSection]) -> Self {
        let ends = sections
            .iter()
            .enumerate()
            .map(|(index, section)| index + section.nested_heading_count + 1)
            .collect::<Vec<_>>();
        let mut parents = vec![None; sections.len()];
        let mut stack = Vec::new();
        for (index, parent) in parents.iter_mut().enumerate() {
            while stack
                .last()
                .is_some_and(|ancestor| ends[*ancestor] <= index)
            {
                stack.pop();
            }
            *parent = stack.last().copied();
            stack.push(index);
        }
        Self { parents, ends }
    }

    pub(super) fn requests<S: Clone>(
        &self,
        selected: Option<usize>,
        stamp: &S,
    ) -> [Option<MoveRequest<S>>; 2] {
        let Some(selected) = selected.filter(|index| *index < self.parents.len()) else {
            return [None, None];
        };
        let parent = self.parents[selected];
        let previous = (0..selected)
            .rev()
            .find(|index| self.parents[*index] == parent);
        let next = self.ends[selected];
        let next = (next < self.parents.len() && self.parents[next] == parent).then_some(next);
        let request = |destination, placement| MoveRequest {
            stamp: stamp.clone(),
            selected,
            destination,
            placement,
        };
        [
            previous.map(|index| request(index, SectionPlacement::Before)),
            next.map(|index| request(index, SectionPlacement::After)),
        ]
    }
}

struct Review<S> {
    id: ReviewId,
    request: MoveRequest<S>,
    prepared: PreparedSectionMove,
}

pub(super) struct Moves<S> {
    review: Option<Review<S>>,
    next_review: u64,
    message: Option<String>,
    availability: Vec<(MoveRequest<S>, bool)>,
    reveal: Option<(S, usize)>,
    drag_hover: Option<MoveRequest<S>>,
}

impl<S> Default for Moves<S> {
    fn default() -> Self {
        Self {
            review: None,
            next_review: 0,
            message: None,
            availability: Vec::new(),
            reveal: None,
            drag_hover: None,
        }
    }
}

impl<S: Clone + Eq> Moves<S> {
    pub(super) fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub(super) fn review(
        &self,
        stamp: &S,
    ) -> Option<(&MoveRequest<S>, ReviewId, &PreparedSectionMove)> {
        self.review
            .as_ref()
            .filter(|review| review.request.stamp == *stamp)
            .map(|review| (&review.request, review.id, &review.prepared))
    }

    pub(super) fn has_review(&self, stamp: &S) -> bool {
        self.review(stamp).is_some()
    }

    pub(super) fn clear(&mut self) {
        self.review = None;
        self.message = None;
        self.availability.clear();
        self.reveal = None;
        self.drag_hover = None;
    }

    pub(super) fn retire_stale(&mut self, stamp: &S) {
        if self
            .reveal
            .as_ref()
            .is_some_and(|(owner, _)| owner != stamp)
        {
            self.reveal = None;
        }
        if self
            .review
            .as_ref()
            .is_some_and(|review| review.request.stamp != *stamp)
        {
            self.review = None;
        }
        self.availability
            .retain(|(request, _)| request.stamp == *stamp);
        if self
            .drag_hover
            .as_ref()
            .is_some_and(|request| request.stamp != *stamp)
        {
            self.drag_hover = None;
        }
    }

    pub(super) fn can_move(&mut self, request: &MoveRequest<S>, source: &str) -> bool {
        if let Some((_, available)) = self
            .availability
            .iter()
            .find(|(cached, _)| cached == request)
        {
            return *available;
        }
        let available = section_move_available(
            source,
            request.selected,
            request.destination,
            request.placement,
        );
        if self.availability.len() == 64 {
            self.availability.remove(0);
        }
        self.availability.push((request.clone(), available));
        available
    }

    pub(super) fn apply_action(
        &mut self,
        current: &S,
        source: &str,
        action: Action<S>,
    ) -> Result<Option<PreparedSectionMove>, MarkdownEditError> {
        self.retire_stale(current);
        match action {
            Action::Prepare(request) if request.stamp == *current && self.review.is_none() => {
                self.message = None;
                self.drag_hover = None;
                let prepared = prepare_section_move(
                    source,
                    request.selected,
                    request.destination,
                    request.placement,
                )?;
                if prepared.anchor_changes.is_empty() {
                    return Ok(Some(prepared));
                }
                self.next_review = self.next_review.wrapping_add(1);
                self.review = Some(Review {
                    id: ReviewId(self.next_review),
                    request,
                    prepared,
                });
                Ok(None)
            }
            Action::Confirm(request, id) if self.review_matches(&request, id) => {
                Ok(self.review.take().map(|review| review.prepared))
            }
            Action::Cancel(request, id) if self.review_matches(&request, id) => {
                self.clear();
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn review_matches(&self, request: &MoveRequest<S>, id: ReviewId) -> bool {
        self.review
            .as_ref()
            .is_some_and(|review| review.id == id && review.request == *request)
    }

    pub(super) fn report_error(&mut self, error: impl std::fmt::Display) {
        self.message = Some(error.to_string());
    }

    pub(super) fn set_drag_hover(&mut self, request: Option<MoveRequest<S>>) -> bool {
        if self.drag_hover == request {
            return false;
        }
        self.drag_hover = request;
        true
    }

    pub(super) fn drag_hover(&self, stamp: &S) -> Option<MoveRequest<S>> {
        self.drag_hover
            .as_ref()
            .filter(|request| request.stamp == *stamp)
            .cloned()
    }

    pub(super) fn record_move(&mut self, stamp: S, heading_start: usize) {
        self.clear();
        self.reveal = Some((stamp, heading_start));
    }

    pub(super) fn take_reveal(&mut self, stamp: &S) -> Option<usize> {
        self.reveal
            .take()
            .and_then(|(owner, start)| (owner == *stamp).then_some(start))
    }

    pub(super) fn reveal_target(&self, stamp: &S) -> Option<usize> {
        self.reveal
            .as_ref()
            .filter(|(owner, _)| owner == stamp)
            .map(|(_, start)| *start)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Moves, SectionPlacement, SiblingOrder};
    use multi_launcher::notes_markdown::sections::analyze_sections;

    #[test]
    fn outline_sibling_requests_use_full_hierarchy_instead_of_displayed_rows() {
        let sections =
            analyze_sections("# A\n\n## One\n\n### Nested\n\n## Two\n\n# B\n\n## Lone\n");
        let order = SiblingOrder::new(&sections);
        let [before, after] = order.requests(Some(1), &1);
        assert!(before.is_none());
        let after = after.unwrap();
        assert_eq!(
            (after.selected, after.destination, after.placement),
            (1, 3, SectionPlacement::After)
        );

        let [before, after] = order.requests(Some(4), &1);
        assert!(after.is_none());
        let before = before.unwrap();
        assert_eq!(
            (before.selected, before.destination, before.placement),
            (4, 0, SectionPlacement::Before)
        );
        assert!(order.requests(Some(2), &1).iter().all(Option::is_none));
        assert!(order.requests(Some(5), &1).iter().all(Option::is_none));
    }

    #[test]
    fn outline_reopened_identical_review_rejects_previous_confirm_and_cancel() {
        let source = "# Same\nfirst\n# Same\nsecond\n";
        let order = SiblingOrder::new(&analyze_sections(source));
        let request = order.requests(Some(1), &1)[0].clone().unwrap();
        let mut moves = Moves::default();
        assert!(
            moves
                .apply_action(&1, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );
        let (_, first, _) = moves.review(&1).unwrap();
        // Duplicate dispatch while review is already open keeps the same receipt.
        assert!(
            moves
                .apply_action(&1, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );
        assert!(moves.review(&1).unwrap().1 == first);
        assert!(
            moves
                .apply_action(&1, source, Action::Cancel(request.clone(), first))
                .unwrap()
                .is_none()
        );
        assert!(moves.review(&1).is_none());

        assert!(
            moves
                .apply_action(&1, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );
        let (_, second, _) = moves.review(&1).unwrap();
        assert!(first != second);
        assert!(
            moves
                .apply_action(&1, source, Action::Confirm(request.clone(), first))
                .unwrap()
                .is_none()
        );
        assert!(
            moves
                .apply_action(&1, source, Action::Cancel(request.clone(), first))
                .unwrap()
                .is_none()
        );
        assert!(
            moves
                .apply_action(&1, source, Action::Confirm(request.clone(), second))
                .unwrap()
                .is_some()
        );
        assert!(
            moves
                .apply_action(&1, source, Action::Confirm(request, second))
                .unwrap()
                .is_none()
        );
    }
}
