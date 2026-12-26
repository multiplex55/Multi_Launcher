//! Geometry belongs to one published Note Editor host. The persisted size is
//! shared, but a rehost or a second editor must never inherit its callbacks.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, NoteEditorWindowId};
use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision};
use multi_launcher::utility_geometry_binding::NativeGeometrySuppression;

const KEY: &str = "note-editor";

pub(in crate::gpui_frontend) struct NativeGeometry {
    owner: utility_mount::MountOwner,
    shell: utility_host::ShellGeometry,
}

impl Drop for NativeGeometry {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

#[derive(Clone)]
struct ResetOwner {
    host: HostReceipt,
    native: NativeWindow,
    editor: gpui::EntityId,
    transition: u64,
    observer: utility_mount::MountReceipt,
}

impl ResetOwner {
    fn matches(&self, current: &Self) -> bool {
        self.host == current.host
            && self.native == current.native
            && self.editor == current.editor
            && self.transition == current.transition
            && self.observer.is_current()
            && self.observer.matches(&current.observer)
    }
}

fn factory_size((width, height): (f32, f32)) -> PreferredWindowSize {
    let minimum = note_editor::FLOATING_MIN_SIZE;
    PreferredWindowSize { width: width.max(minimum.width), height: height.max(minimum.height) }
}

fn mount_attached(
    workspace: &mut floating_workspace::FloatingWorkspace,
    id: NoteEditorWindowId,
    mount: MountIdentity,
    docking_details: Option<bool>,
    preference: impl FnOnce(UtilityToolKey) -> UtilitySizePreference,
) {
    let window = FloatingWindowKey::NoteEditor(id);
    // A note opened from a native parent can reach its first attached
    // mount via Dock or closed-host recovery. Only seed that first mount.
    let fresh = !workspace.window_keys().any(|key| key == window);
    if let Some(details) = docking_details {
        workspace.mount_docked_note(id, mount, details);
    } else {
        workspace.mount(window, mount);
    }
    if fresh
        && let Some(key) = docked_utility_sizes::utility_key(window)
        && let UtilitySizePreference::Preferred(size) = preference(key)
    {
        workspace.seed_preferred_size(window, factory_size((size.width, size.height)));
    }
}

fn record_sample(
    store: &mut UtilitySizeStore,
    key: UtilityToolKey,
    (sample, initial): (UtilityNativeGeometrySample, Option<PreferredWindowSize>),
    reset_size: impl FnOnce() -> Option<PreferredWindowSize>,
) -> Result<Option<UtilitySizeRevision>, String> {
    let factory = if store.native_reset_size_is_current(key) {
        reset_size()
    } else {
        store.effective_native_geometry(key).is_none().then_some(initial).flatten()
    };
    store.observe_native_geometry(key, sample, factory)
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn note_editor_factory_size(&self) -> PreferredWindowSize {
        factory_size(self.search_catalog.note_panel_default_size)
    }

    pub(in crate::gpui_frontend) fn mount_note_editor_with_size(
        &mut self,
        id: NoteEditorWindowId,
        mount: MountIdentity,
        docking_details: Option<bool>,
    ) {
        let store = &self.utility_size_store;
        mount_attached(&mut self.floating_workspace, id, mount, docking_details, |key| {
            store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).preference(key)
        });
    }

    pub(in crate::gpui_frontend) fn attach_note_editor_geometry(
        &self,
        native: NativeWindow,
    ) -> Option<NativeGeometry> {
        let owner = utility_mount::MountOwner::default();
        let shell = utility_host::ShellGeometry::attach(
            native,
            UtilityToolKey::parse(KEY).ok()?,
            owner.attach(),
            Arc::clone(&self.hash_geometry_sequence),
            Arc::clone(&self.hash_wake_signal),
        )
        .map_err(|error| tracing::warn!(%error, "Could not observe Note Editor geometry"))
        .ok()?;
        Some(NativeGeometry { owner, shell })
    }

