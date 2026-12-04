use super::*;
use std::{fs::File, io, ops::Range, path::Path};

struct StagedImage {
    file: tempfile::NamedTempFile,
    destination: PathBuf,
    edit: PreparedMarkdownEdit,
}

impl StagedImage {
    fn prepare(path: &Path, source: &str, selection: Range<usize>) -> Result<Self, String> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Selected image has no usable filename.")?;
        let edit =
            PreparedMarkdownEdit::prepare(source, selection, format!("![{name}](assets/{name})"))
                .map_err(|error| error.to_string())?;
        let assets = note::assets_dir();
        let destination = assets.join(name);
        if std::fs::canonicalize(path).ok().is_some_and(|path| {
            std::fs::canonicalize(&destination)
                .as_ref()
                .is_ok_and(|target| target == &path)
        }) {
            return Err(
                "The selected file is already in the note assets. Choose it from Insert image."
                    .into(),
            );
        }
        let stage = || -> io::Result<_> {
            let mut source = File::open(path)?;
            if !source.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a regular image file",
                ));
            }
            let mut file = tempfile::NamedTempFile::new_in(assets)?;
            io::copy(&mut source, file.as_file_mut())?;
            file.as_file().sync_all()?;
            Ok(file)
        };
        let file = stage().map_err(|error| format!("Failed to copy image: {error}"))?;
        Ok(Self {
            file,
            destination,
            edit,
        })
    }
}

impl NoteEditor {
    pub(super) fn start_image_upload(
        &mut self,
        source: SharedString,
        selection: Range<usize>,
        reversed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.body.read(cx);
        if self.image_upload_in_progress
            || self.export_in_progress
            || input.value() != source
            || input.selected_range() != selection
            || !self.markdown_menu_available()
            || !self.current(window, cx)
        {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("Image", &["png", "jpg", "jpeg", "gif", "bmp", "webp"]);
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let revision = self.link_revision.clone();
        let expected_revision = revision.load(Ordering::Acquire);
        let presentation = self.presentation_epoch;
        let admission = self.admission.clone();
        let worker_selection = selection.clone();
        self.image_upload_in_progress = true;
        let job = cx.background_executor().spawn(async move {
            let current = || {
                worker_mount.is_current()
                    && revision.load(Ordering::Acquire) == expected_revision
                    && !admission.is_fenced()
                    && native_window_is_valid(native)
            };
            let result = if current() && current_foreground_identity() == Some(native.identity) {
                match picker.pick_file() {
                    Some(path) if current() => {
                        StagedImage::prepare(&path, &source, worker_selection).map(Some)
                    }
                    _ => Ok(None),
                }
            } else {
                Ok(None)
            };
            (permit, result)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (_permit, result) = job.await;
            let _ = weak.update(cx, |view, _| view.image_upload_in_progress = false);
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if !mount.matches(&view.mount)
                        || !view.markdown_menu_available()
                        || view.presentation_epoch != presentation
                        || view.link_revision.load(Ordering::Acquire) != expected_revision
                        || !view.current(window, cx)
                    {
                        return;
                    }
                    match result {
                        Ok(Some(staged)) => {
                            let changed = view.body.update(cx, |input, cx| {
                                if input.value().as_str() != staged.edit.expected_source()
                                    || input.selected_range() != selection
                                    || input.is_selection_reversed() != reversed
                                    || input.marked_text_range(window, cx).is_some()
                                {
                                    return Ok(false);
                                }
                                staged.file.persist(&staged.destination).map_err(|error| {
                                    format!("Failed to copy image: {}", error.error)
                                })?;
                                input.set_selected_range_with_direction(
                                    staged.edit.range(),
                                    reversed,
                                    cx,
                                );
                                input.replace(staged.edit.replacement().to_owned(), window, cx);
                                Ok(true)
                            });
                            match changed {
                                Ok(true) => {
                                    *view.image_query.borrow_mut() = SharedString::default();
                                    view.message = None;
                                }
                                Ok(false) => return,
                                Err(error) => view.message = Some(error),
                            }
                        }
                        Ok(None) => return,
                        Err(error) => view.message = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
