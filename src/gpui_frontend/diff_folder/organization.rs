//! Folder alignment and exclusion drafts for the retained comparison.
use super::*;
use multi_launcher::diff::{
    folder_compare::{
        FolderAlignmentOverride, PathKeyPolicy, path_key, validate_alignment_overrides,
    },
    model::FolderRulesDraft,
};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    id: u64,
    generation: u64,
    selected: BTreeSet<PathBuf>,
    primary: Option<PathBuf>,
    pending: Option<(bool, PathBuf)>,
}

impl Target {
    pub(super) fn capture(id: u64, state: &FolderCompareState, generation: u64) -> Self {
        Self {
            id,
            generation,
            selected: state.selected_paths.clone(),
            primary: state.primary_selection.clone(),
            pending: state.pending_alignment.clone(),
        }
    }
}

#[derive(Clone, Copy)]
enum Exclusion {
    Exact,
    Extension,
    Subtree,
}

#[derive(Clone)]
enum Action {
    Start(bool),
    Confirm(bool),
    Cancel,
    Review,
    Remove(FolderAlignmentOverride),
    Clear,
    Exclude(Exclusion),
    Preview(OperationKind),
    EditFilters,
}

fn selected_endpoint(state: &FolderCompareState, rows: &[Row], left: bool) -> Option<PathBuf> {
    let path = state.primary_selection.as_ref()?;
    path_endpoint(state, rows, path, left)
}

fn path_endpoint(state: &FolderCompareState, rows: &[Row], path: &Path, left: bool) -> Option<PathBuf> {
    let row = rows.iter().find(|row| row.path == path)?;
    if !row.sides[if left { 0 } else { 1 }] {
        return None;
    }
    let mapping = state
        .alignment_overrides
        .iter()
        .find(|mapping| mapping.left_relative == path);
    Some(match mapping {
        Some(mapping) if !left => mapping.right_relative.clone(),
        _ => path.to_owned(),
    })
}

fn selected_rows<'a>(state: &FolderCompareState, rows: &'a [Row]) -> Option<Vec<&'a Row>> {
    if state.selected_paths.is_empty() {
        return None;
    }
    let rows: Vec<_> = rows
        .iter()
        .filter(|row| state.selected_paths.contains(&row.path))
        .collect();
    (rows.len() == state.selected_paths.len()).then_some(rows)
}

/// The operation planner accepts one relative path for both sides. An
/// override can redirect either endpoint, including within a selected tree.
pub(super) fn blocks_operation(state: &FolderCompareState) -> bool {
    if state.alignment_overrides.is_empty() {
        return false;
    }
    let key = |path: &Path| {
        path_key(path, PathKeyPolicy::Platform)
            .ok()
            .filter(|key| !key.is_empty())
    };
    let mut endpoints = Vec::new();
    for mapping in &state.alignment_overrides {
        let (Some(left), Some(right)) = (key(&mapping.left_relative), key(&mapping.right_relative))
        else {
            return true;
        };
        endpoints.push((left, right));
    }
    for selected in &state.selected_paths {
        let Some(selected) = key(selected) else {
            return true;
        };
        let selected = Path::new(&selected);
        if endpoints.iter().any(|(left, right)| {
            [Path::new(left), Path::new(right)]
                .into_iter()
                .any(|endpoint| selected.starts_with(endpoint) || endpoint.starts_with(selected))
        }) {
            return true;
        }
    }
    false
}

