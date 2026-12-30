//! Exact launcher result context actions.
use super::*;

mod named_edit;
mod note_external;
mod temp_delete;
pub(super) use named_edit::{MacroEditTarget, SnippetEditTarget};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedTarget {
    pub(super) revision: u64,
    pub(super) actions_version: u64,
    pub(super) index: usize,
    pub(super) action: Action,
    pub(super) row: multi_launcher::actions::CustomActionRowTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SavedAssociationKind {
    Folder(multi_launcher::plugins::folders::FolderEntry),
    Bookmark(multi_launcher::plugins::bookmarks::BookmarkEntry),
}

/// The saved action and the independent canonical record it currently names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedAssociation {
    pub(super) saved: SavedTarget,
    canonical: Arc<[Action]>,
    pub(super) kind: SavedAssociationKind,
}

impl SavedAssociation {
    pub(super) fn is_folder(&self) -> bool { matches!(self.kind, SavedAssociationKind::Folder(_)) }
    pub(super) fn is_bookmark(&self) -> bool { matches!(self.kind, SavedAssociationKind::Bookmark(_)) }

    pub(super) fn live_record_current(
        &self,
        folders: Option<&multi_launcher::plugins::folders::FoldersPlugin>,
        bookmarks: Option<&multi_launcher::plugins::bookmarks::BookmarksPlugin>,
    ) -> bool {
        let target = self.saved.action.action.as_str();
        let targets = std::collections::HashSet::from([target]);
        match &self.kind {
            SavedAssociationKind::Folder(entry) => folders.and_then(|owner| owner.unique_search_target(target)).as_ref() == Some(entry)
                && bookmarks.is_none_or(|owner| !owner.search_aliases_lc(&targets).contains_key(target)),
            SavedAssociationKind::Bookmark(entry) => bookmarks.and_then(|owner| owner.unique_search_target(target)).as_ref() == Some(entry)
                && (target.starts_with("folder:") || folders.is_none_or(|owner| !owner.search_aliases_lc(&targets).contains_key(target))),
        }
    }

    /// Check the persisted saved row as well as the live catalog before publication.
    pub(super) fn persisted_current(&self, root: &std::path::Path) -> bool {
        let Ok((version, loaded)) = multi_launcher::actions::read_actions_snapshot(root.join(add_action::ACTIONS_FILE)) else { return false; };
        let rows = match loaded {
            multi_launcher::common::persistence::LoadState::Missing
            | multi_launcher::common::persistence::LoadState::Empty => Vec::new(),
            multi_launcher::common::persistence::LoadState::Loaded(rows) => rows,
        };
        snapshot_matches_target(&self.saved, &self.canonical, &rows, version)
    }

    pub(super) fn folder_row(entry: &multi_launcher::plugins::folders::FolderEntry) -> Action {
        Action { label: entry.alias.clone().unwrap_or_else(|| entry.label.clone()), desc: entry.path.clone(),
            action: entry.path.clone(), args: None }
    }

    pub(super) fn bookmark_row(entry: &multi_launcher::plugins::bookmarks::BookmarkEntry) -> Action {
        Action { label: entry.alias.clone().unwrap_or_else(|| entry.url.clone()), desc: "Bookmark".into(),
            action: entry.url.clone(), args: None }
    }
}

impl RootWindow {
    pub(super) fn saved_association_owners(&self) -> (
        Option<Arc<multi_launcher::plugins::folders::FoldersPlugin>>,
        Option<Arc<multi_launcher::plugins::bookmarks::BookmarksPlugin>>,
    ) {
        let enabled = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if self.plugin_membership_uncertain { return (None, None); }
        (enabled.as_ref().is_none_or(|set| set.contains("folders")).then(|| self.search_catalog.providers.pinned_folders()).flatten(),
         enabled.as_ref().is_none_or(|set| set.contains("bookmarks")).then(|| self.search_catalog.providers.pinned_bookmarks()).flatten())
    }

