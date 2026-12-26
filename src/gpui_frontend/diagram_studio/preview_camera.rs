use super::*;
use multi_launcher::diagram::{CanvasMapping, DiagramScene, MAX_EXPORT_SIDE, ScenePoint, SceneRect, render_structural_mermaid_view};

const MIN_ZOOM: f64 = 0.025;
const MAX_ZOOM: f64 = 8.;
const ZOOM_STEP: f64 = 1.2;
const KEY_PAN: f64 = 64.;

#[derive(Clone, Copy, PartialEq)]
struct CameraPose {
    center: ScenePoint,
    zoom: f64,
    fit_next: bool,
}

impl Default for CameraPose {
    fn default() -> Self { Self { center: ScenePoint::default(), zoom: 1., fit_next: true } }
}

#[derive(Clone, Copy)]
enum CameraAction {
    Zoom(f64),
    Pan(f64, f64),
    Fit,
    Actual,
    Reset,
}

impl CameraPose {
    fn change(&mut self, action: CameraAction) {
        self.fit_next = false;
        match action {
            CameraAction::Zoom(factor) => self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM),
            CameraAction::Pan(x, y) => {
                self.center.x += x / self.zoom;
                self.center.y += y / self.zoom;
            }
            CameraAction::Fit => self.fit_next = true,
            CameraAction::Actual => self.zoom = 1.,
            CameraAction::Reset => *self = Self { fit_next: false, ..Self::default() },
        }
    }

    fn fit(&mut self, bounds: Option<SceneRect>, viewport: gpui::Bounds<Pixels>) {
        if !self.fit_next { return; }
        if let Some(bounds) = bounds {
            self.center = bounds.center();
            self.zoom = ((f64::from(viewport.size.width.as_f32()) - 48.) / bounds.width().max(1.))
                .min((f64::from(viewport.size.height.as_f32()) - 48.) / bounds.height().max(1.))
                .clamp(MIN_ZOOM, MAX_ZOOM);
        } else {
            self.center = ScenePoint::default();
            self.zoom = 1.;
        }
        self.fit_next = false;
    }
}

#[derive(Clone, PartialEq)]
struct CameraKey {
    source: PreviewKey,
    lifecycle: u64,
    mount: u64,
    viewport: gpui::Bounds<Pixels>,
    center: ScenePoint,
    zoom: f64,
}

struct CameraRequest {
    key: CameraKey,
    scene: Arc<DiagramScene>,
}

impl CameraRequest {
    fn render(&self) -> Result<preview::Frame, String> {
        let width = f64::from(self.key.viewport.size.width.as_f32());
        let height = f64::from(self.key.viewport.size.height.as_f32());
        let limit = f64::from(MAX_EXPORT_SIDE);
        let scale = (limit / width.max(height)).min(1.);
        let size = RasterSize::new((width * scale).ceil().clamp(1., limit) as u32, (height * scale).ceil().clamp(1., limit) as u32)
            .map_err(|error| error.to_string())?;
        let (_, raster) = render_structural_mermaid_view(&self.scene, size, self.key.center, self.key.zoom * scale)
            .map_err(|error| error.to_string())?;
        preview::display_raster(&raster)
    }
}

#[derive(Clone)]
struct NavigationReceipt {
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    host: WindowId,
    source: PreviewKey,
    lifecycle: u64,
}

impl NavigationReceipt {
    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.native == self.native
            && studio.host.window_id() == self.host && window.window_handle().window_id() == self.host
            && studio.mode != ViewMode::Source && !studio.busy() && !studio.pending()
            && !window.has_active_prompt() && studio.input_owner_current(window, cx)
            && studio.preview.lifecycle() == self.lifecycle
            && studio.preview.structural_view().is_some_and(|(key, _, _, _)| *key == self.source)
    }
}

struct MiddlePan {
    viewport: gpui::Bounds<Pixels>,
    source: PreviewKey,
    lifecycle: u64,
    mount: u64,
    press: gpui::Point<Pixels>,
    initial: CameraPose,
    _activation: Subscription,
}

