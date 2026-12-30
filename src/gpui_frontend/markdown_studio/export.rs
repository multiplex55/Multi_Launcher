//! Export the accepted Studio draft without changing the active document or history.
use super::*;
use multi_launcher::markdown_studio::StudioLocalAssets;
use multi_launcher::notes_markdown::{
    MarkdownExportArtifact, MarkdownExportFormat, MarkdownPreview, export_html, export_markdown,
    publication::{ensure_extension, publish_export_if},
};
use std::{path::Path, sync::atomic::AtomicBool};

#[derive(Clone, Copy)]
enum ExportAction {
    File(MarkdownExportFormat),
    Print,
}

struct Request {
    source: String,
    path: Option<PathBuf>,
    document_revision: Arc<AtomicU64>,
    expected_revision: u64,
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    cancelled: Arc<AtomicBool>,
    admission: Arc<RestartAdmission>,
}

impl Request {
    fn current(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && self.document_revision.load(Ordering::Acquire) == self.expected_revision
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && native_window_is_valid(self.native)
    }
}

impl Studio {
    pub(super) fn cancel_export(&self) {
        if let Some(cancelled) = &self.export {
            cancelled.store(true, Ordering::Release);
        }
    }

    pub(super) fn render_export_menu(&self, locked: bool, cx: &Context<Self>) -> AnyElement {
        let studio = cx.weak_entity();
        let mount = self.mount.clone();
        let epoch = self.document_epoch;
        let button = Button::new("studio-export")
            .label(if self.export.is_some() {
                "Exporting…"
            } else {
                "Export"
            })
            .disabled(locked || self.export.is_some());
        self.jump.button_with(button, "studio-export", "Export", !locked && self.export.is_none(), cx, |button|
            button.dropdown_menu(move |mut menu, _, _| {
                for (label, action) in [
                    (
                        "Markdown (.md)",
                        ExportAction::File(MarkdownExportFormat::Markdown),
                    ),
                    (
                        "Static HTML (.html)",
                        ExportAction::File(MarkdownExportFormat::Html),
                    ),
                    ("Export / Print…", ExportAction::Print),
                ] {
                    let studio = studio.clone();
                    let mount = mount.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                        let studio = studio.clone();
                        let mount = mount.clone();
                        window.defer(app, move |window, app| {
                            let _ = studio.update(app, |studio, cx| {
                                if !mount.matches(&studio.mount) || epoch != studio.document_epoch {
                                    return;
                                }
                                match action {
                                    ExportAction::File(format) => {
                                        studio.export_file(format, window, cx)
                                    }
                                    ExportAction::Print => studio.open_print(window, cx),
                                }
                            });
                        });
                    }));
                }
                menu
            }))
    }

    fn export_file(
        &mut self,
        format: MarkdownExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export.is_some()
            || self.busy()
            || self.pending()
            || !self.input_owner_current(window, cx)
            || !self.sync_source(cx)
        {
            return;
        }
        let Some(document) = &self.document else {
            return;
        };
        let (Some(source), Some(native)) = (document.source(), self.native) else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let request = Request {
            source: source.to_owned(),
            path: document.path().map(Path::to_owned),
            document_revision: self.print_revision.clone(),
            expected_revision: self.print_revision.load(Ordering::Acquire),
            mount: self.mount.clone(),
            native,
            cancelled: cancelled.clone(),
            admission: self.admission.clone(),
        };
        let extension = match format {
            MarkdownExportFormat::Markdown => "md",
            MarkdownExportFormat::Html => "html",
        };
        let stem = request
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .unwrap_or_else(|| std::ffi::OsStr::new("untitled"))
            .to_string_lossy();
        let mut picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("Markdown export", &[extension])
            .set_file_name(format!("{stem}.{extension}"));
        let fallback = self.picker_default_directory(cx);
        let expected_revision = request.expected_revision;
        self.export = Some(cancelled.clone());
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            if let Some(directory) = picker_directory(request.path.as_deref(), fallback) {
                picker = picker.set_directory(directory);
            }
            if !request.current() || current_foreground_identity() != Some(request.native.identity)
            {
                return Ok(None);
            }
            let Some(path) = picker.save_file() else {
                return Ok(None);
            };
            if !request.current() {
                return Err("The Markdown export request changed.".into());
            }
            let path = ensure_extension(path, extension);
            let artifact =
                prepare_artifact(format, &request.source, request.path.as_deref(), || {
                    !request.current()
                })?;
            publish_export_if(&artifact, &path, request.path.as_deref(), || {
                request.current()
            })?;
            Ok(Some(format!(
                "Exported {} bytes to {}.",
                artifact.bytes().len(),
                path.display()
            )))
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |studio, cx| {
                if studio
                    .export
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
                {
                    studio.export = None;
                    if studio.open && !cancelled.load(Ordering::Acquire) {
                        settle_export_message(&mut studio.message, result,
                            studio.print_revision.load(Ordering::Acquire) == expected_revision);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

fn settle_export_message(message: &mut Option<String>, result: Result<Option<String>, String>, current: bool) {
    if current && let Ok(Some(text)) | Err(text) = result {
        *message = Some(text);
    }
}

fn prepare_artifact(
    format: MarkdownExportFormat,
    source: &str,
    path: Option<&Path>,
    cancel: impl Fn() -> bool,
) -> Result<MarkdownExportArtifact, String> {
    if cancel() {
        return Err("The Markdown export request changed.".into());
    }
    match format {
        MarkdownExportFormat::Markdown => export_markdown(source),
        MarkdownExportFormat::Html => {
            let preview = MarkdownPreview::analyze(source).map_err(|error| error.to_string())?;
            let assets =
                StudioLocalAssets::load_for_export(path.and_then(Path::parent), source, &cancel);
            if cancel() {
                return Err("The Markdown export request changed.".into());
            }
            export_html(&preview, Some(&assets))
        }
    }
    .map_err(|error| format!("Could not prepare export: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{MarkdownExportFormat, prepare_artifact, publish_export_if};
    use multi_launcher::markdown_studio::MarkdownDocument;

    #[test]
    fn export_cancel_keeps_feedback_without_restoring_it_after_an_edit() {
        let mut message = Some("Saved.".to_owned());
        super::settle_export_message(&mut message, Ok(None), true);
        assert_eq!(message.as_deref(), Some("Saved."));
        message = None;
        super::settle_export_message(&mut message, Err("Old draft".into()), false);
        assert_eq!(message, None);
        super::settle_export_message(&mut message, Err("Destination exists".into()), true);
        assert_eq!(message.as_deref(), Some("Destination exists"));
    }

    #[test]
    fn exports_dirty_markdown_without_consuming_history_or_overwriting() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original.md");
        std::fs::write(&original, "# Saved").unwrap();
        let mut document = MarkdownDocument::new();
        document.request_open(original.clone()).unwrap();
        document.replace_source("# Dirty 🐈").unwrap();
        let artifact = prepare_artifact(
            MarkdownExportFormat::Markdown,
            document.source().unwrap(),
            document.path(),
            || false,
        )
        .unwrap();
        let destination = directory.path().join("export.md");
        assert!(publish_export_if(&artifact, &destination, document.path(), || false).is_err());
        assert!(!destination.exists());
        assert_eq!(
            publish_export_if(&artifact, &original, document.path(), || true).unwrap_err(),
            "Export cannot overwrite the active Markdown document."
        );
        publish_export_if(&artifact, &destination, document.path(), || true).unwrap();
        assert_eq!(std::fs::read_to_string(&destination).unwrap(), "# Dirty 🐈");
        assert!(publish_export_if(&artifact, &destination, document.path(), || true).is_err());
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "# Saved");
        assert_eq!(document.path(), Some(original.as_path()));
        assert!(document.is_dirty());
        assert!(document.undo().unwrap());
        assert_eq!(document.source(), Some("# Saved"));
    }

    #[test]
    fn html_uses_only_local_assets_from_the_saved_document_directory() {
        let directory = tempfile::tempdir().unwrap();
        let image = directory.path().join("pixel.png");
        image_025::RgbaImage::from_pixel(1, 1, image_025::Rgba([10, 20, 30, 255]))
            .save(image)
            .unwrap();
        let source = "![local](pixel.png) ![remote](https://example.invalid/pixel.png)";
        let document = directory.path().join("draft.md");
        let saved = prepare_artifact(MarkdownExportFormat::Html, source, Some(&document), || {
            false
        })
        .unwrap();
        assert!(
            std::str::from_utf8(saved.bytes())
                .unwrap()
                .contains("data:image/png;base64,")
        );
        let unsaved = prepare_artifact(MarkdownExportFormat::Html, source, None, || false).unwrap();
        assert!(
            !std::str::from_utf8(unsaved.bytes())
                .unwrap()
                .contains("data:image/png;base64,")
        );
    }
}
