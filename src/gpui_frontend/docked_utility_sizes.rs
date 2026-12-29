//! The dock owners whose completed resizes use the utility-size store.

use super::*;
use floating_workspace::{FloatingWindowKey, FolderBookmarkFormKind};
use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision};
use multi_launcher::utility_size::{UtilitySizeAcceptedAcknowledgement, UtilitySizeStatus};

/// A reset can be followed by a newer mutation before its acknowledgement is
/// delivered. Only a currently committed reset may discard dock geometry.
pub(super) fn committed_reset(
    accepted: &UtilitySizeAcceptedAcknowledgement,
    status: &UtilitySizeStatus,
) -> bool {
    let ack = accepted.acknowledgement;
    accepted.explicitly_reset.is_some_and(|reset| reset <= ack.revision)
        && ack.preference == UtilitySizePreference::Reset
        && status.preference == UtilitySizePreference::Reset
        && status.acknowledged_revision == Some(ack.revision)
        && status.pending_revision.is_none()
        && status.failure.is_none()
}

/// Keep this mapping aligned with the dock resize save dispatch. Note forms
/// have an instance key and are resolved by their current form owner.
pub(super) fn utility_key(window: FloatingWindowKey) -> Option<UtilityToolKey> {
    let key = match window {
        FloatingWindowKey::Help(kind) => kind.id(),
        screen_recorder::KEY => "screen-recording",
        explorer_tabs::KEY => "explorer-tabs",
        hotfolder::KEY => "hotfolder-manager",
        notification_inbox::KEY => "notification-inbox",
        todo_list::KEY => "todos",
        brightness::KEY => "brightness",
        volume_host::KEY => "volume",
        cpu_list::KEY => "cpu-usage",
        data_health_host::KEY => "data-recovery",
        qr_generator::FLOATING_KEY => "qr-generator",
        snippet_fill::KEY => "snippet-prompt",
        add_action::FLOATING_KEY => "custom-apps",
        // Add, Edit and Repair share the stock Add Action dialog.
        FloatingWindowKey::AppEditorForm(_) => "add-action",
        FloatingWindowKey::FolderBookmarkForm(FolderBookmarkFormKind::FolderAlias) => "folder-alias",
        FloatingWindowKey::FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAdd) => "add-bookmark",
        FloatingWindowKey::FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAlias) => "bookmark-alias",
        note_graph::KEY => "note-graph",
        pinboard_list::KEY => "screenshot-pin-list",
        ocr_results::KEY => "ocr-result",
        image_crop::KEY => "image-crop-editor",
        password_generator::KEY => "password-generator",
        FloatingWindowKey::ScreenshotEditor(_) => "screenshot-editor",
        FloatingWindowKey::TempfileCreate => "create-tempfile",
        FloatingWindowKey::TempfileAlias => "tempfile-alias",
        favorites::KEY => "favorites",
        hotkey_directory::FLOATING_KEY => "hotkey-directory",
        paste_sequences::FLOATING_KEY => "paste-sequences",
        file_search::FLOATING_KEY => "file-search",
        folder_size::FLOATING_KEY => "folder-size",
        markdown_studio::FLOATING_KEY => "markdown-studio",
        diagram_studio::FLOATING_KEY => "diagram-studio",
        diagram_studio::VIEWER_KEY => "diagram-viewer",
        file_lock::FLOATING_KEY => "file-lock",
        duplicate_finder::FLOATING_KEY => "duplicate-finder",
        #[cfg(windows)]
        zip_extractor::FLOATING_KEY => "zip-extractor",
        mkmacro::FLOATING_KEY => "mkmacro",
        mkmacro::recording_review::FLOATING_KEY => "mkmacro-recording-review",
        legacy_macros::KEY => "legacy-macros",
        json_utility::KEY => "json-utility",
        xml_utility::KEY => "xml-toolkit",
        regex_tester::floating::KEY => "regex-tester",
        mkmacro::CATALOG_KEY => "mkmacro-action-catalog",
        mkmacro::EDITOR_KEY => "mkmacro-action-editor",
        FloatingWindowKey::MkMacroStepSearch => utility_host::MacroChildKind::StepSearch.key(),
        FloatingWindowKey::MkMacroRecordingAnnotation => utility_host::MacroChildKind::Annotation.key(),
        file_search_preview::FLOATING_KEY => "file-preview",
        FloatingWindowKey::MultiManager => "multi-manager",
        FloatingWindowKey::MultiManagerPaths => "multi-manager-settings",
        FloatingWindowKey::NoteEditor(_) => "note-editor",
        FloatingWindowKey::NotePrint(_) => "markdown-print",
        _ => return calculation_pad_child_key(window),
    };
    UtilityToolKey::parse(key).ok()
}

