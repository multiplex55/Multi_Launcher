//! Single GPUI owner for radial persistence, filesystem changes and input handoffs.
use super::*;
use multi_launcher::radial::{
    authoring::{self, AuthoringMainEndpoint, AuthoringReply, AuthoringRequest},
    store::{ExternalReloadOutcome, RadialStore},
    watch::RadialConfigWatcher,
};
use multi_launcher::hotkey::launcher_invocation::RouteHandoff;
use std::{collections::VecDeque, path::PathBuf};

enum Job {
    Author(AuthoringRequest),
    External,
    Settings,
}

enum Pending {
    Applying {
        receipt: RouteHandoff,
        previous: invocation::ObserverRoutes,
        next: invocation::ObserverRoutes,
        job: Job,
        settings: Box<Settings>,
        document: Arc<RadialDocument>,
    },
    Restoring {
        receipt: RouteHandoff,
        restored: invocation::ObserverRoutes,
        job: Job,
        error: String,
        settings: Box<Settings>,
    },
}

pub(super) struct Publication {
    root: AppDataRoot,
    settings_path: PathBuf,
    active_settings: Settings,
    store: RadialStore,
    watcher: Option<RadialConfigWatcher>,
    endpoint: AuthoringMainEndpoint,
    preview: authoring::native_preview::NativePreviewCoordinator,
    queue: VecDeque<Job>,
    pending: Option<Pending>,
    fence: Option<invocation::RadialFence>,
}

fn failed(request: &AuthoringRequest, message: String) -> AuthoringReply {
    AuthoringReply::Failed {
        id: request.id(), generation: request.generation(),
        editor_session: request.editor_session(), message,
    }
}

impl Publication {
    pub(super) fn finish_publication_turn(&mut self) {
        if self.pending.is_none() { self.fence.take(); }
    }

    pub(super) fn shutdown(&mut self) -> Result<(), String> {
        self.preview.shutdown_checked()
    }

    pub(super) fn start(root: &AppDataRoot, settings_path: PathBuf, active_settings: Settings, wake: Sender<()>) -> Result<Self, String> {
        let store = RadialStore::new(root).map_err(|error| error.to_string())?;
        if let Err(error) = store.reload() { tracing::warn!(%error, "Radial document retained at startup"); }
        let wake_reply = wake.clone();
        let (client, endpoint) = authoring::authoring_control_service_with_wake(Some(Arc::new(move || {
            let _ = wake_reply.send(());
        })));
        multi_launcher::gui::install_radial_authoring_client(client);
        let preview = authoring::native_preview::NativePreviewCoordinator::new(wake.clone(), root.path().to_path_buf());
        let watcher = RadialConfigWatcher::start(root.path(), wake).map_err(|error| {
            tracing::warn!(%error, "Radial external changes cannot be watched");
            error
        }).ok();
        Ok(Self { root: root.clone(), settings_path, active_settings, store, watcher, endpoint, preview, queue: VecDeque::new(), pending: None, fence: None })
    }

    fn reply(&self, job: &Job, error: String) -> Option<String> {
        if let Job::Author(request) = job {
            let _ = self.endpoint.reply_tx.send(failed(request, error));
            None
        } else { Some(error) }
    }

    fn collect(&mut self) {
        use multi_launcher::radial::authoring::native_preview::NativePreviewNotice;
        for notice in self.preview.poll() {
            let reply = match notice {
                NativePreviewNotice::Diagnostics { lease, diagnostics } =>
                    AuthoringReply::NativePreviewDiagnostics { editor_session: lease.editor_session, lease, diagnostics },
                NativePreviewNotice::Failed { lease, message } =>
                    AuthoringReply::NativePreviewFailed { editor_session: lease.editor_session, lease, message },
                NativePreviewNotice::Stopped(lease) => AuthoringReply::NativePreviewStopped {
                    id: lease.request_id, generation: lease.generation, editor_session: lease.editor_session,
                },
            };
            let _ = self.endpoint.reply_tx.send(reply);
        }
        if let Some(watcher) = &self.watcher {
            let changes = watcher.take();
            if changes.document { self.queue.push_back(Job::External); }
        }
        while let Ok(request) = self.endpoint.request_rx.try_recv() {
            self.queue.push_back(Job::Author(request));
        }
    }

