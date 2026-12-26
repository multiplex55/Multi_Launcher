use super::*;
use multi_launcher::diagram::{CanvasMapping, DiagramScene, MAX_EXPORT_SIDE, MERMAID_MOVE_GRID_SPACING, ScenePoint, SceneRect, render_structural_mermaid_view};
use super::mermaid_graph::{DragFrame, GraphDrag, GraphPress, GraphShortcut, project_graph_drag};

mod generic;

const MIN_ZOOM: f64 = 0.025;
const MAX_ZOOM: f64 = 8.;
const ZOOM_STEP: f64 = 1.2;
const KEY_PAN: f64 = 64.;

/// The image and clip actually painted, including the temporary affine fallback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PaintedMapping {
    raster: CanvasMapping,
    image: SceneRect,
    clip: SceneRect,
}

fn screen_rect(bounds: gpui::Bounds<Pixels>) -> SceneRect {
    let min = ScenePoint { x: f64::from(bounds.origin.x.as_f32()), y: f64::from(bounds.origin.y.as_f32()) };
    SceneRect { min, max: ScenePoint { x: min.x + f64::from(bounds.size.width.as_f32()), y: min.y + f64::from(bounds.size.height.as_f32()) } }
}

impl PaintedMapping {
    pub(super) fn new(raster: CanvasMapping, image: gpui::Bounds<Pixels>, clip: gpui::Bounds<Pixels>) -> Self {
        Self { raster, image: screen_rect(image), clip: screen_rect(clip) }
    }

    pub(super) fn world_to_screen(self, world: ScenePoint) -> ScenePoint {
        let point = self.raster.world_to_screen(world);
        let viewport = self.raster.viewport;
        ScenePoint {
            x: self.image.min.x + (point.x - viewport.min.x) * self.image.width() / viewport.width(),
            y: self.image.min.y + (point.y - viewport.min.y) * self.image.height() / viewport.height(),
        }
    }

    pub(super) fn screen_to_world(self, screen: ScenePoint) -> ScenePoint {
        let viewport = self.raster.viewport;
        self.raster.screen_to_world(ScenePoint {
            x: viewport.min.x + (screen.x - self.image.min.x) * viewport.width() / self.image.width(),
            y: viewport.min.y + (screen.y - self.image.min.y) * viewport.height() / self.image.height(),
        })
    }

    fn image_bounds(self) -> gpui::Bounds<Pixels> {
        gpui::Bounds::from_corners(gpui::point(px(self.image.min.x as f32), px(self.image.min.y as f32)),
            gpui::point(px(self.image.max.x as f32), px(self.image.max.y as f32)))
    }

    pub(super) fn contains(self, point: ScenePoint) -> bool {
        self.clip.contains_point(point)
    }

    pub(super) fn contains_image(self, point: ScenePoint) -> bool {
        self.contains(point) && self.image.contains_point(point)
    }

    pub(super) fn visible_bounds(self) -> Option<gpui::Bounds<Pixels>> {
        let min = ScenePoint { x: self.clip.min.x.max(self.image.min.x), y: self.clip.min.y.max(self.image.min.y) };
        let max = ScenePoint { x: self.clip.max.x.min(self.image.max.x), y: self.clip.max.y.min(self.image.max.y) };
        if max.x <= min.x || max.y <= min.y { return None; }
        Some(gpui::Bounds::from_corners(gpui::point(px(min.x as f32), px(min.y as f32)), gpui::point(px(max.x as f32), px(max.y as f32))))
    }
}

#[derive(Clone, Copy)]
pub(super) struct NodeDragAnchor {
    world: ScenePoint,
}

impl NodeDragAnchor {
    pub(super) fn new(mapping: PaintedMapping, threshold_position: ScenePoint) -> Self {
        Self { world: mapping.screen_to_world(threshold_position) }
    }

