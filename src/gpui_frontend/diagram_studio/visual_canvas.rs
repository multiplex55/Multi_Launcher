//! Visual document editing through the shared scene and transaction controller.
use super::*;
use multi_launcher::diagram::{
    CanvasHit, CanvasMapping, ScenePoint, SceneRect, VisualObject, VisualObjectDraft,
    VisualLayerId, VisualObjectId, VisualObjectKind, VisualOperation, VisualPrimitiveShape, VisualScene,
    VisualStyle, VisualTransform, VisualTransformMode, DEFAULT_LAYER_ID,
    preview_visual_transforms, project_visual_scene, visual_canvas_hit_test,
    VisualAnchor, VisualConnector, VisualConnectorDirection, VisualConnectorEndpoint,
    VisualConnectorRoute, VisualColor, VisualOwnedLabel, VisualManualRoute, VisualRoutePoint,
    MAX_VISUAL_CONNECTOR_POINTS, MAX_VISUAL_COORDINATE_ABS, MAX_VISUAL_LAYERS, TITLE_OBJECT_ID,
};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};
mod assets;

pub(super) struct CanvasState {
    selected: BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    drag: Option<Drag>,
    center: ScenePoint,
    zoom: f64,
    bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    properties: Option<Properties>,
    assets: assets::Cache,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(), primary: None, drag: None, center: ScenePoint::default(), zoom: 1.0,
            bounds: Rc::new(Cell::new(None)), properties: None, assets: assets::Cache::default(),
        }
    }
}