fn path_pattern(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn exclusion_draft(
    state: &FolderCompareState,
    rows: &[Row],
    kind: Exclusion,
) -> Option<FolderRulesDraft> {
    let rows = selected_rows(state, rows)?;
    let patterns: Vec<_> = rows
        .into_iter()
        .filter_map(|row| match kind {
            Exclusion::Exact => Some(path_pattern(&row.path)),
            Exclusion::Extension => row
                .path
                .extension()
                .filter(|ext| !ext.is_empty())
                .map(|ext| format!("*.{}", ext.to_string_lossy())),
            Exclusion::Subtree => row
                .directory
                .then(|| format!("{}/", path_pattern(&row.path).trim_end_matches('/'))),
        })
        .collect();
    if patterns.is_empty() {
        return None;
    }
    let mut draft = state.draft_rules.clone();
    let mut excludes: BTreeSet<_> = draft
        .exclude_rules
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    excludes.extend(patterns);
    draft.exclude_rules = excludes.into_iter().collect::<Vec<_>>().join("\n");
    Some(draft)
}

fn add_alignment(
    state: &mut FolderCompareState,
    left: bool,
    endpoint: PathBuf,
) -> Result<bool, String> {
    let Some((source_left, source)) = state.pending_alignment.clone() else {
        return Ok(false);
    };
    if source_left == left {
        return Ok(false);
    }
    let mapping = if source_left {
        FolderAlignmentOverride {
            left_relative: source,
            right_relative: endpoint,
        }
    } else {
        FolderAlignmentOverride {
            left_relative: endpoint,
            right_relative: source,
        }
    };
    let mut candidate = state.alignment_overrides.clone();
    candidate.push(mapping);
    state.alignment_overrides = validate_alignment_overrides(&candidate)?;
    state.pending_alignment = None;
    Ok(true)
}

fn refresh(state: &FolderCompareState, presentation: &mut FolderPresentation) {
    let loaded = LoadedFolder::new(state);
    presentation.generation = next_operation_id();
    presentation.rows = loaded.rows;
    presentation.counts = loaded.counts;
    presentation.reveal_anchor(state);
}

impl DiffView {
    pub(super) fn preview_toolbar_selection(
        &mut self,
        mount: MountIdentity,
        target: Rc<Target>,
        kind: OperationKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.organization_action(mount, target, Action::Preview(kind), None, window, cx);
    }

    fn organization_action(
        &mut self,
        mount: MountIdentity,
        target: Rc<Target>,
        action: Action,
        cell: Option<&PathCell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if folder_surface_blocked(self, window)
            || !self.callback_current(mount, window, cx)
            || self.action_blocked(cx)
            || self.folder_rescan_pending()
            || self.workspace.current_view.id != target.id
            || cell.is_some_and(|cell| !cell.current(self))
        {
            return;
        }
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else {
            return;
        };
        let Some(presentation) = self.folders.get(&target.id) else {
            return;
        };
        if &Target::capture(target.id, state, presentation.generation) != target.as_ref() {
            return;
        }

        if let Action::Preview(kind) = action {
            self.preview_folder_operation(target.id, kind, window, cx);
            return;
        }
        if let Action::EditFilters = action {
            self.edit_folder_rules(target.id, window, cx);
            return;
        }
        if let Action::Exclude(kind) = action {
            if let Some(draft) = exclusion_draft(state, &presentation.rows, kind) {
                if cell.is_some() {
                    self.update_folder(target.id, |state, _| state.draft_rules = draft);
                    cx.notify();
                } else {
                    self.edit_folder_rules_with_draft(target.id, draft, window, cx);
                }
            }
            return;
        }
        let endpoint = match action {
            Action::Start(left) | Action::Confirm(left) => {
                match cell {
                    Some(cell) => path_endpoint(state, &presentation.rows, &cell.path, left),
                    None => selected_endpoint(state, &presentation.rows, left),
                }
            }
            _ => None,
        };
        let mut changed = false;
        let mut selected_after = None;
        let mut error = None;
        self.update_folder(target.id, |state, presentation| {
            match action {
                Action::Start(left) => {
                    if let Some(path) = endpoint {
                        state.pending_alignment = Some((left, path));
                    }
                }
                Action::Confirm(left) => {
                    if let Some(path) = endpoint {
                        match add_alignment(state, left, path) {
                            Ok(value) => {
                                changed = value;
                                if value {
                                    selected_after = state
                                        .alignment_overrides
                                        .last()
                                        .map(|mapping| mapping.left_relative.clone());
                                }
                            }
                            Err(message) => error = Some(message),
                        }
                    }
                }
                Action::Cancel => state.pending_alignment = None,
                Action::Review => {
                    presentation.alignment_review_open = !presentation.alignment_review_open
                }
                Action::Remove(mapping) => {
                    let previous = state.alignment_overrides.len();
                    state.alignment_overrides.retain(|item| item != &mapping);
                    changed = state.alignment_overrides.len() != previous;
                    if changed {
                        state.pending_alignment = None;
                    }
                }
                Action::Clear => {
                    changed = !state.alignment_overrides.is_empty();
                    state.alignment_overrides.clear();
                    state.pending_alignment = None;
                }
                Action::Exclude(_) | Action::EditFilters | Action::Preview(_) => unreachable!(),
            }
            if changed {
                state.selected_paths.clear();
                state.primary_selection = None;
                state.scroll_anchor = None;
                refresh(state, presentation);
                if let Some(path) = selected_after.as_ref()
                    && presentation.rows.iter().any(|row| &row.path == path)
                {
                    apply_selection(
                        state,
                        &presentation.rows,
                        Some(path),
                        SelectionGesture::Click,
                    );
                    presentation.reveal_anchor(state);
                }
            }
        });
        self.error = error;
        cx.notify();
    }
}

// Alignment belongs to the clicked endpoint. File operations and exclusions
// retain the selection that was visible when the menu opened.
pub(super) fn path_menu(
    mut menu: PopupMenu,
    owner: &WeakEntity<DiffView>,
    cell: &PathCell,
    left: bool,
    cx: &App,
) -> PopupMenu {
    let Some(entity) = owner.upgrade() else { return menu };
    let view = entity.read(cx);
    let DomainView::FolderCompare(state) = &view.workspace.current_view.view else { return menu };
    let Some(presentation) = view.folders.get(&cell.id) else { return menu };
    if !cell.current(view) || view.action_blocked(cx) { return menu; }
    let target = Rc::new(Target::capture(cell.id, state, presentation.generation));
    let item = |label: String, enabled: bool, action: Action| {
        let owner = owner.clone();
        let target = target.clone();
        let cell = cell.clone();
        PopupMenuItem::new(label).disabled(!enabled).on_click(move |_, window, _| {
            if !enabled { return; }
            let owner = owner.clone();
            let target = target.clone();
            let cell = cell.clone();
            let action = action.clone();
            // The menu still owns focus during on_click. Its dismissal must
            // precede the normal owner and operation-preview checks.
            window.on_next_frame(move |window, app| {
                let _ = owner.update(app, |view, cx| {
                    view.organization_action(cell.mount, target, action, Some(&cell), window, cx);
                });
            });
        })
    };
    let present = path_endpoint(state, &presentation.rows, &cell.path, left).is_some();
    if present {
        menu = menu.item(item("Align With…".into(), true, Action::Start(left)));
    }
    if let Some(mapping) = state.alignment_overrides.iter().find(|m| m.left_relative == cell.path) {
        menu = menu.item(item("Remove alignment override".into(), true, Action::Remove(mapping.clone())));
    }
    if present && let Some((source_left, source)) = &target.pending && *source_left != left {
        menu = menu.item(item(format!("Confirm alignment with {}", source.display()), true, Action::Confirm(left)));
    }
    menu = menu.item(PopupMenuItem::separator());
    let aligned = blocks_operation(state);
    for (label, kind, source_left) in [
        ("Copy →", OperationKind::CopyRight, true),
        ("← Copy", OperationKind::CopyLeft, false),
        ("Delete Left…", OperationKind::DeleteLeft, true),
        ("Delete Right…", OperationKind::DeleteRight, false),
    ] {
        menu = menu.item(item(label.into(), !aligned && operation_available(state, source_left), Action::Preview(kind)));
    }
    menu = menu.item(PopupMenuItem::separator());
    let selected = selected_rows(state, &presentation.rows).unwrap_or_default();
    for (label, kind, enabled) in [
        ("Exclude exact relative path", Exclusion::Exact, true),
        ("Exclude matching extension", Exclusion::Extension,
            selected.iter().any(|row| row.path.extension().is_some_and(|ext| !ext.is_empty()))),
        ("Exclude selected folder subtree", Exclusion::Subtree, selected.iter().any(|row| row.directory)),
    ] {
        menu = menu.item(item(label.into(), enabled, Action::Exclude(kind)));
    }
    menu.item(item("Edit filters…".into(), true, Action::EditFilters))
}

fn button(
    id: String,
    label: String,
    enabled: bool,
    target: &Rc<Target>,
    action: Action,
    mount: MountIdentity,
    cx: &Context<DiffView>,
) -> AnyElement {
    let target = target.clone();
    Button::new(id)
        .label(label)
        .small()
        .tab_stop(true)
        .disabled(!enabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            view.organization_action(mount, target.clone(), action.clone(), None, window, cx);
        }))
        .into_any_element()
}

