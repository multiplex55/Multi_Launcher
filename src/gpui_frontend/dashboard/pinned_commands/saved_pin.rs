//! Pinned saved actions use actions.json, independently of the Folders provider.
use super::{
    Action, ActionIdLookup, App, Arc, AtomicU64, Ordering, Origin, PinActivation, PinnedRow,
    RootWindow, Window, row_is_current,
};
use crate::gpui_frontend::{external_launch, saved_folder};
use multi_launcher::commands::ExternalCommand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum SavedPinKind {
    Application,
    Folder,
    Url,
}

pub(super) fn command(
    row: &PinnedRow,
    actions: &ActionIdLookup,
) -> Option<(SavedPinKind, ExternalCommand)> {
    if row.key.starts_with("fav:") || actions.get(&row.key) != Some(&row.action) {
        return None;
    }
    if let Some(url) = external_launch::saved_url(&row.action) {
        return Some((SavedPinKind::Url, url));
    }
    if let Some(application) = external_launch::saved_local_application(&row.action) {
        return Some((SavedPinKind::Application, application));
    }
    saved_folder::candidate(&row.action).map(|folder| (SavedPinKind::Folder, folder))
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct SavedPinOrigin {
    pin: Origin,
    pub(in crate::gpui_frontend) kind: SavedPinKind,
    canonical: Arc<[Action]>,
    catalog_epoch: Arc<AtomicU64>,
}

impl SavedPinOrigin {
    pub(super) fn new(pin: Origin, kind: SavedPinKind, root: &RootWindow) -> Self {
        Self {
            pin,
            kind,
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
                Some(PinActivation::Saved(kind, _)) if kind == self.kind
            )
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.catalog_epoch.load(Ordering::Acquire) == self.pin.catalog_revision
            && self.pin.saved_favorites_current()
            && self.pin.layout_current()
    }

    // A successful launch may have deactivated the launcher before label delivery.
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
                Some(PinActivation::Saved(kind, _)) if kind == self.kind
            )
    }

    pub(in crate::gpui_frontend) fn durable_association(
        &self,
        expected: &ExternalCommand,
    ) -> anyhow::Result<()> {
        let (actions, favorites) = self.pin.durable_catalog(&self.canonical)?;
        anyhow::ensure!(
            row_is_current(&self.pin.row, &self.pin.config, &actions, &favorites)
                && command(&self.pin.row, &actions)
                    .is_some_and(|(kind, cmd)| kind == self.kind && &cmd == expected),
            "Pinned saved action changed."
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
    use super::{SavedPinKind, SavedPinOrigin, handoff_epoch};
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
        check_saved_pins(temp, first, second, SavedPinKind::Folder);
    }

    #[test]
    fn saved_url_pins_require_exact_occurrence_and_live_persisted_catalog() {
        let url = |name: &str| Action {
            label: name.into(),
            desc: "URL".into(),
            action: format!("http://127.0.0.1:38123/fixture%20path?probe={name}%2fTag"),
            args: None,
        };
        check_saved_pins(
            tempfile::tempdir().unwrap(),
            url("Alpha"),
            url("Beta"),
            SavedPinKind::Url,
        );
    }

    #[test]
    fn saved_application_pins_keep_arguments_and_require_exact_persisted_occurrence() {
        let app = |name: &str| Action {
            label: name.into(),
            desc: "Application".into(),
            action: format!(r"C:\Fixture apps\{name}.EXE"),
            args: Some(format!(r#"--window "Saved {name}" 70 100 440 180"#)),
        };
        check_saved_pins(
            tempfile::tempdir().unwrap(),
            app("Alpha"),
            app("Beta"),
            SavedPinKind::Application,
        );
    }

    #[test]
    fn saved_pin_uses_strict_http_literals_without_directory_membership() {
        let classify = |raw: &str, args: Option<&str>| {
            let action = Action {
                label: "fixture".into(),
                desc: String::new(),
                action: raw.into(),
                args: args.map(str::to_owned),
            };
            let lookup = ActionIdLookup::new(Arc::new(vec![action.clone()]));
            let row = super::PinnedRow {
                index: 0,
                occurrence: 0,
                key: raw.into(),
                action,
            };
            pin_activation(&row, &lookup, &[])
        };
        let literal = "HTTPS://Example.COM:443/a.txt?query=Mixed%2fValue#Part";
        assert!(matches!(classify(literal, Some("  ")),
            Some(PinActivation::Saved(SavedPinKind::Url, command)) if command.target == literal));
        assert!(classify(literal, Some("--extra")).is_none());
        for invalid in [
            "https://example.com/a b",
            "http://example.com/%2G",
            "https://user:password@example.com/",
            "https:///example.com",
            "ftp://example.com/file.txt",
            "file:///C:/fixture.txt",
        ] {
            assert!(classify(invalid, None).is_none(), "{invalid}");
        }
    }

    fn check_saved_pins(
        temp: tempfile::TempDir,
        first: Action,
        second: Action,
        kind: SavedPinKind,
    ) {
        let catalog = vec![first.clone(), second.clone()];
        let verified = match kind {
            SavedPinKind::Folder => {
                let rows = saved_folder::verified_actions(&catalog);
                assert_eq!(rows, catalog);
                rows
            }
            SavedPinKind::Url | SavedPinKind::Application => vec![],
        };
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
            matches!(pin_activation(row, &actions, &verified), Some(PinActivation::Saved(actual, command))
                if actual == kind && command.target == first.action && command.args == first.args)
        );
        if kind == SavedPinKind::Folder {
            assert!(pin_activation(row, &actions, &[]).is_none());
        }
        assert!(pin_activation(&rows[3], &actions, &[rows[3].action.clone()]).is_none());
        let missing = ActionIdLookup::new(Arc::new(vec![]));
        let fallback = project(&config, &missing, &favorites);
        assert!(pin_activation(&fallback[0], &missing, &[fallback[0].action.clone()]).is_none());
        let mut changed = config.clone();
        changed.action_ids.swap(1, 2);
        assert!(!row_is_current(row, &changed, &actions, &favorites));
        let mut replaced = catalog.clone();
        if kind == SavedPinKind::Application {
            replaced[0].args = Some("--changed".into());
        } else {
            replaced[0].label.push('x');
        }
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
        let origin = SavedPinOrigin {
            kind,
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
