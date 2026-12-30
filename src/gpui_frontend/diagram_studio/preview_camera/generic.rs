//! Navigation for retained, non-structural Mermaid rasters.
use super::*;

#[derive(Clone)]
struct Receipt {
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    host: WindowId,
    document: RenderDocumentIdentity,
    revision: u64,
    mode: ViewMode,
    lifecycle: u64,
    shown: Option<PreviewKey>,
}

impl Receipt {
    fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount) && self.native == other.native && self.host == other.host
            && self.document == other.document && self.revision == other.revision && self.mode == other.mode
            && self.lifecycle == other.lifecycle && self.shown == other.shown
    }

    fn display_current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.native == self.native
            && studio.host.window_id() == self.host && studio.identity == self.document && studio.mode == self.mode
            && studio.open && !studio.mode.is_source() && studio.preview.lifecycle() == self.lifecycle
            && studio.showing_generic_canvas()
            && studio.preview.generic_view().map(|(key, _, _)| key) == self.shown.as_ref()
            && studio.document.as_ref().and_then(DiagramDocumentController::session)
                .is_some_and(|session| session.revision() == self.revision
                    && session.draft() == studio.source.read(cx).value().as_str())
    }

    fn input_current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.display_current(studio, cx) && window.window_handle().window_id() == self.host
            && !studio.busy() && !studio.pending() && !window.has_active_prompt()
            && !studio.inline_label_active() && !studio.visual.connector_tool_active() && !studio.source_split_active()
            && !studio.source.read(cx).has_active_composition() && studio.mermaid_graph_rehost_ready(cx)
            && studio.mermaid_colors_rehost_ready(cx) && studio.input_owner_current(window, cx)
    }
}

struct Pan {
    receipt: Receipt,
    clip: gpui::Bounds<Pixels>,
    press: gpui::Point<Pixels>,
    initial: CameraPose,
    token: Rc<()>,
    _activation: Subscription,
}

#[derive(Default)]
pub(super) struct GenericCamera {
    measure_nonce: Rc<Cell<u64>>,
    viewport: Option<gpui::Bounds<Pixels>>,
    pan: Option<Pan>,
}

impl GenericCamera {
    pub(super) fn captured(&self) -> bool { self.pan.is_some() }

    pub(super) fn cancel_pan(&mut self) -> bool { self.pan.take().is_some() }

    pub(super) fn retire(&mut self) {
        self.measure_nonce.set(self.measure_nonce.get().wrapping_add(1));
        self.viewport = None;
        self.cancel_pan();
    }

    pub(super) fn pan_is_stale(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.pan.as_ref().is_some_and(|pan| !pan.receipt.display_current(studio, cx))
    }
}

fn raster_bounds(raster: preview::GenericRaster) -> SceneRect {
    SceneRect { min: ScenePoint::default(), max: ScenePoint { x: raster.width, y: raster.height } }
}

fn image_bounds(pose: CameraPose, clip: gpui::Bounds<Pixels>, raster: preview::GenericRaster) -> gpui::Bounds<Pixels> {
    // The raster is letterboxed by the renderer. Map its alpha bounds to natural world units.
    let width = raster.width / raster.content.width();
    let height = raster.height / raster.content.height();
    let origin = gpui::point(
        clip.origin.x + px((f64::from(clip.size.width.as_f32()) * 0.5 + (-pose.center.x - raster.content.min.x * width) * pose.zoom) as f32),
        clip.origin.y + px((f64::from(clip.size.height.as_f32()) * 0.5 + (-pose.center.y - raster.content.min.y * height) * pose.zoom) as f32),
    );
    gpui::Bounds { origin, size: gpui::size(px((width * pose.zoom) as f32), px((height * pose.zoom) as f32)) }
}

fn usable_clip(clip: gpui::Bounds<Pixels>) -> bool {
    clip.size.width.as_f32().is_finite() && clip.size.height.as_f32().is_finite()
        && clip.size.width > px(0.) && clip.size.height > px(0.)
}