    pub(super) fn saved_association(&self, result: &LauncherSearchResult) -> Option<SavedAssociation> {
        if self.plugin_membership_uncertain { return None; }
        let saved = saved_target(result, &self.search_catalog.canonical_saved,
            self.search_catalog.canonical_revision, multi_launcher::actions::actions_version())?;
        let enabled = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        let target = &result.action.action;
        let (folders, bookmarks) = self.search_catalog.providers.current_search_aliases(&std::collections::HashSet::from([target.as_str()]));
        if !target.starts_with("folder:")
            && enabled.as_ref().is_none_or(|set| set.contains("folders"))
            && enabled.as_ref().is_none_or(|set| set.contains("bookmarks"))
            && folders.as_ref().is_some_and(|map| map.contains_key(target))
            && bookmarks.as_ref().is_some_and(|map| map.contains_key(target)) { return None; }
        let folder = (!target.starts_with("folder:") && enabled.as_ref().is_none_or(|set| set.contains("folders")))
            .then(|| self.search_catalog.providers.pinned_folders()?.unique_search_target(target)).flatten();
        let bookmark = enabled.as_ref().is_none_or(|set| set.contains("bookmarks"))
            .then(|| self.search_catalog.providers.pinned_bookmarks()?.unique_search_target(target)).flatten();
        let kind = match (folder, bookmark) {
            (Some(entry), None) => SavedAssociationKind::Folder(entry),
            (None, Some(entry)) => SavedAssociationKind::Bookmark(entry),
            _ => return None,
        };
        Some(SavedAssociation { saved, canonical: self.search_catalog.canonical_saved.clone(), kind })
    }

    pub(super) fn saved_association_current(&self, association: &SavedAssociation, result: &LauncherSearchResult) -> bool {
        self.saved_association(result).as_ref() == Some(association)
    }

    pub(super) fn saved_association_identity_current(&self, association: &SavedAssociation, result: &LauncherSearchResult) -> bool {
        association.canonical.as_ref() == self.search_catalog.canonical_saved.as_ref()
            && saved_target(result, &self.search_catalog.canonical_saved, self.search_catalog.canonical_revision,
                multi_launcher::actions::actions_version()).as_ref() == Some(&association.saved)
    }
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
    EditNote { slug: String },
    OpenNoteExternal(note_external::Target),
    RemoveNote,
    DeleteTemp(temp_delete::Target),
    RemoveSnippet(snippets::ContextSnippetRemoveTarget),
    EditTodo(TodoEditTarget),
    EditSnippet(SnippetEditTarget),
    EditMkMacro(MacroEditTarget),
    RunMkMacro(MacroEditTarget),
    Window(window_search::ContextTarget),
    Browser(browser_tabs::ContextTarget),
    TimerWatch(TimerWatchChoice),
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

/// Only checked Timer and Stopwatch operations can be stored in this wrapper.
#[derive(Clone, Debug)]
pub(super) struct TimerWatchChoice(multi_launcher::universal_actions::UniversalAction);

impl PartialEq for TimerWatchChoice {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for TimerWatchChoice {}

impl TimerWatchChoice {
    pub(super) fn available(&self) -> bool { self.0.is_available() }
}

/// A context-menu edit is bound to the checked Todo publication that supplied
/// the clicked row. An index alone can refer to a different item after a write.
#[derive(Clone)]
pub(super) struct TodoEditTarget {
    index: usize,
    owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
    snapshot: Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>,
    membership: Arc<AtomicU64>,
    revision: u64,
    projection: Option<Arc<omni_search::Projection>>,
}

impl PartialEq for TodoEditTarget {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && Arc::ptr_eq(&self.owner, &other.owner)
            && Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && Arc::ptr_eq(&self.membership, &other.membership) && self.revision == other.revision
            && match (&self.projection, &other.projection) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}
impl Eq for TodoEditTarget {}
impl std::fmt::Debug for TodoEditTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TodoEditTarget").field("index", &self.index)
            .field("generation", &self.snapshot.generation).finish()
    }
}

