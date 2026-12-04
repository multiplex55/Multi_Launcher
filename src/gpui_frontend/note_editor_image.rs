use super::*;
use multi_launcher::actions::screenshot;
use multi_launcher::notes_markdown::links::{project_wiki_links, unchanged_wiki_projection_range};
use multi_launcher::notes_markdown::publication::{parse_note_image_target, split_note_image_target};
use std::{
    fs::File,
    io,
    ops::Range,
    path::{Component, Path, Prefix},
};

pub(super) fn preview_image_width(target: &str) -> Option<Pixels> {
    split_note_image_target(target)
        .1
        .filter(|width| width.is_finite() && *width > 0.0)
        .map(px)
}

fn prepare_image_size_reset(
    source: &str,
    slug: &str,
    projected_range: Range<usize>,
) -> Option<PreparedMarkdownEdit> {
    let range = unchanged_wiki_projection_range(preview_source(source), slug, projected_range)?;
    let image = source.get(range.clone())?.strip_prefix("![")?.strip_suffix(')')?;
    let (alt, target) = image.split_once("](")?;
    let (path, _) = split_note_image_target(target);
    if path.is_empty() || !target.contains('|') {
        return None;
    }
    PreparedMarkdownEdit::prepare(source, range, format!("![{alt}]({path})")).ok()
}

pub(super) fn preview_image_source(target: &str, assets: &Path) -> gpui_kit::ImageSource {
    let parsed = parse_note_image_target(target, assets);
    let authored_path = Path::new(&parsed.rel);
    // Markdown destinations must enter GPUI as paths, never as URI resources.
    // Exclude Windows device and network paths from implicit document loads.
    let local = !parsed.rel.is_empty()
        && !parsed.rel.chars().any(char::is_control)
        && authored_path.components().all(|component| match component {
            Component::Prefix(prefix) => matches!(prefix.kind(), Prefix::Disk(_)),
            Component::Normal(part) => !part.to_string_lossy().contains(':'),
            _ => true,
        });
    if local {
        parsed.full.into()
    } else {
        gpui_kit::ImageSource::Custom(Arc::new(|_, _| None))
    }
}

#[cfg(test)]
mod tests {
    use super::{prepare_image_size_reset, preview_image_source, preview_image_width};
    use gpui_kit::{ImageSource, Resource, px};
    use multi_launcher::notes_markdown::links::project_wiki_links;
    use std::path::Path;

    #[test]
    fn note_preview_images_use_local_resources_even_with_width_suffixes() {
        let assets = Path::new("test-notes").join("assets");
        let source = preview_image_source("assets/sub/fixture.png|320", &assets);
        assert!(matches!(
            source,
            ImageSource::Resource(Resource::Path(path)) if *path == assets.join("sub/fixture.png")
        ));
        assert_eq!(
            preview_image_width("assets/sub/fixture.png|320"),
            Some(px(320.0))
        );
        for suffix in ["", "|wide", "|NaN", "|-3", "|0"] {
            assert_eq!(preview_image_width(&format!("assets/fixture.png{suffix}")), None);
        }
        for destination in ["https://example.test/image.png", r"\\server\share\image.png"] {
            assert!(matches!(
                preview_image_source(destination, &assets),
                ImageSource::Custom(_)
            ));
        }
    }

    #[test]
    fn preview_reset_updates_only_the_target_after_wiki_link_projection() {
        let image = "![猫](assets/sample.png|320)";
        let source = format!("é {image}\r\n[[Another note]] {image}");
        let projection = project_wiki_links(&source, "current");
        let start = projection.rfind(image).unwrap();
        let edit = prepare_image_size_reset(&source, "current", start..start + image.len()).unwrap();
        assert_eq!(
            edit.apply(&source).unwrap().source,
            format!("é {image}\r\n[[Another note]] ![猫](assets/sample.png)")
        );
        assert!(edit.apply(&format!("{source}\nchanged")).is_err());
        let link_start = projection.find("[Another").unwrap();
        assert!(prepare_image_size_reset(&source, "current", link_start..start + image.len()).is_none());
    }
}

pub(super) enum ImageOrigin {
    Upload,
    Screenshot,
}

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

    fn capture(
        source: &str,
        selection: Range<usize>,
        cancelled: &AtomicBool,
    ) -> Result<Option<Self>, String> {
        let image = match screenshot::capture_region_cancellable(cancelled) {
            Ok(image) => image,
            Err(error) if screenshot::is_cancel_or_timeout(&error) => return Ok(None),
            Err(error) => return Err(format!("Screenshot failed: {error}")),
        };
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let filename = format!(
            "multi_launcher_{}.png",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        let edit = PreparedMarkdownEdit::prepare(
            source,
            selection,
            format!("![{filename}](assets/{filename})"),
        )
        .map_err(|error| error.to_string())?;
        let assets = note::assets_dir();
        let destination = assets.join(filename);
        let mut file =
            tempfile::NamedTempFile::new_in(assets).map_err(|error| error.to_string())?;
        image::DynamicImage::ImageRgba8(image)
            .write_to(file.as_file_mut(), image::ImageFormat::Png)
            .map_err(|error| format!("Failed to encode screenshot: {error}"))?;
        file.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        Ok(Some(Self {
            file,
            destination,
            edit,
        }))
    }
}

