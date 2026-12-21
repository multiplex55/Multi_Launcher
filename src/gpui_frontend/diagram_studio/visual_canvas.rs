//! Visual document editing through the shared scene and transaction controller.
use super::*;
use multi_launcher::diagram::{
    CanvasHit, CanvasMapping, ScenePoint, SceneRect, VisualObject, VisualObjectDraft,
    VisualObjectId, VisualObjectKind, VisualOperation, VisualPrimitiveShape, VisualScene,
    VisualStyle, VisualTransform, VisualTransformMode, DEFAULT_LAYER_ID,
    preview_visual_transforms, project_visual_scene, visual_canvas_hit_test,
};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

pub(super) struct CanvasState {
    selected: BTreeSet<VisualObjectId>,
    drag: Option<Drag>,
    center: ScenePoint,
    zoom: f64,
    bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(), drag: None, center: ScenePoint::default(), zoom: 1.0,
            bounds: Rc::new(Cell::new(None)),
        }
    }
}

struct Drag {
    token: Rc<()>,
    _activation: Option<Subscription>,
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: u64,
    start: ScenePoint,
    current: ScenePoint,
    objects: Vec<VisualObject>,
}

impl CanvasState {
    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }
}

fn mapping(bounds: gpui::Bounds<Pixels>, center: ScenePoint, zoom: f64) -> CanvasMapping {
    let rect = SceneRect {
        min: ScenePoint { x: bounds.origin.x.as_f32() as f64, y: bounds.origin.y.as_f32() as f64 },
        max: ScenePoint {
            x: (bounds.origin.x + bounds.size.width).as_f32() as f64,
            y: (bounds.origin.y + bounds.size.height).as_f32() as f64,
        },
    };
    CanvasMapping { viewport: rect, clip: rect, center, zoom }
}

fn point(position: gpui::Point<Pixels>) -> ScenePoint {
    ScenePoint { x: position.x.as_f32() as f64, y: position.y.as_f32() as f64 }
}

fn drag_current(drag: &Drag, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>) -> bool {
    drag.mount.matches(mount) && drag.identity == *identity && revision == Some(drag.revision)
}

fn same_drag(drag: Option<&Drag>, token: Option<&Rc<()>>) -> bool {
    drag.zip(token).is_some_and(|(drag, token)| Rc::ptr_eq(&drag.token, token))
}

fn fit_view(bounds: gpui::Bounds<Pixels>, content: SceneRect) -> Option<(ScenePoint, f64)> {
    let width = f64::from(bounds.size.width.as_f32()) - 32.0;
    let height = f64::from(bounds.size.height.as_f32()) - 32.0;
    let zoom = (width / content.width().max(1.0)).min(height / content.height().max(1.0)).min(1.0);
    let center = ScenePoint {
        x: (content.min.x + content.max.x) / 2.0,
        y: (content.min.y + content.max.y) / 2.0,
    };
    (zoom.is_finite() && zoom > 0.0 && center.x.is_finite() && center.y.is_finite()).then_some((center, zoom))
}

fn drag_objects(drag: &Drag) -> Option<Vec<VisualObject>> {
    preview_visual_transforms(&drag.objects, VisualTransformMode::Translate, drag.start, drag.current)
}

