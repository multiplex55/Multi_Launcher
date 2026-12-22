//! Bounded image intake and retained rendering for Visual documents.
use super::*;
use multi_launcher::diagram::{VisualAssetId, decode_visual_asset_payload, prepare_visual_asset_file};
use gpui_kit::RenderImage;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ImageKey(VisualAssetId, u64, u64, u64, u64);

pub(super) fn image_key(id: &VisualAssetId, transform: VisualTransform, opacity: f64) -> ImageKey {
    if transform.rotation_degrees.rem_euclid(360.0) == 0.0 {
        ImageKey(id.clone(), 0, 0, 0, opacity.to_bits())
    } else {
        ImageKey(id.clone(), transform.width.to_bits(), transform.height.to_bits(), transform.rotation_degrees.to_bits(), opacity.to_bits())
    }
}

pub(super) fn image_extent(transform: VisualTransform) -> (f64, f64) {
    let (sin, cos) = transform.rotation_degrees.to_radians().sin_cos();
    (transform.width * cos.abs() + transform.height * sin.abs(),
     transform.width * sin.abs() + transform.height * cos.abs())
}

pub(super) type Images = HashMap<ImageKey, Arc<RenderImage>>;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) images: Images,
    pub(super) importing: Option<Rc<()>>,
    loading: Option<(RenderDocumentIdentity, u64, usize)>,
    pixel_limit: usize,
    failed: std::collections::HashSet<ImageKey>,
}

fn render_pixels(rgba: &[u8], width: u32, height: u32) -> Result<image_025::RgbaImage, String> {
    let rgba = image::RgbaImage::from_raw(width, height, rgba.to_vec()).ok_or("Invalid image pixels")?;
    super::super::super::screenshot_editor::bgra_for_render_image(&rgba).ok_or_else(|| "Could not prepare image pixels".into())
}

fn render_image(pixels: image_025::RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)]))
}

fn import_current(
    active: Option<&Rc<()>>, token: &Rc<()>,
    current_mount: &utility_mount::MountReceipt, mount: &utility_mount::MountReceipt,
    current_identity: &RenderDocumentIdentity, identity: &RenderDocumentIdentity,
    current_revision: Option<u64>, revision: u64,
) -> bool {
    active.is_some_and(|active| Rc::ptr_eq(active, token))
        && current_mount.matches(mount) && current_identity == identity && current_revision == Some(revision)
}

fn bounded_size(width: f64, height: f64, max_pixels: usize) -> (u32, u32) {
    let scale = (max_pixels as f64 / (width * height)).sqrt().min(1.0);
    let mut w = (width * scale).floor().max(1.0) as u32;
    let h = (height * scale).floor().max(1.0) as u32;
    w = w.min((max_pixels / h as usize).max(1) as u32);
    let h = h.min((max_pixels / w as usize).max(1) as u32);
    (w, h)
}

fn pixel_limit_for_demand(unique_images: usize) -> usize {
    multi_launcher::diagram::MAX_VISUAL_ASSET_PIXELS / unique_images.max(1)
}

fn apply_opacity(pixels: &mut image::RgbaImage, opacity: f64) {
    for pixel in pixels.pixels_mut() {
        pixel.0[3] = (f64::from(pixel.0[3]) * opacity.clamp(0.0, 1.0)).round() as u8;
    }
}

