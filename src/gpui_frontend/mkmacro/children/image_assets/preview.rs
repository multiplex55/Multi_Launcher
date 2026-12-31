use super::*;
use image::ImageDecoder;
use std::{cell::Cell, collections::{HashMap, VecDeque}, fs::File, io::Read, time::{Duration, Instant, SystemTime}};

mod library;

const PREVIEW_CACHE_SIZE: usize = 12;
const PREVIEW_JOBS: usize = 2;
const VALIDATE_INTERVAL: Duration = Duration::from_millis(500);
const MAX_PREVIEW_FILE_BYTES: u64 =
    multi_launcher::mkmacro::MAX_DECODED_RGBA_BYTES + 1024 * 1024;

fn coordinate_image_fields(payload: &action_draft::Payload) -> Vec<usize> {
    [0, action_draft::COORDINATE_FIELD_COUNT]
        .into_iter()
        .filter(|start| payload.coordinate_target_at(*start) == Some(action_draft::ClickTarget::Image))
        .map(|start| start + action_draft::CLICK_PROCESS)
        .collect()
}

pub(in crate::gpui_frontend::mkmacro::children) struct ImageAssetPreview {
    entries: VecDeque<(MkImageRef, PreviewState)>,
    // Jobs remain charged until completion even when a refresh discards their entries.
    jobs: Vec<Rc<()>>,
    validations: HashMap<MkImageRef, Validation>,
    reload: Vec<MkImageRef>,
    waiting_for_load: Cell<bool>,
    test_reference: Option<(MkImageRef, Rc<()>)>,
    query_observer: Option<gpui::Subscription>,
    field_observer: Option<gpui::Subscription>,
    library_scroll: gpui::ScrollHandle,
}

