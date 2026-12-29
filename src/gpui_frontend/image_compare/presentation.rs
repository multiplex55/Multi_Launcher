//! Presentation-only conversion of the engine's accepted RGBA pair and exact mask.
use super::*;
use multi_launcher::image_compare::{DifferenceClass, ImageInput, ImageInputId};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    A,
    B,
    Wipe,
    Difference,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Camera {
    pub(super) zoom: f32,
    pub(super) pan: (f32, f32),
}

impl Default for Camera {
    fn default() -> Self { Self { zoom: 1., pan: (0., 0.) } }
}

impl Camera {
    pub(super) fn zoom_to(&mut self, zoom: f32) {
        if zoom.is_finite() { self.zoom = zoom.clamp(0.1, 8.); }
    }
    pub(super) fn scroll(&mut self, delta: f32) {
        if delta.is_finite() { self.zoom_to(self.zoom * (1. + delta * 0.001)); }
    }
    pub(super) fn move_by(&mut self, delta: (f32, f32)) {
        let next = (self.pan.0 + delta.0, self.pan.1 + delta.1);
        if next.0.is_finite() && next.1.is_finite() { self.pan = next; }
    }
}

fn wipe_split(bounds: Bounds<Pixels>, fraction: f32) -> Pixels {
    let fraction = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.5 };
    bounds.origin.x + bounds.size.width * (1.0 - fraction)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PairKey {
    ids: (ImageInputId, ImageInputId),
    revisions: (u64, u64),
}

impl PairKey {
    pub(super) fn of(snapshot: &ImageCompareSnapshot) -> Option<Self> {
        let a = snapshot.input(ImageSide::A)?;
        let b = snapshot.input(ImageSide::B)?;
        let result = snapshot.comparison()?;
        let ids = (a.id(), b.id());
        let revisions = (a.revision(), b.revision());
        (result.input_ids() == ids && result.input_revisions() == revisions)
            .then_some(Self { ids, revisions })
    }
}

struct Layer {
    image: Arc<RenderImage>,
    dimensions: (u32, u32),
}

// All painted layers are owned together. The budget covers the live BGRA
// buffers and equal-sized GPU uploads through the last active paint.
pub(super) struct Frame {
    pub(super) key: PairKey,
    layers: [Layer; 3],
    pub(super) summary: String,
    retired: AtomicBool,
    _lease: ImageBudgetLease,
}

fn representation_bytes(layers: [(u32, u32); 3]) -> Result<usize, String> {
    let mut bytes = 0usize;
    for (width, height) in layers {
        // D3D11's maximum texture side, also enforced by the Windows GPUI atlas.
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(format!(
                "The {width} × {height} image exceeds the display texture limit."
            ));
        }
        bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(8))
            .and_then(|size| bytes.checked_add(size))
            .ok_or("The display representation is too large.")?;
    }
    Ok(bytes)
}

fn layer(
    dimensions: (u32, u32),
    ticket: &MountReceipt,
    mut pixel: impl FnMut(usize) -> [u8; 4],
) -> Result<Layer, String> {
    let (w, h) = dimensions;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(w as usize * h as usize * 4)
        .map_err(|e| e.to_string())?;
    for y in 0..h as usize {
        if !ticket.is_current() {
            return Err("Image Comparison closed.".into());
        }
        for x in 0..w as usize {
            let [r, g, b, a] = pixel(y * w as usize + x);
            pixels.extend_from_slice(&[b, g, r, a]);
        }
    }
    let bgra = image_025::RgbaImage::from_raw(w, h, pixels)
        .ok_or("Invalid comparison image dimensions.")?;
    Ok(Layer {
        image: Arc::new(RenderImage::new(vec![image_025::Frame::new(bgra)])),
        dimensions,
    })
}

fn source(input: &ImageInput, ticket: &MountReceipt) -> Result<Layer, String> {
    let bytes = input.pixels();
    let (width, height) = input.dimensions();
    if bytes.len() != width as usize * height as usize * 4 {
        return Err("Invalid comparison pixel buffer.".into());
    }
    layer((width, height), ticket, |i| {
        let offset = i * 4;
        [
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]
    })
}

fn color(class: DifferenceClass) -> [u8; 4] {
    match class {
        DifferenceClass::Equal => [80, 200, 110, 110],
        DifferenceClass::Changed => [240, 48, 220, 255],
        DifferenceClass::AOnly => [32, 185, 238, 255],
        DifferenceClass::BOnly => [255, 161, 32, 255],
        DifferenceClass::Neither => [0; 4],
    }
}

