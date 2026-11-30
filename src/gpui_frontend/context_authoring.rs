//! Exact direct Folder and Bookmark result context actions.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Favorite(Action),
    Pin { expected: Option<multi_launcher::history::HistoryPin>, remove: bool },
    RecomputePins,
    FolderAlias,
    FolderRemove,
    FolderRepair,
    BookmarkAlias,
    BookmarkRemove,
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
    use super::{Choice, authoring_choice, direct_kind};
    use super::super::{Action, LauncherResultOrigin, LauncherSearchResult};
    use multi_launcher::universal_actions::{ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext, UniversalActionRegistry};
    use std::collections::HashMap;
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
        row.origin = LauncherResultOrigin::Missing { index: Some(0) };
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