enum EditorOperation {
    Note(String),
    Todo(usize),
}

fn timer_review_focus_allowed<T: PartialEq>(
    current: Option<&T>, dialog: Option<&T>, previous: Option<&T>, query: &T,
) -> bool {
    current.is_none_or(|focus| Some(focus) == dialog || Some(focus) == previous || focus == query)
}

fn editor_operation(item: &multi_launcher::universal_actions::UniversalAction, action: &Action)
    -> Option<EditorOperation>
{
    use multi_launcher::commands::{NoteCommand, TodoCommand};
    use multi_launcher::universal_actions::{ActionSafety, ActionTarget, action_ids};
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Normal || action.args.is_some()
    {
        return None;
    }
    match (&item.target, &item.operation, parse_action(action).ok()?) {
        (ActionTarget::Note { slug: target },
            UniversalActionOperation::UiIntent(UniversalUiIntent::EditNote { slug }), Command::Note(NoteCommand::Open { slug: source }))
            if item.id == action_ids::NOTE_EDIT && !slug.is_empty() && slug == target && slug == &source && action.desc == "Note" =>
                Some(EditorOperation::Note(slug.clone())),
        (ActionTarget::Todo { index: target },
            UniversalActionOperation::Command { command: Command::Todo(TodoCommand::Edit { index }), original_action },
            Command::Todo(TodoCommand::Done { index: source }))
            if item.id == action_ids::TODO_EDIT && target == index && index == &source && original_action == action && action.desc == "Todo" =>
                Some(EditorOperation::Todo(*index)),
        _ => None,
    }
}

impl RootWindow {
    pub(super) fn context_timer_choice(&self, item: &multi_launcher::universal_actions::UniversalAction,
        receipt: &ContextFavoriteReceipt) -> Option<Choice>
    {
        receipt.timer_watch.as_ref()?.context_recognizes(item)
            .then(|| Choice::TimerWatch(TimerWatchChoice(item.clone())))
    }

    pub(super) fn open_context_timer(&mut self, receipt: ContextFavoriteReceipt, choice: TimerWatchChoice,
        window: &mut Window, cx: &mut Context<Self>)
    {
        if !choice.available() { return; }
        let Some(target) = receipt.timer_watch.clone() else { return; };
        if target.operation(&choice.0).is_none() { return; }
        if self.require_confirm_destructive
            && choice.0.safety == multi_launcher::universal_actions::ActionSafety::Destructive
        {
            self.context_timer_review = Some(receipt.clone());
            let root = cx.weak_entity();
            let label = choice.0.presentation.label.clone();
            let approved = Rc::new(std::cell::Cell::new(false));
            window.open_alert_dialog(cx, move |alert, _, _| {
                let root = root.clone();
                let close_root = root.clone();
                let receipt = receipt.clone();
                let close_serial = receipt.serial;
                let choice = choice.clone();
                let approved = approved.clone();
                let close_approved = approved.clone();
                alert.title(Label::new("Confirm destructive action"))
                    .description(Label::new(format!("{label}? This action cannot be undone.")))
                    .confirm().ok_text("Confirm").cancel_text("Cancel").close_button(true).keyboard(true)
                    .on_close(move |_, _, app| {
                        if !close_approved.get() {
                            let _ = close_root.update(app, |root, _| {
                                if root.context_favorite_serial == close_serial {
                                    root.retire_context_favorite();
                                }
                            });
                        }
                    })
                    .on_ok(move |_, window, app| {
                        let current = root.update(app, |root, cx| {
                            root.context_timer_review_current(&receipt, window, cx)
                        }).unwrap_or(false);
                        if !current || approved.replace(true) { return true; }
                        let dialog_focus = window.focused(app);
                        let root = root.clone();
                        let receipt = receipt.clone();
                        let choice = choice.clone();
                        // The next frame begins after dialog dismissal. Restore
                        // search focus there and recheck after it has rendered.
                        window.on_next_frame(move |window, app| {
                            let _ = root.update(app, |root, cx| {
                                root.complete_context_timer_review(receipt, choice, dialog_focus, window, cx)
                            });
                        });
                        true
                    })
            });
        } else {
            self.dispatch_context_timer(receipt, choice, window, cx);
        }
    }