impl Default for ImageAssetPreview {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            jobs: Vec::new(),
            validations: HashMap::new(),
            reload: Vec::new(),
            waiting_for_load: Cell::new(false),
            test_reference: None,
            query_observer: None,
            field_observer: None,
            library_scroll: gpui::ScrollHandle::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Stamp {
    File { len: u64, modified: Option<SystemTime> },
    Unavailable,
}

struct Validation {
    stamp: Stamp,
    checked: Instant,
    ticket: Option<Rc<()>>,
}

fn stamp(store: &multi_launcher::mkmacro::MkMacroStore, image: &MkImageRef) -> Stamp {
    store.image_path(image).ok().and_then(|path| File::open(path).ok())
        .and_then(|file| file.metadata().ok())
        .map_or(Stamp::Unavailable, |metadata| Stamp::File {
            len: metadata.len(), modified: metadata.modified().ok(),
        })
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
            let Some(index) = self.entries.iter().position(|(image, state)| {
                !matches!(state, PreviewState::Loading(_))
                    && self.test_reference.as_ref().is_none_or(|(active, _)| active != image)
            }) else {
                return false;
            };
            if let Some((evicted, _)) = self.entries.remove(index) {
                self.validations.remove(&evicted);
            }
        }
        self.jobs.push(ticket.clone());
        self.reload.retain(|key| key != &image);
        self.entries.push_back((image, PreviewState::Loading(ticket)));
        true
    }

    fn finish(&mut self, image: &MkImageRef, ticket: &Rc<()>, result: Result<image_025::RgbaImage, String>, current: bool) -> bool {
        let Some(index) = self.jobs.iter().position(|job| Rc::ptr_eq(job, ticket)) else { return false; };
        self.jobs.swap_remove(index);
        if !current { return false; }
        let Some((_, state)) = self.entries.iter_mut().find(|(key, _)| key == image) else { return false; };
        if !matches!(state, PreviewState::Loading(active) if Rc::ptr_eq(active, ticket)) {
            return false;
        }
        *state = match result {
            Ok(pixels) => PreviewState::Ready(Arc::new(gpui::RenderImage::new(vec![
                image_025::Frame::new(pixels),
            ]))),
            Err(error) => PreviewState::Failed(error),
        };
        true
    }

    fn forget(&mut self, image: &MkImageRef) {
        self.entries.retain(|(key, _)| key != image);
        self.validations.remove(image);
    }

    fn retire_test_reference(&mut self, image: &MkImageRef) {
        if self.test_reference.as_ref().is_some_and(|(reference, _)| reference == image) {
            self.test_reference = None;
        }
    }

    fn due(&self, image: &MkImageRef, now: Instant) -> bool {
        self.validations.get(image).is_some_and(|validation| {
            validation.ticket.is_none()
                && now.checked_duration_since(validation.checked).unwrap_or_default() >= VALIDATE_INTERVAL
        })
    }

    fn begin_validation(&mut self, image: &MkImageRef, now: Instant) -> Option<(Rc<()>, Stamp)> {
        if self.jobs.len() >= PREVIEW_JOBS || !self.due(image, now) {
            return None;
        }
        let validation = self.validations.get_mut(image)?;
        let ticket = Rc::new(());
        validation.ticket = Some(ticket.clone());
        validation.checked = now;
        self.jobs.push(ticket.clone());
        Some((ticket, validation.stamp.clone()))
    }

    fn finish_validation(
        &mut self, image: &MkImageRef, ticket: &Rc<()>, current: bool,
        result: Option<(Stamp, Result<image_025::RgbaImage, String>)>,
    ) -> bool {
        let Some(index) = self.jobs.iter().position(|job| Rc::ptr_eq(job, ticket)) else { return false; };
        self.jobs.swap_remove(index);
        let Some(validation) = self.validations.get_mut(image) else { return false; };
        if !validation.ticket.as_ref().is_some_and(|active| Rc::ptr_eq(active, ticket)) { return false; }
        validation.ticket = None;
        if !current { return false; }
        validation.checked = Instant::now();
        if let Some((stamp, result)) = result {
            validation.stamp = stamp;
            if let Some((_, state)) = self.entries.iter_mut().find(|(key, _)| key == image) {
                *state = match result {
                    Ok(pixels) => PreviewState::Ready(Arc::new(gpui::RenderImage::new(vec![
                        image_025::Frame::new(pixels),
                    ]))),
                    Err(error) => PreviewState::Failed(error),
                };
            }
            return true;
        }
        false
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
    pub(in crate::gpui_frontend::mkmacro::children) fn begin_image_test_reference(&mut self, image: &MkImageRef, cx: &mut Context<Self>) -> Rc<()> {
        let token = Rc::new(());
        let cache = self.image_preview.get_or_insert_with(ImageAssetPreview::default);
        cache.test_reference = Some((image.clone(), token.clone()));
        self.request_image_preview(image.clone(), cx);
        token
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn image_test_reference_current(&self, image: &MkImageRef, token: &Rc<()>) -> bool {
        self.image_preview.as_ref().and_then(|cache| cache.test_reference.as_ref())
            .is_some_and(|(reference, current)| reference == image && Rc::ptr_eq(current, token))
    }

    fn retire_changed_image_test(&mut self, image: &MkImageRef, cx: &mut Context<Self>) {
        if let Some(cache) = self.image_preview.as_mut() { cache.retire_test_reference(image); }
        self.retire_image_test_feedback(image, cx);
    }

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
        // A managed PNG may have been replaced without changing its filename.
        self.visual_test_feedback = None;
        let cache = self.image_preview.get_or_insert_with(ImageAssetPreview::default);
        for (image, _) in &cache.entries {
            if !cache.reload.contains(image) { cache.reload.push(image.clone()); }
        }
        cache.reload.truncate(PREVIEW_CACHE_SIZE);
        cache.entries.clear();
        cache.validations.clear();
        cache.test_reference = None;
        self.image_preview_request = Rc::new(());
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn refresh_image_preview(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else { return; };
        let fields = if matches!(editor.payload, action_draft::Payload::Image { .. }) {
            vec![10]
        } else {
            coordinate_image_fields(&editor.payload)
        };
        let images: Vec<_> = fields.into_iter().filter_map(|index| {
            MkImageRef::new(editor.fields.get(index)?.read(cx).value().to_string()).ok()
        }).collect();
        for image in images {
            self.request_image_preview(image, cx);
        }
    }

    fn request_image_preview(&mut self, image: MkImageRef, cx: &mut Context<Self>) {
        if !image.is_valid_filename() || !self.mount.is_current() { return; }
        if self.image_preview.as_ref().is_some_and(|cache| cache.due(&image, Instant::now())) {
            self.validate_image_preview(image, cx);
            return;
        }
        let ticket = Rc::new(());
        if !self.image_preview.get_or_insert_with(ImageAssetPreview::default).begin(image.clone(), ticket.clone()) {
            if let Some(cache) = self.image_preview.as_ref()
                && cache.get(&image).is_none() && cache.jobs.len() >= PREVIEW_JOBS
            {
                cache.waiting_for_load.set(true);
            }
            return;
        }
        let generation = self.image_preview_request.clone();
        let mount = self.mount.clone();
        let weak = cx.weak_entity();
        // The editor may be opened from a Manager update. Resolve its store
        // after that update releases its entity borrow.
        cx.defer(move |app| {
            let _ = weak.update(app, |pane, cx| {
                let current = image_mount_current(&mount, &pane.mount)
                    && Rc::ptr_eq(&generation, &pane.image_preview_request);
                if !current {
                    if let Some(cache) = pane.image_preview.as_mut() {
                        cache.finish(&image, &ticket, Err("Preview expired.".into()), false);
                    }
                    pane.refresh_image_preview(cx);
                    return;
                }
                let Some(store) = pane.manager.upgrade().and_then(|manager| manager.read(cx).store.clone()) else {
                    if let Some(cache) = pane.image_preview.as_mut() {
                        cache.finish(&image, &ticket, Err("The macro store is unavailable.".into()), true);
                    }
                    cx.notify();
                    return;
                };
                let worker_image = image.clone();
                let task = cx.background_executor().spawn(async move {
                    let stamp = stamp(&store, &worker_image);
                    (stamp, decode_reference_preview(&store, &worker_image))
                });
                cx.spawn(async move |pane, cx| {
                    let (stamp, result) = task.await;
                    let _ = pane.update(cx, |pane, cx| {
                        let current = image_mount_current(&mount, &pane.mount)
                            && Rc::ptr_eq(&generation, &pane.image_preview_request);
                        if let Some(cache) = pane.image_preview.as_mut() {
                            if cache.finish(&image, &ticket, result, current) {
                                cache.validations.insert(image.clone(), Validation {
                                    stamp, checked: Instant::now(), ticket: None,
                                });
                            }
                        }
                        pane.refresh_image_preview(cx);
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            });
        });
    }

    fn validate_image_preview(&mut self, image: MkImageRef, cx: &mut Context<Self>) {
        let Some((ticket, previous)) = self.image_preview.as_mut()
            .and_then(|cache| cache.begin_validation(&image, Instant::now())) else { return; };
        let generation = self.image_preview_request.clone();
        let mount = self.mount.clone();
        let weak = cx.weak_entity();
        cx.defer(move |app| {
            let _ = weak.update(app, |pane, cx| {
                let current = image_mount_current(&mount, &pane.mount)
                    && Rc::ptr_eq(&generation, &pane.image_preview_request);
                let store = current.then(|| pane.manager.upgrade())
                    .flatten().and_then(|manager| manager.read(cx).store.clone());
                let Some(store) = store else {
                    if let Some(cache) = pane.image_preview.as_mut() {
                        cache.finish_validation(&image, &ticket, current,
                            Some((Stamp::Unavailable, Err("The macro store is unavailable.".into()))));
                    }
                    cx.notify();
                    return;
                };
                let worker_image = image.clone();
                let task = cx.background_executor().spawn(async move {
                    let current = stamp(&store, &worker_image);
                    (current != previous).then(|| {
                        let result = decode_reference_preview(&store, &worker_image);
                        (current, result)
                    })
                });
                cx.spawn(async move |pane, cx| {
                    let result = task.await;
                    let _ = pane.update(cx, |pane, cx| {
                        let current = image_mount_current(&mount, &pane.mount)
                            && Rc::ptr_eq(&generation, &pane.image_preview_request);
                        let (changed, waiting) = pane.image_preview.as_mut().map_or((false, false), |cache| {
                            let changed = cache.finish_validation(&image, &ticket, current, result);
                            (changed, cache.waiting_for_load.replace(false))
                        });
                        if changed {
                            pane.retire_changed_image_test(&image, cx);
                        }
                        if changed || waiting {
                            pane.refresh_image_preview(cx);
                            cx.notify();
                        }
                    });
                }).detach();
            });
        });
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn image_reference_preview(&self, image: &MkImageRef, cx: &mut Context<Self>) -> AnyElement {
        let state = self.image_preview.as_ref().and_then(|cache| cache.get(image));
        let needs_check = self.image_preview.as_ref().is_some_and(|cache| {
            cache.due(image, Instant::now()) || cache.reload.contains(image)
        });
        if needs_check && self.mount.is_current() {
            let owner = cx.weak_entity();
            let mount = self.mount.clone();
            let generation = self.image_preview_request.clone();
            let image = image.clone();
            cx.defer(move |app| {
                let _ = owner.update(app, |pane, cx| {
                    if image_mount_current(&mount, &pane.mount)
                        && Rc::ptr_eq(&generation, &pane.image_preview_request)
                    {
                        pane.request_image_preview(image, cx);
                    }
                });
            });
        }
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
    fn file_stamps_detect_replacement_deletion_and_restoration() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = multi_launcher::mkmacro::MkMacroStore::open(directory.path()).unwrap();
        std::fs::create_dir_all(store.asset_root()).unwrap();
        let image = MkImageRef::new("reference.png").unwrap();
        let path = store.image_path(&image).unwrap();
        assert!(matches!(stamp(&store, &image), Stamp::Unavailable));
        std::fs::write(&path, b"first").unwrap();
        let first = stamp(&store, &image);
        std::fs::write(&path, b"replacement").unwrap();
        assert!(stamp(&store, &image) != first);
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(stamp(&store, &image), Stamp::Unavailable));
        std::fs::write(path, b"restored").unwrap();
        assert!(matches!(stamp(&store, &image), Stamp::File { .. }));
    }

    #[::core::prelude::v1::test]
    fn validation_is_throttled_and_retired_tickets_cannot_replace_new_entries() {
        let mut cache = ImageAssetPreview::default();
        let image = MkImageRef::new("reference.png").unwrap();
        let initial = Rc::new(());
        assert!(cache.begin(image.clone(), initial.clone()));
        assert!(cache.finish(&image, &initial, Err("missing".into()), true));
        let now = Instant::now();
        cache.validations.insert(image.clone(), Validation {
            stamp: Stamp::Unavailable, checked: now, ticket: None,
        });
        assert!(cache.begin_validation(&image, now).is_none());
        let (old, _) = cache.begin_validation(&image, now + VALIDATE_INTERVAL).unwrap();
        assert!(cache.begin_validation(&image, now + VALIDATE_INTERVAL).is_none());
        cache.forget(&image);
        let replacement = Rc::new(());
        assert!(cache.begin(image.clone(), replacement.clone()));
        assert!(cache.finish(&image, &replacement, Err("new".into()), true));
        cache.finish_validation(&image, &old, true, Some((Stamp::Unavailable, Err("old".into()))));
        assert!(matches!(cache.get(&image), Some(PreviewState::Failed(error)) if error == "new"));
    }

    #[::core::prelude::v1::test]
    fn unchanged_validation_does_not_retire_other_tests_or_report_a_redraw() {
        let mut cache = ImageAssetPreview::default();
        let image = MkImageRef::new("reference.png").unwrap();
        let other = MkImageRef::new("other.png").unwrap();
        let initial = Rc::new(());
        assert!(cache.begin(image.clone(), initial.clone()));
        assert!(cache.finish(&image, &initial, Err("missing".into()), true));
        let now = Instant::now();
        cache.validations.insert(image.clone(), Validation {
            stamp: Stamp::Unavailable, checked: now, ticket: None,
        });
        let test = Rc::new(());
        cache.test_reference = Some((other.clone(), test.clone()));
        let (ticket, _) = cache.begin_validation(&image, now + VALIDATE_INTERVAL).unwrap();
        assert!(!cache.finish_validation(&image, &ticket, true, None));
        cache.retire_test_reference(&image);
        assert!(cache.test_reference.as_ref().is_some_and(|(key, token)| key == &other && Rc::ptr_eq(token, &test)));
        cache.retire_test_reference(&other);
        assert!(cache.test_reference.is_none());
    }

    #[::core::prelude::v1::test]
    fn coordinate_previews_follow_each_image_target_only() {
        use multi_launcher::mkmacro::{
            MkAction, MkCoordinateTarget as Target, MkMouseButton, MkMouseDragPayload,
            MkMouseMovePayload, MkPoint,
        };
        let image = || Target::Image {
            image: MkImageRef::new("reference.png").unwrap(), offset: MkPoint::default(),
        };
        let drag = action_draft::Payload::from_action(MkAction::MouseDrag(MkMouseDragPayload {
            from: image(), to: image(), button: MkMouseButton::Left, duration_ms: 100,
        })).unwrap();
        assert_eq!(coordinate_image_fields(&drag), [
            action_draft::CLICK_PROCESS,
            action_draft::COORDINATE_FIELD_COUNT + action_draft::CLICK_PROCESS,
        ]);
        let mut drag = drag;
        let action_draft::Payload::MouseDrag(draft) = &mut drag else { panic!("expected drag") };
        draft.select_target(action_draft::DragEndpoint::Start, action_draft::ClickTarget::Screen);
        assert_eq!(coordinate_image_fields(&drag), [
            action_draft::COORDINATE_FIELD_COUNT + action_draft::CLICK_PROCESS,
        ]);
        let movement = action_draft::Payload::from_action(MkAction::MouseMove(MkMouseMovePayload {
            target: image(), duration_ms: 0,
        })).unwrap();
        assert_eq!(coordinate_image_fields(&movement), [action_draft::CLICK_PROCESS]);
        let unrelated = action_draft::Kind::ImageFind.default_action();
        assert!(coordinate_image_fields(&action_draft::Payload::from_action(unrelated).unwrap()).is_empty());
    }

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
