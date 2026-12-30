//! Source-line annotations and manual alignment for the active comparison.
use super::*;
use multi_launcher::diff::{
    model::{PendingTextAlignment, SourceLineSelection},
    text_compare::{ManualTextAlignment, line_is_ignored},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Receipt {
    rules: u64,
    annotations: u64,
    selection: Option<SourceLineSelection>,
    pending: Option<PendingTextAlignment>,
}

impl Receipt {
    fn capture(model: &TextViewModel) -> Self {
        Self {
            rules: model.rules.revision,
            annotations: model.annotation_revision,
            selection: model.source_line_selection,
            pending: model.pending_alignment,
        }
    }

    fn matches(self, model: &TextViewModel) -> bool {
        model.comparison_is_fresh() && self == Self::capture(model)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Ignore,
    Restore,
    Clear,
    Begin,
    Complete,
    Cancel,
    RevealPending,
    Reveal(ManualTextAlignment),
    Remove(ManualTextAlignment),
}

#[derive(Clone)]
pub(super) struct Menu {
    receipt: Receipt,
    selected: bool,
    selected_ignored: bool,
    endpoint_available: bool,
    has_ignored: bool,
    anchors: Vec<ManualTextAlignment>,
}

impl Menu {
    pub(super) fn capture(model: &TextViewModel) -> Self {
        let selected = model.has_fresh_source_selection();
        let selection = model.source_line_selection.filter(|_| selected);
        let ranges = |side| match side {
            DiffSide::Left => model.left.ignored_line_ranges(),
            DiffSide::Right => model.right.ignored_line_ranges(),
        };
        let selected_ignored = selection.is_some_and(|s| {
            ranges(s.side)
                .iter()
                .any(|r| r.start < s.end && s.start < r.end)
        });
        let endpoint_available =
            selection.is_some_and(|s| !line_is_ignored(ranges(s.side), s.focus_line));
        Self {
            receipt: Receipt::capture(model),
            selected,
            selected_ignored,
            endpoint_available,
            has_ignored: !model.left.ignored_line_ranges().is_empty()
                || !model.right.ignored_line_ranges().is_empty(),
            anchors: model.manual_alignments.clone(),
        }
    }
}

pub(super) fn append_menu(
    mut menu: PopupMenu,
    snapshot: &Menu,
    owner: WeakEntity<DiffView>,
    mount: MountIdentity,
    target: TextNavigationTarget,
) -> PopupMenu {
    let item = |label: SharedString, action, enabled| {
        menu_item(
            label,
            super::Action::Annotation(action, snapshot.receipt),
            None,
            enabled,
            owner.clone(),
            mount,
            target,
        )
    };
    menu = menu.item(PopupMenuItem::separator());
    menu = menu.item(PopupMenuItem::label("Ignored lines"));
    for (label, action, enabled) in [
        ("Ignore selected lines", Action::Ignore, snapshot.selected),
        (
            "Restore selected ignored lines",
            Action::Restore,
            snapshot.selected_ignored,
        ),
        ("Clear ignored ranges", Action::Clear, snapshot.has_ignored),
    ] {
        menu = menu.item(item(label.into(), action, enabled));
    }
    menu = menu.item(PopupMenuItem::separator());
    menu = menu.item(PopupMenuItem::label("Manual alignment"));
    if let Some(pending) = snapshot.receipt.pending {
        let side = match pending.side {
            DiffSide::Left => "Left",
            DiffSide::Right => "Right",
        };
        menu = menu.item(PopupMenuItem::label(SharedString::from(format!(
            "Started at {side} line {}",
            pending.source_line + 1,
        ))));
        let opposite = snapshot
            .receipt
            .selection
            .is_some_and(|s| s.side != pending.side);
        for (label, action, enabled) in [
            ("Reveal alignment origin", Action::RevealPending, true),
            (
                "Confirm alignment from selected line",
                Action::Complete,
                snapshot.endpoint_available && opposite,
            ),
            ("Cancel alignment", Action::Cancel, true),
        ] {
            menu = menu.item(item(label.into(), action, enabled));
        }
    } else {
        menu = menu.item(item(
            "Align from selected line".into(),
            Action::Begin,
            snapshot.endpoint_available,
        ));
    }
    if !snapshot.anchors.is_empty() {
        menu = menu.item(PopupMenuItem::separator());
        menu = menu.item(PopupMenuItem::label("Accepted alignments"));
        for &anchor in &snapshot.anchors {
            let label = format!(
                "Left {} ↔ Right {}",
                anchor.left_line + 1,
                anchor.right_line + 1
            );
            menu = menu.item(item(
                format!("Reveal {label}").into(),
                Action::Reveal(anchor),
                true,
            ));
            menu = menu.item(item(
                format!("Remove {label}").into(),
                Action::Remove(anchor),
                true,
            ));
        }
    }
    menu
}

/// Returns whether a new comparison must be polled. A menu can outlive its
/// selection, rules or annotations, so its receipt is checked before any action.
pub(super) fn apply(comparison: &mut Comparison, receipt: Receipt, action: Action) -> bool {
    let model = &mut comparison.model;
    if !receipt.matches(model) {
        return false;
    }
    let revision = model.annotation_revision;
    let mut reveal = false;
    let (result, success) = match action {
        Action::Ignore => (
            model.ignore_selected_lines(),
            Some("Selected lines ignored."),
        ),
        Action::Restore => (
            model.restore_selected_ignored_lines(),
            Some("Selected lines restored."),
        ),
        Action::Clear => {
            let changed = model.clear_ignored_ranges();
            (Ok(()), changed.then_some("Ignored ranges cleared."))
        }
        Action::Begin => (
            model.begin_manual_alignment_from_selection(),
            Some("Select a line on the other side to confirm alignment."),
        ),
        Action::Complete => (
            model.complete_manual_alignment_from_selection().map(|_| ()),
            Some("Alignment accepted."),
        ),
        Action::Cancel => {
            let cancelled = model.cancel_manual_alignment();
            (Ok(()), cancelled.then_some("Alignment cancelled."))
        }
        Action::RevealPending => {
            reveal = true;
            (model.reveal_pending_manual_alignment_origin(), None)
        }
        Action::Reveal(anchor) => {
            reveal = true;
            (model.reveal_manual_alignment(anchor), None)
        }
        Action::Remove(anchor) => {
            let removed = model.remove_manual_alignment(anchor);
            (Ok(()), removed.then_some("Alignment removed."))
        }
    };
    match result {
        Ok(()) => {
            if let Some(message) = success {
                model.annotation_notice = Some(if matches!(action, Action::Ignore) {
                    model
                        .alignment_error
                        .clone()
                        .unwrap_or_else(|| message.into())
                } else {
                    message.into()
                });
            }
        }
        Err(error) => {
            model.annotation_notice = Some(error.clone());
            if matches!(
                action,
                Action::Begin | Action::Complete | Action::RevealPending | Action::Reveal(_)
            ) {
                model.alignment_error = Some(error);
            }
            reveal = false;
        }
    }
    let compare = model.annotation_revision != revision && model.recalculating;
    if reveal {
        comparison.reveal_requested_row();
    }
    compare
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(comparison: &mut Comparison) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while comparison.model.recalculating {
            assert!(
                std::time::Instant::now() < deadline,
                "comparison did not settle"
            );
            std::thread::sleep(Duration::from_millis(5));
            comparison.model.poll();
        }
        assert!(
            comparison.model.comparison_is_fresh(),
            "{:?}",
            comparison.model.comparison_error
        );
    }

    fn fixture() -> Comparison {
        let settings = DiffConfigV1::default();
        let model = TextViewModel::new_memory(
            "first\nleft\nlast\n".into(),
            "first\nright\nlast\n".into(),
            &settings,
        )
        .unwrap();
        let mut comparison = Comparison::new(model, settings);
        settle(&mut comparison);
        comparison
    }

    fn run(comparison: &mut Comparison, action: Action) -> bool {
        let receipt = Receipt::capture(&comparison.model);
        apply(comparison, receipt, action)
    }

    #[::core::prelude::v1::test]
    fn annotation_receipts_reject_changed_selection_and_preserve_source() {
        let mut comparison = fixture();
        assert!(
            comparison
                .model
                .select_source_line(DiffSide::Left, 1, false)
        );
        let old = Receipt::capture(&comparison.model);
        assert!(
            comparison
                .model
                .select_source_line(DiffSide::Right, 1, false)
        );
        assert!(!apply(&mut comparison, old, Action::Ignore));
        assert!(comparison.model.right.ignored_line_ranges().is_empty());

        assert!(run(&mut comparison, Action::Ignore));
        settle(&mut comparison);
        assert_eq!(comparison.model.right.ignored_line_ranges().len(), 1);
        assert!(run(&mut comparison, Action::Restore));
        settle(&mut comparison);
        assert!(comparison.model.right.ignored_line_ranges().is_empty());
        assert_eq!(comparison.model.right.source(), "first\nright\nlast\n");
    }

    #[::core::prelude::v1::test]
    fn alignment_requires_opposite_current_endpoints_and_can_be_revealed_and_removed() {
        let mut comparison = fixture();
        assert!(
            comparison
                .model
                .select_source_line(DiffSide::Left, 1, false)
        );
        assert!(!run(&mut comparison, Action::Begin));
        assert!(comparison.model.pending_alignment.is_some());
        assert!(!run(&mut comparison, Action::Complete));
        assert!(comparison.model.manual_alignments.is_empty());
        assert!(
            comparison
                .model
                .select_source_line(DiffSide::Right, 1, false)
        );
        assert!(run(&mut comparison, Action::Complete));
        let anchor = ManualTextAlignment {
            left_line: 1,
            right_line: 1,
        };
        assert_eq!(comparison.model.manual_alignments, vec![anchor]);
        settle(&mut comparison);
        assert!(!run(&mut comparison, Action::Reveal(anchor)));
        assert!(run(&mut comparison, Action::Remove(anchor)));
        settle(&mut comparison);
        assert!(comparison.model.manual_alignments.is_empty());
    }

    #[::core::prelude::v1::test]
    fn ignored_ranges_clear_and_pending_alignment_cancels() {
        let mut comparison = fixture();
        assert!(
            comparison
                .model
                .select_source_line(DiffSide::Left, 0, false)
        );
        assert!(!run(&mut comparison, Action::Begin));
        assert!(!run(&mut comparison, Action::Cancel));
        assert!(comparison.model.pending_alignment.is_none());
        assert!(run(&mut comparison, Action::Ignore));
        settle(&mut comparison);
        assert!(run(&mut comparison, Action::Clear));
        settle(&mut comparison);
        assert!(comparison.model.left.ignored_line_ranges().is_empty());
    }
}