struct Properties {
    token: Rc<()>,
    id: VisualObjectId,
    revision: u64,
    fields: Vec<Entity<TextareaState>>,
    initial: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerAction {
    Add,
    Back,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerIntent {
    Add { index: usize },
    Move { object: VisualObjectId, layer: VisualLayerId, from: usize, to: usize },
}

fn layer_intent(
    scene: &VisualScene,
    selected: &BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    action: LayerAction,
) -> Option<LayerIntent> {
    if action == LayerAction::Add {
        return (scene.layers.len() < MAX_VISUAL_LAYERS)
            .then_some(LayerIntent::Add { index: scene.layers.len() });
    }
    let object = primary.filter(|id| selected.contains(id))
        .or_else(|| selected.last().copied())?;
    let layer = scene.objects.iter().find(|item| item.id == object)?.layer_id;
    let from = scene.layers.iter().position(|item| item.id == layer)?;
    let to = match action {
        LayerAction::Back => from.checked_sub(1)?,
        LayerAction::Forward => from.checked_add(1).filter(|index| *index < scene.layers.len())?,
        LayerAction::Add => return None,
    };
    Some(LayerIntent::Move { object, layer, from, to })
}

impl LayerIntent {
    fn operation(self) -> VisualOperation {
        match self {
            Self::Add { index } => VisualOperation::AddLayer {
                name: format!("Layer {}", index + 1), to_index: index,
            },
            Self::Move { layer, to, .. } => VisualOperation::MoveLayer { id: layer, to_index: to },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteAction {
    Add,
    Remove,
    Reset,
}

#[derive(Clone, PartialEq)]
struct RouteIntent {
    id: VisualObjectId,
    connector: VisualConnector,
    route: Option<VisualManualRoute>,
}

impl RouteIntent {
    fn operation(self) -> VisualOperation {
        VisualOperation::SetConnectorManualRoute { id: self.id, route: self.route }
    }
}

#[derive(Clone)]
struct RouteRequest {
    selected: BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    revision: u64,
    action: RouteAction,
    intent: RouteIntent,
}

impl RouteRequest {
    fn current(&self, scene: &VisualScene, selected: &BTreeSet<VisualObjectId>, primary: Option<VisualObjectId>, revision: Option<u64>) -> bool {
        revision == Some(self.revision)
            && self.selected == *selected && self.primary == primary
            && route_intent(scene, selected, primary, self.action).as_ref() == Some(&self.intent)
    }
}

fn route_intent(
    scene: &VisualScene,
    selected: &BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    action: RouteAction,
) -> Option<RouteIntent> {
    let id = primary.filter(|id| selected.contains(id)).or_else(|| selected.last().copied())?;
    let object = scene.objects.iter().find(|object| object.id == id)?;
    let VisualObjectKind::Connector { connector } = &object.kind else { return None; };
    let route = match action {
        RouteAction::Add => {
            let projection = project_visual_scene(scene).ok()?;
            let item = projection.items.iter().find(|item| item.object_id == id)?;
            let VisualManualRoute::Polyline { mut points } =
                multi_launcher::diagram::seed_manual_route(connector, item)? else { return None; };
            if points.len() >= MAX_VISUAL_CONNECTOR_POINTS { return None; }
            let end = item.open_paths.first()?.last()?;
            let last = points.last()?;
            let next = if (last.x - end.x).hypot(last.y - end.y) < 1e-9 {
                VisualRoutePoint { x: last.x + if last.x > 0.0 { -16.0 } else { 16.0 }, y: last.y }
            } else {
                VisualRoutePoint { x: (last.x + end.x) / 2.0, y: (last.y + end.y) / 2.0 }
            };
            points.push(next);
            if points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()
                || point.x.abs() > MAX_VISUAL_COORDINATE_ABS || point.y.abs() > MAX_VISUAL_COORDINATE_ABS) {
                return None;
            }
            Some(VisualManualRoute::Polyline { points })
        }
        RouteAction::Remove => {
            let Some(VisualManualRoute::Polyline { mut points }) = connector.manual_route.clone() else { return None; };
            points.pop()?;
            (!points.is_empty()).then_some(VisualManualRoute::Polyline { points })
        }
        RouteAction::Reset => {
            connector.manual_route.as_ref()?;
            None
        }
    };
    Some(RouteIntent { id, connector: connector.clone(), route })
}

fn connector_anchor(object: &VisualObject, target: &VisualObject) -> VisualAnchor {
    let dx = target.transform.x - object.transform.x;
    let dy = target.transform.y - object.transform.y;
    let angle = -object.transform.rotation_degrees.to_radians();
    let (sin, cos) = angle.sin_cos();
    let x = dx * cos - dy * sin;
    let y = dx * sin + dy * cos;
    let octant = ((y.atan2(x) + std::f64::consts::FRAC_PI_8)
        .rem_euclid(std::f64::consts::TAU) / std::f64::consts::FRAC_PI_4).floor() as u8;
    match octant {
        0 => VisualAnchor::East, 1 => VisualAnchor::SouthEast, 2 => VisualAnchor::South,
        3 => VisualAnchor::SouthWest, 4 => VisualAnchor::West, 5 => VisualAnchor::NorthWest,
        6 => VisualAnchor::North, _ => VisualAnchor::NorthEast,
    }
}

fn parse_color(value: &str) -> Option<VisualColor> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() != 8 || !hex.is_ascii() { return None; }
    let bytes = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some(VisualColor::rgba(bytes[0], bytes[1], bytes[2], bytes[3]))
}

fn color_text(color: VisualColor) -> String {
    format!("#{:02X}{:02X}{:02X}{:02X}", color.red, color.green, color.blue, color.alpha)
}

fn property_changed(value: &str, initial: &str, composing: bool) -> bool {
    composing || value != initial
}

fn connector_draft(scene: &VisualScene, selection: &BTreeSet<VisualObjectId>) -> Option<VisualObjectDraft> {
    let objects: Vec<_> = scene.objects.iter().filter(|object| selection.contains(&object.id)
        && !matches!(object.kind, VisualObjectKind::Connector { .. })).collect();
    if selection.len() != 2 || objects.len() != 2 { return None; }
    let connector = VisualConnector {
        from: VisualConnectorEndpoint { object_id: objects[0].id, anchor: connector_anchor(objects[0], objects[1]) },
        to: VisualConnectorEndpoint { object_id: objects[1].id, anchor: connector_anchor(objects[1], objects[0]) },
        route: VisualConnectorRoute::Elbow, direction: VisualConnectorDirection::Forward,
        label: String::new(), manual_route: None,
    };
    Some(VisualObjectDraft {
        layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(), style: VisualStyle::default(),
        kind: VisualObjectKind::Connector { connector },
    })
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
    pub(super) fn reset_for_document(&mut self) {
        // The retired cache still owns any outstanding hydration receipt.
        // Keep it until that worker completes, even when the document changes.
        let assets = std::mem::take(&mut self.assets);
        *self = Self { assets, ..Self::default() };
    }

    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    pub(super) fn cancel_edit(&mut self) {
        self.cancel_drag();
        self.properties = None;
        self.selected.clear();
        self.primary = None;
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

fn paint_scene(scene: &VisualScene, selected: &BTreeSet<VisualObjectId>, images: &assets::Images, bounds: gpui::Bounds<Pixels>, map: CanvasMapping, window: &mut Window, app: &mut App) {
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
        let mut image_painted = false;
        if let Some(asset) = item.image_asset.as_ref() {
            if let Some(image) = images.get(&assets::image_key(asset.id(), item.transform, item.style.opacity)) {
                let transform = item.transform;
                let (width, height) = assets::image_extent(transform);
                let min = at(ScenePoint { x: transform.x - width / 2.0, y: transform.y - height / 2.0 });
                let max = at(ScenePoint { x: transform.x + width / 2.0, y: transform.y + height / 2.0 });
                image_painted = window.paint_image(bounds, gpui::Bounds::from_corners(min, max), gpui::Corners::default(), image.clone(), 0, false).is_ok();
            }
        }
        if !image_painted && item.outline.len() >= 3 {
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
    pub(super) fn visual_asset_importing(&self) -> bool {
        self.visual.assets.importing.is_some()
    }

    pub(super) fn set_visual_properties_readonly(&self, readonly: bool, cx: &mut Context<Self>) {
        if let Some(properties) = &self.visual.properties {
            for field in &properties.fields {
                field.update(cx, |field, cx| field.set_readonly(readonly, cx));
            }
        }
    }

    pub(super) fn visual_properties_dirty(&self, cx: &App) -> bool {
        self.visual.properties.as_ref().is_some_and(|properties| {
            properties.fields.iter().zip(&properties.initial).any(|(field, initial)| {
                let field = field.read(cx);
                property_changed(field.value().as_str(), initial, field.has_active_composition())
            })
        })
    }

    pub(super) fn settle_visual_properties(&mut self, cx: &mut Context<Self>) -> bool {
        if self.visual.properties.is_some() {
            self.message = Some("Apply or cancel object properties first.".into());
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn rebind_visual_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(properties) = self.visual.properties.as_ref() else { return; };
        let id = properties.id;
        let revision = properties.revision;
        let initial = properties.initial.clone();
        let values: Vec<_> = properties.fields.iter().map(|field| field.read(cx).value()).collect();
        self.open_visual_properties(id, window, cx);
        if let Some(properties) = self.visual.properties.as_mut().filter(|p| p.id == id && p.revision == revision) {
            properties.initial = initial;
            for (field, value) in properties.fields.iter().zip(values) {
                field.update(cx, |field, cx| field.set_value(value, window, cx));
            }
        }
        self.set_visual_properties_readonly(self.busy() || self.pending(), cx);
    }

    pub(super) fn visual_property_focused(&self, window: &Window, cx: &App) -> bool {
        self.visual.properties.as_ref().is_some_and(|properties| {
            properties.fields.iter().any(|field| field.focus_handle(cx).is_focused(window))
        })
    }

    fn visual_properties_view(&self, locked: bool, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let properties = self.visual.properties.as_ref()?;
        let mut form = div().flex().flex_col().gap_1().child(Label::new("Object properties"));
        for (label, field) in ["X", "Y", "Width", "Height", "Rotation", "Fill #RRGGBBAA", "Border #RRGGBBAA", "Text / label", "Border width", "Opacity", "Route (straight / elbow / curved)", "Arrows (none / forward / reverse / both)"]
            .into_iter().zip(&properties.fields) {
            form = form.child(div().flex().gap_1().child(Label::new(label)).child(Textarea::new(field).disabled(locked)));
        }
        let id = properties.id;
        let revision = properties.revision;
        let token = properties.token.clone();
        let cancel_token = token.clone();
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        Some(form.child(Button::new("diagram-visual-apply-properties").label("Apply properties").disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if studio.visual_current(&mount, &identity, Some(revision), window, cx)
                    && studio.visual.properties.as_ref().is_some_and(|p| p.id == id && p.revision == revision && Rc::ptr_eq(&p.token, &token)) {
                    studio.apply_visual_properties(window, cx);
                }
            })))
            .child(Button::new("diagram-visual-cancel-properties").label("Cancel").disabled(locked)
                .on_click(cx.listener(move |studio, _, _, cx| {
                    if !studio.busy() && studio.visual.properties.as_ref().is_some_and(|p| Rc::ptr_eq(&p.token, &cancel_token)) {
                        studio.visual.properties = None;
                        cx.notify();
                    }
                }))))
    }

    fn visual_apply(&mut self, operations: &[VisualOperation]) {
        self.visual.cancel_drag();
        if let Some(document) = self.document.as_mut() {
            match document.apply_visual_transaction(operations) {
                Ok(outcome) => {
                    self.visual.properties = None;
                    if !outcome.created_objects.is_empty() {
                        self.visual.primary = outcome.created_objects.last().copied();
                        self.visual.selected = outcome.created_objects.into_iter().collect();
                    }
                    self.message = None;
                }
                Err(error) => self.message = Some(error.to_string()),
            }
        }
    }

    pub(super) fn open_visual_properties(&mut self, id: VisualObjectId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_ref() else { return; };
        let Some(revision) = document.visual_revision() else { return; };
        let Some(object) = document.visual_scene().and_then(|scene| scene.objects.iter().find(|object| object.id == id)) else { return; };
        let transform = object.transform;
        let label = match &object.kind {
            VisualObjectKind::Text { text } => text.clone(),
            VisualObjectKind::Container { label } | VisualObjectKind::Swimlane { label, .. } => label.clone(),
            VisualObjectKind::Connector { connector } => connector.label.clone(),
            _ => object.owned_label.as_ref().map_or_else(String::new, |label| label.text.clone()),
        };
        let mut values = vec![
            transform.x.to_string(), transform.y.to_string(), transform.width.to_string(),
            transform.height.to_string(), transform.rotation_degrees.to_string(),
            color_text(object.style.fill), color_text(object.style.border), label,
            object.style.border_width.to_string(), object.style.opacity.to_string(),
        ];
        if let VisualObjectKind::Connector { connector } = &object.kind {
            values.push(match connector.route {
                VisualConnectorRoute::Straight => "straight", VisualConnectorRoute::Elbow => "elbow", VisualConnectorRoute::Curved => "curved",
            }.into());
            values.push(match connector.direction {
                VisualConnectorDirection::None => "none", VisualConnectorDirection::Forward => "forward",
                VisualConnectorDirection::Reverse => "reverse", VisualConnectorDirection::Both => "both",
            }.into());
        }
        let fields = values.iter().map(|value| {
            let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4));
            field.update(cx, |field, cx| field.set_value(value.clone(), window, cx));
            field
        }).collect();
        self.visual.properties = Some(Properties { token: Rc::new(()), id, revision, fields, initial: values });
    }

    fn apply_visual_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(properties) = self.visual.properties.as_ref() else { return; };
        if self.visual.selected.len() != 1 || !self.visual.selected.contains(&properties.id) { return; }
        let Some(document) = self.document.as_ref() else { return; };
        if document.visual_revision() != Some(properties.revision) { return; }
        if properties.fields.iter().any(|field| field.read(cx).has_active_composition()) { return; }
        let values: Vec<_> = properties.fields.iter().map(|field| field.read(cx).value().to_string()).collect();
        let numbers: Option<Vec<f64>> = values[..5].iter().map(|value| value.trim().parse::<f64>().ok().filter(|n| n.is_finite())).collect();
        let Some(numbers) = numbers else {
            self.message = Some("Enter finite numbers for position, size and rotation.".into());
            cx.notify();
            return;
        };
        let Some(fill) = parse_color(&values[5]) else { self.message = Some("Use #RRGGBBAA for fill.".into()); cx.notify(); return; };
        let Some(border) = parse_color(&values[6]) else { self.message = Some("Use #RRGGBBAA for border.".into()); cx.notify(); return; };
        let Some(border_width) = values[8].trim().parse::<f64>().ok().filter(|n| n.is_finite()) else {
            self.message = Some("Enter a finite border width.".into()); cx.notify(); return;
        };
        let Some(opacity) = values[9].trim().parse::<f64>().ok().filter(|n| n.is_finite()) else {
            self.message = Some("Enter a finite opacity.".into()); cx.notify(); return;
        };
        let Some(mut object) = document.visual_scene().and_then(|scene| scene.objects.iter().find(|object| object.id == properties.id)).cloned() else { return; };
        object.transform = VisualTransform {
            x: numbers[0], y: numbers[1], width: numbers[2], height: numbers[3], rotation_degrees: numbers[4],
        };
        object.style.fill = fill;
        object.style.border = border;
        object.style.border_width = border_width;
        object.style.opacity = opacity;
        match &mut object.kind {
            VisualObjectKind::Text { text } => *text = values[7].clone(),
            VisualObjectKind::Container { label } | VisualObjectKind::Swimlane { label, .. } => *label = values[7].clone(),
            VisualObjectKind::Connector { connector } => {
                let route = match values[10].trim().to_ascii_lowercase().as_str() {
                    "straight" => VisualConnectorRoute::Straight, "elbow" => VisualConnectorRoute::Elbow,
                    "curved" => VisualConnectorRoute::Curved,
                    _ => { self.message = Some("Choose straight, elbow or curved.".into()); cx.notify(); return; }
                };
                let direction = match values[11].trim().to_ascii_lowercase().as_str() {
                    "none" => VisualConnectorDirection::None, "forward" => VisualConnectorDirection::Forward,
                    "reverse" => VisualConnectorDirection::Reverse, "both" => VisualConnectorDirection::Both,
                    _ => { self.message = Some("Choose none, forward, reverse or both.".into()); cx.notify(); return; }
                };
                if connector.route != route { connector.manual_route = None; }
                connector.route = route;
                connector.direction = direction;
                connector.label = values[7].clone();
            }
            VisualObjectKind::Primitive { .. } => {
                object.owned_label = (!values[7].is_empty()).then(|| VisualOwnedLabel {
                    text: values[7].clone(),
                    style: object.owned_label.as_ref().map_or_else(|| object.style.clone(), |label| label.style.clone()),
                });
            }
            _ => {}
        }
        let _ = window;
        self.visual_apply(&[VisualOperation::ReplaceObject(object)]);
        cx.notify();
    }

    fn visual_connect_selected(&mut self, selection: &BTreeSet<VisualObjectId>) {
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return; };
        if let Some(draft) = connector_draft(scene, selection) {
            self.visual_apply(&[VisualOperation::AddObject(draft)]);
        }
    }