#[derive(Clone, Copy, PartialEq)]
struct Painted {
    clip: gpui::Bounds<Pixels>,
    pose: CameraPose,
}

fn pan_matches(owner: &Receipt, owned_clip: gpui::Bounds<Pixels>, receipt: &Receipt,
    clip: gpui::Bounds<Pixels>, viewport: Option<gpui::Bounds<Pixels>>) -> bool {
    owner.matches(receipt) && owned_clip == clip && viewport == Some(clip)
}

impl DiagramStudio {
    pub(in super::super) fn showing_generic_canvas(&self) -> bool {
        self.preview.structural_view().is_none() || self.document.as_ref().and_then(DiagramDocumentController::session)
            .is_some_and(|session| multi_launcher::diagram::generic_preview_family(session.draft()).is_some())
    }

    pub(in super::super) fn generic_editor_preview(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        if !self.showing_generic_canvas() { return None; }
        let session = self.document.as_ref()?.session()?;
        let shown = self.preview.generic_view();
        let receipt = Receipt {
            mount: self.mount.clone(), native: self.native, host: self.host.window_id(), document: self.identity.clone(),
            revision: session.revision(), mode: self.mode, lifecycle: self.preview.lifecycle(), shown: shown.map(|(key, _, _)| key.clone()),
        };
        let raster = shown.map(|(_, _, raster)| raster);
        let image = shown.map(|(_, frame, _)| frame.image.clone());
        let pose = self.editor_camera.pose;
        let fit_ready = self.editor_camera.fit_revision.is_none_or(|revision|
            receipt.shown.as_ref().is_some_and(|key| key.render.accepted_revision >= revision));
        let owner = cx.weak_entity();
        let nonce = self.editor_camera.generic.measure_nonce.clone();
        let paint_receipt = receipt.clone();
        let painted = Rc::new(Cell::new(None));
        let paint_state = painted.clone();
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let clip = bounds.intersect(&window.content_mask().bounds);
            paint_state.set(None);
            let mut display_pose = pose;
            if usable_clip(clip) && fit_ready && let Some(raster) = raster { display_pose.fit(Some(raster_bounds(raster)), clip); }
            window.paint_quad(gpui::fill(clip, gpui::rgb(0xf8f9fb)));
            let painted = if let (Some(image), Some(raster)) = (&image, raster) {
                window.paint_image(clip, image_bounds(display_pose, clip, raster), gpui::Corners::default(), image.clone(), 0, false).is_ok()
            } else { true };
            if painted { paint_state.set(Some(Painted { clip, pose: display_pose })); }

            let measure_owner = owner.clone();
            let measure_receipt = paint_receipt.clone();
            let measure = nonce.get().wrapping_add(1);
            nonce.set(measure);
            let measure_nonce = nonce.clone();
            window.defer(app, move |window, app| {
                let _ = measure_owner.update(app, |studio, cx| {
                    if measure_nonce.get() != measure || window.window_handle().window_id() != measure_receipt.host
                        || !measure_receipt.display_current(studio, cx) { return; }
                    let camera = &mut studio.editor_camera;
                    if !usable_clip(clip) {
                        let changed = camera.generic.viewport.take().is_some();
                        camera.generic.cancel_pan();
                        if changed { cx.notify(); }
                        return;
                    }
                    let resized = camera.generic.viewport != Some(clip);
                    if resized { camera.generic.cancel_pan(); camera.generic.viewport = Some(clip); }
                    let before = camera.pose;
                    let fit_current = camera.fit_revision.is_none_or(|revision|
                        measure_receipt.shown.as_ref().is_some_and(|key| key.render.accepted_revision >= revision));
                    if fit_current && let Some(raster) = raster {
                        camera.pose.fit(Some(raster_bounds(raster)), clip);
                        camera.fit_revision = None;
                    }
                    if resized || camera.pose != before { cx.notify(); }
                });
            });

            let move_owner = owner.clone();
            let move_receipt = paint_receipt.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = move_owner.update(app, |studio, cx| studio.update_generic_pan(
                        &move_receipt, clip, event.position, event.pressed_button != Some(MouseButton::Middle), false, window, cx));
                }
            });
            let up_owner = owner.clone();
            let up_receipt = paint_receipt.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Middle {
                    let _ = up_owner.update(app, |studio, cx| studio.update_generic_pan(
                        &up_receipt, clip, event.position, false, true, window, cx));
                }
            });
            let exit_owner = owner.clone();
            let exit_receipt = paint_receipt.clone();
            window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, window, app| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = exit_owner.update(app, |studio, cx| studio.update_generic_pan(
                        &exit_receipt, clip, gpui::point(px(0.), px(0.)), true, false, window, cx));
                }
            });
        }).w_full().h_full();

        let mut controls = div().flex().flex_wrap().gap_1();
        for (id, label, action) in [
            ("diagram-generic-zoom-out", "−", CameraAction::Zoom(1. / ZOOM_STEP)),
            ("diagram-generic-zoom-in", "+", CameraAction::Zoom(ZOOM_STEP)),
            ("diagram-generic-fit", "Fit", CameraAction::Fit),
            ("diagram-generic-actual", "100%", CameraAction::Actual),
            ("diagram-generic-reset", "Reset view", CameraAction::Reset),
        ] {
            let receipt = receipt.clone();
            controls = controls.child(Button::new(id).label(label).disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
                if receipt.input_current(studio, window, cx) { studio.change_editor_camera(action, cx); }
            })));
        }
        controls = controls.child(Label::new(format!("{:.0}%", pose.zoom * 100.)).id("diagram-generic-zoom-value"));
        let down_paint = painted.clone();
        let scroll_receipt = receipt;
        Some(div().flex().flex_col().flex_1().min_h_0().child(controls).child(
            div().id("diagram-generic-preview").aria_label("Mermaid canvas").relative().flex_1().min_h_0().min_w_0()
                .child(canvas)
                .when(raster.is_none(), |view| view.child(div().absolute().inset_0().flex().items_center().justify_center()
                    .child(Label::new("No valid preview is available.").id("diagram-generic-no-preview"))))
                .on_mouse_down(MouseButton::Middle, cx.listener({
                    let receipt = scroll_receipt.clone();
                    let painted = painted.clone();
                    move |studio, event: &MouseDownEvent, window, cx| {
                        let Some(paint) = painted.get().filter(|paint| paint.clip.contains(&event.position)) else { return; };
                        if locked || !receipt.input_current(studio, window, cx) || studio.editor_camera.generic.viewport != Some(paint.clip)
                            || studio.editor_camera.pose != paint.pose || studio.editor_camera.structural_capture_active()
                        { return; }
                        let token = Rc::new(());
                        let watch = token.clone();
                        let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                            if !window.is_window_active() && studio.editor_camera.generic.pan.as_ref().is_some_and(|pan| Rc::ptr_eq(&pan.token, &watch)) {
                                studio.editor_camera.generic.cancel_pan();
                                cx.notify();
                            }
                        });
                        studio.editor_camera.generic.pan = Some(Pan { receipt: receipt.clone(), clip: paint.clip,
                            press: event.position, initial: paint.pose, token, _activation: activation });
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                .on_scroll(cx.listener(move |studio, event: &gpui::ScrollEvent, window, cx| {
                    let delta = f64::from(event.delta.pixel_delta(window.line_height()).y.as_f32());
                    if !locked && delta.is_finite() && delta.abs() > 0.01
                        && down_paint.get().is_some_and(|paint| paint.clip.contains(&event.position) && studio.editor_camera.generic.viewport == Some(paint.clip))
                        && scroll_receipt.input_current(studio, window, cx)
                    {
                        studio.change_editor_camera(CameraAction::Zoom((delta * 0.001).exp()), cx);
                        cx.stop_propagation();
                    }
                }))
        ))
    }

    fn update_generic_pan(&mut self, receipt: &Receipt, clip: gpui::Bounds<Pixels>, cursor: gpui::Point<Pixels>,
        cancel: bool, release: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(pan) = self.editor_camera.generic.pan.as_ref() else { return; };
        if !pan.receipt.matches(receipt) { return; }
        if cancel || !pan_matches(&pan.receipt, pan.clip, receipt, clip, self.editor_camera.generic.viewport)
            || !receipt.input_current(self, window, cx) {
            self.editor_camera.generic.cancel_pan();
            cx.notify();
            return;
        }
        let next = pan_from_press(pan.initial, pan.press, cursor);
        if release { self.editor_camera.generic.cancel_pan(); }
        if self.editor_camera.pose != next {
            self.editor_camera.pose = next;
            self.editor_camera.fit_revision = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diagram::{RasterSize, RenderKey, RenderOptions};

    fn bounds(left: f32, top: f32, right: f32, bottom: f32) -> gpui::Bounds<Pixels> {
        gpui::Bounds::from_corners(gpui::point(px(left), px(top)), gpui::point(px(right), px(bottom)))
    }

    fn receipt() -> Receipt {
        let document = RenderDocumentIdentity::fresh();
        let shown = PreviewKey { render: RenderKey::new(document.clone(), 7, RenderOptions::default()),
            size: RasterSize::new(960, 720).unwrap() };
        Receipt { mount: utility_mount::MountOwner::default().attach(), native: None, host: WindowId::from(4),
            document, revision: 9, mode: ViewMode::Split, lifecycle: 3, shown: Some(shown) }
    }

    #[::core::prelude::v1::test]
    fn letterboxed_raster_maps_natural_world_units_and_fits_once() {
        let raster = preview::GenericRaster { width: 200., height: 100.,
            content: SceneRect { min: ScenePoint { x: 0.25, y: 0.1 }, max: ScenePoint { x: 0.75, y: 0.6 } } };
        let clip = bounds(10., 20., 310., 220.);
        let pose = CameraPose { center: ScenePoint { x: 100., y: 50. }, zoom: 2., fit_next: false };
        assert_eq!(image_bounds(pose, clip, raster), bounds(-240., -20., 560., 380.));
        let mut fit = CameraPose::default();
        fit.fit(Some(raster_bounds(raster)), clip);
        assert_eq!(fit.center, pose.center);
        assert!((fit.zoom - 1.26).abs() < 0.000001);
        let fitted = fit;
        fit.fit(Some(raster_bounds(raster)), bounds(0., 0., 100., 100.));
        assert_eq!(fit, fitted);
        fit.change(CameraAction::Actual);
        assert_eq!(fit.zoom, 1.);
        assert_eq!(fit.center, pose.center);
    }

    #[::core::prelude::v1::test]
    fn pan_requires_the_same_display_mount_revision_mode_and_clip() {
        let owner = receipt();
        let clip = bounds(10., 20., 310., 220.);
        assert!(pan_matches(&owner, clip, &owner.clone(), clip, Some(clip)));
        assert!(!pan_matches(&owner, clip, &owner, bounds(10., 20., 311., 220.), Some(clip)));
        assert!(!pan_matches(&owner, clip, &owner, clip, None));
        let mut changed = owner.clone();
        changed.revision += 1;
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.mode = ViewMode::Visual;
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.lifecycle += 1;
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.shown = None;
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.host = WindowId::from(5);
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.mount = utility_mount::MountOwner::default().attach();
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
        changed = owner.clone();
        changed.document = RenderDocumentIdentity::fresh();
        assert!(!pan_matches(&owner, clip, &changed, clip, Some(clip)));
    }
}
