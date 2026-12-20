//! Checked package review, export and explicit sound audition.
use super::*;
use multi_launcher::radial::authoring::packages::{PendingImport, ReviewedImport};
use multi_launcher::radial::model::{AssetId, MediaKind, MenuId, SessionId, SkinId};
use multi_launcher::radial::compatibility::CompatibilitySource;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Receipt {
    session: authoring::AuthoringSessionId,
    selection: Option<StableSelection>,
    generation: authoring::DraftGeneration,
    revision: multi_launcher::radial::model::ConfigRevision,
    disk: authoring::DiskSha256,
}

impl Receipt {
    fn capture(session: &RadialAuthoringSession) -> Self {
        Self {
            session: session.editor_session(),
            selection: session.selection.clone(),
            generation: session.generation,
            revision: session.baseline.revision,
            disk: session.baseline.disk_sha256.clone(),
        }
    }

    fn current(&self, view: &Designer) -> bool {
        !view.retired && !view.admission.is_fenced() && self.matches(&view.session)
    }

    fn matches(&self, session: &RadialAuthoringSession) -> bool {
        self.session == session.editor_session()
            && self.selection == session.selection
            && self.generation == session.generation
            && self.revision == session.baseline.revision
            && self.disk == session.baseline.disk_sha256
    }
}

#[derive(Clone)]
enum Dialog {
    Import,
    Legacy(CompatibilitySource),
    ExportMenus(Vec<MenuId>),
    ExportSkin(SkinId),
    Backup,
}

// Package planning only reads these immutable inputs. The temporary session
// has no service connection and never publishes or writes to the store.
struct ReviewBasis {
    baseline: AuthoringSnapshot,
    draft: Arc<RadialDocument>,
    generation: authoring::DraftGeneration,
}

impl ReviewBasis {
    fn capture(session: &RadialAuthoringSession) -> Self {
        Self {
            baseline: session.baseline.clone(),
            draft: session.draft.clone(),
            generation: session.generation,
        }
    }

    fn review_session(self) -> RadialAuthoringSession {
        let mut session = RadialAuthoringSession::new(self.baseline);
        session.draft = self.draft;
        session.generation = self.generation;
        session
    }
}

struct ExportDelivery {
    request: authoring::PendingAuthoringRequest,
    receipt: Receipt,
    path: PathBuf,
}

#[derive(Default)]
pub(super) struct PackageControls {
    visible: bool,
    review: Option<(Arc<PendingImport>, Receipt)>,
    backup: Option<PathBuf>,
    confirmed: bool,
    export: Option<ExportDelivery>,
    audition: Option<(SessionId, u64)>,
    review_cancel: Option<Arc<AtomicBool>>,
}

impl Designer {
    pub(super) fn package_blocks_bulk(&self) -> bool {
        self.packages.review.is_some() || self.packages.review_cancel.is_some() || self.packages.export.is_some()
    }

    pub(super) fn package_review_pending(&self) -> bool {
        self.packages.review_cancel.is_some()
    }

    pub(super) fn cancel_package_review(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.packages.review_cancel {
            cancel.store(true, Ordering::Release);
            self.status = Some("Import preview canceled.".into());
            cx.notify();
        }
    }

