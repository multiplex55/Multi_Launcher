//! Exact launcher result context actions.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedTarget {
    pub(super) revision: u64,
    pub(super) actions_version: u64,
    pub(super) index: usize,
    pub(super) action: Action,
    pub(super) row: multi_launcher::actions::CustomActionRowTarget,
}

pub(super) fn saved_target(
    result: &LauncherSearchResult,
    canonical: &[Action],
    revision: u64,
    actions_version: u64,
) -> Option<SavedTarget> {
    if result.origin != LauncherResultOrigin::Saved {
        return None;
    }
    let mut matches = canonical.iter().enumerate().filter(|(_, action)| **action == result.action);
    let (index, action) = matches.next()?;
    if matches.next().is_some() { return None; }
    Some(SavedTarget {
        revision,
        actions_version,
        index,
        action: action.clone(),
        row: multi_launcher::actions::custom_action_row_target(canonical, index)?,
    })
}

pub(super) fn snapshot_matches_target(
    target: &SavedTarget,
    canonical: &[Action],
    snapshot: &[Action],
    version: u64,
) -> bool {
    version == target.actions_version
        && snapshot == canonical
        && snapshot.get(target.index) == Some(&target.action)
        && multi_launcher::actions::custom_action_row_target(snapshot, target.index).as_ref() == Some(&target.row)
        && snapshot.iter().filter(|action| *action == &target.action).count() == 1
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    AppEdit(SavedTarget),
    AppRepair(SavedTarget),
    Favorite(Action),
    Pin { expected: Option<multi_launcher::history::HistoryPin>, remove: bool },
    RecomputePins,
    FolderAlias,
    FolderRemove,
    FolderRepair,
    BookmarkAlias,
    BookmarkRemove,
}

pub(super) fn app_choice(operation: &UniversalActionOperation, saved: Option<&SavedTarget>) -> Option<Choice> {
    let saved = saved?;
    match operation {
        UniversalActionOperation::UiIntent(UniversalUiIntent::EditCustomAction { index, action, row: Some(row) })
            if *index == saved.index && action == &saved.action && row == &saved.row => Some(Choice::AppEdit(saved.clone())),
        UniversalActionOperation::UiIntent(UniversalUiIntent::RepairCustomAction { index, action })
            if *index == saved.index && action == &saved.action => Some(Choice::AppRepair(saved.clone())),
        _ => None,
    }
}

pub(super) fn direct_kind(result: &LauncherSearchResult, folder_current: bool, bookmark_current: bool) -> (bool, bool) {
    (matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "folders") && folder_current,
     matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "bookmarks") && bookmark_current)
}