pub(super) fn calculation_pad_child_key(window: FloatingWindowKey) -> Option<UtilityToolKey> {
    let key = match window {
        FloatingWindowKey::CalculationCharts => "calculation-pad-charts",
        FloatingWindowKey::CalculationDependencies => "calculation-pad-dependencies",
        FloatingWindowKey::CalculationReference => "calculation-pad-reference",
        FloatingWindowKey::CalculationSensitivity => "calculation-pad-sensitivity",
        _ => return None,
    };
    UtilityToolKey::parse(key).ok()
}

fn attached_key(window: FloatingWindowKey, picker: Option<utility_host::MacroChildKind>) -> Option<UtilityToolKey> {
    if window == FloatingWindowKey::MkMacroWindowPicker {
        UtilityToolKey::parse(picker?.key()).ok()
    } else {
        utility_key(window)
    }
}

fn seed_attached_preference(
    workspace: &mut floating_workspace::FloatingWorkspace,
    window: FloatingWindowKey,
    preference: UtilitySizePreference,
    min: PreferredWindowSize,
    max: PreferredWindowSize,
) {
    if let UtilitySizePreference::Preferred(size) = preference {
        workspace.seed_preferred_size(window, PreferredWindowSize {
            width: size.width.clamp(min.width, max.width),
            height: size.height.clamp(min.height, max.height),
        });
    }
}

impl RootWindow {
    pub(super) fn attached_size_key(&self, window: FloatingWindowKey) -> Option<UtilityToolKey> {
        attached_key(window, self.mkmacro_picker_size_kind)
    }

    pub(super) fn seed_attached_utility_size(&mut self, window: FloatingWindowKey, cx: &App) {
        let Some(key) = self.attached_size_key(window) else { return; };
        let Some((min, max, _)) = self.floating_workspace_size_policy(window, cx) else { return; };
        let preference = {
            let mut store = self.utility_size_store.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.preference(key)
        };
        seed_attached_preference(&mut self.floating_workspace, window, preference, min, max);
    }