    fn visual_group_selected(&mut self, selection: &BTreeSet<VisualObjectId>) {
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return; };
        let Some(membership) = multi_launcher::diagram::visual_canvas_resolve_membership(scene, selection) else { return; };
        if membership.roots.len() < 2 || membership.roots.contains(&TITLE_OBJECT_ID) || membership.roots.len() != selection.len() { return; }
        let Ok(projection) = project_visual_scene(scene) else { return; };
        let Some(bounds) = multi_launcher::diagram::visual_canvas_selection_bounds(scene, &projection, selection, projection.items.len()) else { return; };
        let frame = VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform {
                x: (bounds.min.x + bounds.max.x) / 2.0, y: (bounds.min.y + bounds.max.y) / 2.0,
                width: (bounds.width() + 40.0).max(40.0), height: (bounds.height() + 64.0).max(64.0), rotation_degrees: 0.0,
            },
            style: VisualStyle { fill: VisualColor::rgba(84, 130, 176, 48), ..VisualStyle::default() },
            kind: VisualObjectKind::Container { label: "Group".into() },
        };
        self.visual_apply(&[VisualOperation::Group { frame, members: membership.roots }]);
    }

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
                self.visual.primary = outcome.created_objects.last().copied();
                self.visual.selected = outcome.created_objects.into_iter().collect();
                self.message = None;
            }
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn visual_canvas_view(&mut self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        self.hydrate_visual_assets(cx);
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
        let images = self.visual.assets.images.clone();
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            paint_bounds.set(Some(bounds));
            if let Some(scene) = painted.as_ref() { paint_scene(scene, &selected, &images, bounds, mapping(bounds, center, zoom), window, app); }
        }).w_full().h_full();
        let down_mount = mount.clone();
        let down_identity = identity.clone();
        let down_bounds = bounds.clone();
        let down_scene = scene.clone();
        let mut surface = div().id("diagram-visual-canvas").aria_label("Visual diagram canvas")
            .flex_1().min_h_0().w_full().child(canvas)
            .on_mouse_down(MouseButton::Left, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                if !studio.visual_current(&down_mount, &down_identity, revision, window, cx) { return; }
                if !studio.settle_visual_properties(cx) { return; }
                let Some(bounds) = down_bounds.get() else { return; };
                let Some(scene) = down_scene.as_ref() else { return; };
                let Ok(projection) = project_visual_scene(scene) else { return; };
                let map = mapping(bounds, center, zoom);
                let screen = point(event.position);
                studio.visual.cancel_drag();
                let hit = visual_canvas_hit_test(&projection, projection.items.len(), &[], map, screen, 0.0);
                studio.visual.properties = None;
                if !event.modifiers.shift {
                    studio.visual.selected.clear();
                    studio.visual.primary = None;
                }
                if let CanvasHit::Object(id) = hit {
                    if event.modifiers.shift && studio.visual.selected.contains(&id) {
                        studio.visual.selected.remove(&id);
                        if studio.visual.primary == Some(id) {
                            studio.visual.primary = studio.visual.selected.last().copied();
                        }
                        cx.notify();
                        return;
                    }
                    studio.visual.selected.insert(id);
                    studio.visual.primary = Some(id);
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
        let image_mount = mount.clone();
        let image_identity = identity.clone();
        tools = tools.child(Button::new("diagram-visual-import-image").label("Import image…").disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.visual_current(&image_mount, &image_identity, revision, window, cx)
                    || !studio.settle_visual_properties(cx) { return; }
                studio.import_visual_asset(window, cx);
            })));
        for (label, dx, dy, factor) in [
            ("←", -80.0, 0.0, 1.0), ("→", 80.0, 0.0, 1.0),
            ("↑", 0.0, -80.0, 1.0), ("↓", 0.0, 80.0, 1.0),
            ("Zoom in", 0.0, 0.0, 1.25), ("Zoom out", 0.0, 0.0, 0.8),
        ] {
            let mount = mount.clone();
            let identity = identity.clone();
            tools = tools.child(Button::new(label).label(label).disabled(locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.visual_current(&mount, &identity, revision, window, cx) { return; }
                    studio.visual.cancel_drag();
                    studio.visual.center.x += dx / studio.visual.zoom;
                    studio.visual.center.y += dy / studio.visual.zoom;
                    studio.visual.zoom = (studio.visual.zoom * factor).clamp(0.000001, 8.0);
                    cx.notify();
                })));
        }
        let selection = self.visual.selected.clone();
        let primary = self.visual.primary;
        for (label, action) in [
            ("Add layer", LayerAction::Add),
            ("Layer back", LayerAction::Back),
            ("Layer forward", LayerAction::Forward),
        ] {
            let intent = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                .and_then(|scene| layer_intent(scene, &selection, primary, action));
            let mount = mount.clone();
            let identity = identity.clone();
            let selection = selection.clone();
            let disabled = locked || self.visual.properties.is_some() || self.visual.drag.is_some() || intent.is_none();
            tools = tools.child(Button::new(label).label(label).disabled(disabled)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.visual_current(&mount, &identity, revision, window, cx)
                        || studio.visual.selected != selection || studio.visual.primary != primary
                        || studio.visual.drag.is_some() || !studio.settle_visual_properties(cx) {
                        return;
                    }
                    let current = studio.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                        .and_then(|scene| layer_intent(scene, &selection, primary, action));
                    if let Some(intent) = intent.filter(|intent| Some(*intent) == current) {
                        studio.visual_apply(&[intent.operation()]);
                        cx.notify();
                    }
                })));
        }
        let route_object = primary.filter(|id| selection.contains(id)).or_else(|| selection.last().copied());
        let connector_selected = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .and_then(|scene| scene.objects.iter().find(|object| Some(object.id) == route_object))
            .is_some_and(|object| matches!(object.kind, VisualObjectKind::Connector { .. }));
        if connector_selected {
            for (label, action) in [
                ("Add bend", RouteAction::Add),
                ("Remove last bend", RouteAction::Remove),
                ("Reset automatic", RouteAction::Reset),
            ] {
                let request = revision.and_then(|revision| {
                    let intent = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                        .and_then(|scene| route_intent(scene, &selection, primary, action))?;
                    Some(RouteRequest { selected: selection.clone(), primary, revision, action, intent })
                });
                let mount = mount.clone();
                let identity = identity.clone();
                let disabled = locked || self.visual.properties.is_some() || self.visual.drag.is_some() || request.is_none();
                tools = tools.child(Button::new(label).label(label).disabled(disabled)
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if !studio.visual_current(&mount, &identity, revision, window, cx)
                            || studio.visual.drag.is_some() || !studio.settle_visual_properties(cx) {
                            return;
                        }
                        let Some(request) = request.as_ref() else { return; };
                        let Some(document) = studio.document.as_ref() else { return; };
                        if document.visual_scene().is_some_and(|scene| request.current(
                            scene, &studio.visual.selected, studio.visual.primary, document.visual_revision(),
                        )) {
                            studio.visual_apply(&[request.intent.clone().operation()]);
                            cx.notify();
                        }
                    })));
            }
        }
        let can_connect = selection.len() == 2;
        for (label, action, enabled) in [
            ("Connect", 0, can_connect),
            ("Group", 1, selection.len() >= 2),
            ("Ungroup", 2, selection.len() == 1),
            ("Properties", 3, selection.len() == 1),
            ("Delete selection", 4, !selection.is_empty()),
        ] {
            let mount = mount.clone();
            let identity = identity.clone();
            let selection = selection.clone();
            tools = tools.child(Button::new(label).label(label).disabled(locked || !enabled)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.visual_current(&mount, &identity, revision, window, cx)
                        || studio.visual.selected != selection { return; }
                    if !studio.settle_visual_properties(cx) { return; }
                    match action {
                        0 => studio.visual_connect_selected(&selection),
                        1 => studio.visual_group_selected(&selection),
                        2 => {
                            if let Some(id) = selection.first().copied() {
                                let is_frame = studio.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                                    .and_then(|scene| scene.objects.iter().find(|object| object.id == id))
                                    .is_some_and(|object| matches!(object.kind, VisualObjectKind::Container { .. } | VisualObjectKind::Swimlane { .. }));
                                if is_frame { studio.visual_apply(&[VisualOperation::Ungroup(id)]); }
                            }
                        }
                        3 => { if let Some(id) = selection.first().copied() { studio.open_visual_properties(id, window, cx); } }
                        4 => {
                            let ids: Vec<_> = selection.iter().copied().filter(|id| *id != TITLE_OBJECT_ID).collect();
                            if !ids.is_empty() {
                                studio.visual_apply(&[VisualOperation::DeleteSelection(ids)]);
                                studio.visual.selected.clear();
                                studio.visual.primary = None;
                            }
                        }
                        _ => {}
                    }
                    cx.notify();
                })));
        }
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
                if !studio.settle_visual_properties(cx) { return; }
                studio.add_visual_object(VisualObjectKind::Primitive { shape }, &mount, &identity, revision, window, cx);
            })));
        }
        let text_mount = mount.clone();
        let text_identity = identity.clone();
        tools = tools.child(Button::new("diagram-visual-add-text").label("Add text").disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
            if !studio.settle_visual_properties(cx) { return; }
            studio.add_visual_object(VisualObjectKind::Text { text: "New text".into() }, &text_mount, &text_identity, revision, window, cx);
        })));
        div().flex().flex_col().flex_1().min_h_0().min_w_0().gap_1().child(tools)
            .when_some(self.visual_properties_view(locked, cx), |view, properties| {
                view.child(div().id("diagram-visual-properties").max_h(px(240.)).overflow_y_scroll().child(properties))
            })
            .child(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route_test_document() -> (DiagramDocumentController, VisualObjectId) {
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        let draft = |x| VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform { x, ..VisualTransform::default() },
            style: VisualStyle::default(),
            kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        };
        let objects = document.apply_visual_transaction(&[
            VisualOperation::AddObject(draft(-400.0)), VisualOperation::AddObject(draft(400.0)),
        ]).unwrap().created_objects;
        let selected = objects.into_iter().collect();
        let connector = connector_draft(document.visual_scene().unwrap(), &selected).unwrap();
        let id = document.apply_visual_transaction(&[VisualOperation::AddObject(connector)]).unwrap().created_objects[0];
        (document, id)
    }

    #[::core::prelude::v1::test]
    fn connector_route_actions_are_bound_to_revision_selection_and_undo() {
        let (mut document, id) = route_test_document();
        let selected = BTreeSet::from([id]);
        let scene = document.visual_scene().unwrap();
        let add = route_intent(scene, &selected, Some(id), RouteAction::Add).unwrap();
        let VisualObjectKind::Connector { connector } = &scene.objects.iter().find(|object| object.id == id).unwrap().kind else { panic!("expected connector"); };
        let projection = project_visual_scene(scene).unwrap();
        let item = projection.items.iter().find(|item| item.object_id == id).unwrap();
        let Some(VisualManualRoute::Polyline { points: seed }) = multi_launcher::diagram::seed_manual_route(connector, item) else { panic!("expected polyline"); };
        let Some(VisualManualRoute::Polyline { points }) = &add.route else { panic!("expected polyline"); };
        assert_eq!(points.len(), seed.len() + 1);
        let end = item.open_paths[0].last().unwrap();
        let last = seed.last().unwrap();
        assert_eq!(points.last().unwrap().x, if (last.x - end.x).hypot(last.y - end.y) < 1e-9 {
            last.x + if last.x > 0.0 { -16.0 } else { 16.0 }
        } else { (last.x + end.x) / 2.0 });
        let request = RouteRequest {
            selected: selected.clone(), primary: Some(id), revision: document.visual_revision().unwrap(),
            action: RouteAction::Add, intent: add.clone(),
        };
        assert!(request.current(scene, &selected, Some(id), document.visual_revision()));
        assert!(!request.current(scene, &BTreeSet::new(), None, document.visual_revision()));
        assert!(!request.current(scene, &selected, None, document.visual_revision()));
        document.apply_visual_transaction(&[add.operation()]).unwrap();
        let scene = document.visual_scene().unwrap();
        assert!(!request.current(scene, &selected, Some(id), document.visual_revision()));
        let remove = route_intent(scene, &selected, Some(id), RouteAction::Remove).unwrap();
        document.apply_visual_transaction(&[remove.operation()]).unwrap();
        let reset = route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Reset).unwrap();
        document.apply_visual_transaction(&[reset.operation()]).unwrap();
        assert!(route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Reset).is_none());
        assert!(document.undo().unwrap());
        assert!(route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Reset).is_some());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("route.mld");
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        assert_eq!(reopened.request_open(path).unwrap(), TransitionOutcome::Applied);
        assert_eq!(reopened.visual_scene(), document.visual_scene());
        let projection = project_visual_scene(reopened.visual_scene().unwrap()).unwrap();
        assert!(projection.items.iter().any(|item| item.object_id == id && !item.open_paths.is_empty()));
    }

    #[::core::prelude::v1::test]
    fn connector_route_actions_respect_cubic_and_point_limit() {
        let (mut document, id) = route_test_document();
        let selected = BTreeSet::from([id]);
        let single = VisualManualRoute::Polyline { points: vec![VisualRoutePoint { x: 0.0, y: 20.0 }] };
        document.apply_visual_transaction(&[VisualOperation::SetConnectorManualRoute { id, route: Some(single) }]).unwrap();
        let remove = route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Remove).unwrap();
        assert!(remove.route.is_none());
        document.apply_visual_transaction(&[remove.operation()]).unwrap();
        assert!(route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Remove).is_none());
        let full = VisualManualRoute::Polyline {
            points: (0..MAX_VISUAL_CONNECTOR_POINTS).map(|i| VisualRoutePoint { x: i as f64, y: 20.0 }).collect(),
        };
        document.apply_visual_transaction(&[VisualOperation::SetConnectorManualRoute { id, route: Some(full) }]).unwrap();
        assert!(route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Add).is_none());
        let mut object = document.visual_scene().unwrap().objects.iter().find(|object| object.id == id).unwrap().clone();
        let VisualObjectKind::Connector { connector } = &mut object.kind else { panic!("expected connector"); };
        connector.route = VisualConnectorRoute::Curved;
        connector.manual_route = Some(VisualManualRoute::Cubic {
            control1: VisualRoutePoint { x: -100.0, y: 50.0 },
            control2: VisualRoutePoint { x: 100.0, y: 50.0 },
        });
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(object)]).unwrap();
        let scene = document.visual_scene().unwrap();
        assert!(route_intent(scene, &selected, Some(id), RouteAction::Add).is_none());
        assert!(route_intent(scene, &selected, Some(id), RouteAction::Remove).is_none());
        let reset = route_intent(scene, &selected, Some(id), RouteAction::Reset).unwrap();
        document.apply_visual_transaction(&[reset.operation()]).unwrap();
        assert!(document.undo().unwrap());
        assert!(route_intent(document.visual_scene().unwrap(), &selected, Some(id), RouteAction::Reset).is_some());
    }

    #[::core::prelude::v1::test]
    fn layer_actions_preserve_ids_order_hit_testing_and_undo() {
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        let add = layer_intent(document.visual_scene().unwrap(), &BTreeSet::new(), None, LayerAction::Add).unwrap();
        let second = document.apply_visual_transaction(&[add.operation()]).unwrap().created_layers[0];
        let draft = |layer_id| VisualObjectDraft {
            layer_id,
            transform: VisualTransform { x: 1000.0, y: 1000.0, ..VisualTransform::default() },
            style: VisualStyle::default(),
            kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        };
        let objects = document.apply_visual_transaction(&[
            VisualOperation::AddObject(draft(DEFAULT_LAYER_ID)),
            VisualOperation::AddObject(draft(second)),
        ]).unwrap().created_objects;
        let selected = BTreeSet::from([objects[0], objects[1]]);
        let primary = Some(objects[1]);
        let scene = document.visual_scene().unwrap();
        assert!(layer_intent(scene, &selected, primary, LayerAction::Forward).is_none());
        assert!(layer_intent(scene, &selected, Some(objects[0]), LayerAction::Back).is_none());
        assert!(layer_intent(scene, &BTreeSet::new(), None, LayerAction::Back).is_none());
        let back = layer_intent(scene, &selected, primary, LayerAction::Back).unwrap();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 400.0, y: 300.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 400.0, y: 300.0 } },
            center: ScenePoint { x: 1000.0, y: 1000.0 }, zoom: 1.0,
        };
        let top = |scene: &VisualScene| {
            let projection = project_visual_scene(scene).unwrap();
            visual_canvas_hit_test(&projection, projection.items.len(), &[], map,
                map.world_to_screen(ScenePoint { x: 1000.0, y: 1000.0 }), 0.0)
        };
        assert_eq!(top(scene), CanvasHit::Object(objects[1]));
        let revision = document.visual_revision();
        document.apply_visual_transaction(&[back.operation()]).unwrap();
        assert_ne!(document.visual_revision(), revision);
        let scene = document.visual_scene().unwrap();
        assert_eq!(scene.layers[0].id, second);
        assert_eq!(top(scene), CanvasHit::Object(objects[0]));
        assert!(layer_intent(scene, &selected, primary, LayerAction::Back).is_none());
        let forward = layer_intent(scene, &selected, primary, LayerAction::Forward).unwrap();
        assert!(forward != back);
        assert!(document.undo().unwrap());
        assert_eq!(top(document.visual_scene().unwrap()), CanvasHit::Object(objects[1]));
        assert!(document.redo().unwrap());
        assert_eq!(top(document.visual_scene().unwrap()), CanvasHit::Object(objects[0]));
        document.apply_visual_transaction(&[forward.operation()]).unwrap();
        assert_eq!(top(document.visual_scene().unwrap()), CanvasHit::Object(objects[1]));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layers.mld");
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        assert_eq!(reopened.request_open(path).unwrap(), TransitionOutcome::Applied);
        let loaded = reopened.visual_scene().unwrap();
        assert_eq!(loaded.layers[1].id, second);
        assert_eq!(top(loaded), CanvasHit::Object(objects[1]));
        assert!(layer_intent(loaded, &selected, primary, LayerAction::Back).is_some());
    }

    #[::core::prelude::v1::test]
    fn visual_property_draft_requires_settlement_until_applied_or_cancelled() {
        assert!(!property_changed("10", "10", false));
        assert!(property_changed("20", "10", false));
        assert!(property_changed("10", "10", true));
        assert!(!property_changed("10", "10", false));
    }

    #[::core::prelude::v1::test]
    fn visual_connector_group_and_property_values() {
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        let draft = |x| VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform { x, ..VisualTransform::default() },
            style: VisualStyle::default(),
            kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        };
        let added = document.apply_visual_transaction(&[
            VisualOperation::AddObject(draft(0.0)), VisualOperation::AddObject(draft(400.0)),
        ]).unwrap().created_objects;
        let selected = added.iter().copied().collect();
        let connector = connector_draft(document.visual_scene().unwrap(), &selected).unwrap();
        let VisualObjectKind::Connector { connector: link } = &connector.kind else { panic!("expected connector"); };
        assert_eq!(link.from.object_id, added[0]);
        assert_eq!(link.from.anchor, VisualAnchor::East);
        assert_eq!(link.to.anchor, VisualAnchor::West);
        document.apply_visual_transaction(&[VisualOperation::AddObject(connector)]).unwrap();
        let grouped = document.apply_visual_transaction(&[VisualOperation::Group {
            frame: VisualObjectDraft {
                layer_id: DEFAULT_LAYER_ID,
                transform: VisualTransform { x: 200.0, width: 700.0, ..VisualTransform::default() },
                style: VisualStyle::default(), kind: VisualObjectKind::Container { label: "Group".into() },
            },
            members: added,
        }]).unwrap();
        let frame = grouped.created_objects[0];
        assert!(matches!(
            document.visual_scene().unwrap().objects.iter().find(|object| object.id == frame).map(|object| &object.kind),
            Some(VisualObjectKind::Container { .. })
        ));
        document.apply_visual_transaction(&[VisualOperation::Ungroup(frame)]).unwrap();
        assert!(document.undo().unwrap());
        assert_eq!(parse_color("#12345678").map(color_text).as_deref(), Some("#12345678"));
        assert!(parse_color("#1234").is_none());
        assert!(parse_color("#é234567").is_none());
    }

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