fn paint_scene(scene: &VisualScene, selected: &BTreeSet<VisualObjectId>, bounds: gpui::Bounds<Pixels>, map: CanvasMapping, window: &mut Window, app: &mut App) {
    window.paint_quad(gpui::fill(bounds, gpui::rgb(0xffffff)));
    let Ok(projection) = project_visual_scene(scene) else { return; };
    let at = |p: ScenePoint| {
        let screen = map.world_to_screen(p);
        gpui::point(px(screen.x as f32), px(screen.y as f32))
    };
    let color = |c: multi_launcher::diagram::VisualColor, opacity: f64| {
        let alpha = (f64::from(c.alpha) * opacity).clamp(0.0, 255.0) as u8;
        gpui::rgba(u32::from_be_bytes([c.red, c.green, c.blue, alpha]))
    };
    for item in projection.items {
        if item.outline.len() >= 3 {
            let mut fill = gpui::PathBuilder::fill();
            fill.move_to(at(item.outline[0]));
            for p in &item.outline[1..] { fill.line_to(at(*p)); }
            fill.close();
            if let Ok(path) = fill.build() { window.paint_path(path, color(item.style.fill, item.style.opacity)); }
        }
        for outline in std::iter::once(&item.outline).chain(item.details.iter()).chain(item.open_paths.iter()) {
            if outline.len() < 2 { continue; }
            let mut stroke = gpui::PathBuilder::stroke(px(if selected.contains(&item.object_id) { 2.0 } else { item.style.border_width.max(0.5) as f32 }));
            stroke.move_to(at(outline[0]));
            for p in &outline[1..] { stroke.line_to(at(*p)); }
            if std::ptr::eq(outline, &item.outline) { stroke.close(); }
            if let Ok(path) = stroke.build() {
                let stroke_color = if selected.contains(&item.object_id) { gpui::rgba(0x2675d8ff) } else { color(item.style.border, item.style.opacity) };
                window.paint_path(path, stroke_color);
            }
        }
        if let Some(text) = item.text {
            let frame = item.text_transform.unwrap_or(item.transform);
            let x = frame.x - frame.width / 2.0;
            let y = frame.y - text.height / 2.0;
            for (index, line) in text.lines.iter().enumerate() {
                let size = px((item.style.font_size * map.zoom).max(1.0) as f32);
                let run = gpui::TextRun {
                    len: line.text.len(), font: gpui::font(item.style.font_family.clone()),
                    color: color(item.style.border, item.style.opacity).into(),
                    background_color: None, underline: None, strikethrough: None,
                };
                let shaped = window.text_system().shape_line(line.text.clone().into(), size, &[run], None);
                let _ = shaped.paint(at(ScenePoint { x, y: y + index as f64 * text.line_height }), size, gpui::TextAlign::Left, None, window, app);
            }
        }
    }
}

impl DiagramStudio {
    fn visual_current(&self, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mount.matches(mount) && self.identity == *identity && !self.busy() && !self.pending()
            && self.input_owner_current(window, cx)
            && self.document.as_ref().and_then(DiagramDocumentController::visual_revision) == revision
            && revision.is_some()
    }