    pub(super) fn delta(self, mapping: PaintedMapping, position: ScenePoint) -> Option<ScenePoint> {
        let world = mapping.screen_to_world(position);
        let delta = ScenePoint { x: world.x - self.world.x, y: world.y - self.world.y };
        (delta.x.is_finite() && delta.y.is_finite()).then_some(delta)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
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
    drag: Option<DragFrame>,
}

struct CameraRequest {
    key: CameraKey,
    scene: Arc<DiagramScene>,
}

impl CameraRequest {
    fn render(&self) -> Result<(preview::Frame, CanvasMapping, Arc<DiagramScene>), String> {
        if let Some(drag) = self.key.drag.as_ref() {
            let raster = drag.mapping.raster;
            let size = RasterSize::new(raster.viewport.width() as u32, raster.viewport.height() as u32)
                .map_err(|error| error.to_string())?;
            let scene = Arc::new(project_graph_drag(&self.scene, drag));
            let (mapping, image) = render_structural_mermaid_view(&scene, size, raster.center, raster.zoom)
                .map_err(|error| error.to_string())?;
            return Ok((preview::display_raster(&image)?, mapping, scene));
        }
        let width = f64::from(self.key.viewport.size.width.as_f32());
        let height = f64::from(self.key.viewport.size.height.as_f32());
        let limit = f64::from(MAX_EXPORT_SIDE);
        let scale = (limit / width.max(height)).min(1.);
        let size = RasterSize::new((width * scale).ceil().clamp(1., limit) as u32, (height * scale).ceil().clamp(1., limit) as u32)
            .map_err(|error| error.to_string())?;
        let (mapping, raster) = render_structural_mermaid_view(&self.scene, size, self.key.center, self.key.zoom * scale)
            .map_err(|error| error.to_string())?;
        Ok((preview::display_raster(&raster)?, mapping, self.scene.clone()))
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
            && !studio.mode.is_source() && !studio.busy() && !studio.pending()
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

struct SelectionPress {
    navigation: NavigationReceipt,
    graph: GraphPress,
    position: ScenePoint,
    token: Rc<()>,
    _activation: Subscription,
}

struct NodeDrag {
    navigation: NavigationReceipt,
    graph: GraphDrag,
    serial: u64,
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
    generic: generic::GenericCamera,
    fit_revision: Option<u64>,
    measure_nonce: Rc<Cell<u64>>,
    viewport: Option<gpui::Bounds<Pixels>>,
    wanted: Option<CameraKey>,
    active: Option<CameraKey>,
    pending: Option<CameraRequest>,
    ready: Option<(CameraKey, preview::Frame, CanvasMapping, Arc<DiagramScene>)>,
    pan: Option<MiddlePan>,
    selection_press: Option<SelectionPress>,
    drag: Option<NodeDrag>,
    drag_serial: u64,
}

impl EditorCamera {
    fn graph_capture(&self) -> GraphCapture {
        GraphCapture { pan: self.pan.is_some(), node_drag: self.drag.is_some(), pending: self.selection_press.is_some() }
    }

    pub(super) fn structural_capture_active(&self) -> bool {
        self.graph_capture().active() || self.generic.captured()
    }

    pub(super) fn retire_viewport(&mut self) {
        self.retire_structural_viewport();
        self.generic.retire();
    }

    pub(super) fn retire_generic_viewport(&mut self) { self.generic.retire(); }

    pub(super) fn fit_new_generic(&mut self) {
        self.generic.retire();
        self.pose.change(CameraAction::Fit);
        self.fit_revision = None;
    }

    fn retire_structural_viewport(&mut self) {
        self.measure_nonce.set(self.measure_nonce.get().wrapping_add(1));
        self.viewport = None;
        self.wanted = None;
        self.pending = None;
        self.ready = None;
        self.pan = None;
        self.selection_press = None;
        self.drag = None;
    }

    pub(super) fn replace_document(&mut self) {
        self.retire_viewport();
        self.pose = CameraPose::default();
        self.fit_revision = None;
    }

    pub(super) fn request_fit_for_revision(&mut self, revision: u64) {
        self.generic.cancel_pan();
        self.pan = None;
        self.selection_press = None;
        self.drag = None;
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
        if self.selection_press.as_ref().is_some_and(|press| press.navigation.source != *source
            || press.navigation.mount.generation() != mount || press.navigation.lifecycle != lifecycle)
        { self.selection_press = None; }
        if self.drag.as_ref().is_some_and(|drag| drag.navigation.source != *source
            || drag.navigation.mount.generation() != mount || drag.navigation.lifecycle != lifecycle)
        { self.drag = None; }
        if self.fit_revision.is_none_or(|revision| source.render.accepted_revision >= revision) {
            self.pose.fit(scene.bounds, viewport);
            self.fit_revision = None;
        }
        let key = CameraKey { source: source.clone(), lifecycle, mount, viewport, center: self.pose.center, zoom: self.pose.zoom,
            drag: self.drag.as_ref().map(|drag| drag.graph.frame(drag.serial)) };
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

    fn complete(&mut self, key: CameraKey, result: Result<(preview::Frame, CanvasMapping, Arc<DiagramScene>), String>, owner_current: bool) {
        if self.active.as_ref() != Some(&key) { return; }
        self.active = None;
        let wanted = self.wanted.as_ref().is_some_and(|wanted| *wanted == key || same_drag_view(wanted, &key));
        if owner_current && wanted
            && let Ok((frame, mapping, scene)) = result
        {
            self.ready = Some((key, frame, mapping, scene));
        }
    }
}

fn same_drag_view(a: &CameraKey, b: &CameraKey) -> bool {
    a.source == b.source && a.lifecycle == b.lifecycle && a.mount == b.mount && a.viewport == b.viewport
        && a.center == b.center && a.zoom == b.zoom
        && a.drag.as_ref().zip(b.drag.as_ref()).is_some_and(|(a, b)| a.serial == b.serial && a.mapping == b.mapping)
}

impl DiagramStudio {
    pub(super) fn refresh_editor_camera(&mut self, cx: &mut Context<Self>) {
        if self.editor_camera.drag.as_ref().is_some_and(|drag| !drag.graph.document_current(self, cx)) {
            self.editor_camera.drag = None;
        }
        if !self.open || self.mode.is_source() {
            self.editor_camera.retire_viewport();
            return;
        }
        if self.showing_generic_canvas() {
            self.editor_camera.retire_structural_viewport();
            if self.editor_camera.generic.pan_is_stale(self, cx) { self.editor_camera.generic.cancel_pan(); }
            return;
        }
        let Some((key, _, scene, _)) = self.preview.structural_view() else {
            self.editor_camera.retire_structural_viewport();
            if self.editor_camera.generic.pan_is_stale(self, cx) { self.editor_camera.generic.cancel_pan(); }
            return;
        };
        self.editor_camera.generic.retire();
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
                    && !studio.mode.is_source() && studio.preview.lifecycle() == key.lifecycle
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
        self.editor_camera.generic.cancel_pan();
        self.editor_camera.pan = None;
        self.editor_camera.selection_press = None;
        self.editor_camera.drag = None;
        self.editor_camera.fit_revision = None;
        self.editor_camera.pose.change(action);
        self.refresh_editor_camera(cx);
        cx.notify();
    }

    pub(super) fn editor_camera_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.keystroke.key == "escape" && self.editor_camera.generic.cancel_pan() {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if !self.preview_focus.is_focused(window) || self.mode.is_source() || self.showing_generic_canvas() { return false; }
        if event.keystroke.key == "escape" && self.editor_camera.drag.take().is_some() {
            self.refresh_editor_camera(cx);
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if event.keystroke.key == "escape" && self.editor_camera.pan.take().is_some() {
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if event.keystroke.key == "escape" && self.editor_camera.selection_press.take().is_some() {
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let modifiers = event.keystroke.modifiers;
        let primary = primary_modifier(modifiers, cfg!(target_os = "macos"));
        let capture = self.editor_camera.graph_capture();
        let shortcut = graph_shortcut_route(event.keystroke.key.as_str(), modifiers, cfg!(target_os = "macos"), capture);
        if shortcut == GraphShortcutRoute::Consume {
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if let GraphShortcutRoute::Execute(shortcut) = shortcut {
            if !self.mermaid_canvas_shortcut(shortcut, window, cx) { return false; }
            self.editor_camera.selection_press = None;
            self.editor_camera.drag = None;
            self.refresh_editor_camera(cx);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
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

    pub(super) fn structural_editor_preview(&self, locked: bool, stacked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        if self.showing_generic_canvas() { return None; }
        let (source, fallback, scene, base_mapping) = self.preview.structural_view()?;
        let receipt = self.structural_navigation_receipt(source);
        let display = fallback.image.clone();
        let pose = self.editor_camera.pose;
        let graph_receipt = self.native_graph().and_then(|(revision, _)| {
            super::mermaid_graph::canvas_frame_is_current(self.mermaid_preview_key(revision).as_ref(), source)
                .then(|| self.graph_receipt(revision))
        });
        let selection = graph_receipt.as_ref().map(|_| self.mermaid_canvas_selection());
        let paint_scene = scene.clone();
        let drag_view = self.editor_camera.drag.as_ref().filter(|drag| drag.graph.document_current(self, cx))
            .map(|drag| (drag.serial, drag.graph.mapping()));
        let ready = self.editor_camera.ready.as_ref().filter(|(key, _, mapping, _)| {
            let view_current = if let Some((serial, pinned)) = drag_view {
                key.drag.as_ref().map_or(*mapping == pinned.raster, |drag| drag.serial == serial && drag.mapping == pinned)
            } else {
                self.editor_camera.wanted.as_ref() == Some(key) && key.drag.is_none()
            };
            view_current && key.lifecycle == receipt.lifecycle && key.source == *source && key.mount == self.mount.generation()
        })
            .map(|(key, frame, mapping, scene)| (key.viewport, frame.image.clone(), *mapping, scene.clone()));
        let owner = cx.weak_entity();
        let measure_nonce = self.editor_camera.measure_nonce.clone();
        let paint_receipt = receipt.clone();
        let painted = Rc::new(Cell::new(None));
        let paint_clip = painted.clone();
        let painted_mapping = Rc::new(Cell::new(None));
        let paint_mapping = painted_mapping.clone();
        let motion_mapping = painted_mapping.clone();
        let release_mapping = painted_mapping.clone();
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
                        && window.window_handle().window_id() == measure_receipt.host && !studio.mode.is_source()
                        && studio.preview.lifecycle() == measure_receipt.lifecycle
                        && studio.preview.structural_view().is_some_and(|(source, _, _, _)| *source == measure_receipt.source)
                        && studio.editor_camera.viewport != Some(clip)
                    {
                        studio.editor_camera.pan = None;
                        studio.editor_camera.selection_press = None;
                        studio.editor_camera.drag = None;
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
                let _ = move_owner.update(app, |studio, cx| {
                    studio.update_editor_node_drag(event, motion_mapping.get(), window, cx);
                    studio.update_editor_pan(&move_receipt, clip, event.position,
                        event.pressed_button != Some(MouseButton::Middle), false, window, cx);
                });
            });
            let up_owner = owner.clone();
            let up_receipt = paint_receipt.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Middle {
                    let _ = up_owner.update(app, |studio, cx| studio.update_editor_pan(&up_receipt, clip, event.position, false, true, window, cx));
                }
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = up_owner.update(app, |studio, cx| studio.release_editor_node_drag(event, release_mapping.get(), window, cx));
                }
            });
            let exit_owner = owner.clone();
            let exit_receipt = paint_receipt.clone();
            window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = exit_owner.update(app, |studio, cx| {
                        studio.editor_camera.selection_press = None;
                        if studio.editor_camera.drag.take().is_some() { studio.refresh_editor_camera(cx); cx.notify(); }
                        studio.update_editor_pan(&exit_receipt, clip, gpui::point(px(0.), px(0.)), true, false, window, cx);
                    });
                }
            });
            let mut displayed_scene = &paint_scene;
            let painted = if let Some((_, pinned)) = drag_view && pinned.clip == screen_rect(clip) {
                let image_bounds = pinned.image_bounds();
                if let Some((_, image, _, scene)) = &ready {
                    displayed_scene = scene;
                    window.paint_image(clip, image_bounds, gpui::Corners::default(), image.clone(), 0, false)
                        .is_ok().then_some(pinned)
                } else if pinned.raster == base_mapping {
                    window.paint_quad(gpui::fill(clip, background));
                    window.paint_image(clip, image_bounds, gpui::Corners::default(), display.clone(), 0, false)
                        .is_ok().then_some(pinned)
                } else { None }
            } else if let Some((viewport, image, mapping, scene)) = &ready && *viewport == clip {
                displayed_scene = scene;
                window.paint_image(clip, clip, gpui::Corners::default(), image.clone(), 0, false)
                    .is_ok().then_some(PaintedMapping::new(*mapping, clip, clip))
            } else {
                window.paint_quad(gpui::fill(clip, background));
                let mut display_pose = pose;
                if fit_ready { display_pose.fit(world_bounds, clip); }
                let image_bounds = fallback_image_bounds(base_mapping, display_pose, clip, width, height);
                window.paint_image(clip, image_bounds, gpui::Corners::default(), display.clone(), 0, false)
                    .is_ok().then_some(PaintedMapping::new(base_mapping, image_bounds, clip))
            };
            paint_mapping.set(painted);
            if let (Some(mapping), Some(selection)) = (painted, selection.as_ref()) {
                super::mermaid_graph::paint_graph_selection(displayed_scene, selection, mapping, clip, window);
            }
        }).w_full().h_full();
        let pan_receipt = receipt.clone();
        let focus_receipt = receipt.clone();
        let scroll_receipt = receipt.clone();
        let scroll_clip = painted.clone();
        let select_receipt = receipt.clone();
        let down_clip = painted.clone();
        let down_mapping = painted_mapping.clone();
        let up_clip = painted.clone();
        let up_mapping = painted_mapping.clone();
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
        Some(div().flex().flex_col().flex_1().min_h_0()
            .when(stacked, |view| view.flex_auto().flex_shrink_0())
            .child(controls).child(
            div().id("diagram-structural-preview").aria_label("Mermaid canvas").flex_1().min_h_0().min_w_0()
                .when(stacked, |canvas| canvas.min_h(px(super::source_split::STACKED_CANVAS_MIN_HEIGHT)).flex_shrink_0())
                .child(canvas)
                .on_mouse_down(MouseButton::Left, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                    if studio.editor_camera.drag.is_some() { return; }
                    studio.editor_camera.selection_press = None;
                    if !focus_receipt.current(studio, window, cx) { return; }
                    studio.preview_focus.focus(window, cx);
                    if locked { return; }
                    let Some(graph_receipt) = graph_receipt.as_ref() else { return; };
                    let Some(mapping) = down_mapping.get() else { return; };
                    let Some(clip) = down_clip.get() else { return; };
                    if studio.editor_camera.viewport != Some(clip) { return; }
                    let position = ScenePoint { x: f64::from(event.position.x.as_f32()), y: f64::from(event.position.y.as_f32()) };
                    let Some(graph) = studio.begin_mermaid_canvas(graph_receipt, mapping, position, window, cx) else { return; };
                    let token = Rc::new(());
                    let watch = token.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.editor_camera.selection_press.as_ref()
                            .is_some_and(|press| Rc::ptr_eq(&press.token, &watch))
                        {
                            studio.editor_camera.selection_press = None;
                            cx.notify();
                        }
                    });
                    studio.editor_camera.selection_press = Some(SelectionPress {
                        navigation: focus_receipt.clone(), graph, position, token, _activation: activation,
                    });
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(move |studio, event: &gpui::MouseUpEvent, window, cx| {
                    let Some(press) = studio.editor_camera.selection_press.take() else { return; };
                    let Some(mapping) = up_mapping.get() else { return; };
                    let Some(clip) = up_clip.get() else { return; };
                    if locked || studio.editor_camera.viewport != Some(clip) || !select_receipt.current(studio, window, cx)
                        || !press.navigation.current(studio, window, cx)
                    { return; }
                    let modifiers = event.modifiers;
                    let extend = modifiers.shift || if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control };
                    studio.finish_mermaid_canvas(press.graph, mapping, ScenePoint {
                        x: f64::from(event.position.x.as_f32()), y: f64::from(event.position.y.as_f32()),
                    }, extend, window, cx);
                }))
                .on_mouse_up_out(MouseButton::Left, cx.listener(move |studio, _, _, _| {
                    studio.editor_camera.selection_press = None;
                }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                    studio.editor_camera.selection_press = None;
                    if studio.editor_camera.drag.take().is_some() { studio.refresh_editor_camera(cx); cx.notify(); }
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

    fn update_editor_node_drag(&mut self, event: &gpui::MouseMoveEvent, mapping: Option<PaintedMapping>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.editor_camera.selection_press = None;
            if self.editor_camera.drag.take().is_some() { self.refresh_editor_camera(cx); cx.notify(); }
            return;
        }
        let point = ScenePoint { x: f64::from(event.position.x.as_f32()), y: f64::from(event.position.y.as_f32()) };
        if let Some(mut drag) = self.editor_camera.drag.take() {
            if mapping != Some(drag.graph.mapping()) || !drag.navigation.current(self, window, cx)
                || !self.update_mermaid_node_drag(&mut drag.graph, point, window, cx)
            {
                self.refresh_editor_camera(cx);
                cx.notify();
                return;
            }
            self.editor_camera.drag = Some(drag);
            self.refresh_editor_camera(cx);
            cx.notify();
            return;
        }
        let Some(press) = self.editor_camera.selection_press.take() else { return; };
        if mapping != Some(press.graph.mapping()) || !press.navigation.current(self, window, cx) { return; }
        if !node_drag_threshold(press.position, point) {
            self.editor_camera.selection_press = Some(press);
            return;
        }
        let extend = event.modifiers.shift || if cfg!(target_os = "macos") { event.modifiers.platform } else { event.modifiers.control };
        let Some(mut graph) = self.begin_mermaid_node_drag(press.graph, point, extend, window, cx) else { return; };
        if !self.update_mermaid_node_drag(&mut graph, point, window, cx) { return; }
        self.editor_camera.drag_serial = self.editor_camera.drag_serial.wrapping_add(1);
        let serial = self.editor_camera.drag_serial;
        let activation = cx.observe_window_activation(window, move |studio, window, cx| {
            if !window.is_window_active() && studio.editor_camera.drag.as_ref().is_some_and(|drag| drag.serial == serial) {
                studio.editor_camera.drag = None;
                studio.refresh_editor_camera(cx);
                cx.notify();
            }
        });
        self.editor_camera.drag = Some(NodeDrag { navigation: press.navigation, graph, serial, _activation: activation });
        self.refresh_editor_camera(cx);
        cx.notify();
    }

    fn release_editor_node_drag(&mut self, event: &gpui::MouseUpEvent, mapping: Option<PaintedMapping>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.editor_camera.drag.take() else {
            let point = ScenePoint { x: f64::from(event.position.x.as_f32()), y: f64::from(event.position.y.as_f32()) };
            if self.editor_camera.selection_press.as_ref().is_some_and(|press| node_drag_threshold(press.position, point)) {
                self.editor_camera.selection_press = None;
            }
            return;
        };
        if mapping == Some(drag.graph.mapping()) && drag.navigation.current(self, window, cx) {
            self.finish_mermaid_node_drag(drag.graph, ScenePoint {
                x: f64::from(event.position.x.as_f32()), y: f64::from(event.position.y.as_f32()),
            }, window, cx);
        }
        self.refresh_editor_camera(cx);
        cx.notify();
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

fn node_drag_threshold(start: ScenePoint, current: ScenePoint) -> bool {
    (current.x - start.x).hypot(current.y - start.y) >= 6.
}

fn primary_modifier(modifiers: gpui::Modifiers, macos: bool) -> bool {
    if macos { modifiers.platform && !modifiers.control } else { modifiers.control && !modifiers.platform }
}

fn graph_shortcut(key: &str, modifiers: gpui::Modifiers, macos: bool) -> Option<GraphShortcut> {
    match key {
        "delete" | "backspace" if !modifiers.control && !modifiers.platform && !modifiers.alt && !modifiers.shift && !modifiers.function => Some(GraphShortcut::Remove),
        "a" if primary_modifier(modifiers, macos) && !modifiers.alt && !modifiers.shift && !modifiers.function => Some(GraphShortcut::SelectAll),
        "left" | "right" | "up" | "down" if !modifiers.control && !modifiers.platform && !modifiers.alt && !modifiers.function => {
            let step = (MERMAID_MOVE_GRID_SPACING * if modifiers.shift { 4. } else { 1. }) as i32;
            let (dx, dy) = match key {
                "left" => (-step, 0), "right" => (step, 0), "up" => (0, -step), "down" => (0, step),
                _ => return None,
            };
            Some(GraphShortcut::Nudge { dx, dy })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphShortcutRoute { Unhandled, Consume, Execute(GraphShortcut) }

#[derive(Clone, Copy, Default)]
struct GraphCapture { pan: bool, node_drag: bool, pending: bool }

impl GraphCapture {
    fn active(self) -> bool { self.pan || self.node_drag || self.pending }
}

fn graph_shortcut_route(key: &str, modifiers: gpui::Modifiers, macos: bool, capture: GraphCapture) -> GraphShortcutRoute {
    match graph_shortcut(key, modifiers, macos) {
        Some(_) if capture.active() => GraphShortcutRoute::Consume,
        Some(shortcut) => GraphShortcutRoute::Execute(shortcut),
        None => GraphShortcutRoute::Unhandled,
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
    use super::{CameraAction, CameraKey, CameraPose, DragFrame, EditorCamera, GraphCapture, GraphShortcut, GraphShortcutRoute, NodeDragAnchor, PaintedMapping, PreviewKey, fallback_image_bounds,
        graph_shortcut, graph_shortcut_route, node_drag_threshold, pan_from_press, same_drag_view, gpui, px};
    use multi_launcher::diagram::{
        CanvasMapping, NodeId, NodePosition, Position, RasterSize, RenderDocumentIdentity, RenderKey, RenderOptions, SceneMetrics, ScenePoint,
        SceneRect, build_scene, moved_positions, parse_mermaid, render_structural_mermaid_view,
    };
    use std::sync::Arc;

    #[test]
    fn graph_shortcuts_require_exact_canvas_modifiers() {
        let none = gpui::Modifiers::default();
        let control = gpui::Modifiers { control: true, ..none };
        let command = gpui::Modifiers { platform: true, ..none };
        assert_eq!(graph_shortcut("delete", none, false), Some(GraphShortcut::Remove));
        assert_eq!(graph_shortcut("backspace", none, true), Some(GraphShortcut::Remove));
        assert_eq!(graph_shortcut("a", control, false), Some(GraphShortcut::SelectAll));
        assert_eq!(graph_shortcut("a", command, true), Some(GraphShortcut::SelectAll));
        assert_eq!(graph_shortcut("a", control, true), None);
        assert_eq!(graph_shortcut("a", command, false), None);
        assert_eq!(graph_shortcut("delete", gpui::Modifiers { shift: true, ..none }, false), None);
        assert_eq!(graph_shortcut("a", gpui::Modifiers { alt: true, ..control }, false), None);
        assert_eq!(graph_shortcut("a", gpui::Modifiers { shift: true, ..command }, true), None);
    }

    #[test]
    fn graph_nudges_use_world_steps_and_leave_camera_arrows_unclaimed() {
        let none = gpui::Modifiers::default();
        let shift = gpui::Modifiers { shift: true, ..none };
        let control = gpui::Modifiers { control: true, ..none };
        let command = gpui::Modifiers { platform: true, ..none };
        for (key, dx, dy) in [("left", -1, 0), ("right", 1, 0), ("up", 0, -1), ("down", 0, 1)] {
            assert_eq!(graph_shortcut(key, none, false), Some(GraphShortcut::Nudge { dx: dx * 10, dy: dy * 10 }));
            assert_eq!(graph_shortcut(key, shift, true), Some(GraphShortcut::Nudge { dx: dx * 40, dy: dy * 40 }));
            assert_eq!(graph_shortcut(key, control, false), None);
            assert_eq!(graph_shortcut(key, command, true), None);
            assert_eq!(graph_shortcut(key, gpui::Modifiers { alt: true, ..none }, false), None);
            assert_eq!(graph_shortcut_route(key, shift, false, GraphCapture { node_drag: true, ..Default::default() }), GraphShortcutRoute::Consume);
        }
    }

    #[test]
    fn graph_shortcuts_are_consumed_during_each_pointer_capture() {
        let none = gpui::Modifiers::default();
        let control = gpui::Modifiers { control: true, ..none };
        for capture in [
            GraphCapture { pan: true, ..Default::default() },
            GraphCapture { node_drag: true, ..Default::default() },
            GraphCapture { pending: true, ..Default::default() },
        ] {
            assert_eq!(graph_shortcut_route("delete", none, false, capture), GraphShortcutRoute::Consume);
            assert_eq!(graph_shortcut_route("backspace", none, false, capture), GraphShortcutRoute::Consume);
            assert_eq!(graph_shortcut_route("a", control, false, capture), GraphShortcutRoute::Consume);
            assert_eq!(graph_shortcut_route("escape", none, false, capture), GraphShortcutRoute::Unhandled);
        }
        assert_eq!(graph_shortcut_route("delete", none, false, GraphCapture::default()), GraphShortcutRoute::Execute(GraphShortcut::Remove));
        assert_eq!(graph_shortcut_route("a", control, false, GraphCapture::default()), GraphShortcutRoute::Execute(GraphShortcut::SelectAll));
    }

    #[test]
    fn node_drag_snaps_from_the_threshold_event_instead_of_the_press() {
        let viewport = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(200.), px(100.)));
        let rect = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 200., y: 100. } };
        let raster = CanvasMapping { viewport: rect, clip: rect, center: rect.center(), zoom: 1. };
        let mapping = PaintedMapping::new(raster, viewport, viewport);
        let press = ScenePoint { x: 30., y: 20. };
        let threshold = ScenePoint { x: 37., y: 20. };
        let release = ScenePoint { x: 45., y: 20. };
        assert!(node_drag_threshold(press, threshold));
        let anchor = NodeDragAnchor::new(mapping, threshold);
        assert_eq!(anchor.delta(mapping, threshold), Some(ScenePoint::default()));
        let original = [NodePosition { id: NodeId::new("A").unwrap(), position: Position::new(3., 4.).unwrap() }];
        let delta = anchor.delta(mapping, release).unwrap();
        assert_eq!(delta, ScenePoint { x: 8., y: 0. });
        assert_eq!(moved_positions(&original, delta).unwrap()[0].position, Position::new(13., 4.).unwrap());
        let press_delta = NodeDragAnchor::new(mapping, press).delta(mapping, release).unwrap();
        assert_eq!(moved_positions(&original, press_delta).unwrap()[0].position, Position::new(23., 4.).unwrap());
    }

    #[test]
    fn node_drag_threshold_and_latest_render_remain_bound_to_one_view() {
        let origin = ScenePoint { x: 10., y: 20. };
        assert!(!node_drag_threshold(origin, ScenePoint { x: 15., y: 20. }));
        assert!(node_drag_threshold(origin, ScenePoint { x: 16., y: 20. }));
        let viewport = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(200.), px(100.)));
        let rect = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 200., y: 100. } };
        let raster = CanvasMapping { viewport: rect, clip: rect, center: rect.center(), zoom: 1. };
        let mapping = PaintedMapping::new(raster, viewport, viewport);
        let key = CameraKey {
            source: PreviewKey { render: RenderKey::new(RenderDocumentIdentity::fresh(), 1, RenderOptions::default()),
                size: RasterSize::new(960, 720).unwrap() },
            lifecycle: 1, mount: 1, viewport, center: rect.center(), zoom: 1.,
            drag: Some(DragFrame { serial: 1, mapping, delta: ScenePoint::default(), nodes: Arc::from([NodeId::new("A").unwrap()]) }),
        };
        let mut next = key.clone();
        next.drag.as_mut().unwrap().delta = ScenePoint { x: 10.5, y: 2. };
        assert!(same_drag_view(&key, &next));
        next.drag.as_mut().unwrap().serial = 2;
        assert!(!same_drag_view(&key, &next));
        next.drag.as_mut().unwrap().serial = 1;
        next.lifecycle = 2;
        assert!(!same_drag_view(&key, &next));
        next.lifecycle = 1;
        next.drag = None;
        assert!(!same_drag_view(&key, &next));
    }

    #[test]
    fn painted_fallback_maps_world_points_through_the_actual_image_and_clip() {
        let bounds = |left, top, right, bottom| gpui::Bounds::from_corners(
            gpui::point(px(left), px(top)), gpui::point(px(right), px(bottom)),
        );
        let raster = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 80., y: 40. } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 80., y: 40. } },
            center: ScenePoint { x: 10., y: 20. }, zoom: 0.5,
        };
        let pose = CameraPose { center: ScenePoint { x: 30., y: 40. }, zoom: 2., fit_next: false };
        let clip = bounds(30., 40., 278., 188.);
        let image = fallback_image_bounds(raster, pose, clip, 80., 40.);
        let mapping = PaintedMapping::new(raster, image, clip);
        assert_eq!(mapping.world_to_screen(pose.center), ScenePoint { x: 154., y: 114. });
        assert_eq!(mapping.world_to_screen(ScenePoint { x: 31., y: 41. }), ScenePoint { x: 156., y: 116. });
        assert!(!mapping.contains(ScenePoint { x: 20., y: 100. }));
        assert!(mapping.contains_image(ScenePoint { x: 154., y: 114. }));
    }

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
