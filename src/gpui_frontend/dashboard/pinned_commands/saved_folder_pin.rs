//! Pinned saved actions use actions.json, independently of the Folders provider.
use super::{
    Action, ActionIdLookup, App, Arc, AtomicU64, Ordering, Origin, PinActivation, PinnedRow,
    RootWindow, Window, row_is_current,
};
use crate::gpui_frontend::saved_folder;
use multi_launcher::commands::ExternalCommand;

pub(super) fn command(row: &PinnedRow, actions: &ActionIdLookup) -> Option<ExternalCommand> {
    if row.key.starts_with("fav:") || actions.get(&row.key) != Some(&row.action) {
        return None;
    }
    saved_folder::candidate(&row.action)
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct PinnedSavedFolderOrigin {
    pin: Origin,
    canonical: Arc<[Action]>,
    catalog_epoch: Arc<AtomicU64>,
}

impl PinnedSavedFolderOrigin {
    pub(super) fn new(pin: Origin, root: &RootWindow) -> Self {
        Self {
            pin,
            canonical: root.search_catalog.canonical_saved.clone(),
            catalog_epoch: root.search_catalog.canonical_epoch.clone(),
        }
    }

    pub(in crate::gpui_frontend) fn action(&self) -> &Action {
        &self.pin.row.action
    }

    pub(in crate::gpui_frontend) fn revision(&self) -> u64 {
        self.pin.revision
    }

    pub(in crate::gpui_frontend) fn current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.pin.current(root, window, cx)
            && matches!(
                self.pin.activation(root),
                Some(PinActivation::SavedFolder(_))
            )
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.catalog_epoch.load(Ordering::Acquire) == self.pin.catalog_revision
            && self.pin.folder_favorites_current()
            && self.pin.layout_current()
    }

    // Only for entering the label after a successful, already-entered shell
    // handoff. Explorer may have deactivated the launcher in the meantime.
    pub(in crate::gpui_frontend) fn handoff_current(
        &self,
        root: &RootWindow,
        window: &Window,
    ) -> bool {
        handoff_epoch(
            self.pin.epoch,
            root.dashboard_epoch,
            window.is_window_active(),
        ) && Arc::ptr_eq(&self.pin.source, &root.dashboard_source)
            && self.layout_current()
            && matches!(
                self.pin.activation(root),
                Some(PinActivation::SavedFolder(_))
            )
    }

    pub(in crate::gpui_frontend) fn durable_folder(
        &self,
        expected: &ExternalCommand,
    ) -> anyhow::Result<()> {
        let (actions, favorites) = self.pin.durable_catalog(&self.canonical)?;
        anyhow::ensure!(
            row_is_current(&self.pin.row, &self.pin.config, &actions, &favorites)
                && command(&self.pin.row, &actions).as_ref() == Some(expected),
            "Pinned saved folder changed."
        );
        Ok(())
    }
}

