//! File Search request snapshots and checked single-directory submissions.
use super::*;
use multi_launcher::file_search::{
    model::SearchRequest, predicate::ResolvedMetadata, request::RequestError,
    settings::FileSearchUiPreferences,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RootCheck {
    Form,
    Typed(PathBuf),
    Nested,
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
            root_check: RootCheck::Nested,
        })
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
    ) -> Result<PreparedSearch, RequestError> {
        let (explicit, expected) = match self.root_check {
            RootCheck::Form => (None, None),
            policy => {
                let (RootScope::Directory, [root]) = (self.scope, self.roots.as_slice()) else {
                    return Err(RequestError::EmptyDirectoryRoots);
                };
                let expected = if let RootCheck::Typed(canonical) = policy {
                    checked_directory_identity(root).ok_or(RequestError::EmptyDirectoryRoots)?;
                    canonical
                } else {
                    checked_nested_identity(root).ok_or(RequestError::EmptyDirectoryRoots)?
                };
                (Some(root.clone()), Some(expected))
            }
        };
        let request = metadata_filters::build_submitted_request(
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
        Ok(PreparedSearch {
            request,
            explicit,
            expected,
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
pub(super) struct NestedOwner {
    draft: NestedSubmission,
    menu: row_menu::RowMenuReceipt,
    focus: FocusHandle,
    native: NativeWindow,
    visibility_revision: u64,
    _blur: Subscription,
    _activation: Subscription,
}

impl NestedOwner {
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
        let draft = NestedSubmission::capture(view, source, cx);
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

struct NestedSubmission {
    live: Arc<AtomicBool>,
    mount: utility_mount::MountReceipt,
    activation: u64,
    original_kind: SearchKind,
    term: String,
    refinement: String,
}

impl NestedSubmission {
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
        FileKind, FileSearchResultKey, FileSearchSettings, NestedSubmission, PathIdentity,
        PreparedSearch, RequestError, ResolvedMetadata, RootCheck, RootScope, SearchId, SearchKind,
        SearchSource, SelectionReceipt, form::MatchOptions, utility_mount::MountOwner,
    };
    use gpui_kit::EntityId;
    use multi_launcher::file_search::model::SearchScope;
    use std::path::Path;

    fn row(path: &Path, kind: FileKind) -> SelectionReceipt {
        SelectionReceipt {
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

    fn prepare(source: SearchSource) -> Result<PreparedSearch, RequestError> {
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
            Err(RequestError::EmptyDirectoryRoots)
        ));
        std::fs::write(&missing, "not a directory").unwrap();
        assert!(matches!(
            prepare(source()),
            Err(RequestError::EmptyDirectoryRoots)
        ));
        let mut wrong = source();
        wrong.scope = RootScope::Global;
        assert!(matches!(
            prepare(wrong),
            Err(RequestError::EmptyDirectoryRoots)
        ));
        let mut extra = source();
        extra.roots.push(temp.path().into());
        assert!(matches!(
            prepare(extra),
            Err(RequestError::EmptyDirectoryRoots)
        ));

        let mut ordinary = source();
        ordinary.root_check = RootCheck::Form;
        ordinary.roots.push(temp.path().into());
        let mut prepared = prepare(ordinary).unwrap();
        assert!(prepared.explicit.is_none() && prepared.root_matches());
        prepared.expected = Some(missing);
        assert!(!prepared.root_matches());
    }

    #[test]
    fn nested_submission_rejects_superseded_edits_and_remounts() {
        let mount = MountOwner::default();
        let saved = NestedSubmission {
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
        let reissued = NestedSubmission {
            live: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            ..saved
        };
        assert!(reissued.matches(17, SearchKind::Content, "needle", "keep"));
        let _new = mount.attach();
        assert!(!reissued.matches(17, SearchKind::Content, "needle", "keep"));
    }
}