    fn immediate(&mut self, request: &AuthoringRequest, controller: &RadialController) -> Option<AuthoringReply> {
        let id = request.id();
        let generation = request.generation();
        let editor_session = request.editor_session();
        Some(match request {
            AuthoringRequest::Snapshot { .. } => self.store.authoring_snapshot()
                .map(|snapshot| AuthoringReply::Snapshot { id, generation, editor_session, snapshot })
                .unwrap_or_else(|error| failed(request, error.to_string())),
            AuthoringRequest::ExportPackage { roots, expected_revision, expected_disk_sha256, .. } =>
                self.store.export_package(roots, *expected_revision, &expected_disk_sha256.0)
                    .map(|bytes| AuthoringReply::PackageExported { id, generation, editor_session, bytes: bytes.into() })
                    .unwrap_or_else(|error| failed(request, error.to_string())),
            AuthoringRequest::ExportSkin { skin_id, expected_revision, expected_disk_sha256, .. } =>
                self.store.export_skin_bundle(skin_id, *expected_revision, &expected_disk_sha256.0)
                    .map(|bytes| AuthoringReply::PackageExported { id, generation, editor_session, bytes: bytes.into() })
                    .unwrap_or_else(|error| failed(request, error.to_string())),
            AuthoringRequest::PrepareEmbeddedPreview { candidate, menu_id, selected, anchor, work_area, scale, token, projection, .. } =>
                self.preview.prepare_frame(candidate, menu_id, *anchor, *work_area, *scale, generation.0, selected.as_ref(), projection)
                    .map(|input| AuthoringReply::EmbeddedPreviewPrepared { id, generation, editor_session, token: token.clone(), input: Arc::new(input) })
                    .unwrap_or_else(|error| failed(request, error)),
            AuthoringRequest::StartNativePreview { candidate, menu_id, expected_revision, expected_disk_sha256, sample_external_context, projection, .. } => {
                let result = self.store.authoring_snapshot().map_err(|error| error.to_string()).and_then(|snapshot| {
                    if snapshot.revision != *expected_revision || snapshot.disk_sha256 != *expected_disk_sha256 {
                        return Err("Native preview draft baseline is stale.".into());
                    }
                    self.preview.start_with_projection(editor_session, generation, id, candidate.clone(), menu_id.clone(), *sample_external_context, projection.clone())
                });
                result.map(|result| AuthoringReply::NativePreviewStarted { id, generation, editor_session,
                    lease: result.lease, sampled_context: result.sampled_context, diagnostics: result.diagnostics })
                    .unwrap_or_else(|error| failed(request, error))
            }
            AuthoringRequest::UpdateNativePreview { candidate, menu_id, previous, expected_revision, expected_disk_sha256, sample_external_context, projection, .. } => {
                let result = self.store.authoring_snapshot().map_err(|error| error.to_string()).and_then(|snapshot| {
                    if snapshot.revision != *expected_revision || snapshot.disk_sha256 != *expected_disk_sha256 {
                        return Err("Native preview draft baseline is stale.".into());
                    }
                    self.preview.update_with_projection(previous, candidate.clone(), menu_id.clone(), generation, id, *sample_external_context, projection.clone())
                });
                result.map(|result| AuthoringReply::NativePreviewUpdated { id, generation, editor_session,
                    lease: result.lease, sampled_context: result.sampled_context, diagnostics: result.diagnostics })
                    .unwrap_or_else(|error| { self.preview.retire_failed_update(previous, generation, id); failed(request, error) })
            }
            AuthoringRequest::StopNativePreview { .. } => {
                self.preview.stop(editor_session, generation, id);
                AuthoringReply::NativePreviewStopped { id, generation, editor_session }
            }
            AuthoringRequest::LivePreview { .. } | AuthoringRequest::CancelPreview { .. } =>
                failed(request, "Live runtime preview is unavailable in GPUI. Use the embedded or native preview.".into()),
            AuthoringRequest::FontCatalog { .. } => AuthoringReply::FontCatalog {
                id, generation, editor_session, families: controller.font_families().into(),
            },
            AuthoringRequest::Commit { .. } => return None,
            _ => failed(request, "This Radial authoring operation is unavailable in GPUI.".into()),
        })
    }

