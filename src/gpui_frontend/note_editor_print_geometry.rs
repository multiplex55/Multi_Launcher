//! Shared size preference, independent host authority for each print draft.
use super::*;
use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision};
use multi_launcher::utility_geometry_binding::NativeGeometrySuppression;

const KEY: &str = "markdown-print";

pub(super) fn attached_size(preference: UtilitySizePreference) -> Option<PreferredWindowSize> {
    let UtilitySizePreference::Preferred(size) = preference else {
        return None;
    };
    Some(PreferredWindowSize { width: size.width.max(MIN_SIZE.width), height: size.height.max(MIN_SIZE.height) })
}

pub(super) struct PrintGeometry {
    owner: utility_mount::MountOwner,
    shell: utility_host::ShellGeometry,
    store: Arc<Mutex<UtilitySizeStore>>,
    deferred: Option<DeferredReset>,
}

impl PrintGeometry {
    pub(super) fn attach(root: &WeakEntity<RootWindow>, window: AnyWindowHandle, cx: &mut App) -> Option<Self> {
        let key = UtilityToolKey::parse(KEY).ok()?;
        let native =
            window.update(cx, |_, window, _| checked_native_window(window).ok().flatten()).ok().flatten()?;
        let root = root.upgrade()?;
        let root = root.read(cx);
        let store = root.utility_size_store.clone();
        let saved = {
            let mut sizes = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            sizes.track_key(key);
            sizes.effective_native_geometry(key)
        };
        if let Some(saved) = saved
            && let Some(target) = checked_geometry_target(native)
            && let Err(error) = restore_native_window_geometry(
                target,
                Some(saved),
                (MIN_SIZE.width as i32, MIN_SIZE.height as i32),
                1.0,
            )
        {
            tracing::warn!(%error, "Could not restore Export / Print geometry");
        }
        let owner = utility_mount::MountOwner::default();
        let shell = utility_host::ShellGeometry::attach(
            native,
            key,
            owner.attach(),
            root.hash_geometry_sequence.clone(),
            root.hash_wake_signal.clone(),
        )
        .map_err(|error| tracing::warn!(%error, "Could not observe Export / Print geometry"))
        .ok()?;
        Some(Self { owner, shell, store, deferred: None })
    }

    fn drain(&self) -> bool {
        let Some((sample, initial)) = self.shell.take() else {
            return false;
        };
        let Ok(key) = UtilityToolKey::parse(KEY) else {
            return false;
        };
        let mut store = self.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let factory = if store.native_reset_size_is_current(key) {
            utility_host::reset_factory_outer_size(self.shell.native, (DEFAULT_SIZE.width, DEFAULT_SIZE.height))
        } else {
            store.effective_native_geometry(key).is_none().then_some(initial).flatten()
        };
        match store.observe_native_geometry(key, sample, factory) {
            Ok(revision) => revision.is_some(),
            Err(error) => {
                tracing::warn!(%error, "Could not save Export / Print geometry");
                false
            }
        }
    }
}

impl Drop for PrintGeometry {
    fn drop(&mut self) {
        self.drain();
        self.owner.retire();
    }
}

pub(super) fn retire<T: 'static>(
    geometry: Option<PrintGeometry>,
    root: WeakEntity<RootWindow>,
    cx: &mut Context<T>,
) {
    if geometry.is_some_and(|geometry| geometry.drain()) {
        // The parent may itself be inside a root update while closing.
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| root.start_utility_size_ack_poll(cx));
        });
    }
}

#[derive(Clone)]
struct ResetOwner {
    parent: gpui::EntityId,
    mount: utility_mount::MountReceipt,
    revision: u64,
    preview: gpui::EntityId,
    generation: u64,
    window: WindowId,
    native: NativeWindow,
    observer: utility_mount::MountReceipt,
}

impl ResetOwner {
    fn matches(&self, current: &Self) -> bool {
        self.parent == current.parent
            && self.mount.is_current()
            && self.mount.matches(&current.mount)
            && self.revision == current.revision
            && self.preview == current.preview
            && self.generation == current.generation
            && self.window == current.window
            && self.native == current.native
            && self.observer.is_current()
            && self.observer.matches(&current.observer)
    }
}

// The shared shell tracks drag completion. Keep the original print draft's
// authority alongside it so a different draft cannot inherit that reset.
struct DeferredReset {
    revision: UtilitySizeRevision,
    owner: ResetOwner,
}

impl DeferredReset {
    fn resume(self, revision: UtilitySizeRevision, current: &ResetOwner) -> Option<ResetOwner> {
        (self.revision == revision && self.owner.matches(current)).then_some(self.owner)
    }
}