    fn context_timer_review_current(&self, receipt: &ContextFavoriteReceipt, window: &Window, cx: &App) -> bool {
        let Some(review) = &self.context_timer_review else { return false; };
        if self.context_favorite_serial != receipt.serial || review.serial != receipt.serial
            || review.host != receipt.host || review.native != receipt.native
            || self.native_window != receipt.native || window.window_handle().window_id() != receipt.host
            || !window.is_window_active() || window.has_active_prompt() || self.restart_admission.is_fenced()
            || !self.root_visibility.visible.load(Ordering::Acquire) || !self.root_visibility.active.load(Ordering::Acquire)
            || self.root_visibility.request_revision.load(Ordering::Acquire) != receipt.visibility_revision
            || self.file_menu_open || self.settings_menu_open || self.help_menu_open || self.action_sheet.is_some()
            || self.dashboard_body_owned(cx) || self.pending_search_save.blocks_result(&receipt.result)
            || self.query.read(cx).value().as_str() != receipt.invocation.history_query
        { return false; }
        #[cfg(windows)]
        if !self.native_window.is_some_and(|native|
            self.root_visibility.is_current_visible_revision(receipt.visibility_revision, native)) { return false; }
        receipt.timer_watch.as_ref().is_some_and(|target| target.published_position(
            self, &receipt.invocation.history_query, receipt.generation, receipt.row, cx).is_some())
    }

