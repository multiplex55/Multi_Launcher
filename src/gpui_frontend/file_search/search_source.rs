//! File Search request snapshots and checked row-directed submissions.
use super::*;
use multi_launcher::file_search::{
    model::{SearchRequest, SearchScope},
    predicate::{MetadataPreferences, ResolvedMetadata},
    request::RequestError,
    settings::FileSearchUiPreferences,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ScopeCheck {
    Form,
    Typed(PathBuf),
    Nested,
    ContentFile(PathBuf),
}

#[derive(Debug)]
pub(super) enum PreparationError {
    Form(RequestError),
    FileUnavailable(PathBuf),
}

impl From<RequestError> for PreparationError {
    fn from(error: RequestError) -> Self {
        Self::Form(error)
    }
}

impl PreparationError {
    pub(super) fn message(self) -> String {
        match self {
            Self::Form(error) => error.user_message().to_owned(),
            Self::FileUnavailable(path) => format!(
                "Cannot search {} because it is no longer an available local file.",
                path.display()
            ),
        }
    }
}

pub(super) struct PreparedSearch {
    pub(super) request: SearchRequest,
    pub(super) explicit: Option<PathBuf>,
    expected: Option<PathBuf>,
}

impl PreparedSearch {
    pub(super) fn root_matches(&self) -> bool {
        validated_root_matches(self.expected.as_deref(), &self.request.scope)
    }
}

impl SearchSource {
    pub(super) fn nested(row: &SelectionReceipt, kind: SearchKind, term: String) -> Option<Self> {
        let root = multi_launcher::file_search::actions::nested_search_root(
            &row.path,
            row.kind == FileKind::Directory,
        )?;
        Some(Self {
            term,
            scope: RootScope::Directory,
            roots: vec![root],
            kind,
            scope_check: ScopeCheck::Nested,
        })
    }

    pub(super) fn all_matches(
        row: &SelectionReceipt,
        content: &[ContentRow],
        term: String,
        scope: RootScope,
        roots: Vec<PathBuf>,
    ) -> Option<Self> {
        let selected = content.get(row.index)?;
        if row.kind != FileKind::File
            || !row.addresses_content_match()
            || selected.path != row.path
            || row.content_key.as_ref() != Some(&selected.key)
            || !matches!(&selected.key, FileSearchResultKey::Content { .. })
        {
            return None;
        }
        Some(Self {
            term,
            scope,
            roots,
            kind: SearchKind::Content,
            scope_check: ScopeCheck::ContentFile(row.path.clone()),
        })
    }

    pub(super) fn submission_metadata(
        &self,
        draft: &MetadataPreferences,
        cap: u64,
        previous: Option<(&MetadataPreferences, &ResolvedMetadata)>,
    ) -> Result<(MetadataPreferences, ResolvedMetadata), String> {
        if let ScopeCheck::ContentFile(_) = &self.scope_check
            && let Some((preferences, resolved)) = previous
        {
            return Ok((preferences.clone(), resolved.for_content(cap)?));
        }
        Ok((draft.clone(), draft.capture(self.kind, cap)?))
    }

    /// Runs on the ordinary submission worker. A nested result may carry the
    /// verbatim drive prefix produced by the search backend's canonical roots.
    pub(super) fn prepare(
        self,
        options: form::MatchOptions,
        settings: &FileSearchSettings,
        preferences: &FileSearchUiPreferences,
        excluded_directory_names: Vec<String>,
        metadata: ResolvedMetadata,
    ) -> Result<PreparedSearch, PreparationError> {
        let (explicit, expected) = match &self.scope_check {
            ScopeCheck::Form | ScopeCheck::ContentFile(_) => (None, None),
            policy => {
                let (RootScope::Directory, [root]) = (self.scope, self.roots.as_slice()) else {
                    return Err(RequestError::EmptyDirectoryRoots.into());
                };
                let expected = if let ScopeCheck::Typed(canonical) = policy {
                    checked_directory_identity(root).ok_or(RequestError::EmptyDirectoryRoots)?;
                    canonical.clone()
                } else {
                    checked_nested_identity(root).ok_or(RequestError::EmptyDirectoryRoots)?
                };
                (Some(root.clone()), Some(expected))
            }
        };
        let mut request = metadata_filters::build_submitted_request(
            &RequestInput {
                text: &self.term,
                kind: self.kind,
                scope: self.scope,
                custom_roots: self.roots,
                case_sensitive: options.case_sensitive,
                include_hidden: options.include_hidden,
                excluded_directory_names,
                settings,
                preferences,
            },
            metadata,
        )?;
        if let ScopeCheck::ContentFile(path) = self.scope_check {
            // Validate the ordinary form above. Only the execution request is
            // narrowed, leaving the retained roots and draft in their scope.
            if request.kind != SearchKind::Content || !checked_content_file(&path) {
                return Err(PreparationError::FileUnavailable(path));
            }
            request.scope = SearchScope::Files { files: vec![path] };
            request.max_results = 1;
        }
        Ok(PreparedSearch {
            request,
            explicit,
            expected,
        })
    }
}

fn checked_content_file(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        multi_launcher::file_search::actions::checked_explorer_target(path, false).is_ok()
    }
    #[cfg(not(windows))]
    {
        local_absolute(path)
            && path
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_file())
            && path.ancestors().skip(1).all(|parent| {
                parent
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_dir())
            })
    }
}