impl RootWindow {
    fn native_print_parents(&self, cx: &App) -> Vec<PrintParent> {
        self.note_editors
            .editors
            .values()
            .map(|editor| PrintParent::Note(editor.downgrade()))
            .chain(self.markdown_studio.iter().map(|studio| PrintParent::Studio(studio.downgrade())))
            .filter(|parent| {
                parent.read(cx, |view| view.print_host().is_some_and(|host| host.geometry.is_some())) == Some(true)
            })
            .collect()
    }

    fn print_reset_owner(&self, parent: &PrintParent, key: UtilityToolKey, cx: &App) -> Option<ResetOwner> {
        if self.restart_admission.is_fenced() {
            return None;
        }
        parent.read(cx, |view| {
            let context = view.print_context();
            let host = view.print_host()?;
            let window = host.native_window()?.window_id();
            let preview = host.view.read(cx);
            let shell = &host.geometry.as_ref()?.shell;
            let id = parent.id()?;
            if !context.current()
                || host.dock.is_some()
                || !preview.popout
                || preview.docking
                || preview.host_generation != host.generation
                || preview.owner.id() != Some(id)
                || !native_window_is_valid(shell.native)
                || !shell.reset_owner_current(key, shell.native, &shell.receipt)
            {
                return None;
            }
            Some(ResetOwner {
                parent: id,
                mount: context.mount.clone(),
                revision: context.revision.load(Ordering::Acquire),
                preview: host.view.entity_id(),
                generation: host.generation,
                window,
                native: shell.native,
                observer: shell.receipt.clone(),
            })
        })?
    }

    fn prepare_print_reset(
        &mut self,
        owner: &ResetOwner,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, NativeGeometrySuppression)> {
        let parent = self.print_parent_by_id(owner.preview, cx)?;
        if !owner.matches(&self.print_reset_owner(&parent, key, cx)?) {
            return None;
        }
        let target = checked_geometry_target(owner.native)?;
        let window = self.print_host_by_id(owner.preview, cx)?.native_window()?;
        if !window
            .update(cx, |_, window, _| checked_native_window(window).ok().flatten() == Some(owner.native))
            .unwrap_or(false)
        {
            return None;
        }
        parent.with_host_mut(cx, |host| {
            host.geometry.as_mut().map(|geometry| {
                if geometry.deferred.as_ref().is_some_and(|pending| pending.revision == revision) {
                    geometry.deferred = None;
                }
                geometry.shell.clear_pending_reset(revision);
            })
        })??;
        self.drain_note_print_geometry(cx, false);
        if !self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_current_accepted_native_reset(key, revision)
        {
            return None;
        }
        let suppression = parent.with_host_mut(cx, |host| {
            if !host.accepts(owner.preview, owner.generation, owner.window) || host.dock.is_some() {
                return None;
            }
            let geometry = host.geometry.as_mut()?;
            let shell = &mut geometry.shell;
            if !shell.reset_owner_current(key, owner.native, &owner.observer) {
                return None;
            }
            if let Some(previous) = geometry.deferred.take() {
                shell.clear_pending_reset(previous.revision);
            }
            let suppression = shell.prepare_reset(revision);
            if shell.pending_reset_revision() == Some(revision) {
                geometry.deferred = Some(DeferredReset { revision, owner: owner.clone() });
            }
            suppression
        })??;
        Some((target, suppression))
    }