    pub(super) fn seed_macro_child_size(&mut self, window: FloatingWindowKey, kind: utility_host::MacroChildKind) {
        let Ok(key) = UtilityToolKey::parse(kind.key()) else { return; };
        let preference = self.utility_size_store.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner).preference(key);
        if let UtilitySizePreference::Preferred(size) = preference {
            let (width, height) = kind.sizes().1;
            self.floating_workspace.seed_preferred_size(window, PreferredWindowSize {
                width: size.width.max(width), height: size.height.max(height),
            });
        }
    }

    pub(super) fn seed_calculation_pad_child_attached_size(&mut self, window: FloatingWindowKey) {
        let Some(key) = calculation_pad_child_key(window) else { return; };
        let preference = self.utility_size_store.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .preference(key);
        if let UtilitySizePreference::Preferred(size) = preference {
            self.floating_workspace.seed_preferred_size(window, size);
        }
    }

    pub(super) fn save_attached_utility_size(
        &mut self,
        key: UtilityToolKey,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let result = self.utility_size_store.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(key, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => {
                self.launcher_search_error =
                    Some(format!("Could not save attached size for {}: {error}", key.as_str()));
                cx.notify();
            }
        }
    }

    pub(super) fn apply_docked_utility_reset(
        &mut self,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        if key == self.hash_tool_key {
            self.hash_docked_preferred_size = HASH_DOCK_FACTORY_SIZE;
            if self.hash_window.mode() == Some(HashPresentationMode::Docked)
                && let Some(generation) = self.hash_window.mount_generation()
                && self.hash_mount_generation.load(Ordering::Acquire) == generation
            {
                let epoch = self.hash_session.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner).epoch();
                self.cancel_docked_hash_resize_for_mount(generation, epoch);
            }
            cx.notify();
            return;
        }

        self.clear_note_form_pending_size_for_reset(key, revision);
        let windows = self.floating_workspace.window_keys().collect::<Vec<_>>();
        let mut changed = false;
        for window in windows {
            let owner_key = match window {
                FloatingWindowKey::NoteForm(id) => self.form_host_by_id(id, cx)
                    .and_then(|host| host.geometry_key()),
                _ => self.attached_size_key(window),
            };
            if owner_key == Some(key) {
                changed |= self.floating_workspace.reset_preferred_size(window);
            }
        }
        if changed { cx.notify(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::settings::UtilitySizeAcknowledgement;

    #[::core::prelude::v1::test]
    fn mkmacro_picker_attached_size_tracks_only_the_rendered_slot() {
        use utility_host::MacroChildKind::*;
        let picker = FloatingWindowKey::MkMacroWindowPicker;
        assert_eq!(utility_key(FloatingWindowKey::MkMacroRecordingAnnotation).unwrap().as_str(), "mkmacro-recording-annotation");
        assert!(attached_key(picker, None).is_none());
        assert_eq!(attached_key(picker, Some(WindowPicker)).unwrap().as_str(), "mkmacro-window-picker");
        assert_eq!(attached_key(picker, Some(LauncherPicker)).unwrap().as_str(), "mkmacro-launcher-picker");
        assert_eq!(attached_key(FloatingWindowKey::MkMacroStepSearch, Some(LauncherPicker)).unwrap().as_str(), "mkmacro-step-search");
    }

    #[::core::prelude::v1::test]
    fn only_current_committed_explicit_reset_changes_dock_geometry() {
        let key = UtilityToolKey::parse("file-search").unwrap();
        let revision = UtilitySizeRevision(7);
        let mut accepted = UtilitySizeAcceptedAcknowledgement {
            acknowledgement: UtilitySizeAcknowledgement {
                key,
                revision,
                preference: UtilitySizePreference::Reset,
                native_geometry: None,
                affects_size: true,
            },
            locally_resized: false,
            explicitly_reset: Some(revision),
        };
        let mut status = UtilitySizeStatus {
            preference: UtilitySizePreference::Reset,
            acknowledged_revision: Some(revision),
            pending_revision: None,
            failure: None,
        };
        assert!(committed_reset(&accepted, &status));
        accepted.explicitly_reset = None;
        assert!(!committed_reset(&accepted, &status));
        accepted.explicitly_reset = Some(revision);
        status.pending_revision = Some(UtilitySizeRevision(8));
        assert!(!committed_reset(&accepted, &status));
        status.pending_revision = None;
        status.acknowledged_revision = Some(UtilitySizeRevision(8));
        assert!(!committed_reset(&accepted, &status));
        status.acknowledged_revision = Some(revision);
        status.failure = Some((revision, "failed".into()));
        assert!(!committed_reset(&accepted, &status));
        status.failure = None;
        status.preference = UtilitySizePreference::Missing;
        assert!(!committed_reset(&accepted, &status));
        status.preference = UtilitySizePreference::Reset;
        accepted.acknowledgement.preference = UtilitySizePreference::Preferred(
            PreferredWindowSize { width: 800.0, height: 600.0 },
        );
        assert!(!committed_reset(&accepted, &status));
    }

    #[::core::prelude::v1::test]
    fn native_only_acknowledgement_preserves_unsuperseded_dock_reset() {
        use multi_launcher::settings::{NativeWindowGeometry, SavedWindowPosition};
        let reset = UtilitySizeRevision(7);
        let latest = UtilitySizeRevision(8);
        let mut accepted = UtilitySizeAcceptedAcknowledgement {
            acknowledgement: UtilitySizeAcknowledgement {
                key: UtilityToolKey::parse("file-search").unwrap(),
                revision: latest,
                preference: UtilitySizePreference::Reset,
                native_geometry: Some(NativeWindowGeometry::new(
                    SavedWindowPosition::new(40.0, 60.0).unwrap(),
                    PreferredWindowSize { width: 640.0, height: 480.0 },
                    1.0,
                ).unwrap()),
                affects_size: false,
            },
            locally_resized: false,
            explicitly_reset: Some(reset),
        };
        let mut status = UtilitySizeStatus {
            preference: UtilitySizePreference::Reset,
            acknowledged_revision: Some(latest),
            pending_revision: None,
            failure: None,
        };
        assert!(committed_reset(&accepted, &status));
        let preferred = UtilitySizePreference::Preferred(PreferredWindowSize { width: 800.0, height: 600.0 });
        accepted.acknowledgement.preference = preferred;
        status.preference = preferred;
        assert!(!committed_reset(&accepted, &status));
    }

    #[::core::prelude::v1::test]
    fn dock_mapping_keeps_distinct_owners_and_rejects_unregistered_windows() {
        assert_eq!(utility_key(file_search::FLOATING_KEY), UtilityToolKey::parse("file-search").ok());
        assert_eq!(utility_key(file_search_preview::FLOATING_KEY), UtilityToolKey::parse("file-preview").ok());
        assert_eq!(utility_key(diagram_studio::FLOATING_KEY), UtilityToolKey::parse("diagram-studio").ok());
        assert_eq!(utility_key(diagram_studio::VIEWER_KEY), UtilityToolKey::parse("diagram-viewer").ok());
        assert_eq!(utility_key(FloatingWindowKey::Settings), None);
    }

    #[::core::prelude::v1::test]
    fn calculation_pad_child_dock_sizes_have_independent_catalog_keys() {
        for (window, name) in [
            (FloatingWindowKey::CalculationCharts, "calculation-pad-charts"),
            (FloatingWindowKey::CalculationDependencies, "calculation-pad-dependencies"),
            (FloatingWindowKey::CalculationReference, "calculation-pad-reference"),
            (FloatingWindowKey::CalculationSensitivity, "calculation-pad-sensitivity"),
        ] {
            let key = UtilityToolKey::parse(name).unwrap();
            assert_eq!(calculation_pad_child_key(window), Some(key));
            assert_eq!(utility_key(window), Some(key));
        }
        assert_eq!(calculation_pad_child_key(FloatingWindowKey::CalculationPad), None);
    }

    #[::core::prelude::v1::test]
    fn calculation_pad_child_dock_reset_preserves_sibling_and_placement() {
        check_attached_reset(
            FloatingWindowKey::CalculationCharts,
            FloatingWindowKey::CalculationDependencies,
            "calculation-pad-charts",
            PreferredWindowSize { width: 700.0, height: 560.0 },
        );
    }

    #[::core::prelude::v1::test]
    fn recorder_and_tempfile_resets_restore_only_the_selected_factory_size() {
        use FloatingWindowKey::{TempfileAlias, TempfileCreate};
        check_attached_reset(screen_recorder::KEY, TempfileCreate, "screen-recording", screen_recorder::DEFAULT_SIZE);
        check_attached_reset(TempfileCreate, TempfileAlias, "create-tempfile", tempfile_view::DEFAULT_SIZE);
        check_attached_reset(TempfileAlias, screen_recorder::KEY, "tempfile-alias", tempfile_floating::ALIAS_DEFAULT_SIZE);
    }

    #[::core::prelude::v1::test]
    fn catalog_drafts_and_folder_bookmark_forms_reset_independently() {
        use floating_workspace::AppEditorFormWindowId;
        use FloatingWindowKey::{AppEditorForm, FolderBookmarkForm};
        let catalog = add_action::FLOATING_KEY;
        let draft = AppEditorForm(AppEditorFormWindowId(4, 1));
        let next = AppEditorForm(AppEditorFormWindowId(4, 2));
        assert_eq!(utility_key(draft), utility_key(next));
        check_attached_reset(catalog, draft, "custom-apps", add_action::FLOATING_DEFAULT_SIZE);
        check_attached_reset(next, catalog, "add-action", add_action::FORM_FLOATING_DEFAULT_SIZE);
        let folder = FolderBookmarkForm(FolderBookmarkFormKind::FolderAlias);
        let add = FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAdd);
        let alias = FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAlias);
        let default = folder_bookmark_forms::FLOATING_DEFAULT_SIZE;
        check_attached_reset(folder, alias, "folder-alias", default);
        check_attached_reset(add, folder, "add-bookmark", default);
        check_attached_reset(alias, add, "bookmark-alias", default);
    }

    #[::core::prelude::v1::test]
    fn attached_manager_sizes_match_stock_recipes() {
        assert_eq!(data_health_host::DEFAULT_SIZE, PreferredWindowSize { width: 760., height: 560. });
        assert_eq!(cpu_list::factory_size(0), PreferredWindowSize { width: 340., height: 127. });
        assert_eq!(cpu_list::factory_size(4), PreferredWindowSize { width: 340., height: 215. });
        assert_eq!(cpu_list::factory_size(32), PreferredWindowSize { width: 340., height: 523. });
        assert_eq!(hotfolder::MIN_SIZE, PreferredWindowSize { width: 680., height: 420. });
        assert_eq!(notification_inbox::MIN_SIZE, PreferredWindowSize { width: 420., height: 320. });
        assert_eq!(note_graph::DEFAULT_SIZE, PreferredWindowSize { width: 880., height: 620. });
    }

    #[::core::prelude::v1::test]
    fn manager_sizes_seed_within_policy_and_reset_independently() {
        use floating_workspace::{FloatingWorkspace, MountIdentity};
        assert_eq!(attached_key(todo_view::FLOATING_KEY, None), None);
        for (target, name, factory, min, max) in [
            (explorer_tabs::KEY, "explorer-tabs", explorer_tabs::DEFAULT_SIZE, explorer_tabs::MIN_SIZE, explorer_tabs::MAX_SIZE),
            (hotfolder::KEY, "hotfolder-manager", hotfolder::DEFAULT_SIZE, hotfolder::MIN_SIZE, hotfolder::MAX_SIZE),
            (notification_inbox::KEY, "notification-inbox", notification_inbox::DEFAULT_SIZE, notification_inbox::MIN_SIZE, notification_inbox::MAX_SIZE),
            (todo_list::KEY, "todos", todo_list::DEFAULT_SIZE, todo_list::MIN_SIZE, todo_list::MAX_SIZE),
            (brightness::KEY, "brightness", brightness::DEFAULT_SIZE, brightness::MIN_SIZE, brightness::MAX_SIZE),
            (volume_host::KEY, "volume", volume_host::DEFAULT_SIZE, volume_host::MIN_SIZE, volume_host::MAX_SIZE),
            (cpu_list::KEY, "cpu-usage", cpu_list::factory_size(4), cpu_list::MIN_SIZE, cpu_list::MAX_SIZE),
            (data_health_host::KEY, "data-recovery", data_health_host::DEFAULT_SIZE, data_health_host::MIN_SIZE, data_health_host::MAX_SIZE),
            (qr_generator::FLOATING_KEY, "qr-generator", qr_generator::DEFAULT_SIZE, qr_generator::MIN_SIZE, qr_generator::MAX_SIZE),
            (snippet_fill::KEY, "snippet-prompt", snippet_fill::DEFAULT_SIZE, snippet_fill::MIN_SIZE, snippet_fill::MAX_SIZE),
            (note_graph::KEY, "note-graph", note_graph::DEFAULT_SIZE, note_graph::MIN_SIZE, note_graph::MAX_SIZE),
            (pinboard_list::KEY, "screenshot-pin-list", pinboard_list::DEFAULT_SIZE, pinboard_list::MIN_SIZE, pinboard_list::MAX_SIZE),
            (ocr_results::KEY, "ocr-result", ocr_results::DEFAULT_SIZE, ocr_results::MIN_SIZE, ocr_results::MAX_SIZE),
            (image_crop::KEY, "image-crop-editor", image_crop::DEFAULT_SIZE, image_crop::MIN_SIZE, image_crop::MAX_SIZE),
            (password_generator::KEY, "password-generator", password_generator::DEFAULT_SIZE, password_generator::MIN_SIZE, password_generator::MAX_SIZE),
            (FloatingWindowKey::ScreenshotEditor(42), "screenshot-editor", screenshot_editor::DEFAULT_SIZE, screenshot_editor::MIN_SIZE, screenshot_editor::MAX_SIZE),
        ] {
            let mut workspace = FloatingWorkspace::default();
            workspace.mount(target, MountIdentity { generation: 1, session_epoch: 3 });
            let saved = PreferredWindowSize { width: min.width - 1., height: max.height + 1. };
            seed_attached_preference(&mut workspace, target, UtilitySizePreference::Preferred(saved), min, max);
            seed_attached_preference(&mut workspace, target, UtilitySizePreference::Preferred(factory), min, max);
            assert_eq!(workspace.preferred_size(target, factory),
                PreferredWindowSize { width: min.width, height: max.height });
            check_attached_reset(target, screen_recorder::KEY, name, factory);
        }
    }

    fn check_attached_reset(
        target: FloatingWindowKey,
        sibling: FloatingWindowKey,
        name: &str,
        factory: PreferredWindowSize,
    ) {
        use floating_workspace::{FloatingWorkspace, MountIdentity, PointerKind};
        let target_mount = MountIdentity { generation: 1, session_epoch: 12 };
        let sibling_mount = MountIdentity { generation: 2, session_epoch: 12 };
        let saved = PreferredWindowSize { width: 800.0, height: 630.0 };
        let viewport = AppliedWindowSize { width: 1516.0, height: 906.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(target, target_mount);
        workspace.mount(sibling, sibling_mount);
        workspace.seed_preferred_size(target, saved);
        workspace.seed_preferred_size(sibling, saved);
        let frame = workspace.fitted_rect(target, factory, viewport).unwrap();
        let capture = workspace.reserve_capture(target, target_mount, PointerKind::Resize).unwrap();
        assert!(workspace.begin_capture(capture, 0.0, 0.0, frame));
        let focus = workspace.focused_window();

        let key = UtilityToolKey::parse(name).unwrap();
        assert_eq!(attached_key(target, None), Some(key));
        for window in [target, sibling] {
            if utility_key(window) == Some(key) {
                assert!(workspace.reset_preferred_size(window));
            }
        }
        assert_eq!(workspace.preferred_size(target, factory), factory);
        assert_eq!(workspace.preferred_size(sibling, factory), saved);
        assert!(workspace.is_mounted(target, target_mount));
        assert!(workspace.is_mounted(sibling, sibling_mount));
        let reset = workspace.fitted_rect(target, factory, viewport).unwrap().requested;
        assert_eq!((reset.x, reset.y), (frame.requested.x, frame.requested.y));
        assert_eq!(workspace.focused_window(), focus);
        assert!(!workspace.capture_is_current(capture));
    }
}