impl Frame {
    pub(super) fn reserve(
        session: &ImageCompareSession,
        snapshot: &ImageCompareSnapshot,
        retire_previous: impl FnOnce() -> bool,
    ) -> Result<ImageBudgetLease, String> {
        let (Some(a), Some(b), Some(result)) = (
            snapshot.input(ImageSide::A),
            snapshot.input(ImageSide::B),
            snapshot.comparison(),
        ) else {
            return Err("Both images are required.".into());
        };
        let bytes = representation_bytes([a.dimensions(), b.dimensions(), result.dimensions()])?;
        match session.reserve_retained_representation(bytes) {
            Ok(lease) => Ok(lease),
            Err(_) if retire_previous() => session
                .reserve_retained_representation(bytes)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(super) fn prepare(
        lease: ImageBudgetLease,
        snapshot: &ImageCompareSnapshot,
        key: PairKey,
        ticket: &MountReceipt,
    ) -> Result<Self, String> {
        let (Some(a), Some(b), Some(result)) = (
            snapshot.input(ImageSide::A),
            snapshot.input(ImageSide::B),
            snapshot.comparison(),
        ) else {
            return Err("Both images are required.".into());
        };
        let (width, height) = result.dimensions();
        let classes = result.classes();
        if classes.len() != width as usize * height as usize {
            return Err("The comparison mask is incomplete.".into());
        }
        let mut counts = [0usize; 5];
        let difference = layer(result.dimensions(), ticket, |i| {
            let class = classes[i];
            counts[class as usize] += 1;
            color(class)
        })?;
        let summary = format!(
            "Exact RGBA comparison · {} changed · {} A-only · {} B-only · {} neither",
            counts[DifferenceClass::Changed as usize],
            counts[DifferenceClass::AOnly as usize],
            counts[DifferenceClass::BOnly as usize],
            counts[DifferenceClass::Neither as usize]
        );
        Ok(Self {
            key,
            layers: [source(a, ticket)?, source(b, ticket)?, difference],
            summary,
            retired: AtomicBool::new(false),
            _lease: lease,
        })
    }

    pub(super) fn retire(self: Arc<Self>, window: Option<&mut Window>, app: &mut App) {
        if let Some(window) = window {
            self.retire_with(|image| app.drop_image(image, Some(&mut *window)));
        } else {
            // Restart and shutdown can run while the current Window is checked
            // out of App.windows. Revoke stale paints now, then hold the frame
            // and its lease until GPUI has put the window back for eviction.
            self.retire_with(|image| {
                let frame = self.clone();
                app.defer(move |app| {
                    app.drop_image(image, None);
                    drop(frame);
                });
            });
        }
    }

    /// Transfer the retained CPU-backed frame without leaving its old native
    /// window's texture cache alive. The destination can upload the same images.
    pub(super) fn evict_cached_images(&self, app: &mut App) {
        for layer in &self.layers {
            let image = layer.image.clone();
            app.defer(move |app| app.drop_image(image, None));
        }
    }

    fn retire_with(&self, mut evict: impl FnMut(Arc<RenderImage>)) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        for layer in &self.layers {
            evict(layer.image.clone());
        }
    }
}

fn aligned_bounds(
    viewport: Bounds<Pixels>,
    canvas: (u32, u32),
    image: (u32, u32),
    camera: Camera,
) -> Bounds<Pixels> {
    let scale = (viewport.size.width.as_f32() / canvas.0.max(1) as f32)
        .min(viewport.size.height.as_f32() / canvas.1.max(1) as f32) * camera.zoom;
    let origin = point(
        viewport.origin.x + (viewport.size.width - px(scale * canvas.0 as f32)) * 0.5 + px(camera.pan.0),
        viewport.origin.y + (viewport.size.height - px(scale * canvas.1 as f32)) * 0.5 + px(camera.pan.1),
    );
    Bounds::new(
        origin,
        size(px(scale * image.0 as f32), px(scale * image.1 as f32)),
    )
}

fn checkerboard(bounds: Bounds<Pixels>, window: &mut Window) {
    window.paint_quad(fill(bounds, rgb(0x303030)));
    let cell = 14.;
    let cols = (bounds.size.width.as_f32() / cell).ceil() as usize;
    let rows = (bounds.size.height.as_f32() / cell).ceil() as usize;
    for y in 0..rows {
        for x in (y % 2..cols).step_by(2) {
            let origin = bounds.origin + point(px(x as f32 * cell), px(y as f32 * cell));
            let tile = Bounds::new(origin, size(px(cell), px(cell))).intersect(&bounds);
            window.paint_quad(fill(tile, rgb(0x484848)));
        }
    }
}

pub(super) fn viewport(
    frame: Option<std::sync::Weak<Frame>>,
    mode: Mode,
    wipe: f32,
    camera: Camera,
    owner: WeakEntity<CompareView>,
    cx: &mut Context<CompareView>,
) -> impl IntoElement {
    let empty = frame.is_none();
    let key = frame.as_ref().and_then(std::sync::Weak::upgrade).map(|frame| frame.key);
    let paint = canvas(
        |_, _, _| (),
        move |bounds, _, window, app| {
            checkerboard(bounds, window);
            // GPUI serializes paint and replacement on the same window.
            // Queued, unpainted canvases cannot pin a retired allocation or
            // re-upload it. An active paint holds the lease until it returns.
            let Some(frame) = frame
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
                .filter(|frame| !frame.retired.load(Ordering::Acquire))
            else {
                return;
            };
            // Capture-phase listeners continue the pan outside the viewport.
            let move_owner = owner.clone();
            let move_key = frame.key;
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = move_owner.update(app, |view, cx| {
                        if view.pan.as_ref().is_some_and(|pan| pan.key == move_key) {
                            view.update_pan(Some(move_key), event.position, event.pressed_button, window, cx);
                        }
                    });
                }
            });
            let up_owner = owner.clone();
            let up_key = frame.key;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, app| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = up_owner.update(app, |view, cx| view.end_pan(Some(up_key), cx));
                }
            });
            let layer = &frame.layers[match mode {
                Mode::A => 0,
                Mode::B => 1,
                Mode::Wipe => 1,
                Mode::Difference => 2,
            }];
            if mode == Mode::Wipe {
                let canvas = frame.layers[2].dimensions;
                let display = aligned_bounds(bounds, canvas, canvas, camera);
                let split = wipe_split(display, wipe);
                for (index, clip) in [
                    (0, Bounds::new(display.origin, size(split - display.origin.x, display.size.height))),
                    (1, Bounds::new(point(split, display.origin.y), size(display.right() - split, display.size.height))),
                ] {
                    if clip.size.width <= px(0.) { continue; }
                    let layer = &frame.layers[index];
                    let image_bounds = aligned_bounds(bounds, frame.layers[2].dimensions, layer.dimensions, camera);
                    let clip = clip.intersect(&bounds);
                    if clip.size.width > px(0.) && clip.size.height > px(0.) {
                        let _ = window.paint_image(clip, image_bounds, Corners::default(), layer.image.clone(), 0, false);
                    }
                }
                if wipe > 0. && wipe < 1. {
                    let divider = Bounds::new(point(split, display.origin.y), size(px(1.), display.size.height)).intersect(&bounds);
                    if divider.size.width > px(0.) && divider.size.height > px(0.) {
                        window.paint_quad(fill(divider, rgb(0xffffff)));
                    }
                }
                return;
            }
            let image_bounds = aligned_bounds(bounds, frame.layers[2].dimensions, layer.dimensions, camera);
            if let Err(error) = window.paint_image(
                bounds,
                image_bounds,
                Corners::default(),
                layer.image.clone(),
                0,
                false,
            ) {
                let key = frame.key;
                let owner = owner.clone();
                window.defer(app, move |_, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.frame.as_ref().is_some_and(|frame| frame.key == key)
                            && view.notice.is_none()
                        {
                            view.notice = Some(format!("Could not display this image: {error}"));
                            cx.notify();
                        }
                    });
                });
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .id("image-compare-canvas")
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .overflow_hidden()
        .child(paint)
        .on_scroll(cx.listener(move |view, event: &gpui::ScrollEvent, window, cx| {
            if key.is_some() && view.frame_current(key) && view.current(window, cx) {
                let delta = event.delta.pixel_delta(window.line_height()).y.as_f32();
                view.camera.scroll(delta);
                view.sync_zoom(window, cx);
                cx.notify();
                cx.stop_propagation();
            }
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
            if key.is_some() && view.frame_current(key) && view.current(window, cx) {
                view.start_pan(key.unwrap(), event.position, window, cx);
            }
        }))
        .when(empty, |area| {
            area.child(
                Label::new("Open one image for A and one for B")
                    .id("image-compare-empty")
                    .text_size(px(19.))
                    .text_color(rgb(0xffffff)),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{
        Bounds, Camera, Frame, ImageCompareSession, ImageLoadStatus, ImageSide, MountOwner, PairKey,
        aligned_bounds, point, px, representation_bytes, size,
    };
    use std::{
        sync::{Arc, mpsc::sync_channel},
        time::Duration,
    };

    #[::core::prelude::v1::test]
    fn camera_fits_aligns_and_clips_each_aspect_ratio() {
        for (w, h) in [(400., 200.), (200., 400.), (300., 300.)] {
            let viewport = Bounds::new(point(px(12.), px(25.)), size(px(w), px(h)));
            let canvas = (80, 40);
            let fit = aligned_bounds(viewport, canvas, canvas, super::Camera::default());
            assert!(fit.size.width <= viewport.size.width && fit.size.height <= viewport.size.height);
            let camera = super::Camera { zoom: 2., pan: (17., -9.) };
            let full = aligned_bounds(viewport, canvas, canvas, camera);
            let smaller = aligned_bounds(viewport, canvas, (20, 10), camera);
            assert_eq!(full.origin, smaller.origin);
            assert_eq!(full.size.width, smaller.size.width * 4.);
            assert_eq!(full.origin.x, fit.origin.x - fit.size.width * 0.5 + px(17.));
            let split = super::wipe_split(full, 0.25);
            assert_eq!(split, full.origin.x + full.size.width * 0.75);
            let clipped = full.intersect(&viewport);
            assert!(clipped.size.width <= viewport.size.width && clipped.size.height <= viewport.size.height);
        }
    }

    #[::core::prelude::v1::test]
    fn camera_clamps_wheel_and_rejects_invalid_gestures() {
        let mut camera = super::Camera::default();
        camera.scroll(1000.);
        assert_eq!(camera.zoom, 2.);
        camera.zoom_to(100.);
        assert_eq!(camera.zoom, 8.);
        camera.zoom_to(-1.);
        assert_eq!(camera.zoom, 0.1);
        camera.zoom_to(f32::NAN);
        camera.move_by((f32::INFINITY, 2.));
        assert_eq!(camera.pan, (0., 0.));
        camera.move_by((12., -3.));
        assert_eq!(camera.pan, (12., -3.));
        camera = super::Camera::default();
        assert_eq!(camera.zoom, 1.);
        assert_eq!(camera.pan, (0., 0.));
    }

    #[test]
    fn wipe_split_preserves_stock_endpoints_and_midpoint() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(50.)));
        assert_eq!(super::wipe_split(bounds, 0.), px(110.));
        assert_eq!(super::wipe_split(bounds, super::super::wipe_endpoint(super::ImageSide::A)), px(110.));
        assert_eq!(super::wipe_split(bounds, super::super::wipe_endpoint(super::ImageSide::B)), px(10.));
        assert_eq!(super::wipe_split(bounds, 0.5), px(60.));
        assert_eq!(super::wipe_split(bounds, 1.), px(10.));
        assert_eq!(super::wipe_split(bounds, -1.), px(110.));
    }

    #[test]
    fn exact_png_pair_survives_failed_replacement_and_retires_after_last_paint() {
        let dir = tempfile::tempdir().unwrap();
        let path_a = dir.path().join("a.png");
        let path_b = dir.path().join("b.png");
        let fill = image::Rgba([25u8, 102, 253, 255]);
        image::RgbaImage::from_pixel(32, 24, fill)
            .save(&path_a)
            .unwrap();
        let mut b = image::RgbaImage::from_pixel(36, 26, fill);
        b.put_pixel(4, 5, image::Rgba([20, 100, 210, 255]));
        b.save(&path_b).unwrap();
        let (tx, rx) = sync_channel(1);
        let session = ImageCompareSession::with_wake(Arc::new(move || {
            let _ = tx.try_send(());
        }));
        session.replace_file(ImageSide::A, path_a).unwrap();
        session.replace_file(ImageSide::B, path_b).unwrap();
        let (snapshot, key) = loop {
            let snapshot = session.snapshot();
            if let Some(key) = PairKey::of(&snapshot) {
                break (snapshot, key);
            }
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        };
        let mount = MountOwner::default().attach();
        let lease = Frame::reserve(&session, &snapshot, || panic!("no previous frame")).unwrap();
        let frame = Arc::new(Frame::prepare(lease, &snapshot, key, &mount).unwrap());
        assert_eq!(
            frame.summary,
            "Exact RGBA comparison · 1 changed · 0 A-only · 168 B-only · 0 neither"
        );
        assert_eq!(
            &frame.layers[0].image.as_bytes(0).unwrap()[..4],
            &[253, 102, 25, 255]
        );
        let diff = frame.layers[2].image.as_bytes(0).unwrap();
        let p = (5 * 36 + 4) * 4;
        assert_eq!(&diff[p..p + 4], &[220, 48, 240, 255]);
        assert_eq!(&diff[32 * 4..33 * 4], &[32, 161, 255, 255]);
        session
            .replace_file(ImageSide::A, dir.path().join("missing.png"))
            .unwrap();
        loop {
            let replacement = session.snapshot();
            assert!(PairKey::of(&replacement) == Some(key));
            if matches!(
                replacement.status(ImageSide::A),
                ImageLoadStatus::Failed { .. }
            ) {
                break;
            }
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        session.close();
        assert!(session.snapshot().is_closed());
        let paint = frame.clone();
        let retained = Arc::downgrade(&frame);
        let mut count = 0;
        frame.retire_with(|_| count += 1);
        frame.retire_with(|_| count += 1);
        assert_eq!(count, 3);
        drop(frame);
        assert!(retained.upgrade().is_some());
        drop(paint);
        assert!(retained.upgrade().is_none());
    }

    #[test]
    fn accepted_replacement_reclaims_the_old_upload_only_on_budget_pressure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replacement.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([5u8, 6, 7, 255]))
            .save(&path)
            .unwrap();
        let (tx, rx) = sync_channel(1);
        let session = ImageCompareSession::with_wake(Arc::new(move || {
            let _ = tx.try_send(());
        }));
        let wait_for_pair = |previous: Option<PairKey>| loop {
            let snapshot = session.snapshot();
            if let Some(key) = PairKey::of(&snapshot)
                && Some(key) != previous
            {
                break (snapshot, key);
            }
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        };
        session.replace_file(ImageSide::A, path.clone()).unwrap();
        session.replace_file(ImageSide::B, path.clone()).unwrap();
        let (snapshot, key) = wait_for_pair(None);
        let ticket = MountOwner::default().attach();
        let lease = Frame::reserve(&session, &snapshot, || false).unwrap();
        let old = Arc::new(Frame::prepare(lease, &snapshot, key, &ticket).unwrap());
        let queued = Arc::downgrade(&old);
        drop(snapshot);
        session.replace_file(ImageSide::B, path).unwrap();
        let (replacement, next) = wait_for_pair(Some(key));
        // This accounting-only charge leaves 40 KiB for a 9 KiB canonical
        // pair and one 24 KiB frame. No large fixture or allocation is needed.
        let _pressure = session
            .reserve_retained_representation(512 * 1024 * 1024 - 40 * 1024)
            .unwrap();
        assert!(Frame::reserve(&session, &replacement, || false).is_err());
        let mut evictions = 0;
        let lease = Frame::reserve(&session, &replacement, || {
            old.retire_with(|_| evictions += 1);
            drop(old);
            true
        })
        .unwrap();
        assert!(queued.upgrade().is_none());
        assert_eq!(evictions, 3);
        let current = Frame::prepare(lease, &replacement, next, &ticket).unwrap();
        assert!(current.key == next);
        session.close();
    }

    #[test]
    fn source_layers_share_the_canvas_origin_and_limit_their_uploads() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(260.)));
        let a = aligned_bounds(viewport, (36, 26), (32, 24), Camera::default());
        let b = aligned_bounds(viewport, (36, 26), (36, 26), Camera::default());
        assert_eq!(a.origin, b.origin);
        assert_eq!(a.origin, point(px(20.), px(0.)));
        assert_eq!(a.size, size(px(320.), px(240.)));
        assert_eq!(
            representation_bytes([(32, 24), (36, 26), (36, 26)]).unwrap(),
            (32 * 24 + 2 * 36 * 26) * 8
        );
        assert!(representation_bytes([(16385, 1); 3]).is_err());
    }
}