fn pan_from_press(initial: CameraPose, press: gpui::Point<Pixels>, now: gpui::Point<Pixels>) -> CameraPose {
    let mut pose = initial;
    if now != press {
        pose.change(CameraAction::Pan(f64::from((press.x - now.x).as_f32()), f64::from((press.y - now.y).as_f32())));
    }
    pose
}

#[derive(Default)]
pub(super) struct EditorCamera {
    pose: CameraPose,
    fit_revision: Option<u64>,
    measure_nonce: Rc<Cell<u64>>,
    viewport: Option<gpui::Bounds<Pixels>>,
    wanted: Option<CameraKey>,
    active: Option<CameraKey>,
    pending: Option<CameraRequest>,
    ready: Option<(CameraKey, preview::Frame)>,
    pan: Option<MiddlePan>,
}

impl EditorCamera {
    pub(super) fn retire_viewport(&mut self) {
        self.measure_nonce.set(self.measure_nonce.get().wrapping_add(1));
        self.viewport = None;
        self.wanted = None;
        self.pending = None;
        self.ready = None;
        self.pan = None;
    }

    pub(super) fn replace_document(&mut self) {
        self.retire_viewport();
        self.pose = CameraPose::default();
        self.fit_revision = None;
    }

    pub(super) fn request_fit_for_revision(&mut self, revision: u64) {
        self.pan = None;
        self.pose.change(CameraAction::Fit);
        self.fit_revision = Some(revision);
    }

    pub(super) fn placement_center(&self) -> Option<ScenePoint> {
        (!self.pose.fit_next).then_some(self.pose.center)
    }

    fn request(&mut self, source: &PreviewKey, lifecycle: u64, scene: Arc<DiagramScene>, mount: u64) {
        let Some(viewport) = self.viewport else { return; };
        if viewport.size.width <= px(0.) || viewport.size.height <= px(0.) {
            self.wanted = None;
            self.pending = None;
            return;
        }
        if self.pan.as_ref().is_some_and(|pan| pan.source != *source || pan.mount != mount || pan.lifecycle != lifecycle) {
            self.pan = None;
        }
        if self.fit_revision.is_none_or(|revision| source.render.accepted_revision >= revision) {
            self.pose.fit(scene.bounds, viewport);
            self.fit_revision = None;
        }
        let key = CameraKey { source: source.clone(), lifecycle, mount, viewport, center: self.pose.center, zoom: self.pose.zoom };
        if self.wanted.as_ref() != Some(&key) {
            self.wanted = Some(key.clone());
            self.pending = Some(CameraRequest { key, scene });
        }
    }

    fn start(&mut self) -> Option<CameraRequest> {
        if self.active.is_some() { return None; }
        let request = self.pending.take()?;
        self.active = Some(request.key.clone());
        Some(request)
    }

    fn complete(&mut self, key: CameraKey, result: Result<preview::Frame, String>, owner_current: bool) {
        if self.active.as_ref() != Some(&key) { return; }
        self.active = None;
        if owner_current && self.wanted.as_ref() == Some(&key)
            && let Ok(frame) = result
        {
            self.ready = Some((key, frame));
        }
    }
}

impl DiagramStudio {
    pub(super) fn refresh_editor_camera(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.mode == ViewMode::Source {
            self.editor_camera.retire_viewport();
            return;
        }
        let Some((key, _, scene, _)) = self.preview.structural_view() else {
            self.editor_camera.retire_viewport();
            return;
        };
        self.editor_camera.request(key, self.preview.lifecycle(), scene.clone(), self.mount.generation());
        let Some(request) = self.editor_camera.start() else { return; };
        let mount = self.mount.clone();
        let task = cx.background_executor().spawn(async move {
            let image = request.render();
            (request.key, image)
        });
        cx.spawn(async move |owner, cx| {
            let (key, image) = task.await;
            let _ = owner.update(cx, |studio, cx| {
                let current = studio.open && mount.is_current() && studio.mount.matches(&mount)
                    && studio.mode != ViewMode::Source && studio.preview.lifecycle() == key.lifecycle
                    && studio.preview.structural_view().is_some_and(|(source, _, _, _)| *source == key.source);
                studio.editor_camera.complete(key, image, current);
                studio.refresh_editor_camera(cx);
                cx.notify();
            });
        }).detach();
    }

