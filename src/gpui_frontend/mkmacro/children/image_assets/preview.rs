use super::*;
use image::ImageDecoder;
use std::{collections::VecDeque, fs::File, io::Read};

const PREVIEW_CACHE_SIZE: usize = 12;
const PREVIEW_JOBS: usize = 2;
const MAX_PREVIEW_FILE_BYTES: u64 =
    multi_launcher::mkmacro::MAX_DECODED_RGBA_BYTES + 1024 * 1024;

#[derive(Default)]
pub(in crate::gpui_frontend::mkmacro::children) struct ImageAssetPreview {
    entries: VecDeque<(MkImageRef, PreviewState)>,
    // Jobs remain charged until completion even when a refresh discards their entries.
    jobs: Vec<Rc<()>>,
    query_observer: Option<gpui::Subscription>,
    field_observer: Option<gpui::Subscription>,
}

enum PreviewState {
    Loading(Rc<()>),
    Ready(Arc<gpui::RenderImage>),
    Failed(String),
}

impl ImageAssetPreview {
    fn get(&self, image: &MkImageRef) -> Option<&PreviewState> {
        self.entries.iter().find(|(key, _)| key == image).map(|(_, state)| state)
    }

    fn begin(&mut self, image: MkImageRef, ticket: Rc<()>) -> bool {
        if self.get(&image).is_some() || self.jobs.len() >= PREVIEW_JOBS {
            return false;
        }
        if self.entries.len() >= PREVIEW_CACHE_SIZE {
            let Some(index) = self.entries.iter().position(|(_, state)| !matches!(state, PreviewState::Loading(_))) else {
                return false;
            };
            self.entries.remove(index);
        }
        self.jobs.push(ticket.clone());
        self.entries.push_back((image, PreviewState::Loading(ticket)));
        true
    }

    fn finish(&mut self, image: &MkImageRef, ticket: &Rc<()>, result: Result<image_025::RgbaImage, String>, current: bool) {
        let Some(index) = self.jobs.iter().position(|job| Rc::ptr_eq(job, ticket)) else { return; };
        self.jobs.swap_remove(index);
        if !current { return; }
        let Some((_, state)) = self.entries.iter_mut().find(|(key, _)| key == image) else { return; };
        if !matches!(state, PreviewState::Loading(active) if Rc::ptr_eq(active, ticket)) {
            return;
        }
        *state = match result {
            Ok(pixels) => PreviewState::Ready(Arc::new(gpui::RenderImage::new(vec![
                image_025::Frame::new(pixels),
            ]))),
            Err(error) => PreviewState::Failed(error),
        };
    }

    fn forget(&mut self, image: &MkImageRef) {
        self.entries.retain(|(key, _)| key != image);
    }
}

// Decode only managed files, with limits on both encoded bytes and decoded pixels.
pub(super) fn decode_reference_pixels(
    store: &multi_launcher::mkmacro::MkMacroStore,
    image: &MkImageRef,
) -> Result<image::RgbaImage, String> {
    let path = store.image_path(image).map_err(|error| error.to_string())?;
    let file = File::open(path).map_err(|error| format!("Missing or inaccessible reference image: {error}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_PREVIEW_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read the reference image: {error}"))?;
    if bytes.len() as u64 > MAX_PREVIEW_FILE_BYTES {
        return Err("Reference image is too large to preview.".into());
    }
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|error| format!("Invalid reference PNG: {error}"))?;
    let (width, height) = decoder.dimensions();
    multi_launcher::mkmacro::validate_image_dimensions(width, height)
        .map_err(|error| error.to_string())?;
    Ok(image::DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("Could not decode the reference PNG: {error}"))?
        .to_rgba8())
}

