//! File effects produced by a Diff view and applied by its workspace owner.
use crate::diff::model::{DiffSide, TextViewModel};
use crate::diff::text_file::TextSourceRevision;

pub(super) enum ViewEffect {
    SaveText(TextSaveRequest),
    CopyHunk(HunkCopyRequest),
    Export(super::export::ExportRequest),
    SetTextRules(crate::diff::text_compare::TextComparisonRules),
    OpenTextRules,
    ResolveTextConflict { side: DiffSide, reload: bool },
}

#[derive(Clone, Copy)]
pub(super) struct TextSaveRequest {
    side: DiffSide,
    source: TextSourceRevision,
}

impl TextSaveRequest {
    pub(super) fn capture(model: &TextViewModel, side: DiffSide) -> Self {
        let document = match side {
            DiffSide::Left => &model.left,
            DiffSide::Right => &model.right,
        };
        Self {
            side,
            source: TextSourceRevision::capture(document),
        }
    }

    pub(super) fn apply(self, model: &mut TextViewModel, picker: PickerOwner) -> bool {
        if !self.matches(model) {
            return false;
        }
        super::text_view::save_side_in_host(model, self.side, picker)
    }

    fn matches(self, model: &TextViewModel) -> bool {
        Self::capture(model, self.side).source == self.source
    }

    pub(super) fn targets_side(self, side: DiffSide) -> bool {
        self.side == side
    }
}

#[derive(Clone, Copy)]
pub(super) struct HunkCopyRequest {
    from: DiffSide,
    row: Option<usize>,
    left: TextSourceRevision,
    right: TextSourceRevision,
    rules_revision: u64,
    annotation_revision: u64,
}

impl HunkCopyRequest {
    pub(super) fn capture(model: &TextViewModel, from: DiffSide) -> Self {
        Self {
            from,
            row: model.current_row,
            left: TextSourceRevision::capture(&model.left),
            right: TextSourceRevision::capture(&model.right),
            rules_revision: model.rules.revision,
            annotation_revision: model.annotation_revision,
        }
    }

    pub(super) fn apply(self, model: &mut TextViewModel) {
        if !self.matches(model) {
            return;
        }
        super::text_view::apply_hunk_copy(model, self.from, self.row);
    }

    fn matches(self, model: &TextViewModel) -> bool {
        self.left == TextSourceRevision::capture(&model.left)
            && self.right == TextSourceRevision::capture(&model.right)
            && self.rules_revision == model.rules.revision
            && self.annotation_revision == model.annotation_revision
    }
}

#[derive(Clone, Copy)]
pub(super) enum PickerOwner {
    Legacy,
    Hosted(Option<usize>),
}

impl PickerOwner {
    pub(super) fn dialog(self) -> Result<rfd::FileDialog, &'static str> {
        let dialog = rfd::FileDialog::new();
        #[cfg(windows)]
        if let Self::Hosted(hwnd) = self {
            let hwnd = hwnd
                .and_then(|hwnd| std::num::NonZeroIsize::new(hwnd as isize))
                .ok_or("Diff cannot verify its file picker window. Focus Diff and try again.")?;
            return Ok(dialog.set_parent(&crate::gui::add_action_dialog::NativeDialogParent(hwnd)));
        }
        #[cfg(not(windows))]
        let _ = self;
        Ok(dialog)
    }
}