    fn structural_navigation_receipt(&self, source: &PreviewKey) -> NavigationReceipt {
        NavigationReceipt { mount: self.mount.clone(), native: self.native, host: self.host.window_id(),
            source: source.clone(), lifecycle: self.preview.lifecycle() }
    }

    fn change_editor_camera(&mut self, action: CameraAction, cx: &mut Context<Self>) {
        self.editor_camera.pan = None;
        self.editor_camera.fit_revision = None;
        self.editor_camera.pose.change(action);
        self.refresh_editor_camera(cx);
        cx.notify();
    }

    pub(super) fn editor_camera_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.preview_focus.is_focused(window) || self.mode == ViewMode::Source { return false; }
        if event.keystroke.key == "escape" && self.editor_camera.pan.take().is_some() {
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let modifiers = event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") { modifiers.platform && !modifiers.control } else { modifiers.control && !modifiers.platform };
        if !primary || modifiers.alt || modifiers.function { return false; }
        let action = match event.keystroke.key.as_str() {
            "left" if !modifiers.shift => CameraAction::Pan(-KEY_PAN, 0.),
            "right" if !modifiers.shift => CameraAction::Pan(KEY_PAN, 0.),
            "up" if !modifiers.shift => CameraAction::Pan(0., -KEY_PAN),
            "down" if !modifiers.shift => CameraAction::Pan(0., KEY_PAN),
            "+" | "=" | "plus" | "equals" => CameraAction::Zoom(ZOOM_STEP),
            "-" | "minus" if !modifiers.shift => CameraAction::Zoom(1. / ZOOM_STEP),
            _ => return false,
        };
        let Some((key, _, _, _)) = self.preview.structural_view() else { return false; };
        let receipt = self.structural_navigation_receipt(key);
        if !receipt.current(self, window, cx) { return false; }
        self.change_editor_camera(action, cx);
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(super) fn structural_editor_preview(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let (source, fallback, scene, base_mapping) = self.preview.structural_view()?;
        let receipt = self.structural_navigation_receipt(source);
        let display = fallback.image.clone();
        let pose = self.editor_camera.pose;
        let ready = self.editor_camera.ready.as_ref().filter(|(key, _)| {
            self.editor_camera.wanted.as_ref() == Some(key) && key.lifecycle == receipt.lifecycle
        })
            .map(|(key, frame)| (key.viewport, frame.image.clone()));
        let owner = cx.weak_entity();
        let measure_nonce = self.editor_camera.measure_nonce.clone();
        let paint_receipt = receipt.clone();
        let painted = Rc::new(Cell::new(None));
        let paint_clip = painted.clone();
        let width = f64::from(fallback.width);
        let height = f64::from(fallback.height);
        let world_bounds = scene.bounds;
        let fit_ready = self.editor_camera.fit_revision.is_none_or(|revision| source.render.accepted_revision >= revision);
        let background = gpui::rgb(u32::from_be_bytes([0, scene.colors.background.0[0], scene.colors.background.0[1], scene.colors.background.0[2]]));
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let clip = bounds.intersect(&window.content_mask().bounds);
            paint_clip.set(Some(clip));
            let measure_owner = owner.clone();
            let measure_receipt = paint_receipt.clone();
            let nonce = measure_nonce.get().wrapping_add(1);
            measure_nonce.set(nonce);
            window.defer(app, move |window, app| {
                let _ = measure_owner.update(app, |studio, cx| {
                    if studio.editor_camera.measure_nonce.get() == nonce && studio.mount.matches(&measure_receipt.mount)
                        && studio.host.window_id() == measure_receipt.host
                        && window.window_handle().window_id() == measure_receipt.host && studio.mode != ViewMode::Source
                        && studio.preview.lifecycle() == measure_receipt.lifecycle
                        && studio.preview.structural_view().is_some_and(|(source, _, _, _)| *source == measure_receipt.source)
                        && studio.editor_camera.viewport != Some(clip)
                    {
                        studio.editor_camera.pan = None;
                        studio.editor_camera.viewport = Some(clip);
                        studio.refresh_editor_camera(cx);
                        cx.notify();
                    }
                });
            });
            let move_owner = owner.clone();
            let move_receipt = paint_receipt.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, app| {
                if phase != gpui::DispatchPhase::Capture { return; }
                let _ = move_owner.update(app, |studio, cx| studio.update_editor_pan(&move_receipt, clip, event.position,
                    event.pressed_button != Some(MouseButton::Middle), false, window, cx));
            });
            let up_owner = owner.clone();
            let up_receipt = paint_receipt.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Middle {
                    let _ = up_owner.update(app, |studio, cx| studio.update_editor_pan(&up_receipt, clip, event.position, false, true, window, cx));
                }
            });
            let exit_owner = owner.clone();
            let exit_receipt = paint_receipt.clone();
            window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = exit_owner.update(app, |studio, cx| studio.update_editor_pan(&exit_receipt, clip, gpui::point(px(0.), px(0.)), true, false, window, cx));
                }
            });
            if let Some((viewport, image)) = &ready && *viewport == clip {
                let _ = window.paint_image(clip, clip, gpui::Corners::default(), image.clone(), 0, false);
            } else {
                window.paint_quad(gpui::fill(clip, background));
                let mut display_pose = pose;
                if fit_ready { display_pose.fit(world_bounds, clip); }
                let image_bounds = fallback_image_bounds(base_mapping, display_pose, clip, width, height);
                let _ = window.paint_image(clip, image_bounds, gpui::Corners::default(), display.clone(), 0, false);
            }
        }).w_full().h_full();
        let pan_receipt = receipt.clone();
        let focus_receipt = receipt.clone();
        let scroll_receipt = receipt.clone();
        let scroll_clip = painted.clone();
        let mut controls = div().flex().flex_wrap().gap_1();
        for (id, label, action) in [
            ("diagram-structural-zoom-out", "−", CameraAction::Zoom(1. / ZOOM_STEP)),
            ("diagram-structural-zoom-in", "+", CameraAction::Zoom(ZOOM_STEP)),
            ("diagram-structural-fit", "Fit", CameraAction::Fit),
            ("diagram-structural-actual", "100%", CameraAction::Actual),
            ("diagram-structural-reset", "Reset view", CameraAction::Reset),
        ] {
            let receipt = receipt.clone();
            controls = controls.child(Button::new(id).label(label).disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
                if receipt.current(studio, window, cx) { studio.change_editor_camera(action, cx); }
            })));
        }
        controls = controls.child(Label::new(format!("{:.0}%", pose.zoom * 100.)));
        Some(div().flex().flex_col().flex_1().min_h_0().child(controls).child(
            div().id("diagram-structural-preview").aria_label("Mermaid canvas").flex_1().min_h_0().min_w_0().child(canvas)
                .on_mouse_down(MouseButton::Left, cx.listener(move |studio, _, window, cx| {
                    if focus_receipt.current(studio, window, cx) { studio.preview_focus.focus(window, cx); }
                }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                    let Some(clip) = painted.get().filter(|clip| clip.contains(&event.position)) else { return; };
                    if !pan_receipt.current(studio, window, cx) || studio.editor_camera.viewport != Some(clip)
                        || studio.editor_camera.pan.is_some()
                    { return; }
                    let mount = pan_receipt.mount.generation();
                    let lifecycle = pan_receipt.lifecycle;
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.editor_camera.pan.as_ref().is_some_and(|pan| pan.mount == mount && pan.lifecycle == lifecycle) {
                            studio.editor_camera.pan = None;
                            cx.notify();
                        }
                    });
                    studio.editor_camera.pan = Some(MiddlePan {
                        viewport: clip, source: pan_receipt.source.clone(), lifecycle, mount, press: event.position,
                        initial: studio.editor_camera.pose, _activation: activation,
                    });
                    studio.preview_focus.focus(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .on_scroll(cx.listener(move |studio, event: &gpui::ScrollEvent, window, cx| {
                    let delta = f64::from(event.delta.pixel_delta(window.line_height()).y.as_f32());
                    if delta.is_finite() && delta.abs() > 0.01
                        && scroll_clip.get().is_some_and(|clip| clip.contains(&event.position) && studio.editor_camera.viewport == Some(clip))
                        && scroll_receipt.current(studio, window, cx)
                    {
                        studio.change_editor_camera(CameraAction::Zoom((delta * 0.001).exp()), cx);
                        cx.stop_propagation();
                    }
                }))
        ))
    }

    fn update_editor_pan(&mut self, receipt: &NavigationReceipt, clip: gpui::Bounds<Pixels>, cursor: gpui::Point<Pixels>,
        cancel: bool, release: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(pan) = self.editor_camera.pan.as_ref() else { return; };
        if pan.mount != receipt.mount.generation() || pan.source != receipt.source || pan.lifecycle != receipt.lifecycle || pan.viewport != clip { return; }
        if cancel || self.editor_camera.viewport != Some(clip) || !receipt.current(self, window, cx) {
            self.editor_camera.pan = None;
            cx.notify();
            return;
        }
        let next = pan_from_press(pan.initial, pan.press, cursor);
        if release { self.editor_camera.pan = None; }
        if next != self.editor_camera.pose {
            self.editor_camera.fit_revision = None;
            self.editor_camera.pose = next;
            self.refresh_editor_camera(cx);
            cx.notify();
        }
    }
}

