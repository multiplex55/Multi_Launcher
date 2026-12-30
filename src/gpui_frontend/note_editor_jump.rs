//! Controls sharing the editor's Jump scope keep their original focus handles.
//! Heading identity follows the canonical source offset, including after filtering.
use super::{TargetKind, find::FindAction};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Control {
    Query,
    Replacement,
    Find(FindAction),
    Width,
    Filter,
    Heading(usize),
}

impl Control {
    pub(super) fn name(self) -> String {
        match self {
            Self::Query => "find/query",
            Self::Replacement => "find/replacement",
            Self::Find(FindAction::Previous) => "find/previous",
            Self::Find(FindAction::Next) => "find/next",
            Self::Find(FindAction::ToggleReplace) => "find/replace-options",
            Self::Find(FindAction::ReplaceCurrent) => "find/replace",
            Self::Find(FindAction::ReplaceAll) => "find/replace-all",
            Self::Find(FindAction::Reveal) => "find/reveal",
            Self::Find(FindAction::Close) => "find/close",
            Self::Width => "outline-width",
            Self::Filter => "outline-filter",
            Self::Heading(start) => return format!("outline-row/{start}"),
        }
        .into()
    }

    pub(super) fn kind(self) -> TargetKind {
        match self {
            Self::Query | Self::Replacement | Self::Width | Self::Filter => TargetKind::TextEntry,
            Self::Find(_) => TargetKind::Button,
            Self::Heading(_) => TargetKind::Selectable,
        }
    }

    pub(super) fn order(self, next: u64) -> u64 {
        // Details and backlinks allocate an arbitrary number of controls before
        // the sidebar. Source and preview retain the last two slots.
        match self {
            Self::Width => u64::MAX / 2,
            Self::Filter => u64::MAX / 2 + 1,
            Self::Heading(start) => u64::MAX / 2 + 2 + start as u64,
            _ => next,
        }
    }
}

impl FindAction {
    pub(super) fn jump_label(self) -> &'static str {
        match self {
            Self::Previous => "Previous match",
            Self::Next => "Next match",
            Self::ToggleReplace => "Replace options",
            Self::ReplaceCurrent => "Replace current match",
            Self::ReplaceAll => "Replace all matches",
            Self::Reveal => "Reveal in Edit",
            Self::Close => "Close Find",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, FindAction, TargetKind};
    use std::collections::HashSet;

    #[test]
    fn note_jump_distinguishes_duplicate_headings_and_both_replace_controls() {
        let controls = [
            Control::Query,
            Control::Find(FindAction::Previous),
            Control::Find(FindAction::Next),
            Control::Find(FindAction::Close),
            Control::Find(FindAction::ToggleReplace),
            Control::Replacement,
            Control::Find(FindAction::ReplaceCurrent),
            Control::Find(FindAction::ReplaceAll),
            Control::Find(FindAction::Reveal),
            Control::Width,
            Control::Filter,
            Control::Heading(0),
            Control::Heading(38),
        ];
        assert_eq!(
            controls
                .map(Control::name)
                .into_iter()
                .collect::<HashSet<_>>()
                .len(),
            controls.len()
        );
        let orders = controls
            .iter()
            .enumerate()
            .map(|(index, control)| control.order(index as u64))
            .collect::<Vec<_>>();
        assert!(orders.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(orders.last().unwrap() < &(u64::MAX - 1));
        assert_eq!(Control::Heading(38).name(), "outline-row/38");
        assert_eq!(Control::Heading(38).kind(), TargetKind::Selectable);
        assert_eq!(
            Control::Find(FindAction::ReplaceCurrent).kind(),
            TargetKind::Button
        );
        for field in [
            Control::Query,
            Control::Replacement,
            Control::Filter,
            Control::Width,
        ] {
            assert_eq!(field.kind(), TargetKind::TextEntry);
        }
    }
}