fn handoff_epoch(issued: u64, current: u64, active: bool) -> bool {
    current == issued || (!active && current == issued.wrapping_add(1))
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::{
        Action, ActionIdLookup, FavEntry, Origin, PinActivation, PinnedCommandsConfig,
        PinnedLayout, Source, pin_activation, project, row_is_current,
    };
    use super::{PinnedSavedFolderOrigin, handoff_epoch};
    use crate::gpui_frontend::{saved_folder, wake::HashWakeSignal};
    use std::sync::{Arc, atomic::AtomicU64};

    #[test]
    fn saved_folder_pins_require_verified_exact_occurrence_and_live_persisted_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let path = temp.path().join(name);
            std::fs::create_dir(&path).unwrap();
            Action {
                label: name.into(),
                desc: "folder".into(),
                action: path.to_str().unwrap().into(),
                args: None,
            }
        };
        let first = folder("Café Alpha");
        let second = folder("Beta");
        let catalog = vec![first.clone(), second.clone()];
        let verified = saved_folder::verified_actions(&catalog);
        assert_eq!(verified, catalog);
        let actions = ActionIdLookup::new(Arc::new(catalog.clone()));
        let favorites = vec![FavEntry {
            label: first.label.clone(),
            action: first.action.clone(),
            args: None,
        }];
        let config = PinnedCommandsConfig {
            action_ids: vec![
                first.action.clone(),
                second.action.clone(),
                first.action.clone(),
                format!("fav:{}", first.label),
            ],
            layout: PinnedLayout::List,
        };
        let rows = project(&config, &actions, &favorites);
        let row = &rows[2];
        assert_eq!((row.index, row.occurrence), (2, 1));
        assert!(
            matches!(pin_activation(row, &actions, &verified), Some(PinActivation::SavedFolder(command)) if command.target == first.action)
        );
        assert!(pin_activation(row, &actions, &[]).is_none());
        assert!(pin_activation(&rows[3], &actions, &[rows[3].action.clone()]).is_none());
        let missing = ActionIdLookup::new(Arc::new(vec![]));
        let fallback = project(&config, &missing, &favorites);
        assert!(pin_activation(&fallback[0], &missing, &[fallback[0].action.clone()]).is_none());
        let mut changed = config.clone();
        changed.action_ids.swap(1, 2);
        assert!(!row_is_current(row, &changed, &actions, &favorites));
        let mut replaced = catalog.clone();
        replaced[0].label.push('x');
        let replacement = ActionIdLookup::new(Arc::new(replaced.clone()));
        assert!(pin_activation(row, &replacement, &verified).is_none());

        let layout = temp.path().join("dashboard.json");
        let write = |config: &PinnedCommandsConfig| {
            std::fs::write(&layout, serde_json::json!({
                "slots":[{"id":"pins","widget":"pinned_commands","row":0,"col":0,"settings":config}]
            }).to_string()).unwrap();
        };
        write(&config);
        let mut settings = multi_launcher::settings::DashboardSettings::default();
        settings.config_path = Some(layout.to_str().unwrap().into());
        let source = Arc::new(Source::start(
            settings,
            true,
            temp.path().join("clipboard.json"),
            Arc::new(HashWakeSignal::default()),
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = source.snapshot() {
                break snapshot;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        let origin = PinnedSavedFolderOrigin {
            pin: Origin {
                source: source.clone(),
                slot: snapshot.slots[0].identity.clone(),
                generation: snapshot.generation,
                epoch: 4,
                revision: 5,
                catalog_revision: 6,
                config: Arc::new(config),
                favorites: Arc::new(favorites.clone()),
                favorites_revision: None,
                row: row.clone(),
            },
            canonical: catalog.clone().into(),
            catalog_epoch: Arc::new(AtomicU64::new(6)),
        };
        let path = temp.path().join("actions.json");
        let fav = temp.path().join("fav.json");
        let durable = || {
            origin.pin.durable_catalog_at(
                &origin.canonical,
                path.to_str().unwrap(),
                fav.to_str().unwrap(),
            )
        };
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).unwrap();
        std::fs::write(&fav, serde_json::to_vec(&favorites).unwrap()).unwrap();
        let (current, entries) = durable().unwrap();
        assert!(row_is_current(
            &origin.pin.row,
            &origin.pin.config,
            &current,
            &entries
        ));
        std::fs::write(&path, serde_json::to_vec(&replaced).unwrap()).unwrap();
        assert!(durable().is_err());
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).unwrap();
        std::fs::write(&fav, b"[]").unwrap();
        assert!(durable().is_err());
        std::fs::write(&fav, serde_json::to_vec(&favorites).unwrap()).unwrap();
        write(&changed);
        assert!(durable().is_err());
        source.shutdown();
    }

    #[test]
    fn handoff_permits_only_the_current_or_single_deactivated_epoch() {
        assert!(handoff_epoch(4, 4, true));
        assert!(handoff_epoch(4, 5, false));
        assert!(!handoff_epoch(4, 5, true));
        assert!(!handoff_epoch(4, 6, false));
    }
}