    fn complete_context_timer_review(&mut self, receipt: ContextFavoriteReceipt, choice: TimerWatchChoice,
        dialog_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>)
    {
        if self.context_timer_review.as_ref().is_none_or(|review| review.serial != receipt.serial) { return; }
        let current = self.context_timer_review_current(&receipt, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt();
        let query_focus = self.query.focus_handle(cx);
        let focused = window.focused(cx);
        let focus_owned = timer_review_focus_allowed(focused.as_ref(), dialog_focus.as_ref(),
            receipt.previous_focus.as_ref(), &query_focus);
        if !current || !focus_owned {
            self.context_timer_review = None;
            return;
        }
        query_focus.focus(window, cx);
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root.context_timer_review.as_ref().is_none_or(|review| review.serial != receipt.serial) { return; }
                let current = root.context_timer_review_current(&receipt, window, cx)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && root.query.focus_handle(cx).is_focused(window)
                    && root.context_favorite_is_live(&receipt, window, cx);
                root.context_timer_review = None;
                if current { root.dispatch_context_timer(receipt, choice, window, cx); }
            });
        });
    }

    fn dispatch_context_timer(&mut self, receipt: ContextFavoriteReceipt, choice: TimerWatchChoice,
        window: &mut Window, cx: &mut Context<Self>)
    {
        if !choice.available() || self.context_favorite_serial != receipt.serial
            || !self.context_favorite_is_live(&receipt, window, cx)
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        let Some(target) = receipt.timer_watch.clone() else { return; };
        let query = receipt.invocation.history_query.clone();
        let Some((generation, index)) = target.published_position(self, &query, receipt.generation, receipt.row, cx) else { return; };
        // The checked action-sheet runner owns search focus during preflight.
        self.query.focus_handle(cx).focus(window, cx);
        self.start_sheet_timer_watch(target, choice.0, query, generation, index, ActivationSource::Click, window, cx);
    }

    pub(super) fn context_note_current(&self, receipt: &ContextFavoriteReceipt, slug: &str, cx: &App) -> bool {
        use multi_launcher::plugins::omni_search::OmniSource;
        if self.plugin_membership_uncertain { return false; }
        let query = &receipt.invocation.history_query;
        let action = &receipt.result.action;
        (match &receipt.result.origin {
            LauncherResultOrigin::Note { version, note } => {
                self.notes_search_enabled() && *version == multi_launcher::plugins::note::note_version()
                    && note.slug == slug && !note.path.as_os_str().is_empty()
                    && self.search_catalog.providers.note_source(&multi_launcher::common::query::split_action_filters(query).0, action)
                        .is_some_and(|(current, live)| current == *version && Arc::ptr_eq(&live, note))
            }
            LauncherResultOrigin::OmniNote { version, note } => {
                self.omni_search_enabled()
                    && omni_search::notes_enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                        self.search_catalog.providers.omni.settings().include_notes)
                    && self.search_catalog.providers.omni.projection(query).is_some_and(|projection|
                        projection.source_for(action) == Some(OmniSource::Note)
                            && projection.note_for(action).is_some_and(|(current, live)|
                                current == *version && Arc::ptr_eq(&live, note) && live.slug == slug))
            }
            LauncherResultOrigin::LinkNote(link) => {
                self.notes_membership_enabled() && link.version == multi_launcher::plugins::note::note_version()
                    && link.note.slug == slug && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "link")
                    && self.search_catalog.providers.link.current_note_open(&self.launcher_results,
                        receipt.generation, receipt.row, query, link, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            }
            _ => false,
        }) && self.plugin_editor.as_ref().is_none_or(|editor| !editor.read(cx).pending)
    }

    fn context_todo_current(&self, receipt: &ContextFavoriteReceipt, target: &TodoEditTarget) -> bool {
        use multi_launcher::plugins::omni_search::OmniSource;
        let query = &receipt.invocation.history_query;
        let action = &receipt.result.action;
        if !self.todo_edit_search_enabled() || !Arc::ptr_eq(&self.todo_membership_epoch, &target.membership)
            || target.membership.load(Ordering::Acquire) != target.revision
            || !self.todo_owner.try_lock().is_ok_and(|slot| matches!(slot.as_ref(),
                Some(Ok(owner)) if Arc::ptr_eq(owner, &target.owner)))
            || !Arc::ptr_eq(&target.owner.snapshot(), &target.snapshot)
            || target.owner.receipt(&target.snapshot, action).is_none()
        { return false; }
        match (&receipt.result.origin, &target.projection) {
            (LauncherResultOrigin::TodoMutation(mutation), None) =>
                mutation.edit_source_current(self, query, action, &target.owner, &target.snapshot),
            (LauncherResultOrigin::Omni(OmniSource::Todo), Some(projection)) =>
                self.omni_search_enabled()
                    && self.search_catalog.providers.omni.projection(query).is_some_and(|current| Arc::ptr_eq(&current, projection))
                    && projection.source_for(action) == Some(OmniSource::Todo)
                    && projection.todo_for(action).is_some()
                    && self.search_catalog.providers.omni.todo_settlement_current(action, projection, &target.owner, &target.snapshot),
            _ => false,
        }
    }

    pub(super) fn context_editor_choice(&self, item: &multi_launcher::universal_actions::UniversalAction,
        receipt: &ContextFavoriteReceipt, cx: &App) -> Option<Choice>
    {
        match editor_operation(item, &receipt.result.action)? {
            EditorOperation::Note(slug) => self.context_note_current(receipt, &slug, cx).then_some(Choice::EditNote { slug }),
            EditorOperation::Todo(index) => {
                let (owner, snapshot) = todo_view::pinned_todo_snapshot(&self.todo_owner)?;
                let projection = match &receipt.result.origin {
                    LauncherResultOrigin::Omni(multi_launcher::plugins::omni_search::OmniSource::Todo) =>
                        Some(self.search_catalog.providers.omni.projection(&receipt.invocation.history_query)?),
                    _ => None,
                };
                let target = TodoEditTarget { index, owner, snapshot, projection,
                    membership: self.todo_membership_epoch.clone(), revision: self.todo_membership_epoch.load(Ordering::Acquire) };
                self.context_todo_current(receipt, &target).then_some(Choice::EditTodo(target))
            }
        }
    }

    pub(super) fn open_context_editor(&mut self, receipt: ContextFavoriteReceipt, choice: Choice,
        window: &mut Window, cx: &mut Context<Self>)
    {
        let query = receipt.invocation.history_query.clone();
        let generation = receipt.generation;
        let index = receipt.row;
        match choice {
            Choice::EditNote { slug } if self.context_note_current(&receipt, &slug, cx) => {
                let action = receipt.result.action.clone();
                let (note, version, origin) = match &receipt.result.origin {
                    LauncherResultOrigin::Note { version, note } => (note.clone(), *version,
                        note_editor::OpenOrigin::Search { generation, index, query, action }),
                    LauncherResultOrigin::OmniNote { version, note } => (note.clone(), *version,
                        note_editor::OpenOrigin::Omni { generation, index, query, action }),
                    LauncherResultOrigin::LinkNote(link) => (link.note.clone(), link.version,
                        note_editor::OpenOrigin::Link { generation, index, query, receipt: link.clone() }),
                    _ => return,
                };
                self.open_checked_note(note.as_ref().clone(), version, origin, window, cx);
            }
            Choice::EditTodo(target) if self.context_todo_current(&receipt, &target) => {
                let Some(entry) = target.snapshot.entries.get(target.index) else { return; };
                let Some(basis) = target.owner.edit_basis(&target.snapshot, &entry.id) else { return; };
                let Some(permit) = self.restart_admission.admit() else { return; };
                let source = receipt.clone();
                let checked = target.clone();
                self.present_context_todo(target.owner, target.snapshot, basis, permit, move |root, _, cx| {
                    root.query.read(cx).value().as_str() == query
                        && root.context_favorite_serial == source.serial
                        && source.matches(&root.launcher_results, &query, root.root_visibility.request_revision.load(Ordering::Acquire))
                        && root.context_todo_current(&source, &checked)
                }, window, cx);
            }
            _ => {}
        }
    }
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
    fn timer_review_restores_only_owned_focus() {
        use super::timer_review_focus_allowed;
        assert!(timer_review_focus_allowed(None, Some(&2), Some(&1), &3));
        assert!(timer_review_focus_allowed(Some(&2), Some(&2), Some(&1), &3));
        assert!(timer_review_focus_allowed(Some(&1), Some(&2), Some(&1), &3));
        assert!(timer_review_focus_allowed(Some(&3), Some(&2), Some(&1), &3));
        assert!(!timer_review_focus_allowed(Some(&4), Some(&2), Some(&1), &3));
    }

    #[::core::prelude::v1::test]
    fn context_editor_choices_require_the_stock_visible_exact_operation() {
        use super::{EditorOperation, editor_operation};
        use multi_launcher::universal_actions::{
            ActionAvailability, ActionPresentationOverride, ActionSafety, ActionTarget, action_ids,
        };
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "fixture");
        for (wire, desc, id) in [
            ("note:open:alpha", "Note", action_ids::NOTE_EDIT),
            ("todo:done:3", "Todo", action_ids::TODO_EDIT),
        ] {
            let row = Action { label: "Fixture".into(), desc: desc.into(), action: wire.into(), args: None };
            let resolved = ActionTargetResolver.resolve(&row, &resolver);
            let items = UniversalActionRegistry.resolve(&resolved, &context);
            let item = items.iter().find(|item| item.id == id).unwrap();
            assert!(matches!((desc, editor_operation(item, &row)),
                ("Note", Some(EditorOperation::Note(slug))) if slug == "alpha")
                || matches!((desc, editor_operation(item, &row)), ("Todo", Some(EditorOperation::Todo(3)))));
            let mut hidden = item.clone();
            hidden.presentation.surface_overrides.insert(ActionSurface::ContextMenu,
                ActionPresentationOverride { visible: Some(false), ..Default::default() });
            assert!(editor_operation(&hidden, &row).is_none());
            let mut disabled = item.clone();
            disabled.availability = ActionAvailability::Disabled { reason: "Unavailable".into() };
            assert!(editor_operation(&disabled, &row).is_none());
            let mut destructive = item.clone();
            destructive.safety = ActionSafety::Destructive;
            assert!(editor_operation(&destructive, &row).is_none());
            let mut wrong_target = item.clone();
            wrong_target.target = match desc {
                "Note" => ActionTarget::Note { slug: "other".into() },
                _ => ActionTarget::Todo { index: 4 },
            };
            assert!(editor_operation(&wrong_target, &row).is_none());
            for other in items.iter().filter(|other| other.id != id) {
                assert!(editor_operation(other, &row).is_none());
            }
            let mut changed = row.clone();
            changed.action = if desc == "Note" { "note:open:other" } else { "todo:done:4" }.into();
            assert!(editor_operation(item, &changed).is_none());
        }
    }

    #[test]
    fn saved_associations_bind_saved_identity_and_unique_live_records_independently() {
        use super::{SavedAssociation, SavedAssociationKind};
        use multi_launcher::plugins::{bookmarks::{self, BookmarkEntry, BookmarksPlugin}, folders::{self, FolderEntry, FoldersPlugin}};
        let dir = tempfile::tempdir().unwrap();
        let folder_path = dir.path().join("folders.json");
        let bookmark_path = dir.path().join("bookmarks.json");
        let folder_path = folder_path.to_str().unwrap();
        let bookmark_path = bookmark_path.to_str().unwrap();
        let folder = FolderEntry { label: "Folder name".into(), path: "C:/fixture".into(), alias: Some("Folder alias".into()) };
        let bookmark = BookmarkEntry { url: "https://example.test/fixture".into(), alias: Some("Bookmark alias".into()) };
        std::fs::write(folder_path, serde_json::to_vec(&[folder.clone()]).unwrap()).unwrap();
        std::fs::write(bookmark_path, serde_json::to_vec(&[bookmark.clone()]).unwrap()).unwrap();
        let folders = FoldersPlugin::new_for_path_with_wake(folder_path, None);
        let bookmarks = BookmarksPlugin::new_for_path_with_wake(bookmark_path, None);
        for (target, kind) in [
            (folder.path.clone(), SavedAssociationKind::Folder(folder.clone())),
            (bookmark.url.clone(), SavedAssociationKind::Bookmark(bookmark.clone())),
        ] {
            let action = Action { label: "Different saved label".into(), desc: "Custom".into(), action: target, args: None };
            let canonical: std::sync::Arc<[Action]> = vec![action.clone()].into();
            let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Saved,
                display_label: None, hide_description: false };
            let saved = saved_target(&result, &canonical, 7, 11).unwrap();
            let association = SavedAssociation { saved: saved.clone(), canonical: canonical.clone(), kind };
            assert!(association.live_record_current(Some(&folders), Some(&bookmarks)));
            assert!(snapshot_matches_target(&saved, &canonical, &canonical, 11));
            assert!(!snapshot_matches_target(&saved, &canonical, &[], 11));
            assert!(!snapshot_matches_target(&saved, &canonical, &[action.clone(), action.clone()], 11));
            assert!(saved_target(&result, &[action.clone(), action.clone()], 7, 11).is_none());
            let mut foreign = result.clone();
            foreign.origin = LauncherResultOrigin::Provider("folders".into());
            assert!(saved_target(&foreign, &canonical, 7, 11).is_none());
            let targets = std::collections::HashSet::from([result.action.action.as_str()]);
            let folder_aliases = folders.search_aliases_lc(&targets);
            let bookmark_aliases = bookmarks.search_aliases_lc(&targets);
            let resolved = ActionTargetResolver.resolve(&result.action,
                &ActionTargetResolverContext::new(&folder_aliases, &bookmark_aliases, &canonical));
            let context = ActionResolutionContext::new(ActionSurface::ActionSheet, "saved");
            let choices: Vec<_> = UniversalActionRegistry.resolve(&resolved, &context).iter()
                .filter_map(|item| authoring_choice(&item.operation, &result.action, association.is_folder(), association.is_bookmark()))
                .filter(|choice| !matches!(choice, Choice::FolderRepair))
                .collect();
            assert_eq!(choices.len(), 2);
            match &association.kind {
                SavedAssociationKind::Folder(entry) => {
                    let row = SavedAssociation::folder_row(entry);
                    assert_ne!(row.label, action.label);
                    assert_eq!(folders::checked_folder_search_entry(folder_path, &row, false).unwrap(), *entry);
                }
                SavedAssociationKind::Bookmark(entry) => {
                    let row = SavedAssociation::bookmark_row(entry);
                    assert_ne!(row.label, action.label);
                    assert_eq!(bookmarks::checked_bookmark_search_entry(bookmark_path, &row, false).unwrap(), *entry);
                }
            }
        }
        let folder_action = Action { label: "Saved".into(), desc: "Custom".into(), action: folder.path.clone(), args: None };
        let folder_result = LauncherSearchResult { action: folder_action.clone(), origin: LauncherResultOrigin::Saved,
            display_label: None, hide_description: false };
        let canonical: std::sync::Arc<[Action]> = vec![folder_action].into();
        let association = SavedAssociation { saved: saved_target(&folder_result, &canonical, 7, 11).unwrap(),
            canonical, kind: SavedAssociationKind::Folder(folder.clone()) };
        let mut changed = folder.clone(); changed.alias = Some("Changed".into());
        std::fs::write(folder_path, serde_json::to_vec(&[folder.clone(), changed]).unwrap()).unwrap();
        folders.refresh_from_persisted().unwrap();
        assert!(!association.live_record_current(Some(&folders), Some(&bookmarks)));
        std::fs::write(folder_path, b"[]").unwrap();
        folders.refresh_from_persisted().unwrap();
        assert!(!association.live_record_current(Some(&folders), Some(&bookmarks)));
        assert!(!association.live_record_current(None, Some(&bookmarks)));

        let bookmark_action = Action { label: "Saved bookmark".into(), desc: "Custom".into(), action: bookmark.url.clone(), args: None };
        let bookmark_result = LauncherSearchResult { action: bookmark_action.clone(), origin: LauncherResultOrigin::Saved,
            display_label: None, hide_description: false };
        let canonical: std::sync::Arc<[Action]> = vec![bookmark_action].into();
        let association = SavedAssociation { saved: saved_target(&bookmark_result, &canonical, 7, 11).unwrap(),
            canonical, kind: SavedAssociationKind::Bookmark(bookmark.clone()) };
        let mut duplicate = bookmark.clone(); duplicate.alias = Some("Other".into());
        std::fs::write(bookmark_path, serde_json::to_vec(&[bookmark.clone(), duplicate]).unwrap()).unwrap();
        bookmarks.refresh_from_persisted().unwrap();
        assert!(!association.live_record_current(Some(&folders), Some(&bookmarks)));
        std::fs::write(bookmark_path, b"[]").unwrap();
        bookmarks.refresh_from_persisted().unwrap();
        assert!(!association.live_record_current(Some(&folders), Some(&bookmarks)));
    }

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