fn checked_nested_identity(root: &std::path::Path) -> Option<PathBuf> {
    if !root.is_absolute() {
        return None;
    }
    #[cfg(windows)]
    {
        let checked =
            multi_launcher::file_search::actions::checked_explorer_target(root, true).ok()?;
        multi_launcher::file_search::request::resolve_valid_roots([checked]).pop()
    }
    #[cfg(not(windows))]
    checked_directory_identity(root)
}

// Keep the real row mounted until validation completes. Losing the issuing
// focus or window deactivates this submission even if focus later returns.
pub(super) struct RowSearchOwner {
    draft: RowSubmission,
    menu: row_menu::RowMenuReceipt,
    focus: FocusHandle,
    native: NativeWindow,
    visibility_revision: u64,
    _blur: Subscription,
    _activation: Subscription,
}

impl RowSearchOwner {
    pub(super) fn capture(
        view: &FileSearchView,
        source: &SearchSource,
        menu: row_menu::RowMenuReceipt,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<FileSearchView>,
    ) -> Option<Self> {
        if view.validating || !focus.is_focused(window) || window.has_active_prompt() {
            return None;
        }
        let native = view.native?;
        let root = view.root.upgrade()?;
        let visibility_revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let draft = RowSubmission::capture(view, source, cx);
        let blur = draft.live.clone();
        let activation = draft.live.clone();
        Some(Self {
            draft,
            menu,
            native,
            visibility_revision,
            _blur: cx.on_blur(&focus, window, move |_, _, _| {
                blur.store(false, Ordering::Release)
            }),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    activation.store(false, Ordering::Release);
                }
            }),
            focus,
        })
    }

    pub(super) fn revoke(&self) {
        self.draft.live.store(false, Ordering::Release);
    }

    pub(super) fn current(
        &self,
        view: &FileSearchView,
        window: &mut Window,
        cx: &mut Context<FileSearchView>,
    ) -> bool {
        if !self.focus.is_focused(window)
            || window.has_active_prompt()
            || view.native != Some(self.native)
            || !view.form_gesture_current(&self.draft.mount, window, cx)
            || !view.row_menu_current(&self.menu, cx.entity_id())
            || !self.draft.current(view, cx)
        {
            return false;
        }
        let Some(root) = view.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        root.file_search_host_current(view, window.window_handle().window_id())
            && json_utility::native_host_current(
                &root.root_visibility,
                self.visibility_revision,
                Some(self.native),
                view.popout,
            )
    }
}