    fn candidate(&self, job: &Job, current: &Arc<RadialDocument>) -> Result<Arc<RadialDocument>, String> {
        let mut document = match job {
            Job::Author(AuthoringRequest::Commit { candidate, expected_revision, expected_disk_sha256, .. }) => {
                let snapshot = self.store.authoring_snapshot().map_err(|error| error.to_string())?;
                if snapshot.revision != *expected_revision || snapshot.disk_sha256 != *expected_disk_sha256 {
                    return Err("The Radial document changed before publication.".into());
                }
                candidate.clone()
            }
            Job::External => {
                let probe = RadialStore::new(&self.root).map_err(|error| error.to_string())?;
                let loaded = probe.reload().map_err(|error| error.to_string())?;
                let mut comparable = (*loaded).clone();
                comparable.schema_version = current.schema_version;
                comparable.revision = current.revision;
                if comparable == **current { return Ok(current.clone()); }
                (*loaded).clone()
            }
            Job::Settings => return Ok(current.clone()),
            _ => return Err("Unexpected Radial publication request.".into()),
        };
        document.schema_version = multi_launcher::radial::model::CURRENT_SCHEMA_VERSION;
        document.revision = ConfigRevision(current.revision.0.checked_add(1).ok_or("Radial revision exhausted.")?);
        multi_launcher::radial::validation::validate(&document).map_err(|error| error.to_string())?;
        Ok(Arc::new(document))
    }