fn decode_reference_preview(
    store: &multi_launcher::mkmacro::MkMacroStore,
    image: &MkImageRef,
) -> Result<image_025::RgbaImage, String> {
    let pixels = decode_reference_pixels(store, image)?;
    capture_thumbnail(&pixels).ok_or_else(|| "Reference image could not be displayed.".into())
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro::children) fn initialize_image_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous_query = self.image_browser_query.as_ref()
            .map(|query| query.read(cx).value().to_string()).unwrap_or_default();
        let query = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Search image assets…").default_value(previous_query));
        let query_observer = cx.observe(&query, |_, _, cx| cx.notify());
        let field_observer = self.editor.as_ref().and_then(|editor| {
            matches!(editor.payload, action_draft::Payload::Image { .. })
                .then(|| editor.fields.get(10).cloned()).flatten()
        }).map(|field| {
            cx.observe(&field, |pane, _, cx| {
                pane.refresh_image_preview(cx);
                cx.notify();
            })
        });
        let cache = self.image_preview.get_or_insert_with(ImageAssetPreview::default);
        cache.query_observer = Some(query_observer);
        cache.field_observer = field_observer;
        self.image_browser_query = Some(query);
        cx.notify();
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn invalidate_image_previews(&mut self) {
        self.image_preview.get_or_insert_with(ImageAssetPreview::default).entries.clear();
        self.image_preview_request = Rc::new(());
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn refresh_image_preview(&mut self, cx: &mut Context<Self>) {
        let image = self.editor.as_ref().and_then(|editor| {
            if !matches!(editor.payload, action_draft::Payload::Image { .. }) { return None; }
            MkImageRef::new(editor.fields.get(10)?.read(cx).value().to_string()).ok()
        });
        if let Some(image) = image {
            self.request_image_preview(image, cx);
        }
    }

    fn request_image_preview(&mut self, image: MkImageRef, cx: &mut Context<Self>) {
        if !image.is_valid_filename() || !self.mount.is_current() { return; }
        let Some(store) = self.manager.upgrade().and_then(|manager| manager.read(cx).store.clone()) else { return; };
        let ticket = Rc::new(());
        if !self.image_preview.get_or_insert_with(ImageAssetPreview::default).begin(image.clone(), ticket.clone()) {
            return;
        }
        let generation = self.image_preview_request.clone();
        let mount = self.mount.clone();
        let worker_image = image.clone();
        let task = cx.background_executor().spawn(async move { decode_reference_preview(&store, &worker_image) });
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            let _ = pane.update(cx, |pane, cx| {
                let current = image_mount_current(&mount, &pane.mount)
                    && Rc::ptr_eq(&generation, &pane.image_preview_request);
                if let Some(cache) = pane.image_preview.as_mut() {
                    cache.finish(&image, &ticket, result, current);
                }
                pane.refresh_image_preview(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn image_reference_preview(&self, image: &MkImageRef, cx: &mut Context<Self>) -> AnyElement {
        let state = self.image_preview.as_ref().and_then(|cache| cache.get(image));
        let mut panel = div().id("mkmacro-managed-image-preview").flex().flex_col().gap_1()
            .child(Label::new(format!("Reference image · {}", image.filename())).id("reference-image-label"));
        if !image.is_valid_filename() {
            return panel.child(Label::new("Choose a valid managed PNG reference.").id("reference-image-invalid")).into_any_element();
        }
        match state {
            Some(PreviewState::Loading(_)) => panel = panel.child(Label::new("Loading reference image…").id("reference-image-loading")),
            Some(PreviewState::Ready(texture)) => {
                panel = panel.child(gpui::img(texture.clone()).w_full().h(px(140.)));
            }
            Some(PreviewState::Failed(error)) => {
                panel = panel.child(Label::new(error.clone()).id("reference-image-error"));
            }
            None => {}
        }
        if !matches!(state, Some(PreviewState::Loading(_) | PreviewState::Ready(_))) {
            let image = image.clone();
            let mount = self.mount.clone();
            let generation = self.image_preview_request.clone();
            panel = panel.child(Button::new("mkmacro-preview-reference").label("Preview Reference").small()
                .disabled(!self.interactive(cx))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if !pane.interactive(cx) || !image_mount_current(&mount, &pane.mount)
                        || !Rc::ptr_eq(&generation, &pane.image_preview_request) { return; }
                    if let Some(cache) = pane.image_preview.as_mut() { cache.forget(&image); }
                    pane.request_image_preview(image.clone(), cx);
                })));
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn preview_reads_only_valid_managed_pngs_and_reports_deleted_or_corrupt_files() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = multi_launcher::mkmacro::MkMacroStore::open(directory.path()).unwrap();
        std::fs::create_dir_all(store.asset_root()).unwrap();
        let image = MkImageRef::new("reference.png").unwrap();
        let path = store.image_path(&image).unwrap();
        assert!(decode_reference_pixels(&store, &image).is_err());
        std::fs::write(&path, b"not a PNG").unwrap();
        assert!(decode_reference_pixels(&store, &image).is_err());
        let pixels = image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]));
        pixels.save_with_format(&path, image::ImageFormat::Png).unwrap();
        assert_eq!(decode_reference_pixels(&store, &image).unwrap(), pixels);
        std::fs::remove_file(path).unwrap();
        assert!(decode_reference_pixels(&store, &image).is_err());
        assert!(decode_reference_pixels(&store, &MkImageRef::from_filename("../outside.png")).is_err());
    }

    #[::core::prelude::v1::test]
    fn preview_jobs_are_bounded_and_retired_tickets_cannot_replace_results() {
        let mut cache = ImageAssetPreview::default();
        let first = MkImageRef::new("first.png").unwrap();
        let second = MkImageRef::new("second.png").unwrap();
        let third = MkImageRef::new("third.png").unwrap();
        let ticket = Rc::new(());
        assert!(cache.begin(first.clone(), ticket.clone()));
        assert!(cache.begin(second, Rc::new(())));
        assert!(!cache.begin(third.clone(), Rc::new(())));
        cache.finish(&first, &Rc::new(()), Err("stale".into()), true);
        assert!(matches!(cache.get(&first), Some(PreviewState::Loading(_))));
        cache.finish(&first, &ticket, Err("missing".into()), true);
        assert!(matches!(cache.get(&first), Some(PreviewState::Failed(error)) if error == "missing"));
        assert!(cache.begin(third, Rc::new(())));
        cache.forget(&first);
        cache.finish(&first, &ticket, Err("retired".into()), true);
        assert!(cache.get(&first).is_none());
    }

    #[::core::prelude::v1::test]
    fn refresh_cannot_start_more_jobs_until_retired_work_finishes() {
        let mut cache = ImageAssetPreview::default();
        let image = MkImageRef::new("reference.png").unwrap();
        let first = Rc::new(());
        let second = Rc::new(());
        assert!(cache.begin(image.clone(), first.clone()));
        cache.entries.clear();
        assert!(cache.begin(image.clone(), second.clone()));
        cache.entries.clear();
        assert!(!cache.begin(image.clone(), Rc::new(())));
        cache.finish(&image, &first, Err("old result".into()), false);
        let current = Rc::new(());
        assert!(cache.begin(image.clone(), current.clone()));
        cache.finish(&image, &second, Err("older result".into()), false);
        assert!(matches!(cache.get(&image), Some(PreviewState::Loading(ticket)) if Rc::ptr_eq(ticket, &current)));
        cache.finish(&image, &current, Err("current result".into()), true);
        assert!(matches!(cache.get(&image), Some(PreviewState::Failed(error)) if error == "current result"));
        assert!(cache.jobs.is_empty());
    }
}