fn transformed_pixels(rgba: &[u8], width: u32, height: u32, transform: VisualTransform, opacity: f64, max_pixels: usize) -> Result<image_025::RgbaImage, String> {
    let source = image::RgbaImage::from_raw(width, height, rgba.to_vec()).ok_or("Invalid image pixels")?;
    if transform.rotation_degrees.rem_euclid(360.0) == 0.0 {
        let (w, h) = bounded_size(f64::from(width), f64::from(height), max_pixels);
        let mut pixels = if (w, h) == (width, height) { source } else {
            image::imageops::resize(&source, w, h, image::imageops::FilterType::Triangle)
        };
        apply_opacity(&mut pixels, opacity);
        return render_pixels(pixels.as_raw(), w, h);
    }
    let (extent_x, extent_y) = image_extent(transform);
    let scale = (1024.0 / extent_x.max(extent_y)).min(1.0);
    let (out_width, out_height) = bounded_size(extent_x * scale, extent_y * scale, max_pixels);
    let (sin, cos) = transform.rotation_degrees.to_radians().sin_cos();
    let mut output = image::RgbaImage::new(out_width, out_height);
    for (x, y, pixel) in output.enumerate_pixels_mut() {
        let dx = ((f64::from(x) + 0.5) / f64::from(out_width) - 0.5) * extent_x;
        let dy = ((f64::from(y) + 0.5) / f64::from(out_height) - 0.5) * extent_y;
        let u = (dx * cos + dy * sin) / transform.width + 0.5;
        let v = (-dx * sin + dy * cos) / transform.height + 0.5;
        if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
            *pixel = *source.get_pixel((u * f64::from(width)) as u32, (v * f64::from(height)) as u32);
        }
    }
    apply_opacity(&mut output, opacity);
    render_pixels(output.as_raw(), out_width, out_height)
}

impl DiagramStudio {
    pub(in crate::gpui_frontend::diagram_studio) fn retire_visual_assets(&mut self, cx: &mut Context<Self>) {
        for (_, image) in self.visual.assets.images.drain() { cx.drop_image(image, None); }
        // Keep the worker receipt until it finishes, even across document replacement.
        self.visual.assets.failed.clear();
    }