    fn commit(&self, job: &Job, document: &Arc<RadialDocument>) -> Result<(), String> {
        match job {
            Job::Author(request @ AuthoringRequest::Commit { disposition, expected_revision, expected_disk_sha256, assets, .. }) => {
                let result = self.store.commit_authoring(*expected_revision, expected_disk_sha256, (**document).clone(), assets.clone())
                    .map_err(|error| error.to_string())?;
                let _ = self.endpoint.reply_tx.send(AuthoringReply::Published {
                    id: request.id(), generation: request.generation(), editor_session: request.editor_session(),
                    disposition: *disposition, snapshot: result.snapshot, rollback_assets: result.rollback_assets,
                });
                Ok(())
            }
            Job::External => match self.store.reload_external_with(|candidate| {
                if candidate == document.as_ref() { Ok(()) } else { Err("External Radial document changed again.".into()) }
            }).map_err(|error| error.to_string())? {
                ExternalReloadOutcome::Published(_) => Ok(()),
                ExternalReloadOutcome::Unchanged => Err("External Radial document changed during handoff.".into()),
            },
            Job::Settings => Ok(()),
            _ => Err("Unexpected Radial publication request.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use authoring::{AssetMutations, AuthoringRequestId, AuthoringSessionId, DraftGeneration};

    fn fixture() -> (tempfile::TempDir, Publication) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let root = AppDataRoot::from_settings_path(&path).unwrap();
        let store = RadialStore::new(&root).unwrap();
        let bytes = serde_json::to_vec_pretty(&RadialDocument::starter()).unwrap();
        std::fs::write(store.path(), bytes).unwrap();
        store.reload().unwrap();
        let (_, endpoint) = authoring::authoring_control_service_with_wake(None);
        let (wake, _) = std::sync::mpsc::channel();
        let preview = authoring::native_preview::NativePreviewCoordinator::new(wake, root.path().to_path_buf());
        let publication = Publication {
            root, settings_path: path, active_settings: Settings::default(), store, watcher: None,
            endpoint, preview, queue: VecDeque::new(), pending: None, fence: None,
        };
        (dir, publication)
    }

    #[test]
    fn stale_authoring_baseline_cannot_publish() {
        let (_dir, publication) = fixture();
        let snapshot = publication.store.authoring_snapshot().unwrap();
        let request = AuthoringRequest::Commit {
            id: AuthoringRequestId(1), generation: DraftGeneration(1), editor_session: AuthoringSessionId(1),
            disposition: authoring::CommitDisposition::Apply,
            expected_revision: ConfigRevision(snapshot.revision.0 + 1),
            expected_disk_sha256: snapshot.disk_sha256.clone(),
            candidate: (*snapshot.document).clone(), assets: AssetMutations::default(),
        };
        assert!(publication.candidate(&Job::Author(request), &snapshot.document).is_err());
        assert_eq!(publication.store.snapshot().unwrap().revision, snapshot.revision);
    }

    #[test]
    fn commit_publishes_once_and_rejects_replay() {
        let (_dir, publication) = fixture();
        let snapshot = publication.store.authoring_snapshot().unwrap();
        let mut edited = (*snapshot.document).clone();
        edited.menus[0].name = "Edited menu".into();
        let request = AuthoringRequest::Commit {
            id: AuthoringRequestId(1), generation: DraftGeneration(1), editor_session: AuthoringSessionId(1),
            disposition: authoring::CommitDisposition::Apply, expected_revision: snapshot.revision,
            expected_disk_sha256: snapshot.disk_sha256, candidate: edited, assets: AssetMutations::default(),
        };
        let job = Job::Author(request);
        let candidate = publication.candidate(&job, &snapshot.document).unwrap();
        publication.commit(&job, &candidate).unwrap();
        assert_eq!(publication.store.snapshot().unwrap().revision, candidate.revision);
        assert!(publication.commit(&job, &candidate).is_err());
        assert_eq!(publication.store.snapshot().unwrap().menus[0].name, "Edited menu");
    }

    #[test]
    fn settings_reconciliation_keeps_the_accepted_document_identity() {
        let (_dir, publication) = fixture();
        let current = publication.store.snapshot().unwrap();
        let candidate = publication.candidate(&Job::Settings, &current).unwrap();
        assert!(Arc::ptr_eq(&current, &candidate));
    }

    #[test]
    fn external_change_after_preparation_keeps_accepted_document() {
        let (_dir, publication) = fixture();
        let current = publication.store.snapshot().unwrap();
        let mut external = (*current).clone();
        external.menus[0].name = "First external edit".into();
        std::fs::write(publication.store.path(), serde_json::to_vec_pretty(&external).unwrap()).unwrap();
        let candidate = publication.candidate(&Job::External, &current).unwrap();
        assert_eq!(candidate.revision.0, current.revision.0 + 1);
        external.menus[0].name = "Second external edit".into();
        std::fs::write(publication.store.path(), serde_json::to_vec_pretty(&external).unwrap()).unwrap();
        assert!(publication.commit(&Job::External, &candidate).is_err());
        assert_eq!(*publication.store.snapshot().unwrap(), *current);
    }
}

impl Runtime {
    pub(in crate::gpui_frontend) fn request_radial_settings_reload(&mut self) {
        if let Some(publication) = self.publication.as_mut() {
            if !publication.queue.iter().any(|job| matches!(job, Job::Settings)) {
                publication.queue.push_back(Job::Settings);
            }
            let _ = self.wake.send(());
        }
    }

    pub(super) fn drain_publication(&mut self, owner: &invocation::Owner, turn: &invocation::Turn) -> Option<String> {
        let mut publication = self.publication.take()?;
        let error = publication.advance(self, owner, turn);
        self.publication = Some(publication);
        error
    }

    fn install_publication(&mut self, document: Arc<RadialDocument>, settings: &Settings, root: &AppDataRoot) {
        self.invalidate_saved_invocation();
        self.invalidate_query_configuration();
        self.controller.disable();
        self.controller.replace_document(document.clone());
        let _ = self.controller.set_tooltip_preferences(TooltipPreferences::from(&settings.radial));
        self.controller.configure_resources(root.path().to_path_buf());
        if self.enabled != settings.radial.enabled {
            if settings.radial.enabled {
                if let Some(dashboard) = self.dashboard_source.clone() {
                    self.sources = sources::Sources::start(true, dashboard, self.macro_source.clone(),
                        root.path(), self.wake.clone());
                }
            } else if let Err(error) = self.sources.shutdown() {
                tracing::warn!(%error, "Radial source shutdown failed");
            }
        }
        self.document = document.clone();
        self.default_menu = settings.radial.effective_default_menu_id(&document);
        self.enabled = settings.radial.enabled;
        self.available = self.enabled;
        self.work.clear();
        self.pending.clear();
        self.external.clear();
        self.lease = Lease::default();
        self.query_receipt = None;
        multi_launcher::gui::install_radial_published_document(document);
    }
}

impl Publication {
    fn advance(&mut self, runtime: &mut Runtime, owner: &invocation::Owner, turn: &invocation::Turn) -> Option<String> {
        self.collect();
        if let Some(pending) = self.pending.take() {
            match pending {
                Pending::Applying { receipt, previous, next, job, settings, document } => {
                    match receipt.try_complete() {
                        None => {
                            self.pending = Some(Pending::Applying { receipt, previous, next, job, settings, document });
                            return None;
                        }
                        Some(Err(error)) => {
                            runtime.available = false;
                            runtime.controller.disable();
                            let retirement = owner.retire_radial_observer(turn, runtime.wake.clone()).err();
                            let message = format!("Radial input handoff could not be verified: {error}. Restart to recover. {retirement:?}");
                            return self.reply(&job, message).or(Some("Radial input is unavailable. Restart to recover.".into()));
                        }
                        Some(Ok(())) => {}
                    }
                    owner.confirm_related(next);
                    let shared = settings.radial.enabled && settings.radial.shared_tap_hold;
                    let result = owner.switch_radial_listener(&settings, shared, runtime.wake.clone())
                        .and_then(|()| self.commit(&job, &document));
                    if let Err(error) = result {
                        match owner.begin_related_restore(&previous) {
                            Ok((receipt, restored)) => {
                                let mut restored_settings = *settings;
                                restored_settings.radial = self.active_settings.radial.clone();
                                self.pending = Some(Pending::Restoring {
                                    receipt, restored, job, error, settings: Box::new(restored_settings),
                                });
                                return None;
                            }
                            Err(restore) => {
                                runtime.available = false;
                                runtime.controller.disable();
                                let _ = owner.retire_radial_observer(turn, runtime.wake.clone());
                                return self.reply(&job, format!("{error}; input restoration failed: {restore}. Restart to recover."))
                                    .or(Some("Radial input is unavailable. Restart to recover.".into()));
                            }
                        }
                    }
                    runtime.install_publication(document, &settings, &self.root);
                    self.active_settings = *settings;
                    if !self.queue.is_empty() { let _ = runtime.wake.send(()); }
                    return None;
                }
                Pending::Restoring { receipt, restored, job, error, settings } => match receipt.try_complete() {
                    None => {
                        self.pending = Some(Pending::Restoring { receipt, restored, job, error, settings });
                        return None;
                    }
                    Some(Ok(())) => {
                        owner.confirm_related(restored);
                        let shared = settings.radial.enabled && settings.radial.shared_tap_hold;
                        if let Err(restore) = owner.switch_radial_listener(&settings, shared, runtime.wake.clone()) {
                            runtime.available = false;
                            runtime.controller.disable();
                            let _ = owner.retire_radial_observer(turn, runtime.wake.clone());
                            return self.reply(&job, format!("{error}; listener restoration failed: {restore}. Restart to recover."))
                                .or(Some("Radial input is unavailable. Restart to recover.".into()));
                        }
                        self.active_settings = *settings;
                        let result = self.reply(&job, error);
                        let _ = runtime.wake.send(());
                        return result;
                    }
                    Some(Err(restore)) => {
                        runtime.available = false;
                        runtime.controller.disable();
                        let _ = owner.retire_radial_observer(turn, runtime.wake.clone());
                        return self.reply(&job, format!("{error}; input restoration could not be verified: {restore}. Restart to recover."))
                            .or(Some("Radial input is unavailable. Restart to recover.".into()));
                    }
                },
            }
        }
        if owner.directory_pending().is_some() { return None; }
        if self.queue.is_empty() { return None; }
        let Some(fence) = turn.reserve_radial_fence(runtime.wake.clone()) else { return None; };
        self.fence = Some(fence);
        let job = self.queue.pop_front()?;
        if let Job::Author(request) = &job {
            if let Some(reply) = self.immediate(request, &runtime.controller) {
                let _ = self.endpoint.reply_tx.send(reply);
                if !self.queue.is_empty() { let _ = runtime.wake.send(()); }
                return None;
            }
        }
        let result = (|| {
            let document = self.candidate(&job, &runtime.document)?;
            if matches!(job, Job::External) && Arc::ptr_eq(&document, &runtime.document) { return Ok(None); }
            let settings = Settings::read_current(&self.settings_path).map_err(|error| error.to_string())?;
            multi_launcher::radial::settings::validate_publication_default(&settings.radial, &document)
                .map_err(|issue| issue.message)?;
            let sequences = super::super::invocation_reconfigure::document_route_reservations(&self.root, &settings, &document)?;
            let reserved = crate::reserved_launcher_hotkeys_with_sequences(&settings, &sequences);
            if let Some(issue) = multi_launcher::radial::settings::validate(&settings.radial, &document, &reserved).first() {
                return Err(issue.message.clone());
            }
            let (receipt, previous, next) = owner.begin_radial_handoff(&settings, document.clone(), &sequences, settings.radial.enabled)?;
            Ok(Some((receipt, previous, next, settings, document)))
        })();
        match result {
            Ok(Some((receipt, previous, next, settings, document))) => {
                runtime.invalidate_saved_invocation();
                runtime.invalidate_query_configuration();
                self.pending = Some(Pending::Applying { receipt, previous, next, job, settings: Box::new(settings), document });
                None
            }
            Ok(None) => { let _ = runtime.wake.send(()); None }
            Err(error) => {
                let _ = runtime.wake.send(());
                self.reply(&job, error)
            }
        }
    }
}