#[inline(never)]
pub(super) fn render(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> (AnyElement, Option<AnyElement>) {
    let target = Rc::new(Target::capture(id, state, presentation.generation));
    let mount = view.mount;
    let enabled = !view.action_blocked(cx) && !view.folder_rescan_pending();
    let left = selected_endpoint(state, &presentation.rows, true).is_some();
    let right = selected_endpoint(state, &presentation.rows, false).is_some();
    let selected = selected_rows(state, &presentation.rows);
    let mut controls = div().flex().items_center().gap_1().flex_shrink_0();
    if !state.selected_paths.is_empty() {
        let excludes = [
            ("Exclude exact relative path", Exclusion::Exact),
            ("Exclude matching extension", Exclusion::Extension),
            ("Exclude selected folder subtree", Exclusion::Subtree),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, kind))| {
            let available = selected.as_ref().is_some_and(|rows| match kind {
                Exclusion::Exact => true,
                Exclusion::Extension => rows
                    .iter()
                    .any(|row| row.path.extension().is_some_and(|ext| !ext.is_empty())),
                Exclusion::Subtree => rows.iter().any(|row| row.directory),
            });
            button(
                format!("diff-folder-exclude-{index}"),
                label.into(),
                enabled && available,
                &target,
                Action::Exclude(kind),
                mount,
                cx,
            )
        });
        controls = controls.child(div().flex().flex_shrink_0().gap_1().children(excludes));
    }
    let mut alignment = div().flex().flex_shrink_0().items_center().gap_1();
    if let Some((source_left, source)) = &state.pending_alignment {
        alignment = alignment.child(Label::new(format!(
            "Aligning {}: {}",
            if *source_left { "left" } else { "right" },
            source.display()
        )).whitespace_nowrap().flex_shrink_0());
        let destination_left = !*source_left;
        alignment = alignment
            .child(button(
                "diff-folder-confirm-alignment".into(),
                format!(
                    "Confirm with selected {}",
                    if destination_left { "left" } else { "right" }
                ),
                enabled && if destination_left { left } else { right },
                &target,
                Action::Confirm(destination_left),
                mount,
                cx,
            ))
            .child(button(
                "diff-folder-cancel-alignment".into(),
                "Cancel alignment".into(),
                enabled,
                &target,
                Action::Cancel,
                mount,
                cx,
            ));
    } else if !state.selected_paths.is_empty() {
        alignment = alignment
            .child(button(
                "diff-folder-align-left".into(),
                "Align left with…".into(),
                enabled && left,
                &target,
                Action::Start(true),
                mount,
                cx,
            ))
            .child(button(
                "diff-folder-align-right".into(),
                "Align right with…".into(),
                enabled && right,
                &target,
                Action::Start(false),
                mount,
                cx,
            ));
    }
    if !state.alignment_overrides.is_empty() || presentation.alignment_review_open {
        alignment = alignment.child(button(
            "diff-folder-review-alignments".into(),
            format!(
                "{} alignments ({})",
                if presentation.alignment_review_open {
                    "Hide"
                } else {
                    "Review"
                },
                state.alignment_overrides.len()
            ),
            enabled,
            &target,
            Action::Review,
            mount,
            cx,
        ));
    }
    controls = controls.child(alignment)
        .children(blocks_operation(state).then(|| {
            Label::new("Remove intersecting alignment overrides before copying or deleting these paths.")
                .whitespace_nowrap().flex_shrink_0()
        }));
    let review = presentation.alignment_review_open.then(|| {
        let entries =
            state
                .alignment_overrides
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, mapping)| {
                    let label = format!(
                        "{} ⇄ {}",
                        mapping.left_relative.display(),
                        mapping.right_relative.display()
                    );
                    div()
                        .id(("diff-folder-review-row", index))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new(label))
                        .child(button(
                            format!("diff-folder-remove-alignment-{index}"),
                            "Remove".into(),
                            enabled,
                            &target,
                            Action::Remove(mapping),
                            mount,
                            cx,
                        ))
                });
        div()
                .id("diff-folder-alignment-review")
                .flex()
                .flex_col()
                .min_h(px(0.))
                .flex_1()
                .max_h(px(120.))
                .overflow_y_scroll()
                .gap_1()
                .children(entries)
                .child(button(
                    "diff-folder-clear-alignments".into(),
                    "Clear all alignments".into(),
                    enabled && !state.alignment_overrides.is_empty(),
                    &target,
                    Action::Clear,
                    mount,
                    cx,
                ))
                .into_any_element()
    });
    (controls.into_any_element(), review)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diff::folder_compare::{EntryMetadata, EntrySide, FolderEntry};

    fn fixture() -> FolderCompareState {
        let mut state = FolderCompareState::default();
        for (path, kind, left, right, status) in [
            (
                "left.txt",
                EntryKind::File,
                true,
                false,
                FolderStatus::LeftOnly,
            ),
            (
                "right.md",
                EntryKind::File,
                false,
                true,
                FolderStatus::RightOnly,
            ),
            (
                "dir",
                EntryKind::Directory,
                true,
                true,
                FolderStatus::Identical,
            ),
            (
                "plain",
                EntryKind::File,
                true,
                true,
                FolderStatus::Identical,
            ),
        ] {
            let side = || EntrySide {
                path: path.into(),
                metadata: Some(EntryMetadata {
                    kind,
                    size: 0,
                    modified: None,
                    identity: None,
                }),
                error: None,
            };
            state.model.entries.insert(
                path.into(),
                FolderEntry {
                    relative_path: path.into(),
                    left: left.then(side),
                    right: right.then(side),
                    metadata_status: status,
                    effective_status: status,
                    content_checked: true,
                },
            );
        }
        state
    }

    #[::core::prelude::v1::test]
    fn toolbar_preview_receipt_rejects_selection_changes_and_rescans() {
        let mut state = fixture();
        state.selected_paths.insert("left.txt".into());
        let issued = Target::capture(1, &state, 2);
        assert_eq!(issued, Target::capture(1, &state, 2));
        assert_ne!(issued, Target::capture(1, &state, 3));
        state.selected_paths.clear();
        state.selected_paths.insert("right.md".into());
        assert_ne!(issued, Target::capture(1, &state, 2));
    }

    #[::core::prelude::v1::test]
    fn folder_path_clicks_require_the_same_view_generation_and_projected_row() {
        let state = fixture();
        let mut rows = project(&state);
        let index = rows.iter().position(|row| row.path == Path::new("plain")).unwrap();
        let cell = PathCell {
            mount: MountIdentity { generation: 1, session_epoch: 2 },
            id: 3, generation: 4, index, path: "plain".into(), directory: false,
        };
        assert_eq!(cell.activation(1), None);
        assert_eq!(cell.activation(2), Some(PathActivation::Open));
        assert_eq!(cell.activation(3), None);
        let directory = PathCell { directory: true, ..cell.clone() };
        assert_eq!(directory.activation(2), Some(PathActivation::Toggle));
        assert!(cell.matches(3, 4, &rows));
        assert!(!cell.matches(5, 4, &rows));
        assert!(!cell.matches(3, 5, &rows));
        rows[index].directory = true;
        assert!(!cell.matches(3, 4, &rows));
        rows[index].directory = false;
        rows[index].path = "other".into();
        assert!(!cell.matches(3, 4, &rows));
        assert!(!cell.matches(3, 4, &[]));
    }

    #[::core::prelude::v1::test]
    fn folder_path_menu_aligns_clicked_endpoint_but_operations_keep_selection() {
        let mut state = fixture();
        let rows = project(&state);
        let clicked = Path::new("right.md");
        assert!(!operation_available(&state, true));
        assert!(!operation_available(&state, false));
        assert!(exclusion_draft(&state, &rows, Exclusion::Exact).is_none());
        state.primary_selection = Some("left.txt".into());
        state.selected_paths.insert("left.txt".into());
        assert_eq!(path_endpoint(&state, &rows, clicked, false), Some(clicked.into()));
        assert_eq!(path_endpoint(&state, &rows, clicked, true), None);
        assert_eq!(selected_endpoint(&state, &rows, true), Some("left.txt".into()));
        assert!(operation_available(&state, true));
        assert!(!operation_available(&state, false));
        let draft = exclusion_draft(&state, &rows, Exclusion::Exact).unwrap();
        assert_eq!(draft.exclude_rules, "left.txt");
    }

    #[::core::prelude::v1::test]
    fn exclusion_drafts_cover_exact_extensions_and_directory_subtrees() {
        let mut state = fixture();
        state.draft_rules.exclude_rules = "*.tmp\n*.tmp".into();
        state.selected_paths = ["left.txt", "right.md", "dir", "plain"]
            .map(PathBuf::from)
            .into_iter()
            .collect();
        let rows = project(&state);
        let exact = exclusion_draft(&state, &rows, Exclusion::Exact).unwrap();
        let extensions = exclusion_draft(&state, &rows, Exclusion::Extension).unwrap();
        let subtree = exclusion_draft(&state, &rows, Exclusion::Subtree).unwrap();
        assert_eq!(exact.exclude_rules, "*.tmp\ndir\nleft.txt\nplain\nright.md");
        assert_eq!(extensions.exclude_rules, "*.md\n*.tmp\n*.txt");
        assert_eq!(subtree.exclude_rules, "*.tmp\ndir/");
        assert!(exact.validate().is_ok());
        assert_eq!(state.draft_rules.exclude_rules, "*.tmp\n*.tmp");
        assert!(state.applied_scan_rules.excludes.is_empty());
        state.selected_paths.insert("hidden".into());
        assert!(exclusion_draft(&state, &rows, Exclusion::Exact).is_none());
    }

    #[::core::prelude::v1::test]
    fn alignment_preview_uses_paired_endpoints_and_rejects_invalid_duplicates() {
        let mut state = fixture();
        state.pending_alignment = Some((true, "left.txt".into()));
        assert!(!add_alignment(&mut state, true, "plain".into()).unwrap());
        assert!(add_alignment(&mut state, false, "right.md".into()).unwrap());
        assert!(state.pending_alignment.is_none());
        state.primary_selection = Some("left.txt".into());
        let rows = project(&state);
        assert_eq!(
            selected_endpoint(&state, &rows, true),
            Some("left.txt".into())
        );
        assert_eq!(
            selected_endpoint(&state, &rows, false),
            Some("right.md".into())
        );
        let prior = state.alignment_overrides.clone();
        state.pending_alignment = Some((true, "left.txt".into()));
        assert!(add_alignment(&mut state, false, "plain".into()).is_err());
        assert_eq!(state.alignment_overrides, prior);
        assert!(state.pending_alignment.is_some());
        state.pending_alignment = Some((false, "right.md".into()));
        assert!(add_alignment(&mut state, true, "../escape".into()).is_err());
        assert_eq!(state.alignment_overrides, prior);
    }

    #[::core::prelude::v1::test]
    fn redirected_paths_never_plan_against_an_unrelated_same_name_file() {
        use multi_launcher::diff::model::{DiffWorkspace, PreparedPaths};

        let mut state = FolderCompareState::default();
        let side = |path: &str| EntrySide {
            path: path.into(),
            metadata: Some(EntryMetadata {
                kind: EntryKind::File,
                size: 0,
                modified: None,
                identity: None,
            }),
            error: None,
        };
        for (name, left, right) in [
            ("a", Some(side("left/a")), Some(side("right/a"))),
            ("b", None, Some(side("right/b"))),
        ] {
            state.model.entries.insert(
                name.into(),
                FolderEntry {
                    relative_path: name.into(),
                    left,
                    right,
                    metadata_status: FolderStatus::Different,
                    effective_status: FolderStatus::Different,
                    content_checked: true,
                },
            );
        }
        state.alignment_overrides.push(FolderAlignmentOverride {
            left_relative: "a".into(),
            right_relative: "b".into(),
        });
        for selected in ["a", "b", "a/child", "b/child"] {
            state.selected_paths = [selected.into()].into_iter().collect();
            assert!(blocks_operation(&state), "{selected}");
        }
        state.selected_paths = ["unrelated".into()].into_iter().collect();
        assert!(!blocks_operation(&state));

        let mut workspace = DiffWorkspace::default();
        workspace.adopt_prepared_paths(PreparedPaths::from_folder_rescan(state));
        let child = workspace.folder_child_source(Path::new("a")).unwrap();
        assert_eq!(child.labels(), ["left/a", "right/b"]);
        assert!(workspace.folder_child_source(Path::new("b")).is_none());
    }

    #[::core::prelude::v1::test]
    fn selected_ancestors_of_redirected_paths_are_blocked() {
        let mut state = FolderCompareState::default();
        state.alignment_overrides.push(FolderAlignmentOverride {
            left_relative: "left/tree/file".into(),
            right_relative: "right/tree/file".into(),
        });
        for path in [
            "left",
            "left/tree",
            "right",
            "right/tree",
            "right/tree/file/child",
        ] {
            state.selected_paths = [path.into()].into_iter().collect();
            assert!(blocks_operation(&state), "{path}");
        }
        state.selected_paths = ["left/tree/other".into()].into_iter().collect();
        assert!(!blocks_operation(&state));
    }
}