impl NoteEditor {
    pub(super) fn preview_image_menu_available(&self) -> bool {
        self.open && !self.pending && !self.transition_pending && self.decision.is_none()
            && matches!(self.mode, NoteViewMode::Preview | NoteViewMode::Split)
            && self.settings.rich_preview_enabled()
    }

    pub(super) fn open_preview_image_menu(
        &mut self,
        span: Range<usize>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preview_image_menu_available() || self.markdown_menu.is_some() || !self.current(window, cx)
            || !preview_projection_current(self.preview.read(cx).rendered_text().source(), &self.preview_projection)
        {
            return false;
        }
        let source = self.body.read(cx).value();
        if project_wiki_links(preview_source(&source), &self.note.slug) != self.preview_projection.as_ref() {
            return false;
        }
        let edit = prepare_image_size_reset(&source, &self.note.slug, span);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let action_mount = mount.clone();
        let revision = self.link_revision.load(Ordering::Acquire);
        let presentation = self.presentation_epoch;
        let focus = self.preview.read(cx).focus_handle().clone();
        let popup = PopupMenu::build(window, cx, move |menu, _, _| {
            let enabled = edit.is_some();
            menu.action_context(focus).item(PopupMenuItem::new("Reset size").disabled(!enabled)
                .on_click(move |_, window, cx| {
                    let Some(edit) = &edit else { return };
                    let _ = owner.update(cx, |view, cx| {
                        if !view.preview_image_menu_available()
                            || !action_mount.matches(&view.mount)
                            || view.link_revision.load(Ordering::Acquire) != revision
                            || view.presentation_epoch != presentation
                            || !view.current(window, cx)
                        {
                            return;
                        }
                        view.body.update(cx, |input, cx| {
                            if input.value().as_str() == edit.expected_source()
                                && input.marked_text_range(window, cx).is_none()
                            {
                                input.set_selected_range_with_direction(edit.range(), false, cx);
                                input.replace(edit.replacement().to_owned(), window, cx);
                            }
                        });
                    });
                }))
        });
        let owner = cx.weak_entity();
        let dismiss = window.subscribe(&popup, cx, move |dismissed, _: &DismissEvent, _, app| {
            let _ = owner.update(app, |view, cx| {
                if view.markdown_menu.as_ref().is_some_and(|open| open.menu == dismissed) {
                    view.markdown_menu = None;
                    cx.notify();
                }
            });
        });
        self.markdown_menu = Some(MarkdownMenu {
            position, menu: popup.clone(), mount, preview_image: true, _dismiss: dismiss,
        });
        popup.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn start_image_insert(
        &mut self,
        origin: ImageOrigin,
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
        let picker = matches!(origin, ImageOrigin::Upload).then(|| {
            rfd::FileDialog::new()
                .set_parent(&*window)
                .add_filter("Image", &["png", "jpg", "jpeg", "gif", "bmp", "webp"])
        });
        let capture = if picker.is_none() {
            let capture = self.root.update(cx, |root, _| {
                root.ensure_screenshot_settings_reconciled()?;
                if root.color_pick.is_busy() || root.image_crop_screenshot.is_some() {
                    return Err("Another capture is active. Wait for it to finish.".into());
                }
                root.screenshot_countdown.begin_note_region()
            });
            match capture {
                Ok(Ok(capture)) => Some(capture),
                Ok(Err(error)) => {
                    self.message = Some(error);
                    cx.notify();
                    return;
                }
                Err(_) => return,
            }
        } else {
            None
        };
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
                if let Some(picker) = picker {
                    match picker.pick_file() {
                        Some(path) if current() => {
                            StagedImage::prepare(&path, &source, worker_selection).map(Some)
                        }
                        _ => Ok(None),
                    }
                } else if let Some(cancelled) = &capture {
                    StagedImage::capture(&source, worker_selection, cancelled)
                } else {
                    Ok(None)
                }
            } else {
                Ok(None)
            };
            (permit, capture, result)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (_permit, capture, result) = job.await;
            let _ = weak.update(cx, |view, _| view.image_upload_in_progress = false);
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if capture
                        .as_ref()
                        .is_some_and(|cancelled| cancelled.load(Ordering::Acquire))
                        || !mount.matches(&view.mount)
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