    fn add_visual_object(&mut self, kind: VisualObjectKind, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.visual_current(mount, identity, revision, window, cx) { return; }
        self.visual.cancel_drag();
        let count = self.document.as_ref().and_then(DiagramDocumentController::visual_scene).map_or(0, |scene| scene.objects.len());
        let offset = (count % 8) as f64 * 18.0;
        let transform = VisualTransform { x: self.visual.center.x + offset, y: self.visual.center.y + offset, ..VisualTransform::default() };
        let operation = VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID, transform, style: VisualStyle::default(), kind,
        });
        match self.document.as_mut().unwrap().apply_visual_transaction(&[operation]) {
            Ok(outcome) => {
                self.visual.selected = outcome.created_objects.into_iter().collect();
                self.message = None;
            }
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn visual_canvas_view(&mut self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let revision = self.document.as_ref().and_then(DiagramDocumentController::visual_revision);
        let mut scene = self.document.as_ref().and_then(DiagramDocumentController::visual_scene).cloned();
        if let (Some(scene), Some(drag)) = (&mut scene, &self.visual.drag) {
            if drag_current(drag, &mount, &identity, revision) {
                if let Some(objects) = drag_objects(drag) {
                    for object in objects {
                        if let Some(existing) = scene.objects.iter_mut().find(|item| item.id == object.id) {
                            *existing = object;
                        }
                    }
                }
            }
        }
        let selected = self.visual.selected.clone();
        let scene = Arc::new(scene);
        let bounds = self.visual.bounds.clone();
        let center = self.visual.center;
        let zoom = self.visual.zoom;
        let token = self.visual.drag.as_ref().map(|drag| drag.token.clone());
        let paint_bounds = bounds.clone();
        let painted = scene.clone();
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            paint_bounds.set(Some(bounds));
            if let Some(scene) = painted.as_ref() { paint_scene(scene, &selected, bounds, mapping(bounds, center, zoom), window, app); }
        }).w_full().h_full();
        let down_mount = mount.clone();
        let down_identity = identity.clone();
        let down_bounds = bounds.clone();
        let down_scene = scene.clone();
        let mut surface = div().id("diagram-visual-canvas").aria_label("Visual diagram canvas")
            .flex_1().min_h_0().w_full().child(canvas)
            .on_mouse_down(MouseButton::Left, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                if !studio.visual_current(&down_mount, &down_identity, revision, window, cx) { return; }
                let Some(bounds) = down_bounds.get() else { return; };
                let Some(scene) = down_scene.as_ref() else { return; };
                let Ok(projection) = project_visual_scene(scene) else { return; };
                let map = mapping(bounds, center, zoom);
                let screen = point(event.position);
                studio.visual.cancel_drag();
                let hit = visual_canvas_hit_test(&projection, projection.items.len(), &[], map, screen, 0.0);
                studio.visual.selected.clear();
                if let CanvasHit::Object(id) = hit {
                    studio.visual.selected.insert(id);
                    let Some(membership) = multi_launcher::diagram::visual_canvas_resolve_membership(scene, &studio.visual.selected) else { return; };
                    let objects = scene.objects.iter().filter(|object| membership.expanded.contains(&object.id)).cloned().collect();
                    let start = map.screen_to_world(screen);
                    let token = Rc::new(());
                    let activation_token = token.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active()
                            && same_drag(studio.visual.drag.as_ref(), Some(&activation_token))
                        {
                            studio.visual.cancel_drag();
                            cx.notify();
                        }
                    });
                    studio.visual.drag = Some(Drag {
                        token, _activation: Some(activation),
                        mount: down_mount.clone(), identity: down_identity.clone(), revision: revision.unwrap(),
                        start, current: start, objects,
                    });
                }
                cx.notify();
            }));
        let move_mount = mount.clone();
        let move_identity = identity.clone();
        let move_bounds = bounds.clone();
        let move_token = token.clone();
        surface = surface.on_mouse_move(cx.listener(move |studio, event: &gpui::MouseMoveEvent, window, cx| {
            if !same_drag(studio.visual.drag.as_ref(), move_token.as_ref()) { return; }
            let current = studio.visual.drag.as_ref().is_some_and(|drag| drag_current(drag, &studio.mount, &studio.identity, revision));
            if event.pressed_button != Some(MouseButton::Left) || !current
                || !studio.visual_current(&move_mount, &move_identity, revision, window, cx) {
                studio.visual.cancel_drag();
                cx.notify();
                return;
            }
            if let Some(bounds) = move_bounds.get() {
                if let Some(drag) = studio.visual.drag.as_mut() {
                    drag.current = mapping(bounds, center, zoom).screen_to_world(point(event.position));
                }
                cx.notify();
            }
        }));
        let up_mount = mount.clone();
        let up_identity = identity.clone();
        let up_token = token.clone();
        let out_token = token;
        surface = surface.on_mouse_up(MouseButton::Left, cx.listener(move |studio, event: &gpui::MouseUpEvent, window, cx| {
            if !same_drag(studio.visual.drag.as_ref(), up_token.as_ref()) { return; }
            let valid = studio.visual_current(&up_mount, &up_identity, revision, window, cx);
            let Some(mut drag) = studio.visual.drag.take() else { return; };
            if valid && drag_current(&drag, &studio.mount, &studio.identity, revision) {
                if let Some(bounds) = bounds.get() { drag.current = mapping(bounds, center, zoom).screen_to_world(point(event.position)); }
                if let Some(objects) = drag_objects(&drag) {
                    let operations: Vec<_> = objects.into_iter().map(VisualOperation::ReplaceObject).collect();
                    if let Some(document) = studio.document.as_mut() {
                        if let Err(error) = document.apply_visual_transaction(&operations) { studio.message = Some(error.to_string()); }
                    }
                }
            }
            cx.notify();
        })).on_mouse_up_out(MouseButton::Left, cx.listener(move |studio, _, _, cx| {
            if same_drag(studio.visual.drag.as_ref(), out_token.as_ref()) {
                studio.visual.cancel_drag();
                cx.notify();
            }
        }));
        let mut tools = div().flex().flex_wrap().gap_1();
        let fit_mount = mount.clone();
        let fit_identity = identity.clone();
        tools = tools.child(Button::new("diagram-visual-fit").label("Fit view").disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.visual_current(&fit_mount, &fit_identity, revision, window, cx) { return; }
                let Some(bounds) = studio.visual.bounds.get() else { return; };
                let Some(content) = studio.document.as_ref()
                    .and_then(DiagramDocumentController::visual_scene)
                    .and_then(|scene| project_visual_scene(scene).ok())
                    .and_then(|projection| projection.bounds) else { return; };
                if let Some((center, zoom)) = fit_view(bounds, content) {
                    studio.visual.cancel_drag();
                    studio.visual.center = center;
                    studio.visual.zoom = zoom;
                    cx.notify();
                }
            })));
        for (label, shape) in [
            ("Rectangle", VisualPrimitiveShape::Rectangle),
            ("Rounded", VisualPrimitiveShape::RoundRect),
            ("Diamond", VisualPrimitiveShape::Diamond),
            ("Circle", VisualPrimitiveShape::Circle),
            ("Ellipse", VisualPrimitiveShape::Ellipse),
            ("Cylinder", VisualPrimitiveShape::Cylinder),
            ("Parallelogram", VisualPrimitiveShape::Parallelogram),
            ("Triangle", VisualPrimitiveShape::Triangle),
        ] {
            let mount = mount.clone();
            let identity = identity.clone();
            tools = tools.child(Button::new(label).label(label).disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
                studio.add_visual_object(VisualObjectKind::Primitive { shape }, &mount, &identity, revision, window, cx);
            })));
        }
        let text_mount = mount.clone();
        let text_identity = identity.clone();
        tools = tools.child(Button::new("diagram-visual-add-text").label("Add text").disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
            studio.add_visual_object(VisualObjectKind::Text { text: "New text".into() }, &text_mount, &text_identity, revision, window, cx);
        })));
        div().flex().flex_col().flex_1().min_h_0().min_w_0().gap_1().child(tools).child(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn visual_creation_drag_history_and_stale_release() {
        let mut document = DiagramDocumentController::new();
        assert_eq!(document.request_new_visual().unwrap(), TransitionOutcome::Applied);
        let outcome = document.apply_visual_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform::default(),
            style: VisualStyle::default(),
            kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        })]).unwrap();
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let revision = document.visual_revision().unwrap();
        let drag = Drag {
            token: Rc::new(()), _activation: None,
            mount: mount.clone(), identity: identity.clone(), revision,
            start: ScenePoint::default(), current: ScenePoint { x: 20.0, y: 10.0 },
            objects: document.visual_scene().unwrap().objects.iter()
                .filter(|object| object.id == outcome.created_objects[0]).cloned().collect(),
        };
        assert!(drag_current(&drag, &mount, &identity, Some(revision)));
        assert!(same_drag(Some(&drag), Some(&drag.token)));
        assert!(!same_drag(Some(&drag), Some(&Rc::new(()))));
        assert!(!same_drag(Some(&drag), None));
        assert!(!drag_current(&drag, &mount, &RenderDocumentIdentity::fresh(), Some(revision)));
        let operations: Vec<_> = drag_objects(&drag).unwrap().into_iter().map(VisualOperation::ReplaceObject).collect();
        document.apply_visual_transaction(&operations).unwrap();
        assert!(!drag_current(&drag, &mount, &identity, document.visual_revision()));
        let object_x = |document: &DiagramDocumentController| {
            document.visual_scene().unwrap().objects.iter()
                .find(|object| object.id == outcome.created_objects[0]).unwrap().transform.x
        };
        assert_eq!(object_x(&document), 20.0);
        assert!(document.undo().unwrap());
        assert_eq!(object_x(&document), 0.0);
        assert!(document.redo().unwrap());
        assert_eq!(object_x(&document), 20.0);
        assert_eq!(document.request_new().unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.authoring_kind(), Some(DiagramAuthoringKind::Visual));
    }

    #[::core::prelude::v1::test]
    fn fit_view_centers_distant_content() {
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.0), px(0.0)), gpui::point(px(400.0), px(300.0)));
        let content = SceneRect {
            min: ScenePoint { x: 1000.0, y: -1000.0 },
            max: ScenePoint { x: 1800.0, y: -600.0 },
        };
        let (center, zoom) = fit_view(bounds, content).unwrap();
        assert_eq!(center, ScenePoint { x: 1400.0, y: -800.0 });
        let map = mapping(bounds, center, zoom);
        assert!(map.contains_screen_point(map.world_to_screen(content.min)));
        assert!(map.contains_screen_point(map.world_to_screen(content.max)));
    }

    #[::core::prelude::v1::test]
    fn visual_save_and_open_preserve_scene() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("visual.mld");
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        document.apply_visual_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(),
            style: VisualStyle::default(),
            kind: VisualObjectKind::Text { text: "Example".into() },
        })]).unwrap();
        let scene = document.visual_scene().unwrap().clone();
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        assert_eq!(reopened.request_open(path).unwrap(), TransitionOutcome::Applied);
        assert_eq!(reopened.visual_scene(), Some(&scene));
    }
}