    pub(in crate::gpui_frontend::diagram_studio) fn hydrate_visual_assets(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_ref() else { return; };
        let Some(revision) = document.visual_revision() else { return; };
        let Some(scene) = document.visual_scene() else { return; };
        let live: std::collections::HashSet<_> = scene.objects.iter().filter_map(|object| {
            if let VisualObjectKind::ImageReference { asset_id } = &object.kind {
                Some(image_key(asset_id, object.transform, object.style.opacity))
            } else { None }
        }).collect();
        let pixel_limit = pixel_limit_for_demand(live.len());
        let limit_changed = self.visual.assets.pixel_limit != pixel_limit;
        self.visual.assets.pixel_limit = pixel_limit;
        let retired: Vec<_> = self.visual.assets.images.keys().filter(|key| limit_changed || !live.contains(*key)).cloned().collect();
        for key in retired {
            if let Some(image) = self.visual.assets.images.remove(&key) { cx.drop_image(image, None); }
        }
        self.visual.assets.failed.retain(|key| live.contains(key));
        let key = (self.identity.clone(), revision, pixel_limit);
        // A changed scene is picked up on the next render after this worker completes.
        if self.visual.assets.loading.is_some() { return; }
        let mut seen = std::collections::HashSet::new();
        let missing: Vec<_> = scene.objects.iter().filter_map(|object| {
            let VisualObjectKind::ImageReference { asset_id } = &object.kind else { return None; };
            let key = image_key(asset_id, object.transform, object.style.opacity);
            if self.visual.assets.images.contains_key(&key) || self.visual.assets.failed.contains(&key) || !seen.insert(key.clone()) { return None; }
            let asset = scene.assets.iter().find(|asset| asset.id() == asset_id)?.clone();
            Some((key, asset, object.transform, object.style.opacity))
        }).collect();
        if missing.is_empty() { return; }
        self.visual.assets.loading = Some(key.clone());
        let task = cx.background_executor().spawn(async move {
            missing.into_iter().map(|(key, asset, transform, opacity)| {
                let pixels = decode_visual_asset_payload(&asset, 4096)
                    .and_then(|decoded| transformed_pixels(&decoded.rgba, decoded.width, decoded.height, transform, opacity, pixel_limit));
                (key, pixels)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |studio, cx| {
                if studio.visual.assets.loading.as_ref() != Some(&key) { return; }
                studio.visual.assets.loading = None;
                if studio.identity != key.0 || studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) != Some(key.1)
                    || studio.visual.assets.pixel_limit != key.2 {
                    cx.notify();
                    return;
                }
                for (id, pixels) in result {
                    match pixels {
                        Ok(pixels) => { studio.visual.assets.images.insert(id, render_image(pixels)); }
                        Err(error) => { studio.visual.assets.failed.insert(id); studio.message = Some(error); }
                    }
                }
                studio.publish_viewer(cx);
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn import_visual_asset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(revision) = self.document.as_ref().and_then(DiagramDocumentController::visual_revision) else { return; };
        let Some(native) = self.native else { return; };
        let Some(visibility) = self.root.upgrade().map(|root| root.read(cx).root_visibility.clone()) else { return; };
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else { return; };
        let token = Rc::new(());
        self.visual.assets.importing = Some(token.clone());
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window).add_filter("PNG or JPEG image", &["png", "jpg", "jpeg"]);
        let worker_mount = mount.clone();
        let task = cx.background_executor().spawn(async move {
            let result = if worker_mount.is_current() && current_foreground_identity() == Some(native.identity)
                && visibility.request_revision.load(Ordering::Acquire) == visibility_revision {
                picker.pick_file().map(|path| prepare_visual_asset_file(&path, 4096)
                    .map(|prepared| prepared.asset)).transpose()
            } else { Ok(None) };
            (result, permit, visibility)
        });
        cx.spawn(async move |view, cx| {
            let (result, _permit, visibility) = task.await;
            let _ = view.update(cx, |studio, cx| {
                if !import_current(studio.visual.assets.importing.as_ref(), &token, &studio.mount, &mount,
                    &studio.identity, &identity, studio.document.as_ref().and_then(DiagramDocumentController::visual_revision), revision) {
                    if studio.visual.assets.importing.as_ref().is_some_and(|current| Rc::ptr_eq(current, &token)) {
                        studio.visual.assets.importing = None;
                        cx.notify();
                    }
                    return;
                }
                studio.visual.assets.importing = None;
                let current = studio.native == Some(native) && current_foreground_identity() == Some(native.identity)
                    && visibility.request_revision.load(Ordering::Acquire) == visibility_revision
                    && !studio.rehosting && !studio.admission.is_fenced();
                if current {
                    match result {
                        Ok(Some(asset)) => {
                            let (width, height) = asset.dimensions();
                            let scale = (240.0 / f64::from(width)).min(160.0 / f64::from(height)).min(1.0);
                            let transform = VisualTransform { x: studio.visual.center.x, y: studio.visual.center.y,
                                width: f64::from(width) * scale, height: f64::from(height) * scale, rotation_degrees: 0.0 };
                            let result = studio.document.as_mut().unwrap().apply_visual_transaction(&[VisualOperation::AddImageReference {
                                asset, layer_id: DEFAULT_LAYER_ID, transform, style: VisualStyle::default(),
                            }]);
                            match result {
                                Ok(outcome) => {
                                    studio.visual.selected = outcome.created_objects.into_iter().collect();
                                    studio.message = None;
                                }
                                Err(error) => studio.message = Some(error.to_string()),
                            }
                        }
                        Err(error) => studio.message = Some(error),
                        Ok(None) => {}
                    }
                }
                studio.publish_viewer(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diagram::{VisualAssetId, decode_visual_asset_payload};

    #[::core::prelude::v1::test]
    fn document_reset_retains_in_flight_hydration_receipt() {
        let mut canvas = CanvasState::default();
        let receipt = (RenderDocumentIdentity::fresh(), 7, 4096);
        canvas.assets.loading = Some(receipt.clone());
        canvas.zoom = 2.0;
        canvas.reset_for_document();
        assert_eq!(canvas.assets.loading.as_ref(), Some(&receipt));
        assert_eq!(canvas.zoom, 1.0);
    }

    #[::core::prelude::v1::test]
    fn visual_image_import_rejects_replaced_owner_or_revision() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let token = Rc::new(());
        assert!(import_current(Some(&token), &token, &mount, &mount, &identity, &identity, Some(2), 2));
        assert!(!import_current(Some(&Rc::new(())), &token, &mount, &mount, &identity, &identity, Some(2), 2));
        assert!(!import_current(Some(&token), &token, &mount, &mount, &identity, &identity, Some(3), 2));
        assert!(!import_current(Some(&token), &token, &mount, &mount, &RenderDocumentIdentity::fresh(), &identity, Some(2), 2));
        let replacement = owner.attach();
        assert!(!import_current(Some(&token), &token, &replacement, &mount, &identity, &identity, Some(2), 2));
    }

    #[::core::prelude::v1::test]
    fn visual_image_intake_rejects_invalid_and_roundtrips() {
        let directory = tempfile::tempdir().unwrap();
        let invalid = directory.path().join("invalid.png");
        std::fs::write(&invalid, b"invalid").unwrap();
        assert!(prepare_visual_asset_file(&invalid, 4096).is_err());
        let path = directory.path().join("image.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([10, 20, 30, 255])).save(&path).unwrap();
        let prepared = prepare_visual_asset_file(&path, 4096).unwrap();
        assert_eq!(prepared.asset.dimensions(), (2, 3));
        let decoded = decode_visual_asset_payload(&prepared.asset, 4096).unwrap();
        assert_eq!(decoded.rgba, prepared.rgba);
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        let revision = document.visual_revision();
        assert!(prepare_visual_asset_file(&invalid, 4096).is_err());
        assert_eq!(document.visual_revision(), revision);
        document.apply_visual_transaction(&[VisualOperation::AddImageReference {
            asset: prepared.asset, layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(), style: VisualStyle::default(),
        }]).unwrap();
        let scene = document.visual_scene().unwrap().clone();
        let path = directory.path().join("document.mld");
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        reopened.request_open(path).unwrap();
        assert_eq!(reopened.visual_scene(), Some(&scene));
        assert!(document.undo().unwrap());
        assert!(document.redo().unwrap());
        assert_eq!(document.visual_scene(), Some(&scene));
    }

    #[::core::prelude::v1::test]
    fn visual_image_rotation_keys_and_extent_follow_transform() {
        let id = VisualAssetId::new("test-image").unwrap();
        let plain = VisualTransform { width: 100.0, height: 50.0, ..VisualTransform::default() };
        let rotated = VisualTransform { rotation_degrees: 90.0, ..plain };
        assert_ne!(image_key(&id, plain, 1.0), image_key(&id, rotated, 1.0));
        let (width, height) = image_extent(rotated);
        assert!((width - 50.0).abs() < 1e-8);
        assert!((height - 100.0).abs() < 1e-8);
        assert!(transformed_pixels(&[255, 0, 0, 255], 1, 1, rotated, 1.0, 1024).is_ok());
    }

    #[::core::prelude::v1::test]
    fn visual_image_opacity_and_demand_are_bounded() {
        let id = VisualAssetId::new("test-image").unwrap();
        let transform = VisualTransform::default();
        assert_ne!(image_key(&id, transform, 0.5), image_key(&id, transform, 1.0));
        let mut pixels = image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 128]));
        apply_opacity(&mut pixels, 0.5);
        assert_eq!(pixels.get_pixel(0, 0).0, [10, 20, 30, 64]);
        let count = multi_launcher::diagram::MAX_VISUAL_OBJECTS;
        let limit = pixel_limit_for_demand(count);
        let (width, height) = bounded_size(4096.0, 1024.0, limit);
        assert!(width as usize * height as usize <= limit);
        assert!(limit * count <= multi_launcher::diagram::MAX_VISUAL_ASSET_PIXELS);
    }
}