struct RowSubmission {
    live: Arc<AtomicBool>,
    mount: utility_mount::MountReceipt,
    activation: u64,
    original_kind: SearchKind,
    term: String,
    refinement: String,
}

impl RowSubmission {
    fn capture(view: &FileSearchView, source: &SearchSource, cx: &App) -> Self {
        Self {
            live: Arc::new(AtomicBool::new(true)),
            mount: view.mount_receipt.clone(),
            activation: view.activation_revision.load(Ordering::Acquire),
            original_kind: view.kind,
            term: source.term.clone(),
            refinement: view.filter.read(cx).value().to_string(),
        }
    }

    fn matches(&self, activation: u64, kind: SearchKind, term: &str, refinement: &str) -> bool {
        self.live.load(Ordering::Acquire)
            && self.mount.is_current()
            && self.activation == activation
            && self.original_kind == kind
            && self.term == term
            && self.refinement == refinement
    }

    fn current(&self, view: &FileSearchView, cx: &App) -> bool {
        let term = view.term.read(cx);
        let filter = view.filter.read(cx);
        !term.has_active_composition()
            && !filter.has_active_composition()
            && self.matches(
                view.activation_revision.load(Ordering::Acquire),
                view.kind,
                term.value().as_str(),
                filter.value().as_str(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FileKind, FileSearchResultKey, FileSearchSettings, PathIdentity, PreparationError,
        PreparedSearch, RequestError, ResolvedMetadata, RootScope, RowSubmission, ScopeCheck,
        SearchId, SearchKind, SearchSource, SelectionReceipt, form::MatchOptions,
        utility_mount::MountOwner,
    };
    use gpui_kit::EntityId;
    use multi_launcher::file_search::model::SearchScope;
    use std::path::Path;

    fn row(path: &Path, kind: FileKind) -> SelectionReceipt {
        SelectionReceipt {
            file_group: false,
            owner: EntityId::from(5),
            search: SearchId(7),
            generation: 3,
            selection_revision: 4,
            index: 1,
            path: path.into(),
            kind,
            content_key: None,
        }
    }

    fn prepare(source: SearchSource) -> Result<PreparedSearch, PreparationError> {
        let mut settings = FileSearchSettings::default();
        settings.global_search_roots = vec![std::env::current_dir().unwrap()];
        settings.ui_preferences.included_extensions = vec!["md".into()];
        source.prepare(
            MatchOptions {
                case_sensitive: true,
                include_hidden: true,
            },
            &settings,
            &settings.ui_preferences,
            vec!["ignored".into()],
            ResolvedMetadata::default(),
        )
    }

    #[test]
    fn nested_search_replaces_roots_but_keeps_authored_term_and_filters() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("nested café");
        std::fs::create_dir(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        let path = folder.join("fixture.md");
        let mut content = row(&path, FileKind::File);
        content.content_key = Some(FileSearchResultKey::Content {
            path: PathIdentity::from_path(&path),
            line_number: 3,
            byte_start: 0,
            byte_end: 6,
            occurrence: 1,
        });
        for from in [
            row(&folder, FileKind::Directory),
            row(&path, FileKind::File),
            content,
        ] {
            for kind in [SearchKind::Filename, SearchKind::Content] {
                let source = SearchSource::nested(&from, kind, "  Current draft  ".into()).unwrap();
                assert_eq!(source.term, "  Current draft  ");
                assert_eq!(source.scope, RootScope::Directory);
                assert_eq!(source.roots, [folder.clone()]);
                let prepared = prepare(source).unwrap();
                assert!(prepared.root_matches());
                assert_eq!(prepared.explicit.as_ref(), Some(&folder));
                let request = prepared.request;
                assert_eq!(request.kind, kind);
                assert_eq!(
                    request.scope,
                    SearchScope::Roots {
                        roots: vec![folder.clone()]
                    }
                );
                assert_eq!(request.text, "Current draft");
                assert!(request.case_sensitive && request.include_hidden_files);
                assert_eq!(request.included_extensions, ["md"]);
                assert_eq!(request.excluded_directory_names, ["ignored"]);
            }
        }
    }

    #[test]
    fn nested_search_fails_closed_on_missing_or_ambiguous_root() {
        assert!(
            SearchSource::nested(
                &row(Path::new("/"), FileKind::File),
                SearchKind::Content,
                "needle".into()
            )
            .is_none()
        );
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        let target = row(&missing, FileKind::Directory);
        let source =
            || SearchSource::nested(&target, SearchKind::Filename, "needle".into()).unwrap();
        assert!(matches!(
            prepare(source()),
            Err(PreparationError::Form(RequestError::EmptyDirectoryRoots))
        ));
        std::fs::write(&missing, "not a directory").unwrap();
        assert!(matches!(
            prepare(source()),
            Err(PreparationError::Form(RequestError::EmptyDirectoryRoots))
        ));
        let mut wrong = source();
        wrong.scope = RootScope::Global;
        assert!(matches!(
            prepare(wrong),
            Err(PreparationError::Form(RequestError::EmptyDirectoryRoots))
        ));
        let mut extra = source();
        extra.roots.push(temp.path().into());
        assert!(matches!(
            prepare(extra),
            Err(PreparationError::Form(RequestError::EmptyDirectoryRoots))
        ));

        let mut ordinary = source();
        ordinary.scope_check = ScopeCheck::Form;
        ordinary.roots.push(temp.path().into());
        let mut prepared = prepare(ordinary).unwrap();
        assert!(prepared.explicit.is_none() && prepared.root_matches());
        prepared.expected = Some(missing);
        assert!(!prepared.root_matches());
    }

    #[test]
    fn all_matches_checks_exact_occurrence_and_lifts_only_the_selected_file_limit() {
        use multi_launcher::file_search::{
            coordinator::CancellationToken, model::ContentMatch,
            native::search_content_native_summary,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("Café witness.md");
        std::fs::write(&path, "Hit\nHit\nHit\nhit\n").unwrap();
        std::fs::write(root.join("other.md"), "Hit\n").unwrap();
        let mut rows = [0, 1].map(|occurrence| super::ContentRow {
            path: path.clone(),
            key: FileSearchResultKey::Content {
                path: PathIdentity::from_path(&path),
                line_number: 1,
                byte_start: 0,
                byte_end: 3,
                occurrence,
            },
            found: ContentMatch::new(1, "Hit".into(), 0, 3),
            heading: String::new(),
            group_start: 0,
        });
        let mut selected = row(&path, FileKind::File);
        let source = |row: &SelectionReceipt, rows: &[super::ContentRow]| {
            SearchSource::all_matches(
                row,
                rows,
                " Hit ".into(),
                RootScope::Directory,
                vec![root.clone()],
            )
        };
        assert!(source(&selected, &rows).is_none());
        selected.content_key = Some(rows[1].key.clone());
        let file_group = SelectionReceipt { file_group: true, ..selected.clone() };
        assert!(source(&file_group, &rows).is_none());
        let current = source(&selected, &rows).unwrap();
        assert_eq!(current.scope, RootScope::Directory);
        assert_eq!(current.roots, [root.clone()]);
        assert_eq!(current.term, " Hit ");
        let prepared = prepare(current).unwrap();
        assert!(prepared.explicit.is_none());
        assert!(prepared.root_matches());
        let request = prepared.request;
        assert_eq!(
            request.scope,
            SearchScope::Files {
                files: vec![path.clone()]
            }
        );
        assert_eq!(request.max_results, 1);
        assert_eq!(request.text, "Hit");
        assert_eq!(request.kind, SearchKind::Content);
        assert!(request.case_sensitive && request.include_hidden_files);
        let settings = FileSearchSettings {
            max_matches_per_content_file: 1,
            ..Default::default()
        };
        let summary =
            search_content_native_summary(request, &settings, &CancellationToken::new()).unwrap();
        assert_eq!(summary.results.len(), 1);
        assert_eq!(summary.results[0].path, path);
        assert_eq!(summary.results[0].matches.len(), 3);
        assert!(!summary.results[0].truncated);

        rows.swap(0, 1);
        assert!(source(&selected, &rows).is_none());
        rows.swap(0, 1);
        let mut bad_scope = source(&selected, &rows).unwrap();
        bad_scope.roots.clear();
        assert!(matches!(
            prepare(bad_scope),
            Err(PreparationError::Form(RequestError::EmptyDirectoryRoots))
        ));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(
            prepare(source(&selected, &rows).unwrap()),
            Err(PreparationError::FileUnavailable(_))
        ));
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            prepare(source(&selected, &rows).unwrap()),
            Err(PreparationError::FileUnavailable(_))
        ));
        selected.kind = FileKind::Directory;
        assert!(source(&selected, &rows).is_none());
    }