fn fallback_image_bounds(base: CanvasMapping, pose: CameraPose, clip: gpui::Bounds<Pixels>, width: f64, height: f64) -> gpui::Bounds<Pixels> {
    let world_origin = base.screen_to_world(ScenePoint::default());
    let origin = gpui::point(
        clip.origin.x + px(clip.size.width.as_f32() * 0.5 + ((world_origin.x - pose.center.x) * pose.zoom) as f32),
        clip.origin.y + px(clip.size.height.as_f32() * 0.5 + ((world_origin.y - pose.center.y) * pose.zoom) as f32),
    );
    let ratio = pose.zoom / base.zoom;
    gpui::Bounds { origin, size: gpui::size(px((width * ratio) as f32), px((height * ratio) as f32)) }
}

#[cfg(test)]
mod tests {
    use super::{CameraAction, CameraPose, EditorCamera, PreviewKey, fallback_image_bounds, pan_from_press, gpui, px};
    use multi_launcher::diagram::{
        CanvasMapping, RasterSize, RenderDocumentIdentity, RenderKey, RenderOptions, SceneMetrics, ScenePoint,
        SceneRect, build_scene, parse_mermaid, render_structural_mermaid_view,
    };
    use std::sync::Arc;

    #[test]
    fn structural_editor_camera_fit_actual_reset_and_anchored_pan_use_world_units() {
        let clip = gpui::Bounds::from_corners(gpui::point(px(30.), px(40.)), gpui::point(px(278.), px(188.)));
        let bounds = SceneRect { min: ScenePoint { x: 200., y: 400. }, max: ScenePoint { x: 400., y: 500. } };
        let mut pose = CameraPose::default();
        pose.fit(Some(bounds), clip);
        assert_eq!(pose.center, ScenePoint { x: 300., y: 450. });
        assert_eq!(pose.zoom, 1.);
        pose.change(CameraAction::Zoom(2.));
        let press = gpui::point(px(10.), px(20.));
        let moved = pan_from_press(pose, press, gpui::point(px(42.), px(8.)));
        assert_eq!(moved.center, ScenePoint { x: 284., y: 456. });
        let final_pose = pan_from_press(pose, press, gpui::point(px(50.), px(0.)));
        assert_eq!(final_pose.center, ScenePoint { x: 280., y: 460. });
        let mut actual = final_pose;
        actual.change(CameraAction::Actual);
        assert_eq!(actual.center, final_pose.center);
        assert_eq!(actual.zoom, 1.);
        let canonical = CanvasMapping { viewport: bounds, clip: bounds, center: pose.center, zoom: 0.5 };
        assert_eq!(fallback_image_bounds(canonical, actual, clip, 80., 40.).size, gpui::size(px(160.), px(80.)));
        actual.change(CameraAction::Zoom(f64::MAX));
        assert_eq!(actual.zoom, super::MAX_ZOOM);
        actual.change(CameraAction::Reset);
        assert_eq!(actual.center, ScenePoint::default());
        assert_eq!(actual.zoom, 1.);
        assert!(!actual.fit_next);
    }

