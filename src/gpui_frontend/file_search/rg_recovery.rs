use super::*;
use multi_launcher::settings::{
    FileSearchConfiguration, ScopedSetting, ScopedSettingChange, ScopedSettingValue, Settings,
};

fn selected_rg(
    path: &std::path::Path,
    resolve: impl FnOnce(&std::path::Path) -> Result<std::path::PathBuf, String>,
) -> Result<std::path::PathBuf, String> {
    let absolute = path.canonicalize().map_err(|e| format!("Invalid executable: {e}"))?;
    let resolved = resolve(&absolute)?.canonicalize().map_err(|e| e.to_string())?;
    if resolved != absolute {
        return Err("The selected file is not a usable ripgrep executable.".into());
    }
    Ok(absolute)
}

fn path_change(
    mut baseline: FileSearchSettings,
    selected: std::path::PathBuf,
) -> ScopedSettingChange {
    baseline.ui_preferences = Default::default();
    let mut desired = baseline.clone();
    desired.ripgrep_executable_path = selected;
    ScopedSettingChange {
        field: ScopedSetting::FileSearchConfiguration,
        baseline: ScopedSettingValue::FileSearch(FileSearchConfiguration(Box::new(baseline))),
        desired: ScopedSettingValue::FileSearch(FileSearchConfiguration(Box::new(desired))),
    }
}

fn recovery_source_current(visible: bool, pending: bool, current: u64, expected: u64) -> bool {
    visible && !pending && current == expected
}

impl FileSearchView {
    pub(super) fn recovery_current(
        &self,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        recovery_source_current(self.diagnostics.recovery_visible, self.diagnostics.recovery_pending,
            self.diagnostics.recovery_revision, revision)
            && self.form_gesture_current(mount, window, cx)
    }