    #[test]
    fn all_matches_reuses_accepted_time_and_preferences_but_rechecks_content_cap() {
        use multi_launcher::file_search::predicate::{
            DateMode, DateWindow, MetadataPreferences, SizeMode, SizePredicate,
        };
        use std::time::{Duration, SystemTime};
        let mut source = SearchSource {
            term: "needle".into(),
            scope: RootScope::Global,
            roots: vec![],
            kind: SearchKind::Content,
            scope_check: ScopeCheck::ContentFile("selected.md".into()),
        };
        let mut accepted = MetadataPreferences::default();
        accepted.date.mode = DateMode::Last24Hours;
        accepted.size.mode = SizeMode::Between;
        accepted.size.lower = "5".into();
        accepted.size.upper = "100".into();
        let frozen = ResolvedMetadata {
            date: Some(DateWindow {
                start: SystemTime::UNIX_EPOCH,
                end: SystemTime::UNIX_EPOCH + Duration::from_secs(86_400),
                end_inclusive: true,
            }),
            size: Some(SizePredicate::Between(5, 100)),
            warning: None,
        };
        let mut edited = MetadataPreferences::default();
        edited.size.mode = SizeMode::Empty;
        let (applied, rerun) = source
            .submission_metadata(&edited, 50, Some((&accepted, &frozen)))
            .unwrap();
        assert_eq!(applied, accepted);
        assert_ne!(applied, edited);
        assert_eq!(rerun.date, frozen.date);
        assert_eq!(rerun.size, frozen.size);
        assert!(rerun.warning.as_deref().unwrap().contains("50 bytes"));
        assert!(
            source
                .submission_metadata(&edited, 4, Some((&applied, &rerun)))
                .is_err()
        );
        assert!(source.submission_metadata(&edited, 100, None).is_err());
        source.scope_check = ScopeCheck::Form;
        assert!(
            source
                .submission_metadata(&edited, 100, Some((&accepted, &frozen)))
                .is_err()
        );
    }

    #[test]
    fn row_submission_rejects_superseded_edits_and_remounts() {
        let mount = MountOwner::default();
        let saved = RowSubmission {
            live: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            mount: mount.attach(),
            activation: 17,
            original_kind: SearchKind::Content,
            term: "needle".into(),
            refinement: "keep".into(),
        };
        assert!(saved.matches(17, SearchKind::Content, "needle", "keep"));
        assert!(!saved.matches(18, SearchKind::Content, "needle", "keep"));
        assert!(!saved.matches(17, SearchKind::Filename, "needle", "keep"));
        assert!(!saved.matches(17, SearchKind::Content, "new", "keep"));
        assert!(!saved.matches(17, SearchKind::Content, "needle", "other"));
        let permit = saved.live.clone();
        permit.store(false, std::sync::atomic::Ordering::Release);
        // Restoring every observed field after blur does not issue a new gesture.
        assert!(!saved.matches(17, SearchKind::Content, "needle", "keep"));
        let reissued = RowSubmission {
            live: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            ..saved
        };
        assert!(reissued.matches(17, SearchKind::Content, "needle", "keep"));
        let _new = mount.attach();
        assert!(!reissued.matches(17, SearchKind::Content, "needle", "keep"));
    }
}