    #[test]
    fn structural_editor_camera_keeps_latest_view_and_independent_raster_mapping() {
        let graph = parse_mermaid("flowchart TD\nA --> B\n").unwrap();
        let scene = Arc::new(build_scene(&graph, SceneMetrics::default()).unwrap());
        let identity = RenderDocumentIdentity::fresh();
        let key = PreviewKey { render: RenderKey::new(identity, 1, RenderOptions::default()), size: RasterSize::new(960, 720).unwrap() };
        let clip = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(320.), px(240.)));
        let mut camera = EditorCamera { viewport: Some(clip), ..EditorCamera::default() };
        camera.request(&key, 1, scene.clone(), 1);
        let first = camera.start().unwrap();
        camera.pose.change(CameraAction::Pan(64., 0.));
        camera.request(&key, 1, scene.clone(), 1);
        camera.pose.change(CameraAction::Actual);
        camera.request(&key, 1, scene.clone(), 1);
        assert!(camera.start().is_none());
        camera.complete(first.key, Err("superseded".into()), true);
        let latest = camera.start().unwrap();
        assert_eq!(latest.key.center, camera.pose.center);
        assert_eq!(latest.key.zoom, 1.);
        let viewport = camera.viewport;
        let pose = camera.pose;
        camera.retire_viewport();
        assert!(camera.viewport.is_none());
        assert_eq!(camera.placement_center(), Some(pose.center));
        camera.viewport = viewport;
        camera.request(&key, 2, scene.clone(), 2);
        assert_eq!(camera.wanted.as_ref().unwrap().mount, 2);

        let size = RasterSize::new(320, 240).unwrap();
        let (map, image) = render_structural_mermaid_view(&scene, size, ScenePoint::default(), 1.).unwrap();
        assert_eq!((image.width, image.height), (320, 240));
        let a = map.world_to_screen(ScenePoint { x: 30., y: 40. });
        let b = map.world_to_screen(ScenePoint { x: 31., y: 41. });
        assert_eq!((b.x - a.x, b.y - a.y), (1., 1.));
    }

    #[test]
    fn structural_camera_discards_old_work_when_same_last_good_frame_stays_visible() {
        let graph = parse_mermaid("flowchart TD\nA --> B\n").unwrap();
        let scene = Arc::new(build_scene(&graph, SceneMetrics::default()).unwrap());
        let key = PreviewKey {
            render: RenderKey::new(RenderDocumentIdentity::fresh(), 8, RenderOptions::default()),
            size: RasterSize::new(960, 720).unwrap(),
        };
        let clip = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(160.), px(120.)));
        let mut camera = EditorCamera { viewport: Some(clip), ..EditorCamera::default() };
        camera.request(&key, 3, scene.clone(), 1);
        let old = camera.start().unwrap();
        camera.request(&key, 4, scene, 1);
        assert_eq!(camera.wanted.as_ref().unwrap().source, old.key.source);
        assert_eq!(camera.wanted.as_ref().unwrap().lifecycle, 4);
        let image = old.render();
        assert!(image.is_ok());
        camera.complete(old.key, image, true);
        assert!(camera.ready.is_none());
        let fresh = camera.start().unwrap();
        let image = fresh.render();
        camera.complete(fresh.key, image, true);
        assert_eq!(camera.ready.as_ref().unwrap().0.lifecycle, 4);
    }
}
