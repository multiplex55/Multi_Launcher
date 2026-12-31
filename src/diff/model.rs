use crate::diff::folder_compare::{FolderAlignmentOverride, FolderModel};
use crate::diff::folder_scan::ScanRules;
use crate::diff::settings::{DiffConfigV1, FolderColumnWidthsV1, FolderSortColumn};
use crate::diff::text_compare::{
    self, AlignedDiffRow, CompiledRules, FindMatch, FindScope, IntralineLocation,
    ManualTextAlignment, NavigationDirection, RowProjectionMode, TextComparisonResult,
    TextComparisonRules,
};
use crate::diff::text_file::{LineEdit, SaveIdentity, TextDocument, load_text_file};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
fn id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FolderStatusFilter {
    Identical,
    Differences,
    LeftOnly,
    RightOnly,
    LeftNewer,
    RightNewer,
    Errors,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FolderDisplayFilter {
    #[default]
    All,
    Differences,
    Identical,
    LeftOnly,
    RightOnly,
    LeftNewer,
    RightNewer,
    Errors,
    LeftChanges,
    RightChanges,
    Orphans,
    Changes,
    /// Union of independently selected status categories.
    Combined(BTreeSet<FolderStatusFilter>),
}
impl FolderDisplayFilter {
    pub fn matches(&self, status: crate::diff::folder_compare::FolderStatus) -> bool {
        use crate::diff::folder_compare::FolderStatus as S;
        use FolderDisplayFilter as F;
        use FolderStatusFilter as C;
        let criterion = |c: &C| match c {
            C::Identical => status == S::Identical,
            C::Differences => status.is_different(),
            C::LeftOnly => status == S::LeftOnly,
            C::RightOnly => status == S::RightOnly,
            C::LeftNewer => status == S::LeftNewer,
            C::RightNewer => status == S::RightNewer,
            C::Errors => matches!(status, S::Unreadable | S::Error),
        };
        match self {
            F::All => true,
            F::Differences | F::Changes => status.is_different(),
            F::Identical => status == S::Identical,
            F::LeftOnly => status == S::LeftOnly,
            F::RightOnly => status == S::RightOnly,
            F::LeftNewer => status == S::LeftNewer,
            F::RightNewer => status == S::RightNewer,
            F::Errors => matches!(status, S::Unreadable | S::Error),
            F::LeftChanges => matches!(status, S::LeftOnly | S::LeftNewer),
            F::RightChanges => matches!(status, S::RightOnly | S::RightNewer),
            F::Orphans => matches!(status, S::LeftOnly | S::RightOnly),
            F::Combined(criteria) => criteria.is_empty() || criteria.iter().any(criterion),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderSortState {
    pub column: FolderSortColumn,
    pub descending: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContentComparisonMode {
    Metadata,
    #[default]
    OnDemand,
    Always,
}

/// Complete, editable folder comparison configuration.  This is deliberately
/// separate from the fields which produced the current model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRulesDraft {
    pub compare_file_size: bool,
    pub compare_modified_timestamps: bool,
    /// Text is retained while editing so NaN, infinity and negative input can
    /// be reported without ever entering the applied configuration.
    pub timestamp_tolerance_seconds: String,
    pub content_comparison: ContentComparisonMode,
    pub use_text_compare_rules: bool,
    pub text_rules: TextComparisonRules,
    pub include_rules: String,
    pub exclude_rules: String,
}

impl Default for FolderRulesDraft {
    fn default() -> Self {
        Self {
            compare_file_size: true,
            compare_modified_timestamps: true,
            timestamp_tolerance_seconds: "2".into(),
            content_comparison: ContentComparisonMode::default(),
            use_text_compare_rules: true,
            text_rules: TextComparisonRules::default(),
            include_rules: String::new(),
            exclude_rules: String::new(),
        }
    }
}

impl FolderRulesDraft {
    fn lines(value: &str) -> Vec<String> {
        value
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn validated_scan_rules(&self) -> Result<ScanRules, String> {
        ScanRules::validated(
            Self::lines(&self.include_rules),
            Self::lines(&self.exclude_rules),
        )
    }

    pub fn validated_tolerance(&self) -> Result<Duration, String> {
        const MAX_SECONDS: f64 = 86_400.0;
        let value: f64 = self
            .timestamp_tolerance_seconds
            .trim()
            .parse()
            .map_err(|_| "Timestamp tolerance must be a number".to_owned())?;
        if !value.is_finite() {
            return Err("Timestamp tolerance must be finite".into());
        }
        if value < 0.0 {
            return Err("Timestamp tolerance cannot be negative".into());
        }
        if value > MAX_SECONDS {
            return Err("Timestamp tolerance cannot exceed 24 hours".into());
        }
        Ok(Duration::from_secs_f64(value))
    }

    pub fn validate(&self) -> Result<(ScanRules, Duration), String> {
        Ok((self.validated_scan_rules()?, self.validated_tolerance()?))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FolderCompareState {
    pub left_root: PathBuf,
    pub right_root: PathBuf,
    pub model: FolderModel,
    pub selected_paths: BTreeSet<PathBuf>,
    pub primary_selection: Option<PathBuf>,
    pub expanded_nodes: BTreeSet<PathBuf>,
    pub scroll_anchor: Option<PathBuf>,
    pub display_filter: FolderDisplayFilter,
    pub path_filter: String,
    pub sort: FolderSortState,
    pub column_widths: FolderColumnWidthsV1,
    /// Rules that produced `model`; drafts never mutate these implicitly.
    pub applied_scan_rules: ScanRules,
    pub draft_rules: FolderRulesDraft,
    /// Rules used by asynchronous content refinement of text file pairs.
    pub text_rules: TextComparisonRules,
    pub content_comparison: ContentComparisonMode,
    pub timestamp_tolerance: Duration,
    pub compare_file_size: bool,
    pub compare_modified_timestamps: bool,
    pub use_text_compare_rules: bool,
    pub left_scan_complete: bool,
    pub right_scan_complete: bool,
    /// Children changed by an editor and awaiting a targeted metadata refresh.
    pub stale_paths: BTreeSet<PathBuf>,
    pub alignment_overrides: Vec<FolderAlignmentOverride>,
    /// First endpoint selected by the two-step `Align With…` interaction.
    pub pending_alignment: Option<(bool, PathBuf)>,
}
impl Default for FolderCompareState {
    fn default() -> Self {
        Self {
            left_root: PathBuf::new(),
            right_root: PathBuf::new(),
            model: FolderModel::default(),
            selected_paths: BTreeSet::new(),
            primary_selection: None,
            expanded_nodes: BTreeSet::new(),
            scroll_anchor: None,
            display_filter: FolderDisplayFilter::All,
            path_filter: String::new(),
            sort: FolderSortState {
                column: FolderSortColumn::Path,
                descending: false,
            },
            column_widths: FolderColumnWidthsV1::default(),
            applied_scan_rules: ScanRules::default(),
            draft_rules: FolderRulesDraft::default(),
            text_rules: TextComparisonRules::default(),
            content_comparison: ContentComparisonMode::default(),
            timestamp_tolerance: Duration::from_secs(2),
            compare_file_size: true,
            compare_modified_timestamps: true,
            use_text_compare_rules: true,
            left_scan_complete: false,
            right_scan_complete: false,
            stale_paths: BTreeSet::new(),
            alignment_overrides: vec![],
            pending_alignment: None,
        }
    }
}

impl FolderCompareState {
    pub fn prepare_rescan(&self, draft: FolderRulesDraft) -> Result<Self, String> {
        let mut next = Self {
            left_root: self.left_root.clone(),
            right_root: self.right_root.clone(),
            selected_paths: self.selected_paths.clone(),
            primary_selection: self.primary_selection.clone(),
            expanded_nodes: self.expanded_nodes.clone(),
            scroll_anchor: self.scroll_anchor.clone(),
            display_filter: self.display_filter.clone(),
            path_filter: self.path_filter.clone(),
            sort: self.sort.clone(),
            column_widths: self.column_widths.clone(),
            alignment_overrides: self.alignment_overrides.clone(),
            draft_rules: draft,
            ..Self::default()
        };
        next.apply_draft()?;
        Ok(next)
    }

    pub(crate) fn entry_policy(&self) -> impl Fn(Option<&super::folder_compare::EntrySide>, Option<&super::folder_compare::EntrySide>) -> (super::folder_compare::FolderStatus, super::folder_compare::FolderStatus) + use<> {
        use super::folder_compare::{EntryKind, FolderStatus, metadata_status};
        let (tolerance, compare_size, compare_timestamps, mode) = (
            self.timestamp_tolerance, self.compare_file_size, self.compare_modified_timestamps, self.content_comparison,
        );
        move |left, right| {
        let status = metadata_status(
            left, right, tolerance, compare_size, compare_timestamps,
        );
        let effective = match mode {
            ContentComparisonMode::Metadata if status == FolderStatus::PendingContentComparison => FolderStatus::Identical,
            ContentComparisonMode::Always if [left, right].into_iter().all(|side| side.is_some_and(|side| {
                side.error.is_none() && side.metadata.as_ref().is_some_and(|meta| meta.kind == EntryKind::File)
            })) => FolderStatus::PendingContentComparison,
            _ => status,
        };
        (status, effective)
        }
    }
    pub fn apply_table_preferences(&mut self, settings: &DiffConfigV1) {
        self.sort = FolderSortState {
            column: settings.folder_sort.column,
            descending: settings.folder_sort.descending,
        };
        self.column_widths = settings.folder_column_widths.validated();
    }
    pub fn validated_draft_scan_rules(&self) -> Result<ScanRules, String> {
        self.draft_rules.validated_scan_rules()
    }

    pub fn validated_draft_tolerance(&self) -> Result<Duration, String> {
        self.draft_rules.validated_tolerance()
    }

    pub fn validate_draft(&self) -> Result<(ScanRules, Duration), String> {
        self.draft_rules.validate()
    }

    pub fn apply_draft(&mut self) -> Result<(), String> {
        let (rules, tolerance) = self.validate_draft()?;
        self.applied_scan_rules = rules;
        self.timestamp_tolerance = tolerance;
        self.content_comparison = self.draft_rules.content_comparison;
        self.text_rules = self.draft_rules.text_rules.clone();
        self.compare_file_size = self.draft_rules.compare_file_size;
        self.compare_modified_timestamps = self.draft_rules.compare_modified_timestamps;
        self.use_text_compare_rules = self.draft_rules.use_text_compare_rules;
        Ok(())
    }

    pub fn rescan_required(&self) -> bool {
        self.validate_draft().is_ok_and(|(rules, tolerance)| {
            rules != self.applied_scan_rules
                || tolerance != self.timestamp_tolerance
                || self.draft_rules.content_comparison != self.content_comparison
                || self.draft_rules.text_rules != self.text_rules
                || self.draft_rules.compare_file_size != self.compare_file_size
                || self.draft_rules.compare_modified_timestamps != self.compare_modified_timestamps
                || self.draft_rules.use_text_compare_rules != self.use_text_compare_rules
        })
    }
}

#[cfg(test)]
mod folder_rule_tests {
    use super::*;
    #[test]
    fn invalid_draft_is_rejected_without_model_or_applied_mutation() {
        let mut state = FolderCompareState::default();
        state.model.revision = 7;
        let applied = state.applied_scan_rules.clone();
        for invalid in ["NaN", "inf", "-1", "86401"] {
            state.draft_rules.timestamp_tolerance_seconds = invalid.into();
            assert!(state.apply_draft().is_err());
            assert_eq!(state.model.revision, 7);
            assert_eq!(state.applied_scan_rules, applied);
        }
        state.draft_rules.timestamp_tolerance_seconds = "2".into();
        state.draft_rules.exclude_rules = "../secret".into();
        assert!(state.apply_draft().is_err());
    }

    #[test]
    fn successful_apply_and_rescan_required_transitions_are_atomic() {
        let mut state = FolderCompareState::default();
        assert!(!state.rescan_required());
        state.draft_rules.exclude_rules = "*.tmp".into();
        assert!(state.rescan_required());
        assert!(state.applied_scan_rules.excludes.is_empty());
        state.apply_draft().unwrap();
        assert_eq!(state.applied_scan_rules.excludes, ["*.tmp"]);
        assert!(!state.rescan_required());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCompareOrigin {
    FileBacked,
    Memory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextCompareState {
    pub left: Option<PathBuf>,
    pub right: Option<PathBuf>,
    pub relative_path: Option<PathBuf>,
    /// `None` paths may denote a missing folder-child side. Origin identifies
    /// memory text explicitly instead of inferring it from absent paths.
    pub origin: TextCompareOrigin,
}
#[derive(Debug, Clone, PartialEq)]
pub struct BinaryCompareState {
    pub left: Option<PathBuf>,
    pub right: Option<PathBuf>,
    pub relative_path: Option<PathBuf>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum DiffView {
    Start,
    TextCompare(TextCompareState),
    BinaryCompare(BinaryCompareState),
    FolderCompare(Box<FolderCompareState>),
}
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedView {
    pub id: u64,
    pub view: DiffView,
}

#[derive(Debug, Clone)]
pub struct DiffWorkspace {
    pub left_visible: String,
    pub right_visible: String,
    pub left_normalized: Option<PathBuf>,
    pub right_normalized: Option<PathBuf>,
    pub workspace_id: u64,
    pub current_view: RetainedView,
    pub navigation_stack: Vec<RetainedView>,
    pub settings: DiffConfigV1,
    pub current_job_generation: u64,
    pub progress: Option<crate::diff::worker::DiffProgress>,
    pub status: Option<String>,
    pub error: Option<String>,
    pub focus_left_requested: bool,
}

impl Default for DiffWorkspace {
    fn default() -> Self {
        Self::new(DiffConfigV1::default())
    }
}
impl DiffWorkspace {
    /// Includes the active comparison and its retained Back navigation chain.
    pub fn retained_views(&self) -> impl Iterator<Item = &RetainedView> {
        std::iter::once(&self.current_view).chain(&self.navigation_stack)
    }

    /// Swap the semantic endpoints of the active comparison.  When a folder
    /// child is open its retained parent is swapped as well, so Back continues
    /// to describe (and reconcile against) the same pair of roots.
    pub fn swap_sides(&mut self) -> Result<(), String> {
        fn swap_view(view: &mut DiffView) {
            match view {
                DiffView::TextCompare(s) => std::mem::swap(&mut s.left, &mut s.right),
                DiffView::BinaryCompare(s) => std::mem::swap(&mut s.left, &mut s.right),
                DiffView::FolderCompare(s) => {
                    std::mem::swap(&mut s.left_root, &mut s.right_root);
                    s.model = Default::default();
                    s.left_scan_complete = false;
                    s.right_scan_complete = false;
                    for a in &mut s.alignment_overrides {
                        std::mem::swap(&mut a.left_relative, &mut a.right_relative);
                    }
                    s.pending_alignment = s.pending_alignment.take().map(|(left, p)| (!left, p));
                }
                DiffView::Start => {}
            }
        }
        if matches!(self.current_view.view, DiffView::Start) {
            return Err("Open a comparison before swapping sides".into());
        }
        swap_view(&mut self.current_view.view);
        if matches!(
            self.current_view.view,
            DiffView::TextCompare(TextCompareState {
                relative_path: Some(_),
                ..
            }) | DiffView::BinaryCompare(BinaryCompareState {
                relative_path: Some(_),
                ..
            })
        ) && let Some(parent) = self.navigation_stack.last_mut()
        {
            swap_view(&mut parent.view);
        }
        std::mem::swap(&mut self.left_visible, &mut self.right_visible);
        std::mem::swap(&mut self.left_normalized, &mut self.right_normalized);
        self.current_job_generation = self.current_job_generation.wrapping_add(1);
        Ok(())
    }
    pub fn new(settings: DiffConfigV1) -> Self {
        Self {
            left_visible: String::new(),
            right_visible: String::new(),
            left_normalized: None,
            right_normalized: None,
            workspace_id: id(),
            current_view: RetainedView {
                id: id(),
                view: DiffView::Start,
            },
            navigation_stack: vec![],
            settings,
            current_job_generation: 0,
            progress: None,
            status: None,
            error: None,
            focus_left_requested: true,
        }
    }
    pub fn open_invocation(
        &mut self,
        left: Option<String>,
        right: Option<String>,
    ) -> Result<(), String> {
        match (left, right) {
            (None, None) => {
                self.focus_left_requested = true;
                Ok(())
            }
            (Some(l), None) => {
                self.left_visible = l.clone();
                self.left_normalized = Some(crate::diff::query::normalize_path(&l));
                self.focus_left_requested = false;
                Ok(())
            }
            (l, r) => self.open_paths(l.unwrap_or_default(), r.unwrap_or_default()),
        }
    }
    pub fn open_paths(&mut self, left: String, right: String) -> Result<(), String> {
        self.left_visible = left;
        self.right_visible = right;
        self.focus_left_requested = false;
        let lp = crate::diff::query::normalize_path(&self.left_visible);
        let rp = crate::diff::query::normalize_path(&self.right_visible);
        self.left_normalized = Some(lp.clone());
        self.right_normalized = Some(rp.clone());
        let view = match classify_paths(&lp, &rp, &self.settings) {
            Ok(view) => view,
            Err(error) => {
                self.error = Some(error.clone());
                return Err(error);
            }
        };
        self.adopt_path_view(view);
        Ok(())
    }

    /// Publish a prepared path comparison without replacing workspace identity.
    pub fn adopt_prepared_paths(&mut self, prepared: PreparedPaths) -> u64 {
        let PreparedPaths { visible: [left, right], normalized: [left_path, right_path], view, .. } = prepared;
        self.left_visible = left;
        self.right_visible = right;
        self.left_normalized = Some(left_path);
        self.right_normalized = Some(right_path);
        self.focus_left_requested = false;
        self.adopt_path_view(view)
    }

    fn adopt_path_view(&mut self, view: DiffView) -> u64 {
        self.navigation_stack.clear();
        self.current_view = RetainedView { id: id(), view };
        self.current_job_generation += 1;
        self.error = None;
        self.status = Some("Comparison ready".into());
        self.current_view.id
    }

    /// Assigns a picker result without starting or disturbing a comparison.
    pub fn assign_selected_path(&mut self, side: DiffSide, selected: Option<PathBuf>) {
        let Some(path) = selected else { return };
        let display = path.as_os_str().to_string_lossy().into_owned();
        match side {
            DiffSide::Left => self.left_visible = display,
            DiffSide::Right => self.right_visible = display,
        }
    }
    /// Opens a folder child; either side may be absent without weakening root validation.
    pub fn push_file_compare(
        &mut self,
        relative_path: PathBuf,
        left: Option<PathBuf>,
        right: Option<PathBuf>,
    ) -> Result<(), String> {
        if left.is_none() && right.is_none() {
            return Err("A folder child must exist on at least one side".into());
        }
        let view = if paths_are_binary(left.as_deref(), right.as_deref()) {
                DiffView::BinaryCompare(BinaryCompareState {
                    left,
                    right,
                    relative_path: Some(relative_path),
                })
            } else {
                DiffView::TextCompare(TextCompareState {
                    left,
                    right,
                    relative_path: Some(relative_path),
                    origin: TextCompareOrigin::FileBacked,
                })
            };
        self.push_child_view(view);
        Ok(())
    }

    fn push_child_view(&mut self, view: DiffView) -> u64 {
        let next = RetainedView { id: id(), view };
        let id = next.id;
        self.navigation_stack.push(std::mem::replace(&mut self.current_view, next));
        id
    }

    pub fn folder_child_source(&self, path: &Path) -> Option<FolderChildSource> {
        use super::folder_compare::{EntryKind, PathKeyPolicy, path_key};
        let DiffView::FolderCompare(state) = &self.current_view.view else { return None };
        let aligned = (!state.alignment_overrides.is_empty())
            .then(|| state.model.with_alignment_overrides(&state.alignment_overrides));
        let entry = match aligned.as_ref() {
            Some(model) => model.entries.values().find(|entry| entry.relative_path == path)?,
            None => state.model.entries.get(&path_key(path, PathKeyPolicy::Platform).ok()?)?,
        };
        let sides = [entry.left.clone(), entry.right.clone()];
        if sides.iter().flatten().any(|side| {
            side.error.is_some() || !side.metadata.as_ref().is_some_and(|meta| meta.kind == EntryKind::File)
        }) || sides.iter().all(Option::is_none) {
            return None;
        }
        Some(FolderChildSource { parent: self.current_view.id, path: entry.relative_path.clone(), sides })
    }

    pub fn adopt_folder_child(&mut self, prepared: PreparedPaths) -> Result<u64, String> {
        let source = prepared.child.ok_or("Expected a prepared folder row.")?;
        if self.folder_child_source(&source.path).as_ref() != Some(&source) {
            return Err("The folder row changed. Select it again.".into());
        }
        Ok(self.push_child_view(prepared.view))
    }

    pub fn adopt_folder_rescan(&mut self, view_id: u64, prepared: PreparedPaths) -> Result<(), String> {
        let (DiffView::FolderCompare(current), DiffView::FolderCompare(refreshed)) =
            (&self.current_view.view, prepared.view) else {
                return Err("The Folder comparison is no longer open.".into());
            };
        if self.current_view.id != view_id
            || (current.left_root.as_path(), current.right_root.as_path())
                != (refreshed.left_root.as_path(), refreshed.right_root.as_path())
        {
            return Err("The Folder comparison changed before rescan completed.".into());
        }
        self.current_view.view = DiffView::FolderCompare(refreshed);
        self.current_job_generation += 1;
        Ok(())
    }
    pub fn back(&mut self) -> bool {
        if let Some(previous) = self.navigation_stack.pop() {
            self.current_view = previous;
            true
        } else {
            false
        }
    }

    /// Validates both sources before publishing a retained comparison and
    /// returns the model owned by that view.
    pub fn open_memory_text(
        &mut self,
        left: String,
        right: String,
    ) -> Result<(u64, TextViewModel), String> {
        let model = TextViewModel::new_memory(left, right, &self.settings)?;
        Ok((self.push_memory_text_compare(), model))
    }

    /// Pushes a new memory comparison while retaining the current view and its
    /// model identity for Back navigation.
    pub fn push_memory_text_compare(&mut self) -> u64 {
        let next = RetainedView {
            id: id(),
            view: DiffView::TextCompare(TextCompareState {
                left: None,
                right: None,
                relative_path: None,
                origin: TextCompareOrigin::Memory,
            }),
        };
        let next_id = next.id;
        let old = std::mem::replace(&mut self.current_view, next);
        self.navigation_stack.push(old);
        self.current_job_generation = self.current_job_generation.wrapping_add(1);
        next_id
    }

    /// Replaces a folder child with the adjacent differing file from the
    /// retained parent's current visible projection. The parent itself is not
    /// rebuilt or popped, so selection, expansion, filters and scan state stay intact.
    pub fn navigate_different_file(&mut self, next: bool) -> Result<bool, String> {
        let current = match &self.current_view.view {
            DiffView::TextCompare(s) => s.relative_path.as_ref(),
            DiffView::BinaryCompare(s) => s.relative_path.as_ref(),
            _ => None,
        }
        .ok_or("Current comparison has no Folder Compare parent")?
        .clone();
        let parent = self
            .navigation_stack
            .last()
            .and_then(|v| match &v.view {
                DiffView::FolderCompare(s) => Some(s),
                _ => None,
            })
            .ok_or("Current comparison has no Folder Compare parent")?;
        let query = parent.path_filter.to_lowercase();
        let mut entries: Vec<_> = parent
            .model
            .with_alignment_overrides(&parent.alignment_overrides)
            .entries
            .into_values()
            .filter(|entry| {
                parent.display_filter.matches(entry.effective_status)
                    && entry.effective_status.is_different()
                    && !matches!(
                        entry.effective_status,
                        crate::diff::folder_compare::FolderStatus::Unreadable
                            | crate::diff::folder_compare::FolderStatus::Error
                    )
                    && (query.is_empty()
                        || entry
                            .relative_path
                            .to_string_lossy()
                            .to_lowercase()
                            .contains(&query))
                    && entry
                        .left
                        .as_ref()
                        .or(entry.right.as_ref())
                        .and_then(|s| s.metadata.as_ref())
                        .is_some_and(|m| m.kind == crate::diff::folder_compare::EntryKind::File)
                    && entry.left.as_ref().is_none_or(|s| s.error.is_none())
                    && entry.right.as_ref().is_none_or(|s| s.error.is_none())
            })
            .collect();
        entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        if parent.sort.descending {
            entries.reverse();
        }
        let Some(index) = entries.iter().position(|e| e.relative_path == current) else {
            return Ok(false);
        };
        let target = if next {
            entries.get(index + 1)
        } else {
            index.checked_sub(1).and_then(|i| entries.get(i))
        };
        let Some(target) = target else {
            return Ok(false);
        };
        let relative_path = target.relative_path.clone();
        let left = target.left.as_ref().map(|s| s.path.clone());
        let right = target.right.as_ref().map(|s| s.path.clone());
        self.current_view = RetainedView {
            id: id(),
            view: if paths_are_binary(left.as_deref(), right.as_deref()) {
                DiffView::BinaryCompare(BinaryCompareState {
                    left,
                    right,
                    relative_path: Some(relative_path),
                })
            } else {
                DiffView::TextCompare(TextCompareState {
                    left,
                    right,
                    relative_path: Some(relative_path),
                    origin: TextCompareOrigin::FileBacked,
                })
            },
        };
        Ok(true)
    }
}

/// Preferred and minimum Diff inner viewport sizes, before adapting them to the work area.
pub const DIFF_DEFAULT_SIZE: [f32; 2] = [900.0, 650.0];
pub const DIFF_MIN_SIZE: [f32; 2] = [400.0, 250.0];

/// Returns the minimum Diff window size that fits in the current work area.
pub fn diff_window_min_size(screen: [f32; 4]) -> [f32; 2] {
    let screen_width = (screen[2] - screen[0]).max(1.0);
    let screen_height = (screen[3] - screen[1]).max(1.0);
    [
        DIFF_MIN_SIZE[0].min(screen_width),
        DIFF_MIN_SIZE[1].min(screen_height),
    ]
}

/// Returns safe initial window geometry for the current work area.
///
/// This is deliberately the only policy used when restoring a diff window.
/// Content and comparison mode are not inputs: they must never influence the
/// inner viewport size or remembered outer position.
pub fn validated_window_geometry(
    persistence: &crate::diff::persistence::DiffPersistenceV1,
    screen: [f32; 4],
) -> ([f32; 2], Option<[f32; 2]>) {
    let screen_width = (screen[2] - screen[0]).max(1.0);
    let screen_height = (screen[3] - screen[1]).max(1.0);
    let effective_min = diff_window_min_size(screen);
    let default = [
        DIFF_DEFAULT_SIZE[0].min(screen_width),
        DIFF_DEFAULT_SIZE[1].min(screen_height),
    ];
    let size = persistence
        .window_size
        .filter(|s| {
            s.iter().all(|v| v.is_finite() && *v > 0.0)
                && s[0] >= effective_min[0]
                && s[1] >= effective_min[1]
        })
        .map(|s| {
            [
                s[0].clamp(effective_min[0], screen_width),
                s[1].clamp(effective_min[1], screen_height),
            ]
        })
        .unwrap_or(default);
    let position = persistence.window_position.and_then(|p| {
        p.iter().all(|v| v.is_finite()).then(|| {
            [
                p[0].clamp(screen[0], screen[2] - size[0]),
                p[1].clamp(screen[1], screen[3] - size[1]),
            ]
        })
    });
    (size, position)
}
/// Classified source pair ready for workspace admission. The caller owns
/// request validation and any model loading before committing this view.
#[derive(Debug)]
pub struct PreparedPaths {
    visible: [String; 2],
    normalized: [PathBuf; 2],
    view: DiffView,
    files: Option<[Option<super::source::CheckedSource>; 2]>,
    child: Option<FolderChildSource>,
    roots: Option<super::folder_runtime::FolderRoots>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderChildSource {
    parent: u64,
    path: PathBuf,
    sides: [Option<super::folder_compare::EntrySide>; 2],
}

impl FolderChildSource {
    pub fn labels(&self) -> [String; 2] {
        self.sides.each_ref().map(|side| side.as_ref().map_or_else(
            || "Absent".into(),
            |side| side.path.display().to_string(),
        ))
    }
}

impl PreparedPaths {
    pub fn from_folder_rescan(state: FolderCompareState) -> Self {
        let normalized = [state.left_root.clone(), state.right_root.clone()];
        let visible = normalized.each_ref().map(|path| path.display().to_string());
        Self { visible, normalized, view: DiffView::FolderCompare(Box::new(state)), files: None, child: None, roots: None }
    }
    pub fn resolve(
        visible: [String; 2], settings: &DiffConfigV1, token: &super::worker::CancellationToken,
    ) -> Result<Self, String> {
        use super::source::CheckedSource;
        token.checkpoint().map_err(|_| "Comparison canceled.")?;
        let normalized = visible.each_ref().map(|path| crate::diff::query::normalize_path(path));
        let [left, right] = &normalized;
        let (view, files) = if paths_are_files(left, right)? {
            let open = |path: &Path| CheckedSource::open(path).map_err(|error| format!("{}: {error}", path.display()));
            let mut left_source = open(left)?;
            token.checkpoint().map_err(|_| "Comparison canceled.")?;
            let mut right_source = open(right)?;
            let binary = checked_source_is_binary(&mut left_source)?
                || checked_source_is_binary(&mut right_source)?;
            (file_view(left, right, binary), Some([Some(left_source), Some(right_source)]))
        } else {
            (folder_view(left, right, settings), None)
        };
        token.checkpoint().map_err(|_| "Comparison canceled.")?;
        Ok(Self { visible, normalized, view, files, child: None, roots: None })
    }

    pub fn resolve_folder_child(
        child: FolderChildSource,
        token: &super::worker::CancellationToken,
    ) -> Result<Self, String> {
        use super::source::CheckedSource;
        let mut files = [None, None];
        let mut paths = [None, None];
        let mut binary = false;
        for (index, side) in child.sides.iter().enumerate() {
            token.checkpoint().map_err(|_| "Comparison canceled.")?;
            let Some(side) = side else { continue };
            let err = |error: std::io::Error| format!("{}: {error}", side.path.display());
            let mut source = CheckedSource::open_folder_entry(&side.path).map_err(err)?;
            if !side.metadata.as_ref().is_some_and(|metadata| source.matches_folder_metadata(metadata)) {
                return Err(format!("{} changed since the folder scan. Compare the folders again.", side.path.display()));
            }
            binary |= checked_source_is_binary(&mut source)?;
            paths[index] = Some(side.path.clone());
            files[index] = Some(source);
        }
        let normalized = paths.each_ref().map(|path| path.clone().unwrap_or_default());
        let [left, right] = paths;
        let relative_path = Some(child.path.clone());
        let view = if binary {
            DiffView::BinaryCompare(BinaryCompareState { left, right, relative_path })
        } else {
            DiffView::TextCompare(TextCompareState { left, right, relative_path, origin: TextCompareOrigin::FileBacked })
        };
        Ok(Self { visible: child.labels(), normalized, view, files: Some(files), child: Some(child), roots: None })
    }

    pub fn view(&self) -> &DiffView {
        &self.view
    }

    pub fn watch_files(&self) -> Result<super::watch::FilePairWatch, String> {
        let files = self.files.as_ref().ok_or("Expected a prepared file comparison.")?;
        super::watch::FilePairWatch::start(files.iter().flatten().map(|source| source.path()))
    }

    /// Reopen only the ordered sides already admitted to this read-only view.
    pub fn reopen_files(view: DiffView, token: &super::worker::CancellationToken) -> Result<Self, String> {
        use super::source::CheckedSource;
        let (paths, direct, text) = match &view {
            DiffView::TextCompare(state) if state.origin == TextCompareOrigin::FileBacked =>
                ([state.left.as_deref(), state.right.as_deref()], state.relative_path.is_some(), true),
            DiffView::BinaryCompare(state) =>
                ([state.left.as_deref(), state.right.as_deref()], state.relative_path.is_some(), false),
            _ => return Err("Expected a file-backed comparison.".into()),
        };
        let normalized = paths.map(|path| path.map_or_else(PathBuf::new, Path::to_owned));
        let visible = normalized.each_ref().map(|path| path.display().to_string());
        let mut files = [None, None];
        for (slot, path) in files.iter_mut().zip(paths) {
            token.checkpoint().map_err(|_| "Comparison canceled.")?;
            let Some(path) = path else { continue };
            let open = if direct { CheckedSource::open_folder_entry } else { CheckedSource::open };
            let mut source = open(path).map_err(|error| format!("{}: {error}", path.display()))?;
            if text && checked_source_is_binary(&mut source)? {
                return Err("A Text source is now binary. Open a new comparison to change modes.".into());
            }
            *slot = Some(source);
        }
        Ok(Self { visible, normalized, view, files: Some(files), child: None, roots: None })
    }

    pub fn watch_folder(&mut self) -> Result<super::watch::FolderWatch, String> {
        let DiffView::FolderCompare(state) = &self.view else {
            return Err("Expected a Folder comparison.".into());
        };
        let roots = match &self.roots {
            Some(roots) => roots.clone(),
            None => super::folder_runtime::FolderRoots::capture([state.left_root.clone(), state.right_root.clone()])?,
        };
        let watch = super::watch::FolderWatch::start(&roots);
        self.roots = Some(roots);
        watch
    }

    pub fn require_folder_roots(&mut self, roots: super::folder_runtime::FolderRoots) {
        self.roots = Some(roots);
    }

    pub fn folder_roots(&self) -> Option<&super::folder_runtime::FolderRoots> {
        self.roots.as_ref()
    }

    /// Complete the read-only scan on the caller's background worker before
    /// publishing the prepared view through the workspace.
    pub fn load_folder(
        &mut self,
        token: &super::worker::CancellationToken,
        report: impl FnMut(super::folder_runtime::FolderScanProgress),
    ) -> Result<(), String> {
        self.load_folder_observed(token, None, report)
    }

    /// Publish checked scans and content comparisons to the shared Activity center.
    pub fn load_folder_with_activity(
        &mut self,
        token: &super::worker::CancellationToken,
        center: &crate::activity::ActivityCenter,
        report: impl FnMut(super::folder_runtime::FolderScanProgress),
    ) -> Result<(), String> {
        self.load_folder_observed(token, Some(center), report)
    }

    fn load_folder_observed(
        &mut self,
        token: &super::worker::CancellationToken,
        center: Option<&crate::activity::ActivityCenter>,
        report: impl FnMut(super::folder_runtime::FolderScanProgress),
    ) -> Result<(), String> {
        let DiffView::FolderCompare(state) = &mut self.view else {
            return Err("Expected a Folder comparison.".into());
        };
        self.roots = Some(super::folder_runtime::scan_prepared(state, token, report, self.roots.as_ref(), center)?);
        Ok(())
    }

    pub fn load_text(
        &mut self, settings: &DiffConfigV1, token: &super::worker::CancellationToken,
    ) -> Result<TextViewModel, String> {
        let DiffView::TextCompare(state) = &self.view else { return Err("Expected a Text comparison.".into()); };
        let files = self.files.take().ok_or("Comparison sources have already been used.")?;
        TextViewModel::from_checked_pair(state, settings, files, token)
    }

    pub fn load_binary(
        &mut self, splitter: f32, token: &super::worker::CancellationToken,
    ) -> Result<super::binary_compare::BinaryViewModel, String> {
        if !matches!(self.view, DiffView::BinaryCompare(_)) {
            return Err("Expected a Binary comparison.".into());
        }
        let [left, right] = self.files.take().ok_or("Comparison sources have already been used.")?;
        super::binary_compare::BinaryViewModel::from_checked_sources(
            left, right, splitter, token,
        )
    }
}

fn paths_are_files(left: &Path, right: &Path) -> Result<bool, String> {
    let (left, right) = match (metadata(left, "Left"), metadata(right, "Right")) {
        (Ok(left), Ok(right)) => (left, right),
        (left, right) => return Err([left.err(), right.err()].into_iter().flatten().collect::<Vec<_>>().join("; ")),
    };
    if left.is_file() && right.is_file() {
        Ok(true)
    } else if left.is_dir() && right.is_dir() {
        Ok(false)
    } else {
        Err("Left and right paths must both be files or both be directories".into())
    }
}

fn classify_paths(left: &Path, right: &Path, settings: &DiffConfigV1) -> Result<DiffView, String> {
    if paths_are_files(left, right)? {
        Ok(file_view(left, right, paths_are_binary(Some(left), Some(right))))
    } else {
        Ok(folder_view(left, right, settings))
    }
}

fn file_view(left: &Path, right: &Path, binary: bool) -> DiffView {
    let left = Some(left.to_path_buf());
    let right = Some(right.to_path_buf());
    if binary {
        DiffView::BinaryCompare(BinaryCompareState { left, right, relative_path: None })
    } else {
        DiffView::TextCompare(TextCompareState {
            left, right, relative_path: None, origin: TextCompareOrigin::FileBacked,
        })
    }
}

fn folder_view(left: &Path, right: &Path, settings: &DiffConfigV1) -> DiffView {
    let mut folder = FolderCompareState {
        left_root: left.to_path_buf(), right_root: right.to_path_buf(), ..FolderCompareState::default()
    };
    folder.apply_table_preferences(settings);
    DiffView::FolderCompare(Box::new(folder))
}

fn metadata(path: &Path, side: &str) -> Result<fs::Metadata, String> {
    fs::metadata(path).map_err(|e| format!("{side} path '{}': {e}", path.display()))
}

fn archive_extension(path: &Path) -> bool {
    const ARCHIVES: &[&str] = &[
        "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz", "jar", "war", "apk",
        "cab", "arj", "iso", "dmg", "deb", "rpm",
    ];
    path.extension().and_then(|v| v.to_str())
        .is_some_and(|v| ARCHIVES.iter().any(|x| v.eq_ignore_ascii_case(x)))
}

fn sniff_binary(file: &mut fs::File) -> std::io::Result<bool> {
    use std::io::Read;
    let mut bytes = [0; 8192];
    let n = file.read(&mut bytes)?;
    Ok(bytes[..n].contains(&0) || std::str::from_utf8(&bytes[..n]).is_err())
}

fn checked_source_is_binary(source: &mut super::source::CheckedSource) -> Result<bool, String> {
    use std::io::Seek;
    if archive_extension(source.path()) { return Ok(true); }
    let read = |file: &mut fs::File| {
        let binary = sniff_binary(file)?;
        file.rewind()?;
        Ok::<_, std::io::Error>(binary)
    };
    read(source.file_mut()).map_err(|error| format!("{}: {error}", source.path().display()))
}

fn paths_are_binary(left: Option<&Path>, right: Option<&Path>) -> bool {
    let binary = |path: &Path| {
        archive_extension(path) || fs::File::open(path).and_then(|mut file| sniff_binary(&mut file)).unwrap_or(false)
    };
    left.is_some_and(binary) || right.is_some_and(binary)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffSide {
    Left,
    Right,
}

/// Retained scroll controller shared by both text panes. Pixel positions are
/// deliberately transient; only the two user preferences are serializable.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextScrollState {
    pub sync_vertical: bool,
    pub sync_horizontal: bool,
    #[serde(skip)]
    pub left_vertical: f32,
    #[serde(skip)]
    pub right_vertical: f32,
    #[serde(skip)]
    pub left_horizontal: f32,
    #[serde(skip)]
    pub right_horizontal: f32,
    #[serde(skip)]
    pub active_driver: DiffSide,
    /// Aligned comparison row and the fractional visual position within it.
    #[serde(skip)]
    pub aligned_row: usize,
    #[serde(skip)]
    pub within_row: f32,
    /// Retained X positions are hidden, rather than destroyed, while wrapped.
    #[serde(skip)]
    pub wrapped: bool,
}

impl Default for TextScrollState {
    fn default() -> Self {
        Self {
            sync_vertical: true,
            sync_horizontal: true,
            left_vertical: 0.0,
            right_vertical: 0.0,
            left_horizontal: 0.0,
            right_horizontal: 0.0,
            active_driver: DiffSide::Left,
            aligned_row: 0,
            within_row: 0.0,
            wrapped: false,
        }
    }
}

impl TextScrollState {
    pub fn offsets(&self, side: DiffSide) -> (f32, f32) {
        match side {
            DiffSide::Left => (self.left_horizontal, self.left_vertical),
            DiffSide::Right => (self.right_horizontal, self.right_vertical),
        }
    }

    pub fn set_driver(&mut self, side: DiffSide) {
        self.active_driver = side;
    }

    /// Records a user-driven offset and applies synchronization in aligned
    /// visual coordinates (row plus within-row pixels), including blank rows.
    pub fn drive(&mut self, side: DiffSide, x: f32, y: f32, row_height: f32, wrapped: bool) {
        self.active_driver = side;
        self.wrapped = wrapped;
        let h = row_height.max(1.0);
        self.aligned_row = (y / h).floor().max(0.0) as usize;
        self.within_row = y.rem_euclid(h);
        let aligned_y = self.aligned_row as f32 * h + self.within_row;
        match side {
            DiffSide::Left => {
                self.left_vertical = y.max(0.0);
                if !wrapped {
                    self.left_horizontal = x.max(0.0);
                }
                if self.sync_vertical {
                    self.right_vertical = aligned_y;
                }
                if self.sync_horizontal && !wrapped {
                    self.right_horizontal = self.left_horizontal;
                }
            }
            DiffSide::Right => {
                self.right_vertical = y.max(0.0);
                if !wrapped {
                    self.right_horizontal = x.max(0.0);
                }
                if self.sync_vertical {
                    self.left_vertical = aligned_y;
                }
                if self.sync_horizontal && !wrapped {
                    self.left_horizontal = self.right_horizontal;
                }
            }
        }
    }

    pub fn set_sync(&mut self, vertical: bool, horizontal: bool) {
        let enabling_v = vertical && !self.sync_vertical;
        let enabling_h = horizontal && !self.sync_horizontal;
        self.sync_vertical = vertical;
        self.sync_horizontal = horizontal;
        let (x, y) = self.offsets(self.active_driver);
        if enabling_v || enabling_h {
            self.drive(self.active_driver, x, y, 1.0, self.wrapped);
        }
    }

    pub fn target_aligned_row(&mut self, row: usize, row_height: f32) {
        self.aligned_row = row;
        self.within_row = 0.0;
        let y = row as f32 * row_height.max(1.0);
        self.left_vertical = y;
        self.right_vertical = y;
    }

    pub fn drive_measured(&mut self, side: DiffSide, x: f32, y: f32, cache: &RowMeasurementCache) {
        let (projected, within) = cache.row_at_offset(y as f64);
        self.drive(side, x, y, MIN_VISUAL_LINE_HEIGHT, true);
        self.aligned_row = cache
            .projected_to_comparison
            .get(projected)
            .copied()
            .unwrap_or(0);
        self.within_row = within;
    }

    pub fn target_measured_row(&mut self, comparison_row: usize, cache: &RowMeasurementCache) {
        let Some(projected) = cache
            .comparison_to_projected
            .get(comparison_row)
            .and_then(|row| *row)
        else {
            self.aligned_row = comparison_row;
            self.within_row = 0.0;
            return;
        };
        self.aligned_row = comparison_row;
        self.within_row = 0.0;
        let y = cache.offset_for_row(projected) as f32;
        self.left_vertical = y;
        self.right_vertical = y;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourcePosition {
    pub side: DiffSide,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollAnchor {
    pub side: DiffSide,
    pub source_line: usize,
    pub offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowMeasureKey {
    pub left_source_id: u64,
    pub right_source_id: u64,
    pub left_revision: u64,
    pub right_revision: u64,
    pub comparison_revision: u64,
    pub annotation_revision: u64,
    pub left_text_width_bits: u32,
    pub right_text_width_bits: u32,
    pub font_theme: u64,
    pub text_style: u64,
    pub display_config: u64,
    pub wrap: bool,
    pub projection_mode: u8,
    pub projection_context: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingScrollRequest {
    row: usize,
    generation: u64,
}

impl PendingScrollRequest {
    pub fn row(self) -> usize {
        self.row
    }
}

pub const MIN_VISUAL_LINE_HEIGHT: f32 = 20.0;

/// Retained geometry for the current projected comparison. `offsets` is kept
/// in sync with `heights`, making all viewport and navigation queries O(log n).
#[derive(Debug, Clone)]
pub struct RowMeasurementCache {
    pub key: Option<RowMeasureKey>,
    pub heights: Vec<f32>,
    /// Double precision prevents prefix accumulation from losing individual
    /// pixels once very large comparisons exceed f32's exact-integer range.
    pub offsets: Vec<f64>,
    pub projected_to_comparison: Vec<usize>,
    pub comparison_to_projected: Vec<Option<usize>>,
}

impl Default for RowMeasurementCache {
    fn default() -> Self {
        Self {
            key: None,
            heights: vec![],
            offsets: vec![0.0],
            projected_to_comparison: vec![],
            comparison_to_projected: vec![],
        }
    }
}

impl RowMeasurementCache {
    pub fn rebuild(
        &mut self,
        key: RowMeasureKey,
        projected: Vec<usize>,
        comparison_rows: usize,
        measured: impl IntoIterator<Item = f32>,
    ) {
        self.key = Some(key);
        self.projected_to_comparison = projected;
        self.comparison_to_projected = vec![None; comparison_rows];
        for (p, &c) in self.projected_to_comparison.iter().enumerate() {
            if let Some(slot) = self.comparison_to_projected.get_mut(c) {
                *slot = Some(p);
            }
        }
        self.heights = measured
            .into_iter()
            .take(self.projected_to_comparison.len())
            .map(Self::valid_height)
            .collect();
        self.heights
            .resize(self.projected_to_comparison.len(), MIN_VISUAL_LINE_HEIGHT);
        self.rebuild_offsets();
    }

    pub fn set_height(&mut self, row: usize, height: f32) {
        if let Some(v) = self.heights.get_mut(row) {
            *v = Self::valid_height(height);
            self.rebuild_offsets();
        }
    }
    fn valid_height(height: f32) -> f32 {
        if height.is_finite() {
            height.max(MIN_VISUAL_LINE_HEIGHT)
        } else {
            MIN_VISUAL_LINE_HEIGHT
        }
    }
    fn rebuild_offsets(&mut self) {
        self.offsets.clear();
        self.offsets.reserve(self.heights.len() + 1);
        self.offsets.push(0.0);
        for &height in &self.heights {
            self.offsets.push(
                self.offsets.last().copied().unwrap_or(0.0) + Self::valid_height(height) as f64,
            );
        }
    }
    pub fn total_height(&self) -> f64 {
        self.offsets.last().copied().unwrap_or(0.0)
    }
    pub fn offset_for_row(&self, row: usize) -> f64 {
        self.offsets
            .get(row.min(self.heights.len()))
            .copied()
            .unwrap_or(0.0)
    }
    pub fn row_at_offset(&self, y: f64) -> (usize, f32) {
        if self.heights.is_empty() {
            return (0, 0.0);
        }
        let y = if y.is_finite() {
            y.max(0.0).min(self.total_height())
        } else {
            0.0
        };
        let row = self
            .offsets
            .partition_point(|&offset| offset <= y)
            .saturating_sub(1)
            .min(self.heights.len() - 1);
        (
            row,
            (y - self.offsets[row])
                .max(0.0)
                .min(self.heights[row] as f64) as f32,
        )
    }
    pub fn visible_range(
        &self,
        scroll_y: f32,
        viewport: f32,
        overscan: usize,
    ) -> std::ops::Range<usize> {
        if self.heights.is_empty() {
            return 0..0;
        }
        let first = self.row_at_offset(scroll_y as f64).0;
        let end_y = ((scroll_y.max(0.0) + viewport.max(0.0)) as f64).min(self.total_height());
        let end = self
            .offsets
            .partition_point(|&offset| offset < end_y)
            .max(first + 1)
            .min(self.heights.len());
        first.saturating_sub(overscan)..(end + overscan).min(self.heights.len())
    }
}

/// Clamp persisted values as they cross the model boundary; NaN and corrupt
/// values intentionally restore the documented 50/50 layout.
pub fn validated_splitter(value: f32) -> f32 {
    if value.is_finite() && (0.15..=0.85).contains(&value) {
        value
    } else {
        0.5
    }
}

pub fn visible_row_range(
    heights: &[f32],
    scroll_y: f32,
    viewport: f32,
    overscan: usize,
) -> std::ops::Range<usize> {
    let mut cache = RowMeasurementCache::default();
    cache.rebuild(
        RowMeasureKey {
            left_source_id: 0,
            right_source_id: 0,
            left_revision: 0,
            right_revision: 0,
            comparison_revision: 0,
            annotation_revision: 0,
            left_text_width_bits: 0,
            right_text_width_bits: 0,
            font_theme: 0,
            text_style: 0,
            display_config: 0,
            wrap: true,
            projection_mode: 0,
            projection_context: 0,
        },
        (0..heights.len()).collect(),
        heights.len(),
        heights.iter().copied(),
    );
    cache.visible_range(scroll_y, viewport, overscan)
}

pub fn visual_to_source(row: &AlignedDiffRow, side: DiffSide) -> Option<usize> {
    match side {
        DiffSide::Left => row.left,
        DiffSide::Right => row.right,
    }
}

pub fn restore_anchor(rows: &[AlignedDiffRow], anchor: ScrollAnchor) -> usize {
    rows.iter()
        .position(|r| visual_to_source(r, anchor.side) == Some(anchor.source_line))
        .or_else(|| {
            rows.iter().position(|r| {
                visual_to_source(r, anchor.side).is_some_and(|n| n >= anchor.source_line)
            })
        })
        .unwrap_or_else(|| rows.len().saturating_sub(1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CompareRequestStamp {
    generation: u64,
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    rules_revision: u64,
    annotation_revision: u64,
}

impl CompareRequestStamp {
    fn matches_model(self, model: &TextViewModel) -> bool {
        self.generation == model.generation
            && self.left_source_id == model.left.source_id()
            && self.right_source_id == model.right.source_id()
            && self.left_revision == model.left.revision
            && self.right_revision == model.right.revision
            && self.rules_revision == model.rules.revision
            && self.annotation_revision == model.annotation_revision
    }

    fn matches_result(self, result: &TextComparisonResult) -> bool {
        !result.is_stale(
            self.left_source_id,
            self.right_source_id,
            self.left_revision,
            self.right_revision,
            self.rules_revision,
            self.annotation_revision,
        )
    }
}

struct CompareOutput {
    result: TextComparisonResult,
    excluded_alignments: Vec<ManualTextAlignment>,
}

struct CompareMessage {
    stamp: CompareRequestStamp,
    result: Result<CompareOutput, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CurrentTextRowIdentity {
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    source_rows: (Option<usize>, Option<usize>),
}

fn current_text_row_identity(
    comparison: &TextComparisonResult,
    row_index: usize,
) -> Option<CurrentTextRowIdentity> {
    let row = comparison.rows.get(row_index)?;
    Some(CurrentTextRowIdentity {
        left_source_id: comparison.left_source_id,
        right_source_id: comparison.right_source_id,
        left_revision: comparison.left_revision,
        right_revision: comparison.right_revision,
        source_rows: (row.left, row.right),
    })
}

fn hunk_range_for_row(
    comparison: &TextComparisonResult,
    row_index: usize,
) -> Option<std::ops::Range<usize>> {
    let hunk = comparison
        .navigation
        .row_to_hunk
        .get(row_index)
        .and_then(|hunk_index| *hunk_index)
        .and_then(|hunk_index| comparison.hunks.get(hunk_index))?;
    (hunk.start_row <= row_index && row_index < hunk.end_row)
        .then_some(hunk.start_row..hunk.end_row)
}

fn same_hunk_source_membership(
    old: &TextComparisonResult,
    old_row: usize,
    new: &TextComparisonResult,
    new_row: usize,
) -> bool {
    match (
        hunk_range_for_row(old, old_row),
        hunk_range_for_row(new, new_row),
    ) {
        (Some(old_range), Some(new_range)) => {
            let (Some(old_rows), Some(new_rows)) =
                (old.rows.get(old_range), new.rows.get(new_range))
            else {
                return false;
            };
            old_rows.len() == new_rows.len()
                && old_rows.iter().zip(new_rows).all(|(old, new)| {
                    (old.left, old.right, old.kind) == (new.left, new.right, new.kind)
                })
        }
        (None, None) => true,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceLineSelection {
    pub source_id: u64,
    pub revision: u64,
    pub side: DiffSide,
    pub anchor_line: usize,
    pub focus_line: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SelectedSourceText {
    pub source_id: u64,
    pub revision: u64,
    pub side: DiffSide,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingTextAlignment {
    pub source_id: u64,
    pub revision: u64,
    pub side: DiffSide,
    pub source_line: usize,
}

/// Non-egui controller for a retained text comparison. The last accepted
/// alignment remains available while `recalculating` is true.
pub struct TextViewModel {
    pub origin: TextCompareOrigin,
    pub left_path: Option<PathBuf>,
    pub right_path: Option<PathBuf>,
    pub left: TextDocument,
    pub right: TextDocument,
    pub comparison: Option<TextComparisonResult>,
    pub rules: TextComparisonRules,
    pub active_side: DiffSide,
    pub current_row: Option<usize>,
    /// Source-coordinate identity for the current comparison row and, when it
    /// belongs to a difference, the complete source membership of that hunk.
    current_row_identity: Option<CurrentTextRowIdentity>,
    /// A model-row navigation target waiting to be consumed by the view.
    pub pending_scroll_row: Option<usize>,
    pending_scroll_generation: u64,
    pending_find_scroll_request: Option<PendingScrollRequest>,
    pub scroll: TextScrollState,
    pub row_measurements: RowMeasurementCache,
    pub projection_mode: RowProjectionMode,
    pub projection_context: usize,
    pub find_open: bool,
    pub find_query: String,
    pub find_scope: FindScope,
    pub find_case_sensitive: bool,
    pub find_projection_only: bool,
    pub find_matches: Vec<FindMatch>,
    pub current_find_match: Option<usize>,
    pub wrap: bool,
    pub syntax: bool,
    pub visible_whitespace: bool,
    pub visible_line_endings: bool,
    pub text_details_open: bool,
    pub text_details_height: f32,
    pub manual_alignments: Vec<ManualTextAlignment>,
    pub pending_alignment: Option<PendingTextAlignment>,
    pub alignment_error: Option<String>,
    pub source_line_selection: Option<SourceLineSelection>,
    pub annotation_revision: u64,
    pub annotation_notice: Option<String>,
    pub projection_notice: Option<String>,
    manual_alignment_source_ids: (u64, u64),
    manual_alignment_source_revisions: (u64, u64),
    pub current_intraline: Option<IntralineLocation>,
    pub syntax_cache: crate::diff::syntax::SyntaxCache,
    pub large_file_tier: crate::diff::worker::LargeFileTier,
    large_file_policy: crate::diff::worker::LargeFilePolicy,
    pub splitter: f32,
    pub recalculate_at: Option<Instant>,
    pub recalculating: bool,
    pub comparison_error: Option<String>,
    pub left_error: Option<String>,
    pub right_error: Option<String>,
    pub external_conflict: [bool; 2],
    pub cursor: Option<SourcePosition>,
    /// Set only after a successful write, so returning without saving is inert.
    pub saved_filesystem_mutation: bool,
    generation: u64,
    receiver: Option<Receiver<CompareMessage>>,
}

// A rejected host pass may restore editor controls and undo state without
// taking ownership of the comparison result or its worker receiver.
macro_rules! view_ui_checkpoint {
    ($snapshot:ident for $model:ident { $($field:ident: $kind:ty),* $(,)? }) => {
        pub(crate) struct $snapshot {
            $($field: $kind,)*
        }

        impl $snapshot {
            pub(crate) fn capture(model: &$model) -> Self {
                Self { $($field: model.$field.clone(),)* }
            }

            pub(crate) fn restore(self, model: &mut $model) {
                $(model.$field = self.$field;)*
            }
        }
    };
}

view_ui_checkpoint! { TextUiCheckpoint for TextViewModel {
    left: TextDocument,
    right: TextDocument,
    rules: TextComparisonRules,
    active_side: DiffSide,
    current_row: Option<usize>,
    current_row_identity: Option<CurrentTextRowIdentity>,
    pending_scroll_row: Option<usize>,
    pending_scroll_generation: u64,
    pending_find_scroll_request: Option<PendingScrollRequest>,
    scroll: TextScrollState,
    projection_mode: RowProjectionMode,
    projection_context: usize,
    find_open: bool,
    find_query: String,
    find_scope: FindScope,
    find_case_sensitive: bool,
    find_projection_only: bool,
    find_matches: Vec<FindMatch>,
    current_find_match: Option<usize>,
    wrap: bool,
    syntax: bool,
    visible_whitespace: bool,
    visible_line_endings: bool,
    text_details_open: bool,
    text_details_height: f32,
    manual_alignments: Vec<ManualTextAlignment>,
    pending_alignment: Option<PendingTextAlignment>,
    alignment_error: Option<String>,
    source_line_selection: Option<SourceLineSelection>,
    annotation_revision: u64,
    annotation_notice: Option<String>,
    projection_notice: Option<String>,
    manual_alignment_source_ids: (u64, u64),
    manual_alignment_source_revisions: (u64, u64),
    current_intraline: Option<IntralineLocation>,
    splitter: f32,
    recalculate_at: Option<Instant>,
    recalculating: bool,
    comparison_error: Option<String>,
    left_error: Option<String>,
    right_error: Option<String>,
    cursor: Option<SourcePosition>,
}}

view_ui_checkpoint! { FolderUiCheckpoint for FolderCompareState {
    selected_paths: BTreeSet<PathBuf>,
    primary_selection: Option<PathBuf>,
    expanded_nodes: BTreeSet<PathBuf>,
    scroll_anchor: Option<PathBuf>,
    display_filter: FolderDisplayFilter,
    path_filter: String,
    sort: FolderSortState,
    column_widths: FolderColumnWidthsV1,
    draft_rules: FolderRulesDraft,
    alignment_overrides: Vec<FolderAlignmentOverride>,
    pending_alignment: Option<(bool, PathBuf)>,
}}

impl TextViewModel {
    #[cfg(test)]
    pub(crate) fn from_test_text(left: String, right: String) -> Self {
        let mut model = Self::new_memory(left, right, &DiffConfigV1::default()).unwrap();
        model.wrap = false;
        model.scroll.wrapped = false;
        for _ in 0..100 {
            model.poll();
            if model.comparison.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(model.comparison.is_some(), "in-memory comparison completed");
        model
    }

    pub fn swap_sides(&mut self) {
        std::mem::swap(&mut self.left_path, &mut self.right_path);
        std::mem::swap(&mut self.left, &mut self.right);
        std::mem::swap(&mut self.left_error, &mut self.right_error);
        self.external_conflict.swap(0, 1);
        std::mem::swap(
            &mut self.scroll.left_horizontal,
            &mut self.scroll.right_horizontal,
        );
        std::mem::swap(
            &mut self.scroll.left_vertical,
            &mut self.scroll.right_vertical,
        );
        self.active_side = other(self.active_side);
        self.source_line_selection = self.source_line_selection.map(|mut selection| {
            selection.side = other(selection.side);
            selection
        });
        if let Some(cursor) = &mut self.cursor {
            cursor.side = other(cursor.side);
        }
        for anchor in &mut self.manual_alignments {
            std::mem::swap(&mut anchor.left_line, &mut anchor.right_line);
        }
        self.pending_alignment = self.pending_alignment.map(|mut anchor| {
            anchor.side = other(anchor.side);
            anchor
        });
        self.manual_alignment_source_ids = (
            self.manual_alignment_source_ids.1,
            self.manual_alignment_source_ids.0,
        );
        self.manual_alignment_source_revisions = (
            self.manual_alignment_source_revisions.1,
            self.manual_alignment_source_revisions.0,
        );
        if self.current_row.is_some() {
            self.invalidate_current_row_identity();
        } else {
            self.current_row_identity = None;
        }
        self.request_scroll_row(None);
        self.current_intraline = None;
        self.comparison = None;
        self.row_measurements = Default::default();
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        self.schedule_compare();
    }

    /// Reload is intentionally all-or-nothing with respect to dirty buffers.
    pub fn reload_files(&mut self) -> Result<(), String> {
        if self.origin == TextCompareOrigin::Memory {
            return Err(
                "In-memory text has no files to reload; use Recompare or Edit Inputs".into(),
            );
        }
        if self.has_dirty() {
            return Err(
                "Reload would discard unsaved edits; save or discard them explicitly first".into(),
            );
        }
        let load = |path: Option<&PathBuf>| -> Result<TextDocument, String> {
            path.map(|p| {
                load_text_file(p)
                    .map_err(|e| format!("{}: {e}", p.display()))
                    .and_then(|f| {
                        TextDocument::from_loaded(&f)
                            .ok_or_else(|| "binary content is not editable".into())
                    })
            })
            .unwrap_or_else(|| Ok(TextDocument::empty()))
        };
        let left = load(self.left_path.as_ref())?;
        let right = load(self.right_path.as_ref())?;
        let cleared_bookmarks =
            !self.left.bookmarks().is_empty() || !self.right.bookmarks().is_empty();
        let cleared_active_difference = self.current_row.is_some();
        let cleared_annotations = !self.left.ignored_line_ranges().is_empty()
            || !self.right.ignored_line_ranges().is_empty()
            || !self.manual_alignments.is_empty()
            || self.source_line_selection.is_some()
            || self.pending_alignment.is_some();
        self.left = left;
        self.right = right;
        self.external_conflict = [false; 2];
        self.manual_alignments.clear();
        self.pending_alignment = None;
        self.source_line_selection = None;
        self.current_row = None;
        self.current_row_identity = None;
        self.manual_alignment_source_ids = (self.left.source_id(), self.right.source_id());
        self.manual_alignment_source_revisions = (self.left.revision, self.right.revision);
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        if cleared_annotations || cleared_bookmarks || cleared_active_difference {
            self.annotation_notice = Some(
                "Reload cleared source annotations, bookmarks, selections, anchors, or the active difference for the replaced sources."
                    .into(),
            );
        }
        self.schedule_compare();
        Ok(())
    }

    pub fn recompare(&mut self) {
        self.schedule_compare();
    }
    /// Installs a clean external reload while monotonically advancing the
    /// document revision used to reject stale comparison results.
    pub fn reload_external(
        &mut self,
        side: DiffSide,
        loaded: &crate::diff::text_file::LoadedTextFile,
    ) -> Result<(), String> {
        let replacement = TextDocument::from_loaded(loaded)
            .ok_or_else(|| "externally changed file is no longer text".to_string())?;
        let had_ignored = match side {
            DiffSide::Left => !self.left.ignored_line_ranges().is_empty(),
            DiffSide::Right => !self.right.ignored_line_ranges().is_empty(),
        };
        let had_bookmarks = match side {
            DiffSide::Left => !self.left.bookmarks().is_empty(),
            DiffSide::Right => !self.right.bookmarks().is_empty(),
        };
        let had_selection = self
            .source_line_selection
            .is_some_and(|selection| selection.side == side)
            || self
                .pending_alignment
                .is_some_and(|pending| pending.side == side);
        let had_active_difference = self.current_row.is_some();
        let document = match side {
            DiffSide::Left => &mut self.left,
            DiffSide::Right => &mut self.right,
        };
        let next = document.revision.wrapping_add(1);
        *document = replacement;
        document.revision = next;
        document.saved_revision = next;
        self.manual_alignments.clear();
        if self
            .pending_alignment
            .is_some_and(|pending| pending.side == side)
        {
            self.pending_alignment = None;
        }
        self.alignment_error = Some("Reload cleared anchors tied to the replaced source.".into());
        if self
            .source_line_selection
            .is_some_and(|selection| selection.side == side)
        {
            self.source_line_selection = None;
        }
        self.manual_alignment_source_ids = (self.left.source_id(), self.right.source_id());
        self.manual_alignment_source_revisions = (self.left.revision, self.right.revision);
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        if had_ignored || had_selection || had_bookmarks || had_active_difference {
            self.annotation_notice = Some(
                "Reload cleared ignored-line ranges, bookmarks, source selection, or the active difference for the reloaded source."
                    .into(),
            );
        }
        self.external_conflict[if side == DiffSide::Left { 0 } else { 1 }] = false;
        self.schedule_compare();
        Ok(())
    }
    pub fn load(state: &TextCompareState, settings: &DiffConfigV1) -> Result<Self, String> {
        if state.origin == TextCompareOrigin::Memory {
            return Err("Memory comparisons must be created from explicit text input".into());
        }
        fn doc(path: Option<&PathBuf>) -> Result<TextDocument, String> {
            path.map(|p| {
                load_text_file(p)
                    .map_err(|e| format!("{}: {e}", p.display()))
                    .and_then(|f| {
                        TextDocument::from_loaded(&f)
                            .ok_or_else(|| "binary content is not editable".into())
                    })
            })
            .unwrap_or_else(|| Ok(TextDocument::empty()))
        }
        let left = doc(state.left.as_ref())?;
        let right = doc(state.right.as_ref())?;
        Self::from_documents(state, settings, left, right)
    }

    /// Starts comparison only after both held text sources have been read
    /// and their paths still resolve to the same files.
    fn from_checked_pair(
        state: &TextCompareState,
        settings: &DiffConfigV1,
        [left_file, right_file]: [Option<super::source::CheckedSource>; 2],
        token: &super::worker::CancellationToken,
    ) -> Result<Self, String> {
        use crate::diff::text_file::read_checked_text;
        let error_at = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
        let read = |file: &mut Option<super::source::CheckedSource>| {
            file.as_mut().map(|file| {
                read_checked_text(file, token).map_err(|error| error_at(file.path(), error))
            }).transpose()
        };
        let (mut left_file, mut right_file) = (left_file, right_file);
        let left_loaded = read(&mut left_file)?;
        let right_loaded = read(&mut right_file)?;
        for file in [left_file, right_file].into_iter().flatten() {
            file.recheck().map_err(|error| error_at(file.path(), error))?;
        }
        let doc = |loaded: Option<crate::diff::text_file::LoadedTextFile>| {
            loaded.map_or_else(
                || Ok(TextDocument::empty()),
                |loaded| TextDocument::from_loaded(&loaded).ok_or("File is binary."),
            )
        };
        let left_doc = doc(left_loaded)?;
        let right_doc = doc(right_loaded)?;
        token.checkpoint().map_err(|_| "Comparison canceled.")?;
        Self::from_documents(state, settings, left_doc, right_doc)
    }

    /// Creates a memory-backed comparison using the same comparison model and
    /// worker as file-backed text views.
    pub fn new_memory(
        left: String,
        right: String,
        settings: &DiffConfigV1,
    ) -> Result<Self, String> {
        validate_memory_text(&left)?;
        validate_memory_text(&right)?;
        let state = TextCompareState {
            left: None,
            right: None,
            relative_path: None,
            origin: TextCompareOrigin::Memory,
        };
        Self::from_documents(
            &state,
            settings,
            TextDocument::from_memory_source(left),
            TextDocument::from_memory_source(right),
        )
    }

    fn from_documents(
        state: &TextCompareState,
        settings: &DiffConfigV1,
        left: TextDocument,
        right: TextDocument,
    ) -> Result<Self, String> {
        let manual_alignment_source_ids = (left.source_id(), right.source_id());
        let manual_alignment_source_revisions = (left.revision, right.revision);
        let wrap =
            if crate::diff::syntax::code_like(state.left.as_deref().or(state.right.as_deref())) {
                false
            } else {
                settings.wrap_text
            };
        let bytes = left.source().len().saturating_add(right.source().len()) as u64;
        let estimated_rows = if state.origin == TextCompareOrigin::Memory {
            memory_text_line_count(left.source()).max(memory_text_line_count(right.source())) as u64
        } else {
            left.source()
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
                .max(right.source().bytes().filter(|b| *b == b'\n').count()) as u64
                + 1
        };
        let large_file_tier = settings.large_file_policy().tier(bytes, estimated_rows);
        let mut out = Self {
            left_path: state.left.clone(),
            right_path: state.right.clone(),
            origin: state.origin,
            left,
            right,
            comparison: None,
            rules: TextComparisonRules {
                ignore_all_whitespace: settings.ignore_whitespace,
                case_sensitive: settings.case_sensitive,
                ..Default::default()
            },
            active_side: DiffSide::Left,
            current_row: None,
            current_row_identity: None,
            pending_scroll_row: None,
            pending_scroll_generation: 0,
            pending_find_scroll_request: None,
            scroll: TextScrollState::default(),
            row_measurements: RowMeasurementCache::default(),
            projection_mode: RowProjectionMode::All,
            projection_context: 3,
            find_open: false,
            find_query: String::new(),
            find_scope: FindScope::Both,
            find_case_sensitive: false,
            find_projection_only: false,
            find_matches: vec![],
            current_find_match: None,
            wrap,
            syntax: settings.syntax_highlighting && large_file_tier.syntax_enabled(),
            visible_whitespace: false,
            visible_line_endings: false,
            text_details_open: false,
            text_details_height: 140.0,
            manual_alignments: vec![],
            pending_alignment: None,
            alignment_error: None,
            source_line_selection: None,
            annotation_revision: 0,
            annotation_notice: None,
            projection_notice: None,
            manual_alignment_source_ids,
            manual_alignment_source_revisions,
            current_intraline: None,
            syntax_cache: Default::default(),
            large_file_tier,
            large_file_policy: settings.large_file_policy(),
            splitter: validated_splitter(settings.pane_split),
            recalculate_at: Some(Instant::now()),
            recalculating: true,
            comparison_error: None,
            left_error: None,
            right_error: None,
            external_conflict: [false, false],
            cursor: None,
            saved_filesystem_mutation: false,
            generation: 0,
            receiver: None,
        };
        out.start_compare();
        Ok(out)
    }

    /// Commits edited memory inputs through each document's revision/undo
    /// owner. Validation and read-only checks run for both sides before either
    /// source changes.
    pub fn replace_memory_sources(&mut self, left: String, right: String) -> Result<bool, String> {
        if self.origin != TextCompareOrigin::Memory {
            return Err("Only an in-memory comparison can replace text inputs".into());
        }
        validate_memory_text(&left)?;
        validate_memory_text(&right)?;
        if self.left.read_only || self.right.read_only {
            return Err("In-memory text documents must be editable".into());
        }

        let mut next_left = self.left.clone();
        let mut next_right = self.right.clone();
        let had_alignments = !self.manual_alignments.is_empty();
        let had_active_difference = self.current_row.is_some();
        let left_changed = next_left.replace_source(left)?;
        let right_changed = next_right.replace_source(right)?;
        if !left_changed && !right_changed {
            return Ok(false);
        }
        let cleared_ignored = (left_changed && !self.left.ignored_line_ranges().is_empty())
            || (right_changed && !self.right.ignored_line_ranges().is_empty());
        let cleared_bookmarks = (left_changed && !self.left.bookmarks().is_empty())
            || (right_changed && !self.right.bookmarks().is_empty());
        let cleared_selection = self.source_line_selection.is_some_and(|selection| {
            (left_changed && selection.side == DiffSide::Left)
                || (right_changed && selection.side == DiffSide::Right)
        }) || self.pending_alignment.is_some_and(|pending| {
            (left_changed && pending.side == DiffSide::Left)
                || (right_changed && pending.side == DiffSide::Right)
        });

        next_left.take_bookmark_invalidation();
        next_right.take_bookmark_invalidation();

        self.left = next_left;
        self.right = next_right;
        self.manual_alignments.clear();
        if left_changed
            && self
                .pending_alignment
                .is_some_and(|pending| pending.side == DiffSide::Left)
            || right_changed
                && self
                    .pending_alignment
                    .is_some_and(|pending| pending.side == DiffSide::Right)
        {
            self.pending_alignment = None;
        }
        if left_changed
            && self
                .source_line_selection
                .is_some_and(|selection| selection.side == DiffSide::Left)
            || right_changed
                && self
                    .source_line_selection
                    .is_some_and(|selection| selection.side == DiffSide::Right)
        {
            self.source_line_selection = None;
        }
        if had_alignments {
            self.alignment_error = Some(
                "Replacing a source cleared manual alignments tied to the previous text.".into(),
            );
        } else {
            self.alignment_error = None;
        }
        self.manual_alignment_source_ids = (self.left.source_id(), self.right.source_id());
        self.manual_alignment_source_revisions = (self.left.revision, self.right.revision);
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        let mut notices = Vec::new();
        if cleared_ignored || cleared_selection {
            notices.push(
                "Replacing text inputs cleared ignored ranges or source selection for the changed source.",
            );
        }
        if cleared_bookmarks {
            notices.push("Replacing text inputs cleared bookmarks for the changed source.");
        }
        if had_active_difference {
            notices.push(
                "Replacing text inputs cleared the active difference for the changed source.",
            );
        }
        if !notices.is_empty() {
            self.annotation_notice = Some(notices.join(" "));
        }
        self.current_intraline = None;
        self.cursor = None;
        self.current_row = None;
        self.current_row_identity = None;
        self.pending_scroll_row = None;
        self.row_measurements = Default::default();
        self.find_matches.clear();
        self.current_find_match = None;
        self.comparison = None;
        self.generation = self.generation.wrapping_add(1);
        self.receiver = None;
        self.large_file_tier = self.large_file_policy.tier(
            self.left
                .source()
                .len()
                .saturating_add(self.right.source().len()) as u64,
            memory_text_line_count(self.left.source())
                .max(memory_text_line_count(self.right.source())) as u64,
        );
        self.schedule_compare();
        Ok(true)
    }
    pub fn schedule_compare(&mut self) {
        self.cancel_pending_find_scroll();
        self.find_matches.clear();
        self.current_find_match = None;
        self.recalculate_at = Some(Instant::now() + Duration::from_millis(250));
        self.recalculating = true;
        self.comparison_error = None;
    }

    fn cancel_pending_find_scroll(&mut self) {
        let request = self.pending_find_scroll_request.take();
        if request.is_some_and(|request| self.pending_scroll_request() == Some(request)) {
            self.request_scroll_row(None);
        }
    }

    fn invalidate_current_row_identity(&mut self) {
        self.current_row = None;
        self.current_row_identity = None;
        self.current_intraline = None;
        let notice = "The active difference changed with the source or comparison rows; select a difference again before copying.";
        self.annotation_notice = Some(match self.annotation_notice.take() {
            Some(previous) => format!("{previous} {notice}"),
            None => notice.to_string(),
        });
    }

    fn reconcile_current_row(&mut self, comparison: &TextComparisonResult) {
        let Some(identity) = self.current_row_identity.take() else {
            if self.current_row.is_some() {
                self.invalidate_current_row_identity();
            }
            return;
        };
        if identity.left_source_id != comparison.left_source_id
            || identity.right_source_id != comparison.right_source_id
            || identity.left_revision != comparison.left_revision
            || identity.right_revision != comparison.right_revision
        {
            self.invalidate_current_row_identity();
            return;
        }
        let Some(previous_comparison) = self.comparison.as_ref() else {
            self.invalidate_current_row_identity();
            return;
        };
        if previous_comparison.left_source_id != identity.left_source_id
            || previous_comparison.right_source_id != identity.right_source_id
            || previous_comparison.left_revision != identity.left_revision
            || previous_comparison.right_revision != identity.right_revision
        {
            self.invalidate_current_row_identity();
            return;
        }
        let Some(previous_row) = self.current_row else {
            self.invalidate_current_row_identity();
            return;
        };
        if previous_comparison
            .rows
            .get(previous_row)
            .is_none_or(|row| (row.left, row.right) != identity.source_rows)
        {
            self.invalidate_current_row_identity();
            return;
        }
        let mut matching_rows = comparison
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| (row.left, row.right) == identity.source_rows);
        let Some((row_index, _)) = matching_rows.next() else {
            self.invalidate_current_row_identity();
            return;
        };
        if matching_rows.next().is_some() {
            self.invalidate_current_row_identity();
            return;
        }
        if !same_hunk_source_membership(previous_comparison, previous_row, comparison, row_index) {
            self.invalidate_current_row_identity();
            return;
        }
        self.current_row = Some(row_index);
        self.current_row_identity = current_text_row_identity(comparison, row_index);
    }

    pub fn poll(&mut self) {
        if self.recalculate_at.is_some_and(|t| Instant::now() >= t) {
            self.start_compare();
        }
        let message = match self.receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(message)) => Some(message),
            Some(Err(TryRecvError::Disconnected))
                if self.recalculating && self.recalculate_at.is_none() =>
            {
                self.receiver = None;
                self.recalculating = false;
                self.comparison_error = Some("The text comparison worker stopped before returning a result.".into());
                None
            }
            _ => None,
        };
        if let Some(message) = message
            && message.stamp.matches_model(self)
        {
            match message.result {
                Ok(mut output) if message.stamp.matches_result(&output.result) => {
                    let mut annotation_changed = false;
                    if !output.excluded_alignments.is_empty() {
                        let old_count = self.manual_alignments.len();
                        self.manual_alignments
                            .retain(|anchor| !output.excluded_alignments.contains(anchor));
                        annotation_changed = self.manual_alignments.len() != old_count;
                        if annotation_changed {
                            self.alignment_error = Some(
                                "Manual alignments were cleared because their endpoints are excluded by the current comparison rules.".into(),
                            );
                        }
                    }
                    if self.pending_alignment.is_some_and(|pending| {
                        let still_compared =
                            output.result.rows.iter().any(|row| match pending.side {
                                DiffSide::Left => row.left == Some(pending.source_line),
                                DiffSide::Right => row.right == Some(pending.source_line),
                            });
                        !still_compared
                    }) {
                        self.pending_alignment = None;
                        self.alignment_error = Some(
                            "The pending alignment endpoint was excluded by the current comparison rules; select a visible source line again.".into(),
                        );
                    }
                    if annotation_changed {
                        self.annotation_revision = self.annotation_revision.wrapping_add(1);
                        output.result.annotation_revision = self.annotation_revision;
                        self.row_measurements = Default::default();
                    }
                    self.reconcile_current_row(&output.result);
                    self.comparison = Some(output.result);
                    self.comparison_error = None;
                    self.recalculating = false;
                    self.refresh_find();
                    if let Some(row) = self.pending_scroll_row {
                        self.request_scroll_row(Some(row));
                    }
                }
                Ok(_) => {
                    self.comparison_error = Some(
                        "Text comparison produced a result for different source or rule versions. Please compare again.".into(),
                    );
                    self.recalculating = false;
                }
                Err(error) => {
                    self.comparison_error = Some(format!("Text comparison failed: {error}"));
                    self.recalculating = false;
                }
            }
        }
    }
    fn start_compare(&mut self) {
        self.recalculate_at = None;
        let source_ids = (self.left.source_id(), self.right.source_id());
        let source_revisions = (self.left.revision, self.right.revision);
        if self.manual_alignment_source_ids != source_ids
            || self.manual_alignment_source_revisions != source_revisions
        {
            self.manual_alignments.clear();
            self.pending_alignment = None;
            self.manual_alignment_source_ids = source_ids;
            self.manual_alignment_source_revisions = source_revisions;
            self.alignment_error = Some(
                "Manual alignments were cleared because their source documents changed.".into(),
            );
        }
        self.generation += 1;
        let generation = self.generation;
        let (
            l,
            r,
            left_id,
            right_id,
            lr,
            rr,
            rules,
            anchors,
            left_ignored,
            right_ignored,
            annotation_revision,
        ) = (
            self.left.source().to_owned(),
            self.right.source().to_owned(),
            self.left.source_id(),
            self.right.source_id(),
            self.left.revision,
            self.right.revision,
            self.rules.clone(),
            self.manual_alignments.clone(),
            self.left.ignored_line_ranges().to_vec(),
            self.right.ignored_line_ranges().to_vec(),
            self.annotation_revision,
        );
        let stamp = CompareRequestStamp {
            generation,
            left_source_id: left_id,
            right_source_id: right_id,
            left_revision: lr,
            right_revision: rr,
            rules_revision: rules.revision,
            annotation_revision,
        };
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.recalculating = true;
        std::thread::spawn(move || {
            let result = CompiledRules::compile(&rules)
                .map_err(|errors| errors.join("; "))
                .and_then(|compiled| {
                    text_compare::compare_with_annotations_pruning_excluded_anchors(
                        &l,
                        &r,
                        left_id,
                        right_id,
                        lr,
                        rr,
                        &compiled,
                        4096,
                        &anchors,
                        &left_ignored,
                        &right_ignored,
                        annotation_revision,
                    )
                })
                .map(|(result, excluded_alignments)| CompareOutput {
                    result,
                    excluded_alignments,
                });
            let _ = tx.send(CompareMessage { stamp, result });
        });
    }
    pub fn projected_rows(&self) -> Vec<usize> {
        self.comparison.as_ref().map_or_else(Vec::new, |c| {
            text_compare::row_projection(c, self.projection_mode, self.projection_context)
        })
    }
    pub fn set_row_projection(&mut self, mode: RowProjectionMode, context: usize) {
        let context = context.min(text_compare::MAX_ROW_PROJECTION_CONTEXT);
        if self.projection_mode == mode && self.projection_context == context {
            return;
        }
        self.projection_mode = mode;
        self.projection_context = context;
        self.row_measurements = Default::default();
        if self.find_projection_only {
            self.refresh_find();
        }
        if let Some(row) = self.pending_scroll_row {
            self.request_scroll_row(Some(row));
        }
    }
    pub fn refresh_find(&mut self) {
        self.cancel_pending_find_scroll();
        if !self.comparison_is_fresh() {
            self.find_matches.clear();
            self.current_find_match = None;
            return;
        }
        let projection = self.find_projection_only.then(|| self.projected_rows());
        self.find_matches = self.comparison.as_ref().map_or_else(Vec::new, |c| {
            text_compare::find_matches(
                c,
                self.left.source(),
                self.right.source(),
                &self.find_query,
                self.find_scope,
                self.active_side,
                self.find_case_sensitive,
                projection.as_deref(),
            )
        });
        self.current_find_match = None;
    }
    pub fn navigate_find(&mut self, forward: bool) {
        if !self.comparison_is_fresh() {
            self.cancel_pending_find_scroll();
            return;
        }
        self.current_find_match =
            text_compare::navigate_match(&self.find_matches, self.current_find_match, forward);
        if let Some(m) = self
            .current_find_match
            .and_then(|i| self.find_matches.get(i).copied())
        {
            self.active_side = m.side;
            self.request_scroll_row(Some(m.row));
            self.pending_find_scroll_request = self.pending_scroll_request();
        }
    }
    pub fn request_overview_scroll(&mut self, y: f32, height: f32) {
        if let Some(c) = &self.comparison {
            let row = text_compare::overview_row(y, height, c.rows.len());
            self.request_scroll_row(row);
        }
    }
    pub fn navigate(&mut self, direction: NavigationDirection) {
        if let Some(c) = &self.comparison {
            let row = c.navigate(self.current_row, direction, false, true);
            self.set_current_row(row);
        }
    }
    pub fn navigate_intraline(&mut self, direction: NavigationDirection) {
        let location = self.comparison.as_ref().and_then(|comparison| {
            comparison.navigate_intraline(self.current_intraline, direction, false)
        });
        if let Some(location) = location {
            self.current_intraline = Some(location);
            self.active_side = location.side;
            self.set_current_row(Some(location.row));
        }
    }
    pub fn select_source_line(&mut self, side: DiffSide, line: usize, extend: bool) -> bool {
        let document = match side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        let count =
            text_compare::source_line_count(document.source(), self.rules.line_ending_equivalence);
        if line >= count {
            return false;
        }
        let source_id = document.source_id();
        let revision = document.revision;
        let anchor_line = if extend {
            self.source_line_selection
                .filter(|selection| {
                    selection.side == side
                        && selection.source_id == source_id
                        && selection.revision == revision
                })
                .map_or(line, |selection| selection.anchor_line)
        } else {
            line
        };
        self.source_line_selection = Some(SourceLineSelection {
            source_id,
            revision,
            side,
            anchor_line,
            focus_line: line,
            start: anchor_line.min(line),
            end: anchor_line.max(line) + 1,
        });
        self.active_side = side;
        true
    }

    pub fn move_source_selection(&mut self, side: DiffSide, delta: isize, extend: bool) -> bool {
        let existing = self.source_line_selection.filter(|selection| {
            let document = match side {
                DiffSide::Left => &self.left,
                DiffSide::Right => &self.right,
            };
            selection.side == side
                && selection.source_id == document.source_id()
                && selection.revision == document.revision
        });
        let current = existing.map(|selection| selection.focus_line);
        let current = current.or_else(|| {
            self.current_row
                .and_then(|row| self.comparison.as_ref()?.rows.get(row))
                .and_then(|row| visual_to_source(row, side))
        });
        let document = match side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        let count =
            text_compare::source_line_count(document.source(), self.rules.line_ending_equivalence);
        if count == 0 {
            return false;
        }
        let next = current.map_or(0, |line| {
            if delta < 0 {
                line.saturating_sub(delta.unsigned_abs())
            } else {
                line.saturating_add(delta as usize).min(count - 1)
            }
        });
        self.select_source_line(side, next, extend)
    }

    pub fn source_line_is_ignored(&self, side: DiffSide, line: usize) -> bool {
        let document = match side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        text_compare::line_is_ignored(document.ignored_line_ranges(), line)
    }

    pub fn has_fresh_source_selection(&self) -> bool {
        self.fresh_source_selection().is_ok()
    }

    /// Captures the selected source lines exactly as stored, including original
    /// Unicode bytes, delimiters, and any ignored source lines in the interval.
    pub fn selected_raw_source_text(&self) -> Result<SelectedSourceText, String> {
        let selection = self.fresh_source_selection()?;
        let document = match selection.side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        let text = document
            .raw_line_range(selection.start, selection.end)
            .ok_or_else(|| "Source selection no longer maps to raw text".to_string())?;
        Ok(SelectedSourceText {
            source_id: selection.source_id,
            revision: selection.revision,
            side: selection.side,
            text: text.to_owned(),
        })
    }

    pub fn toggle_bookmark_at_selection(&mut self) -> Result<bool, String> {
        let selection = self.fresh_source_selection()?;
        let document = match selection.side {
            DiffSide::Left => &mut self.left,
            DiffSide::Right => &mut self.right,
        };
        Ok(document.toggle_bookmark(selection.focus_line))
    }

    /// Navigates bookmarks in comparison-row order, left before right on ties.
    /// It only updates source selection and scroll state, leaving the active
    /// difference/hunk unchanged.
    pub fn navigate_bookmark(&mut self, forward: bool) -> Result<(), String> {
        let has_selection = self.source_line_selection.is_some();
        let selected = if has_selection {
            Some(self.fresh_source_selection()?)
        } else {
            None
        };
        let (bookmarks, current) = {
            let comparison = self.fresh_comparison()?;
            let mut bookmarks = Vec::new();
            for (row_index, row) in comparison.rows.iter().enumerate() {
                if let Some(line) = row.left
                    && self.left.is_bookmarked(line)
                {
                    bookmarks.push((row_index, DiffSide::Left, line));
                }
                if let Some(line) = row.right
                    && self.right.is_bookmarked(line)
                {
                    bookmarks.push((row_index, DiffSide::Right, line));
                }
            }
            let current = selected
                .map(|selection| {
                    let row = comparison
                        .rows
                        .iter()
                        .position(|row| {
                            visual_to_source(row, selection.side) == Some(selection.focus_line)
                        })
                        .ok_or_else(|| {
                            "Focused source line has no current comparison row".to_string()
                        })?;
                    Ok::<_, String>((row, selection.side))
                })
                .transpose()?;
            (bookmarks, current)
        };
        let target = match (current, forward) {
            (Some((row, side)), true) => bookmarks
                .iter()
                .find(|(candidate_row, candidate_side, _)| {
                    (*candidate_row, bookmark_side_order(*candidate_side))
                        > (row, bookmark_side_order(side))
                })
                .copied(),
            (Some((row, side)), false) => bookmarks
                .iter()
                .rev()
                .find(|(candidate_row, candidate_side, _)| {
                    (*candidate_row, bookmark_side_order(*candidate_side))
                        < (row, bookmark_side_order(side))
                })
                .copied(),
            (None, true) => bookmarks.first().copied(),
            (None, false) => bookmarks.last().copied(),
        }
        .ok_or_else(|| {
            if bookmarks.is_empty() {
                "No source bookmarks are available".to_string()
            } else if forward {
                "There is no later source bookmark".to_string()
            } else {
                "There is no earlier source bookmark".to_string()
            }
        })?;
        let (row, side, line) = target;
        if !self.select_source_line(side, line, false) {
            return Err("Bookmark no longer maps to a source line".into());
        }
        self.request_scroll_row(Some(row));
        Ok(())
    }

    fn fresh_source_selection(&self) -> Result<SourceLineSelection, String> {
        let selection = self
            .source_line_selection
            .ok_or("Select one or more source lines first")?;
        let document = match selection.side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        if selection.source_id != document.source_id() || selection.revision != document.revision {
            return Err("Source selection is stale; select the lines again".into());
        }
        Ok(selection)
    }

    pub fn ignore_selected_lines(&mut self) -> Result<(), String> {
        let selection = self.fresh_source_selection()?;
        let document = match selection.side {
            DiffSide::Left => &mut self.left,
            DiffSide::Right => &mut self.right,
        };
        let line_count =
            text_compare::source_line_count(document.source(), self.rules.line_ending_equivalence);
        let mut ranges = document.ignored_line_ranges().to_vec();
        ranges.push(text_compare::IgnoredLineRange {
            start: selection.start,
            end: selection.end,
        });
        let ranges = text_compare::normalize_ignored_ranges(&ranges, line_count)?;
        if !document.set_ignored_line_ranges(ranges)? {
            return Ok(());
        }
        let mut removed_anchor = false;
        self.manual_alignments.retain(|anchor| {
            let endpoint_is_selected = match selection.side {
                DiffSide::Left => (selection.start..selection.end).contains(&anchor.left_line),
                DiffSide::Right => (selection.start..selection.end).contains(&anchor.right_line),
            };
            removed_anchor |= endpoint_is_selected;
            !endpoint_is_selected
        });
        if self.pending_alignment.is_some_and(|pending| {
            pending.side == selection.side
                && (selection.start..selection.end).contains(&pending.source_line)
        }) {
            self.pending_alignment = None;
            removed_anchor = true;
        }
        if removed_anchor {
            self.alignment_error =
                Some("Ignored lines cannot remain manual-alignment endpoints; restore a line before aligning it.".into());
        }
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        self.row_measurements = Default::default();
        self.schedule_compare();
        Ok(())
    }

    pub fn restore_selected_ignored_lines(&mut self) -> Result<(), String> {
        let selection = self.fresh_source_selection()?;
        let document = match selection.side {
            DiffSide::Left => &mut self.left,
            DiffSide::Right => &mut self.right,
        };
        let mut changed = false;
        let mut restored = Vec::new();
        for range in document.ignored_line_ranges() {
            if range.end <= selection.start || range.start >= selection.end {
                restored.push(*range);
                continue;
            }
            changed = true;
            if range.start < selection.start {
                restored.push(text_compare::IgnoredLineRange {
                    start: range.start,
                    end: selection.start,
                });
            }
            if range.end > selection.end {
                restored.push(text_compare::IgnoredLineRange {
                    start: selection.end,
                    end: range.end,
                });
            }
        }
        if !changed {
            return Err("The selected source lines are not ignored".into());
        }
        document.set_ignored_line_ranges(restored)?;
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        self.row_measurements = Default::default();
        self.schedule_compare();
        Ok(())
    }

    pub fn clear_ignored_ranges(&mut self) -> bool {
        let mut changed = false;
        changed |= self.left.set_ignored_line_ranges(vec![]).unwrap_or(false);
        changed |= self.right.set_ignored_line_ranges(vec![]).unwrap_or(false);
        if changed {
            self.annotation_revision = self.annotation_revision.wrapping_add(1);
            self.row_measurements = Default::default();
            self.schedule_compare();
        }
        changed
    }

    fn validate_manual_alignment_endpoint(
        &self,
        side: DiffSide,
        source_id: u64,
        revision: u64,
        source_line: usize,
    ) -> Result<(), String> {
        let document = match side {
            DiffSide::Left => &self.left,
            DiffSide::Right => &self.right,
        };
        if document.source_id() != source_id || document.revision != revision {
            return Err("Alignment endpoint is stale; select a current source line again".into());
        }
        let comparison = self.fresh_comparison()?;
        let line_count =
            text_compare::source_line_count(document.source(), self.rules.line_ending_equivalence);
        if source_line >= line_count {
            return Err("Alignment endpoint is outside the current source".into());
        }
        if text_compare::line_is_ignored(document.ignored_line_ranges(), source_line) {
            return Err(
                "Ignored source lines cannot be manual-alignment endpoints; restore the line first."
                    .into(),
            );
        }
        let compared = comparison.rows.iter().any(|row| match side {
            DiffSide::Left => row.left == Some(source_line),
            DiffSide::Right => row.right == Some(source_line),
        });
        if !compared {
            return Err(
                "Source lines excluded by the current comparison rules cannot be alignment endpoints."
                    .into(),
            );
        }
        Ok(())
    }

    /// Starts an alignment from the focused line of a current source selection.
    /// A multi-line selection is allowed, but only its focus line is the endpoint.
    pub fn begin_manual_alignment_from_selection(&mut self) -> Result<(), String> {
        let selection = self.fresh_source_selection()?;
        self.validate_manual_alignment_endpoint(
            selection.side,
            selection.source_id,
            selection.revision,
            selection.focus_line,
        )?;
        self.pending_alignment = Some(PendingTextAlignment {
            source_id: selection.source_id,
            revision: selection.revision,
            side: selection.side,
            source_line: selection.focus_line,
        });
        self.alignment_error = None;
        Ok(())
    }

    /// Whether the current fresh selection can complete the pending alignment.
    pub fn can_complete_manual_alignment_from_selection(&self) -> bool {
        let Some(pending) = self.pending_alignment else {
            return false;
        };
        let Ok(selection) = self.fresh_source_selection() else {
            return false;
        };
        selection.side != pending.side
            && self
                .validate_manual_alignment_endpoint(
                    pending.side,
                    pending.source_id,
                    pending.revision,
                    pending.source_line,
                )
                .is_ok()
            && self
                .validate_manual_alignment_endpoint(
                    selection.side,
                    selection.source_id,
                    selection.revision,
                    selection.focus_line,
                )
                .is_ok()
    }

    /// Completes a pending alignment with the focused line on the opposite side.
    pub fn complete_manual_alignment_from_selection(
        &mut self,
    ) -> Result<ManualTextAlignment, String> {
        let pending = self
            .pending_alignment
            .ok_or_else(|| "Start an alignment from a source line first".to_string())?;
        self.validate_manual_alignment_endpoint(
            pending.side,
            pending.source_id,
            pending.revision,
            pending.source_line,
        )?;
        let selection = self.fresh_source_selection()?;
        if selection.side == pending.side {
            return Err("Select a source line on the other side to confirm alignment".into());
        }
        self.validate_manual_alignment_endpoint(
            selection.side,
            selection.source_id,
            selection.revision,
            selection.focus_line,
        )?;
        let anchor = ManualTextAlignment {
            left_line: if pending.side == DiffSide::Left {
                pending.source_line
            } else {
                selection.focus_line
            },
            right_line: if pending.side == DiffSide::Right {
                pending.source_line
            } else {
                selection.focus_line
            },
        };
        self.add_manual_alignment(anchor)?;
        self.pending_alignment = None;
        Ok(anchor)
    }

    pub fn cancel_manual_alignment(&mut self) -> bool {
        let cancelled = self.pending_alignment.take().is_some();
        if cancelled {
            self.alignment_error = None;
        }
        cancelled
    }

    pub fn reveal_pending_manual_alignment_origin(&mut self) -> Result<(), String> {
        let pending = self
            .pending_alignment
            .ok_or_else(|| "There is no pending alignment endpoint to reveal".to_string())?;
        self.validate_manual_alignment_endpoint(
            pending.side,
            pending.source_id,
            pending.revision,
            pending.source_line,
        )?;
        let comparison = self.fresh_comparison()?;
        let row = comparison
            .rows
            .iter()
            .position(|row| match pending.side {
                DiffSide::Left => row.left == Some(pending.source_line),
                DiffSide::Right => row.right == Some(pending.source_line),
            })
            .ok_or_else(|| {
                "Alignment origin no longer maps to a current comparison row".to_string()
            })?;
        self.request_scroll_row(Some(row));
        Ok(())
    }

    pub fn set_manual_alignments(
        &mut self,
        anchors: Vec<ManualTextAlignment>,
    ) -> Result<(), String> {
        let left_lines =
            text_compare::source_line_count(self.left.source(), self.rules.line_ending_equivalence);
        let right_lines = text_compare::source_line_count(
            self.right.source(),
            self.rules.line_ending_equivalence,
        );
        let anchors = text_compare::validate_manual_alignments(&anchors, left_lines, right_lines)?;
        if anchors.iter().any(|anchor| {
            self.source_line_is_ignored(DiffSide::Left, anchor.left_line)
                || self.source_line_is_ignored(DiffSide::Right, anchor.right_line)
        }) {
            return Err(
                "Manual alignment endpoints cannot be ignored lines; restore them before aligning."
                    .into(),
            );
        }
        if !anchors.is_empty() {
            let comparison = self.fresh_comparison()?;
            for anchor in &anchors {
                let left_compared = comparison
                    .rows
                    .iter()
                    .any(|row| row.left == Some(anchor.left_line));
                let right_compared = comparison
                    .rows
                    .iter()
                    .any(|row| row.right == Some(anchor.right_line));
                if !left_compared || !right_compared {
                    return Err(
                        "Manual alignment endpoints excluded by the current comparison rules cannot be accepted."
                            .into(),
                    );
                }
            }
        }
        self.manual_alignments = anchors;
        self.manual_alignment_source_ids = (self.left.source_id(), self.right.source_id());
        self.manual_alignment_source_revisions = (self.left.revision, self.right.revision);
        self.alignment_error = None;
        self.annotation_revision = self.annotation_revision.wrapping_add(1);
        self.row_measurements = Default::default();
        self.schedule_compare();
        Ok(())
    }
    pub fn add_manual_alignment(&mut self, anchor: ManualTextAlignment) -> Result<(), String> {
        let mut anchors = self.manual_alignments.clone();
        anchors.push(anchor);
        self.set_manual_alignments(anchors)
    }
    pub fn remove_manual_alignment(&mut self, anchor: ManualTextAlignment) -> bool {
        let before = self.manual_alignments.len();
        self.manual_alignments.retain(|a| *a != anchor);
        if self.manual_alignments.len() != before {
            self.annotation_revision = self.annotation_revision.wrapping_add(1);
            self.row_measurements = Default::default();
            self.schedule_compare();
            true
        } else {
            false
        }
    }

    /// Reveals an accepted alignment using its exact current comparison row.
    /// This changes projection/scroll only; it leaves the active hunk untouched.
    pub fn reveal_manual_alignment(&mut self, anchor: ManualTextAlignment) -> Result<(), String> {
        if !self.manual_alignments.contains(&anchor)
            || self.manual_alignment_source_ids != (self.left.source_id(), self.right.source_id())
            || self.manual_alignment_source_revisions != (self.left.revision, self.right.revision)
        {
            return Err("Manual alignment is stale or no longer present".into());
        }
        let comparison = self.fresh_comparison()?;
        let row = comparison
            .rows
            .iter()
            .position(|row| {
                row.left == Some(anchor.left_line) && row.right == Some(anchor.right_line)
            })
            .ok_or_else(|| {
                "Manual alignment no longer maps to a current comparison row".to_string()
            })?;
        self.request_scroll_row(Some(row));
        Ok(())
    }
    pub fn set_current_row(&mut self, row: Option<usize>) {
        self.current_row = row;
        self.current_row_identity = row.and_then(|row| {
            self.comparison
                .as_ref()
                .and_then(|comparison| current_text_row_identity(comparison, row))
        });
        self.request_scroll_row(row);
    }
    pub fn pending_scroll_request(&self) -> Option<PendingScrollRequest> {
        self.pending_scroll_row.map(|row| PendingScrollRequest {
            row,
            generation: self.pending_scroll_generation,
        })
    }
    pub fn accept_pending_scroll_request(
        &mut self,
        request: PendingScrollRequest,
        measurement_key: &RowMeasureKey,
    ) -> bool {
        if self.pending_scroll_row != Some(request.row)
            || self.pending_scroll_generation != request.generation
            || self.row_measurements.key.as_ref() != Some(measurement_key)
            || self
                .row_measurements
                .comparison_to_projected
                .get(request.row)
                .and_then(|projected| *projected)
                .is_none()
        {
            return false;
        }
        self.pending_scroll_row = None;
        if self.pending_find_scroll_request == Some(request) {
            self.pending_find_scroll_request = None;
        }
        true
    }
    pub fn request_scroll_row(&mut self, row: Option<usize>) {
        self.pending_find_scroll_request = None;
        self.pending_scroll_generation = self.pending_scroll_generation.wrapping_add(1);
        if let Some(row) = row
            && let Some(comparison) = self.comparison.as_ref()
        {
            if row >= comparison.rows.len() {
                self.projection_notice =
                    Some("The requested row no longer exists in this comparison.".into());
                self.pending_scroll_row = None;
                return;
            }
            let projected = text_compare::row_projection(
                comparison,
                self.projection_mode,
                self.projection_context,
            );
            if projected.binary_search(&row).is_err() {
                self.projection_mode = RowProjectionMode::All;
                self.row_measurements = Default::default();
                self.projection_notice =
                    Some("Showing all rows to reveal the requested source line or match.".into());
                if self.find_projection_only {
                    self.refresh_find();
                }
            }
        }
        self.pending_scroll_row = row;
        if let Some(row) = row {
            self.scroll.target_measured_row(row, &self.row_measurements);
        }
    }
    pub fn set_ignore_all_whitespace(&mut self, value: bool) {
        let mut rules = self.rules.clone();
        rules.ignore_all_whitespace = value;
        self.set_rules(rules);
    }
    pub fn set_rules(&mut self, mut rules: TextComparisonRules) {
        rules.revision = self.rules.revision;
        if rules != self.rules {
            rules.revision = self.rules.revision.wrapping_add(1);
            self.rules = rules;
            self.row_measurements = Default::default();
            self.schedule_compare();
        }
    }
    pub fn undo(&mut self) -> bool {
        let changed_side = self.active_side;
        let changed = match changed_side {
            DiffSide::Left => self.left.undo(),
            DiffSide::Right => self.right.undo(),
        };
        if changed {
            self.annotation_revision = self.annotation_revision.wrapping_add(1);
            if self
                .source_line_selection
                .is_some_and(|selection| selection.side == changed_side)
            {
                self.source_line_selection = None;
            }
            if self
                .pending_alignment
                .is_some_and(|pending| pending.side == changed_side)
            {
                self.pending_alignment = None;
            }
            if !self.manual_alignments.is_empty() {
                self.manual_alignments.clear();
                self.alignment_error =
                    Some("Undo changed source coordinates; manual alignments were cleared.".into());
            }
            self.annotation_notice =
                Some("Undo restored the source and its ignored-line ranges.".into());
            self.row_measurements = Default::default();
            self.schedule_compare()
        }
        changed
    }
    pub fn redo(&mut self) -> bool {
        let changed_side = self.active_side;
        let changed = match changed_side {
            DiffSide::Left => self.left.redo(),
            DiffSide::Right => self.right.redo(),
        };
        if changed {
            self.annotation_revision = self.annotation_revision.wrapping_add(1);
            if self
                .source_line_selection
                .is_some_and(|selection| selection.side == changed_side)
            {
                self.source_line_selection = None;
            }
            if self
                .pending_alignment
                .is_some_and(|pending| pending.side == changed_side)
            {
                self.pending_alignment = None;
            }
            if !self.manual_alignments.is_empty() {
                self.manual_alignments.clear();
                self.alignment_error =
                    Some("Redo changed source coordinates; manual alignments were cleared.".into());
            }
            self.annotation_notice =
                Some("Redo restored the source and its ignored-line ranges.".into());
            self.row_measurements = Default::default();
            self.schedule_compare()
        }
        changed
    }
    pub fn copy_hunk(&mut self, from: DiffSide) -> Result<(), String> {
        self.copy_hunk_at_row(from, self.current_row)
    }

    /// Copies the hunk at a row captured by a retained view action. The
    /// current row may change later in the same frame before the owner applies
    /// that action.
    pub(crate) fn copy_hunk_at_row(
        &mut self,
        from: DiffSide,
        row: Option<usize>,
    ) -> Result<(), String> {
        if !self.large_file_tier.editable() {
            return Err(self.large_file_tier.explanation().into());
        }
        if self.external_conflict != [false, false] {
            return Err("Resolve external-change conflict before merging".into());
        }
        let c = self.fresh_comparison()?;
        let row = row.ok_or("Select a difference first")?;
        let hi = c
            .navigation
            .row_to_hunk
            .get(row)
            .and_then(|x| *x)
            .ok_or("Current row is not a difference")?;
        let h = &c.hunks[hi];
        let mut replacement = Vec::new();
        let mut replacement_lines = Vec::new();
        let mut destination = Vec::new();
        for r in &c.rows[h.start_row..h.end_row] {
            if let Some(n) = visual_to_source(r, from) {
                replacement_lines.push(n);
                replacement.push(source_line(
                    match from {
                        DiffSide::Left => self.left.source(),
                        DiffSide::Right => self.right.source(),
                    },
                    n,
                ));
            }
            if let Some(n) = visual_to_source(r, other(from)) {
                destination.push(n);
            }
        }
        if !source_lines_contiguous(&replacement_lines) || !source_lines_contiguous(&destination) {
            return Err("This difference is not a contiguous source-line hunk".into());
        }
        let start = destination
            .first()
            .copied()
            .unwrap_or_else(|| insertion_line(&c.rows, h.start_row, other(from)));
        let edit = LineEdit {
            start,
            delete_count: destination.len(),
            replacement,
        };
        let before_ignored = match other(from) {
            DiffSide::Left => self.left.ignored_line_ranges().to_vec(),
            DiffSide::Right => self.right.ignored_line_ranges().to_vec(),
        };
        let source_selection_cleared = self
            .source_line_selection
            .is_some_and(|selection| selection.side == other(from));
        match other(from) {
            DiffSide::Left => self.left.apply_edits(std::slice::from_ref(&edit))?,
            DiffSide::Right => self.right.apply_edits(std::slice::from_ref(&edit))?,
        };
        let target_document = match other(from) {
            DiffSide::Left => &mut self.left,
            DiffSide::Right => &mut self.right,
        };
        let invalidated = target_document.take_ignored_range_invalidation();
        let bookmarks_invalidated = target_document.take_bookmark_invalidation();
        let ignored_changed = before_ignored != target_document.ignored_line_ranges();
        if ignored_changed {
            self.annotation_revision = self.annotation_revision.wrapping_add(1);
        }
        if invalidated {
            self.annotation_notice = Some(
                "Ignored ranges intersecting the copied edit were cleared; unaffected ranges were retained."
                    .into(),
            );
        }
        if source_selection_cleared {
            self.annotation_notice =
                Some("The copied edit cleared selection on the changed source side.".into());
        }
        if bookmarks_invalidated {
            self.annotation_notice = Some(
                "The copied edit replaced bookmarked source lines; those bookmarks were cleared."
                    .into(),
            );
        }
        self.map_manual_alignments_after_edit(other(from), &edit);
        if self
            .source_line_selection
            .is_some_and(|selection| selection.side == other(from))
        {
            self.source_line_selection = None;
        }
        if self
            .pending_alignment
            .is_some_and(|pending| pending.side == other(from))
        {
            self.pending_alignment = None;
        }
        self.row_measurements = Default::default();
        self.schedule_compare();
        Ok(())
    }

    fn fresh_comparison(&self) -> Result<&TextComparisonResult, String> {
        if !self.comparison_is_fresh() {
            return Err("Comparison or ignored-line projection is still calculating".into());
        }
        self.comparison
            .as_ref()
            .ok_or_else(|| "Comparison is still calculating".to_string())
    }

    pub fn comparison_is_fresh(&self) -> bool {
        if self.recalculating || self.recalculate_at.is_some() {
            return false;
        }
        let Some(comparison) = self.comparison.as_ref() else {
            return false;
        };
        !comparison.is_stale(
            self.left.source_id(),
            self.right.source_id(),
            self.left.revision,
            self.right.revision,
            self.rules.revision,
            self.annotation_revision,
        )
    }

    fn map_manual_alignments_after_edit(&mut self, side: DiffSide, edit: &LineEdit) {
        let mut invalidated = false;
        self.manual_alignments.retain_mut(|anchor| {
            let endpoint = match side {
                DiffSide::Left => &mut anchor.left_line,
                DiffSide::Right => &mut anchor.right_line,
            };
            match map_source_line(*endpoint, edit) {
                Some(mapped) => {
                    *endpoint = mapped;
                    true
                }
                None => {
                    invalidated = true;
                    false
                }
            }
        });
        if invalidated {
            self.alignment_error =
                Some("Manual alignments intersecting the copied edit were cleared.".into());
        }
        self.manual_alignment_source_revisions = (self.left.revision, self.right.revision);
    }
    pub fn save(&mut self, side: DiffSide) -> bool {
        let (doc, path, err) = match side {
            DiffSide::Left => (
                &mut self.left,
                self.left_path.as_deref(),
                &mut self.left_error,
            ),
            DiffSide::Right => (
                &mut self.right,
                self.right_path.as_deref(),
                &mut self.right_error,
            ),
        };
        let was_dirty = doc.is_dirty();
        let result = path
            .ok_or_else(|| anyhow::anyhow!("Choose a path before saving"))
            .and_then(|p| doc.save(p));
        *err = result.as_ref().err().map(ToString::to_string);
        if result.is_ok() && was_dirty {
            self.saved_filesystem_mutation = true;
        }
        result.is_ok()
    }

    /// Saves one memory side to an explicitly chosen destination while
    /// retaining its memory origin and pathless document identity.
    pub fn save_as_memory(&mut self, side: DiffSide, path: &Path) -> bool {
        if self.origin != TextCompareOrigin::Memory {
            let error = "Save As is only available for in-memory text".to_string();
            match side {
                DiffSide::Left => self.left_error = Some(error),
                DiffSide::Right => self.right_error = Some(error),
            }
            return false;
        }
        let (document, error) = match side {
            DiffSide::Left => (&mut self.left, &mut self.left_error),
            DiffSide::Right => (&mut self.right, &mut self.right_error),
        };
        let result = document.save_as_exact_utf8(path);
        *error = result.as_ref().err().map(ToString::to_string);
        result.is_ok()
    }

    /// A checked file save must replace its reviewed source. A memory save
    /// requires a chosen path and retains the original pathless document.
    pub fn save_checked(
        &mut self,
        side: DiffSide,
        memory_destination: Option<&Path>,
        expected: Option<&SaveIdentity>,
        current: impl Fn() -> bool,
    ) -> Result<SaveIdentity, String> {
        let (document, source, error, conflict) = match side {
            DiffSide::Left => (&mut self.left, &self.left_path, &mut self.left_error, self.external_conflict[0]),
            DiffSide::Right => (&mut self.right, &self.right_path, &mut self.right_error, self.external_conflict[1]),
        };
        let dirty = document.is_dirty();
        let result = match (self.origin, memory_destination, source.as_deref()) {
            _ if conflict => Err("Resolve the external change before saving.".to_owned()),
            (TextCompareOrigin::FileBacked, None, Some(path)) if expected.is_some() => document
                .save_checked(path, false, expected, current)
                .map_err(|error| format!("{}: {error:#}", path.display())),
            (TextCompareOrigin::Memory, Some(path), None) => document
                .save_checked(path, true, expected, current)
                .map_err(|error| format!("{}: {error:#}", path.display())),
            _ => Err("The save destination does not match this document.".to_owned()),
        };
        *error = result.as_ref().err().cloned();
        if result.is_ok() && dirty && self.origin == TextCompareOrigin::FileBacked {
            self.saved_filesystem_mutation = true;
        }
        result
    }
    pub fn has_dirty(&self) -> bool {
        self.left.is_dirty() || self.right.is_dirty()
    }
}

pub const MEMORY_TEXT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MEMORY_TEXT_MAX_LINES: usize = 100_000;

/// Rejects oversized input before it enters a retained comparison. Content is
/// never truncated or silently normalized.
pub fn validate_memory_text(source: &str) -> Result<(), String> {
    if source.len() > MEMORY_TEXT_MAX_BYTES {
        return Err(format!(
            "Text input exceeds the {} MiB per-side limit",
            MEMORY_TEXT_MAX_BYTES / (1024 * 1024)
        ));
    }
    let lines = memory_text_line_count(source);
    if lines > MEMORY_TEXT_MAX_LINES {
        return Err(format!(
            "Text input exceeds the {MEMORY_TEXT_MAX_LINES}-line per-side limit"
        ));
    }
    Ok(())
}

fn memory_text_line_count(source: &str) -> usize {
    if source.is_empty() {
        return 0;
    }
    let bytes = source.as_bytes();
    let mut lines = 1usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                lines = lines.saturating_add(1);
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
            }
            b'\n' => lines = lines.saturating_add(1),
            _ => {}
        }
        index += 1;
    }
    lines
}
fn other(s: DiffSide) -> DiffSide {
    match s {
        DiffSide::Left => DiffSide::Right,
        DiffSide::Right => DiffSide::Left,
    }
}

fn bookmark_side_order(side: DiffSide) -> u8 {
    match side {
        DiffSide::Left => 0,
        DiffSide::Right => 1,
    }
}
fn source_line(s: &str, n: usize) -> String {
    s.lines().nth(n).unwrap_or_default().to_owned()
}
fn source_lines_contiguous(lines: &[usize]) -> bool {
    lines.windows(2).all(|pair| pair[1] == pair[0] + 1)
}
fn map_source_line(line: usize, edit: &LineEdit) -> Option<usize> {
    let end = edit.start.checked_add(edit.delete_count)?;
    if edit.delete_count == 0 {
        if edit.start <= line {
            line.checked_add(edit.replacement.len())
        } else {
            Some(line)
        }
    } else if line < edit.start {
        Some(line)
    } else if line >= end {
        line.checked_add(edit.replacement.len())?
            .checked_sub(edit.delete_count)
    } else {
        None
    }
}
fn insertion_line(rows: &[AlignedDiffRow], at: usize, side: DiffSide) -> usize {
    rows[..at]
        .iter()
        .rev()
        .find_map(|r| visual_to_source(r, side))
        .map_or(0, |n| n + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for_text_comparison(model: &mut TextViewModel) {
        for _ in 0..500 {
            model.poll();
            if !model.recalculating
                && (model.comparison_is_fresh() || model.comparison_error.is_some())
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            !model.recalculating
                && (model.comparison_is_fresh() || model.comparison_error.is_some()),
            "text comparison reached a terminal state"
        );
    }

    #[test]
    fn diff_preferences_seed_the_first_comparison_without_changing_sources() {
        for (ignore_whitespace, case_sensitive, equal) in [
            (false, true, false),
            (true, true, false),
            (false, false, false),
            (true, false, true),
        ] {
            let settings = DiffConfigV1 {
                ignore_whitespace,
                case_sensitive,
                wrap_text: true,
                syntax_highlighting: false,
                pane_split: 0.65,
                ..Default::default()
            };
            let mut model =
                TextViewModel::new_memory("Alpha Beta".into(), "alphabeta".into(), &settings)
                    .unwrap();
            wait_for_text_comparison(&mut model);
            let result = model.comparison.as_ref().unwrap();
            assert_eq!(result.equal_under_rules, equal);
            assert!(!result.raw_equal);
            assert_eq!(model.left.source(), "Alpha Beta");
            assert_eq!(model.right.source(), "alphabeta");
            assert!(model.wrap);
            assert!(!model.syntax);
            assert_eq!(model.splitter, 0.65);
        }
    }

    #[test]
    fn memory_text_constructor_preserves_exact_sources_and_uses_text_engine() {
        let left = "α\0\u{200b}\r\nsame\r\n\nlast\r".to_string();
        let right = "α\0\u{200b}\r\nsame\r\n\nchanged\r".to_string();
        let mut model =
            TextViewModel::new_memory(left.clone(), right.clone(), &DiffConfigV1::default())
                .unwrap();
        assert_eq!(model.origin, TextCompareOrigin::Memory);
        assert_eq!(model.left_path, None);
        assert_eq!(model.right_path, None);
        assert_eq!(model.left.source(), left);
        assert_eq!(model.right.source(), right);
        wait_for_text_comparison(&mut model);
        assert!(!model.comparison.as_ref().unwrap().hunks.is_empty());

        let empty =
            TextViewModel::new_memory(String::new(), String::new(), &Default::default()).unwrap();
        assert_eq!(empty.left.source(), "");
        assert_eq!(empty.right.source(), "");

        model.swap_sides();
        assert_eq!(model.origin, TextCompareOrigin::Memory);
        assert_eq!(model.left.source(), right);
        assert_eq!(model.right.source(), left);
    }

    #[test]
    fn memory_text_disconnect_does_not_retire_a_scheduled_comparison() {
        let mut model = TextViewModel::new_memory(
            "left".into(),
            "right".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        model.receiver = Some(receiver);
        model.schedule_compare();
        model.recalculate_at = Some(Instant::now() + Duration::from_secs(30));
        model.poll();
        assert!(model.recalculating);
        assert!(model.comparison_error.is_none());

        model.recalculate_at = None;
        model.poll();
        assert!(!model.recalculating);
        assert!(model.comparison_error.is_some());
    }

    #[test]
    fn memory_text_limits_reject_without_truncating_or_mutating_existing_sources() {
        let mut model =
            TextViewModel::new_memory("left".into(), "right".into(), &Default::default()).unwrap();
        let before = (
            model.left.source().to_owned(),
            model.right.source().to_owned(),
            model.left.revision,
            model.right.revision,
        );
        let oversized = "x".repeat(MEMORY_TEXT_MAX_BYTES + 1);
        assert!(validate_memory_text(&oversized).is_err());
        assert!(validate_memory_text(&"\n".repeat(MEMORY_TEXT_MAX_LINES)).is_err());
        assert!(
            model
                .replace_memory_sources("accepted".into(), oversized)
                .is_err()
        );
        assert_eq!(model.left.source(), before.0);
        assert_eq!(model.right.source(), before.1);
        assert_eq!(model.left.revision, before.2);
        assert_eq!(model.right.revision, before.3);
    }

    #[test]
    fn memory_text_replacement_rejects_old_comparison_and_invalidates_alignment() {
        let mut model =
            TextViewModel::new_memory("a\nb".into(), "a\nb".into(), &Default::default()).unwrap();
        wait_for_text_comparison(&mut model);
        model
            .set_manual_alignments(vec![ManualTextAlignment {
                left_line: 0,
                right_line: 0,
            }])
            .unwrap();
        let previous_revision = model.left.revision;
        let old_generation = model.generation;
        assert!(
            model
                .replace_memory_sources("changed\nb".into(), "a\nb".into())
                .unwrap()
        );
        assert!(model.generation > old_generation);
        assert_eq!(model.left.revision, previous_revision + 1);
        assert!(model.manual_alignments.is_empty());
        assert!(model.comparison.is_none());
        wait_for_text_comparison(&mut model);
        let result = model.comparison.as_ref().unwrap();
        assert_eq!(result.left_revision, model.left.revision);
        assert_eq!(result.right_revision, model.right.revision);
        assert!(!model.saved_filesystem_mutation);
    }

    #[test]
    fn memory_text_hunk_copy_and_undo_use_document_revision_owner() {
        let original_left = "prefix\r\nleft\nsuffix\r";
        let original_right = "prefix\r\nright\nsuffix\r";
        let mut model = TextViewModel::new_memory(
            original_left.into(),
            original_right.into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| {
                matches!(
                    row.kind,
                    crate::diff::text_compare::DiffRowKind::Modified
                        | crate::diff::text_compare::DiffRowKind::Deleted
                        | crate::diff::text_compare::DiffRowKind::Inserted
                )
            })
            .unwrap();
        model.current_row = Some(row);
        model.copy_hunk(DiffSide::Left).unwrap();
        assert_eq!(model.right.source(), original_left);
        assert!(model.right.is_dirty());
        model.active_side = DiffSide::Right;
        assert!(model.undo());
        assert_eq!(model.right.source(), original_right);
    }

    #[test]
    fn ignored_lines_restore_raw_text_and_exclude_only_the_selected_side() {
        let original_left = "keep\nextra\nend";
        let original_right = "keep\nend";
        let mut model = TextViewModel::new_memory(
            original_left.into(),
            original_right.into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        model.select_source_line(DiffSide::Left, 1, false);
        model.ignore_selected_lines().unwrap();
        assert_eq!(model.left.source(), original_left);
        assert_eq!(model.right.source(), original_right);
        wait_for_text_comparison(&mut model);
        let comparison = model.comparison.as_ref().unwrap();
        assert!(!comparison.raw_equal);
        assert!(comparison.equal_under_rules);
        assert!(comparison.rows.iter().any(|row| {
            row.kind == crate::diff::text_compare::DiffRowKind::Ignored
                && row.left == Some(1)
                && row.right.is_none()
        }));
        assert!(comparison.navigation.all_difference_rows.is_empty());
        assert!(!model.left.is_dirty());
        assert!(!model.right.is_dirty());
        assert!(!model.saved_filesystem_mutation);

        model.restore_selected_ignored_lines().unwrap();
        assert_eq!(model.left.source(), original_left);
        assert_eq!(model.right.source(), original_right);
        wait_for_text_comparison(&mut model);
        assert!(!model.comparison.as_ref().unwrap().equal_under_rules);
        model.select_source_line(DiffSide::Right, 0, false);
        model.ignore_selected_lines().unwrap();
        assert!(model.clear_ignored_ranges());
        assert!(model.left.ignored_line_ranges().is_empty());
        assert!(model.right.ignored_line_ranges().is_empty());
    }

    #[test]
    fn ignored_lines_merge_adjacent_ranges_and_restore_a_middle_selection_as_a_split() {
        let mut model = TextViewModel::new_memory(
            "a\nb\nc\nd\ne".into(),
            "a\nb\nc\nd\ne".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        model.select_source_line(DiffSide::Left, 1, false);
        model.ignore_selected_lines().unwrap();
        model.select_source_line(DiffSide::Left, 2, false);
        model.ignore_selected_lines().unwrap();
        model.select_source_line(DiffSide::Left, 3, false);
        model.ignore_selected_lines().unwrap();
        assert_eq!(
            model.left.ignored_line_ranges(),
            &[crate::diff::text_compare::IgnoredLineRange { start: 1, end: 4 }]
        );
        let source = model.left.source().to_owned();
        model.select_source_line(DiffSide::Left, 2, false);
        model.restore_selected_ignored_lines().unwrap();
        assert_eq!(model.left.source(), source);
        assert_eq!(
            model.left.ignored_line_ranges(),
            &[
                crate::diff::text_compare::IgnoredLineRange { start: 1, end: 2 },
                crate::diff::text_compare::IgnoredLineRange { start: 3, end: 4 },
            ]
        );
    }

    #[test]
    fn ignored_lines_mouse_and_keyboard_selection_use_source_coordinates() {
        let mut model = TextViewModel::new_memory(
            "one\ntwo\nthree\nfour".into(),
            "one\ntwo\nthree\nfour".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        assert!(model.select_source_line(DiffSide::Left, 1, false));
        assert!(model.move_source_selection(DiffSide::Left, 2, true));
        assert_eq!(
            model.source_line_selection,
            Some(SourceLineSelection {
                source_id: model.left.source_id(),
                revision: model.left.revision,
                side: DiffSide::Left,
                anchor_line: 1,
                focus_line: 3,
                start: 1,
                end: 4,
            })
        );
        assert!(model.move_source_selection(DiffSide::Left, -1, true));
        assert_eq!(
            model.source_line_selection.unwrap().start..model.source_line_selection.unwrap().end,
            1..3
        );
        model.select_source_line(DiffSide::Right, 2, false);
        assert_eq!(model.source_line_selection.unwrap().side, DiffSide::Right);
        assert_eq!(
            model.source_line_selection.unwrap().source_id,
            model.right.source_id()
        );
    }

    #[test]
    fn m3c_selected_raw_source_text_keeps_exact_bytes_and_ignored_lines() {
        let original = "α\r\nignored\r\nlast\n";
        let mut model =
            TextViewModel::new_memory(original.into(), "right".into(), &DiffConfigV1::default())
                .unwrap();
        wait_for_text_comparison(&mut model);
        model.select_source_line(DiffSide::Left, 1, false);
        model.ignore_selected_lines().unwrap();
        let selected = model.selected_raw_source_text().unwrap();
        assert_eq!(selected.side, DiffSide::Left);
        assert_eq!(selected.source_id, model.left.source_id());
        assert_eq!(selected.revision, model.left.revision);
        assert_eq!(selected.text, "ignored\r\n");
        assert_eq!(model.left.source(), original);

        model
            .left
            .replace_source("changed\r\nignored\r\nlast\n".into())
            .unwrap();
        assert!(
            model
                .selected_raw_source_text()
                .err()
                .unwrap()
                .contains("selection is stale")
        );
    }

    #[test]
    fn m3c_bookmarks_navigate_by_row_and_side_without_moving_the_active_hunk() {
        let mut model = TextViewModel::new_memory(
            "same\nleft change".into(),
            "same\nright change".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let difference_row = model
            .comparison
            .as_ref()
            .unwrap()
            .navigation
            .all_difference_rows[0];
        model.current_row = Some(difference_row);
        model.projection_mode = RowProjectionMode::DifferencesOnly;
        model.projection_context = 0;

        let annotation_revision = model.annotation_revision;
        let left_revision = model.left.revision;
        let right_revision = model.right.revision;
        model.select_source_line(DiffSide::Left, 0, false);
        assert!(model.toggle_bookmark_at_selection().unwrap());
        model.select_source_line(DiffSide::Right, 0, false);
        assert!(model.toggle_bookmark_at_selection().unwrap());
        assert_eq!(model.annotation_revision, annotation_revision);
        assert_eq!(model.left.revision, left_revision);
        assert_eq!(model.right.revision, right_revision);
        assert!(!model.left.is_dirty() && !model.right.is_dirty());
        model.source_line_selection = None;

        model.navigate_bookmark(true).unwrap();
        assert_eq!(
            model.source_line_selection.unwrap().side,
            DiffSide::Left,
            "left wins a same-row tie"
        );
        assert_eq!(model.source_line_selection.unwrap().focus_line, 0);
        assert_eq!(model.current_row, Some(difference_row));
        assert_eq!(model.projection_mode, RowProjectionMode::All);
        assert!(model.projection_notice.is_some());

        model.navigate_bookmark(true).unwrap();
        assert_eq!(model.source_line_selection.unwrap().side, DiffSide::Right);
        assert_eq!(model.current_row, Some(difference_row));
        assert!(model.navigate_bookmark(true).is_err());
        model.navigate_bookmark(false).unwrap();
        assert_eq!(model.source_line_selection.unwrap().side, DiffSide::Left);
        assert_eq!(model.current_row, Some(difference_row));
    }

    #[test]
    fn m3c_bookmarks_follow_swaps_and_source_replacement() {
        let mut model = TextViewModel::new_memory(
            "left\nsecond".into(),
            "right\nsecond".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        model.left.toggle_bookmark(0);
        model.right.toggle_bookmark(1);
        model.swap_sides();
        assert!(model.left.is_bookmarked(1));
        assert!(model.right.is_bookmarked(0));

        let preserved_right = model.right.source().to_owned();
        model
            .replace_memory_sources("replacement left".into(), preserved_right)
            .unwrap();
        assert!(model.left.bookmarks().is_empty());
        assert!(model.right.is_bookmarked(0));
        assert!(
            model
                .annotation_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("bookmarks"))
        );

        let directory = tempfile::tempdir().unwrap();
        let left_path = directory.path().join("left.txt");
        let right_path = directory.path().join("right.txt");
        let replacement_path = directory.path().join("replacement.txt");
        fs::write(&left_path, "left\nline").unwrap();
        fs::write(&right_path, "right\nline").unwrap();
        fs::write(&replacement_path, "reloaded\ntext").unwrap();
        let mut file_model = TextViewModel::load(
            &TextCompareState {
                left: Some(left_path),
                right: Some(right_path),
                relative_path: None,
                origin: TextCompareOrigin::FileBacked,
            },
            &DiffConfigV1::default(),
        )
        .unwrap();
        file_model.left.toggle_bookmark(0);
        file_model.right.toggle_bookmark(1);
        let reloaded = crate::diff::text_file::load_text_file(replacement_path).unwrap();
        file_model
            .reload_external(DiffSide::Left, &reloaded)
            .unwrap();
        assert!(file_model.left.bookmarks().is_empty());
        assert!(file_model.right.is_bookmarked(1));
        assert!(
            file_model
                .annotation_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("bookmarks"))
        );
    }

    #[test]
    fn m3c_projection_changes_are_presentation_only_and_refresh_limited_find() {
        let mut model = TextViewModel::new_memory(
            "same\nleft change".into(),
            "same\nright change".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        model.find_query = "same".into();
        model.find_projection_only = true;
        model.refresh_find();
        assert!(!model.find_matches.is_empty());
        let row_ids: Vec<_> = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.id)
            .collect();
        let hunk_ids: Vec<_> = model
            .comparison
            .as_ref()
            .unwrap()
            .hunks
            .iter()
            .map(|hunk| hunk.id)
            .collect();
        let rules_revision = model.rules.revision;
        let annotation_revision = model.annotation_revision;

        model.set_row_projection(RowProjectionMode::DifferencesOnly, 0);
        assert!(model.find_matches.is_empty());
        model.set_row_projection(RowProjectionMode::IdenticalOnly, 0);
        assert!(!model.find_matches.is_empty());
        model.set_row_projection(RowProjectionMode::All, usize::MAX);
        assert_eq!(
            model.projection_context,
            text_compare::MAX_ROW_PROJECTION_CONTEXT
        );
        assert_eq!(model.rules.revision, rules_revision);
        assert_eq!(model.annotation_revision, annotation_revision);
        assert!(!model.recalculating);
        assert_eq!(
            model
                .comparison
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            row_ids
        );
        assert_eq!(
            model
                .comparison
                .as_ref()
                .unwrap()
                .hunks
                .iter()
                .map(|hunk| hunk.id)
                .collect::<Vec<_>>(),
            hunk_ids
        );

        model.find_projection_only = false;
        model.set_row_projection(RowProjectionMode::DifferencesOnly, 0);
        model.refresh_find();
        model.navigate_find(true);
        assert_eq!(model.projection_mode, RowProjectionMode::All);
        assert!(model.projection_notice.is_some());
    }

    #[test]
    fn m3c_find_matches_refresh_after_annotation_publication_and_stale_targets_are_cancelled() {
        let source = "head\nnoise\nsentinel";
        let mut model =
            TextViewModel::new_memory(source.into(), source.into(), &DiffConfigV1::default())
                .unwrap();
        wait_for_text_comparison(&mut model);
        model.find_query = "sentinel".into();
        model.refresh_find();
        assert_eq!(model.find_matches.len(), 2);
        assert!(model.find_matches.iter().all(|matched| matched.row == 2));
        model.navigate_find(true);
        assert_eq!(model.pending_scroll_request().unwrap().row(), 2);

        let mut invalid_rules = model.rules.clone();
        invalid_rules.unimportant_sections.push("(".into());
        model.set_rules(invalid_rules);
        assert!(model.find_matches.is_empty());
        assert!(model.pending_scroll_request().is_none());
        model.navigate_find(true);
        assert!(model.pending_scroll_request().is_none());
        wait_for_text_comparison(&mut model);
        assert!(model.comparison_error.is_some());
        model.navigate_find(true);
        assert!(model.pending_scroll_request().is_none());

        let mut valid_rules = model.rules.clone();
        valid_rules.unimportant_sections.clear();
        model.set_rules(valid_rules);
        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        assert_eq!(model.find_matches.len(), 2);
        assert!(model.find_matches.iter().all(|matched| matched.row == 2));

        assert!(model.select_source_line(DiffSide::Left, 1, false));
        model.ignore_selected_lines().unwrap();
        assert!(model.pending_scroll_request().is_none());
        model.navigate_find(true);
        assert!(model.pending_scroll_request().is_none());
        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        assert_eq!(model.find_matches.len(), 2);
        assert_eq!(model.find_query, "sentinel");
        assert!(model.find_matches.iter().all(|matched| matched.row == 3));

        assert!(model.select_source_line(DiffSide::Right, 1, false));
        model.ignore_selected_lines().unwrap();
        wait_for_text_comparison(&mut model);
        let sentinel_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        assert_eq!(sentinel_row, 3);
        assert_eq!(model.find_matches.len(), 2);
        assert!(
            model
                .find_matches
                .iter()
                .all(|matched| matched.row == sentinel_row)
        );
        model.navigate_find(true);
        assert_eq!(model.pending_scroll_request().unwrap().row(), sentinel_row);

        assert!(model.select_source_line(DiffSide::Left, 1, false));
        model.restore_selected_ignored_lines().unwrap();
        assert!(model.pending_scroll_request().is_none());
        wait_for_text_comparison(&mut model);
        assert_eq!(model.find_matches.len(), 2);
        assert!(model.find_matches.iter().all(|matched| matched.row == 3));
        assert!(model.select_source_line(DiffSide::Right, 1, false));
        model.restore_selected_ignored_lines().unwrap();
        assert!(model.pending_scroll_request().is_none());
        wait_for_text_comparison(&mut model);
        let restored_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        assert_eq!(restored_row, 2);
        assert_eq!(model.find_matches.len(), 2);
        assert!(
            model
                .find_matches
                .iter()
                .all(|matched| matched.row == restored_row)
        );
        model.navigate_find(true);
        assert_eq!(model.pending_scroll_request().unwrap().row(), restored_row);
    }

    #[test]
    fn m3c_scroll_reveal_requires_exact_measurements_and_preserves_newer_requests() {
        let mut model = TextViewModel::new_memory(
            "same\nleft change".into(),
            "same\nright change".into(),
            &DiffConfigV1::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let comparison = model.comparison.as_ref().unwrap();
        let target = comparison
            .rows
            .iter()
            .position(|row| row.kind == text_compare::DiffRowKind::Equal)
            .unwrap();
        let row_count = comparison.rows.len();
        model.set_row_projection(RowProjectionMode::DifferencesOnly, 0);
        assert!(!model.projected_rows().contains(&target));
        model.scroll.left_vertical = 321.0;
        model.request_scroll_row(Some(target));
        assert_eq!(model.projection_mode, RowProjectionMode::All);
        assert_eq!(model.pending_scroll_row, Some(target));
        assert_eq!(model.scroll.left_vertical, 321.0);

        let key = measure_key(false, 100.0, 100.0);
        let projected = model.projected_rows();
        model.row_measurements.rebuild(
            key.clone(),
            projected.clone(),
            row_count,
            vec![20.0; projected.len()],
        );
        let first = model.pending_scroll_request().unwrap();
        assert!(model.accept_pending_scroll_request(first, &key));
        assert_eq!(model.pending_scroll_row, None);

        model.request_scroll_row(Some(target));
        let captured = model.pending_scroll_request().unwrap();
        model.request_scroll_row(Some(target));
        let newer = model.pending_scroll_request().unwrap();
        assert_ne!(captured, newer, "even the same-row re-request is distinct");
        assert!(!model.accept_pending_scroll_request(captured, &key));
        assert_eq!(model.pending_scroll_request(), Some(newer));
        assert!(model.accept_pending_scroll_request(newer, &key));

        model.request_scroll_row(Some(row_count + 1));
        assert_eq!(model.pending_scroll_row, None);
        assert!(
            model
                .projection_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("no longer exists"))
        );
    }

    #[test]
    fn ignored_lines_preserve_gap_during_final_hunk_copy_and_undo() {
        let left = "keep\nnoise\nleft";
        let right = "keep\nother\nright";
        let mut model =
            TextViewModel::new_memory(left.into(), right.into(), &Default::default()).unwrap();
        wait_for_text_comparison(&mut model);
        for side in [DiffSide::Left, DiffSide::Right] {
            model.select_source_line(side, 1, false);
            model.ignore_selected_lines().unwrap();
        }
        wait_for_text_comparison(&mut model);
        let final_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        model.current_row = Some(final_row);
        model.copy_hunk(DiffSide::Left).unwrap();
        assert_eq!(model.right.source(), "keep\nother\nleft");
        assert_eq!(model.left.source(), left);
        assert_eq!(
            model.right.ignored_line_ranges(),
            &[crate::diff::text_compare::IgnoredLineRange { start: 1, end: 2 }]
        );

        let mixed_left = "keep\r\nnoise\nleft\r";
        let mixed_right = "keep\r\nother\nright\r";
        let mut mixed =
            TextViewModel::new_memory(mixed_left.into(), mixed_right.into(), &Default::default())
                .unwrap();
        wait_for_text_comparison(&mut mixed);
        for side in [DiffSide::Left, DiffSide::Right] {
            mixed.select_source_line(side, 1, false);
            mixed.ignore_selected_lines().unwrap();
        }
        wait_for_text_comparison(&mut mixed);
        let final_row = mixed
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        mixed.current_row = Some(final_row);
        mixed.copy_hunk(DiffSide::Left).unwrap();
        assert_eq!(mixed.right.source(), "keep\r\nother\nleft\r");
        assert_eq!(mixed.left.source(), mixed_left);
        assert_eq!(
            mixed.right.ignored_line_ranges(),
            &[crate::diff::text_compare::IgnoredLineRange { start: 1, end: 2 }]
        );
        model.active_side = DiffSide::Right;
        assert!(model.undo());
        assert_eq!(model.right.source(), right);
        assert_eq!(
            model.right.ignored_line_ranges(),
            &[crate::diff::text_compare::IgnoredLineRange { start: 1, end: 2 }]
        );
    }

    #[test]
    fn ignored_lines_follow_sources_on_swap_and_preserve_unchanged_side_selection() {
        let mut model = TextViewModel::new_memory(
            "left\nnoise\nend".into(),
            "right\nnoise\nend".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        model.select_source_line(DiffSide::Left, 1, false);
        model.ignore_selected_lines().unwrap();
        wait_for_text_comparison(&mut model);
        model
            .set_manual_alignments(vec![ManualTextAlignment {
                left_line: 0,
                right_line: 0,
            }])
            .unwrap();
        model.swap_sides();
        assert_eq!(model.right.ignored_line_ranges().len(), 1);
        assert_eq!(model.source_line_selection.unwrap().side, DiffSide::Right);
        assert_eq!(model.manual_alignments[0].left_line, 0);
        assert_eq!(model.manual_alignments[0].right_line, 0);

        wait_for_text_comparison(&mut model);
        model.select_source_line(DiffSide::Right, 1, false);
        let preserved_id = model.right.source_id();
        let preserved_revision = model.right.revision;
        let right_source = model.right.source().to_owned();
        model
            .replace_memory_sources("replacement\nleft".into(), right_source)
            .unwrap();
        assert_eq!(model.source_line_selection.unwrap().side, DiffSide::Right);
        assert_eq!(model.right.source_id(), preserved_id);
        assert_eq!(model.right.revision, preserved_revision);
        assert_eq!(model.right.ignored_line_ranges().len(), 1);
        assert!(model.manual_alignments.is_empty());
        wait_for_text_comparison(&mut model);

        model.select_source_line(DiffSide::Left, 0, false);
        model.ignore_selected_lines().unwrap();
        let right_ranges = model.right.ignored_line_ranges().to_vec();
        let preserved_source = model.right.source().to_owned();
        model
            .replace_memory_sources("fully replaced left".into(), preserved_source)
            .unwrap();
        assert_eq!(model.right.source_id(), preserved_id);
        assert_eq!(model.right.revision, preserved_revision);
        assert!(model.source_line_selection.is_none());
        assert!(model.left.ignored_line_ranges().is_empty());
        assert_eq!(model.right.ignored_line_ranges(), right_ranges);
    }

    #[test]
    fn ignored_lines_reject_manual_anchors_and_stale_completions() {
        let mut model =
            TextViewModel::new_memory("a\nb\nc".into(), "a\nb\nc".into(), &Default::default())
                .unwrap();
        let initial_revision = model.annotation_revision;
        model.select_source_line(DiffSide::Left, 1, false);
        model.ignore_selected_lines().unwrap();
        assert!(model.annotation_revision > initial_revision);
        assert!(
            model
                .set_manual_alignments(vec![ManualTextAlignment {
                    left_line: 1,
                    right_line: 1,
                }])
                .unwrap_err()
                .contains("cannot be ignored")
        );
        wait_for_text_comparison(&mut model);
        assert!(
            model
                .add_manual_alignment(ManualTextAlignment {
                    left_line: 0,
                    right_line: 0,
                })
                .is_ok()
        );
        model.select_source_line(DiffSide::Left, 0, false);
        model.ignore_selected_lines().unwrap();
        assert!(model.manual_alignments.is_empty());
        assert!(
            model
                .alignment_error
                .as_deref()
                .is_some_and(|message| message.contains("cannot remain"))
        );

        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        assert_eq!(
            model.comparison.as_ref().unwrap().annotation_revision,
            model.annotation_revision
        );
        let previous = model.comparison.as_ref().unwrap().clone();
        let current_right = model.right.source().to_owned();
        model
            .replace_memory_sources("replacement\na\nc".into(), current_right)
            .unwrap();
        assert!(!model.comparison_is_fresh());
        assert!(previous.is_stale(
            model.left.source_id(),
            model.right.source_id(),
            model.left.revision,
            model.right.revision,
            model.rules.revision,
            model.annotation_revision,
        ));
        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        assert_eq!(
            model.comparison.as_ref().unwrap().left_source_id,
            model.left.source_id()
        );
    }

    #[test]
    fn m3d_alignment_begin_cancel_and_opposite_side_confirm_preserve_text_and_hunk() {
        let mut model = TextViewModel::new_memory(
            "head\nleft\nend".into(),
            "head\nright\nend".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let modified_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.kind == text_compare::DiffRowKind::Modified)
            .unwrap();
        model.set_current_row(Some(modified_row));
        let original = (
            model.left.source().to_owned(),
            model.right.source().to_owned(),
            model.left.revision,
            model.right.revision,
            model.left.is_dirty(),
            model.right.is_dirty(),
            model.annotation_revision,
            model.current_row,
        );

        assert!(model.select_source_line(DiffSide::Left, 0, false));
        model.begin_manual_alignment_from_selection().unwrap();
        assert_eq!(
            model.pending_alignment,
            Some(PendingTextAlignment {
                source_id: model.left.source_id(),
                revision: model.left.revision,
                side: DiffSide::Left,
                source_line: 0,
            })
        );
        assert!(model.cancel_manual_alignment());
        assert_eq!(model.pending_alignment, None);
        assert_eq!(model.annotation_revision, original.6);
        assert_eq!(model.current_row, original.7);
        assert_eq!(model.left.source(), original.0);
        assert_eq!(model.right.source(), original.1);
        assert!(model.select_source_line(DiffSide::Left, 0, false));
        model.begin_manual_alignment_from_selection().unwrap();
        assert!(model.select_source_line(DiffSide::Left, 2, false));
        assert!(!model.can_complete_manual_alignment_from_selection());
        assert!(
            model
                .complete_manual_alignment_from_selection()
                .unwrap_err()
                .contains("other side")
        );
        assert!(model.manual_alignments.is_empty());
        assert!(model.pending_alignment.is_some());

        assert!(model.select_source_line(DiffSide::Right, 0, false));
        assert!(model.can_complete_manual_alignment_from_selection());
        let accepted = model.complete_manual_alignment_from_selection().unwrap();
        assert_eq!(accepted.left_line, 0);
        assert_eq!(accepted.right_line, 0);
        assert_eq!(model.manual_alignments, vec![accepted]);
        assert_eq!(model.pending_alignment, None);
        assert_eq!(model.current_row, original.7);
        assert_eq!(model.left.source(), original.0);
        assert_eq!(model.right.source(), original.1);
        assert_eq!(model.left.revision, original.2);
        assert_eq!(model.right.revision, original.3);
        assert_eq!(model.left.is_dirty(), original.4);
        assert_eq!(model.right.is_dirty(), original.5);
        assert!(model.annotation_revision > original.6);

        wait_for_text_comparison(&mut model);
        assert!(model.select_source_line(DiffSide::Left, 2, false));
        model.begin_manual_alignment_from_selection().unwrap();
        let accepted_before_cancel = model.manual_alignments.clone();
        assert!(model.cancel_manual_alignment());
        assert_eq!(model.manual_alignments, accepted_before_cancel);
        assert_eq!(model.current_row, original.7);
        assert_eq!(model.left.source(), original.0);
        assert_eq!(model.right.source(), original.1);
        assert_eq!(model.left.revision, original.2);
        assert_eq!(model.right.revision, original.3);
    }

    #[test]
    fn m3d_alignment_rejects_ignored_stale_and_out_of_bounds_endpoints() {
        let mut model = TextViewModel::new_memory(
            "head\nleft\nend".into(),
            "head\nright\nend".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        model.schedule_compare();
        assert!(model.select_source_line(DiffSide::Left, 0, false));
        assert!(
            model
                .begin_manual_alignment_from_selection()
                .unwrap_err()
                .contains("calculating")
        );
        assert_eq!(model.pending_alignment, None);
        wait_for_text_comparison(&mut model);
        let existing = ManualTextAlignment {
            left_line: 0,
            right_line: 0,
        };
        model.set_manual_alignments(vec![existing]).unwrap();
        wait_for_text_comparison(&mut model);
        for side in [DiffSide::Left, DiffSide::Right] {
            assert!(model.select_source_line(side, 1, false));
            model.ignore_selected_lines().unwrap();
            wait_for_text_comparison(&mut model);
        }
        let comparison = model.comparison.as_ref().unwrap();
        assert!(!comparison.raw_equal);
        assert!(comparison.equal_under_rules);

        assert!(model.select_source_line(DiffSide::Left, 0, false));
        model.begin_manual_alignment_from_selection().unwrap();
        assert!(model.select_source_line(DiffSide::Right, 1, false));
        assert!(!model.can_complete_manual_alignment_from_selection());
        assert!(
            model
                .complete_manual_alignment_from_selection()
                .unwrap_err()
                .contains("Ignored source lines")
        );
        assert_eq!(model.manual_alignments, vec![existing]);
        assert_eq!(model.current_row, None);

        assert!(
            model
                .validate_manual_alignment_endpoint(
                    DiffSide::Left,
                    model.left.source_id(),
                    model.left.revision,
                    3,
                )
                .unwrap_err()
                .contains("outside the current source")
        );
        let pending = model.pending_alignment.unwrap();
        model.pending_alignment = Some(PendingTextAlignment {
            revision: pending.revision.wrapping_add(1),
            ..pending
        });
        assert!(model.select_source_line(DiffSide::Right, 0, false));
        assert!(
            model
                .complete_manual_alignment_from_selection()
                .unwrap_err()
                .contains("stale")
        );
        assert_eq!(model.manual_alignments, vec![existing]);
        assert_eq!(model.current_row, None);
        assert!(model.cancel_manual_alignment());
    }

    #[test]
    fn m3d_rule_excluded_blank_lines_reject_pending_and_direct_anchors() {
        let mut model = TextViewModel::new_memory(
            "head\n\nend".into(),
            "head\n \nend".into(),
            &Default::default(),
        )
        .unwrap();
        let mut rules = model.rules.clone();
        rules.ignore_blank_lines = true;
        model.set_rules(rules);
        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        let comparison = model.comparison.as_ref().unwrap();
        assert!(!comparison.raw_equal);
        assert!(comparison.equal_under_rules);

        let existing = ManualTextAlignment {
            left_line: 0,
            right_line: 0,
        };
        model.set_manual_alignments(vec![existing]).unwrap();
        wait_for_text_comparison(&mut model);

        assert!(model.select_source_line(DiffSide::Left, 1, false));
        assert!(
            model
                .begin_manual_alignment_from_selection()
                .unwrap_err()
                .contains("excluded by the current comparison rules")
        );
        assert_eq!(model.pending_alignment, None);

        assert!(model.select_source_line(DiffSide::Left, 0, false));
        model.begin_manual_alignment_from_selection().unwrap();
        assert!(model.select_source_line(DiffSide::Right, 1, false));
        assert!(
            model
                .complete_manual_alignment_from_selection()
                .unwrap_err()
                .contains("excluded by the current comparison rules")
        );
        assert_eq!(model.pending_alignment.unwrap().source_line, 0);

        let error = model
            .set_manual_alignments(vec![ManualTextAlignment {
                left_line: 1,
                right_line: 1,
            }])
            .unwrap_err();
        assert!(error.contains("excluded by the current comparison rules"));
        assert_eq!(model.manual_alignments, vec![existing]);
        assert_eq!(model.left.source(), "head\n\nend");
        assert_eq!(model.right.source(), "head\n \nend");
    }

    #[test]
    fn m3d_rule_change_clears_excluded_anchors_and_publishes_fresh_comparison() {
        let mut model = TextViewModel::new_memory(
            "head\n\nend".into(),
            "head\n \nend".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let anchor = ManualTextAlignment {
            left_line: 1,
            right_line: 1,
        };
        model.set_manual_alignments(vec![anchor]).unwrap();
        wait_for_text_comparison(&mut model);
        assert_eq!(model.manual_alignments, vec![anchor]);

        let raw_sources = (
            model.left.source().to_owned(),
            model.right.source().to_owned(),
        );
        let mut rules = model.rules.clone();
        rules.ignore_blank_lines = true;
        model.set_rules(rules);
        wait_for_text_comparison(&mut model);

        assert!(model.comparison_is_fresh());
        assert!(!model.recalculating);
        assert!(model.comparison_error.is_none());
        assert!(model.manual_alignments.is_empty());
        assert!(
            model
                .alignment_error
                .as_deref()
                .is_some_and(|error| error.contains("excluded by the current comparison rules"))
        );
        assert_eq!(model.left.source(), raw_sources.0);
        assert_eq!(model.right.source(), raw_sources.1);
        let result = model.comparison.as_ref().unwrap();
        assert!(!result.raw_equal);
        assert!(result.equal_under_rules);
        assert_eq!(result.annotation_revision, model.annotation_revision);
    }

    #[test]
    fn m3d_compare_errors_are_terminal_and_stale_errors_are_ignored() {
        let mut model = TextViewModel::from_test_text("left".into(), "right".into());
        let mut invalid_rules = model.rules.clone();
        invalid_rules.unimportant_sections.push("(".into());
        model.set_rules(invalid_rules);
        wait_for_text_comparison(&mut model);
        assert!(!model.recalculating);
        assert!(
            model
                .comparison_error
                .as_deref()
                .is_some_and(|error| error.contains("unimportant expression"))
        );

        let stale_stamp = CompareRequestStamp {
            generation: model.generation,
            left_source_id: model.left.source_id(),
            right_source_id: model.right.source_id(),
            left_revision: model.left.revision,
            right_revision: model.right.revision,
            rules_revision: model.rules.revision,
            annotation_revision: model.annotation_revision,
        };
        let mut current_rules = model.rules.clone();
        current_rules.unimportant_sections.clear();
        model.set_rules(current_rules);
        assert!(model.recalculating);
        assert!(model.comparison_error.is_none());

        let (tx, rx) = mpsc::channel();
        model.receiver = Some(rx);
        tx.send(CompareMessage {
            stamp: stale_stamp,
            result: Err("stale test error".into()),
        })
        .unwrap();
        model.poll();
        assert!(model.recalculating);
        assert!(model.comparison_error.is_none());

        wait_for_text_comparison(&mut model);
        assert!(model.comparison_is_fresh());
        assert!(model.comparison_error.is_none());
    }

    #[test]
    fn m3d_alignment_reveal_uses_exact_hidden_row_and_pending_source_follows_swap() {
        let mut model = TextViewModel::new_memory(
            "same\nleft\nend".into(),
            "same\nright\nend".into(),
            &Default::default(),
        )
        .unwrap();
        wait_for_text_comparison(&mut model);
        let anchor = ManualTextAlignment {
            left_line: 0,
            right_line: 0,
        };
        model.set_manual_alignments(vec![anchor]).unwrap();
        wait_for_text_comparison(&mut model);
        let modified_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.kind == text_compare::DiffRowKind::Modified)
            .unwrap();
        model.set_current_row(Some(modified_row));
        model.set_row_projection(RowProjectionMode::DifferencesOnly, 0);
        assert!(!model.projected_rows().contains(&0));
        model.reveal_manual_alignment(anchor).unwrap();
        assert_eq!(model.projection_mode, RowProjectionMode::All);
        assert_eq!(model.pending_scroll_row, Some(0));
        assert_eq!(model.current_row, Some(modified_row));
        assert!(
            model
                .projection_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("Showing all rows"))
        );

        model.set_row_projection(RowProjectionMode::DifferencesOnly, 0);
        assert!(model.select_source_line(DiffSide::Left, 0, false));
        model.begin_manual_alignment_from_selection().unwrap();
        model.reveal_pending_manual_alignment_origin().unwrap();
        assert_eq!(model.projection_mode, RowProjectionMode::All);
        assert_eq!(model.pending_scroll_row, Some(0));
        assert_eq!(model.current_row, Some(modified_row));
        assert!(model.cancel_manual_alignment());

        assert!(model.select_source_line(DiffSide::Left, 2, false));
        model.begin_manual_alignment_from_selection().unwrap();
        let pending_source_id = model.pending_alignment.unwrap().source_id;
        model.swap_sides();
        assert_eq!(model.pending_alignment.unwrap().side, DiffSide::Right);
        assert_eq!(
            model.pending_alignment.unwrap().source_id,
            pending_source_id
        );
        assert_eq!(
            model.pending_alignment.unwrap().source_id,
            model.right.source_id()
        );
        wait_for_text_comparison(&mut model);
        assert!(model.select_source_line(DiffSide::Left, 2, false));
        let swapped_anchor = model.complete_manual_alignment_from_selection().unwrap();
        assert_eq!(
            swapped_anchor,
            ManualTextAlignment {
                left_line: 2,
                right_line: 2,
            }
        );

        wait_for_text_comparison(&mut model);
        assert!(model.select_source_line(DiffSide::Left, 1, false));
        model.begin_manual_alignment_from_selection().unwrap();
        model
            .replace_memory_sources("replacement\nleft\nend".into(), "same\nright\nend".into())
            .unwrap();
        assert_eq!(model.pending_alignment, None);
        assert!(model.manual_alignments.is_empty());
        assert!(
            model
                .alignment_error
                .as_deref()
                .is_some_and(|message| message.contains("Replacing a source"))
        );
    }

    #[test]
    fn m3d_active_hunk_identity_survives_earlier_ignored_rows_before_copy() {
        let left = "same 0\nleft A\nsame 2\nleft B\nsame 4\nleft C\nend";
        let right = "same 0\nright A\nsame 2\nright B\nsame 4\nright C\nend";
        let mut model =
            TextViewModel::new_memory(left.into(), right.into(), &Default::default()).unwrap();
        wait_for_text_comparison(&mut model);
        let target_row = model
            .comparison
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.left == Some(5) && row.right == Some(5))
            .unwrap();
        model.set_current_row(Some(target_row));

        for line in [0, 2] {
            for side in [DiffSide::Left, DiffSide::Right] {
                assert!(model.select_source_line(side, line, false));
                model.ignore_selected_lines().unwrap();
            }
        }
        wait_for_text_comparison(&mut model);

        let ignored_row = model
            .current_row
            .expect("the unchanged source hunk maps through ignored-row insertion");
        assert_ne!(ignored_row, target_row);
        for line in [0, 2] {
            for side in [DiffSide::Left, DiffSide::Right] {
                assert!(model.select_source_line(side, line, false));
                model.restore_selected_ignored_lines().unwrap();
            }
        }
        wait_for_text_comparison(&mut model);
        assert_eq!(model.current_row, Some(target_row));
        assert!(model.left.ignored_line_ranges().is_empty());
        assert!(model.right.ignored_line_ranges().is_empty());

        for line in [0, 2] {
            for side in [DiffSide::Left, DiffSide::Right] {
                assert!(model.select_source_line(side, line, false));
                model.ignore_selected_lines().unwrap();
            }
        }
        wait_for_text_comparison(&mut model);

        let current_row = model
            .current_row
            .expect("the unchanged source hunk has one exact identity match");
        let comparison = model.comparison.as_ref().unwrap();
        assert_eq!(
            (
                comparison.rows[current_row].left,
                comparison.rows[current_row].right
            ),
            (Some(5), Some(5)),
            "the same complete source hunk survives preceding ignored-row insertions"
        );
        assert_ne!(current_row, target_row);
        model.copy_hunk(DiffSide::Left).unwrap();
        assert_eq!(
            model.right.source(),
            "same 0\nright A\nsame 2\nright B\nsame 4\nleft C\nend"
        );
        assert_eq!(model.left.source(), left);
    }

    #[test]
    fn m3d_active_hunk_invalidation_rejects_copy_after_membership_changes() {
        let left = "head\nleft one\nleft two\ntail";
        let right = "head\nright one\nright two\ntail";
        let mut model =
            TextViewModel::new_memory(left.into(), right.into(), &Default::default()).unwrap();
        wait_for_text_comparison(&mut model);
        let comparison = model.comparison.as_ref().unwrap();
        let first = comparison
            .rows
            .iter()
            .position(|row| row.left == Some(1) && row.right == Some(1))
            .unwrap();
        let second = comparison
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        assert_eq!(
            comparison.navigation.row_to_hunk[first], comparison.navigation.row_to_hunk[second],
            "adjacent changes start in the same logical hunk"
        );
        model.set_current_row(Some(second));

        for side in [DiffSide::Left, DiffSide::Right] {
            assert!(model.select_source_line(side, 1, false));
            model.ignore_selected_lines().unwrap();
        }
        wait_for_text_comparison(&mut model);
        assert_eq!(model.current_row, None);
        assert!(
            model
                .annotation_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("active difference changed"))
        );
        assert!(model.copy_hunk(DiffSide::Left).is_err());
        assert_eq!(model.left.source(), left);
        assert_eq!(model.right.source(), right);
    }

    #[test]
    fn memory_text_hunk_copy_at_eof_preserves_empty_and_terminal_newline_policy() {
        for (left, right, expected) in [
            ("a\nb", "a", "a\nb"),
            ("b", "", "b"),
            ("a\nb\n", "a\n", "a\nb\n"),
        ] {
            let mut model =
                TextViewModel::new_memory(left.into(), right.into(), &Default::default()).unwrap();
            wait_for_text_comparison(&mut model);
            let row = model
                .comparison
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .position(|row| {
                    matches!(
                        row.kind,
                        crate::diff::text_compare::DiffRowKind::Modified
                            | crate::diff::text_compare::DiffRowKind::Deleted
                            | crate::diff::text_compare::DiffRowKind::Inserted
                    )
                })
                .unwrap();
            model.current_row = Some(row);
            model.copy_hunk(DiffSide::Left).unwrap();
            assert_eq!(model.right.source(), expected);
        }
    }

    #[test]
    fn memory_text_reload_is_inert_and_save_as_keeps_memory_origin() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("saved text.txt");
        let mut model = TextViewModel::new_memory(
            "left\r\n".into(),
            "right\r\n\r\n".into(),
            &Default::default(),
        )
        .unwrap();
        model.left.replace_source("edited\r\n".into()).unwrap();
        let before = (model.left.source().to_owned(), model.left.revision);
        assert!(model.reload_files().is_err());
        assert_eq!(model.left.source(), before.0);
        assert_eq!(model.left.revision, before.1);
        assert!(model.save_as_memory(DiffSide::Left, &path));
        assert_eq!(fs::read(&path).unwrap(), b"edited\r\n");
        assert_eq!(model.origin, TextCompareOrigin::Memory);
        assert_eq!(model.left_path, None);
        assert!(!model.saved_filesystem_mutation);
        assert!(model.left_error.is_none());
        assert!(!model.has_dirty());

        model.left.replace_source("still edited".into()).unwrap();
        let saved_revision = model.left.saved_revision;
        let parent_file = directory.path().join("not a directory");
        fs::write(&parent_file, b"block").unwrap();
        assert!(!model.save_as_memory(DiffSide::Left, &parent_file.join("output.txt")));
        assert_eq!(model.left.saved_revision, saved_revision);
        assert!(model.left.is_dirty());
        assert_eq!(model.left.source(), "still edited");
    }

    #[test]
    fn memory_text_workspace_push_and_back_retain_previous_view_identity() {
        let mut workspace = DiffWorkspace::default();
        workspace.current_view = RetainedView {
            id: 761,
            view: DiffView::TextCompare(TextCompareState {
                left: None,
                right: Some("right".into()),
                relative_path: Some("child.txt".into()),
                origin: TextCompareOrigin::FileBacked,
            }),
        };
        assert!(
            workspace
                .open_memory_text("x\n".repeat(100_001), String::new())
                .is_err()
        );
        assert_eq!(workspace.current_view.id, 761);
        assert!(workspace.navigation_stack.is_empty());

        let (memory_id, model) = workspace
            .open_memory_text("left text".into(), "right text".into())
            .unwrap();
        assert_eq!(model.left.source(), "left text");
        assert_eq!(model.right.source(), "right text");
        assert_eq!(workspace.current_view.id, memory_id);
        assert_eq!(
            workspace.retained_views().map(|view| view.id).collect::<Vec<_>>(),
            [memory_id, 761]
        );
        assert!(matches!(
            &workspace.current_view.view,
            DiffView::TextCompare(state)
                if state.origin == TextCompareOrigin::Memory
                    && state.left.is_none()
                    && state.right.is_none()
        ));
        assert!(workspace.back());
        assert_eq!(workspace.current_view.id, 761);
        assert!(matches!(
            &workspace.current_view.view,
            DiffView::TextCompare(state)
                if state.origin == TextCompareOrigin::FileBacked
                    && state.left.is_none()
                    && state.right.as_deref() == Some(Path::new("right"))
                    && state.relative_path.as_deref() == Some(Path::new("child.txt"))
        ));
    }

    #[test]
    fn memory_text_missing_folder_child_side_remains_file_backed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("left.txt");
        fs::write(&path, "left").unwrap();
        let state = TextCompareState {
            left: Some(path),
            right: None,
            relative_path: Some("child.txt".into()),
            origin: TextCompareOrigin::FileBacked,
        };
        let mut model = TextViewModel::load(&state, &Default::default()).unwrap();
        assert_eq!(model.origin, TextCompareOrigin::FileBacked);
        assert_eq!(model.left.source(), "left");
        assert_eq!(model.right.source(), "");
        assert!(model.reload_files().is_ok());
        assert_eq!(model.origin, TextCompareOrigin::FileBacked);
    }
    #[test]
    fn swap_sides_round_trips_text_binary_and_folder() {
        for view in [
            DiffView::TextCompare(TextCompareState {
                left: Some("l".into()),
                right: Some("r".into()),
                relative_path: None,
                origin: TextCompareOrigin::FileBacked,
            }),
            DiffView::BinaryCompare(BinaryCompareState {
                left: Some("l".into()),
                right: Some("r".into()),
                relative_path: None,
            }),
            DiffView::FolderCompare(Box::new(FolderCompareState {
                left_root: "l".into(),
                right_root: "r".into(),
                ..Default::default()
            })),
        ] {
            let mut w = DiffWorkspace::default();
            w.left_visible = "left".into();
            w.right_visible = "right".into();
            w.current_view.view = view.clone();
            w.swap_sides().unwrap();
            w.swap_sides().unwrap();
            assert_eq!(w.current_view.view, view);
            assert_eq!(w.left_visible, "left");
            assert_eq!(w.right_visible, "right");
        }
    }
    #[test]
    fn validates_and_retains_inputs() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f");
        fs::write(&f, "x").unwrap();
        let mut w = DiffWorkspace::default();
        assert!(
            w.open_paths(f.display().to_string(), d.path().display().to_string())
                .is_err()
        );
        assert_eq!(w.left_visible, f.display().to_string());
    }
    #[test]
    fn picker_assignment_is_side_specific_exact_and_cancellation_is_noop() {
        let mut w = DiffWorkspace::default();
        w.left_visible = "left old".into();
        w.right_visible = "right old".into();
        w.left_normalized = Some("normalized-left".into());
        let view_id = w.current_view.id;
        w.assign_selected_path(DiffSide::Left, Some(PathBuf::from("folder/a file.txt")));
        assert_eq!(
            w.left_visible,
            PathBuf::from("folder/a file.txt").to_string_lossy()
        );
        assert_eq!(w.right_visible, "right old");
        w.assign_selected_path(DiffSide::Right, Some(PathBuf::from(r"\\server\share\a b")));
        assert_eq!(w.right_visible, r"\\server\share\a b");
        let snapshot = (
            w.left_visible.clone(),
            w.right_visible.clone(),
            w.left_normalized.clone(),
            w.current_view.id,
        );
        w.assign_selected_path(DiffSide::Left, None);
        assert_eq!(
            snapshot,
            (w.left_visible, w.right_visible, w.left_normalized, view_id)
        );
    }
    #[test]
    fn validates_file_file_folder_folder_and_rejects_mixed() {
        let d = tempfile::tempdir().unwrap();
        let dirs = [d.path().join("a"), d.path().join("b")];
        fs::create_dir_all(&dirs[0]).unwrap();
        fs::create_dir_all(&dirs[1]).unwrap();
        let files = [d.path().join("a.txt"), d.path().join("b.txt")];
        fs::write(&files[0], "a").unwrap();
        fs::write(&files[1], "b").unwrap();
        let mut w = DiffWorkspace::default();
        assert!(
            w.open_paths(
                files[0].to_string_lossy().into(),
                files[1].to_string_lossy().into()
            )
            .is_ok()
        );
        assert!(
            w.open_paths(
                dirs[0].to_string_lossy().into(),
                dirs[1].to_string_lossy().into()
            )
            .is_ok()
        );
        assert!(
            w.open_paths(
                files[0].to_string_lossy().into(),
                dirs[0].to_string_lossy().into()
            )
            .is_err()
        );
    }
    #[test]
    fn persisted_geometry_round_trips_and_corruption_falls_back() {
        let mut p = crate::diff::persistence::DiffPersistenceV1::default();
        p.window_size = Some([1000.0, 700.0]);
        p.window_position = Some([20.0, 30.0]);
        assert_eq!(
            validated_window_geometry(&p, [0.0, 0.0, 1920.0, 1080.0]),
            ([1000.0, 700.0], Some([20.0, 30.0]))
        );
        p.window_size = Some([f32::NAN, 1.0]);
        p.window_position = Some([5000.0, 5000.0]);
        assert_eq!(
            validated_window_geometry(&p, [0.0, 0.0, 1920.0, 1080.0]),
            ([900.0, 650.0], Some([1020.0, 430.0]))
        );
    }
    #[test]
    fn geometry_accepts_nominal_minimum_and_rejects_invalid_dimensions() {
        let screen = [0.0, 0.0, 1920.0, 1080.0];
        for size in [DIFF_MIN_SIZE, [800.0, 250.0], [1000.0, 700.0]] {
            let mut p = crate::diff::persistence::DiffPersistenceV1::default();
            p.window_size = Some(size);
            p.window_position = Some([30.0, 40.0]);
            assert_eq!(
                validated_window_geometry(&p, screen),
                (size, Some([30.0, 40.0]))
            );
        }
        for invalid in [
            [f32::NAN, 250.0],
            [f32::INFINITY, 250.0],
            [0.0, 250.0],
            [-1.0, 250.0],
            [800.0, 72.0],
            [800.0, 249.0],
            [399.0, 250.0],
        ] {
            let mut p = crate::diff::persistence::DiffPersistenceV1::default();
            p.window_size = Some(invalid);
            assert_eq!(validated_window_geometry(&p, screen).0, DIFF_DEFAULT_SIZE);
        }
    }

    #[test]
    fn geometry_rejects_non_finite_positions_and_clamps_oversized_sizes() {
        let screen = [10.0, 20.0, 1210.0, 820.0];
        let mut persistence = crate::diff::persistence::DiffPersistenceV1::default();
        persistence.window_size = Some([2000.0, 1000.0]);
        for position in [[f32::NAN, 30.0], [30.0, f32::INFINITY]] {
            persistence.window_position = Some(position);
            assert_eq!(
                validated_window_geometry(&persistence, screen),
                ([1200.0, 800.0], None)
            );
        }
    }
    #[test]
    fn geometry_corrects_offscreen_and_clamps_to_small_monitor() {
        let mut p = crate::diff::persistence::DiffPersistenceV1::default();
        p.window_size = Some([900.0, 650.0]);
        p.window_position = Some([5000.0, -5000.0]);
        assert_eq!(
            validated_window_geometry(&p, [10.0, 20.0, 310.0, 220.0]),
            ([300.0, 200.0], Some([10.0, 20.0]))
        );
        p.window_size = Some([300.0, 200.0]);
        p.window_position = Some([10.0, 20.0]);
        assert_eq!(
            validated_window_geometry(&p, [10.0, 20.0, 310.0, 220.0]),
            ([300.0, 200.0], Some([10.0, 20.0]))
        );
    }
    #[test]
    fn push_back_restores_same_folder_state() {
        let mut w = DiffWorkspace::default();
        w.current_view = RetainedView {
            id: 99,
            view: DiffView::FolderCompare(Box::new(FolderCompareState {
                left_root: "/left".into(),
                right_root: "/right".into(),
                path_filter: "rs".into(),
                ..Default::default()
            })),
        };
        w.push_file_compare("a".into(), Some("a".into()), None)
            .unwrap();
        assert!(w.back());
        assert_eq!(w.current_view.id, 99);
        assert!(matches!(&w.current_view.view,DiffView::FolderCompare(s)
            if s.path_filter=="rs" && s.left_root == Path::new("/left") && s.right_root == Path::new("/right")));
    }
    #[test]
    fn paired_binary_child_routes_to_binary_compare() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.bin");
        let right = temp.path().join("right.bin");
        fs::write(&left, [0, 1, 2]).unwrap();
        fs::write(&right, [3, 0, 4]).unwrap();
        let mut workspace = DiffWorkspace::default();
        workspace.current_view = RetainedView {
            id: 100,
            view: DiffView::FolderCompare(Box::default()),
        };
        workspace
            .push_file_compare("pair.bin".into(), Some(left.clone()), Some(right.clone()))
            .unwrap();
        assert!(matches!(
            &workspace.current_view.view,
            DiffView::BinaryCompare(state)
                if state.left.as_ref() == Some(&left) && state.right.as_ref() == Some(&right)
        ));
    }

    #[test]
    fn zip_routes_to_binary_without_content_inspection() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.zip");
        let right = temp.path().join("right.zip");
        fs::write(&left, "plain but archive-named").unwrap();
        fs::write(&right, "also plain").unwrap();
        let mut workspace = DiffWorkspace::default();
        workspace
            .open_paths(
                left.to_string_lossy().into(),
                right.to_string_lossy().into(),
            )
            .unwrap();
        assert!(matches!(
            workspace.current_view.view,
            DiffView::BinaryCompare(_)
        ));
    }

    #[test]
    fn complete_folder_state_is_retained_unchanged_across_child_back() {
        use crate::diff::folder_compare::{FolderEntry, FolderStatus};
        let mut folder = FolderCompareState {
            left_root: "/left".into(),
            right_root: "/right".into(),
            path_filter: "needle".into(),
            display_filter: FolderDisplayFilter::RightOnly,
            sort: FolderSortState {
                column: FolderSortColumn::LeftSize,
                descending: true,
            },
            ..Default::default()
        };
        folder.expanded_nodes.insert("dir".into());
        folder
            .selected_paths
            .extend([PathBuf::from("a"), PathBuf::from("b")]);
        folder.primary_selection = Some("b".into());
        folder.scroll_anchor = Some("b".into());
        folder.applied_scan_rules.includes = vec!["*.txt".into()];
        folder.applied_scan_rules.excludes = vec!["target/".into()];
        folder.model.entries.insert(
            "a".into(),
            FolderEntry {
                relative_path: "a".into(),
                left: None,
                right: None,
                metadata_status: FolderStatus::LeftOnly,
                effective_status: FolderStatus::LeftOnly,
                content_checked: true,
            },
        );
        let expected = folder.clone();
        let mut workspace = DiffWorkspace::default();
        workspace.current_view = RetainedView {
            id: 101,
            view: DiffView::FolderCompare(Box::new(folder)),
        };
        workspace
            .push_file_compare("child.txt".into(), Some("/left/child.txt".into()), None)
            .unwrap();
        assert_eq!(
            workspace.navigation_stack[0].view,
            DiffView::FolderCompare(Box::new(expected.clone()))
        );
        assert!(workspace.back());
        assert_eq!(
            workspace.current_view.view,
            DiffView::FolderCompare(Box::new(expected))
        );
    }

    #[test]
    fn scan_rule_drafts_are_validated_without_mutating_applied_rules_or_model() {
        use crate::diff::folder_compare::{FolderEntry, FolderStatus};
        let mut folder = FolderCompareState::default();
        folder.applied_scan_rules.excludes.push("target/".into());
        folder.model.entries.insert(
            "kept".into(),
            FolderEntry {
                relative_path: "kept".into(),
                left: None,
                right: None,
                metadata_status: FolderStatus::Identical,
                effective_status: FolderStatus::Identical,
                content_checked: false,
            },
        );
        let applied = folder.applied_scan_rules.clone();
        folder.draft_rules.include_rules = "../invalid".into();
        assert!(folder.validated_draft_scan_rules().is_err());
        assert!(!folder.rescan_required());
        assert_eq!(folder.applied_scan_rules, applied);
        assert!(folder.model.entries.contains_key("kept"));

        folder.draft_rules.include_rules = "*.tmp".into();
        folder.draft_rules.exclude_rules = "target/\n.git/".into();
        assert!(folder.rescan_required());
        assert_eq!(folder.applied_scan_rules, applied);
    }
    #[test]
    fn splitter_and_virtual_range_are_bounded() {
        assert_eq!(validated_splitter(f32::NAN), 0.5);
        assert_eq!(validated_splitter(0.02), 0.5);
        assert_eq!(validated_splitter(0.6), 0.6);
        let heights = vec![20.0; 100_000];
        let range = visible_row_range(&heights, 20_000.0, 400.0, 3);
        assert!(
            range.len() <= 27,
            "only visible rows plus overscan are laid out"
        );
        assert!(range.start > 0);
    }

    fn measure_key(wrap: bool, left_width: f32, right_width: f32) -> RowMeasureKey {
        RowMeasureKey {
            left_source_id: 0,
            right_source_id: 0,
            left_revision: 1,
            right_revision: 2,
            comparison_revision: 3,
            annotation_revision: 0,
            left_text_width_bits: left_width.to_bits(),
            right_text_width_bits: right_width.to_bits(),
            font_theme: 4,
            text_style: 5,
            display_config: 6,
            wrap,
            projection_mode: 0,
            projection_context: 3,
        }
    }

    #[test]
    fn measurement_cache_prefix_boundaries_within_rows_and_overscan() {
        let mut cache = RowMeasurementCache::default();
        cache.rebuild(
            measure_key(true, 100.0, 200.0),
            vec![2, 4, 7],
            8,
            [20.0, 30.0, 40.0],
        );
        assert_eq!(cache.offsets, [0.0, 20.0, 50.0, 90.0]);
        assert_eq!(cache.row_at_offset(0.0), (0, 0.0));
        assert_eq!(cache.row_at_offset(19.0), (0, 19.0));
        assert_eq!(cache.row_at_offset(20.0), (1, 0.0));
        assert_eq!(cache.row_at_offset(55.0), (2, 5.0));
        assert_eq!(cache.offset_for_row(2), 50.0);
        assert_eq!(cache.visible_range(50.0, 1.0, 1), 1..3);
        assert_eq!(cache.comparison_to_projected[4], Some(1));
    }

    #[test]
    fn measurement_cache_is_safe_for_empty_and_corrupt_input() {
        let mut empty = RowMeasurementCache::default();
        empty.rebuild(measure_key(true, 1.0, 1.0), vec![], 0, []);
        assert_eq!(empty.offsets, [0.0]);
        assert_eq!(empty.visible_range(100.0, 20.0, 4), 0..0);
        assert_eq!(empty.row_at_offset(f64::NAN), (0, 0.0));

        let mut corrupt = RowMeasurementCache::default();
        corrupt.rebuild(
            measure_key(true, 1.0, 1.0),
            vec![0, 1, 2, 3],
            4,
            [f32::NAN, -3.0, f32::INFINITY, 25.0],
        );
        assert_eq!(corrupt.heights, [20.0, 20.0, 20.0, 25.0]);
        assert!(corrupt.offsets.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn measurement_keys_invalidate_only_layout_inputs() {
        let base = measure_key(false, 300.0, 700.0);
        assert_ne!(base, measure_key(true, 300.0, 700.0));
        assert_ne!(base, measure_key(false, 301.0, 700.0));
        assert_ne!(base, measure_key(false, 300.0, 701.0));
        // Paint-only state has deliberately no representation in RowMeasureKey.
        let hover_or_selection_changed = base.clone();
        assert_eq!(base, hover_or_selection_changed);
    }

    #[test]
    fn very_large_cache_queries_and_navigation_remain_exact() {
        let count = 1_000_000;
        let mut cache = RowMeasurementCache::default();
        cache.rebuild(
            measure_key(true, 80.0, 500.0),
            (0..count).collect(),
            count,
            std::iter::repeat_n(20.0, count),
        );
        assert_eq!(cache.offset_for_row(900_000), 18_000_000.0);
        assert_eq!(cache.row_at_offset(18_000_007.0), (900_000, 7.0));
        assert!(cache.visible_range(18_000_000.0, 400.0, 4).len() <= 29);

        cache.set_height(0, 100.0);
        let mut scroll = TextScrollState::default();
        scroll.target_measured_row(2, &cache);
        assert_eq!(scroll.left_vertical, 120.0);
        scroll.drive_measured(DiffSide::Left, 0.0, 105.0, &cache);
        assert_eq!((scroll.aligned_row, scroll.within_row), (1, 5.0));
    }

    #[test]
    fn wrap_toggle_changes_geometry_key_and_preserves_horizontal_offsets() {
        let mut scroll = TextScrollState::default();
        scroll.set_sync(true, false);
        scroll.drive(DiffSide::Left, 123.0, 0.0, 20.0, false);
        let off = measure_key(false, 400.0, 400.0);
        let on = measure_key(true, 400.0, 400.0);
        assert_ne!(off, on);
        scroll.drive(DiffSide::Left, 0.0, 45.0, 20.0, true);
        scroll.drive(DiffSide::Left, 123.0, 45.0, 20.0, false);
        assert_eq!(scroll.left_horizontal, 123.0);
        assert_eq!(off, measure_key(false, 400.0, 400.0));
    }
    #[test]
    fn placeholder_mapping_and_anchor_use_source_coordinates() {
        use crate::diff::text_compare::{AlignedDiffRow, ChangeImportance, DiffRowKind};
        let row = AlignedDiffRow {
            id: 1,
            left: Some(4),
            right: None,
            kind: DiffRowKind::Deleted,
            importance: ChangeImportance::Important,
            left_ranges: vec![],
            right_ranges: vec![],
        };
        assert_eq!(visual_to_source(&row, DiffSide::Left), Some(4));
        assert_eq!(visual_to_source(&row, DiffSide::Right), None);
        assert_eq!(
            restore_anchor(
                &[row],
                ScrollAnchor {
                    side: DiffSide::Left,
                    source_line: 4,
                    offset: 0.0
                }
            ),
            0
        );
    }

    #[test]
    fn text_scroll_defaults_and_bidirectional_drivers() {
        let mut scroll = TextScrollState::default();
        assert!(scroll.sync_vertical && scroll.sync_horizontal);
        scroll.drive(DiffSide::Left, 12.0, 45.0, 20.0, false);
        assert_eq!(scroll.active_driver, DiffSide::Left);
        assert_eq!(scroll.offsets(DiffSide::Right), (12.0, 45.0));
        assert_eq!((scroll.aligned_row, scroll.within_row), (2, 5.0));
        scroll.drive(DiffSide::Right, 31.0, 87.0, 20.0, false);
        assert_eq!(scroll.active_driver, DiffSide::Right);
        assert_eq!(scroll.offsets(DiffSide::Left), (31.0, 87.0));
    }

    #[test]
    fn aligned_blank_rows_use_comparison_coordinates() {
        let rows = [AlignedDiffRow {
            id: 7,
            left: Some(3),
            right: None,
            kind: crate::diff::text_compare::DiffRowKind::Deleted,
            importance: crate::diff::text_compare::ChangeImportance::Important,
            left_ranges: vec![],
            right_ranges: vec![],
        }];
        let mut scroll = TextScrollState::default();
        scroll.drive(DiffSide::Left, 0.0, 13.0, 20.0, false);
        assert_eq!(scroll.aligned_row, 0);
        assert_eq!(
            visual_to_source(&rows[scroll.aligned_row], DiffSide::Right),
            None
        );
        assert_eq!(scroll.right_vertical, 13.0);
    }

    #[test]
    fn disabled_sync_preserves_independent_offsets_and_reenable_uses_driver() {
        let mut scroll = TextScrollState::default();
        scroll.set_sync(false, false);
        scroll.drive(DiffSide::Left, 10.0, 20.0, 20.0, false);
        scroll.drive(DiffSide::Right, 70.0, 80.0, 20.0, false);
        assert_eq!(scroll.offsets(DiffSide::Left), (10.0, 20.0));
        assert_eq!(scroll.offsets(DiffSide::Right), (70.0, 80.0));
        scroll.set_sync(true, true);
        assert_eq!(scroll.offsets(DiffSide::Left), (70.0, 80.0));
    }

    #[test]
    fn horizontal_sync_only_applies_unwrapped_and_wrap_preserves_x() {
        let mut scroll = TextScrollState::default();
        scroll.drive(DiffSide::Left, 44.0, 0.0, 20.0, false);
        scroll.drive(DiffSide::Left, 0.0, 20.0, 34.0, true);
        assert_eq!(scroll.left_horizontal, 44.0);
        assert_eq!(scroll.right_horizontal, 44.0);
        scroll.drive(DiffSide::Right, 91.0, 20.0, 20.0, false);
        assert_eq!(scroll.left_horizontal, 91.0);
    }

    #[test]
    fn x_offsets_remain_independent_and_follow_the_selected_driver_when_resynced() {
        let mut scroll = TextScrollState::default();
        scroll.set_sync(true, false);
        scroll.drive(DiffSide::Left, 125.0, 20.0, 20.0, false);
        scroll.drive(DiffSide::Right, 875.0, 40.0, 20.0, false);
        assert_eq!(
            (scroll.left_horizontal, scroll.right_horizontal),
            (125.0, 875.0)
        );
        assert_eq!(scroll.active_driver, DiffSide::Right);

        scroll.set_sync(true, true);
        assert_eq!(
            (scroll.left_horizontal, scroll.right_horizontal),
            (875.0, 875.0)
        );
        scroll.set_sync(true, false);
        scroll.set_driver(DiffSide::Left);
        scroll.drive(DiffSide::Left, 240.0, 60.0, 20.0, false);
        scroll.set_sync(true, true);
        assert_eq!(
            (scroll.left_horizontal, scroll.right_horizontal),
            (240.0, 240.0)
        );
    }

    #[test]
    fn wrapping_hides_x_offsets_and_unwrapping_restores_both_sides() {
        let mut scroll = TextScrollState::default();
        scroll.set_sync(true, false);
        scroll.drive(DiffSide::Left, 111.0, 0.0, 20.0, false);
        scroll.drive(DiffSide::Right, 999.0, 0.0, 20.0, false);
        scroll.drive(DiffSide::Left, 0.0, 34.0, 34.0, true);
        scroll.drive(DiffSide::Right, 0.0, 68.0, 34.0, true);
        assert!(scroll.wrapped);
        assert_eq!(
            (scroll.left_horizontal, scroll.right_horizontal),
            (111.0, 999.0)
        );
        scroll.drive(DiffSide::Right, 999.0, 68.0, 20.0, false);
        assert!(!scroll.wrapped);
        assert_eq!(
            (scroll.left_horizontal, scroll.right_horizontal),
            (111.0, 999.0)
        );
    }

    #[test]
    fn all_navigation_sources_share_an_aligned_target() {
        let mut scroll = TextScrollState::default();
        for target in [3, 17, 42] {
            // Difference, Find, and overview respectively.
            scroll.target_aligned_row(target, 20.0);
            assert_eq!(scroll.aligned_row, target);
            assert_eq!(scroll.left_vertical, scroll.right_vertical);
        }
    }

    #[test]
    fn serialized_scroll_state_excludes_transient_offsets() {
        let mut scroll = TextScrollState::default();
        scroll.drive(DiffSide::Right, 123.0, 456.0, 20.0, false);
        let json = serde_json::to_value(&scroll).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "sync_vertical": true,
                "sync_horizontal": true
            })
        );
    }
}