pub(super) fn authoring_choice(operation: &UniversalActionOperation, action: &Action, folder: bool, bookmark: bool) -> Option<Choice> {
    if !action_sheet::child_authoring_choice(operation, action, folder, bookmark) { return None; }
    match operation {
        UniversalActionOperation::UiIntent(UniversalUiIntent::OpenFolderAlias { .. }) => Some(Choice::FolderAlias),
        UniversalActionOperation::UiIntent(UniversalUiIntent::RepairFolderResult { .. }) => Some(Choice::FolderRepair),
        UniversalActionOperation::Command { command: Command::Storage(StorageCommand::FolderRemove(_)), .. } => Some(Choice::FolderRemove),
        UniversalActionOperation::UiIntent(UniversalUiIntent::OpenBookmarkAlias { .. }) => Some(Choice::BookmarkAlias),
        UniversalActionOperation::Command { command: Command::Storage(StorageCommand::BookmarkRemove(_)), .. } => Some(Choice::BookmarkRemove),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, app_choice, authoring_choice, direct_kind, saved_target, snapshot_matches_target};
    use super::super::{Action, LauncherResultOrigin, LauncherSearchResult};
    use multi_launcher::universal_actions::{ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry, UniversalUiIntent};
    use std::collections::HashMap;

    #[test]
    fn saved_app_context_uses_clicked_unique_full_row_and_rejects_stale_snapshots() {
        let a = Action { label: "A".into(), desc: "First".into(), action: "C:\\same.exe".into(), args: Some("--first".into()) };
        let b = Action { label: "B".into(), desc: "Second".into(), action: "C:\\same.exe".into(), args: Some("--second".into()) };
        let canonical = vec![a.clone(), b.clone()];
        let mut result = LauncherSearchResult { action: b.clone(), origin: LauncherResultOrigin::Saved, display_label: None, hide_description: false };
        let target = saved_target(&result, &canonical, 7, 11).unwrap();
        assert_eq!(target.index, 1);
        assert_eq!(target.action, b);
        let repair = |index, action| UniversalActionOperation::UiIntent(UniversalUiIntent::RepairCustomAction { index, action });
        assert_eq!(app_choice(&repair(1, b.clone()), Some(&target)), Some(Choice::AppRepair(target.clone())));
        assert!(app_choice(&repair(0, a.clone()), Some(&target)).is_none());
        assert!(app_choice(&repair(1, a.clone()), Some(&target)).is_none());
        let empty = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&empty, &empty, &canonical);
        let resolved = ActionTargetResolver.resolve(&b, &resolver);
        let mut context = ActionResolutionContext::new(ActionSurface::ContextMenu, "app B");
        context.custom_action_row = Some(target.row.clone());
        let choices: Vec<_> = UniversalActionRegistry.resolve(&resolved, &context).iter()
            .filter_map(|item| app_choice(&item.operation, Some(&target))).collect();
        assert_eq!(choices, vec![Choice::AppEdit(target.clone()), Choice::AppRepair(target.clone())]);
        let wrong_row = multi_launcher::actions::custom_action_row_target(&canonical, 0).unwrap();
        let wrong_edit = UniversalActionOperation::UiIntent(UniversalUiIntent::EditCustomAction {
            index: 1, action: b.clone(), row: Some(wrong_row),
        });
        assert!(app_choice(&wrong_edit, Some(&target)).is_none());
        assert!(snapshot_matches_target(&target, &canonical, &canonical, 11));
        assert!(!snapshot_matches_target(&target, &canonical, &canonical, 12));
        assert!(!snapshot_matches_target(&target, &canonical, &[b.clone(), a.clone()], 11));
        assert!(!snapshot_matches_target(&target, &canonical, &[a.clone(), b.clone(), b.clone()], 11));
        assert_ne!(saved_target(&result, &canonical, 8, 11).as_ref(), Some(&target));
        assert!(saved_target(&result, &[a, b.clone(), b], 7, 11).is_none());
        result.origin = LauncherResultOrigin::Provider("apps".into());
        assert!(saved_target(&result, &canonical, 7, 11).is_none());
    }
    #[test]
    fn direct_origin_requires_matching_live_provider() {
        let action = Action { label: "Fixture".into(), desc: "Folder".into(), action: "C:\\fixture".into(), args: None };
        let mut row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("folders".into()), display_label: None, hide_description: false };
        assert_eq!(direct_kind(&row, true, true), (true, false));
        assert_eq!(direct_kind(&row, false, true), (false, false));
        row.origin = LauncherResultOrigin::Provider("bookmarks".into());
        assert_eq!(direct_kind(&row, true, true), (false, true));
        row.origin = LauncherResultOrigin::Saved;
        assert_eq!(direct_kind(&row, true, true), (false, false));
        row.origin = LauncherResultOrigin::Missing { index: Some(0), epoch: 0 };
        assert_eq!(direct_kind(&row, true, true), (false, false));
    }

    #[test]
    fn context_menu_authoring_choices_are_typed_and_literal() {
        for (literal, folder) in [("C:\\fixture", true), ("https://example.test/Path", false)] {
            let action = Action { label: "Fixture".into(), desc: "Fixture".into(), action: literal.into(), args: None };
            let mut folders = HashMap::new(); let mut bookmarks = HashMap::new();
            if folder { folders.insert(literal.to_owned(), None); } else { bookmarks.insert(literal.to_owned(), None); }
            let resolver = ActionTargetResolverContext::new(&folders, &bookmarks, &[]);
            let target = ActionTargetResolver.resolve(&action, &resolver);
            let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "fixture");
            let selected: Vec<_> = UniversalActionRegistry.resolve(&target, &context).into_iter()
                .filter(|item| item.is_available() && item.effective_presentation(ActionSurface::ContextMenu).visible)
                .filter_map(|item| authoring_choice(&item.operation, &action, folder, !folder)).collect();
            if folder {
                assert!(selected.contains(&Choice::FolderAlias));
                assert!(selected.contains(&Choice::FolderRemove));
            } else {
                assert!(selected.contains(&Choice::BookmarkAlias));
                assert!(selected.contains(&Choice::BookmarkRemove));
            }
            assert!(UniversalActionRegistry.resolve(&target, &context).into_iter()
                .all(|item| authoring_choice(&item.operation, &action, !folder, folder).is_none()));
        }
    }
}