    fn save_note_editor_geometry(
        &self,
        native: NativeWindow,
        (sample, initial): (UtilityNativeGeometrySample, Option<PreferredWindowSize>),
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse(KEY) else {
            return;
        };
        let result = {
            let mut store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            record_sample(&mut store, key, (sample, initial), || {
                let size = self.note_editor_factory_size();
                utility_host::reset_factory_outer_size(native, (size.width, size.height))
            })
        };
        match result {
            Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "Could not save Note Editor geometry"),
        }
    }

    pub(in crate::gpui_frontend) fn detach_note_editor_geometry(
        &mut self,
        receipt: HostReceipt,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.note_native_hosts.hosts.get_mut(&receipt.key).filter(|host| host.receipt == receipt)
        else {
            return;
        };
        if let Some(geometry) = host.geometry.take()
            && let Some(sample) = geometry.shell.take()
        {
            self.save_note_editor_geometry(geometry.shell.native, sample, cx);
        }
    }

    pub(in crate::gpui_frontend) fn retire_note_editor_host(
        &mut self,
        receipt: HostReceipt,
        cx: &mut Context<Self>,
    ) -> Option<NativeHost> {
        self.detach_note_editor_geometry(receipt, cx);
        self.note_native_hosts.remove_current(receipt.key, receipt)
    }

    fn note_editor_reset_owner(
        &self,
        id: NoteEditorWindowId,
        key: UtilityToolKey,
        cx: &App,
    ) -> Option<ResetOwner> {
        if self.restart_admission.is_fenced() {
            return None;
        }
        let host = self.note_native_hosts.get(id)?;
        let shell = &host.geometry.as_ref()?.shell;
        let source = InheritedSource { key: id, host: host.receipt, native: host.native };
        if !self.inherited_note_host_current(source, cx)
            || !shell.reset_owner_current(key, host.native, &shell.receipt)
        {
            return None;
        }
        let editor = host.view.read(cx).editor.as_ref()?;
        let view = editor.read(cx);
        view.native_geometry_current(host.receipt).then(|| ResetOwner {
            host: host.receipt,
            native: host.native,
            editor: editor.entity_id(),
            transition: view.transition_id(),
            observer: shell.receipt.clone(),
        })
    }

    fn note_editor_reset_shell(&mut self, owner: &ResetOwner) -> Option<&mut utility_host::ShellGeometry> {
        let host = self.note_native_hosts.hosts.get_mut(&owner.host.key)?;
        let shell = &mut host.geometry.as_mut()?.shell;
        (host.receipt == owner.host
            && host.native == owner.native
            && owner.observer.is_current()
            && shell.receipt.matches(&owner.observer))
        .then_some(shell)
    }

    fn prepare_note_editor_reset(
        &mut self,
        owner: &ResetOwner,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, PreferredWindowSize, NativeGeometrySuppression)> {
        let current = self.note_editor_reset_owner(owner.host.key, key, cx)?;
        if !owner.matches(&current) {
            return None;
        }
        let target = checked_geometry_target(owner.native)?;
        let window = self.note_native_hosts.get(owner.host.key)?.window;
        if !window
            .update(cx, |_, window, _| checked_native_window(window).ok().flatten() == Some(owner.native))
            .unwrap_or(false)
        {
            return None;
        }
        self.note_editor_reset_shell(owner)?.clear_pending_reset(revision);
        // Every editor contributes to one preference. A newer user resize
        // in a sibling takes precedence before any programmatic resize.
        self.drain_note_editor_geometry(cx, false);
        if !self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_current_accepted_native_reset(key, revision)
        {
            return None;
        }
        let suppression = self.note_editor_reset_shell(owner)?.prepare_reset(revision)?;
        Some((target, self.note_editor_factory_size(), suppression))
    }

    fn schedule_note_editor_reset_owner(
        &mut self,
        owner: ResetOwner,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prepared = root
                .update(cx, |root, cx| root.prepare_note_editor_reset(&owner, key, revision, cx))
                .ok()
                .flatten();
            let Some((target, size, suppression)) = prepared else {
                return;
            };
            let minimum = note_editor::FLOATING_MIN_SIZE;
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target,
                (size.width, size.height),
                (minimum.width, minimum.height),
                1.0,
            );
            drop(suppression);
            if let Err(error) = result {
                tracing::warn!(%error, "Could not reset Note Editor window size");
            }
        })
        .detach();
    }

    pub(in crate::gpui_frontend) fn schedule_note_editor_native_reset(
        &mut self,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        if key.as_str() != KEY {
            return;
        }
        let owners = self
            .note_native_hosts
            .iter()
            .filter_map(|(&id, _)| self.note_editor_reset_owner(id, key, cx))
            .collect::<Vec<_>>();
        for owner in owners {
            self.schedule_note_editor_reset_owner(owner, key, revision, cx);
        }
    }

    pub(in crate::gpui_frontend) fn drain_note_editor_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        let mut samples = Vec::new();
        let mut resets = Vec::new();
        for host in self.note_native_hosts.hosts.values_mut() {
            let Some(geometry) = &mut host.geometry else {
                continue;
            };
            if let Some(sample) = geometry.shell.take() {
                samples.push((host.native, sample));
            }
            if detach {
                host.geometry = None;
            } else if let Some(revision) = geometry.shell.take_ready_reset() {
                resets.push((host.receipt, revision));
            }
        }
        for (native, sample) in samples {
            self.save_note_editor_geometry(native, sample, cx);
        }
        let Ok(key) = UtilityToolKey::parse(KEY) else {
            return;
        };
        for (receipt, revision) in resets {
            if let Some(owner) = self.note_editor_reset_owner(receipt.key, key, cx)
                && owner.host == receipt
            {
                self.schedule_note_editor_reset_owner(owner, key, revision, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(generation: u64) -> MountIdentity {
        MountIdentity { generation, session_epoch: 7 }
    }

    #[::core::prelude::v1::test]
    fn first_attached_mount_seeds_shared_size_without_overwriting_a_sibling_on_dock() {
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let first = NoteEditorWindowId(11);
        let second = NoteEditorWindowId(12);
        let first_key = FloatingWindowKey::NoteEditor(first);
        let second_key = FloatingWindowKey::NoteEditor(second);
        let factory = factory_size((594.0, 387.0));
        let saved = PreferredWindowSize { width: 680.0, height: 502.0 };
        let resized = PreferredWindowSize { width: 748.0, height: 557.0 };
        let seed = |key: UtilityToolKey| {
            assert_eq!(key.as_str(), KEY);
            UtilitySizePreference::Preferred(saved)
        };
        mount_attached(&mut workspace, first, mount(1), None, seed);
        mount_attached(&mut workspace, second, mount(2), Some(false), seed);
        assert_eq!(workspace.preferred_size(first_key, factory), saved);
        assert_eq!(workspace.preferred_size(second_key, factory), saved);
        workspace.set_preferred_size(first_key, resized);
        workspace.unmount(first_key);
        mount_attached(&mut workspace, first, mount(3), Some(false), |_| panic!("retained mount reseeded"));
        assert_eq!(workspace.preferred_size(first_key, factory), resized);
        assert_eq!(workspace.preferred_size(second_key, factory), saved);
        let reset = UtilityToolKey::parse(KEY).unwrap();
        for window in [first_key, second_key] {
            assert_eq!(docked_utility_sizes::utility_key(window), Some(reset));
            assert!(workspace.reset_preferred_size(window));
            assert_eq!(workspace.preferred_size(window, factory), factory);
            assert!(!workspace.has_explicit_size(window));
        }
        assert!(workspace.is_mounted(first_key, mount(3)));
        assert!(workspace.is_mounted(second_key, mount(2)));
    }

    #[::core::prelude::v1::test]
    fn configured_factory_and_reset_leave_attached_growth_unconstrained() {
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let id = NoteEditorWindowId(1);
        let key = FloatingWindowKey::NoteEditor(id);
        let size = factory_size((623.0, 396.0));
        assert_eq!((size.width, size.height), (623.0, 396.0));
        assert_eq!(factory_size((100.0, 120.0)), note_editor::FLOATING_MIN_SIZE);
        workspace.set_client_viewport(AppliedWindowSize { width: 1516.0, height: 937.0 });
        mount_attached(&mut workspace, id, mount(1), None, |_| UtilitySizePreference::Reset);
        assert!(!workspace.has_explicit_size(key));
        let expanded = factory_size((812.0, 565.0));
        let before = workspace.fit_content_sized_client_window(key, expanded, None).unwrap();
        assert!(workspace.reset_preferred_size(key));
        let after = workspace.fit_content_sized_client_window(key, size, None).unwrap();
        assert_eq!((before.fitted.x, before.fitted.y), (after.fitted.x, after.fitted.y));
        assert_eq!((after.fitted.width, after.fitted.height), (size.width, size.height));
    }

    #[::core::prelude::v1::test]
    fn reset_rejects_changed_editor_transition_host_and_observer() {
        let observer = utility_mount::MountOwner::default();
        let host = HostReceipt {
            key: NoteEditorWindowId(1),
            mount: mount(7),
            transition: 4,
            presentation: 6,
            window: WindowId::from(7),
        };
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
        let issued = ResetOwner {
            host,
            native,
            editor: gpui::EntityId::from(19),
            transition: 4,
            observer: observer.attach(),
        };
        assert!(issued.matches(&issued));
        for changed in [
            HostReceipt { key: NoteEditorWindowId(2), ..host },
            HostReceipt { mount: mount(8), ..host },
            HostReceipt { window: WindowId::from(8), ..host },
            HostReceipt { presentation: 7, ..host },
            HostReceipt { transition: 5, ..host },
        ] {
            assert!(!issued.matches(&ResetOwner { host: changed, ..issued.clone() }));
        }
        assert!(!issued.matches(&ResetOwner { editor: gpui::EntityId::from(20), ..issued.clone() }));
        assert!(!issued.matches(&ResetOwner { transition: 5, ..issued.clone() }));
        let replacement = NativeWindow { identity: ForegroundIdentity { hwnd: 2, ..native.identity } };
        assert!(!issued.matches(&ResetOwner { native: replacement, ..issued.clone() }));
        let sibling = utility_mount::MountOwner::default();
        assert!(!issued.matches(&ResetOwner { observer: sibling.attach(), ..issued.clone() }));
        observer.retire();
        assert!(!issued.matches(&issued));
    }

    #[::core::prelude::v1::test]
    fn retirement_and_sibling_samples_respect_reset_position_and_newer_resize() {
        use multi_launcher::settings::{Settings, UtilityDialogSizes};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json").to_string_lossy().into_owned();
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.save(&path).unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        let mut store = UtilitySizeStore::new(path, workers.clone(), UtilityDialogSizes::default());
        let key = UtilityToolKey::parse(KEY).unwrap();
        let factory = PreferredWindowSize { width: 641.0, height: 432.0 };
        let sample = |sequence, left, resized: bool| {
            let bounds = PhysicalWindowRect { left, top: 50, right: left + 790, bottom: 610 };
            (
                UtilityNativeGeometrySample {
                    position: bounds,
                    position_scale: 1.0,
                    position_sequence: sequence,
                    size: resized.then_some(bounds),
                    size_sequence: resized.then_some(sequence),
                },
                None,
            )
        };
        store.reset(key, 4).unwrap();
        let observe = |store: &mut UtilitySizeStore, sequence, left, resized| {
            record_sample(store, key, sample(sequence, left, resized), || Some(factory)).unwrap().is_some()
        };
        assert!(!observe(&mut store, 3, 130, true));
        assert!(observe(&mut store, 5, 145, false));
        let moved = store.effective_native_geometry(key).unwrap();
        assert_eq!(moved.position.x, 145.0);
        assert_eq!(moved.size, factory);
        assert!(store.native_reset_size_is_current(key));
        assert!(observe(&mut store, 8, 150, true));
        assert!(!observe(&mut store, 7, 200, true));
        assert!(!store.native_reset_size_is_current(key));
        let newer = store.effective_native_geometry(key).unwrap();
        assert_eq!((newer.position.x, newer.size.width), (150.0, 790.0));
        workers.join_all();
    }
}