    fn schedule_print_reset_owner(
        &self,
        owner: ResetOwner,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prepared =
                root.update(cx, |root, cx| root.prepare_print_reset(&owner, key, revision, cx)).ok().flatten();
            let Some((target, suppression)) = prepared else {
                return;
            };
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target,
                (DEFAULT_SIZE.width, DEFAULT_SIZE.height),
                (MIN_SIZE.width, MIN_SIZE.height),
                1.0,
            );
            drop(suppression);
            if let Err(error) = result {
                tracing::warn!(%error, "Could not reset Export / Print window size");
            }
        })
        .detach();
    }

    pub(in crate::gpui_frontend) fn schedule_note_print_native_reset(
        &mut self,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        if key.as_str() != KEY {
            return;
        }
        for parent in self.native_print_parents(cx) {
            if let Some(owner) = self.print_reset_owner(&parent, key, cx) {
                self.schedule_print_reset_owner(owner, key, revision, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn drain_note_print_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        let Ok(key) = UtilityToolKey::parse(KEY) else {
            return;
        };
        let mut pending = false;
        for parent in self.native_print_parents(cx) {
            let ready = parent
                .with_host_mut(cx, |host| {
                    let geometry = host.geometry.as_mut()?;
                    pending |= geometry.drain();
                    if detach {
                        host.geometry = None;
                        return None;
                    }
                    let deferred = geometry.deferred.as_ref()?;
                    if !geometry
                        .store
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .is_current_accepted_native_reset(key, deferred.revision)
                    {
                        geometry.shell.clear_pending_reset(deferred.revision);
                        geometry.deferred = None;
                        return None;
                    }
                    let revision = geometry.shell.take_ready_reset()?;
                    Some((revision, geometry.deferred.take()?))
                })
                .flatten();
            if let Some((revision, deferred)) = ready
                && let Some(current) = self.print_reset_owner(&parent, key, cx)
                && let Some(owner) = deferred.resume(revision, &current)
            {
                self.schedule_print_reset_owner(owner, key, revision, cx);
            }
        }
        if pending {
            self.start_utility_size_ack_poll(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn markdown_print_size_uses_stock_limits_and_independent_dock_instances() {
        assert_eq!((DEFAULT_SIZE.width, DEFAULT_SIZE.height), (850., 660.));
        assert_eq!((MIN_SIZE.width, MIN_SIZE.height), (560., 380.));
        assert_eq!(attached_size(UtilitySizePreference::Reset), None);
        assert_eq!(attached_size(UtilitySizePreference::Missing), None);
        let saved = PreferredWindowSize { width: 698., height: 251. };
        let seed = attached_size(UtilitySizePreference::Preferred(saved)).unwrap();
        assert_eq!((seed.width, seed.height), (698., 380.));
        let key = UtilityToolKey::parse(KEY).unwrap();
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let first = FloatingWindowKey::NotePrint(gpui::EntityId::from(5));
        let second = FloatingWindowKey::NotePrint(gpui::EntityId::from(6));
        for window in [first, second] {
            assert_eq!(docked_utility_sizes::utility_key(window), Some(key));
            workspace.mount(window, MountIdentity { generation: 1, session_epoch: 1 });
            workspace.seed_preferred_size(window, seed);
        }
        workspace.set_preferred_size(first, MIN_SIZE);
        workspace.unmount(first);
        assert_eq!(workspace.preferred_size(second, DEFAULT_SIZE), seed);
        for window in [first, second] {
            assert!(workspace.reset_preferred_size(window));
            assert_eq!(workspace.preferred_size(window, DEFAULT_SIZE), DEFAULT_SIZE);
        }
    }

    #[::core::prelude::v1::test]
    fn markdown_print_reset_requires_exact_parent_draft_and_live_native_observer() {
        let parent = utility_mount::MountOwner::default();
        let observer = utility_mount::MountOwner::default();
        let sibling = utility_mount::MountOwner::default();
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
        let issued = ResetOwner {
            parent: gpui::EntityId::from(4),
            mount: parent.attach(),
            revision: 9,
            preview: gpui::EntityId::from(5),
            generation: 2,
            window: WindowId::from(6),
            native,
            observer: observer.attach(),
        };
        assert!(issued.matches(&issued));
        let revision = UtilitySizeRevision(12);
        let drag = || DeferredReset { revision, owner: issued.clone() };
        let changed_draft = ResetOwner { revision: issued.revision + 1, ..issued.clone() };
        assert!(drag().resume(revision, &changed_draft).is_none());
        assert!(drag().resume(UtilitySizeRevision(13), &issued).is_none());
        assert!(drag().resume(revision, &issued).is_some());
        let other_native = NativeWindow { identity: ForegroundIdentity { hwnd: 2, ..native.identity } };
        for changed in [
            ResetOwner { parent: gpui::EntityId::from(8), ..issued.clone() },
            ResetOwner { mount: sibling.attach(), ..issued.clone() },
            ResetOwner { revision: 10, ..issued.clone() },
            ResetOwner { preview: gpui::EntityId::from(9), ..issued.clone() },
            ResetOwner { generation: 3, ..issued.clone() },
            ResetOwner { window: WindowId::from(7), ..issued.clone() },
            ResetOwner { native: other_native, ..issued.clone() },
            ResetOwner { observer: sibling.attach(), ..issued.clone() },
        ] {
            assert!(!issued.matches(&changed));
        }
        observer.retire();
        assert!(!issued.matches(&issued));
        let rebound = ResetOwner { observer: observer.attach(), ..issued.clone() };
        assert!(rebound.matches(&rebound));
        parent.retire();
        assert!(!rebound.matches(&rebound));
    }
}