    pub(super) fn package_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("radial-packages").flex().flex_col().gap_1()
            .child(Button::new("package-toggle").label(if self.packages.visible { "Hide packages and sounds" } else { "Packages and sounds" })
                .on_click(cx.listener(|view, _, _, cx| { view.packages.visible = !view.packages.visible; cx.notify(); })));
        if !self.packages.visible { return panel; }
        panel = panel.max_h(px(260.)).overflow_y_scroll()
            .child(Button::new("package-import").label("Preview .mlradial import")
                .on_click(cx.listener(|view, _, window, cx| view.package_dialog(Dialog::Import, window, cx))));
        for (label, source) in [("Radify", CompatibilitySource::Radify), ("RM4", CompatibilitySource::RadialMenuV4)] {
            panel = panel.child(Button::new(format!("package-legacy-{label}")).label(format!("Preview {label} files"))
                .on_click(cx.listener(move |view, _, window, cx| view.package_dialog(Dialog::Legacy(source), window, cx))));
        }
        let clean = !self.session.is_dirty() && self.session.conflict.is_none();
        if !clean {
            panel = panel.child(Label::new("Apply or save changes before exporting persisted packages."));
        }
        let roots = self.session.draft.menus.iter().map(|menu| menu.id.clone()).collect::<Vec<_>>();
        panel = panel.child(Button::new("package-export-all").label("Export all menus").disabled(!clean)
            .on_click(cx.listener(move |view, _, window, cx| view.package_dialog(Dialog::ExportMenus(roots.clone()), window, cx))));
        let selected_menu = match self.session.selection.as_ref() {
            Some(StableSelection::Menu(id)) => Some(id.clone()),
            Some(StableSelection::Ring { menu_id, .. } | StableSelection::Cell { menu_id, .. }) => Some(menu_id.clone()),
            _ => None,
        };
        if let Some(id) = selected_menu {
            panel = panel.child(Button::new("package-export-menu").label("Export selected menu").disabled(!clean)
                .on_click(cx.listener(move |view, _, window, cx| view.package_dialog(Dialog::ExportMenus(vec![id.clone()]), window, cx))));
        }
        if let Some(StableSelection::Skin(id)) = self.session.selection.clone() {
            panel = panel.child(Button::new("package-export-skin").label("Export selected skin").disabled(!clean)
                .on_click(cx.listener(move |view, _, window, cx| view.package_dialog(Dialog::ExportSkin(id.clone()), window, cx))));
        }
        if let Some((review, receipt)) = self.packages.review.clone() {
            let current = receipt.current(self) && self.session.conflict.is_none();
            panel = panel.child(Label::new("Import preview · no changes have been made"))
                .child(Label::new(review.destination()));
            for mapping in review.mappings() { panel = panel.child(Label::new(mapping)); }
            for warning in review.warnings() { panel = panel.child(Label::new(format!("Warning: {warning}"))); }
            if !current { panel = panel.child(Label::new("The draft or selection changed. Preview the package again.")); }
            panel = panel.child(Button::new("package-create").label("Create new with reviewed IDs").disabled(!current)
                .on_click(cx.listener(|view, _, _, cx| {
                    if !view.apply_name(cx) { return; }
                    let Some((review, receipt)) = view.packages.review.take() else { return; };
                    view.packages.backup = None;
                    view.packages.confirmed = false;
                    view.retire_test_authority();
                    view.status = if receipt.current(view) {
                        (*review).clone().accept_create_new(&mut view.session).err().map(|error| format!("Import rejected: {error:?}"))
                    } else { Some("Import preview is stale.".into()) };
                    cx.notify();
                })))
                .child(Button::new("package-cancel").label("Cancel preview").on_click(cx.listener(|view, _, _, cx| {
                    view.packages.review = None;
                    view.packages.backup = None;
                    view.packages.confirmed = false;
                    cx.notify();
                })));
            if matches!(&review.review, ReviewedImport::Package(_) | ReviewedImport::Legacy(_)) {
                panel = panel.child(Label::new("Replacing discards the current draft and replaces the entire radial document. A verified backup is required."))
                    .child(Button::new("package-backup").label("Choose backup destination")
                        .disabled(!current).on_click(cx.listener(|view, _, window, cx| view.package_dialog(Dialog::Backup, window, cx))));
                if let Some(path) = self.packages.backup.as_ref() { panel = panel.child(Label::new(path.display().to_string())); }
                let confirmed = self.packages.confirmed;
                panel = panel.child(Button::new("package-confirm").label(if confirmed { "Replacement confirmed" } else { "Confirm entire document replacement" })
                    .disabled(!current).on_click(cx.listener(|view, _, _, cx| {
                        view.packages.confirmed = !view.packages.confirmed;
                        cx.notify();
                    })))
                    .child(Button::new("package-replace").label("Replace using verified backup")
                        .disabled(!current || !confirmed || self.packages.backup.is_none())
                        .on_click(cx.listener(|view, _, _, cx| view.replace_reviewed_package(cx))));
            }
        }
        let receipt = Receipt::capture(&self.session);
        for record in self.session.draft.assets.iter().filter(|record| record.kind == MediaKind::Sound) {
            let id = record.id.clone();
            let receipt = receipt.clone();
            panel = panel.child(Button::new(format!("package-audition-{}", id.as_str()))
                .label(format!("Audition {}", id.as_str()))
                .on_click(cx.listener(move |view, _, _, cx| view.audition_package_sound(id.clone(), receipt.clone(), cx))));
        }
        panel.child(Button::new("package-stop-audio").label("Stop audition")
            .on_click(cx.listener(|view, _, _, cx| { view.stop_package_audition(); cx.notify(); })))
    }

    fn package_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        if self.style_picker.is_some() || self.session.pending_request.is_some() || !self.apply_name(cx) { return; }
        if matches!(dialog, Dialog::ExportMenus(_) | Dialog::ExportSkin(_)) && self.session.is_dirty() {
            self.status = Some("Apply or save before exporting.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let receipt = Receipt::capture(&self.session);
        let basis = ReviewBasis::capture(&self.session);
        let cancel = if matches!(dialog, Dialog::Import | Dialog::Legacy(_)) {
            let cancel = Arc::new(AtomicBool::new(false));
            self.packages.review_cancel = Some(cancel.clone());
            Some(cancel)
        } else { None };
        let worker_cancel = cancel.clone();
        let token = Arc::new(());
        self.retire_test_authority();
        self.style_picker = Some(token.clone());
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let kind = dialog.clone();
        let task = cx.background_executor().spawn(async move {
            match kind {
                Dialog::Import => {
                    let Some(path) = picker.add_filter("Radial package", &["mlradial"]).pick_file() else { return Ok(None); };
                    if worker_cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Acquire)) { return Ok(None); }
                    let limit = multi_launcher::radial::package::MAX_PACKAGE_COMPRESSED_BYTES;
                    let bytes = read_regular_file(&path, limit)?;
                    let review = PendingImport::package(&bytes, &basis.review_session()).map_err(|e| e.to_string())?;
                    Ok(Some(DialogResult::Review(Arc::new(review))))
                }
                Dialog::Legacy(source) => {
                    let Some(paths) = picker.pick_files() else { return Ok(None); };
                    if worker_cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Acquire)) { return Ok(None); }
                    let review = preview_legacy_files(&paths, source, &basis.review_session())?;
                    Ok(Some(DialogResult::Review(Arc::new(review))))
                }
                Dialog::ExportMenus(_) | Dialog::ExportSkin(_) => Ok(picker.add_filter("Radial package", &["mlradial"])
                    .set_file_name("radial.mlradial").save_file().map(DialogResult::Path)),
                Dialog::Backup => Ok(picker.add_filter("JSON backup", &["json"])
                    .set_file_name("radial-before-import.json").save_file().map(DialogResult::Path)),
            }
        });
        let owner = cx.entity().clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            owner.update(cx, |view, cx| {
                if !view.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) { return; }
                view.style_picker = None;
                view.packages.review_cancel = None;
                if cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Acquire)) { cx.notify(); return; }
                if !receipt.current(view) { view.status = Some("Package operation became stale.".into()); cx.notify(); return; }
                match result {
                    Ok(None) => {}
                    Err(error) => view.status = Some(error),
                    Ok(Some(DialogResult::Review(review))) => {
                        if view.session.pending_request.is_none() && view.session.conflict.is_none() {
                            view.packages.review = Some((review, receipt));
                            view.packages.backup = None;
                            view.packages.confirmed = false;
                            view.status = None;
                        } else {
                            view.status = Some("Import preview became stale.".into());
                        }
                    }
                    Ok(Some(DialogResult::Path(path))) => match dialog {
                        Dialog::Backup => { view.packages.backup = Some(path); view.packages.confirmed = false; }
                        Dialog::ExportMenus(roots) => {
                            if view.session.is_dirty() { view.status = Some("Apply or save before exporting.".into()); }
                            else {
                                let request = view.session.request_export_package(roots);
                                view.begin_package_export(request, receipt, path);
                            }
                        }
                        Dialog::ExportSkin(id) => {
                            if view.session.is_dirty() { view.status = Some("Apply or save before exporting.".into()); }
                            else {
                                let request = view.session.request_export_skin(id);
                                view.begin_package_export(request, receipt, path);
                            }
                        }
                        Dialog::Import | Dialog::Legacy(_) => {}
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn begin_package_export(&mut self, request: Result<authoring::AuthoringRequest, authoring::AuthoringError>, receipt: Receipt, path: PathBuf) {
        self.send(request);
        if let Some(request) = self.session.pending_request {
            if matches!(request.kind, authoring::PendingRequestKind::ExportPackage | authoring::PendingRequestKind::ExportSkin) {
                self.packages.export = Some(ExportDelivery { request, receipt, path });
            }
        }
    }

    fn replace_reviewed_package(&mut self, cx: &mut Context<Self>) {
        if !self.apply_name(cx) || !self.packages.confirmed { return; }
        let Some((review, receipt)) = self.packages.review.as_ref() else { return; };
        if !receipt.current(self) { self.status = Some("Import preview is stale.".into()); cx.notify(); return; }
        let (Some(plan), Some(path)) = (review.plan(), self.packages.backup.clone()) else { return; };
        let request = self.session.request_replace_package(plan, review.revision, &review.disk_sha256, review.generation, path, true);
        self.send(request);
        if self.session.pending_request.is_some_and(|pending| pending.kind == authoring::PendingRequestKind::ReplacePackage) {
            self.packages.review = None;
            self.packages.backup = None;
            self.packages.confirmed = false;
        }
        cx.notify();
    }

    pub(super) fn package_reply_receipt(&self, reply: &authoring::AuthoringReply) -> bool {
        self.packages.export.as_ref().is_some_and(|delivery| {
            delivery.request.id == reply.id() && delivery.request.generation == reply.generation()
                && delivery.request.editor_session == reply.editor_session()
                && matches!(reply, authoring::AuthoringReply::PackageExported { .. } | authoring::AuthoringReply::Failed { .. })
        })
    }

    pub(super) fn finish_package_reply(&mut self, receipt: bool, cx: &mut Context<Self>) {
        if !receipt { return; }
        let Some(delivery) = self.packages.export.take() else { return; };
        let Some(bytes) = self.session.exported_package.take() else { return; };
        if !delivery.receipt.current(self) { self.status = Some("Export destination became stale.".into()); return; }
        let Some(permit) = self.admission.admit() else { return; };
        let token = Arc::new(());
        self.retire_test_authority();
        self.style_picker = Some(token.clone());
        let path = delivery.path;
        let task = cx.background_executor().spawn(async move {
            multi_launcher::common::atomic_file::save_atomic(&path, &bytes)
                .map(|_| format!("Exported package to {}", path.display())).map_err(|e| e.to_string())
        });
        let owner = cx.entity().clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            owner.update(cx, |view, cx| {
                if view.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) {
                    view.style_picker = None;
                    view.status = Some(result.unwrap_or_else(|error| error));
                    cx.notify();
                }
            });
        }).detach();
    }

    fn audition_package_sound(&mut self, id: AssetId, receipt: Receipt, cx: &mut Context<Self>) {
        if !receipt.current(self) || !self.apply_name(cx) || !receipt.current(self) { return; }
        let Some(_permit) = self.admission.admit() else { return; };
        if !self.session.draft.assets.iter().any(|record| record.id == id && record.kind == MediaKind::Sound) { return; }
        self.stop_package_audition();
        if let Some(addition) = self.session.pending_assets.additions.iter().find(|addition| addition.record.id == id) {
            // Staged bytes do not exist in the persisted store. Validate the overlay
            // before explicit playback, and retire this scoped sound with the editor.
            if let Err(error) = multi_launcher::radial::assets::validate_packaged_media(&addition.bytes, MediaKind::Sound) {
                self.status = Some(error.to_string());
            } else {
                let session = SessionId::new(format!("radial-staged-audition-{}", self.session.editor_session().0));
                let generation = self.session.generation.0;
                if multi_launcher::radial::audio::audition_wav(session.clone(), generation, addition.bytes.clone()) {
                    self.packages.audition = Some((session, generation));
                    self.status = Some("Playing staged sound.".into());
                } else { self.status = Some("Sound audition failed.".into()); }
            }
        } else {
            let request = self.session.request_audition_managed_asset(id);
            self.send(request);
            if let Some(pending) = self.session.pending_request
                && pending.kind == authoring::PendingRequestKind::AuditionManagedAsset
            {
                self.packages.audition = Some((
                    SessionId::new(format!("radial-editor-audition-{}", pending.id.0)),
                    pending.generation.0,
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn stop_package_audition(&mut self) {
        if let Some((session, generation)) = self.packages.audition.take() {
            let _ = multi_launcher::sound::stop(multi_launcher::sound::PlaybackScope::Radial {
                session: session.as_str().to_owned(), generation,
            });
        }
        // The service also retires persisted auditions on resource release.
    }
}

enum DialogResult {
    Review(Arc<PendingImport>),
    Path(PathBuf),
}

fn read_regular_file(path: &std::path::Path, limit: u64) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if reparse || metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > limit {
        return Err("Choose a regular file within the import size limit.".into());
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(|error| error.to_string())?.take(limit + 1)
        .read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit { return Err("File exceeds the import size limit.".into()); }
    Ok(bytes)
}

fn preview_legacy_files(
    paths: &[PathBuf],
    source: CompatibilitySource,
    session: &RadialAuthoringSession,
) -> Result<PendingImport, String> {
    let mut owned = Vec::new();
    let mut total = 0usize;
    let parent = paths.first().and_then(|path| path.parent());
    let limit = multi_launcher::radial::model::limits::MAX_IMPORT_BYTES;
    for path in paths {
        let bytes = read_regular_file(path, limit)?;
        total = total.checked_add(bytes.len()).ok_or("Legacy input byte count overflow.")?;
        if total as u64 > limit { return Err("Legacy inputs exceed the import size limit.".into()); }
        let relative = parent.and_then(|parent| path.strip_prefix(parent).ok()).unwrap_or(path.as_path());
        let name = relative.to_str().ok_or("Legacy input has a non-Unicode file name.")?.replace('\\', "/");
        owned.push((name, bytes));
    }
    use multi_launcher::radial::import::{ImportEvidence, ImportInput};
    let inputs = owned.iter().map(|(name, bytes)| ImportInput {
        relative_path: name,
        bytes,
        evidence: ImportEvidence::UserSelected,
    }).collect::<Vec<_>>();
    let menus = session.draft.menus.iter().map(|menu| menu.id.as_str().to_owned()).collect();
    let skins = session.draft.skins.iter().map(|skin| skin.id.as_str().to_owned()).collect();
    let preview = match source {
        CompatibilitySource::Radify => multi_launcher::radial::import::preview_radify(&inputs, "Imported Radify", &menus, &skins),
        CompatibilitySource::RadialMenuV4 => multi_launcher::radial::import::preview_rm4(&inputs, "Imported RM4", &menus, &skins),
    };
    Ok(PendingImport::legacy(preview, session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn receipts_reject_other_sessions_selection_and_generation() {
        let document = RadialDocument::starter();
        let snapshot = AuthoringSnapshot::new(Arc::new(document), "test");
        let mut session = RadialAuthoringSession::new(snapshot.clone());
        let receipt = Receipt::capture(&session);
        assert!(receipt.matches(&session));
        assert!(!receipt.matches(&RadialAuthoringSession::new(snapshot)));
        session.select(Some(StableSelection::Menu(session.draft.default_menu_id.clone())));
        assert!(!receipt.matches(&session));
        let receipt = Receipt::capture(&session);
        session.generation.0 = session.generation.0.wrapping_add(1);
        assert!(!receipt.matches(&session));
    }

    #[::core::prelude::v1::test]
    fn background_review_uses_captured_draft_and_rejects_changed_basis() {
        let snapshot = AuthoringSnapshot::new(Arc::new(RadialDocument::starter()), "test");
        let mut session = RadialAuthoringSession::new(snapshot);
        let receipt = Receipt::capture(&session);
        let basis = ReviewBasis::capture(&session);
        Arc::make_mut(&mut session.draft).menus[0].name = "Changed".into();
        session.generation.0 += 1;
        let review = basis.review_session();
        assert_ne!(review.draft.menus[0].name, session.draft.menus[0].name);
        assert!(!receipt.matches(&session));
    }
}
