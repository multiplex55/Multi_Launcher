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
    TempfileAlias { path: String, publication: u64 },
    FolderAlias,
    FolderRemove,
    FolderRepair,
    BookmarkAlias,
    BookmarkRemove,
}

pub(super) fn tempfile_choice(
    item: &multi_launcher::universal_actions::UniversalAction,
    publication: impl FnOnce(&str) -> Option<u64>,
) -> Option<Choice> {
    use multi_launcher::universal_actions::{ActionSafety, ActionTarget, action_ids};
    let UniversalActionOperation::UiIntent(UniversalUiIntent::OpenTempfileAlias { path }) = &item.operation else {
        return None;
    };
    if item.id != action_ids::TEMPFILE_SET_ALIAS || item.safety != ActionSafety::Normal
        || !matches!(&item.target, ActionTarget::Tempfile { path: target } if target == path)
    {
        return None;
    }
    Some(Choice::TempfileAlias { publication: publication(path)?, path: path.clone() })
}

impl RootWindow {
    pub(super) fn context_tempfile_publication(
        &self,
        receipt: &ContextFavoriteReceipt,
        path: &str,
        cx: &App,
    ) -> Option<u64> {
        let query = &receipt.invocation.history_query;
        if self.plugin_membership_uncertain
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "tempfile")
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || !tempfile_alias::admitted(&receipt.result, query, path,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        {
            return None;
        }
        let (row, _) = self.tempfile_search.receipt(receipt.generation, query, &receipt.result.action)?;
        row.is_search_open().then(|| self.tempfile_search.revision())
    }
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
    fn tempfile_context_alias_precedes_organization_and_requires_the_exact_live_list_path() {
        use super::tempfile_choice;
        use multi_launcher::universal_actions::{PinCapability, UniversalAction, action_ids};
        let path = "C:/owned/Café.txt";
        let query = "tmp list café";
        let result = LauncherSearchResult {
            action: Action { label: "Café.txt".into(), desc: "Tempfile".into(), action: path.into(), args: None },
            origin: LauncherResultOrigin::Provider("tempfile".into()),
            display_label: None,
            hide_description: false,
        };
        let aliases = HashMap::new();
        let target = ActionTargetResolver.resolve(&result.action,
            &ActionTargetResolverContext::new(&aliases, &aliases, &[]));
        let mut context = ActionResolutionContext::new(ActionSurface::ContextMenu, query);
        context.can_add_favorite = true;
        context.pin = PinCapability::Writable { is_pinned: false };
        let items = UniversalActionRegistry.resolve(&target, &context);
        let convert = |item: &UniversalAction, row: &LauncherSearchResult, query: &str, publication: Option<u64>| tempfile_choice(item, |candidate| {
            publication.filter(|_| super::tempfile_alias::admitted(row, query, candidate, None, None))
        });
        let alias = items.iter().find(|item| item.id == action_ids::TEMPFILE_SET_ALIAS).unwrap();
        let visible: Vec<_> = items.iter()
            .filter(|item| item.is_available() && item.effective_presentation(ActionSurface::ContextMenu).visible)
            .filter(|item| convert(item, &result, query, Some(7)).is_some()
                || [action_ids::RESULT_PIN, action_ids::RESULT_FAVORITE, action_ids::RESULT_RECOMPUTE_PINS].contains(&item.id))
            .map(|item| item.id.clone()).collect();
        assert_eq!(visible, [action_ids::TEMPFILE_SET_ALIAS, action_ids::RESULT_PIN,
            action_ids::RESULT_FAVORITE, action_ids::RESULT_RECOMPUTE_PINS]);
        let expected = Some(Choice::TempfileAlias { path: path.into(), publication: 7 });
        assert_eq!(convert(alias, &result, query, Some(7)), expected);
        assert_ne!(convert(alias, &result, query, Some(8)), expected);
        assert_eq!(convert(alias, &result, query, None), None);
        for other in ["tmp new", "tmp open", "tmp clear", "tmp rm café", "tmp alias café new"] {
            assert_eq!(convert(alias, &result, other, Some(7)), None);
        }
        let mut forged = alias.clone();
        forged.id = action_ids::TEMPFILE_DELETE;
        assert_eq!(convert(&forged, &result, query, Some(7)), None);
        forged = alias.clone();
        forged.operation = UniversalActionOperation::UiIntent(UniversalUiIntent::OpenTempfileAlias {
            path: "C:/owned/café.txt".into(),
        });
        assert_eq!(convert(&forged, &result, query, Some(7)), None);
        let mut saved = result.clone();
        saved.origin = LauncherResultOrigin::Saved;
        assert_eq!(convert(alias, &saved, query, Some(7)), None);
        for item in items.iter().filter(|item| item.id != alias.id) {
            assert_eq!(convert(item, &result, query, Some(7)), None);
        }
    }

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