    pub(super) fn locate_ripgrep(
        &mut self,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.recovery_current(mount, revision, window, cx) { return; }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten()
            .filter(|n| self.native == Some(*n)) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let path = state.settings_path.clone();
        let workers = state.settings_save_workers.clone();
        let visibility = state.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let popup = self.popout;
        if !json_utility::native_host_current(&visibility, visibility_revision, Some(native), popup) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let picker = rfd::FileDialog::new().set_parent(&*window).add_filter("Executable", &["exe"]);
        let worker_mount = mount.clone();
        let delivery_visibility = visibility.clone();
        let mount = mount.clone();
        let admission = self.admission.clone();
        let worker_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current() || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&visibility, visibility_revision, Some(native), popup)
            { return None; }
            let selected = picker.pick_file()?;
            let selected = selected_rg(&selected, |p| {
                multi_launcher::file_search::ripgrep::resolve_ripgrep_executable(p)
                    .map_err(|e| e.to_string())
            });
            Some(selected.and_then(|selected| {
                let settings = Settings::read_current(&worker_path).map_err(|e| e.to_string())?;
                let ScopedSettingValue::FileSearch(config) =
                    ScopedSetting::FileSearchConfiguration.value(&settings) else {
                    return Err("Could not read File Search settings.".into());
                };
                Ok((selected, *config.0))
            }))
        });
        self.form.picker_attempt = self.form.picker_attempt.wrapping_add(1).max(1);
        let attempt = self.form.picker_attempt;
        self.form.picker_pending = true;
        self.diagnostics.recovery_pending = true;
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.form.picker_attempt != attempt || !view.form.picker_pending { return; }
                view.form.picker_pending = false;
                view.diagnostics.recovery_pending = false;
                cx.notify();
                if !view.recovery_current(&mount, revision, window, cx)
                    || view.native != Some(native) || view.popout != popup
                    || root.read(cx).settings_path != path
                    || !json_utility::native_host_current(&delivery_visibility, visibility_revision, Some(native), popup)
                { return; }
                match result {
                    Some(Ok((selected, baseline))) => {
                        view.save_recovered_rg(selected, baseline, path, workers, revision, cx);
                    }
                    Some(Err(error)) => view.diagnostics.set_message(error),
                    None => {}
                }
            });
        }).detach();
        cx.notify();
    }

    fn save_recovered_rg(
        &mut self,
        selected: std::path::PathBuf,
        baseline: FileSearchSettings,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.upgrade() else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let change = path_change(baseline, selected.clone());
        let expected = change.desired.clone();
        let (receiver, token) = match workers.begin_scoped_preferences_save(path.clone(), vec![change]) {
            Ok(work) => work,
            Err(error) => { self.diagnostics.set_message(error); return; }
        };
        self.diagnostics.recovery_pending = true;
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break Err(
                        multi_launcher::settings::ScopedSettingsError::CommittedUnverified("No acknowledgement".into())),
                    Err(std::sync::mpsc::TryRecvError::Empty) =>
                        cx.background_executor().timer(std::time::Duration::from_millis(20)).await,
                }
            };
            workers.acknowledge_boolean_preference_save(token.id());
            let accepted = matches!(&result, Ok(ack) if ack.values ==
                [(ScopedSetting::FileSearchConfiguration, expected)]);
            if accepted {
                let _ = root.update(cx, |root, cx| {
                    if root.settings_path != path { return; }
                    root.file_search_settings.ripgrep_executable_path = selected.clone();
                    root.radial_runtime.invalidate_query_configuration();
                    if let Some(search) = root.file_search.clone() {
                        search.update(cx, |search, cx| {
                            // Adopt the path for the next request without retiring this search.
                            search.settings.ripgrep_executable_path = selected.clone();
                            cx.notify();
                        });
                    }
                    cx.notify();
                });
            }
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, _, cx| {
                view.diagnostics.recovery_pending = false;
                if accepted && root.read(cx).settings_path == path {
                    // The next search adopts the new executor. Leave the active search alone.
                    if view.diagnostics.recovery_revision == revision {
                        view.diagnostics.recovery_visible = false;
                        view.diagnostics.set_message("ripgrep configured for future searches.".into());
                    }
                } else if view.diagnostics.recovery_revision == revision {
                    view.diagnostics.set_message(match result {
                        Err(error) => format!("Could not verify ripgrep settings: {error}"),
                        Ok(_) => "Could not verify ripgrep settings.".into(),
                    });
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn file_search_rg_recovery_rejects_retired_or_pending_diagnostic() {
        assert!(recovery_source_current(true, false, 4, 4));
        assert!(!recovery_source_current(true, false, 5, 4));
        assert!(!recovery_source_current(false, false, 4, 4));
        assert!(!recovery_source_current(true, true, 4, 4));
    }

    #[::core::prelude::v1::test]
    fn file_search_rg_selection_rejects_fallback_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let selected = dir.path().join("selected.exe");
        let fallback = dir.path().join("fallback.exe");
        std::fs::write(&selected, b"fixture").unwrap();
        std::fs::write(&fallback, b"fixture").unwrap();
        assert!(selected_rg(&selected, |p| Ok(p.to_owned())).is_ok());
        assert!(selected_rg(&selected, |_| Ok(fallback)).is_err());
        assert!(selected_rg(&dir.path().join("missing"), |p| Ok(p.to_owned())).is_err());
        assert!(selected_rg(&selected, |_| Err("invalid".into())).is_err());
    }

    #[::core::prelude::v1::test]
    fn file_search_rg_change_preserves_sibling_settings() {
        let baseline = FileSearchSettings {
            ripgrep_executable_path: "old.exe".into(),
            ..Default::default()
        };
        let change = path_change(baseline.clone(), "new.exe".into());
        let ScopedSettingValue::FileSearch(before) = change.baseline else { panic!() };
        let ScopedSettingValue::FileSearch(after) = change.desired else { panic!() };
        let mut expected = *before.0;
        expected.ripgrep_executable_path = "new.exe".into();
        assert_eq!(*after.0, expected);
    }
}
